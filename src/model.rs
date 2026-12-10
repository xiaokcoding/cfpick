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

/// 一个地址没入选（或只是备选）的原因。存档和前端里就是一段中文说明；引擎里按变体赋值，不手拼字符串。
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Note {
    /// 达标，没有原因。
    #[default]
    Ok,
    /// 决赛复测里有轮次没通过。
    Unstable,
    /// 丢包超过上限，附百分比。
    LossOver(f64),
    /// 复测后的延迟超过上限。
    LatencyOver,
    /// 复测后的延迟低于下限（可能被代理劫持）。
    LatencyUnder,
    /// HTTPS 复测里有一次失败，附原因。
    HttpsFailed(String),
    /// 节点握手返回了别的状态码。
    WsStatus(u16),
    /// 节点握手失败，附原因。
    WsFailed(String),
    /// 别的地址都能测速、唯独它失败，附原因。
    SpeedFailed(String),
    /// 速度低于下限。
    SpeedUnder,
    /// 设了速度下限，但它没有测速结果。
    NoSpeed,
    /// 可用，但延迟排名靠后没进决赛。
    NotFinalist,
    /// 认不出的说明，原样保留。
    Other(String),
}

impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ok => Ok(()),
            Self::Unstable => write!(f, "复测不稳定"),
            Self::LossOver(pct) => write!(f, "丢包 {pct:.0}% 超限"),
            Self::LatencyOver => write!(f, "延迟超限"),
            Self::LatencyUnder => write!(f, "延迟低于下限（可能被代理劫持）"),
            Self::HttpsFailed(e) => write!(f, "HTTPS 复测失败：{e}"),
            Self::WsStatus(c) => write!(f, "节点握手返回 HTTP {c}"),
            Self::WsFailed(e) => write!(f, "节点握手失败：{e}"),
            Self::SpeedFailed(e) => write!(f, "测速失败：{e}"),
            Self::SpeedUnder => write!(f, "速度低于下限"),
            Self::NoSpeed => write!(f, "没有测速结果，无法确认达到速度下限"),
            Self::NotFinalist => write!(f, "可用，延迟排名靠后没进决赛"),
            Self::Other(s) => f.write_str(s),
        }
    }
}

/// 存档里就是那段说明文字：写出去用 Display，读回来能认的还原成对应变体，认不出的原样保留。
impl Serialize for Note {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Note {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let pct = |x: &str| {
            x.strip_prefix("丢包 ")
                .and_then(|x| x.strip_suffix("% 超限"))
                .and_then(|x| x.parse::<f64>().ok())
        };
        Ok(match s.as_str() {
            "" => Self::Ok,
            "复测不稳定" => Self::Unstable,
            "延迟超限" => Self::LatencyOver,
            "延迟低于下限（可能被代理劫持）" => Self::LatencyUnder,
            "速度低于下限" => Self::SpeedUnder,
            "没有测速结果，无法确认达到速度下限" => Self::NoSpeed,
            "可用，延迟排名靠后没进决赛" => Self::NotFinalist,
            _ => {
                if let Some(e) = s.strip_prefix("HTTPS 复测失败：") {
                    Self::HttpsFailed(e.to_string())
                } else if let Some(e) = s.strip_prefix("节点握手失败：") {
                    Self::WsFailed(e.to_string())
                } else if let Some(e) = s.strip_prefix("测速失败：") {
                    Self::SpeedFailed(e.to_string())
                } else if let Some(c) = s
                    .strip_prefix("节点握手返回 HTTP ")
                    .and_then(|c| c.parse().ok())
                {
                    Self::WsStatus(c)
                } else if let Some(p) = pct(&s) {
                    Self::LossOver(p)
                } else {
                    Self::Other(s)
                }
            }
        })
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
    /// 来源明确指定端口时，不再自动替换它。
    #[serde(default)]
    pub explicit_port: bool,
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
    /// 本次测速实际计入的正文数据量。
    #[serde(default)]
    pub speed_bytes: u64,
    /// 本次测速有效采样时长（秒）。
    #[serde(default)]
    pub speed_secs: f64,
    /// 测量结束方式，例如 `window` 或 `response_complete`。
    #[serde(default)]
    pub speed_end: String,
    /// 速度的指数滑动平均（MB/s），评分优先用它，抵消单次采样抖动。
    #[serde(default)]
    pub speed_avg: Option<f64>,
    /// 参与滑动平均的测速样本数。
    #[serde(default)]
    pub speed_n: u32,
    #[serde(default)]
    pub speed_err: Option<String>,
    #[serde(default)]
    pub speed_at: u64,
    /// 实际使用的测速地址；不同地址的样本不混入同一个平均值。
    #[serde(default)]
    pub speed_source: String,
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
    /// TCP / TLS 建连到收到完整 HTTP 响应头的耗时（毫秒）。
    #[serde(default)]
    pub http_ms: Option<f64>,
    /// 通过了可用性验证，但延迟排名靠后没进决赛（没做复测和测速）。
    #[serde(default)]
    pub extra: bool,
    /// 没入选（或只是备选）的原因，达标时为空。
    #[serde(default)]
    pub note: Note,
}

impl Row {
    pub fn clear_speed(&mut self) {
        self.speed_mbps = None;
        self.speed_bytes = 0;
        self.speed_secs = 0.0;
        self.speed_end.clear();
        self.speed_avg = None;
        self.speed_n = 0;
        self.speed_err = None;
        self.speed_at = 0;
        self.speed_source.clear();
    }

    pub fn measured_speed(&self) -> Option<f64> {
        if self.speed_err.is_some() {
            return None;
        }
        self.speed_mbps.filter(|v| v.is_finite() && *v >= 0.0)?;
        self.speed_avg
            .or(self.speed_mbps)
            .filter(|v| v.is_finite() && *v >= 0.0)
    }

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

/// 来源本次抓取的状态。序列化为小写单词，与旧存档 / 前端取值一致。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum SourceState {
    /// 刚抓取成功。
    Ok,
    /// 缓存有效期内，直接用缓存。
    Cached,
    /// 抓取失败，沿用上次成功的数据。
    Stale,
    /// 抓取失败且没有旧数据。
    #[default]
    Failed,
    /// 按开关跳过（停用 / IPv6 关 / 反代关）。
    Skipped,
    /// 内置条目（无网址，或抓取失败但有内置兜底）。
    Builtin,
    /// 认不出的取值（新版本写的存档），不让整个历史文件因此读不出来。
    #[serde(other)]
    Unknown,
}

impl SourceState {
    /// 本次没拿到新鲜数据（失败或沿用旧数据）。
    pub fn is_bad(self) -> bool {
        matches!(self, Self::Failed | Self::Stale)
    }
}

/// 扫描模式（存档和事件里用；引擎内部的三态见 engine::Mode）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Full,
    #[default]
    Quick,
}

impl RunMode {
    pub fn zh(self) -> &'static str {
        match self {
            Self::Full => "全量扫描",
            Self::Quick => "日常复测",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceStatus {
    pub name: String,
    #[serde(default)]
    pub state: SourceState,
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
    #[serde(default)]
    pub mode: RunMode,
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
    #[serde(default)]
    pub mode: RunMode,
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
        mode: RunMode,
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

    #[test]
    fn wire_values_unchanged() {
        // 存档和前端用的是这些字符串：换成了枚举，取值不能变
        assert_eq!(serde_json::to_string(&RunMode::Full).unwrap(), "\"full\"");
        assert_eq!(serde_json::to_string(&RunMode::Quick).unwrap(), "\"quick\"");
        for (s, text) in [
            (SourceState::Ok, "ok"),
            (SourceState::Cached, "cached"),
            (SourceState::Stale, "stale"),
            (SourceState::Failed, "failed"),
            (SourceState::Skipped, "skipped"),
            (SourceState::Builtin, "builtin"),
        ] {
            assert_eq!(serde_json::to_string(&s).unwrap(), format!("\"{text}\""));
            assert_eq!(
                serde_json::from_str::<SourceState>(&format!("\"{text}\"")).unwrap(),
                s
            );
        }
        assert!(SourceState::Failed.is_bad() && SourceState::Stale.is_bad());
        assert!(!SourceState::Ok.is_bad() && !SourceState::Cached.is_bad());
        // 旧存档里没有的取值不能让整个历史读不出来
        assert_eq!(
            serde_json::from_str::<SourceState>("\"whatever\"").unwrap(),
            SourceState::Unknown
        );
        // 存档里的扫描方式是字符串；没写的按日常复测
        let mut v = serde_json::to_value(RunResult::default()).unwrap();
        v["mode"] = "full".into();
        assert_eq!(
            serde_json::from_value::<RunResult>(v).unwrap().mode,
            RunMode::Full
        );
        let mut v = serde_json::to_value(RunResult::default()).unwrap();
        v.as_object_mut().unwrap().remove("mode");
        assert_eq!(
            serde_json::from_value::<RunResult>(v).unwrap().mode,
            RunMode::Quick
        );
    }

    #[test]
    fn note_text_roundtrip() {
        // 展示文案不变：存档和前端直接显示这些文字
        assert_eq!(Note::Ok.to_string(), "");
        assert_eq!(Note::Unstable.to_string(), "复测不稳定");
        assert_eq!(Note::LossOver(12.4).to_string(), "丢包 12% 超限");
        assert_eq!(Note::LatencyOver.to_string(), "延迟超限");
        assert_eq!(
            Note::LatencyUnder.to_string(),
            "延迟低于下限（可能被代理劫持）"
        );
        assert_eq!(
            Note::HttpsFailed("HTTP 403".into()).to_string(),
            "HTTPS 复测失败：HTTP 403"
        );
        assert_eq!(Note::WsStatus(502).to_string(), "节点握手返回 HTTP 502");
        assert_eq!(
            Note::WsFailed("TLS 超时".into()).to_string(),
            "节点握手失败：TLS 超时"
        );
        assert_eq!(
            Note::SpeedFailed("连接被关闭".into()).to_string(),
            "测速失败：连接被关闭"
        );
        assert_eq!(Note::SpeedUnder.to_string(), "速度低于下限");
        assert_eq!(
            Note::NoSpeed.to_string(),
            "没有测速结果，无法确认达到速度下限"
        );
        assert_eq!(Note::NotFinalist.to_string(), "可用，延迟排名靠后没进决赛");
        // 存档里就是这段文字：写出去再读回来是同一个变体
        let all = [
            Note::Ok,
            Note::Unstable,
            Note::LossOver(33.0),
            Note::LatencyOver,
            Note::LatencyUnder,
            Note::HttpsFailed("x".into()),
            Note::WsStatus(403),
            Note::WsFailed("y".into()),
            Note::SpeedFailed("z".into()),
            Note::SpeedUnder,
            Note::NoSpeed,
            Note::NotFinalist,
            Note::Other("别的原因".into()),
        ];
        for n in all {
            let text = serde_json::to_string(&n).unwrap();
            assert_eq!(serde_json::from_str::<Note>(&text).unwrap(), n, "{text}");
        }
        // 认不出的说明原样保留，不丢数据
        let old: Note = serde_json::from_str("\"旧版才有的原因\"").unwrap();
        assert_eq!(old.to_string(), "旧版才有的原因");
        // 行里没写 note 时按达标处理
        let r: Row = serde_json::from_str(
            r#"{"address":"1.1.1.1","ip":"1.1.1.1","port":443,"kind":"official","latency_ms":1.0}"#,
        )
        .unwrap();
        assert_eq!(r.note, Note::Ok);
    }
}
