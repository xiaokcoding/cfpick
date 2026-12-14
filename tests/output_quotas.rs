use cfpick::config::Config;
use cfpick::model::{Kind, Row};
use cfpick::output::select;

fn row(id: u8, kind: Kind) -> Row {
    serde_json::from_value(serde_json::json!({
        "address": format!("item-{id}"),
        "ip": format!("192.0.2.{id}"),
        "port": 443,
        "kind": kind,
        "proxy": kind == Kind::Proxy,
        "cc": "HK",
        "latency_ms": 10,
        "speed_mbps": 8.0,
        "stable": true
    }))
    .unwrap()
}

#[test]
fn only_successful_latest_measurements_at_or_above_minimum_are_selected() {
    let mut cfg = Config::default();
    assert_eq!(cfg.min_speed_mbps, 5.0);
    let mut rows: Vec<_> = (1..=6).map(|i| row(i, Kind::Third)).collect();
    rows[0].speed_mbps = None;
    rows[1].speed_mbps = Some(0.0);
    rows[2].speed_mbps = Some(4.999);
    rows[2].speed_avg = Some(15.0);
    rows[3].speed_err = Some("timeout".into());
    rows[4].speed_mbps = Some(5.0);
    rows[4].speed_avg = Some(2.0);
    rows[5].speed_mbps = Some(0.03);
    let picked = select(&rows, &cfg);
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].address, "item-5");
    assert!(cfpick::output::format_line(&rows[5], true).contains("0.03MB/s"));
    cfg.min_speed_mbps = 0.0;
    assert_eq!(select(&rows, &cfg).len(), 3);
    cfg.speed_count = 0;
    assert_eq!(select(&rows, &cfg).len(), 6);
}

#[test]
fn defaults_keep_score_order_without_reserving_domains() {
    let cfg = Config {
        total: 3,
        ..Config::default()
    };
    let rows = [
        row(1, Kind::Proxy),
        row(2, Kind::Third),
        row(3, Kind::Third),
        row(4, Kind::Domain),
    ];
    let picked = select(&rows, &cfg);
    assert_eq!(picked.len(), 3);
    assert_eq!(picked[0].kind, Kind::Proxy);
    assert_eq!(picked[2].address, "item-3");
}

#[test]
fn requested_slots_can_exceed_half_and_unused_slots_are_filled() {
    let mut cfg = Config {
        total: 3,
        domain_count: 2,
        proxy_count: 1,
        ..Config::default()
    };
    let rows = [
        row(1, Kind::Third),
        row(2, Kind::Domain),
        row(3, Kind::Proxy),
        row(4, Kind::Domain),
    ];
    let picked = select(&rows, &cfg);
    assert_eq!(picked.len(), 3);
    assert_eq!(picked.iter().filter(|r| r.kind == Kind::Domain).count(), 2);
    assert!(picked[1].proxy);
    assert_eq!(select(&rows[..3], &cfg).len(), 3);
    cfg.domain_count = 0;
    cfg.proxy_count = 0;
    assert_eq!(select(&rows, &cfg).len(), 1);
}

#[test]
fn region_and_segment_caps_apply_to_ips_only() {
    let mut rows = [
        row(1, Kind::Third),
        row(2, Kind::Proxy),
        row(3, Kind::Domain),
    ];
    let mut cfg = Config {
        per_region: 1,
        ..Config::default()
    };
    assert_eq!(select(&rows, &cfg).len(), 2);
    rows[1].cc = "JP".into();
    assert_eq!(select(&rows, &cfg).len(), 3);
    cfg.per_seg = 1;
    assert_eq!(select(&rows, &cfg).len(), 2);
    cfg.per_seg = 0;
    assert_eq!(select(&rows, &cfg)[0].kind, Kind::Domain);
    cfg.per_seg = -1;
    cfg.per_region = 0;
    assert_eq!(select(&rows, &cfg).len(), 1);
}

#[test]
fn quota_fields_accept_only_minus_one_or_nonnegative_integers() {
    for field in ["per_region", "per_seg", "domain_count", "proxy_count"] {
        let cfg = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(cfg[field], -1);
        for value in ["-2", "0.5"] {
            assert!(toml::from_str::<Config>(&format!("{field} = {value}")).is_err());
        }
        for value in [-1, 0, 42] {
            let cfg: Config = toml::from_str(&format!("{field} = {value}")).unwrap();
            assert_eq!(serde_json::to_value(cfg).unwrap()[field], value);
        }
    }
}
