//! 阶段 6：串行下载测速，逐个尝试备用站，统一执行速度下限。
use super::ctx::Ctx;
use super::score::set_speed;
use super::util::spread_by_colo;
use crate::model::{Note, Row};
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::net::SocketAddr;

const SPEED_FRESH_SECS: u64 = 24 * 3600;
const QUICK_SPEED_TESTS: usize = 6;

fn enforce_minimum(rows: &mut [Row], minimum: f64) {
    if minimum <= 0.0 {
        return;
    }
    for r in rows.iter_mut().filter(|r| r.stable) {
        // 下限只看最近一次实测；历史平均值不能代替本次结果。
        match r.speed_mbps.filter(|_| r.measured_speed().is_some()) {
            Some(v) if v >= minimum => {}
            Some(_) => {
                r.stable = false;
                r.note = Note::SpeedUnder;
            }
            None => {
                r.stable = false;
                r.note = Note::NoSpeed;
            }
        }
    }
}

/// `only`：只给这些地址（`Row::key`）补测，不重新挑测速名单。
pub(super) async fn run(
    cx: &mut Ctx<'_>,
    finals: &mut [Row],
    n_ip: usize,
    only: Option<&HashSet<String>>,
) -> Result<()> {
    let cfg = &cx.cfg;
    let rep = cx.rep;
    let t = cx.t;
    let need_speed = cfg.min_speed_mbps > 0.0;
    for r in finals.iter_mut().filter(|_| only.is_none()) {
        if r.speed_err.is_some()
            || t.saturating_sub(r.speed_at) >= SPEED_FRESH_SECS
            || !cx.speed_urls.iter().any(|u| u.key() == r.speed_source)
        {
            r.clear_speed();
        }
    }
    if cx.speed_urls.is_empty() {
        enforce_minimum(finals, cfg.min_speed_mbps);
        return Ok(());
    }
    let ip_order: Vec<usize> = (0..n_ip).filter(|i| finals[*i].stable).collect();
    let ip_pick = spread_by_colo(&ip_order, finals, cfg.speed_count.min(n_ip));
    let mut idx: Vec<usize> = (0..finals.len())
        .filter(|i| {
            finals[*i].stable
                && (need_speed
                    || ip_pick.contains(i)
                    || (*i >= n_ip && *i - n_ip < cfg.domain_slots()))
        })
        .collect();
    if let Some(keys) = only {
        idx = (0..finals.len())
            .filter(|i| finals[*i].stable && keys.contains(&finals[*i].key()))
            .collect();
    } else if need_speed {
        idx.retain(|i| finals[*i].speed_mbps.is_none_or(|v| v < cfg.min_speed_mbps));
    } else if !cx.full {
        idx.retain(|i| finals[*i].measured_speed().is_none());
        idx.sort_by_key(|i| finals[*i].speed_at);
        idx.truncate(QUICK_SPEED_TESTS);
    }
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
        let warning = if need_speed {
            "本轮测速全部失败；没有有效实测速度的地址无法通过速度下限，上次成功结果会保留。"
        } else {
            "本轮测速全部失败；已清除失败地址的旧速度，本轮按其余指标排序。"
        };
        rep.warn(warning);
        cx.warnings.push(warning.into());
    }
    enforce_minimum(finals, cfg.min_speed_mbps);
    Ok(())
}
