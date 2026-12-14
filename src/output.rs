//! 按输出配额挑选结果，生成格式为 `地址:端口#标注` 的优选列表。
use crate::config::{limit, Config};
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
    let eligible = (0..rows.len()).filter(|&i| speed_ok(&rows[i], cfg));
    quota_indices(rows, cfg, eligible)
        .into_iter()
        .map(|i| rows[i].clone())
        .collect()
}

pub(crate) fn speed_ok(r: &Row, cfg: &Config) -> bool {
    !cfg.speed_enabled()
        || (r.speed_err.is_none()
            && r.speed_mbps
                .is_some_and(|v| v.is_finite() && v > 0.0 && v >= cfg.min_speed_mbps))
}

/// 按指定顺序分配名额，测速前也可用来挑出需要补测的候选。
pub(crate) fn quota_indices(
    rows: &[Row],
    cfg: &Config,
    order: impl Iterator<Item = usize>,
) -> Vec<usize> {
    let mut domains = 0usize;
    let mut proxies = 0usize;
    let mut seen = HashSet::new();
    let mut ok: Vec<usize> = order
        .filter(|&i| rows[i].stable && seen.insert(rows[i].key()))
        .collect();
    // 先按评分满足明确指定的名额，剩余位置由不限数量的类别和普通 IP 竞争。
    if cfg.domain_count > 0 || cfg.proxy_count > 0 {
        ok.sort_by_key(|&i| {
            let r = &rows[i];
            !((r.kind == Kind::Domain && cfg.domain_count > 0) || (r.proxy && cfg.proxy_count > 0))
        });
    }
    let mut per: HashMap<&str, usize> = HashMap::new();
    let mut segments: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for i in ok {
        if out.len() >= cfg.total {
            break;
        }
        let r = &rows[i];
        if r.kind == Kind::Domain {
            if domains < cfg.domain_slots() {
                domains += 1;
                out.push(i);
            }
            continue;
        }
        if r.proxy && proxies >= limit(cfg.proxy_count) {
            continue;
        }
        let n = per.entry(r.cc.as_str()).or_default();
        if *n >= limit(cfg.per_region) {
            continue;
        }
        let count = segments.entry(segment(r.ip)).or_default();
        if *count >= limit(cfg.per_seg) {
            continue;
        }
        *count += 1;
        proxies += r.proxy as usize;
        *n += 1;
        out.push(i);
    }
    out.sort_unstable();
    out
}

fn format_speed(v: f64) -> String {
    if v < 1.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.1}")
    }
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
            line.push_str(&format!(" {}MB/s", format_speed(v)));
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
            r.speed_mbps.map(format_speed).unwrap_or_default(),
            measured(format!("{:.0}", r.score)),
            measured(r.streak.to_string()),
            q(&r.sources.join("/")),
            q(&r.note.to_string())
        ));
    }
    out
}
