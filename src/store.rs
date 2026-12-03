//! 本地库：来源抓取缓存 + 每个网络各自的历史（段状态、优胜者、上次结果）。
use crate::config::{now, write_atomic, DataDir};
use crate::model::{NetInfo, Row, RunResult};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceCacheEntry {
    pub url: String,
    pub fetched_at: u64,
    pub ok: bool,
    #[serde(default)]
    pub error: String,
    /// 上次成功抓取到的条目（原始文本形式）。
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceCache {
    #[serde(default)]
    pub entries: HashMap<String, SourceCacheEntry>,
}

impl SourceCache {
    pub fn load(dir: &DataDir) -> Self {
        read_json(&dir.path().join("sources_cache.json")).unwrap_or_default()
    }
    pub fn save(&self, dir: &DataDir) -> Result<()> {
        write_atomic(
            &dir.path().join("sources_cache.json"),
            &serde_json::to_vec(self)?,
        )
    }
}

pub const SEG_OK: u8 = 1;
/// TCP 不通。
pub const SEG_DEAD: u8 = 2;
/// TCP 通但用你的域名验证不过（403、证书错误、被重置）。
pub const SEG_BLOCKED: u8 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Seg {
    pub s: u8,
    pub t: u64,
    /// 可用时所在机房，用于「指定地区」时只补扫相关的段。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub c: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NetState {
    pub network: NetInfo,
    /// 验证域名变了，段状态就要作废。
    #[serde(default)]
    pub verify_host: String,
    /// 上次测速用的地址，变了旧速度就不能再用。
    #[serde(default)]
    pub speed_url: String,
    #[serde(default)]
    pub last_full: u64,
    /// 后台补扫游标（/24 序号）。
    #[serde(default)]
    pub cursor: usize,
    /// /24 段状态，键如 "104.16.5"。
    #[serde(default)]
    pub segs: HashMap<String, Seg>,
    /// 上次达标的地址（优胜者），日常复测只测它们。
    #[serde(default)]
    pub good: Vec<Row>,
    /// 测过的第三方 / 反代 / 手动 IP → 时间，没变化就不重测。
    #[serde(default)]
    pub seen: HashMap<String, u64>,
    #[serde(default)]
    pub last: Option<RunResult>,
    /// 每次运行的概况，画走势图用。
    #[serde(default)]
    pub runs: Vec<crate::model::RunPoint>,
}

impl NetState {
    pub fn path(dir: &DataDir, id: &str) -> std::path::PathBuf {
        // 非 ASCII 的名字按码点转写，不同的名字不会落到同一个文件
        let safe: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c.to_string()
                } else {
                    format!("_{:x}_", c as u32)
                }
            })
            .collect();
        dir.path().join("networks").join(format!("{safe}.json"))
    }
    pub fn load(dir: &DataDir, net: &NetInfo) -> Self {
        let mut s: NetState = read_json(&Self::path(dir, &net.id)).unwrap_or_default();
        s.network = net.clone();
        s
    }
    pub fn save(&self, dir: &DataDir) -> Result<()> {
        write_atomic(
            &Self::path(dir, &self.network.id),
            &serde_json::to_vec(self)?,
        )
    }
    pub fn has_history(&self) -> bool {
        self.last_full > 0 && !self.good.is_empty()
    }
    pub fn prune(&mut self, keep_days: u64) {
        let cutoff = now().saturating_sub(keep_days * 86400);
        self.seen.retain(|_, t| *t >= cutoff);
    }
}

/// 列出所有有历史的网络。
pub fn list_networks(dir: &DataDir) -> Vec<NetState> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir.path().join("networks")) {
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "json") {
                if let Some(s) = read_json::<NetState>(&e.path()) {
                    out.push(s);
                }
            }
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.last.as_ref().map(|l| l.started).unwrap_or(0)));
    out
}

fn read_json<T: for<'de> Deserialize<'de>>(p: &std::path::Path) -> Option<T> {
    let b = std::fs::read(p).ok()?;
    serde_json::from_slice(&b).ok()
}
