//! 阶段 7：综合评分与排序；测速结果的滑动平均。
use crate::config::Config;
use crate::model::Row;
use crate::output::make_label;

/// 抖动达到这个值（毫秒）记 0 分。
const JITTER_BAD_MS: f64 = 50.0;
/// TLS + HTTP 响应头大约是 TCP 握手的几倍，用来把响应头延迟折算到同一把尺上。
const HTTP_FACTOR: f64 = 4.0;

/// 给决赛行打分、排序：稳定的在前，其余按综合评分。
pub(super) fn rank(finals: &mut [Row], cfg: &Config) {
    for r in finals.iter_mut() {
        r.streak = if r.stable { r.streak + 1 } else { 0 };
    }
    rescore(finals, cfg);
}

/// 只重算评分和排序，不动连续达标次数。
pub(super) fn rescore(finals: &mut [Row], cfg: &Config) {
    let b = Benchmarks::compute(finals);
    for r in finals.iter_mut() {
        r.score = score(
            r,
            cfg,
            b.max_speed,
            b.typical_speed,
            b.best_latency,
            b.best_http,
        );
        r.label = make_label(r, cfg);
    }
    finals.sort_by(|a, b| b.stable.cmp(&a.stable).then(b.score.total_cmp(&a.score)));
}

/// 评分的基准：本轮决赛里最快 / 典型速度、最低延迟 / 响应头。
struct Benchmarks {
    max_speed: f64,
    typical_speed: f64,
    best_latency: f64,
    best_http: f64,
}

impl Benchmarks {
    fn compute(finals: &[Row]) -> Self {
        let eligible = finals.iter().filter(|r| r.stable);
        let max_speed = eligible
            .clone()
            .filter_map(Row::measured_speed)
            .fold(0.0, f64::max);
        let mut speeds: Vec<f64> = eligible.clone().filter_map(Row::measured_speed).collect();
        speeds.sort_by(|a, b| a.total_cmp(b));
        Self {
            max_speed,
            typical_speed: speeds.get(speeds.len() / 2).copied().unwrap_or(0.0),
            best_latency: min_or_zero(eligible.clone().map(|r| r.latency_ms)),
            best_http: min_or_zero(eligible.filter_map(|r| r.http_ms)),
        }
    }
}

/// 最小值；没有数据时记 0（而不是无穷大）。
fn min_or_zero(values: impl Iterator<Item = f64>) -> f64 {
    let v = values.fold(f64::INFINITY, f64::min);
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// 记录一次测速结果并更新指数滑动平均，抑制单次采样波动。
pub(super) fn set_speed(r: &mut Row, v: f64, t: u64) {
    let stale = r.speed_n == 0 || t.saturating_sub(r.speed_at) > 3 * 86400;
    let avg = if stale {
        v
    } else {
        let k = r.speed_n.saturating_add(1).min(4) as f64;
        let old = r.speed_avg.unwrap_or(v);
        old + (v - old) / k
    };
    r.speed_avg = Some(avg);
    r.speed_n = if stale {
        1
    } else {
        r.speed_n.saturating_add(1)
    };
    r.speed_mbps = Some(v);
    r.speed_at = t;
    r.speed_err = None;
}

/// 综合评分（0~100+）：速度、延迟、丢包、抖动、响应头延迟按权重加权，缺哪项就按其余项折算。
/// 测速失败记 0 分；没轮到测速的按已测地址的中位速度算，不占便宜也不吃亏。连续多次达标加分，不稳定段扣分。
pub fn score(
    r: &Row,
    cfg: &Config,
    max_speed: f64,
    typical_speed: f64,
    best_latency: f64,
    best_http: f64,
) -> f64 {
    let unit = |x: f64| x.clamp(0.0, 1.0);
    // 速度按对数归一化：一个特别快的地址不会把其余地址的速度分一起压扁
    let lmax = max_speed.max(1.0);
    let sp = |v: f64| unit((1.0 + v).ln() / (1.0 + lmax).ln());
    let speed = if max_speed <= 0.0 {
        None
    } else if r.speed_err.is_some() {
        Some(0.0)
    } else if let Some(v) = r.measured_speed() {
        Some(sp(v))
    } else {
        Some(sp(typical_speed))
    };
    // 延迟 / 响应头：相对本轮最优值折算，越接近最优分越高
    let rel = |x: f64, best: f64, cap: f64| {
        let den = (cap - best).max(cap / 4.0).max(1e-6);
        unit(1.0 - (x - best) / den)
    };
    let parts = [
        (cfg.w_speed, speed),
        (
            cfg.w_latency,
            Some(rel(r.latency_ms, best_latency, cfg.max_latency_ms)),
        ),
        (
            cfg.w_loss,
            Some(unit(1.0 - r.loss / cfg.max_loss.max(0.01))),
        ),
        (cfg.w_jitter, Some(unit(1.0 - r.jitter_ms / JITTER_BAD_MS))),
        (
            cfg.w_http,
            r.http_ms
                .map(|v| rel(v, best_http, cfg.max_latency_ms * HTTP_FACTOR)),
        ),
    ];
    let lat_only = parts[1].1.unwrap_or(0.0);
    let (mut sum, mut wsum) = (0.0, 0.0);
    for (w, v) in parts {
        if let Some(v) = v {
            sum += w * v;
            wsum += w;
        }
    }
    // 有权重的项都没有数据（比如只看速度但还没测速）：退回按延迟排
    let base = if wsum > 0.0 {
        100.0 * sum / wsum
    } else {
        100.0 * lat_only
    };
    base + (r.streak.min(5) as f64) * 2.0 - if r.unstable_seg { 5.0 } else { 0.0 }
}
