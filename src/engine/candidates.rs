//! 阶段 1：汇总候选——官方段抽样、第三方 / 反代 / 手动条目、上次优胜者、优选域名解析。
use super::ctx::Ctx;
use super::util::{
    in_nets, par, random_host, random_v6, region_match, seg_key, seg_of, DomainCand, Pool,
};
use crate::config::{Category, Source};
use crate::model::Kind;
use crate::sources::{parse_item, Fetched, Item};
use crate::store::{recheck_days, NetState, SEG_OK};
use anyhow::{bail, Result};
use ipnet::{IpNet, Ipv4Net};
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// 全量扫且打开 IPv6 时，从官方 v6 段里抽多少个样本。
const V6_SAMPLES: usize = 400;
/// 指定地区时，日常复测最多重测多少个已知落在这些机房的段。
const REGION_SEGS: usize = 1500;

/// 候选汇总的产物。
pub(super) struct Candidates {
    pub pool: Pool,
    /// 优选域名及保留下来的解析结果（每个最多 8 个 IP）。
    pub domains: Vec<DomainCand>,
}

pub(super) async fn gather(cx: &mut Ctx<'_>) -> Result<Candidates> {
    let cfg = &cx.cfg;
    let opts = cx.opts;
    let rep = cx.rep;
    let (full, port0, t) = (cx.full, cx.port0, cx.t);
    let recheck = cfg.dead_recheck_days * 86400;
    let state = &mut cx.state;
    let fetched = &cx.fetched;
    let stats = &mut cx.stats;
    let mut pool = Pool {
        port0,
        ..Default::default()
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
    let in_official = |ip: IpAddr| in_nets(&official_nets, ip);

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
            && state.segs.get(key).is_some_and(|s| {
                s.s != SEG_OK
                    && t.saturating_sub(s.t) < recheck_days(s.f, cfg.dead_recheck_days) * 86400
            })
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
        if seg_skip(state, &key) {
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
    // 官方 v6 段：从已知可用的 /48 段里抽样（仅全量扫且打开 IPv6 时）
    if full && cfg.ipv6 {
        let all_v6: Vec<ipnet::Ipv6Net> = official_nets
            .iter()
            .filter_map(|n| if let IpNet::V6(n) = n { Some(*n) } else { None })
            .collect();
        // /32 段里绝大多数地址没启用，随机命中率极低；优先只从 /48 及更细的段里抽
        let narrow: Vec<ipnet::Ipv6Net> = all_v6
            .iter()
            .copied()
            .filter(|n| n.prefix_len() >= 48)
            .collect();
        let src = if narrow.is_empty() { &all_v6 } else { &narrow };
        if !src.is_empty() {
            for i in 0..V6_SAMPLES {
                let ip = IpAddr::V6(random_v6(&src[i % src.len()]));
                pool.add(
                    ip,
                    Kind::Official,
                    "官方段v6",
                    Some(seg_of(ip)),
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
        status: Default::default(),
    };
    let good_ips: HashSet<SocketAddr> = state
        .good
        .iter()
        .map(|r| SocketAddr::new(r.ip, r.port))
        .collect();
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
                Item::Domain(d) | Item::DomainPort(d, _) => {
                    let port = match item {
                        Item::DomainPort(_, p) => *p,
                        _ => port0,
                    };
                    if let Some(existing) =
                        domains.iter_mut().find(|x| &x.name == d && x.port == port)
                    {
                        existing.explicit_port |= matches!(item, Item::DomainPort(_, _));
                    } else {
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
                            port,
                            explicit_port: matches!(item, Item::DomainPort(_, _)),
                        });
                    }
                }
                Item::Ip(_) | Item::Socket(_) => {
                    let (ip, port, explicit) = match item {
                        Item::Ip(ip) => (*ip, port0, false),
                        Item::Socket(a) => (a.ip(), a.port(), true),
                        _ => unreachable!(),
                    };
                    let addr = SocketAddr::new(ip, port);
                    if cat == Category::Domain {
                        continue;
                    }
                    let off = in_official(ip);
                    if !off && !cfg.proxy && !is_manual {
                        continue;
                    }
                    // 日常复测：近期测过且没进优胜者的不重测
                    let key = addr.to_string();
                    if !full
                        && !is_manual
                        && !good_ips.contains(&addr)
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
                    pool.add_endpoint(addr, kind, &f.source.name, off, false, explicit);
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
    let (mut cur_ips, mut cur_nets): (HashSet<SocketAddr>, Vec<IpNet>) = Default::default();
    for f in fetched.iter().chain(std::iter::once(&manual)) {
        if f.source.category == Category::Official || f.source.category == Category::Domain {
            continue;
        }
        for i in &f.items {
            match i {
                Item::Ip(ip) => {
                    cur_ips.insert(SocketAddr::new(*ip, port0));
                }
                Item::Net(n) => cur_nets.push(*n),
                Item::Socket(addr) => {
                    cur_ips.insert(*addr);
                }
                Item::Domain(_) | Item::DomainPort(_, _) => {}
            }
        }
    }
    let listed = |addr: SocketAddr| {
        cur_ips.contains(&addr) || cur_nets.iter().any(|n| n.contains(&addr.ip()))
    };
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
        if (r.explicit_port && !listed(SocketAddr::new(r.ip, r.port)))
            || (!r.explicit_port && !cfg.ports.contains(&r.port))
        {
            continue;
        }
        // 来源被停用或手动条目被删掉后，它带来的优胜者不再复测（官方段内的 IP 本来就在扫描范围里）
        if !in_official(r.ip) && !listed(SocketAddr::new(r.ip, r.port)) {
            continue;
        }
        winners += 1;
        let off = in_official(r.ip);
        let addr = SocketAddr::new(r.ip, r.port);
        pool.add_endpoint(addr, r.kind, "", off, false, r.explicit_port);
        if let Some(c) = pool.cands.get_mut(&addr) {
            for s in &r.sources {
                if !c.sources.contains(s) {
                    c.sources.push(s.clone());
                }
            }
            c.unstable_seg |= r.unstable_seg;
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
                tokio::net::lookup_host((d.name.clone(), d.port)),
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
        // 同一个 /24 段只留一个解析结果，尽量覆盖不同段
        let mut seen_segs = HashSet::new();
        ips.retain(|ip| seen_segs.insert(seg_of(*ip)));
        ips.truncate(8);
        for ip in &ips {
            pool.add_endpoint(
                SocketAddr::new(*ip, d.port),
                Kind::Domain,
                &d.source,
                in_official(*ip),
                true,
                d.explicit_port,
            );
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

    Ok(Candidates { pool, domains })
}
