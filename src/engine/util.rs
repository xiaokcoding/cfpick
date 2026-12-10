//! 引擎公用小工具：段键、地区匹配、抽样、并发执行、候选池。
use crate::model::{colo_cc, Kind, Reporter, Row};
use anyhow::{bail, Result};
use futures::stream::{self, StreamExt};
use ipnet::{IpNet, Ipv4Net};
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

/// 可用性验证（TCP + TLS + HTTP）单次的超时。
pub(super) const VERIFY_TIMEOUT: Duration = Duration::from_secs(4);

/// 候选：一个 IP 及其来源、所属段等元信息。
#[derive(Debug, Clone)]
pub(super) struct Cand {
    pub kind: Kind,
    pub sources: Vec<String>,
    /// 官方段抽样时所属的 /24。
    pub seg: Option<String>,
    pub official: bool,
    /// 只因为是某个优选域名的解析结果才参测，不单独出行。
    pub only_domain: bool,
    pub unstable_seg: bool,
    pub explicit_port: bool,
}

#[derive(Debug, Clone)]
pub(super) struct DomainCand {
    pub name: String,
    pub label: String,
    pub source: String,
    pub ips: Vec<IpAddr>,
    pub port: u16,
    pub explicit_port: bool,
}

pub(super) fn seg_key(ip: Ipv4Addr) -> String {
    let o = ip.octets();
    format!("{}.{}.{}", o[0], o[1], o[2])
}

/// 机房是否在指定地区内（地区可以是机房代码或国家/地区代码；没指定则都算）。
pub(super) fn region_match(regions: &[String], colo: &str) -> bool {
    regions.is_empty() || {
        let cc = colo_cc(colo);
        regions.iter().any(|r| r == colo || *r == cc)
    }
}

pub(super) fn seg_of(ip: IpAddr) -> String {
    crate::output::segment(ip)
}

/// 按机房轮流挑测速名额，避免名额被延迟最低的一两个机房占满。
/// `order` 是已按延迟排好的决赛下标；返回至多 `take` 个下标。
pub(super) fn spread_by_colo(order: &[usize], rows: &[Row], take: usize) -> Vec<usize> {
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut seen = HashSet::new();
    for &i in order {
        if seen.insert(i) {
            groups.entry(rows[i].cc.as_str()).or_default().push(i);
        }
    }
    // order 已按延迟排序，某个机房第一次出现即它延迟最优的那个
    let mut keys: Vec<&str> = groups.keys().copied().collect();
    keys.sort_by_key(|k| groups[k][0]);
    let mut out = Vec::with_capacity(take);
    let mut round = 0;
    while out.len() < take {
        let mut progressed = false;
        for k in &keys {
            if let Some(&i) = groups[*k].get(round) {
                out.push(i);
                progressed = true;
                if out.len() >= take {
                    return out;
                }
            }
        }
        if !progressed {
            break;
        }
        round += 1;
    }
    out
}

pub(super) fn random_host(net: Ipv4Net) -> Ipv4Addr {
    let base = u32::from(net.network());
    Ipv4Addr::from(base + rand::thread_rng().gen_range(1..=254))
}

pub(super) fn random_v6(net: &ipnet::Ipv6Net) -> Ipv6Addr {
    let base = u128::from(net.network());
    let host_bits = 128 - net.prefix_len() as u32;
    let r: u128 = rand::thread_rng().gen();
    let mask = if host_bits >= 128 {
        u128::MAX
    } else {
        (1u128 << host_bits) - 1
    };
    Ipv6Addr::from(base | (r & mask))
}

/// 带进度上报和取消的并发执行。
pub(super) async fn par<T, R, F, Fut>(
    items: Vec<T>,
    conc: usize,
    rep: &Reporter,
    stage: (&str, &str),
    f: F,
    passed: impl Fn(&R) -> bool,
) -> Result<Vec<(T, R)>>
where
    T: Clone,
    F: Fn(T) -> Fut,
    Fut: Future<Output = R>,
{
    let total = items.len();
    let mut out = Vec::with_capacity(total);
    let mut ok = 0usize;
    rep.stage(stage.0, stage.1, 0, total, 0, total == 0);
    if total == 0 {
        return Ok(out);
    }
    let mut st = stream::iter(items.into_iter().map(|x| {
        let fut = f(x.clone());
        async move { (x, fut.await) }
    }))
    .buffer_unordered(conc.max(1));
    let mut last = Instant::now();
    loop {
        let next = tokio::select! {
            item = st.next() => item,
            _ = tokio::time::sleep(Duration::from_millis(100)) => {
                if rep.cancelled() {
                    bail!("已取消");
                }
                continue;
            }
        };
        let Some((x, r)) = next else { break };
        if rep.cancelled() {
            bail!("已取消");
        }
        if passed(&r) {
            ok += 1;
        }
        out.push((x, r));
        if last.elapsed() > Duration::from_millis(200) {
            rep.stage(stage.0, stage.1, out.len(), total, ok, false);
            last = Instant::now();
        }
    }
    rep.stage(stage.0, stage.1, total, total, ok, true);
    Ok(out)
}

/// 候选池：按 IP + 端口去重，合并来源与元信息。
#[derive(Default)]
pub(super) struct Pool {
    pub cands: HashMap<SocketAddr, Cand>,
    pub port0: u16,
}

impl Pool {
    pub fn add(
        &mut self,
        ip: IpAddr,
        kind: Kind,
        source: &str,
        seg: Option<String>,
        official: bool,
        only_domain: bool,
    ) {
        self.merge(
            SocketAddr::new(ip, self.port0),
            Cand {
                kind,
                sources: vec![source.into()],
                seg,
                official,
                only_domain,
                unstable_seg: false,
                explicit_port: false,
            },
        );
    }

    pub fn add_endpoint(
        &mut self,
        addr: SocketAddr,
        kind: Kind,
        source: &str,
        official: bool,
        only_domain: bool,
        explicit_port: bool,
    ) {
        self.merge(
            addr,
            Cand {
                kind,
                sources: vec![source.into()],
                seg: None,
                official,
                only_domain,
                unstable_seg: false,
                explicit_port,
            },
        );
    }

    fn merge(&mut self, addr: SocketAddr, incoming: Cand) {
        let Cand {
            kind,
            sources,
            seg,
            official,
            only_domain,
            explicit_port,
            ..
        } = incoming;
        let source = sources[0].as_str();
        let e = self.cands.entry(addr).or_insert_with(|| Cand {
            kind,
            sources: vec![],
            seg: None,
            official,
            only_domain,
            unstable_seg: false,
            explicit_port,
        });
        e.explicit_port |= explicit_port;
        e.official |= official;
        if !e.sources.iter().any(|s| s == source) && !source.is_empty() {
            e.sources.push(source.to_string());
        }
        if seg.is_some() {
            e.seg = seg;
        }
        if !only_domain && e.only_domain {
            e.only_domain = false;
            e.kind = kind;
        }
        // 第三方 / 手动来源比「官方段抽样」更具体，优先显示
        if e.kind == Kind::Official && kind != Kind::Official && !only_domain {
            e.kind = kind;
        }
    }
}

/// `ip` 是否落在这些网段里。
pub(super) fn in_nets(nets: &[IpNet], ip: IpAddr) -> bool {
    nets.iter().any(|n| n.contains(&ip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Reporter;

    #[tokio::test]
    async fn parallel_stage_cancels_pending_work_promptly() {
        let reporter = Reporter::new();
        let worker_reporter = reporter.clone();
        let worker = tokio::spawn(async move {
            par(
                vec![1],
                1,
                &worker_reporter,
                ("test", "取消测试"),
                |_| async {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    true
                },
                |passed| *passed,
            )
            .await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        reporter.cancel();
        let result = tokio::time::timeout(Duration::from_millis(500), worker)
            .await
            .expect("取消后应及时结束")
            .unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn seg_helpers() {
        assert_eq!(seg_key("104.16.5.9".parse().unwrap()), "104.16.5");
        let n: Ipv4Net = "104.16.5.0/24".parse().unwrap();
        for _ in 0..50 {
            let h = random_host(n);
            assert!(n.contains(&h) && h.octets()[3] != 0 && h.octets()[3] != 255);
        }
        let n6: ipnet::Ipv6Net = "2606:4700::/32".parse().unwrap();
        assert!(n6.contains(&random_v6(&n6)));
    }

    #[test]
    fn pool_merges_candidates() {
        let mut p = Pool {
            port0: 443,
            ..Default::default()
        };
        let ip: IpAddr = "104.16.5.9".parse().unwrap();
        // 先作为域名解析结果进来，再被第三方来源列出来：不再是「只随域名参测」，类别取更具体的那个
        p.add(ip, Kind::Domain, "域名榜", None, true, true);
        p.add(
            ip,
            Kind::Third,
            "第三方榜",
            Some("104.16.5".into()),
            true,
            false,
        );
        let c = &p.cands[&SocketAddr::new(ip, 443)];
        assert!(!c.only_domain);
        assert_eq!(c.kind, Kind::Third);
        assert_eq!(c.sources, vec!["域名榜", "第三方榜"]);
        assert_eq!(c.seg.as_deref(), Some("104.16.5"));
        let addr = SocketAddr::new(ip, 2053);
        p.add_endpoint(addr, Kind::Manual, "手动导入", true, false, true);
        assert_eq!(p.cands.len(), 2);
        assert!(p.cands[&addr].explicit_port);
    }

    fn mkr(cc: &str) -> Row {
        let mut r: Row = serde_json::from_str(
            r#"{"address":"1.1.1.1","ip":"1.1.1.1","port":443,"kind":"official","latency_ms":0}"#,
        )
        .unwrap();
        r.cc = cc.into();
        r
    }

    #[test]
    fn spread_picks_across_colos() {
        // 前 4 个都是 HK，第 5、6 个是 JP / US；按机房轮流应优先带上它们
        let rows = vec![
            mkr("HK"),
            mkr("HK"),
            mkr("HK"),
            mkr("HK"),
            mkr("JP"),
            mkr("US"),
        ];
        let order: Vec<usize> = (0..rows.len()).collect();
        let pick = spread_by_colo(&order, &rows, 4);
        assert_eq!(pick.len(), 4);
        assert!(pick.contains(&4) && pick.contains(&5), "{pick:?}");
        assert_eq!(pick[0], 0, "最优机房的第一个仍排在最前");
        // 名额比候选多时全取，不重复
        let all = spread_by_colo(&order, &rows, 10);
        assert_eq!(all.len(), rows.len());
    }

    #[test]
    fn regions() {
        assert!(region_match(&[], "SJC"));
        assert!(region_match(&["US".to_string()], "SJC"));
        assert!(region_match(&["SJC".to_string()], "SJC"));
        assert!(!region_match(&["HK".to_string()], "SJC"));
    }

    #[test]
    fn nets_contain() {
        let nets: Vec<IpNet> = ["104.16.0.0/13", "2606:4700::/32"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        assert!(in_nets(&nets, "104.16.5.9".parse().unwrap()));
        assert!(!in_nets(&nets, "1.2.3.4".parse().unwrap()));
        assert!(!in_nets(&[], "1.2.3.4".parse().unwrap()));
    }
}
