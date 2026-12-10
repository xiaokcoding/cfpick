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

pub fn format_line(r: &Row) -> String {
    let addr = if r.kind != Kind::Domain && r.ip.is_ipv6() {
        format!("[{}]", r.address)
    } else {
        r.address.clone()
    };
    format!("{}:{}#{}", addr, r.port, r.label)
}

pub fn format_list(rows: &[Row]) -> String {
    rows.iter().map(format_line).collect::<Vec<_>>().join("\n")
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Note;

    fn row(addr: &str, cc: &str, kind: Kind, stable: bool) -> Row {
        Row {
            address: addr.into(),
            ip: addr.parse().unwrap_or("1.1.1.1".parse().unwrap()),
            port: 443,
            explicit_port: false,
            kind,
            proxy: false,
            colo: String::new(),
            cc: cc.into(),
            latency_ms: 1.0,
            loss: 0.0,
            speed_mbps: None,
            speed_bytes: 0,
            speed_secs: 0.0,
            speed_end: String::new(),
            speed_avg: None,
            speed_n: 0,
            speed_err: None,
            speed_at: 0,
            speed_source: String::new(),
            sources: vec![],
            label: cc.into(),
            score: 0.0,
            streak: 0,
            stable,
            unstable_seg: false,
            resolved: 0,
            resolved_ok: 0,
            jitter_ms: 0.0,
            http_ms: None,
            extra: false,
            note: Note::default(),
        }
    }

    #[test]
    fn select_limits() {
        let mut rows = vec![
            row("104.16.0.1", "HK", Kind::Official, true),
            row("104.16.0.2", "HK", Kind::Official, true),
            row("104.16.0.3", "HK", Kind::Official, true),
            row("104.16.0.4", "JP", Kind::Official, false),
            row("104.16.0.5", "JP", Kind::Official, true),
            row("mfa.gov.ua", "", Kind::Domain, true),
            row("104.16.0.6", "US", Kind::Official, true),
        ];
        rows[5].label = "乌克兰官方".into();
        rows[3].note = Note::Unstable;
        let s = select(
            &rows,
            &Config {
                total: 4,
                per_region: 2,
                per_seg: 0,
                domain_count: 1,
                ..Default::default()
            },
        );
        let lines = format_list(&s);
        assert_eq!(
            lines,
            "104.16.0.1:443#HK\n104.16.0.2:443#HK\n104.16.0.5:443#JP\nmfa.gov.ua:443#乌克兰官方"
        );
        assert_eq!(
            select(
                &rows,
                &Config {
                    total: 10,
                    per_region: 0,
                    per_seg: 0,
                    domain_count: 0,
                    ..Default::default()
                }
            )
            .len(),
            5
        );
        // CSV 里没进决赛的地址：复测和评分列留空，原因照写
        let csv = format_csv(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert!(lines[0].starts_with("地址,端口,标注,"));
        assert!(
            lines[1].starts_with("104.16.0.1,443,HK,官方段,,HK,1,0%,0.0,"),
            "{}",
            lines[1]
        );
        assert!(lines[4].ends_with(",复测不稳定"), "{}", lines[4]);
    }

    #[test]
    fn labels_and_v6() {
        let cfg = Config::default();
        let mut r = row("2606:4700::1", "HK", Kind::Third, true);
        r.colo = "HKG".into();
        r.proxy = true;
        r.label = make_label(&r, &cfg);
        assert_eq!(format_line(&r), "[2606:4700::1]:443#HK-反代");
        let mut c2 = cfg.clone();
        c2.label_style = "colo".into();
        r.proxy = false;
        assert_eq!(make_label(&r, &c2), "HKG");
    }
}
