//! 引擎公用小工具：段键、地区匹配、抽样、并发执行、候选池。
use crate::model::{colo_cc, Kind, Reporter, Row};
use anyhow::{bail, Result};
use futures::stream::{self, StreamExt};
use ipnet::{IpNet, Ipv4Net};
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

/// 可用性验证（TCP + TLS + HTTP）单次的超时。
pub(super) const VERIFY_TIMEOUT: Duration = Duration::from_secs(4);

/// 候选：一个 IP 及其来源、所属段等元信息。
#[derive(Debug, Clone)]
pub(super) struct Cand {
    pub kind: Kind,
    pub sources: Vec<String>,
    /// 官方段抽样时所属的 /24。
    pub seg: Option<String>,
    pub official: bool,
    /// 只因为是某个优选域名的解析结果才参测，不单独出行。
    pub only_domain: bool,
    pub unstable_seg: bool,
    pub explicit_port: bool,
}

#[derive(Debug, Clone)]
pub(super) struct DomainCand {
    pub name: String,
    pub label: String,
    pub source: String,
    pub ips: Vec<IpAddr>,
    pub port: u16,
    pub explicit_port: bool,
}

pub(super) fn seg_key(ip: Ipv4Addr) -> String {
    let o = ip.octets();
    format!("{}.{}.{}", o[0], o[1], o[2])
}

/// 机房是否在指定地区内（地区可以是机房代码或国家/地区代码；没指定则都算）。
pub(super) fn region_match(regions: &[String], colo: &str) -> bool {
    regions.is_empty() || {
        let cc = colo_cc(colo);
        regions.iter().any(|r| r == colo || *r == cc)
    }
}

pub(super) fn seg_of(ip: IpAddr) -> String {
    crate::output::segment(ip)
}

/// 按机房轮流挑测速名额，避免名额被延迟最低的一两个机房占满。
/// `order` 是已按延迟排好的决赛下标；返回至多 `take` 个下标。
pub(super) fn spread_by_colo(order: &[usize], rows: &[Row], take: usize) -> Vec<usize> {
    let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut seen = HashSet::new();
    for &i in order {
        if seen.insert(i) {
            groups.entry(rows[i].cc.as_str()).or_default().push(i);
        }
    }
    // order 已按延迟排序，某个机房第一次出现即它延迟最优的那个
    let mut keys: Vec<&str> = groups.keys().copied().collect();
    keys.sort_by_key(|k| groups[k][0]);
    let mut out = Vec::with_capacity(take);
    let mut round = 0;
    while out.len() < take {
        let mut progressed = false;
        for k in &keys {
            if let Some(&i) = groups[*k].get(round) {
                out.push(i);
                progressed = true;
                if out.len() >= take {
                    return out;
                }
            }
        }
        if !progressed {
            break;
        }
        round += 1;
    }
    out
}

pub(super) fn random_host(net: Ipv4Net) -> Ipv4Addr {
    let base = u32::from(net.network());
    Ipv4Addr::from(base + rand::thread_rng().gen_range(1..=254))
}

pub(super) fn random_v6(net: &ipnet::Ipv6Net) -> Ipv6Addr {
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
pub(super) async fn par<T, R, F, Fut>(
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
    loop {
        let next = tokio::select! {
            item = st.next() => item,
            _ = tokio::time::sleep(Duration::from_millis(100)) => {
                if rep.cancelled() {
                    bail!("已取消");
                }
                continue;
            }
        };
        let Some((x, r)) = next else { break };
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

/// 候选池：按 IP + 端口去重，合并来源与元信息。
#[derive(Default)]
pub(super) struct Pool {
    pub cands: HashMap<SocketAddr, Cand>,
    pub port0: u16,
}

impl Pool {
    pub fn add(
        &mut self,
        ip: IpAddr,
        kind: Kind,
        source: &str,
        seg: Option<String>,
        official: bool,
        only_domain: bool,
    ) {
        self.merge(
            SocketAddr::new(ip, self.port0),
            Cand {
                kind,
                sources: vec![source.into()],
                seg,
                official,
                only_domain,
                unstable_seg: false,
                explicit_port: false,
            },
        );
    }

    pub fn add_endpoint(
        &mut self,
        addr: SocketAddr,
        kind: Kind,
        source: &str,
        official: bool,
        only_domain: bool,
        explicit_port: bool,
    ) {
        self.merge(
            addr,
            Cand {
                kind,
                sources: vec![source.into()],
                seg: None,
                official,
                only_domain,
                unstable_seg: false,
                explicit_port,
            },
        );
    }

    fn merge(&mut self, addr: SocketAddr, incoming: Cand) {
        let Cand {
            kind,
            sources,
            seg,
            official,
            only_domain,
            explicit_port,
            ..
        } = incoming;
        let source = sources[0].as_str();
        let e = self.cands.entry(addr).or_insert_with(|| Cand {
            kind,
            sources: vec![],
            seg: None,
            official,
            only_domain,
            unstable_seg: false,
            explicit_port,
        });
        e.explicit_port |= explicit_port;
        e.official |= official;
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

/// `ip` 是否落在这些网段里。
pub(super) fn in_nets(nets: &[IpNet], ip: IpAddr) -> bool {
    nets.iter().any(|n| n.contains(&ip))
}
