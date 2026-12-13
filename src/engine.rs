//! 引擎：候选汇总 → TCP 延迟 → 可用性与机房 → 决赛复测 → 测速 → 评分，并维护各网络的历史。
//!
//! 一个阶段一个模块：`ctx`（准备）→ `candidates` → `tcp` → `verify` → `finals` → `speed` →
//! `score` → `archive`。全程共享的东西放在 `Ctx` 里；各阶段的产物通过参数和返回值交接：
//! `Candidates` → `TcpPass` → `Verified` → `Finalists` → `RunResult`。
mod archive;
mod candidates;
mod ctx;
mod finals;
mod score;
mod speed;
mod tcp;
mod util;
mod verify;

pub use score::score;

use crate::config::{Config, DataDir, Source};
use crate::model::{Reporter, RunResult};
use anyhow::Result;

/// 扫描方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// 有该网络的历史就复测，没有就全量扫。
    #[default]
    Auto,
    Full,
    Quick,
}

#[derive(Debug, Clone, Default)]
pub struct RunOpts {
    pub mode: Mode,
    /// 忽略来源缓存有效期，全部重新抓取。
    pub refresh_sources: bool,
    /// 全量扫时连「已知不可用」的段也重扫。
    pub rescan_all: bool,
    /// 手动指定网络名（不自动识别）。
    pub network: Option<String>,
}

/// 跑完整流程。命令行和网页界面都调用这里。
pub async fn run(
    dir: &DataDir,
    cfg: &Config,
    sources: &[Source],
    opts: &RunOpts,
    rep: &Reporter,
) -> Result<RunResult> {
    let mut cx = ctx::prepare(dir, cfg, sources, opts, rep).await?;
    let mut cands = candidates::gather(&mut cx).await?;
    let passed = tcp::probe(&mut cx, &cands.pool).await?;
    cx.too_low = passed.too_low;
    let verified = verify::run(&mut cx, &mut cands.pool, &cands.domains, passed.lat).await?;
    let mut fi = finals::select(&mut cx, verified.rows, verified.drows).await?;
    finals::confirm(&mut cx, &mut fi.rows).await?;
    finals::backfill(&mut cx, &mut fi).await?;
    speed::run(&mut cx, &mut fi.rows, fi.n_ip, None).await?;
    // 设了速度下限时测速还会淘汰一批：不够数就再补测、再测速一次。
    // 过下限的不到一半说明下限对这个网络太高，补测只会白白拖长时间。
    let stable_domains = fi.rows[fi.n_ip..].iter().filter(|r| r.stable).count();
    let ip_slots = cx.cfg.total - cx.cfg.domain_slots().min(stable_domains);
    let fast = fi.rows[..fi.n_ip].iter().filter(|r| r.stable).count();
    if cx.cfg.min_speed_mbps > 0.0
        && fast * 2 >= ip_slots
        && finals::backfill(&mut cx, &mut fi).await?
    {
        speed::run(&mut cx, &mut fi.rows, fi.n_ip, None).await?;
    }
    score::rank(&mut fi.rows, &cx.cfg);
    // 测速数量不少于输出条数：入选的地址都要有实测速度。
    // 补测后排名会变、可能换进没测过的，所以补到没有缺口为止；
    // 每个地址只测一次，最多把达标地址测完。
    if cx.full && cx.cfg.speed_count >= cx.cfg.total && !cx.speed_urls.is_empty() {
        loop {
            let missing: std::collections::HashSet<String> =
                crate::output::select(&fi.rows, &cx.cfg)
                    .iter()
                    .filter(|r| r.speed_mbps.is_none() && r.speed_err.is_none())
                    .map(|r| r.key())
                    .collect();
            if missing.is_empty() {
                break;
            }
            speed::run(&mut cx, &mut fi.rows, fi.n_ip, Some(&missing)).await?;
            score::rescore(&mut fi.rows, &cx.cfg);
        }
    }
    archive::finish(cx, fi, verified.colos)
}
