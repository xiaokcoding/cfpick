//! 来源抓取：按配置拉取、自动提取 IP / CIDR / 域名、按更新频率缓存，单个来源失败不影响整体。
use crate::config::{now, Category, Config, DataDir, Source};
use crate::model::{Event, Reporter, SourceState, SourceStatus};
use crate::store::{SourceCache, SourceCacheEntry};
use futures::stream::{self, StreamExt};
use ipnet::IpNet;
use regex::Regex;
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Item {
    Ip(IpAddr),
    Socket(SocketAddr),
    Net(IpNet),
    Domain(String),
    DomainPort(String, u16),
}

impl Item {
    pub fn is_v6(&self) -> bool {
        match self {
            Item::Ip(ip) => ip.is_ipv6(),
            Item::Socket(a) => a.is_ipv6(),
            Item::Net(n) => matches!(n, IpNet::V6(_)),
            Item::Domain(_) | Item::DomainPort(_, _) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Fetched {
    pub source: Source,
    pub items: Vec<Item>,
    pub status: SourceStatus,
}

fn v4_global(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || o[0] == 0
        || o[0] >= 224
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        || (o[0] == 198 && (o[1] & 0xfe) == 18))
}

fn v6_global(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xe000) == 0x2000
}

pub fn ip_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => v4_global(a),
        IpAddr::V6(a) => v6_global(a),
    }
}

/// 解析单个条目（手动导入、内置 items 用）。
pub fn parse_item(s: &str) -> Option<Item> {
    let s = s.trim();
    let s = s.split('#').next().unwrap_or(s).trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        return ip_global(ip).then_some(Item::Ip(ip));
    }
    if let Ok(n) = s.parse::<IpNet>() {
        return ip_global(n.network()).then_some(Item::Net(n.trunc()));
    }
    if s.split_once('/')
        .is_some_and(|(ip, _)| ip.parse::<IpAddr>().is_ok())
    {
        return None; // 非法 CIDR 不能退化为单个 IP。
    }
    let authority = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s)
        .split(['/', '?'])
        .next()?
        .trim_start_matches("*.");
    if let Ok(addr) = authority.parse::<SocketAddr>() {
        return (addr.port() != 0 && ip_global(addr.ip())).then_some(Item::Socket(addr));
    }
    if let Ok(ip) = authority.trim_matches(['[', ']']).parse::<IpAddr>() {
        return ip_global(ip).then_some(Item::Ip(ip));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.parse::<u16>().ok().filter(|p| *p != 0)?)),
        None => (authority, None),
    };
    let host = host.to_lowercase();
    if !domain_re().is_match(&host) {
        return None;
    }
    Some(match port {
        Some(p) => Item::DomainPort(host, p),
        None => Item::Domain(host),
    })
}

fn v4_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})(/\d{1,2})?(?::(\d+))?").unwrap()
    })
}
fn v6_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"([0-9a-fA-F]{1,4}(?::[0-9a-fA-F]{0,4}){2,7})(/\d{1,3})?").unwrap()
    })
}
fn domain_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"^(?:[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?\.)+[a-zA-Z]{2,}$").unwrap()
    })
}
fn domain_scan_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?:[a-zA-Z0-9][a-zA-Z0-9-]{0,62}\.)+[a-zA-Z]{2,}(?::\d+)?").unwrap()
    })
}

fn bracket_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[[0-9a-fA-F:]+\](?::[0-9]+)?").unwrap())
}

/// 从任意正文（文本、HTML、JSON、CSV）里提取 IP 和 CIDR。
pub fn extract_ips(body: &str) -> Vec<Item> {
    let mut out = BTreeSet::new();
    let bytes = body.as_bytes();
    for m in bracket_re().find_iter(body) {
        if bytes.get(m.end()) == Some(&b':') {
            continue;
        }
        if let Some(item) = parse_item(m.as_str()) {
            out.insert(item);
        }
    }
    for c in v4_re().captures_iter(body) {
        let m = c.get(0).unwrap();
        // 前后不能紧挨着数字或「.数字」，避免把版本号、长数字串截成 IP
        let before = m.start().checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(m.end()).copied();
        if before.is_some_and(|b| b.is_ascii_digit() || b == b'.')
            || after.is_some_and(|b| b.is_ascii_digit() || b == b':')
            || (after == Some(b'.') && bytes.get(m.end() + 1).is_some_and(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let Ok(ip) = c[1].parse::<Ipv4Addr>() else {
            continue;
        };
        if !v4_global(ip) {
            continue;
        }
        if let Some(port) = c.get(3) {
            if c.get(2).is_none() {
                if let Ok(p) = port.as_str().parse::<u16>() {
                    if p != 0 {
                        out.insert(Item::Socket(SocketAddr::new(IpAddr::V4(ip), p)));
                    }
                }
            }
            continue;
        }
        match c.get(2) {
            Some(p) => {
                if let Ok(n) = format!("{}{}", ip, p.as_str()).parse::<IpNet>() {
                    out.insert(Item::Net(n.trunc()));
                }
            }
            None => {
                out.insert(Item::Ip(IpAddr::V4(ip)));
            }
        }
    }
    for c in v6_re().captures_iter(body) {
        let m = c.get(0).unwrap();
        let before = m.start().checked_sub(1).map(|i| bytes[i]);
        if before.is_some_and(|b| b.is_ascii_hexdigit() || b == b':' || b == b'[') {
            continue;
        }
        let Ok(ip) = c[1].parse::<Ipv6Addr>() else {
            continue;
        };
        if !v6_global(ip) {
            continue;
        }
        match c.get(2) {
            Some(p) => {
                if let Ok(n) = format!("{}{}", ip, p.as_str()).parse::<IpNet>() {
                    out.insert(Item::Net(n.trunc()));
                }
            }
            None => {
                out.insert(Item::Ip(IpAddr::V6(ip)));
            }
        }
    }
    out.into_iter().collect()
}

pub fn extract_domains(body: &str) -> Vec<Item> {
    let mut out = BTreeSet::new();
    for m in domain_scan_re().find_iter(body) {
        if let Some(item @ (Item::Domain(_) | Item::DomainPort(_, _))) = parse_item(m.as_str()) {
            out.insert(item);
        }
    }
    out.into_iter().collect()
}

fn extract(cat: Category, body: &str) -> Vec<Item> {
    match cat {
        Category::Domain => extract_domains(body),
        _ => extract_ips(body),
    }
}

fn item_str(i: &Item) -> String {
    match i {
        Item::Ip(a) => a.to_string(),
        Item::Socket(a) => a.to_string(),
        Item::Net(n) => n.to_string(),
        Item::Domain(d) => d.clone(),
        Item::DomainPort(d, p) => format!("{d}:{p}"),
    }
}

const MAX_BODY: usize = 16 << 20;

pub fn build_client(cfg: &Config) -> reqwest::Client {
    let mut b = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(6))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36");
    if !cfg.fetch_proxy.trim().is_empty() {
        if let Ok(p) = reqwest::Proxy::all(cfg.fetch_proxy.trim()) {
            b = b.proxy(p);
        }
    }
    b.build().unwrap_or_default()
}

/// 校验抓取代理的写法，返回可读错误（避免填错时静默改成直连）。
pub fn check_fetch_proxy(cfg: &Config) -> Result<(), String> {
    let p = cfg.fetch_proxy.trim();
    if p.is_empty() {
        return Ok(());
    }
    reqwest::Proxy::all(p)
        .map(|_| ())
        .map_err(|e| format!("抓取代理地址无效：{e}"))
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_else(|| "unknown".to_string())
}

async fn fetch_one(client: &reqwest::Client, s: &Source) -> Result<Vec<Item>, String> {
    let req = if s.method.eq_ignore_ascii_case("POST") {
        client
            .post(&s.url)
            .header("content-type", "application/json")
            .body(s.body.clone())
    } else {
        client.get(&s.url)
    };
    let resp = req.send().await.map_err(short_err)?;
    let st = resp.status();
    if !st.is_success() {
        return Err(format!("HTTP {}", st.as_u16()));
    }
    // 来源正文限制大小，防止异常来源撑爆内存
    let mut resp = resp;
    let mut buf: Vec<u8> = vec![];
    while let Some(chunk) = resp.chunk().await.map_err(short_err)? {
        if buf.len() + chunk.len() > MAX_BODY {
            return Err("正文超过 16 MB".into());
        }
        buf.extend_from_slice(&chunk);
    }
    let body = String::from_utf8_lossy(&buf);
    let items = extract(s.category, &body);
    if items.is_empty() {
        return Err("正文里没有提取到条目".into());
    }
    Ok(items)
}

fn short_err(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "超时".into()
    } else if e.is_connect() {
        "连接失败".into()
    } else {
        let s = e.to_string();
        s.chars().take(80).collect()
    }
}

/// 抓取全部启用的来源。`force` 忽略缓存有效期。
pub async fn fetch_all(
    sources: &[Source],
    cfg: &Config,
    dir: &DataDir,
    rep: &Reporter,
    force: bool,
) -> Vec<Fetched> {
    let client = build_client(cfg);
    let cache = SourceCache::load(dir);
    let t = now();

    // 同一域名下最多同时抓 3 个来源，避免一批同站来源互相拖垮
    let mut host_sems: HashMap<String, Arc<Semaphore>> = HashMap::new();
    for s in sources.iter().filter(|s| !s.url.is_empty()) {
        host_sems
            .entry(host_of(&s.url))
            .or_insert_with(|| Arc::new(Semaphore::new(3)));
    }
    let host_sems = Arc::new(host_sems);
    let jobs = sources.iter().cloned().map(|s| {
        let client = client.clone();
        let prev = cache.entries.get(&s.name).cloned();
        let cfg = cfg.clone();
        let host_sems = host_sems.clone();
        async move {
            let mut status = SourceStatus {
                name: s.name.clone(),
                ..Default::default()
            };
            let inline: Vec<Item> = s.items.iter().filter_map(|x| parse_item(x)).collect();
            let skip = if !s.enabled {
                Some("已停用")
            } else if s.ipv6 && !cfg.ipv6 {
                Some("IPv6 开关未打开")
            } else if s.category == Category::Proxy && !cfg.proxy {
                Some("反代 IP 开关未打开")
            } else {
                None
            };
            if let Some(why) = skip {
                status.state = SourceState::Skipped;
                status.error = why.into();
                return (
                    Fetched {
                        source: s,
                        items: vec![],
                        status,
                    },
                    None,
                );
            }
            // 按域名限流：拿到该域名的并发许可后才继续（内置来源无需）
            let _permit = if s.url.is_empty() {
                None
            } else {
                match host_sems.get(&host_of(&s.url)).cloned() {
                    Some(sem) => sem.acquire_owned().await.ok(),
                    None => None,
                }
            };
            let mut entry = None;
            let mut items: Vec<Item>;
            if s.url.is_empty() {
                items = inline;
                status.state = SourceState::Builtin;
            } else {
                // 连续失败时逐步拉长重试间隔：失败 1 次等 2 倍 TTL，最多 5 倍
                let fails = prev.as_ref().map(|p| p.fails).unwrap_or(0);
                let wait = (s.ttl_hours * 3600.0).max(1800.0) * (1.0 + fails.min(4) as f64);
                let age = prev.as_ref().map(|p| t.saturating_sub(p.fetched_at) as f64);
                let fresh = prev.as_ref().is_some_and(|p| {
                    p.ok && p.url == s.url && age.unwrap_or(f64::MAX) < s.ttl_hours * 3600.0
                });
                let backed_off = prev
                    .as_ref()
                    .is_some_and(|p| !p.ok && p.url == s.url && age.unwrap_or(f64::MAX) < wait);
                let cached = |p: &SourceCacheEntry| -> Vec<Item> {
                    p.items.iter().filter_map(|x| parse_item(x)).collect()
                };
                if fresh && !force {
                    let p = prev.as_ref().unwrap();
                    items = cached(p);

                    status.state = SourceState::Cached;
                    status.fetched_at = p.fetched_at;
                } else if backed_off && !force {
                    // 上次失败且还没到重试时间：有旧数据就用旧的，没有就跳过
                    match prev.as_ref().filter(|p| !p.items.is_empty()) {
                        Some(p) => {
                            items = cached(p);

                            status.state = SourceState::Stale;
                            status.fetched_at = p.fetched_at;
                        }
                        None => items = vec![],
                    }
                    status.error = format!("连续失败 {fails} 次，稍后重试");
                } else {
                    match fetch_one(&client, &s).await {
                        Ok(got) => {
                            status.state = SourceState::Ok;
                            status.fetched_at = t;
                            entry = Some(SourceCacheEntry {
                                url: s.url.clone(),
                                fetched_at: t,
                                ok: true,
                                error: String::new(),
                                items: got.iter().map(item_str).collect(),
                                fails: 0,
                            });
                            items = got;
                        }
                        Err(e) => {
                            status.error = e.clone();
                            let prev_ok = prev
                                .as_ref()
                                .filter(|p| p.url == s.url && !p.items.is_empty());
                            items = prev_ok.map(&cached).unwrap_or_default();
                            status.state = if prev_ok.is_some() {
                                SourceState::Stale
                            } else if inline.is_empty() {
                                SourceState::Failed
                            } else {
                                SourceState::Builtin
                            };
                            status.fetched_at = prev_ok.map(|p| p.fetched_at).unwrap_or(0);
                            // 记下这次失败（保留上次成功的条目，供下次沿用）
                            entry = Some(SourceCacheEntry {
                                url: s.url.clone(),
                                fetched_at: t,
                                ok: false,
                                error: e,
                                items: prev_ok.map(|p| p.items.clone()).unwrap_or_default(),
                                fails: fails.saturating_add(1),
                            });
                        }
                    }
                }
                // 官方段以在线结果为准，内置条目只做兜底；其他类别合并内置条目
                if s.category != Category::Official || items.is_empty() {
                    items.extend(inline);
                }
            }
            if !cfg.ipv6 {
                items.retain(|i| !i.is_v6());
            }
            items.sort();
            items.dedup();
            status.count = items.len();
            (
                Fetched {
                    source: s,
                    items,
                    status,
                },
                entry,
            )
        }
    });

    let mut results: Vec<(usize, Fetched, Option<SourceCacheEntry>)> =
        stream::iter(jobs.enumerate())
            .map(|(i, j)| async move {
                let (f, e) = j.await;
                (i, f, e)
            })
            .buffer_unordered(16)
            .inspect(|(_, f, _)| rep.send(Event::Source(f.status.clone())))
            .collect()
            .await;
    results.sort_by_key(|r| r.0);

    let mut cache = cache;
    let mut dirty = false;
    let mut out = Vec::with_capacity(results.len());
    for (_, f, e) in results {
        if let Some(e) = e {
            cache.entries.insert(f.source.name.clone(), e);
            dirty = true;
        }
        out.push(f);
    }
    if dirty {
        let _ = cache.save(dir);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_from_mixed_text() {
        let body = r#"<td>104.16.1.2</td> {"ip":"172.64.3.4","v":"1.2.3"} 162.159.0.0/16
            10.0.0.1 104.18.5.6:443#HK 2606:4700::1111 2400:cb00::/32 time 12:30:45 ver 1.2.3.4.5"#;
        let items = extract_ips(body);
        let s: Vec<String> = items.iter().map(item_str).collect();
        assert!(s.contains(&"104.16.1.2".to_string()));
        assert!(s.contains(&"172.64.3.4".to_string()));
        assert!(s.contains(&"162.159.0.0/16".to_string()));
        assert!(s.contains(&"104.18.5.6:443".to_string()));
        assert!(s.contains(&"2606:4700::1111".to_string()));
        assert!(s.contains(&"2400:cb00::/32".to_string()));
        assert!(!s.iter().any(|x| x.starts_with("10.")));
        assert!(!s.iter().any(|x| x.starts_with("1.2.3")));
        assert_eq!(s.len(), 6, "{s:?}");
    }

    #[test]
    fn parse_manual_items() {
        assert_eq!(
            parse_item("104.16.1.2"),
            Some(Item::Ip("104.16.1.2".parse().unwrap()))
        );
        assert_eq!(
            parse_item("104.16.1.2:2053#HK"),
            Some(Item::Socket("104.16.1.2:2053".parse().unwrap()))
        );
        assert_eq!(
            parse_item("104.16.1.9/24"),
            Some(Item::Net("104.16.1.0/24".parse().unwrap()))
        );
        assert_eq!(
            parse_item("https://MFA.gov.ua/"),
            Some(Item::Domain("mfa.gov.ua".into()))
        );
        assert_eq!(
            parse_item("[2606:4700::1]:443"),
            Some(Item::Socket("[2606:4700::1]:443".parse().unwrap()))
        );
        assert_eq!(parse_item("192.168.1.1"), None);
        assert_eq!(parse_item("not a host"), None);
    }

    #[test]
    fn extract_domain_list() {
        let d = extract_domains("cf.090227.xyz\nwww.visa.cn, 1.2.3.4");
        assert_eq!(
            d,
            vec![
                Item::Domain("cf.090227.xyz".into()),
                Item::Domain("www.visa.cn".into())
            ]
        );
    }

    #[test]
    fn endpoints_preserve_ports_through_cache_text() {
        let items = extract_ips("104.16.1.2:80 104.16.1.2:2053 [2606:4700::1]:8443 8.8.4.4");
        assert_eq!(items.len(), 4);
        assert!(items.contains(&Item::Socket("104.16.1.2:80".parse().unwrap())));
        assert!(items.contains(&Item::Socket("104.16.1.2:2053".parse().unwrap())));
        assert!(items.contains(&Item::Socket("[2606:4700::1]:8443".parse().unwrap())));
        for i in items
            .into_iter()
            .chain(extract_domains("EXAMPLE.com:8443 example.com:2053"))
        {
            assert_eq!(parse_item(&item_str(&i)), Some(i));
        }
        assert_eq!(
            parse_item("https://EXAMPLE.com:443/path"),
            Some(Item::DomainPort("example.com".into(), 443))
        );
    }

    #[test]
    fn invalid_ports_and_cidrs_are_not_silently_downgraded() {
        for s in [
            "104.16.1.2:0",
            "104.16.1.2:65536",
            "104.16.1.2:443:1",
            "[2606:4700::1]:99999",
            "example.com:0",
            "example.com:65536",
            "104.16.1.2/99",
            "2606:4700::1/129",
        ] {
            assert_eq!(parse_item(s), None, "{s}");
        }
        assert!(
            extract_ips("104.16.1.2:0 104.16.1.2:123456 104.16.1.2:80:1 [2606:4700::1]:99999")
                .is_empty()
        );
    }
}
