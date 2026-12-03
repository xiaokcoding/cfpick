use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Official,
    Third,
    Proxy,
    Domain,
    Manual,
}

impl Kind {
    pub fn zh(&self) -> &'static str {
        match self {
            Kind::Official => "官方段",
            Kind::Third => "第三方优选",
            Kind::Proxy => "反代IP",
            Kind::Domain => "优选域名",
            Kind::Manual => "手动导入",
        }
    }
}

/// 结果表的一行。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    /// 输出用的地址：IP 或域名。
    pub address: String,
    /// 实际探测的 IP（域名取其解析结果里最好的一个）。
    pub ip: IpAddr,
    pub port: u16,
    pub kind: Kind,
    /// 是否反代 IP（不在 CF 网段，流量经第三方转发）。
    #[serde(default)]
    pub proxy: bool,
    #[serde(default)]
    pub colo: String,
    #[serde(default)]
    pub cc: String,
    pub latency_ms: f64,
    #[serde(default)]
    pub loss: f64,
    #[serde(default)]
    pub speed_mbps: Option<f64>,
    #[serde(default)]
    pub speed_err: Option<String>,
    #[serde(default)]
    pub speed_at: u64,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub score: f64,
    /// 连续多少次运行进入决赛并达标。
    #[serde(default)]
    pub streak: u32,
    /// 本次决赛每一轮复测都达标。
    #[serde(default)]
    pub stable: bool,
    /// 所在 /24 段内抽样结果不一致。
    #[serde(default)]
    pub unstable_seg: bool,
    /// 域名：解析出的 IP 数 / 通过数。
    #[serde(default)]
    pub resolved: usize,
    #[serde(default)]
    pub resolved_ok: usize,
    /// 决赛复测里各次握手延迟的标准差（毫秒）。
    #[serde(default)]
    pub jitter_ms: f64,
    /// TLS 握手 + HTTP 首字节的耗时（毫秒）。
    #[serde(default)]
    pub http_ms: Option<f64>,
    /// 通过了可用性验证，但延迟排名靠后没进决赛（没做复测和测速）。
    #[serde(default)]
    pub extra: bool,
    /// 未达标原因（达标时为空）。
    #[serde(default)]
    pub note: String,
}

impl Row {
    pub fn key(&self) -> String {
        format!("{}|{}", self.address, self.port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NetInfo {
    /// 历史存档用的网络标识。
    pub id: String,
    pub name: String,
    pub ip: String,
    #[serde(default)]
    pub asn: String,
    #[serde(default)]
    pub isp: String,
    #[serde(default)]
    pub location: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceStatus {
    pub name: String,
    /// ok / cached / stale / failed / skipped / builtin
    pub state: String,
    pub count: usize,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub fetched_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Stats {
    pub candidates: usize,
    pub tcp_ok: usize,
    pub verified: usize,
    pub finalists: usize,
    pub speed_tested: usize,
    pub segs_total: usize,
    pub segs_scanned: usize,
    pub segs_skipped_dead: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RunResult {
    pub started: u64,
    pub secs: f64,
    /// full / quick
    pub mode: String,
    pub verify_host: String,
    pub network: NetInfo,
    pub warnings: Vec<String>,
    pub stats: Stats,
    /// 全部达标的决赛行，按综合评分排序。
    pub rows: Vec<Row>,
    pub sources: Vec<SourceStatus>,
    /// 各机房的可用 IP 数和最低延迟（不受「指定地区」影响）。
    #[serde(default)]
    pub colos: Vec<ColoStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ColoStat {
    pub colo: String,
    pub cc: String,
    pub count: usize,
    pub best_ms: f64,
}

/// 走势图上的一个点：一次运行的概况。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RunPoint {
    pub t: u64,
    pub mode: String,
    pub stable: usize,
    /// 入选地址的平均延迟、最低延迟（毫秒）。
    pub avg_ms: f64,
    pub best_ms: f64,
    /// 入选地址里有测速结果的平均速度（MB/s）。
    pub avg_speed: Option<f64>,
    pub secs: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Started {
        mode: String,
    },
    Log {
        level: String,
        msg: String,
    },
    Stage {
        id: String,
        name: String,
        done: usize,
        total: usize,
        passed: usize,
        finished: bool,
    },
    Source(SourceStatus),
    Network(NetInfo),
    Finished {
        ok: bool,
        error: String,
    },
}

/// 进度上报 + 取消。引擎只管往这里发，命令行和网页各自订阅。
#[derive(Clone)]
pub struct Reporter {
    tx: broadcast::Sender<Event>,
    cancel: Arc<AtomicBool>,
}

impl Default for Reporter {
    fn default() -> Self {
        Self::new()
    }
}

impl Reporter {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(4096);
        Self {
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
    }
    pub fn info(&self, msg: impl Into<String>) {
        self.send(Event::Log {
            level: "info".into(),
            msg: msg.into(),
        });
    }
    pub fn warn(&self, msg: impl Into<String>) {
        self.send(Event::Log {
            level: "warn".into(),
            msg: msg.into(),
        });
    }
    pub fn stage(
        &self,
        id: &str,
        name: &str,
        done: usize,
        total: usize,
        passed: usize,
        finished: bool,
    ) {
        self.send(Event::Stage {
            id: id.into(),
            name: name.into(),
            done,
            total,
            passed,
            finished,
        });
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
    pub fn reset(&self) {
        self.cancel.store(false, Ordering::SeqCst);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

const COLOS: &str = include_str!("../assets/colos.csv");

fn colo_map() -> &'static HashMap<&'static str, (&'static str, &'static str)> {
    static M: OnceLock<HashMap<&'static str, (&'static str, &'static str)>> = OnceLock::new();
    M.get_or_init(|| {
        COLOS
            .lines()
            .filter_map(|l| {
                let mut it = l.splitn(3, ',');
                Some((it.next()?, (it.next()?, it.next().unwrap_or(""))))
            })
            .collect()
    })
}

/// 机房代码 → 国家/地区代码，例如 HKG → HK。未知机房返回机房代码本身。
pub fn colo_cc(colo: &str) -> String {
    colo_map()
        .get(colo)
        .map(|(cc, _)| cc.to_string())
        .unwrap_or_else(|| colo.to_string())
}

pub fn colo_city(colo: &str) -> &'static str {
    colo_map().get(colo).map(|(_, c)| *c).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colo_lookup() {
        assert_eq!(colo_cc("HKG"), "HK");
        assert_eq!(colo_cc("NRT"), "JP");
        assert_eq!(colo_cc("ZZZ"), "ZZZ");
        assert_eq!(colo_city("LAX"), "Los Angeles");
    }
}
