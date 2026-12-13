use cfpick::config::{Config, DataDir};
use std::fs;

const PORTS: [u16; 13] = [
    443, 2053, 2083, 2087, 2096, 8443, 80, 8080, 8880, 2052, 2082, 2086, 2095,
];

#[test]
fn fresh_and_empty_configs_use_all_service_ports() {
    let mut cfg = Config::default();
    assert!(cfg.all_ports);
    assert_eq!(cfg.ports, PORTS);
    cfg.ports.clear();
    cfg.sanitize();
    assert_eq!(cfg.ports, PORTS);
}

#[test]
fn upgrade_only_changes_the_old_single_port_default_once() {
    let path = std::env::temp_dir().join(format!("cfpick-ports-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = DataDir(path);
    let mut cfg = Config {
        schema: 7,
        ports: vec![443, 8443],
        all_ports: false,
        ..Config::default()
    };
    dir.save_config(&cfg).unwrap();
    dir.migrate().unwrap();
    let custom = dir.load_config().unwrap();
    assert_eq!(custom.ports, cfg.ports);
    assert!(!custom.all_ports);

    cfg.ports = vec![443];
    dir.save_config(&cfg).unwrap();
    dir.migrate().unwrap();
    let mut upgraded = dir.load_config().unwrap();
    assert_eq!(upgraded.ports, PORTS);
    assert!(upgraded.all_ports);

    upgraded.ports = vec![443];
    dir.save_config(&upgraded).unwrap();
    dir.migrate().unwrap();
    assert_eq!(dir.load_config().unwrap().ports, [443]);
    fs::remove_file(dir.config_path()).unwrap();
    fs::remove_file(dir.sources_path()).unwrap();
    fs::remove_dir(dir.path()).unwrap();
}
