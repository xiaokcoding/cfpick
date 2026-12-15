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
    /// 连续抓取失败次数：失败越多次，下次重试间隔越长。
    #[serde(default)]
    pub fails: u32,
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
    /// 连续不可用次数：首次失败隔 1 天复查，之后逐步拉长到设定天数。
    #[serde(default)]
    pub f: u8,
}

/// 不可用段下次复查前要等多少天。`f` 是连续失败次数（0 表示旧数据或未记过，按上限处理）。
pub fn recheck_days(f: u8, max_days: u64) -> u64 {
    match f {
        1 => 1,
        2 => 3,
        _ => max_days,
    }
}

/// 每个网络保留多少次完整历史结果（不含当前最近一次）。
pub const MAX_HISTORY: usize = 30;

/// 历史记录的概况。完整结果另存在 `networks/history/<网络>/<started>.json`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunMeta {
    pub started: u64,
    #[serde(default)]
    pub mode: crate::model::RunMode,
    pub stable: usize,
    #[serde(default)]
    pub rows: usize,
    #[serde(default)]
    pub secs: f64,
}

impl RunMeta {
    pub fn from_result(r: &RunResult) -> Self {
        Self {
            started: r.started,
            mode: r.mode,
            stable: r.rows.iter().filter(|x| x.stable).count(),
            rows: r.rows.len(),
            secs: r.secs,
        }
    }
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
    /// 已归档的历史运行（不含 `last`，按时间升序）。
    #[serde(default)]
    pub history: Vec<RunMeta>,
}

impl NetState {
    /// 非 ASCII 的名字按码点转写，不同的名字不会落到同一个文件
    fn safe_id(id: &str) -> String {
        id.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c.to_string()
                } else {
                    format!("_{:x}_", c as u32)
                }
            })
            .collect()
    }
    pub fn path(dir: &DataDir, id: &str) -> std::path::PathBuf {
        dir.path()
            .join("networks")
            .join(format!("{}.json", Self::safe_id(id)))
    }
    pub fn history_path(dir: &DataDir, id: &str, started: u64) -> std::path::PathBuf {
        dir.path()
            .join("networks")
            .join("history")
            .join(Self::safe_id(id))
            .join(format!("{started}.json"))
    }
    /// 把当前的 `last` 归档到历史目录，随后调用方再用新结果覆盖 `last`。
    pub fn archive_last(&mut self, dir: &DataDir, next_started: u64) -> Result<()> {
        let meta = match self.last.as_ref() {
            Some(prev) => {
                if prev.started == next_started
                    || self.history.iter().any(|h| h.started == prev.started)
                {
                    return Ok(());
                }
                let path = Self::history_path(dir, &self.network.id, prev.started);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                write_atomic(&path, &serde_json::to_vec(prev)?)?;
                RunMeta::from_result(prev)
            }
            None => return Ok(()),
        };
        self.history.push(meta);
        self.history.sort_by_key(|h| h.started);
        if self.history.len() > MAX_HISTORY {
            let extra = self.history.len() - MAX_HISTORY;
            let removed: Vec<RunMeta> = self.history.drain(..extra).collect();
            for m in removed {
                let _ = std::fs::remove_file(Self::history_path(dir, &self.network.id, m.started));
            }
        }
        Ok(())
    }
    /// 读取某次运行的完整结果；`started` 等于当前 `last` 时直接用内存里的。
    pub fn load_result(&self, dir: &DataDir, started: u64) -> Option<RunResult> {
        if let Some(l) = &self.last {
            if l.started == started {
                return Some(l.clone());
            }
        }
        read_json(&Self::history_path(dir, &self.network.id, started))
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
    /// 记录 /24 段状态：成功清零失败计数，失败累加（供退避使用）。
    pub fn mark_seg(&mut self, key: &str, state: u8, t: u64, colo: &str) {
        let f = if state == SEG_OK {
            0
        } else {
            self.segs
                .get(key)
                .map(|s| s.f)
                .unwrap_or(0)
                .saturating_add(1)
        };
        self.segs.insert(
            key.to_string(),
            Seg {
                s: state,
                t,
                c: colo.to_string(),
                f,
            },
        );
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
