//! 阶段 3：TLS + HTTP 验证——是否真正可用、所在机房、是不是反代，并整理成行；不稳定段复核、好段深挖也在这里。
use super::ctx::Ctx;
use super::util::{par, random_host, region_match, seg_key, DomainCand, Pool, VERIFY_TIMEOUT};
use crate::model::{colo_cc, ColoStat, Kind, Note, Row};
use crate::probe::{ProbeError, Prober, Trace};
use crate::store::{SEG_BLOCKED, SEG_OK};
use anyhow::{bail, Result};
use ipnet::Ipv4Net;
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// 可用性验证的产物。
pub(super) struct Verified {
    /// 通过验证的 IP 行，未排序。
    pub rows: Vec<Row>,
    /// 通过验证的优选域名行。
    pub drows: Vec<Row>,
    /// 各机房的可用 IP 数和最低延迟（不受「指定地区」影响）。
    pub colos: Vec<ColoStat>,
}

fn domain_has_complete_coverage(resolved: usize, verified: usize) -> bool {
    resolved > 0 && resolved == verified
}

/// 可用性验证器：用验证域名对 IP 发 TLS + HTTP 请求。
struct Verifier {
    prober: Prober,
    host: String,
}

impl Verifier {
    /// `twice`：反代 IP 要连验两次，证书和可用性都要稳定。
    fn check(
        &self,
        addr: SocketAddr,
        twice: bool,
    ) -> impl Future<Output = Result<Trace, ProbeError>> + '_ {
        let (prober, host) = (self.prober.clone(), self.host.clone());
        async move {
            let r = prober.verify(addr, &host, VERIFY_TIMEOUT).await?;
            if twice {
                prober.verify(addr, &host, VERIFY_TIMEOUT).await?;
            }
            Ok::<Trace, ProbeError>(r)
        }
    }
}

/// 决赛前的行：地址信息，加上历史里同一条目的测速结果和连续达标次数；其余留给后面的阶段填。
fn carried(address: String, ip: IpAddr, port: u16, kind: Kind, prev: Option<&Row>) -> Row {
    let prev = prev.filter(|p| p.ip == ip && p.port == port);
    Row {
        address,
        ip,
        port,
        explicit_port: false,
        kind,
        proxy: false,
        colo: String::new(),
        cc: String::new(),
        latency_ms: 0.0,
        loss: 0.0,
        speed_mbps: prev.and_then(|p| p.speed_mbps),
        speed_bytes: prev.map(|p| p.speed_bytes).unwrap_or(0),
        speed_secs: prev.map(|p| p.speed_secs).unwrap_or(0.0),
        speed_end: prev.map(|p| p.speed_end.clone()).unwrap_or_default(),
        speed_avg: prev.and_then(|p| p.speed_avg),
        speed_n: prev.map(|p| p.speed_n).unwrap_or(0),
        speed_err: prev.and_then(|p| p.speed_err.clone()),
        speed_at: prev.map(|p| p.speed_at).unwrap_or(0),
        speed_source: prev.map(|p| p.speed_source.clone()).unwrap_or_default(),
        sources: vec![],
        label: String::new(),
        score: 0.0,
        streak: prev.map(|p| p.streak).unwrap_or(0),
        stable: false,
        unstable_seg: false,
        resolved: 0,
        resolved_ok: 0,
        jitter_ms: 0.0,
        http_ms: None,
        extra: false,
        note: Note::Ok,
    }
}

pub(super) async fn run(
    cx: &mut Ctx<'_>,
    pool: &mut Pool,
    domains: &[DomainCand],
    mut lat: HashMap<SocketAddr, (f64, f64)>,
) -> Result<Verified> {
    let cfg = &cx.cfg;
    let rep = cx.rep;
    let (port0, t, tcp_to, too_low) = (cx.port0, cx.t, cx.tcp_to, cx.too_low);
    let vconc = (cfg.concurrency / 2).clamp(8, 150);
    let verifier = Verifier {
        prober: cx.prober.clone(),
        host: cx.host.clone(),
    };
    let targets: Vec<SocketAddr> = lat.keys().copied().collect();
    let ver = par(
        targets,
        vconc,
        rep,
        ("verify", "可用性与机房"),
        |ip| verifier.check(ip, !pool.cands[&ip].official),
        |r: &Result<Trace, ProbeError>| r.is_ok(),
    )
    .await?;

    let mut traces: HashMap<SocketAddr, Trace> = HashMap::new();
    let mut recheck_segs: Vec<(String, Ipv4Net)> = vec![];
    let mut fail_reasons: HashMap<ProbeError, usize> = HashMap::new();
    for (ip, r) in ver {
        let c = &pool.cands[&ip];
        match r {
            Ok(tr) => {
                if let Some(k) = &c.seg {
                    cx.state.mark_seg(k, SEG_OK, t, &tr.colo);
                }
                traces.insert(ip, tr);
            }
            Err(e) => {
                *fail_reasons.entry(e).or_default() += 1;
                if let (Some(k), IpAddr::V4(a)) = (&c.seg, ip.ip()) {
                    if let Ok(n) = Ipv4Net::new(a, 24) {
                        recheck_segs.push((k.clone(), n.trunc()));
                    }
                }
            }
        }
    }
    if !fail_reasons.is_empty() {
        let mut v: Vec<_> = fail_reasons.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        let s: Vec<String> = v.iter().take(4).map(|(k, n)| format!("{k} ×{n}")).collect();
        rep.info(format!("TCP 通但验证不过的原因：{}", s.join("，")));
    }

    // 「TCP 通但不可用」的段内一致率低：多抽两个 IP 确认，都通过才当作可用（标为不稳定段）
    if !recheck_segs.is_empty() {
        let extra: Vec<(String, IpAddr)> = recheck_segs
            .iter()
            .flat_map(|(k, n)| (0..2).map(move |_| (k.clone(), IpAddr::V4(random_host(*n)))))
            .collect();
        let res = par(
            extra,
            vconc,
            rep,
            ("recheck", "不稳定段复核"),
            |(_, ip)| {
                let v = verifier.check(SocketAddr::new(ip, port0), false);
                let prober = verifier.prober.clone();
                async move {
                    let l = prober.tcp_ping(SocketAddr::new(ip, port0), tcp_to).await?;
                    v.await.ok().map(|tr| (l, tr))
                }
            },
            |r: &Option<(f64, Trace)>| r.is_some(),
        )
        .await?;
        let mut by_seg: HashMap<String, Vec<(IpAddr, f64, Trace)>> = HashMap::new();
        for ((k, ip), r) in res {
            let e = by_seg.entry(k).or_default();
            if let Some((l, tr)) = r {
                e.push((ip, l, tr));
            }
        }
        for (k, oks) in by_seg {
            if oks.len() >= 2 {
                cx.state.mark_seg(&k, SEG_OK, t, &oks[0].2.colo);
                for (ip, l, tr) in oks {
                    if l <= cfg.max_latency_ms && l >= cfg.min_latency_ms {
                        pool.add(ip, Kind::Official, "官方段", Some(k.clone()), true, false);
                        pool.cands
                            .get_mut(&SocketAddr::new(ip, port0))
                            .unwrap()
                            .unstable_seg = true;
                        lat.insert(SocketAddr::new(ip, port0), (l, 0.0));
                        traces.insert(SocketAddr::new(ip, port0), tr);
                    }
                }
            } else {
                cx.state.mark_seg(&k, SEG_BLOCKED, t, "");
            }
        }
    }

    // 好段深挖：延迟最低的若干个 /24 段整段测一遍
    if cfg.dig_segs > 0 {
        let mut best: HashMap<String, (f64, Ipv4Addr)> = HashMap::new();
        for (ip, tr) in &traces {
            let IpAddr::V4(a) = ip.ip() else { continue };
            if !pool.cands[ip].official || !region_match(&cfg.regions, &tr.colo) {
                continue;
            }
            let l = lat[ip].0;
            let e = best.entry(seg_key(a)).or_insert((l, a));
            if l < e.0 {
                *e = (l, a);
            }
        }
        let mut segs: Vec<(String, (f64, Ipv4Addr))> = best.into_iter().collect();
        segs.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0));
        segs.truncate(cfg.dig_segs);
        let hosts: Vec<(String, IpAddr)> = segs
            .iter()
            .filter_map(|(k, (_, a))| Some((k, Ipv4Net::new(*a, 24).ok()?.trunc())))
            .flat_map(|(k, n)| n.hosts().map(move |h| (k.clone(), IpAddr::V4(h))))
            .filter(|(_, ip)| !pool.cands.contains_key(&SocketAddr::new(*ip, port0)))
            .collect();
        let res = par(
            hosts,
            vconc,
            rep,
            ("dig", "好段深挖"),
            |(_, ip)| {
                let v = verifier.check(SocketAddr::new(ip, port0), false);
                let prober = verifier.prober.clone();
                async move {
                    let addr = SocketAddr::new(ip, port0);
                    let a = prober.tcp_ping(addr, tcp_to).await?;
                    let b = prober.tcp_ping(addr, tcp_to).await.unwrap_or(a);
                    v.await.ok().map(|tr| (a.min(b), tr))
                }
            },
            |r: &Option<(f64, Trace)>| r.is_some(),
        )
        .await?;
        for ((k, ip), r) in res {
            if let Some((l, tr)) = r {
                if l <= cfg.max_latency_ms && l >= cfg.min_latency_ms {
                    pool.add(ip, Kind::Official, "好段深挖", Some(k), true, false);
                    lat.insert(SocketAddr::new(ip, port0), (l, 0.0));
                    traces.insert(SocketAddr::new(ip, port0), tr);
                }
            }
        }
    }

    // 机房分布：每个机房有多少可用 IP、最低延迟（不受「指定地区」影响，方便挑机房）
    let mut colo_map: HashMap<&str, (usize, f64)> = HashMap::new();
    for (ip, tr) in &traces {
        if pool.cands[ip].only_domain {
            continue;
        }
        let e = colo_map
            .entry(tr.colo.as_str())
            .or_insert((0, f64::INFINITY));
        e.0 += 1;
        e.1 = e.1.min(lat[ip].0);
    }
    let mut colos: Vec<ColoStat> = colo_map
        .into_iter()
        .map(|(c, (count, best_ms))| ColoStat {
            colo: c.to_string(),
            cc: colo_cc(c),
            count,
            best_ms,
        })
        .collect();
    colos.sort_by(|a, b| a.best_ms.total_cmp(&b.best_ms));

    // 本机出口 IP：官方段 trace 里出现最多的 ip=。反代 IP 的 trace 会是别的地址
    let egress = |v6: bool| -> Option<String> {
        let mut n: HashMap<&str, usize> = HashMap::new();
        for (ip, tr) in &traces {
            if ip.is_ipv6() == v6 && pool.cands[ip].official && !tr.ip.is_empty() {
                *n.entry(tr.ip.as_str()).or_default() += 1;
            }
        }
        n.into_iter().max_by_key(|x| x.1).map(|x| x.0.to_string())
    };
    let (eg4, eg6) = (egress(false), egress(true));

    let hist: HashMap<String, Row> = cx.state.good.iter().map(|r| (r.key(), r.clone())).collect();
    let mut rows: Vec<Row> = vec![];
    for (ip, tr) in &traces {
        let c = &pool.cands[ip];
        if c.only_domain {
            continue;
        }
        let eg = if ip.is_ipv6() { &eg6 } else { &eg4 };
        let proxy = !c.official
            && match eg {
                Some(e) => &tr.ip != e,
                None => true,
            };
        if proxy && !cfg.proxy {
            continue;
        }
        let cc = colo_cc(&tr.colo);
        if !region_match(&cfg.regions, &tr.colo) {
            continue;
        }
        let (l, loss) = lat[ip];
        let mut sources = c.sources.clone();
        if sources.is_empty() {
            sources.push(c.kind.zh().to_string());
        }
        let kind = if proxy && c.kind != Kind::Manual {
            Kind::Proxy
        } else if !proxy && c.kind == Kind::Proxy {
            Kind::Third
        } else {
            c.kind
        };
        let mut r = carried(
            ip.ip().to_string(),
            ip.ip(),
            ip.port(),
            kind,
            hist.get(&format!("{}|{}", ip.ip(), ip.port())),
        );
        r.explicit_port = c.explicit_port;
        r.proxy = proxy;
        r.colo = tr.colo.clone();
        r.cc = cc;
        r.latency_ms = l;
        r.loss = loss;
        r.sources = sources;
        r.unstable_seg = c.unstable_seg;
        r.http_ms = Some(tr.ms);
        rows.push(r);
    }

    // 域名解析出的端点必须全部可用，避免单个最好 IP 代表整个域名的业务可用性。
    let mut drows: Vec<Row> = vec![];
    for d in domains {
        let ok: Vec<(SocketAddr, &Trace)> = d
            .ips
            .iter()
            .filter_map(|ip| {
                let addr = SocketAddr::new(*ip, d.port);
                traces.get(&addr).map(|t| (addr, t))
            })
            .collect();
        if !domain_has_complete_coverage(d.ips.len(), ok.len()) {
            continue;
        }
        // 指定了地区时，域名解析到的可用 IP 必须全部落在这些地区
        if !ok.iter().all(|x| region_match(&cfg.regions, &x.1.colo)) {
            continue;
        }
        let best = ok
            .iter()
            .min_by(|a, b| lat[&a.0].0.total_cmp(&lat[&b.0].0))
            .unwrap();
        let avg = ok.iter().map(|x| lat[&x.0].0).sum::<f64>() / ok.len() as f64;
        let mut r = carried(
            d.name.clone(),
            best.0.ip(),
            d.port,
            Kind::Domain,
            hist.get(&format!("{}|{}", d.name, d.port)),
        );
        r.explicit_port = d.explicit_port;
        r.colo = best.1.colo.clone();
        r.cc = colo_cc(&best.1.colo);
        r.latency_ms = avg;
        r.sources = vec![d.source.clone()];
        r.label = d.label.clone();
        r.resolved = d.ips.len();
        r.resolved_ok = ok.len();
        r.http_ms = Some(best.1.ms);
        drows.push(r);
    }

    cx.stats.verified = rows.len() + drows.len();
    rep.info(format!(
        "TCP 通 {} 个，其中真正可用 {} 个 IP、{} 个域名",
        cx.stats.tcp_ok,
        rows.len(),
        drows.len()
    ));
    if rows.is_empty() && drows.is_empty() {
        cx.state.save(cx.dir)?;
        if too_low > 0 {
            bail!(
                "有 {too_low} 个候选因延迟低于下限 {} ms 被丢弃，剩下的 {} 个都没通过可用性验证。请调低「延迟下限」（没开代理时填 0）。上次的结果已保留。",
                cfg.min_latency_ms,
                cx.stats.tcp_ok
            );
        }
        bail!(
            "没有任何候选通过 {} 的可用性验证：请确认域名已接入 Cloudflare 且填写正确",
            cx.host
        );
    }

    Ok(Verified { rows, drows, colos })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_requires_every_resolved_endpoint_to_pass() {
        assert!(domain_has_complete_coverage(3, 3));
        assert!(!domain_has_complete_coverage(3, 2));
        assert!(!domain_has_complete_coverage(0, 0));
    }

    #[test]
    fn history_speed_is_bound_to_both_resolved_ip_and_port() {
        let ip = "104.16.1.2".parse().unwrap();
        let mut prev = carried("example.com".into(), ip, 443, Kind::Domain, None);
        prev.speed_mbps = Some(100.0);
        prev.speed_avg = Some(120.0);
        prev.speed_n = 4;
        prev.speed_source = "https://example.test/file".into();
        let same = carried(prev.address.clone(), ip, 443, Kind::Domain, Some(&prev));
        assert_eq!(same.speed_avg, Some(120.0));
        for (ip, port) in [(ip, 8443), ("104.16.1.3".parse().unwrap(), 443)] {
            let changed = carried(prev.address.clone(), ip, port, Kind::Domain, Some(&prev));
            assert_eq!(changed.speed_mbps, None);
            assert_eq!(changed.speed_avg, None);
            assert_eq!(changed.speed_n, 0);
            assert!(changed.speed_source.is_empty());
        }
    }
}
