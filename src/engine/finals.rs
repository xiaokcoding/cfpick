//! 阶段 4、5：挑决赛名单（配置了多个端口时择优），再多轮复测——TCP、HTTPS、节点握手，任何一步不过都判为不稳定。
use super::ctx::Ctx;
use super::util::{par, seg_of, VERIFY_TIMEOUT};
use crate::config::limit;
use crate::model::{colo_cc, Note, Row};
use crate::probe::ProbeError;
use anyhow::Result;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

/// 决赛复测每轮对每个地址握几次手。
const CONFIRM_PINGS: usize = 3;
/// 其他端口验证 / 决赛复测 / HTTPS 复测 / 节点握手的并发数。
const PORTS_CONC: usize = 32;
const CONFIRM_CONC: usize = 40;
const HTTPS_CONC: usize = 25;
const WS_CONC: usize = 20;

/// 决赛名单。
pub(super) struct Finalists {
    /// 决赛行：先是 IP 行，后面跟域名行。
    pub rows: Vec<Row>,
    /// 可用但没进决赛的 IP 行（按延迟排好）。
    pub rest: Vec<Row>,
    /// `rows` 里 IP 行的个数。
    pub n_ip: usize,
}

/// 阶段 4：按延迟取前 N 进决赛，每个地区、每个 /24 设上限。
pub(super) async fn select(
    cx: &mut Ctx<'_>,
    mut rows: Vec<Row>,
    mut drows: Vec<Row>,
) -> Result<Finalists> {
    let cfg = &cx.cfg;
    let by_lat = |a: &Row, b: &Row| {
        (a.latency_ms * (1.0 + a.loss)).total_cmp(&(b.latency_ms * (1.0 + b.loss)))
    };
    rows.sort_by(by_lat);
    drows.sort_by(by_lat);
    let n_final = cfg.speed_count.max(cfg.total + cfg.total / 2);
    let cap = match cfg.per_region {
        0 => 0,
        n => limit(n).saturating_add(2),
    };
    // 深挖打开时同段要能多留几个，否则挖出来的都会被这个上限挡掉
    let seg_cap = if cfg.dig_segs > 0 && cfg.per_seg > 0 {
        limit(cfg.per_seg).max(10)
    } else {
        limit(cfg.per_seg)
    };
    let mut per_cc: HashMap<String, usize> = HashMap::new();
    let mut per_seg: HashMap<String, usize> = HashMap::new();
    let mut finals: Vec<Row> = vec![];
    let mut rest: Vec<Row> = vec![];
    for r in rows {
        let a = per_cc.entry(r.cc.clone()).or_default();
        let b = per_seg.entry(seg_of(r.ip)).or_default();
        if finals.len() < n_final && *a < cap && *b < seg_cap {
            *a += 1;
            *b += 1;
            finals.push(r);
        } else {
            rest.push(r);
        }
    }
    let n_ip = finals.len();
    let slots = cfg.domain_slots();
    let n_dom = if slots == 0 {
        0
    } else {
        slots.saturating_mul(2).max(slots.saturating_add(2))
    };
    finals.extend(drows.into_iter().take(n_dom));
    cx.stats.finalists = finals.len();

    // 多端口：all_ports 时每个决赛地址测所有端口取最优，否则轮流分配一个
    if cfg.ports.len() > 1 {
        pick_port(cx, &mut finals).await?;
    }

    Ok(Finalists {
        rows: finals,
        rest,
        n_ip,
    })
}

/// 给决赛地址挑端口：每个地址取响应头最短的可用端口。
async fn pick_port(cx: &Ctx<'_>, finals: &mut [Row]) -> Result<()> {
    let cfg = &cx.cfg;
    let pairs: Vec<(usize, u16)> = if cfg.all_ports {
        (0..finals.len())
            .filter(|i| !finals[*i].explicit_port)
            .flat_map(|i| cfg.ports.iter().copied().map(move |p| (i, p)))
            .filter(|(i, p)| finals[*i].port != *p)
            .collect()
    } else {
        (0..finals.len())
            .map(|i| (i, cfg.ports[i % cfg.ports.len()]))
            .filter(|(i, p)| !finals[*i].explicit_port && finals[*i].port != *p)
            .collect()
    };
    let (prober, host) = (cx.prober.clone(), cx.host.clone());
    let res = par(
        pairs
            .iter()
            .map(|(i, p)| (*i, *p, SocketAddr::new(finals[*i].ip, *p)))
            .collect::<Vec<_>>(),
        PORTS_CONC,
        cx.rep,
        ("ports", "其他端口验证"),
        |(_, p, addr)| {
            let (prober, host) = (prober.clone(), host.clone());
            async move {
                let trace = prober.verify(addr, &host, VERIFY_TIMEOUT).await.ok();
                (p, trace)
            }
        },
        |r: &(u16, Option<crate::probe::Trace>)| r.1.is_some(),
    )
    .await?;
    for ((i, _, _), (p, trace)) in res {
        if let Some(tr) = trace {
            if tr.ms < finals[i].http_ms.unwrap_or(f64::INFINITY)
                && super::util::region_match(&cfg.regions, &tr.colo)
            {
                finals[i].port = p;
                finals[i].http_ms = Some(tr.ms);
                finals[i].cc = colo_cc(&tr.colo);
                finals[i].colo = tr.colo;
                finals[i].clear_speed();
                finals[i].streak = 0;
            }
        }
    }
    Ok(())
}

/// 补位每批最少取多少个，最多补几批。
const BACKFILL_MIN: usize = 20;
const BACKFILL_ROUNDS: usize = 6;

/// 决赛里达标的 IP 不够输出条数时，从「可用但没进决赛」的地址里按延迟继续取、复测，直到够数或取完。
/// 返回有没有补进新的地址。
pub(super) async fn backfill(cx: &mut Ctx<'_>, fi: &mut Finalists) -> Result<bool> {
    let mut added = false;
    // 只数输出时真正占得上名额的：去掉域名名额，按输出的反代 / 地区 / 同段上限算
    let ip_cfg = crate::config::Config {
        domain_count: 0,
        ..cx.cfg.clone()
    };
    let (total, per_region, seg_cap) = (cx.cfg.total, cx.cfg.per_region, cx.cfg.per_seg);
    let domains = cx.cfg.domain_slots();
    for _ in 0..BACKFILL_ROUNDS {
        let mut per_cc: HashMap<String, usize> = HashMap::new();
        let mut per_seg: HashMap<String, usize> = HashMap::new();
        let mut proxies = 0usize;
        let mut confirmed = 0usize;
        for r in fi.rows[..fi.n_ip].iter().filter(|r| r.stable) {
            confirmed += 1;
            proxies += r.proxy as usize;
            *per_cc.entry(r.cc.clone()).or_default() += 1;
            *per_seg.entry(seg_of(r.ip)).or_default() += 1;
        }
        let dom_ok = fi.rows[fi.n_ip..].iter().filter(|r| r.stable).count();
        let need = total.saturating_sub(dom_ok.min(domains));
        let stable = crate::output::select(&fi.rows[..fi.n_ip], &ip_cfg).len();
        // 一个都没达标多半是域名或网络的问题，补测也没用
        if confirmed == 0 || stable >= need || fi.rest.is_empty() {
            break;
        }
        // 多取一半，抵掉复测不过的
        let want = ((need - stable) * 3 / 2).max(BACKFILL_MIN);
        let mut batch: Vec<Row> = vec![];
        let mut keep: Vec<Row> = vec![];
        for r in std::mem::take(&mut fi.rest) {
            let a = per_cc.entry(r.cc.clone()).or_default();
            let b = per_seg.entry(seg_of(r.ip)).or_default();
            if batch.len() < want
                && (!r.proxy || proxies < limit(cx.cfg.proxy_count))
                && *a < limit(per_region)
                && *b < limit(seg_cap)
            {
                *a += 1;
                *b += 1;
                proxies += r.proxy as usize;
                batch.push(r);
            } else {
                keep.push(r);
            }
        }
        fi.rest = keep;
        if batch.is_empty() {
            break;
        }
        cx.rep.info(format!(
            "达标 IP {stable} 个，不够输出条数，再取 {} 个补测",
            batch.len()
        ));
        confirm(cx, &mut batch).await?;
        cx.stats.finalists += batch.len();
        let n = batch.len();
        fi.rows.splice(fi.n_ip..fi.n_ip, batch);
        fi.n_ip += n;
        added = true;
    }
    Ok(added)
}

/// 阶段 5：决赛复测。多轮 TCP 每一轮都达标才算稳定，再多做几次 HTTPS；填了域名时验证节点握手。
pub(super) async fn confirm(cx: &mut Ctx<'_>, finals: &mut [Row]) -> Result<()> {
    let cfg = &cx.cfg;
    let rep = cx.rep;
    let (prober, host) = (cx.prober.clone(), cx.host.clone());
    let tcp_to = cx.tcp_to;
    let warnings = &mut cx.warnings;

    // 多轮 TCP：每一轮都达标才算稳定
    let rounds = cfg.confirm_rounds;
    let mut succ: Vec<Vec<f64>> = vec![vec![]; finals.len()];
    let mut round_ok: Vec<usize> = vec![0; finals.len()];
    for round in 0..rounds {
        if round > 0 {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let targets: Vec<(usize, SocketAddr)> = (0..finals.len())
            .map(|i| (i, SocketAddr::new(finals[i].ip, finals[i].port)))
            .collect();
        let res = par(
            targets,
            CONFIRM_CONC,
            rep,
            (
                "confirm",
                &format!("决赛复测 第 {}/{} 轮", round + 1, rounds),
            ),
            |(_, addr)| {
                let prober = prober.clone();
                async move {
                    let mut v = vec![];
                    for _ in 0..CONFIRM_PINGS {
                        if let Some(x) = prober.tcp_ping(addr, tcp_to).await {
                            v.push(x);
                        }
                    }
                    v
                }
            },
            |v: &Vec<f64>| v.len() == CONFIRM_PINGS,
        )
        .await?;
        for ((i, _), v) in res {
            let best = v.iter().cloned().fold(f64::INFINITY, f64::min);
            if v.len() * 2 > CONFIRM_PINGS && best <= cfg.max_latency_ms {
                round_ok[i] += 1;
            }
            succ[i].extend(v);
        }
    }
    let pings = (rounds * CONFIRM_PINGS) as f64;
    for (i, r) in finals.iter_mut().enumerate() {
        r.loss = 1.0 - succ[i].len() as f64 / pings;
        if !succ[i].is_empty() {
            let n = succ[i].len() as f64;
            r.latency_ms = succ[i].iter().sum::<f64>() / n;
            r.jitter_ms = (succ[i]
                .iter()
                .map(|x| (x - r.latency_ms).powi(2))
                .sum::<f64>()
                / n)
                .sqrt();
        }
        r.stable = round_ok[i] == rounds;
        if !r.stable {
            r.note = Note::Unstable;
        }
        if r.loss > cfg.max_loss {
            r.stable = false;
            r.note = Note::LossOver(r.loss * 100.0);
        } else if r.latency_ms > cfg.max_latency_ms {
            r.stable = false;
            r.note = Note::LatencyOver;
        } else if r.latency_ms < cfg.min_latency_ms {
            r.stable = false;
            r.note = Note::LatencyUnder;
        }
    }

    // HTTPS 决赛复测：单次采样识别不出时通时断的地址，多测几次
    if cfg.https_rounds > 0 {
        let hr = cfg.https_rounds;
        let targets: Vec<(usize, SocketAddr)> = (0..finals.len())
            .filter(|i| finals[*i].stable)
            .map(|i| (i, SocketAddr::new(finals[i].ip, finals[i].port)))
            .collect();
        let res = par(
            targets,
            HTTPS_CONC,
            rep,
            ("https", "HTTPS 决赛复测"),
            |(_, addr)| {
                let (prober, host) = (prober.clone(), host.clone());
                async move {
                    let mut v = vec![];
                    let mut fail = None;
                    for _ in 0..hr {
                        match prober.verify(addr, &host, Duration::from_secs(2)).await {
                            Ok(tr) => v.push(tr.ms),
                            Err(e) => {
                                fail = Some(e);
                                break;
                            }
                        }
                    }
                    (v, fail)
                }
            },
            |(v, fail): &(Vec<f64>, Option<ProbeError>)| fail.is_none() && !v.is_empty(),
        )
        .await?;
        for ((i, _), (mut v, fail)) in res {
            if let Some(e) = fail {
                finals[i].stable = false;
                finals[i].note = Note::HttpsFailed(e.to_string());
            } else if !v.is_empty() {
                v.sort_by(|a, b| a.total_cmp(b));
                finals[i].http_ms = Some(v[v.len() / 2]);
            }
        }
    }

    // 节点握手验证：向验证域名发起 WebSocket 升级，成功时返回 101
    if !cfg.domain.is_empty() {
        let targets: Vec<(usize, SocketAddr)> = (0..finals.len())
            .map(|i| (i, SocketAddr::new(finals[i].ip, finals[i].port)))
            .collect();
        let res = par(
            targets,
            WS_CONC,
            rep,
            ("ws", "节点握手验证"),
            |(_, addr)| {
                let (prober, host) = (prober.clone(), host.clone());
                async move { prober.ws_status(addr, &host, "/", VERIFY_TIMEOUT).await }
            },
            |r: &Result<u16, ProbeError>| matches!(r, Ok(101)),
        )
        .await?;
        if !res.is_empty() && !res.iter().any(|(_, r)| matches!(r, Ok(101))) {
            let sample = res
                .iter()
                .find_map(|(_, r)| r.as_ref().ok())
                .map(|c| format!("HTTP {c}"))
                .unwrap_or("无响应".into());
            let w = format!(
                "{host} 没有接受有效的 WebSocket 升级（{sample}），本轮候选不通过节点握手验证。请检查域名和 Worker；上次成功结果会保留。"
            );
            rep.warn(w.clone());
            warnings.push(w);
        }
        for ((i, _), r) in res {
            if !matches!(r, Ok(101)) && finals[i].stable {
                finals[i].stable = false;
                finals[i].note = match r {
                    Ok(c) => Note::WsStatus(c),
                    Err(e) => Note::WsFailed(e.to_string()),
                };
            }
        }
    }

    Ok(())
}
