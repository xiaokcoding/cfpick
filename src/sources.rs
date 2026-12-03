//! 来源抓取：按配置拉取、自动提取 IP / CIDR / 域名、按更新频率缓存，单个来源失败不影响整体。
use crate::config::{now, Category, Config, DataDir, Source};
use crate::model::{Event, Reporter, SourceStatus};
use crate::store::{SourceCache, SourceCacheEntry};
use futures::stream::{self, StreamExt};
use ipnet::IpNet;
use regex::Regex;
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Item {
    Ip(IpAddr),
    Net(IpNet),
    Domain(String),
}

impl Item {
    pub fn is_v6(&self) -> bool {
        match self {
            Item::Ip(ip) => ip.is_ipv6(),
            Item::Net(n) => matches!(n, IpNet::V6(_)),
            Item::Domain(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Fetched {
    pub source: Source,
    pub items: Vec<Item>,
    /// 来源里写明了端口的 IPv4（如 `1.2.3.4:2053`）。反代 IP 往往只开这个端口。
    pub ports: HashMap<IpAddr, u16>,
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
    // [v6]:port
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((a, _)) = rest.split_once(']') {
            if let Ok(ip) = a.parse::<IpAddr>() {
                return ip_global(ip).then_some(Item::Ip(ip));
            }
        }
    }
    // ip:port
    if let Some((h, p)) = s.rsplit_once(':') {
        if p.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(ip) = h.parse::<Ipv4Addr>() {
                return v4_global(ip).then_some(Item::Ip(IpAddr::V4(ip)));
            }
        }
    }
    let host = crate::config::clean_host(s);
    let host = host.trim_start_matches("*.").to_string();
    domain_re().is_match(&host).then_some(Item::Domain(host))
}

fn v4_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})(/\d{1,2})?").unwrap())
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
    R.get_or_init(|| Regex::new(r"(?:[a-zA-Z0-9][a-zA-Z0-9-]{0,62}\.)+[a-zA-Z]{2,}").unwrap())
}

fn v4_port_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}):(\d{2,5})").unwrap())
}

/// 提取正文里 `IPv4:端口` 形式的端口。
pub fn extract_ports(body: &str) -> HashMap<IpAddr, u16> {
    let bytes = body.as_bytes();
    let mut out = HashMap::new();
    for c in v4_port_re().captures_iter(body) {
        let m = c.get(0).unwrap();
        let before = m.start().checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(m.end()).copied();
        if before.is_some_and(|b| b.is_ascii_digit() || b == b'.' || b == b':')
            || after.is_some_and(|b| b.is_ascii_digit() || b == b':')
        {
            continue;
        }
        if let (Ok(ip), Ok(p)) = (c[1].parse::<Ipv4Addr>(), c[2].parse::<u16>()) {
            if p != 0 && v4_global(ip) {
                out.entry(IpAddr::V4(ip)).or_insert(p);
            }
        }
    }
    out
}

/// 从任意正文（文本、HTML、JSON、CSV）里提取 IP 和 CIDR。
pub fn extract_ips(body: &str) -> Vec<Item> {
    let mut out = BTreeSet::new();
    let bytes = body.as_bytes();
    for c in v4_re().captures_iter(body) {
        let m = c.get(0).unwrap();
        // 前后不能紧挨着数字或「.数字」，避免把版本号、长数字串截成 IP
        let before = m.start().checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(m.end()).copied();
        if before.is_some_and(|b| b.is_ascii_digit() || b == b'.')
            || after.is_some_and(|b| b.is_ascii_digit())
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
        if before.is_some_and(|b| b.is_ascii_hexdigit() || b == b':') {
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
        let d = m.as_str().to_lowercase();
        if d.parse::<Ipv4Addr>().is_err() {
            out.insert(Item::Domain(d));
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
        Item::Net(n) => n.to_string(),
        Item::Domain(d) => d.clone(),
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

async fn fetch_one(
    client: &reqwest::Client,
    s: &Source,
) -> Result<(Vec<Item>, HashMap<IpAddr, u16>), String> {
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
    Ok((items, extract_ports(&body)))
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

    let jobs = sources.iter().cloned().map(|s| {
        let client = client.clone();
        let prev = cache.entries.get(&s.name).cloned();
        let cfg = cfg.clone();
        async move {
            let mut status = SourceStatus {
                name: s.name.clone(),
                ..Default::default()
            };
            let inline: Vec<Item> = s.items.iter().filter_map(|x| parse_item(x)).collect();
            let mut ports = extract_ports(&s.items.join("\n"));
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
                status.state = "skipped".into();
                status.error = why.into();
                return (
                    Fetched {
                        source: s,
                        items: vec![],
                        ports: HashMap::new(),
                        status,
                    },
                    None,
                );
            }
            let mut entry = None;
            let mut items: Vec<Item>;
            if s.url.is_empty() {
                items = inline;
                status.state = "builtin".into();
            } else {
                let fresh = prev.as_ref().is_some_and(|p| {
                    p.ok && p.url == s.url
                        && (t.saturating_sub(p.fetched_at) as f64) < s.ttl_hours * 3600.0
                });
                let cached = |p: &SourceCacheEntry| -> Vec<Item> {
                    p.items.iter().filter_map(|x| parse_item(x)).collect()
                };
                if fresh && !force {
                    let p = prev.as_ref().unwrap();
                    items = cached(p);
                    ports.extend(extract_ports(&p.items.join("\n")));
                    status.state = "cached".into();
                    status.fetched_at = p.fetched_at;
                } else {
                    match fetch_one(&client, &s).await {
                        Ok((got, got_ports)) => {
                            status.state = "ok".into();
                            status.fetched_at = t;
                            entry = Some(SourceCacheEntry {
                                url: s.url.clone(),
                                fetched_at: t,
                                ok: true,
                                error: String::new(),
                                items: got
                                    .iter()
                                    .map(|i| match i {
                                        Item::Ip(ip) if got_ports.contains_key(ip) => {
                                            format!("{}:{}", ip, got_ports[ip])
                                        }
                                        _ => item_str(i),
                                    })
                                    .collect(),
                            });
                            ports.extend(got_ports);
                            items = got;
                        }
                        Err(e) => {
                            status.error = e.clone();
                            match prev
                                .as_ref()
                                .filter(|p| p.url == s.url && !p.items.is_empty())
                            {
                                Some(p) => {
                                    // 抓取失败：沿用上次成功的数据
                                    items = cached(p);
                                    ports.extend(extract_ports(&p.items.join("\n")));
                                    status.state = "stale".into();
                                    status.fetched_at = p.fetched_at;
                                }
                                None => {
                                    items = vec![];
                                    status.state = if inline.is_empty() {
                                        "failed"
                                    } else {
                                        "builtin"
                                    }
                                    .into();
                                }
                            }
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
                    ports,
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
        assert!(s.contains(&"104.18.5.6".to_string()));
        assert!(s.contains(&"2606:4700::1111".to_string()));
        assert!(s.contains(&"2400:cb00::/32".to_string()));
        assert!(!s.iter().any(|x| x.starts_with("10.")));
        assert!(!s.iter().any(|x| x.starts_with("1.2.3")));
        assert_eq!(s.len(), 6, "{s:?}");
    }

    #[test]
    fn ports_from_text() {
        let p = extract_ports(
            "104.16.1.2:2053#HK 8.8.4.4 1.2.3.4:443, 5.6.7.8:123456 12:30:45 9.9.9.9:80:1",
        );
        assert_eq!(p.get(&"104.16.1.2".parse().unwrap()), Some(&2053));
        assert_eq!(p.get(&"1.2.3.4".parse().unwrap()), Some(&443));
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn parse_manual_items() {
        assert_eq!(
            parse_item("104.16.1.2"),
            Some(Item::Ip("104.16.1.2".parse().unwrap()))
        );
        assert_eq!(
            parse_item("104.16.1.2:2053#HK"),
            Some(Item::Ip("104.16.1.2".parse().unwrap()))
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
            Some(Item::Ip("2606:4700::1".parse().unwrap()))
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
}
