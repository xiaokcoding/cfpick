//! 一次运行的共享状态 `Ctx`，以及准备阶段（阶段 0）：校验参数、识别网络、抓取来源、加载该网络的历史。
use super::{Mode, RunOpts};
use crate::config::{now, Config, DataDir, Source};
use crate::model::{NetInfo, Reporter, RunMode, Stats};
use crate::netinfo;
use crate::probe::{Prober, SpeedUrl};
use crate::sources::{fetch_all, Fetched};
use crate::store::NetState;
use anyhow::{bail, Result};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// 全程共享的东西：输入、进度上报、该网络的历史、统计。阶段自己的产物通过参数和返回值交接，不放这里。
pub(super) struct Ctx<'a> {
    pub dir: &'a DataDir,
    pub opts: &'a RunOpts,
    pub rep: &'a Reporter,
    /// 清洗过的配置副本，本次运行内不再变。
    pub cfg: Config,
    /// 带着本次绑定（测试时还带重定向）的探测器。
    pub prober: Prober,
    /// 验证用的域名；没填自定义域名时是测速站。
    pub host: String,
    /// 主端口。
    pub port0: u16,
    pub started: u64,
    pub t0: Instant,
    /// 抓完来源那一刻的时间戳：段状态、测过的 IP、走势点都记它。
    pub t: u64,
    /// TCP 握手超时。
    pub tcp_to: Duration,
    /// 全量扫描；false 是日常复测。
    pub full: bool,
    pub mode: RunMode,
    pub net: NetInfo,
    pub fetched: Vec<Fetched>,
    /// 这个网络的历史（段状态、优胜者），运行中一直在更新。
    pub state: NetState,
    pub stats: Stats,
    pub warnings: Vec<String>,
    /// 主 / 备用测速地址；测速阶段会按可用性重排。
    pub speed_urls: Vec<SpeedUrl>,
    /// TCP 阶段因延迟低于下限被丢弃的候选数，失败提示里要用。
    pub too_low: usize,
}

/// 阶段 0：校验参数，并行识别网络、检测代理、抓取来源，加载该网络的历史并决定全量扫还是日常复测。
/// `redirect` 是测试用的：把所有探测连接重定向到这个地址。
pub(super) async fn prepare<'a>(
    dir: &'a DataDir,
    cfg: &Config,
    sources: &[Source],
    opts: &'a RunOpts,
    rep: &'a Reporter,
    redirect: Option<SocketAddr>,
) -> Result<Ctx<'a>> {
    let t0 = Instant::now();
    let started = now();
    let mut cfg = cfg.clone();
    cfg.sanitize();
    let host = cfg.verify_host().to_string();
    let port0 = cfg.ports[0];
    let mut warnings: Vec<String> = vec![];
    let mut speed_urls: Vec<SpeedUrl> = vec![];
    for u in std::iter::once(&cfg.speed_url).chain(cfg.speed_urls_extra.iter()) {
        match SpeedUrl::parse(u) {
            Ok(x) => speed_urls.push(x),
            Err(e) => warnings.push(format!("测速地址 {u} 无效：{e}")),
        }
    }
    if speed_urls.is_empty() {
        warnings.push("没有可用的测速地址，本次不测速。".into());
    }
    if let Err(e) = crate::sources::check_fetch_proxy(&cfg) {
        bail!("{e}");
    }
    // 探测器携带本次运行的绑定，没有进程级状态
    let prober = match Prober::new().with_bind(&cfg.bind) {
        Ok(p) => p,
        Err(e) => bail!("「强制直连」设置无效：{e}"),
    };
    let prober = match redirect {
        Some(a) => prober.with_redirect(a),
        None => prober,
    };
    if !cfg.bind.is_empty() {
        rep.info(format!("强制直连：探测连接绑定到 {}", cfg.bind));
    }
    if cfg.domain.is_empty() {
        warnings.push(format!(
            "还没有填写你的自定义域名，暂用 {host} 做验证。少数 IP 对它可用、对你的域名不可用，请在页面顶部（或用 --domain）填上域名。"
        ));
    }

    // 网络识别、代理检测、来源抓取（并行）
    rep.info("识别当前网络并抓取来源…");
    let (net, proxy_warn, fetched) = {
        let preparation = async {
            tokio::join!(
                async {
                    match &opts.network {
                        Some(n) => NetInfo {
                            id: n.clone(),
                            name: n.clone(),
                            ..Default::default()
                        },
                        None => netinfo::identify(dir, &prober, !cfg.bind.is_empty()).await,
                    }
                },
                netinfo::detect_proxy(&cfg.domain, &prober),
                fetch_all(sources, &cfg, dir, rep, opts.refresh_sources)
            )
        };
        tokio::pin!(preparation);
        let mut cancel_check = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                result = &mut preparation => break result,
                _ = cancel_check.tick() => {
                    if rep.cancelled() {
                        bail!("已取消");
                    }
                }
            }
        }
    };
    let mut net = net;
    if opts.network.is_none() && !cfg.bind.is_empty() {
        net.id = format!("{}|bind:{}", net.id, cfg.bind);
        net.name = format!("{}（绑定 {}）", net.name, cfg.bind);
    }
    rep.send(crate::model::Event::Network(net.clone()));
    for w in &proxy_warn {
        rep.warn(w.clone());
    }
    warnings.extend(proxy_warn);
    let failed: Vec<&str> = fetched
        .iter()
        .filter(|f| f.status.state.is_bad())
        .map(|f| f.source.name.as_str())
        .collect();
    let ok_count = fetched.iter().filter(|f| !f.items.is_empty()).count();
    rep.info(format!(
        "来源：{} 个有数据，{} 个抓取失败{}",
        ok_count,
        failed.len(),
        if failed.is_empty() {
            String::new()
        } else {
            format!("（{}）", failed.join("、"))
        }
    ));

    let mut state = NetState::load(dir, &net);
    // 段状态只对「这个域名 + 这个主端口」成立
    let probe_key = if port0 == 443 {
        host.clone()
    } else {
        format!("{host}:{port0}")
    };
    let speed_key = format!(
        "http1-v3/{} {}",
        cfg.speed_secs,
        std::iter::once(&cfg.speed_url)
            .chain(cfg.speed_urls_extra.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    );
    if state.speed_url != speed_key {
        for r in state.good.iter_mut() {
            r.clear_speed();
        }
        state.speed_url = speed_key;
    }
    if state.verify_host != probe_key {
        if !state.verify_host.is_empty() {
            rep.info("验证域名或主端口变了，该网络的历史作废，重新全量扫。");
        }
        state.segs.clear();
        state.good.clear();
        state.seen.clear();
        state.last_full = 0;
        state.cursor = 0;
        state.verify_host = probe_key.clone();
    }
    let full = match opts.mode {
        Mode::Full => true,
        Mode::Quick => false,
        Mode::Auto => !state.has_history(),
    };
    let mode = if full { RunMode::Full } else { RunMode::Quick };
    rep.send(crate::model::Event::Started { mode });
    rep.info(format!(
        "网络：{}，出口 {}。本次：{}",
        net.name,
        if net.ip.is_empty() { "未知" } else { &net.ip },
        if full {
            "全量扫描"
        } else {
            "日常复测（上次优胜者 + 新候选 + 小部分旧段补扫）"
        }
    ));

    let tcp_to = Duration::from_millis((cfg.max_latency_ms * 1.5).clamp(600.0, 2000.0) as u64);
    Ok(Ctx {
        dir,
        opts,
        rep,
        cfg,
        prober,
        host,
        port0,
        started,
        t0,
        t: now(),
        tcp_to,
        full,
        mode,
        net,
        fetched,
        state,
        stats: Stats::default(),
        warnings,
        speed_urls,
        too_low: 0,
    })
}
