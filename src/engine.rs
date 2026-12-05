//! 引擎：候选汇总 → TCP 延迟 → 可用性与机房 → 决赛复测 → 测速 → 评分，并维护各网络的历史。
use crate::config::{now, Category, Config, DataDir, Source};
use crate::model::{colo_cc, ColoStat, Kind, NetInfo, Reporter, Row, RunPoint, RunResult, Stats};
use crate::netinfo;
use crate::output::make_label;
use crate::probe::{is_plain, tcp_ping, Prober, SpeedUrl, Trace};
use crate::sources::{fetch_all, parse_item, Fetched, Item};
use crate::store::{NetState, Seg, SEG_BLOCKED, SEG_DEAD, SEG_OK};
use anyhow::{bail, Result};
use futures::stream::{self, StreamExt};
use ipnet::{IpNet, Ipv4Net};
use rand::seq::SliceRandom;
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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

const V6_SAMPLES: usize = 400;
const SPEED_FRESH_SECS: u64 = 24 * 3600;
const QUICK_SPEED_TESTS: usize = 6;
const CONFIRM_PINGS: usize = 3;
/// 抖动达到这个值（毫秒）记 0 分。
const JITTER_BAD_MS: f64 = 50.0;
/// TLS + HTTP 首字节大约是 TCP 握手的几倍，用来把首字节延迟折算到同一把尺上。
const HTTP_FACTOR: f64 = 4.0;
/// 指定地区时，日常复测最多重测多少个已知在这些机房的段。
const REGION_SEGS: usize = 1500;
/// 结果里最多附带多少个「可用但没进决赛」的地址。
const EXTRA_ROWS: usize = 500;
/// 走势图保留最近多少次运行。
const RUN_POINTS: usize = 200;

#[derive(Debug, Clone)]
struct Cand {
    kind: Kind,
    sources: Vec<String>,
    /// 官方段抽样时所属的 /24。
    seg: Option<String>,
    official: bool,
    /// 只因为是某个优选域名的解析结果才参测，不单独出行。
    only_domain: bool,
    unstable_seg: bool,
    /// 来源指定的端口（仅用于 CF 网段之外的 IP，它们通常只开这一个端口）。
    port: Option<u16>,
}

#[derive(Debug, Clone)]
struct DomainCand {
    name: String,
    label: String,
    source: String,
    ips: Vec<IpAddr>,
}

fn seg_key(ip: Ipv4Addr) -> String {
    let o = ip.octets();
    format!("{}.{}.{}", o[0], o[1], o[2])
}

/// 机房是否在指定地区内（地区可以是机房代码或国家/地区代码；没指定则都算）。
fn region_match(regions: &[String], colo: &str) -> bool {
    regions.is_empty() || {
        let cc = colo_cc(colo);
        regions.iter().any(|r| r == colo || *r == cc)
    }
}

fn seg_of(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(a) => seg_key(a),
        IpAddr::V6(a) => {
            let s = a.segments();
            format!("{:x}:{:x}:{:x}", s[0], s[1], s[2])
        }
    }
}

fn random_host(net: Ipv4Net) -> Ipv4Addr {
    let base = u32::from(net.network());
    Ipv4Addr::from(base + rand::thread_rng().gen_range(1..=254))
}

fn random_v6(net: &ipnet::Ipv6Net) -> Ipv6Addr {
    let base = u128::from(net.network());
    let host_bits = 128 - net.prefix_len() as u32;
    let r: u128 = rand::thread_rng().gen();
    let mask = if host_bits >= 128 {
        u128::MAX
    } else {
        (1u128 << host_bits) - 1
    };
    Ipv6Addr::from(base | (r & mask))
}

/// 带进度上报和取消的并发执行。
async fn par<T, R, F, Fut>(
    items: Vec<T>,
    conc: usize,
    rep: &Reporter,
    stage: (&str, &str),
    f: F,
    passed: impl Fn(&R) -> bool,
) -> Result<Vec<(T, R)>>
where
    T: Clone,
    F: Fn(T) -> Fut,
    Fut: Future<Output = R>,
{
    let total = items.len();
    let mut out = Vec::with_capacity(total);
    let mut ok = 0usize;
    rep.stage(stage.0, stage.1, 0, total, 0, total == 0);
    if total == 0 {
        return Ok(out);
    }
    let mut st = stream::iter(items.into_iter().map(|x| {
        let fut = f(x.clone());
        async move { (x, fut.await) }
    }))
    .buffer_unordered(conc.max(1));
    let mut last = Instant::now();
    while let Some((x, r)) = st.next().await {
        if rep.cancelled() {
            bail!("已取消");
        }
        if passed(&r) {
            ok += 1;
        }
        out.push((x, r));
        if last.elapsed() > Duration::from_millis(200) {
            rep.stage(stage.0, stage.1, out.len(), total, ok, false);
            last = Instant::now();
        }
    }
    rep.stage(stage.0, stage.1, total, total, ok, true);
    Ok(out)
}

struct Pool {
    cands: HashMap<IpAddr, Cand>,
}

impl Pool {
    fn add(
        &mut self,
        ip: IpAddr,
        kind: Kind,
        source: &str,
        seg: Option<String>,
        official: bool,
        only_domain: bool,
    ) {
        let e = self.cands.entry(ip).or_insert_with(|| Cand {
            kind,
            sources: vec![],
            seg: None,
            official,
            only_domain,
            unstable_seg: false,
            port: None,
        });
        if !e.sources.iter().any(|s| s == source) && !source.is_empty() {
            e.sources.push(source.to_string());
        }
        if seg.is_some() {
            e.seg = seg;
        }
        if !only_domain && e.only_domain {
            e.only_domain = false;
            e.kind = kind;
        }
        // 第三方 / 手动来源比「官方段抽样」更具体，优先显示
        if e.kind == Kind::Official && kind != Kind::Official && !only_domain {
            e.kind = kind;
        }
    }
}

pub async fn run(
    dir: &DataDir,
    cfg: &Config,
    sources: &[Source],
    opts: &RunOpts,
    rep: &Reporter,
) -> Result<RunResult> {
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
    if let Err(e) = crate::probe::set_bind(&cfg.bind) {
        bail!("「强制直连」设置无效：{e}");
    }
    if !cfg.bind.is_empty() {
        rep.info(format!("强制直连：探测连接绑定到 {}", cfg.bind));
    }
    if cfg.domain.is_empty() {
        warnings.push(format!(
            "还没有填写你的自定义域名，暂用 {host} 做验证。少数 IP 对它可用、对你的域名不可用，请在页面顶部（或用 --domain）填上域名。"
        ));
    }

    // ── 0. 网络识别、代理检测、来源抓取（并行） ──
    rep.info("识别当前网络并抓取来源…");
    let (net, proxy_warn, fetched) = tokio::join!(
        async {
            match &opts.network {
                Some(n) => NetInfo {
                    id: n.clone(),
                    name: n.clone(),
                    ..Default::default()
                },
                None => netinfo::identify().await,
            }
        },
        netinfo::detect_proxy(&cfg.domain),
        fetch_all(sources, &cfg, dir, rep, opts.refresh_sources)
    );
    rep.send(crate::model::Event::Network(net.clone()));
    for w in &proxy_warn {
        rep.warn(w.clone());
    }
    warnings.extend(proxy_warn);
    let failed: Vec<&str> = fetched
        .iter()
        .filter(|f| f.status.state == "failed" || f.status.state == "stale")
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
    let speed_key = std::iter::once(&cfg.speed_url)
        .chain(cfg.speed_urls_extra.iter())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if state.speed_url != speed_key {
        for r in state.good.iter_mut() {
            (r.speed_mbps, r.speed_err, r.speed_at) = (None, None, 0);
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
    let mode = if full { "full" } else { "quick" };
    rep.send(crate::model::Event::Started { mode: mode.into() });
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

    // ── 1. 汇总候选 ──
    let t = now();
    let recheck = cfg.dead_recheck_days * 86400;
    let mut stats = Stats::default();
    let mut pool = Pool {
        cands: HashMap::new(),
    };
    let mut domains: Vec<DomainCand> = vec![];

    let mut official_nets: Vec<IpNet> = vec![];
    for f in fetched
        .iter()
        .filter(|f| f.source.category == Category::Official)
    {
        for i in &f.items {
            if let Item::Net(n) = i {
                official_nets.push(*n);
            }
        }
    }
    let in_official = |ip: IpAddr| official_nets.iter().any(|n| n.contains(&ip));

    // 官方 v4 段：每个 /24 抽一个
    let mut all_segs: Vec<Ipv4Net> = official_nets
        .iter()
        .filter_map(|n| match n {
            IpNet::V4(n) if n.prefix_len() <= 24 => Some(n.subnets(24).ok()?.collect::<Vec<_>>()),
            IpNet::V4(n) => Some(vec![Ipv4Net::new(n.network(), 24).ok()?.trunc()]),
            _ => None,
        })
        .flatten()
        .collect();
    all_segs.sort();
    all_segs.dedup();
    stats.segs_total = all_segs.len();
    let seg_skip = |state: &NetState, key: &str| {
        !opts.rescan_all
            && state
                .segs
                .get(key)
                .is_some_and(|s| s.s != SEG_OK && t.saturating_sub(s.t) < recheck)
    };
    let scan: Vec<Ipv4Net> = if full {
        all_segs.clone()
    } else if all_segs.is_empty() {
        vec![]
    } else {
        // 后台补扫：从游标开始取 1/N
        let n = all_segs.len().div_ceil(cfg.rescan_parts);
        let start = state.cursor % all_segs.len();
        state.cursor = (start + n) % all_segs.len();
        let mut v: Vec<Ipv4Net> = (0..n)
            .map(|i| all_segs[(start + i) % all_segs.len()])
            .collect();
        // 指定了地区：已知落在这些机房的段每次都重测，而不是只靠轮转补扫
        if !cfg.regions.is_empty() {
            let have: HashSet<Ipv4Net> = v.iter().copied().collect();
            v.extend(
                all_segs
                    .iter()
                    .filter(|s| {
                        !have.contains(s)
                            && state.segs.get(&seg_key(s.network())).is_some_and(|x| {
                                x.s == SEG_OK && !x.c.is_empty() && region_match(&cfg.regions, &x.c)
                            })
                    })
                    .take(REGION_SEGS)
                    .copied(),
            );
        }
        v
    };
    for s in scan {
        let key = seg_key(s.network());
        if seg_skip(&state, &key) {
            stats.segs_skipped_dead += 1;
            continue;
        }
        stats.segs_scanned += 1;
        pool.add(
            IpAddr::V4(random_host(s)),
            Kind::Official,
            "官方段",
            Some(key),
            true,
            false,
        );
    }
    // 官方 v6 段：随机抽样（仅全量扫且打开 IPv6 时）
    if full && cfg.ipv6 {
        let v6: Vec<ipnet::Ipv6Net> = official_nets
            .iter()
            .filter_map(|n| if let IpNet::V6(n) = n { Some(*n) } else { None })
            .collect();
        if !v6.is_empty() {
            for i in 0..V6_SAMPLES {
                pool.add(
                    IpAddr::V6(random_v6(&v6[i % v6.len()])),
                    Kind::Official,
                    "官方段v6",
                    None,
                    true,
                    false,
                );
            }
        }
    }

    // 第三方、反代、手动
    let manual = Fetched {
        source: Source {
            name: "手动导入".into(),
            category: Category::Third,
            url: String::new(),
            items: vec![],
            label: String::new(),
            method: String::new(),
            body: String::new(),
            ipv6: false,
            ttl_hours: 0.0,
            enabled: true,
            since: 0,
        },
        items: cfg.manual.iter().filter_map(|s| parse_item(s)).collect(),
        ports: crate::sources::extract_ports(&cfg.manual.join("\n")),
        status: Default::default(),
    };
    let good_ips: HashSet<IpAddr> = state.good.iter().map(|r| r.ip).collect();
    let mut new_third = 0usize;
    for (is_manual, f) in fetched
        .iter()
        .map(|f| (false, f))
        .chain(std::iter::once((true, &manual)))
    {
        let cat = f.source.category;
        if cat == Category::Official {
            continue;
        }
        let kind = if is_manual {
            Kind::Manual
        } else if cat == Category::Proxy {
            Kind::Proxy
        } else {
            Kind::Third
        };
        for item in &f.items {
            if item.is_v6() && !cfg.ipv6 {
                continue;
            }
            match item {
                Item::Domain(d) => {
                    if !domains.iter().any(|x| &x.name == d) {
                        let label = if is_manual || f.source.label.is_empty() {
                            if is_manual {
                                d.clone()
                            } else {
                                f.source.name.clone()
                            }
                        } else {
                            f.source.label.clone()
                        };
                        domains.push(DomainCand {
                            name: d.clone(),
                            label,
                            source: f.source.name.clone(),
                            ips: vec![],
                        });
                    }
                }
                Item::Ip(ip) => {
                    if cat == Category::Domain {
                        continue;
                    }
                    let off = in_official(*ip);
                    if !off && !cfg.proxy && !is_manual {
                        continue;
                    }
                    // 日常复测：近期测过且没进优胜者的不重测
                    let key = ip.to_string();
                    if !full
                        && !is_manual
                        && !good_ips.contains(ip)
                        && state
                            .seen
                            .get(&key)
                            .is_some_and(|x| t.saturating_sub(*x) < recheck)
                    {
                        continue;
                    }
                    if !state.seen.contains_key(&key) {
                        new_third += 1;
                    }
                    pool.add(*ip, kind, &f.source.name, None, off, false);
                    if let (false, Some(p)) = (off, f.ports.get(ip)) {
                        if *p != port0 {
                            pool.cands.get_mut(ip).unwrap().port.get_or_insert(*p);
                        }
                    }
                }
                Item::Net(n) => {
                    if cat == Category::Domain {
                        continue;
                    }
                    let off = in_official(n.network());
                    if !is_manual && (off || !cfg.proxy || !full) {
                        // 官方段内的 CIDR 已被全量扫覆盖
                        continue;
                    }
                    match n {
                        IpNet::V4(n4) => {
                            if is_manual && n4.prefix_len() >= 24 {
                                for h in n4.hosts() {
                                    pool.add(IpAddr::V4(h), kind, &f.source.name, None, off, false);
                                }
                            } else if let Ok(subs) = n4.subnets(24) {
                                for s in subs.take(1024) {
                                    pool.add(
                                        IpAddr::V4(random_host(s)),
                                        kind,
                                        &f.source.name,
                                        None,
                                        off,
                                        false,
                                    );
                                }
                            }
                        }
                        IpNet::V6(n6) => {
                            for _ in 0..8 {
                                pool.add(
                                    IpAddr::V6(random_v6(n6)),
                                    kind,
                                    &f.source.name,
                                    None,
                                    off,
                                    false,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    // 上次的优胜者
    let (mut cur_ips, mut cur_nets): (HashSet<IpAddr>, Vec<IpNet>) = Default::default();
    for f in fetched.iter().chain(std::iter::once(&manual)) {
        if f.source.category == Category::Official || f.source.category == Category::Domain {
            continue;
        }
        for i in &f.items {
            match i {
                Item::Ip(ip) => {
                    cur_ips.insert(*ip);
                }
                Item::Net(n) => cur_nets.push(*n),
                Item::Domain(_) => {}
            }
        }
    }
    let listed = |ip: IpAddr| cur_ips.contains(&ip) || cur_nets.iter().any(|n| n.contains(&ip));
    let hist: HashMap<String, Row> = state
        .good
        .iter()
        .map(|r| (r.address.clone(), r.clone()))
        .collect();
    let mut winners = 0usize;
    for r in state
        .good
        .iter()
        .filter(|r| r.kind != Kind::Domain)
        .take(cfg.quick_top)
    {
        if (r.ip.is_ipv6() && !cfg.ipv6) || (r.proxy && !cfg.proxy) {
            continue;
        }
        // 来源被停用或手动条目被删掉后，它带来的优胜者不再复测（官方段内的 IP 本来就在扫描范围里）
        if !in_official(r.ip) && !listed(r.ip) {
            continue;
        }
        winners += 1;
        let off = in_official(r.ip);
        pool.add(r.ip, r.kind, "", None, off, false);
        if let Some(c) = pool.cands.get_mut(&r.ip) {
            for s in &r.sources {
                if !c.sources.contains(s) {
                    c.sources.push(s.clone());
                }
            }
            c.unstable_seg |= r.unstable_seg;
            if !off && r.port != port0 {
                c.port.get_or_insert(r.port);
            }
        }
    }

    // 解析优选域名
    let resolved = par(
        domains.clone(),
        32,
        rep,
        ("resolve", "解析优选域名"),
        |d| async move {
            match tokio::time::timeout(
                Duration::from_secs(4),
                tokio::net::lookup_host((d.name.clone(), 443)),
            )
            .await
            {
                Ok(Ok(a)) => a.map(|x| x.ip()).collect::<Vec<_>>(),
                _ => vec![],
            }
        },
        |r: &Vec<IpAddr>| !r.is_empty(),
    )
    .await?;
    domains.clear();
    for (mut d, mut ips) in resolved {
        ips.retain(|ip| (cfg.ipv6 || ip.is_ipv4()) && crate::sources::ip_global(*ip));
        ips.sort();
        ips.dedup();
        ips.truncate(8);
        for ip in &ips {
            pool.add(*ip, Kind::Domain, &d.source, None, in_official(*ip), true);
        }
        d.ips = ips;
        domains.push(d);
    }

    // 强制直连填的是 IP 时只能测同一 IP 版本的候选；另一版本直接不测，免得被记成「不通」
    if let Ok(b) = cfg.bind.parse::<IpAddr>() {
        let before = pool.cands.len();
        pool.cands.retain(|ip, _| ip.is_ipv4() == b.is_ipv4());
        for d in domains.iter_mut() {
            d.ips.retain(|ip| ip.is_ipv4() == b.is_ipv4());
        }
        if pool.cands.len() != before {
            rep.info(format!(
                "强制直连绑定的是 IPv{} 地址，跳过 {} 个另一 IP 版本的候选",
                if b.is_ipv4() { 4 } else { 6 },
                before - pool.cands.len()
            ));
        }
    }
    stats.candidates = pool.cands.len();
    rep.info(format!(
        "候选共 {} 个：官方段抽样 {}（跳过已知不可用 {}），上次优胜者 {}，第三方/反代新候选 {}，优选域名 {} 个",
        stats.candidates,
        stats.segs_scanned,
        stats.segs_skipped_dead,
        winners,
        new_third,
        domains.len()
    ));
    if stats.candidates == 0 {
        bail!("没有任何候选：请检查来源是否都抓取失败，或网络是否可用");
    }

    // ── 2. TCP 握手：连通与延迟 ──
    let tcp_to = Duration::from_millis((cfg.max_latency_ms * 1.5).clamp(600.0, 2000.0) as u64);
    let port_of: HashMap<IpAddr, u16> = pool
        .cands
        .iter()
        .filter_map(|(ip, c)| c.port.map(|p| (*ip, p)))
        .collect();
    let pport = |ip: &IpAddr| port_of.get(ip).copied().unwrap_or(port0);
    let mut ips: Vec<IpAddr> = pool.cands.keys().copied().collect();
    ips.shuffle(&mut rand::thread_rng());
    let tcp = par(
        ips,
        cfg.concurrency,
        rep,
        ("tcp", "连通与延迟"),
        |ip| {
            let addr = SocketAddr::new(ip, pport(&ip));
            async move {
                let a = tcp_ping(addr, tcp_to).await;
                let b = tcp_ping(addr, tcp_to).await;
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
    let mut lat: HashMap<IpAddr, (f64, f64)> = HashMap::new();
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
                    state.segs.insert(
                        k.clone(),
                        Seg {
                            s: SEG_DEAD,
                            t,
                            c: String::new(),
                        },
                    );
                }
            }
        }
        if c.seg.is_none() {
            state.seen.insert(ip.to_string(), t);
        }
    }
    stats.tcp_ok = lat.len();
    if too_low > 0 {
        let w = format!(
            "有 {too_low} 个候选的延迟低于下限 {} ms，已丢弃。如果你没有开代理，说明下限设得太高了。",
            cfg.min_latency_ms
        );
        rep.warn(w.clone());
        warnings.push(w);
    }
    if lat.is_empty() {
        bail!(
            "所有候选的 TCP {port0} 端口都不通，或延迟都不在 {}~{} ms 之间{}",
            cfg.min_latency_ms,
            cfg.max_latency_ms,
            if cfg.bind.is_empty() {
                ""
            } else {
                "。请确认「强制直连」填的网卡能上网"
            }
        );
    }

    // ── 3. TLS + HTTP：可用性与机房 ──
    let prober = Prober::new();
    let vconc = (cfg.concurrency / 2).clamp(8, 150);
    let vto = Duration::from_secs(4);
    let verify = |ip: IpAddr, twice: bool| {
        let prober = prober.clone();
        let host = host.clone();
        let addr = SocketAddr::new(ip, pport(&ip));
        async move {
            let r = prober.verify(addr, &host, vto).await?;
            if twice {
                // 反代 IP：再验一次，证书和可用性都要稳定
                prober.verify(addr, &host, vto).await?;
            }
            Ok::<Trace, String>(r)
        }
    };
    let targets: Vec<IpAddr> = lat.keys().copied().collect();
    let ver = par(
        targets,
        vconc,
        rep,
        ("verify", "可用性与机房"),
        |ip| verify(ip, !pool.cands[&ip].official),
        |r: &Result<Trace, String>| r.is_ok(),
    )
    .await?;
    let mut traces: HashMap<IpAddr, Trace> = HashMap::new();
    let mut recheck_segs: Vec<(String, Ipv4Net)> = vec![];
    let mut fail_reasons: HashMap<String, usize> = HashMap::new();
    for (ip, r) in ver {
        let c = &pool.cands[&ip];
        match r {
            Ok(tr) => {
                if let Some(k) = &c.seg {
                    state.segs.insert(
                        k.clone(),
                        Seg {
                            s: SEG_OK,
                            t,
                            c: tr.colo.clone(),
                        },
                    );
                }
                traces.insert(ip, tr);
            }
            Err(e) => {
                *fail_reasons.entry(e).or_default() += 1;
                if let (Some(k), IpAddr::V4(a)) = (&c.seg, ip) {
                    if let Ok(n) = Ipv4Net::new(a, 24) {
                        recheck_segs.push((k.clone(), n.trunc()));
                    }
                }
            }
        }
    }
    if !fail_reasons.is_empty() {
        let mut v: Vec<_> = fail_reasons.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        let s: Vec<String> = v.iter().take(4).map(|(k, n)| format!("{k} ×{n}")).collect();
        rep.info(format!("TCP 通但验证不过的原因：{}", s.join("，")));
    }

    // 「TCP 通但不可用」的段内一致率低：多抽两个 IP 确认，都通过才当作可用（标为不稳定段）
    if !recheck_segs.is_empty() {
        let extra: Vec<(String, IpAddr)> = recheck_segs
            .iter()
            .flat_map(|(k, n)| (0..2).map(move |_| (k.clone(), IpAddr::V4(random_host(*n)))))
            .collect();
        let res = par(
            extra,
            vconc,
            rep,
            ("recheck", "不稳定段复核"),
            |(_, ip)| {
                let v = verify(ip, false);
                async move {
                    let l = tcp_ping(SocketAddr::new(ip, port0), tcp_to).await?;
                    v.await.ok().map(|tr| (l, tr))
                }
            },
            |r: &Option<(f64, Trace)>| r.is_some(),
        )
        .await?;
        let mut by_seg: HashMap<String, Vec<(IpAddr, f64, Trace)>> = HashMap::new();
        for ((k, ip), r) in res {
            let e = by_seg.entry(k).or_default();
            if let Some((l, tr)) = r {
                e.push((ip, l, tr));
            }
        }
        for (k, oks) in by_seg {
            if oks.len() >= 2 {
                state.segs.insert(
                    k.clone(),
                    Seg {
                        s: SEG_OK,
                        t,
                        c: oks[0].2.colo.clone(),
                    },
                );
                for (ip, l, tr) in oks {
                    if l <= cfg.max_latency_ms && l >= cfg.min_latency_ms {
                        pool.add(ip, Kind::Official, "官方段", Some(k.clone()), true, false);
                        pool.cands.get_mut(&ip).unwrap().unstable_seg = true;
                        lat.insert(ip, (l, 0.0));
                        traces.insert(ip, tr);
                    }
                }
            } else {
                state.segs.insert(
                    k,
                    Seg {
                        s: SEG_BLOCKED,
                        t,
                        c: String::new(),
                    },
                );
            }
        }
    }

    // 好段深挖：延迟最低的若干个 /24 段整段测一遍
    if cfg.dig_segs > 0 {
        let mut best: HashMap<String, (f64, Ipv4Addr)> = HashMap::new();
        for (ip, tr) in &traces {
            let IpAddr::V4(a) = ip else { continue };
            if !pool.cands[ip].official || !region_match(&cfg.regions, &tr.colo) {
                continue;
            }
            let l = lat[ip].0;
            let e = best.entry(seg_key(*a)).or_insert((l, *a));
            if l < e.0 {
                *e = (l, *a);
            }
        }
        let mut segs: Vec<(String, (f64, Ipv4Addr))> = best.into_iter().collect();
        segs.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0));
        segs.truncate(cfg.dig_segs);
        let hosts: Vec<(String, IpAddr)> = segs
            .iter()
            .filter_map(|(k, (_, a))| Some((k, Ipv4Net::new(*a, 24).ok()?.trunc())))
            .flat_map(|(k, n)| n.hosts().map(move |h| (k.clone(), IpAddr::V4(h))))
            .filter(|(_, ip)| !pool.cands.contains_key(ip))
            .collect();
        let res = par(
            hosts,
            vconc,
            rep,
            ("dig", "好段深挖"),
            |(_, ip)| {
                let v = verify(ip, false);
                async move {
                    let addr = SocketAddr::new(ip, port0);
                    let a = tcp_ping(addr, tcp_to).await?;
                    let b = tcp_ping(addr, tcp_to).await.unwrap_or(a);
                    v.await.ok().map(|tr| (a.min(b), tr))
                }
            },
            |r: &Option<(f64, Trace)>| r.is_some(),
        )
        .await?;
        for ((k, ip), r) in res {
            if let Some((l, tr)) = r {
                if l <= cfg.max_latency_ms && l >= cfg.min_latency_ms {
                    pool.add(ip, Kind::Official, "好段深挖", Some(k), true, false);
                    lat.insert(ip, (l, 0.0));
                    traces.insert(ip, tr);
                }
            }
        }
    }

    // 机房分布：每个机房有多少可用 IP、最低延迟（不受「指定地区」影响，方便挑机房）
    let mut colo_map: HashMap<&str, (usize, f64)> = HashMap::new();
    for (ip, tr) in &traces {
        if pool.cands[ip].only_domain {
            continue;
        }
        let e = colo_map
            .entry(tr.colo.as_str())
            .or_insert((0, f64::INFINITY));
        e.0 += 1;
        e.1 = e.1.min(lat[ip].0);
    }
    let mut colos: Vec<ColoStat> = colo_map
        .into_iter()
        .map(|(c, (count, best_ms))| ColoStat {
            colo: c.to_string(),
            cc: colo_cc(c),
            count,
            best_ms,
        })
        .collect();
    colos.sort_by(|a, b| a.best_ms.total_cmp(&b.best_ms));

    // 本机出口 IP：官方段 trace 里出现最多的 ip=。反代 IP 的 trace 会是别的地址
    let egress = |v6: bool| -> Option<String> {
        let mut n: HashMap<&str, usize> = HashMap::new();
        for (ip, tr) in &traces {
            if ip.is_ipv6() == v6 && pool.cands[ip].official && !tr.ip.is_empty() {
                *n.entry(tr.ip.as_str()).or_default() += 1;
            }
        }
        n.into_iter().max_by_key(|x| x.1).map(|x| x.0.to_string())
    };
    let (eg4, eg6) = (egress(false), egress(true));
    let region_ok = |colo: &str, _cc: &str| region_match(&cfg.regions, colo);

    let mut rows: Vec<Row> = vec![];
    for (ip, tr) in &traces {
        let c = &pool.cands[ip];
        if c.only_domain {
            continue;
        }
        let eg = if ip.is_ipv6() { &eg6 } else { &eg4 };
        let proxy = !c.official
            && match eg {
                Some(e) => &tr.ip != e,
                None => true,
            };
        if proxy && !cfg.proxy {
            continue;
        }
        let cc = colo_cc(&tr.colo);
        if !region_ok(&tr.colo, &cc) {
            continue;
        }
        let (l, loss) = lat[ip];
        let prev = hist.get(&ip.to_string());
        let mut sources = c.sources.clone();
        if sources.is_empty() {
            sources.push(c.kind.zh().to_string());
        }
        rows.push(Row {
            address: ip.to_string(),
            ip: *ip,
            port: pport(ip),
            kind: if proxy && c.kind != Kind::Manual {
                Kind::Proxy
            } else if !proxy && c.kind == Kind::Proxy {
                Kind::Third
            } else {
                c.kind
            },
            proxy,
            colo: tr.colo.clone(),
            cc,
            latency_ms: l,
            loss,
            speed_mbps: prev.and_then(|p| p.speed_mbps),
            speed_err: prev.and_then(|p| p.speed_err.clone()),
            speed_at: prev.map(|p| p.speed_at).unwrap_or(0),
            sources,
            label: String::new(),
            score: 0.0,
            streak: prev.map(|p| p.streak).unwrap_or(0),
            stable: false,
            unstable_seg: c.unstable_seg,
            resolved: 0,
            resolved_ok: 0,
            jitter_ms: 0.0,
            http_ms: Some(tr.ms),
            extra: false,
            note: String::new(),
        });
    }
    // 域名：解析出的 IP 至少一半可用才算通过，取其中最快的一个代表它
    let mut drows: Vec<Row> = vec![];
    for d in &domains {
        let ok: Vec<(&IpAddr, &Trace)> = d
            .ips
            .iter()
            .filter_map(|ip| traces.get(ip).map(|t| (ip, t)))
            .collect();
        if ok.is_empty() || ok.len() * 2 < d.ips.len() {
            continue;
        }
        // 指定了地区时，域名解析到的可用 IP 必须全部落在这些地区
        if !ok.iter().all(|x| region_ok(&x.1.colo, &colo_cc(&x.1.colo))) {
            continue;
        }
        let best = ok
            .iter()
            .min_by(|a, b| lat[a.0].0.total_cmp(&lat[b.0].0))
            .unwrap();
        let avg = ok.iter().map(|x| lat[x.0].0).sum::<f64>() / ok.len() as f64;
        let prev = hist.get(&d.name);
        drows.push(Row {
            address: d.name.clone(),
            ip: *best.0,
            port: port0,
            kind: Kind::Domain,
            proxy: false,
            colo: best.1.colo.clone(),
            cc: colo_cc(&best.1.colo),
            latency_ms: avg,
            loss: 0.0,
            speed_mbps: prev.and_then(|p| p.speed_mbps),
            speed_err: prev.and_then(|p| p.speed_err.clone()),
            speed_at: prev.map(|p| p.speed_at).unwrap_or(0),
            sources: vec![d.source.clone()],
            label: d.label.clone(),
            score: 0.0,
            streak: prev.map(|p| p.streak).unwrap_or(0),
            stable: false,
            unstable_seg: false,
            resolved: d.ips.len(),
            resolved_ok: ok.len(),
            jitter_ms: 0.0,
            http_ms: Some(best.1.ms),
            extra: false,
            note: String::new(),
        });
    }
    stats.verified = rows.len() + drows.len();
    rep.info(format!(
        "TCP 通 {} 个，其中真正可用 {} 个 IP、{} 个域名",
        stats.tcp_ok,
        rows.len(),
        drows.len()
    ));
    if rows.is_empty() && drows.is_empty() {
        state.save(dir)?;
        if too_low > 0 {
            bail!(
                "有 {too_low} 个候选因延迟低于下限 {} ms 被丢弃，剩下的 {} 个都没通过可用性验证。请调低「延迟下限」（没开代理时填 0）。上次的结果已保留。",
                cfg.min_latency_ms,
                stats.tcp_ok
            );
        }
        bail!("没有任何候选通过 {host} 的可用性验证：请确认域名已接入 Cloudflare 且填写正确");
    }

    // ── 4. 决赛名单：按延迟取前 N，每个地区、每个 /24 设上限 ──
    let by_lat = |a: &Row, b: &Row| {
        (a.latency_ms * (1.0 + a.loss)).total_cmp(&(b.latency_ms * (1.0 + b.loss)))
    };
    rows.sort_by(by_lat);
    drows.sort_by(by_lat);
    let n_final = cfg.speed_count.max(cfg.total + cfg.total / 2);
    let cap = if cfg.per_region > 0 {
        cfg.per_region + 2
    } else {
        usize::MAX
    };
    // 深挖打开时同段要能多留几个，否则挖出来的都会被这个上限挡掉
    let seg_cap = match (cfg.per_seg, cfg.dig_segs) {
        (0, _) => usize::MAX,
        (n, 0) => n,
        (n, _) => n.max(10),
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
    let n_dom = if cfg.domain_count == 0 {
        0
    } else {
        (cfg.domain_count * 2).max(cfg.domain_count + 2)
    };
    finals.extend(drows.into_iter().take(n_dom));
    stats.finalists = finals.len();

    // 多端口：决赛地址轮流分配端口，该端口验证通过才用
    if cfg.ports.len() > 1 {
        let assign: Vec<(usize, u16)> = (0..finals.len())
            .map(|i| (i, cfg.ports[i % cfg.ports.len()]))
            .filter(|x| x.1 != port0 && finals[x.0].port == port0)
            .collect();
        let res = par(
            assign
                .iter()
                .map(|(i, p)| (*i, SocketAddr::new(finals[*i].ip, *p)))
                .collect::<Vec<_>>(),
            32,
            rep,
            ("ports", "其他端口验证"),
            |(_, addr)| {
                let (prober, host) = (prober.clone(), host.clone());
                async move { prober.verify(addr, &host, vto).await.is_ok() }
            },
            |r: &bool| *r,
        )
        .await?;
        for ((i, addr), ok) in res {
            if ok {
                finals[i].port = addr.port();
            }
        }
    }

    // ── 5. 决赛复测：多轮 TCP，每一轮都达标才算稳定 ──
    let rounds = cfg.confirm_rounds;
    let mut succ: Vec<Vec<f64>> = vec![vec![]; finals.len()];
    let mut round_ok: Vec<usize> = vec![0; finals.len()];
    for round in 0..rounds {
        if round > 0 {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let res = par(
            (0..finals.len())
                .map(|i| (i, SocketAddr::new(finals[i].ip, finals[i].port)))
                .collect::<Vec<_>>(),
            40,
            rep,
            (
                "confirm",
                &format!("决赛复测 第 {}/{} 轮", round + 1, rounds),
            ),
            |(_, addr)| async move {
                let mut v = vec![];
                for _ in 0..CONFIRM_PINGS {
                    if let Some(x) = tcp_ping(addr, tcp_to).await {
                        v.push(x);
                    }
                }
                v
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
            r.note = "复测不稳定".into();
        }
        if r.loss > cfg.max_loss {
            r.stable = false;
            r.note = format!("丢包 {:.0}% 超限", r.loss * 100.0);
        } else if r.latency_ms > cfg.max_latency_ms {
            r.stable = false;
            r.note = "延迟超限".into();
        } else if r.latency_ms < cfg.min_latency_ms {
            r.stable = false;
            r.note = "延迟低于下限（可能被代理劫持）".into();
        }
    }

    // 节点握手验证：向你的域名发 WebSocket 升级，edgetunnel 会回 101
    if !cfg.domain.is_empty() {
        let res = par(
            (0..finals.len())
                .map(|i| (i, SocketAddr::new(finals[i].ip, finals[i].port)))
                .collect::<Vec<_>>(),
            20,
            rep,
            ("ws", "节点握手验证"),
            |(_, addr)| {
                let (prober, host) = (prober.clone(), host.clone());
                async move { prober.ws_status(addr, &host, "/", vto).await }
            },
            |r: &Result<u16, String>| matches!(r, Ok(101)),
        )
        .await?;
        if res.iter().any(|(_, r)| matches!(r, Ok(101))) {
            for ((i, _), r) in res {
                if !matches!(r, Ok(101)) && finals[i].stable {
                    finals[i].stable = false;
                    finals[i].note = match r {
                        Ok(c) => format!("节点握手返回 HTTP {c}"),
                        Err(e) => format!("节点握手失败：{e}"),
                    };
                }
            }
        } else {
            let sample = res
                .iter()
                .find_map(|(_, r)| r.as_ref().ok())
                .map(|c| format!("HTTP {c}"))
                .unwrap_or("无响应".into());
            let w = format!(
                "{host} 没有接受 WebSocket 升级（{sample}），无法做节点握手验证，本次只按 HTTP 可用性判定。如果它确实是 edgetunnel 域名，请检查 Worker 是否正常。"
            );
            rep.warn(w.clone());
            warnings.push(w);
        }
    }

    // ── 6. 下载测速（只测前 N 名） ──
    if !speed_urls.is_empty() {
        let need_speed = cfg.min_speed_mbps > 0.0;
        let mut speed_broken = false;
        let fresh =
            |r: &Row| r.speed_mbps.is_some() && t.saturating_sub(r.speed_at) < SPEED_FRESH_SECS;
        let mut idx: Vec<usize> = (0..finals.len())
            .filter(|i| {
                finals[*i].stable
                    && (need_speed
                        || *i < cfg.speed_count.min(n_ip)
                        || (*i >= n_ip && *i < n_ip + cfg.domain_count))
            })
            .collect();
        // 只验证过非加密端口的反代 IP：借 443 测速是「能测就测」，单独放到最后，
        // 不占名额，成败也不参与对测速地址和其他地址的判断
        let is_optional = |r: &Row| r.proxy && is_plain(r.port);
        let mut optional: Vec<usize> = idx
            .iter()
            .copied()
            // 24 小时内试过的（不管成没成）不重复试
            .filter(|i| {
                is_optional(&finals[*i])
                    && t.saturating_sub(finals[*i].speed_at) >= SPEED_FRESH_SECS
            })
            .collect();
        optional.sort_by_key(|i| finals[*i].speed_at);
        if !full && !need_speed {
            optional.truncate(QUICK_SPEED_TESTS);
        }
        idx.retain(|i| !is_optional(&finals[*i]));
        if need_speed {
            // 设了速度下限：每个决赛地址都要有 24 小时内的测速结果；
            // 旧结果不够下限的重测一次，速度可能已经恢复
            idx.retain(|i| {
                !fresh(&finals[*i])
                    || finals[*i]
                        .speed_mbps
                        .is_some_and(|v| v < cfg.min_speed_mbps)
            });
        } else if !full {
            // 日常复测：没测过的优先，其次最旧的，限量
            idx.retain(|i| !fresh(&finals[*i]));
            idx.sort_by_key(|i| (finals[*i].speed_err.is_none(), finals[*i].speed_at));
            idx.truncate(QUICK_SPEED_TESTS);
        }
        let secs = if full {
            cfg.speed_secs
        } else {
            cfg.speed_secs.min(2.0)
        };
        // 非加密端口的地址改用 443 测速（测的是这个 IP 的线路，测速地址只有 https）
        let saddr = |r: &Row| SocketAddr::new(r.ip, if is_plain(r.port) { 443 } else { r.port });

        // 预检：每个测速地址用几个不同的决赛地址试一下，都不通才算这个测速地址不可用
        if speed_urls.len() > 1 && !idx.is_empty() {
            let addrs: Vec<SocketAddr> = finals
                .iter()
                .filter(|r| r.stable && !r.proxy)
                .take(3)
                .map(saddr)
                .collect();
            let checks = futures::future::join_all(speed_urls.iter().map(|u| {
                let (prober, addrs) = (prober.clone(), addrs.clone());
                async move {
                    let mut err = String::new();
                    for a in addrs {
                        match prober.speed(a, u, 0.4).await {
                            Ok(_) => return Ok(()),
                            Err(e) => err = e,
                        }
                    }
                    Err(err)
                }
            }))
            .await;
            let mut okv = vec![];
            let mut badv = vec![];
            let mut bad = vec![];
            for (u, r) in speed_urls.iter().zip(checks) {
                match r {
                    Ok(()) => okv.push(u.clone()),
                    Err(e) => {
                        bad.push(format!("{}（{e}）", u.host));
                        badv.push(u.clone());
                    }
                }
            }
            if !bad.is_empty() && !addrs.is_empty() {
                rep.info(format!(
                    "测速地址预检：{} 个可用，暂不可用（排到最后）：{}",
                    speed_urls.len() - bad.len(),
                    bad.join("、")
                ));
            }
            // 预检不过的排到最后而不是丢掉：前面的都不行时还能再试它
            okv.extend(badv);
            speed_urls = okv;
        }

        let total = idx.len();
        let (mut done, mut okn, mut cur) = (0usize, 0usize, 0usize);
        // 当前测速地址连续在几个不同的 IP 上返回了 HTTP 错误
        let mut fails: HashSet<usize> = HashSet::new();
        let mut retried: HashSet<usize> = HashSet::new();
        let mut http_fails: HashSet<usize> = HashSet::new();
        rep.stage("speed", "下载测速", 0, total, 0, total == 0);
        let conc = if full { 1 } else { 2 };
        let mut queue: std::collections::VecDeque<(usize, SocketAddr)> =
            idx.into_iter().map(|i| (i, saddr(&finals[i]))).collect();
        while !queue.is_empty() {
            let batch: Vec<(usize, SocketAddr)> =
                (0..conc).filter_map(|_| queue.pop_front()).collect();
            let url = speed_urls[cur].clone();
            let res = futures::future::join_all(batch.into_iter().map(|(i, addr)| {
                let (prober, url) = (prober.clone(), url.clone());
                async move { (i, addr, prober.speed(addr, &url, secs).await) }
            }))
            .await;
            if rep.cancelled() {
                bail!("已取消");
            }
            let has_next = cur + 1 < speed_urls.len();
            let mut last_err = String::new();
            for (i, addr, r) in res {
                match r {
                    Ok(v) => {
                        okn += 1;
                        fails.clear();
                        http_fails.clear();
                        finals[i].speed_mbps = Some(v);
                        finals[i].speed_at = t;
                        finals[i].speed_err = None;
                    }
                    Err(e) => {
                        let http = e.starts_with("测速地址返回");
                        // 连续几个不同的 IP 都失败、中间没有成功过：多半是测速地址的问题。
                        // 反代 IP 自己连不上很常见，它的连接类错误不算数
                        let blame_url = http || !finals[i].proxy;
                        if blame_url {
                            fails.insert(i);
                            last_err = e.clone();
                        }
                        if http {
                            http_fails.insert(i);
                        }
                        if blame_url && (has_next || http) && retried.insert(i) {
                            // 排到队尾再测一次（换了测速地址后会用新地址）
                            queue.push_back((i, addr));
                            continue;
                        }
                        finals[i].speed_mbps = None;
                        finals[i].speed_err = Some(e);
                    }
                }
                done += 1;
            }
            rep.stage("speed", "下载测速", done, total, okn, done == total);
            if fails.len() >= 2 && has_next {
                cur += 1;
                fails.clear();
                http_fails.clear();
                retried.clear();
                rep.info(format!(
                    "测速地址 {} 不可用（{last_err}），改用 {}",
                    url.host, speed_urls[cur].host
                ));
            } else if http_fails.len() >= 3 && !has_next {
                let w = format!(
                    "测速地址都不可用（{last_err}），已停止测速，没测到的地址按延迟和丢包排序。可稍后再试，或在参数里换一个测速地址。"
                );
                rep.warn(w.clone());
                warnings.push(w);
                rep.stage("speed", "下载测速（已停止）", done, total, okn, true);
                speed_broken = okn == 0;
                break;
            }
        }
        stats.speed_tested = done;
        if !speed_broken && (okn > 0 || total == 0) {
            let url = speed_urls[cur].clone();
            for i in optional {
                if rep.cancelled() {
                    bail!("已取消");
                }
                // 测速地址返回 HTTP 错误就换下一个备用地址；连接类错误是这个 IP 的问题，不再试
                let mut r = prober.speed(saddr(&finals[i]), &url, secs).await;
                for u in speed_urls.iter().skip(cur + 1) {
                    if !matches!(&r, Err(e) if e.starts_with("测速地址返回")) || rep.cancelled()
                    {
                        break;
                    }
                    r = prober.speed(saddr(&finals[i]), u, secs).await;
                }
                finals[i].speed_mbps = r.ok();
                finals[i].speed_err = None;
                // 测不了也记下时间，下次先轮到别的
                finals[i].speed_at = t;
            }
            if rep.cancelled() {
                bail!("已取消");
            }
        }
        // 别的地址都能测速、唯独它被拒绝或中断：这个地址多半只是「看起来可用」
        if okn * 2 >= done && okn > 0 {
            for r in finals.iter_mut() {
                if r.stable && r.speed_err.as_ref().is_some_and(|e| !e.contains("429")) {
                    r.stable = false;
                    r.note = format!("测速失败：{}", r.speed_err.clone().unwrap_or_default());
                }
            }
        }
        if cfg.min_speed_mbps > 0.0 {
            // 测速站不可用且手上一个速度都没有时才放行；有旧的测速结果就只留测过的
            let waive = speed_broken && !finals.iter().any(|r| r.stable && r.speed_mbps.is_some());
            for r in finals.iter_mut() {
                if !r.stable {
                    continue;
                }
                match r.speed_mbps {
                    Some(v) if v < cfg.min_speed_mbps => {
                        r.stable = false;
                        r.note = "速度低于下限".into();
                    }
                    None if !waive => {
                        r.stable = false;
                        r.note = "没有测速结果，无法确认达到速度下限".into();
                    }
                    _ => {}
                }
            }
        }
    }

    // ── 7. 综合评分与排序 ──
    let max_speed = finals
        .iter()
        .filter_map(|r| r.speed_mbps)
        .fold(0.0, f64::max);
    let mut speeds: Vec<f64> = finals.iter().filter_map(|r| r.speed_mbps).collect();
    speeds.sort_by(|a, b| a.total_cmp(b));
    let typical_speed = speeds.get(speeds.len() / 2).copied().unwrap_or(0.0);
    for r in finals.iter_mut() {
        r.streak = if r.stable { r.streak + 1 } else { 0 };
        r.score = score(r, &cfg, max_speed, typical_speed);
        r.label = make_label(r, &cfg);
    }
    finals.sort_by(|a, b| b.stable.cmp(&a.stable).then(b.score.total_cmp(&a.score)));

    // ── 8. 存档 ──
    // 一个达标的都没有：不拿空结果覆盖上次的可用列表
    if !finals.iter().any(|r| r.stable) {
        let mut why: HashMap<&str, usize> = HashMap::new();
        for r in &finals {
            *why.entry(r.note.as_str()).or_default() += 1;
        }
        let mut why: Vec<(&str, usize)> = why.into_iter().collect();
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
    let mut good: Vec<Row> = finals.iter().filter(|r| r.stable).cloned().collect();
    let extras: Vec<Row> = rest
        .iter()
        .take(EXTRA_ROWS)
        .cloned()
        .map(|mut r| {
            r.extra = true;
            r.note = "可用，延迟排名靠后没进决赛".into();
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
    let stable_n = finals.iter().filter(|r| r.stable).count();
    let picked = crate::output::select(&finals, &cfg);
    if !picked.is_empty() {
        let n = picked.len() as f64;
        let sp: Vec<f64> = picked.iter().filter_map(|r| r.speed_mbps).collect();
        state.runs.push(RunPoint {
            t,
            mode: mode.into(),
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
        mode: mode.into(),
        verify_host: host,
        network: net,
        warnings,
        stats,
        rows: finals,
        sources: fetched.iter().map(|f| f.status.clone()).collect(),
        colos,
    };
    state.last = Some(result.clone());
    state.save(dir)?;
    rep.info(format!(
        "完成：{} 个达标，用时 {:.0} 秒",
        stable_n, result.secs
    ));
    Ok(result)
}

/// 综合评分（0~100+）：速度、延迟、丢包、抖动、首字节延迟按权重加权，缺哪项就按其余项折算。
/// 测速失败记 0 分；没轮到测速的按已测地址的中位速度算，不占便宜也不吃亏。连续多次达标加分，不稳定段扣分。
pub fn score(r: &Row, cfg: &Config, max_speed: f64, typical_speed: f64) -> f64 {
    let unit = |x: f64| x.clamp(0.0, 1.0);
    let speed = if max_speed <= 0.0 {
        None
    } else if let Some(v) = r.speed_mbps {
        Some(unit(v / max_speed))
    } else if r.speed_err.is_some() {
        Some(0.0)
    } else {
        Some(unit(typical_speed / max_speed))
    };
    let parts = [
        (cfg.w_speed, speed),
        (
            cfg.w_latency,
            Some(unit(1.0 - r.latency_ms / cfg.max_latency_ms)),
        ),
        (
            cfg.w_loss,
            Some(unit(1.0 - r.loss / cfg.max_loss.max(0.01))),
        ),
        (cfg.w_jitter, Some(unit(1.0 - r.jitter_ms / JITTER_BAD_MS))),
        (
            cfg.w_http,
            r.http_ms
                .map(|v| unit(1.0 - v / (cfg.max_latency_ms * HTTP_FACTOR))),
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

    #[test]
    fn seg_helpers() {
        assert_eq!(seg_key("104.16.5.9".parse().unwrap()), "104.16.5");
        let n: Ipv4Net = "104.16.5.0/24".parse().unwrap();
        for _ in 0..50 {
            let h = random_host(n);
            assert!(n.contains(&h) && h.octets()[3] != 0 && h.octets()[3] != 255);
        }
        let n6: ipnet::Ipv6Net = "2606:4700::/32".parse().unwrap();
        assert!(n6.contains(&random_v6(&n6)));
    }

    #[test]
    fn score_prefers_fast_low_latency() {
        let cfg = Config::default();
        let mk = |lat: f64, loss: f64, sp: Option<f64>| {
            let mut r: Row = serde_json::from_str(
                r#"{"address":"1.1.1.1","ip":"1.1.1.1","port":443,"kind":"official","latency_ms":0}"#,
            )
            .unwrap();
            r.latency_ms = lat;
            r.loss = loss;
            r.speed_mbps = sp;
            r
        };
        assert!(
            score(&mk(50.0, 0.0, Some(10.0)), &cfg, 10.0, 5.0)
                > score(&mk(200.0, 0.0, Some(10.0)), &cfg, 10.0, 5.0)
        );
        assert!(
            score(&mk(50.0, 0.0, Some(10.0)), &cfg, 10.0, 5.0)
                > score(&mk(50.0, 0.0, Some(2.0)), &cfg, 10.0, 5.0)
        );
        assert!(
            score(&mk(50.0, 0.0, None), &cfg, 0.0, 5.0)
                > score(&mk(50.0, 0.2, None), &cfg, 0.0, 5.0)
        );
        // 没轮到测速的不因此垫底；测速失败的记 0 分
        let untested = mk(50.0, 0.0, None);
        let mut failed = mk(50.0, 0.0, None);
        failed.speed_err = Some("x".into());
        assert!(
            score(&untested, &cfg, 10.0, 5.0) > score(&mk(50.0, 0.0, Some(2.0)), &cfg, 10.0, 5.0)
        );
        assert!(score(&untested, &cfg, 10.0, 5.0) > score(&failed, &cfg, 10.0, 5.0));
        // 抖动大的扣分
        let mut shaky = mk(50.0, 0.0, None);
        shaky.jitter_ms = 40.0;
        assert!(score(&untested, &cfg, 0.0, 5.0) > score(&shaky, &cfg, 0.0, 5.0));
    }

    #[test]
    fn regions() {
        assert!(region_match(&[], "SJC"));
        assert!(region_match(&["US".to_string()], "SJC"));
        assert!(region_match(&["SJC".to_string()], "SJC"));
        assert!(!region_match(&["HK".to_string()], "SJC"));
    }
}
