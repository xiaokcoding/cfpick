//! 阶段 6：串行下载测速，逐个尝试备用站，统一执行速度下限。
use super::ctx::Ctx;
use super::score::set_speed;
use super::util::spread_by_colo;
use crate::model::{Note, Row};
use crate::output::{quota_indices, speed_ok};
use anyhow::{bail, Result};
use std::net::SocketAddr;
use std::ops::Range;

const SPEED_FRESH_SECS: u64 = 24 * 3600;

/// 优先使用已经达标的地址，只给仍能占到输出名额的候选补测。
fn pending(rows: &[Row], cfg: &crate::config::Config, order: &[usize]) -> Vec<usize> {
    let ready = (0..rows.len()).filter(|&i| speed_ok(&rows[i], cfg));
    let untested = order
        .iter()
        .copied()
        .filter(|&i| rows[i].speed_mbps.is_none());
    quota_indices(rows, cfg, ready.chain(untested))
        .into_iter()
        .filter(|&i| rows[i].speed_mbps.is_none())
        .collect()
}

pub(super) async fn run(
    cx: &mut Ctx<'_>,
    finals: &mut [Row],
    n_ip: usize,
    batch: Option<Range<usize>>,
) -> Result<()> {
    let cfg = &cx.cfg;
    let initial = batch.is_none();
    let range = batch.unwrap_or(0..finals.len());
    for r in &mut finals[range.clone()] {
        if !cfg.speed_enabled()
            || r.speed_err.is_some()
            || cx.t.saturating_sub(r.speed_at) >= SPEED_FRESH_SECS
            || !cx.speed_urls.iter().any(|u| u.key() == r.speed_source)
            || !speed_ok(r, cfg)
        {
            r.clear_speed();
        }
    }
    if !cfg.speed_enabled() {
        return Ok(());
    }
    let ips: Vec<_> = range
        .clone()
        .filter(|&i| i < n_ip && finals[i].stable)
        .collect();
    let mut order = spread_by_colo(&ips, finals, ips.len());
    let domains = range.clone().filter(|&i| i >= n_ip && finals[i].stable);
    order.extend(domains.clone());
    if initial && cx.full {
        let mut first: Vec<_> = order
            .iter()
            .take(cfg.speed_count.min(ips.len()))
            .copied()
            .collect();
        first.extend(domains.take(cfg.domain_slots()));
        if !first.is_empty() {
            measure(cx, finals, first).await?;
        }
    }
    loop {
        let idx = pending(finals, &cx.cfg, &order);
        if idx.is_empty() {
            break;
        }
        measure(cx, finals, idx).await?;
    }
    for r in finals[range].iter_mut().filter(|r| r.stable) {
        if !speed_ok(r, &cx.cfg) {
            r.stable = false;
            r.note = Note::NoSpeed;
        }
    }
    Ok(())
}

async fn measure(cx: &mut Ctx<'_>, finals: &mut [Row], idx: Vec<usize>) -> Result<()> {
    let cfg = &cx.cfg;
    let rep = cx.rep;
    let t = cx.t;
    let total = idx.len();
    let tested_before = cx.stats.speed_tested;
    let mut passed = 0;
    let mut preferred = 0;
    rep.stage("speed", "下载测速", 0, total, 0, total == 0);
    // 日常和全量使用相同采样时长；同时只下载一个，避免候选共享带宽。
    for (done, i) in idx.into_iter().enumerate() {
        if rep.cancelled() {
            bail!("已取消");
        }
        let addr = SocketAddr::new(finals[i].ip, finals[i].port);
        let mut last_error = None;
        let mut measured = None;
        // 每个候选独立尝试备用站，包括只剩一个候选的情况。
        for offset in 0..cx.speed_urls.len() {
            let u = (preferred + offset) % cx.speed_urls.len();
            let url = &cx.speed_urls[u];
            let speed = cx.prober.speed(addr, url, cfg.speed_secs);
            tokio::pin!(speed);
            let mut cancel_check = tokio::time::interval(std::time::Duration::from_millis(100));
            let result = loop {
                tokio::select! {
                    result = &mut speed => break result,
                    _ = cancel_check.tick() => {
                        if rep.cancelled() {
                            bail!("已取消");
                        }
                    }
                }
            };
            if rep.cancelled() {
                bail!("已取消");
            }
            match result {
                Ok(v) => {
                    measured = Some((v, u));
                    break;
                }
                Err(e) => {
                    last_error = Some(e.to_string());
                }
            }
        }
        let r = &mut finals[i];
        match measured {
            Some((measurement, u)) => {
                let source = cx.speed_urls[u].key();
                if r.speed_source != source {
                    r.clear_speed();
                }
                r.speed_source = source;
                set_speed(r, measurement.mb_per_sec, t);
                r.speed_bytes = measurement.bytes;
                r.speed_secs = measurement.seconds;
                r.speed_end = measurement.end_reason.into();
                if preferred != u {
                    rep.info(format!("测速改用备用地址 {}", cx.speed_urls[u].host));
                    preferred = u;
                }
                passed += 1;
            }
            None => {
                r.clear_speed();
                r.speed_at = t;
                r.speed_err = last_error;
            }
        }
        if !speed_ok(r, cfg) {
            r.stable = false;
            r.note = if r.speed_err.is_some() {
                Note::NoSpeed
            } else {
                Note::SpeedUnder
            };
        }
        cx.stats.speed_tested = tested_before + done + 1;
        rep.stage(
            "speed",
            "下载测速",
            done + 1,
            total,
            passed,
            done + 1 == total,
        );
    }
    if total > 0 && passed == 0 {
        let warning = "本批测速全部失败，失败地址已淘汰。";
        rep.warn(warning);
        cx.warnings.push(warning.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn fills_gaps_beyond_six_and_replaces_rejected_candidates() {
        let cfg = Config {
            total: 9,
            ..Config::default()
        };
        let mut rows: Vec<Row> = (0..11)
            .map(|i| {
                serde_json::from_value(serde_json::json!({
                    "address": format!("item-{i}"), "ip": "192.0.2.1", "port": 443,
                    "kind": "third", "latency_ms": 10, "stable": true
                }))
                .unwrap()
            })
            .collect();
        rows[10].speed_mbps = Some(5.0);
        let order: Vec<_> = (0..rows.len()).collect();
        assert_eq!(pending(&rows, &cfg, &order), (0..8).collect::<Vec<_>>());
        for r in &mut rows[..6] {
            r.speed_mbps = Some(7.0);
        }
        rows[6].stable = false;
        rows[6].speed_err = Some("timeout".into());
        rows[7].stable = false;
        rows[7].speed_mbps = Some(4.9);
        assert_eq!(pending(&rows, &cfg, &order), vec![8, 9]);
        rows[8].speed_mbps = Some(6.0);
        rows[9].speed_mbps = Some(6.0);
        assert!(pending(&rows, &cfg, &order).is_empty());
    }
}
