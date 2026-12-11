//! 输出：按总条数 / 每地区条数挑选，生成 edgetunnel 优选列表格式 `地址:端口#标注`。
use crate::config::Config;
use crate::model::{Kind, Row};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

pub(crate) fn segment(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            format!("{}.{}.{}", o[0], o[1], o[2])
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            format!("{:x}:{:x}:{:x}", s[0], s[1], s[2])
        }
    }
}

/// 标注：域名按来源，IP 按机房地区，反代 IP 加后缀。
pub fn make_label(row: &Row, cfg: &Config) -> String {
    if row.kind == Kind::Domain {
        return row.label.clone();
    }
    let region = if cfg.label_style == "colo" || row.cc.is_empty() {
        &row.colo
    } else {
        &row.cc
    };
    if row.proxy {
        format!("{}-{}", region, cfg.proxy_suffix)
    } else {
        region.clone()
    }
}

/// 从按评分排好序的行里挑出最终列表。只收每轮复测都达标的行。
pub fn select(rows: &[Row], cfg: &Config) -> Vec<Row> {
    let (total, per_region, domain_count) = (cfg.total, cfg.per_region, cfg.domain_count);
    let mut proxies = 0usize;
    let mut seen = HashSet::new();
    let ok: Vec<&Row> = rows
        .iter()
        .filter(|r| r.stable && seen.insert(r.key()))
        .collect();
    let domains: Vec<&Row> = ok
        .iter()
        .copied()
        .filter(|r| r.kind == Kind::Domain)
        // 域名最多占一半名额，条数很少时也不会把 IP 挤光
        .take(domain_count.min(total / 2))
        .collect();
    let mut per: HashMap<&str, usize> = HashMap::new();
    let mut segments: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Row> = vec![];
    let ip_quota = total.saturating_sub(domains.len());
    for r in ok.iter().filter(|r| r.kind != Kind::Domain) {
        if out.len() >= ip_quota {
            break;
        }
        if r.proxy && proxies >= cfg.proxy_count {
            continue;
        }
        let n = per.entry(r.cc.as_str()).or_default();
        if per_region > 0 && *n >= per_region {
            continue;
        }
        let count = segments.entry(segment(r.ip)).or_default();
        if cfg.per_seg > 0 && *count >= cfg.per_seg {
            continue;
        }
        *count += 1;
        proxies += r.proxy as usize;
        *n += 1;
        out.push((*r).clone());
    }
    out.extend(domains.into_iter().cloned());
    out
}

/// `metrics`：标注后面附带延迟和速度（没测速的只带延迟）。
pub fn format_line(r: &Row, metrics: bool) -> String {
    let addr = if r.kind != Kind::Domain && r.ip.is_ipv6() {
        format!("[{}]", r.address)
    } else {
        r.address.clone()
    };
    let mut line = format!("{}:{}#{}", addr, r.port, r.label);
    if metrics {
        line.push_str(&format!(" {:.0}ms", r.latency_ms));
        if let Some(v) = r.speed_mbps {
            line.push_str(&format!(" {v:.1}MB/s"));
        }
    }
    line
}

pub fn format_list(rows: &[Row], metrics: bool) -> String {
    rows.iter()
        .map(|r| format_line(r, metrics))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn format_csv(rows: &[Row]) -> String {
    let mut out =
        String::from("地址,端口,标注,类型,机房,地区,延迟ms,TCP失败率,抖动ms,HTTP响应头ms,速度MB/s,评分,连续达标,来源,备注\n");
    let q = |s: &str| {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    for r in rows {
        // 没进决赛的地址没做复测和评分，这几列留空而不是写 0
        let measured = |v: String| if r.extra { String::new() } else { v };
        out.push_str(&format!(
            "{},{},{},{},{},{},{:.0},{},{},{},{},{},{},{},{}\n",
            q(&r.address),
            r.port,
            q(&r.label),
            r.kind.zh(),
            r.colo,
            r.cc,
            r.latency_ms,
            measured(format!("{:.0}%", r.loss * 100.0)),
            measured(format!("{:.1}", r.jitter_ms)),
            r.http_ms.map(|v| format!("{v:.0}")).unwrap_or_default(),
            r.speed_mbps.map(|v| format!("{v:.1}")).unwrap_or_default(),
            measured(format!("{:.0}", r.score)),
            measured(r.streak.to_string()),
            q(&r.sources.join("/")),
            q(&r.note.to_string())
        ));
    }
    out
}
