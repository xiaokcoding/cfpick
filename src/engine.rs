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
use std::net::SocketAddr;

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
    pipeline(dir, cfg, sources, opts, rep, None).await
}

/// 测试专用：把所有探测连接重定向到本地模拟服务。
#[cfg(test)]
async fn run_redirected(
    dir: &DataDir,
    cfg: &Config,
    sources: &[Source],
    opts: &RunOpts,
    rep: &Reporter,
    redirect: SocketAddr,
) -> Result<RunResult> {
    pipeline(dir, cfg, sources, opts, rep, Some(redirect)).await
}

/// `redirect`：测试用，把所有探测连接重定向到这个地址；正常运行传 `None`。
async fn pipeline(
    dir: &DataDir,
    cfg: &Config,
    sources: &[Source],
    opts: &RunOpts,
    rep: &Reporter,
    redirect: Option<SocketAddr>,
) -> Result<RunResult> {
    let mut cx = ctx::prepare(dir, cfg, sources, opts, rep, redirect).await?;
    let mut cands = candidates::gather(&mut cx).await?;
    let passed = tcp::probe(&mut cx, &cands.pool).await?;
    cx.too_low = passed.too_low;
    let verified = verify::run(&mut cx, &mut cands.pool, &cands.domains, passed.lat).await?;
    let mut fi = finals::select(&mut cx, verified.rows, verified.drows).await?;
    finals::confirm(&mut cx, &mut fi.rows).await?;
    speed::run(&mut cx, &mut fi.rows, fi.n_ip).await?;
    score::rank(&mut fi.rows, &cx.cfg);
    archive::finish(cx, fi, verified.colos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::model::{NetInfo, Reporter, RunMode};
    use crate::store::NetState;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// 本地模拟 Cloudflare 边缘：mode 0 回 /cdn-cgi/trace，1 回 403。
    async fn fake_edge() -> (SocketAddr, std::sync::Arc<std::sync::atomic::AtomicU8>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let mode = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
        let m = mode.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let m = m.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    // 只握手不发数据的（TCP 延迟测试）：对方一关就结束
                    let n = match tokio::time::timeout(Duration::from_secs(1), s.read(&mut buf))
                        .await
                    {
                        Ok(Ok(n)) => n,
                        _ => return,
                    };
                    if n == 0 {
                        return;
                    }
                    let body = if m.load(Ordering::SeqCst) == 1 {
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nfl=1\nip=1.2.3.4\ncolo=HKG\n"
                    };
                    let _ = s.write_all(body.as_bytes()).await;
                });
            }
        });
        (addr, mode)
    }

    /// 每个测试用自己的数据目录，互不干扰，可以并行跑。
    fn temp_dir(name: &str) -> DataDir {
        let tmp = std::env::temp_dir().join(format!("cfpick-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        DataDir::resolve(Some(tmp)).unwrap()
    }

    /// 手动导入一个走非加密端口的地址：不需要 TLS，模拟边缘直接就能回 trace；不测速。
    async fn scan_once(dir: &DataDir, mode: Mode, edge: SocketAddr) -> Result<RunResult> {
        let mut cfg = Config {
            manual: vec!["1.2.3.4:80".into()],
            speed_url: String::new(),
            speed_urls_extra: vec![],
            ..Default::default()
        };
        cfg.sanitize();
        let opts = RunOpts {
            mode,
            network: Some("test-net".into()),
            ..Default::default()
        };
        run_redirected(dir, &cfg, &[], &opts, &Reporter::new(), edge).await
    }

    fn state_of(dir: &DataDir) -> NetState {
        NetState::load(
            dir,
            &NetInfo {
                id: "test-net".into(),
                ..Default::default()
            },
        )
    }

    #[tokio::test]
    async fn full_scan_then_failure_keeps_last_result() {
        let dir = temp_dir("e2e");
        let (edge, mode) = fake_edge().await;

        // 第一轮：通过验证，进入结果
        let r = scan_once(&dir, Mode::Full, edge).await.unwrap();
        let hit = r
            .rows
            .iter()
            .find(|x| x.address == "1.2.3.4")
            .expect("手动导入的地址应该在结果里");
        assert_eq!((hit.port, hit.colo.as_str(), hit.stable), (80, "HKG", true));
        assert_eq!(r.mode, RunMode::Full);
        assert_eq!(
            (r.stats.candidates, r.stats.tcp_ok, r.stats.verified),
            (1, 1, 1)
        );

        // 第二轮：验证被拒，本次失败，上次结果原样保留
        mode.store(1, Ordering::SeqCst);
        assert!(scan_once(&dir, Mode::Full, edge).await.is_err());
        let st = state_of(&dir);
        assert_eq!(st.last.as_ref().map(|l| l.rows.len()), Some(r.rows.len()));
        assert_eq!(st.last.as_ref().map(|l| l.started), Some(r.started));

        let _ = std::fs::remove_dir_all(dir.path());
    }

    #[tokio::test]
    async fn rerun_with_history_goes_quick_and_keeps_winners() {
        let dir = temp_dir("quick");
        let (edge, mode) = fake_edge().await;

        // 第一次没有历史：全量扫描
        let first = scan_once(&dir, Mode::Auto, edge).await.unwrap();
        assert_eq!(first.mode, RunMode::Full);

        // 第二次有历史：自动走日常复测，上次的优胜者（手动导入的地址）被重测并仍在结果里
        let second = scan_once(&dir, Mode::Auto, edge).await.unwrap();
        assert_eq!(second.mode, RunMode::Quick);
        let hit = second
            .rows
            .iter()
            .find(|x| x.address == "1.2.3.4")
            .expect("优胜者应被复测");
        assert!(hit.stable);
        assert_eq!(hit.streak, 2, "连续两次达标");

        // 验证被拒时日常复测失败：不覆盖上次的结果，也不记走势
        mode.store(1, Ordering::SeqCst);
        assert!(scan_once(&dir, Mode::Auto, edge).await.is_err());
        let st = state_of(&dir);
        assert_eq!(st.last.as_ref().map(|l| l.started), Some(second.started));
        assert_eq!(st.runs.len(), 2);

        let _ = std::fs::remove_dir_all(dir.path());
    }

    #[tokio::test]
    async fn forced_quick_still_tests_manual_items() {
        // 没有历史却指定日常复测：手动导入的条目照测，结果里仍标为日常复测
        let dir = temp_dir("forced-quick");
        let (edge, _mode) = fake_edge().await;
        let r = scan_once(&dir, Mode::Quick, edge).await.unwrap();
        assert_eq!(r.mode, RunMode::Quick);
        assert!(r.rows.iter().any(|x| x.address == "1.2.3.4" && x.stable));
        let _ = std::fs::remove_dir_all(dir.path());
    }

    #[test]
    fn mode_from_request() {
        // 网页界面发来的是 auto / quick / full
        assert_eq!(
            serde_json::from_str::<Mode>("\"auto\"").unwrap(),
            Mode::Auto
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"quick\"").unwrap(),
            Mode::Quick
        );
        assert_eq!(
            serde_json::from_str::<Mode>("\"full\"").unwrap(),
            Mode::Full
        );
        assert!(serde_json::from_str::<Mode>("\"everything\"").is_err());
    }
}
