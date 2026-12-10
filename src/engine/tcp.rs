//! 阶段 2：TCP 握手——连通与延迟。每个候选同时握两次；不通的段和测过的第三方 IP 记进历史。
use super::ctx::Ctx;
use super::util::{par, Pool};
use crate::store::SEG_DEAD;
use anyhow::{bail, Result};
use rand::seq::SliceRandom;
use std::collections::HashMap;
use std::net::SocketAddr;

/// TCP 阶段的产物。
pub(super) struct TcpPass {
    /// 延迟达标的 IP → (延迟 ms, 首轮丢包)。
    pub lat: HashMap<SocketAddr, (f64, f64)>,
    /// 延迟低于下限、被当作假延迟丢弃的个数。
    pub too_low: usize,
}

pub(super) async fn probe(cx: &mut Ctx<'_>, pool: &Pool) -> Result<TcpPass> {
    let cfg = &cx.cfg;
    let rep = cx.rep;
    let (t, tcp_to) = (cx.t, cx.tcp_to);
    let prober = cx.prober.clone();
    let mut ips: Vec<SocketAddr> = pool.cands.keys().copied().collect();
    ips.shuffle(&mut rand::thread_rng());
    let tcp = par(
        ips,
        cfg.concurrency,
        rep,
        ("tcp", "连通与延迟"),
        |addr| {
            let prober = prober.clone();
            async move {
                let (a, b) =
                    tokio::join!(prober.tcp_ping(addr, tcp_to), prober.tcp_ping(addr, tcp_to));
                match (a, b) {
                    (Some(x), Some(y)) => Some((x.min(y), 0.0)),
                    (Some(x), None) | (None, Some(x)) => Some((x, 0.5)),
                    _ => None,
                }
            }
        },
        |r: &Option<(f64, f64)>| r.is_some(),
    )
    .await?;

    let mut lat: HashMap<SocketAddr, (f64, f64)> = HashMap::new();
    let mut too_low = 0usize;
    for (ip, r) in tcp {
        let c = &pool.cands[&ip];
        match r {
            Some(v) => {
                if v.0 < cfg.min_latency_ms {
                    too_low += 1;
                } else if v.0 <= cfg.max_latency_ms {
                    lat.insert(ip, v);
                }
            }
            None => {
                if let Some(k) = &c.seg {
                    cx.state.mark_seg(k, SEG_DEAD, t, "");
                }
            }
        }
        if c.seg.is_none() {
            cx.state.seen.insert(ip.to_string(), t);
        }
    }
    cx.stats.tcp_ok = lat.len();
    if too_low > 0 {
        let w = format!(
            "有 {too_low} 个候选的延迟低于下限 {} ms，已丢弃。如果你没有开代理，说明下限设得太高了。",
            cfg.min_latency_ms
        );
        rep.warn(w.clone());
        cx.warnings.push(w);
    }
    if lat.is_empty() {
        bail!(
            "所有候选的 TCP 端口都不通，或延迟都不在 {}~{} ms 之间{}",
            cfg.min_latency_ms,
            cfg.max_latency_ms,
            if cfg.bind.is_empty() {
                ""
            } else {
                "。请确认「强制直连」填的网卡能上网"
            }
        );
    }

    Ok(TcpPass { lat, too_low })
}
