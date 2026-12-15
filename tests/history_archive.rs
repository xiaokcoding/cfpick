use cfpick::config::DataDir;
use cfpick::model::{NetInfo, Row, RunResult};
use cfpick::store::{NetState, MAX_HISTORY};
use serde_json::json;
use std::fs;

fn result(started: u64, stable_count: usize) -> RunResult {
    let net = NetInfo {
        id: "AS4801".into(),
        name: "Test Network".into(),
        ..Default::default()
    };
    let rows: Vec<Row> = (0..stable_count)
        .map(|i| {
            serde_json::from_value(json!({
                "address": format!("192.0.2.{}", i + 1),
                "ip": format!("192.0.2.{}", i + 1),
                "port": 443,
                "kind": "third",
                "latency_ms": 50.0,
                "stable": true
            }))
            .unwrap()
        })
        .collect();
    serde_json::from_value(json!({
        "started": started,
        "secs": 12.5,
        "mode": "quick",
        "verify_host": "speed.cloudflare.com",
        "network": net,
        "warnings": [],
        "stats": {
            "candidates": 0,
            "tcp_ok": 0,
            "verified": 0,
            "finalists": 0,
            "speed_tested": 0,
            "segs_total": 0,
            "segs_scanned": 0,
            "segs_skipped_dead": 0
        },
        "rows": rows,
        "sources": [],
        "colos": []
    }))
    .unwrap()
}

#[test]
fn archives_previous_results_and_reads_them_back() {
    let path = std::env::temp_dir().join(format!("cfpick-history-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    let dir = DataDir::resolve(Some(path.clone())).unwrap();

    let net = NetInfo {
        id: "AS4801".into(),
        name: "Test Network".into(),
        ..Default::default()
    };
    let mut state = NetState {
        network: net,
        last: Some(result(100, 2)),
        ..Default::default()
    };
    state.save(&dir).unwrap();
    state.archive_last(&dir, 200).unwrap();

    assert_eq!(state.history.len(), 1);
    assert_eq!(state.history[0].started, 100);
    assert_eq!(state.history[0].stable, 2);
    assert_eq!(state.load_result(&dir, 100).unwrap().started, 100);
    assert!(state.load_result(&dir, 200).is_none());

    state.last = Some(result(200, 1));
    state.save(&dir).unwrap();
    state.archive_last(&dir, 300).unwrap();
    assert_eq!(state.history.len(), 2);
    assert_eq!(state.history[1].started, 200);
    assert_eq!(state.load_result(&dir, 100).unwrap().rows.len(), 2);
    assert_eq!(state.load_result(&dir, 200).unwrap().rows.len(), 1);

    fs::remove_dir_all(&path).unwrap();
}

#[test]
fn keeps_only_the_latest_history_snapshots() {
    let path = std::env::temp_dir().join(format!("cfpick-history-max-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    let dir = DataDir::resolve(Some(path.clone())).unwrap();

    let net = NetInfo {
        id: "AS4801".into(),
        name: "Test Network".into(),
        ..Default::default()
    };
    let mut state = NetState {
        network: net,
        ..Default::default()
    };
    for i in 0..(MAX_HISTORY as u64 + 5) {
        state.last = Some(result(100 + i, 1));
        state.archive_last(&dir, 200 + i).unwrap();
    }
    assert_eq!(state.history.len(), MAX_HISTORY);
    assert_eq!(state.history[0].started, 105);
    assert!(state.load_result(&dir, 100).is_none());
    assert!(state.load_result(&dir, 105).is_some());

    fs::remove_dir_all(&path).unwrap();
}
