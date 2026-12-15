//! 阶段 8：存档——更新该网络的优胜者和走势，组装结果。一个都没达标时不拿空结果覆盖上次的列表。
use super::ctx::Ctx;
use super::finals::Finalists;
use crate::model::{ColoStat, Note, Row, RunPoint, RunResult};
use crate::output::make_label;
use anyhow::{bail, Result};
use std::collections::HashMap;

/// 结果里最多附带多少个「可用但没进决赛」的地址。
const EXTRA_ROWS: usize = 500;
/// 走势图保留最近多少次运行。
const RUN_POINTS: usize = 200;

pub(super) fn finish(cx: Ctx<'_>, fi: Finalists, colos: Vec<ColoStat>) -> Result<RunResult> {
    let Ctx {
        dir,
        rep,
        cfg,
        mut state,
        stats,
        warnings,
        fetched,
        net,
        host,
        started,
        t0,
        t,
        full,
        mode,
        too_low,
        ..
    } = cx;
    let Finalists {
        rows: mut finals,
        rest,
        ..
    } = fi;

    // 一个达标的都没有：不拿空结果覆盖上次的可用列表
    if !finals.iter().any(|r| r.stable) {
        let mut why: HashMap<String, usize> = HashMap::new();
        for r in &finals {
            *why.entry(r.note.to_string()).or_default() += 1;
        }
        let mut why: Vec<(String, usize)> = why.into_iter().collect();
        why.sort_by_key(|x| std::cmp::Reverse(x.1));
        let why: Vec<String> = why
            .iter()
            .take(3)
            .map(|(k, n)| format!("{k} ×{n}"))
            .collect();
        state.save(dir)?;
        bail!(
            "本次 {} 个决赛地址没有一个达标（{}）{}。上次的结果已保留。",
            finals.len(),
            why.join("，"),
            if too_low > 0 {
                format!(
                    "；另有 {too_low} 个候选因延迟低于下限 {} ms 被丢弃，请调低「延迟下限」",
                    cfg.min_latency_ms
                )
            } else {
                String::new()
            }
        );
    }

    // 优胜者：达标的决赛地址，再用「可用但没进决赛」的补足到日常复测的数量
    let mut good: Vec<Row> = finals.iter().filter(|r| r.stable).cloned().collect();
    let extras: Vec<Row> = rest
        .iter()
        .take(EXTRA_ROWS)
        .cloned()
        .map(|mut r| {
            r.extra = true;
            r.note = Note::NotFinalist;
            r.label = make_label(&r, &cfg);
            r
        })
        .collect();
    for mut r in rest
        .into_iter()
        .take(cfg.quick_top.saturating_sub(good.len()))
    {
        r.streak = 0;
        r.label = make_label(&r, &cfg);
        good.push(r);
    }
    state.good = good;
    if full {
        state.last_full = t;
    }
    state.prune(cfg.dead_recheck_days.max(1) * 2);

    // 走势：只记入选的（按输出配额挑出来的）地址
    let stable_n = finals.iter().filter(|r| r.stable).count();
    let picked = crate::output::select(&finals, &cfg);
    if !picked.is_empty() {
        let n = picked.len() as f64;
        let sp: Vec<f64> = picked.iter().filter_map(|r| r.speed_mbps).collect();
        state.runs.push(RunPoint {
            t,
            started,
            mode,
            stable: stable_n,
            avg_ms: picked.iter().map(|r| r.latency_ms).sum::<f64>() / n,
            best_ms: picked
                .iter()
                .map(|r| r.latency_ms)
                .fold(f64::INFINITY, f64::min),
            avg_speed: (!sp.is_empty()).then(|| sp.iter().sum::<f64>() / sp.len() as f64),
            secs: t0.elapsed().as_secs_f64(),
        });
        let extra = state.runs.len().saturating_sub(RUN_POINTS);
        state.runs.drain(..extra);
    }

    // 可用但没进决赛的地址也带上（没做复测和测速），方便在结果表里查看
    finals.extend(extras);
    let result = RunResult {
        started,
        secs: t0.elapsed().as_secs_f64(),
        mode,
        verify_host: host,
        network: net,
        warnings,
        stats,
        rows: finals,
        sources: fetched.iter().map(|f| f.status.clone()).collect(),
        colos,
    };
    // 保留上一次的完整结果，再写入本次的最新结果
    state.archive_last(dir, started)?;
    state.last = Some(result.clone());
    state.save(dir)?;
    rep.info(format!(
        "完成：{} 个达标，用时 {:.0} 秒",
        stable_n, result.secs
    ));
    Ok(result)
}
