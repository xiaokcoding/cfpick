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
    let b = Benchmarks::compute(finals);
    for r in finals.iter_mut() {
        r.streak = if r.stable { r.streak + 1 } else { 0 };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mkr(cc: &str) -> Row {
        let mut r: Row = serde_json::from_str(
            r#"{"address":"1.1.1.1","ip":"1.1.1.1","port":443,"kind":"official","latency_ms":0}"#,
        )
        .unwrap();
        r.cc = cc.into();
        r
    }

    #[test]
    fn score_prefers_fast_low_latency() {
        let cfg = Config::default();
        let mk = |lat: f64, loss: f64, sp: Option<f64>| {
            let mut r = mkr("HK");
            r.latency_ms = lat;
            r.loss = loss;
            r.speed_mbps = sp;
            r
        };
        assert!(
            score(&mk(50.0, 0.0, Some(10.0)), &cfg, 10.0, 5.0, 0.0, 0.0)
                > score(&mk(200.0, 0.0, Some(10.0)), &cfg, 10.0, 5.0, 0.0, 0.0)
        );
        assert!(
            score(&mk(50.0, 0.0, Some(10.0)), &cfg, 10.0, 5.0, 0.0, 0.0)
                > score(&mk(50.0, 0.0, Some(2.0)), &cfg, 10.0, 5.0, 0.0, 0.0)
        );
        assert!(
            score(&mk(50.0, 0.0, None), &cfg, 0.0, 5.0, 0.0, 0.0)
                > score(&mk(50.0, 0.2, None), &cfg, 0.0, 5.0, 0.0, 0.0)
        );
        // 没轮到测速的不因此垫底；测速失败的记 0 分
        let untested = mk(50.0, 0.0, None);
        let mut failed = mk(50.0, 0.0, None);
        failed.speed_err = Some("x".into());
        assert!(
            score(&untested, &cfg, 10.0, 5.0, 0.0, 0.0)
                > score(&mk(50.0, 0.0, Some(2.0)), &cfg, 10.0, 5.0, 0.0, 0.0)
        );
        assert!(
            score(&untested, &cfg, 10.0, 5.0, 0.0, 0.0) > score(&failed, &cfg, 10.0, 5.0, 0.0, 0.0)
        );
        // 抖动大的扣分
        let mut shaky = mk(50.0, 0.0, None);
        shaky.jitter_ms = 40.0;
        assert!(
            score(&untested, &cfg, 0.0, 5.0, 0.0, 0.0) > score(&shaky, &cfg, 0.0, 5.0, 0.0, 0.0)
        );
    }

    #[test]
    fn speed_ema_smooths() {
        let mut r = mkr("HK");
        set_speed(&mut r, 10.0, 1000);
        assert_eq!(r.speed_n, 1);
        assert_eq!(r.speed_avg, Some(10.0));
        // 第二次采样 2.0：k=2，avg = 10 + (2-10)/2 = 6
        set_speed(&mut r, 2.0, 2000);
        assert_eq!(r.speed_n, 2);
        assert!((r.speed_avg.unwrap() - 6.0).abs() < 1e-9);
        // 超过 3 天后的新样本重置
        set_speed(&mut r, 5.0, 2000 + 4 * 86400);
        assert_eq!(r.speed_n, 1);
        assert_eq!(r.speed_avg, Some(5.0));
    }

    #[test]
    fn rank_puts_stable_first_and_labels() {
        let cfg = Config::default();
        let mut slow = mkr("HK");
        slow.stable = true;
        slow.latency_ms = 200.0;
        slow.address = "104.16.0.2".into();
        let mut fast = mkr("JP");
        fast.stable = true;
        fast.latency_ms = 50.0;
        fast.address = "104.16.0.1".into();
        let mut shaky = mkr("US");
        shaky.latency_ms = 10.0;
        shaky.stable = false;
        shaky.note = crate::model::Note::Unstable;

        let mut rows = vec![slow, shaky, fast];
        rank(&mut rows, &cfg);
        // 稳定的在前，其间按分数（延迟低的在前）；不稳定的即使延迟最低也排在后面
        assert_eq!(
            rows.iter()
                .map(|r| (r.address.as_str(), r.stable))
                .collect::<Vec<_>>(),
            vec![
                ("104.16.0.1", true),
                ("104.16.0.2", true),
                ("1.1.1.1", false)
            ]
        );
        // 连续达标次数：达标的 +1，没达标的清零；标注是地区代码
        assert_eq!((rows[0].label.as_str(), rows[0].streak), ("JP", 1));
        assert_eq!((rows[1].label.as_str(), rows[1].streak), ("HK", 1));
        assert_eq!(
            (rows[2].streak, rows[2].note.clone()),
            (0, crate::model::Note::Unstable)
        );
        assert!(rows[0].score >= rows[1].score);
    }

    #[test]
    fn benchmarks_empty_is_zero() {
        // 没有数据时基准是 0，不能是无穷大 / NaN
        let b = Benchmarks::compute(&[]);
        assert_eq!(
            (b.max_speed, b.typical_speed, b.best_latency, b.best_http),
            (0.0, 0.0, 0.0, 0.0)
        );
        let mut a = mkr("HK");
        a.stable = true;
        a.latency_ms = 30.0;
        a.http_ms = Some(120.0);
        a.speed_mbps = Some(10.0);
        let mut b2 = mkr("JP");
        b2.stable = true;
        b2.latency_ms = 60.0;
        b2.speed_mbps = Some(2.0);
        let bm = Benchmarks::compute(&[a.clone(), b2.clone()]);
        // 典型速度取排序后的中间值；偶数个时是偏上的那个（和原来一样）
        assert_eq!(
            (
                bm.max_speed,
                bm.typical_speed,
                bm.best_latency,
                bm.best_http
            ),
            (10.0, 10.0, 30.0, 120.0)
        );
        // 三个值时是真正的中间那个
        let mut c = mkr("US");
        c.stable = true;
        c.speed_mbps = Some(6.0);
        let bm = Benchmarks::compute(&[a, b2, c]);
        assert_eq!(bm.typical_speed, 6.0);
    }
}
