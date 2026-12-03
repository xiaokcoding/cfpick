use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SOURCES: &str = include_str!("../assets/sources.default.toml");
pub const FALLBACK_DOMAIN: &str = "speed.cloudflare.com";

/// 所有可调参数，都有默认值，不调也能用。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// 你的 edgetunnel 自定义域名，用它验证「真正能当节点用」。
    pub domain: String,
    /// 测试端口。第一个是主端口，其余端口只对进入决赛的地址再验证。
    pub ports: Vec<u16>,
    /// TCP 阶段并发数。
    pub concurrency: usize,
    /// 延迟上限（毫秒）。
    pub max_latency_ms: f64,
    /// 丢包上限（0~1）。
    pub max_loss: f64,
    /// 速度下限（MB/s），0 表示不限。
    pub min_speed_mbps: f64,
    /// 指定地区：国家/地区代码（HK、JP）或机房代码（HKG、NRT），空表示不限。
    pub regions: Vec<String>,
    /// 测速数量（前 N 名）。
    pub speed_count: usize,
    /// 测速地址。
    pub speed_url: String,
    /// 单个地址测速时长（秒）。
    pub speed_secs: f64,
    /// 输出总条数。
    pub total: usize,
    /// 每个地区保留几条，0 表示不限。
    pub per_region: usize,
    /// 输出里最多保留几个优选域名。
    pub domain_count: usize,
    /// 输出里最多保留几个反代 IP。
    pub proxy_count: usize,
    /// IPv6 开关。
    pub ipv6: bool,
    /// 反代 IP 开关（通过验证才进结果，标注里注明）。
    pub proxy: bool,
    /// 标注样式：cc（HK）或 colo（HKG）。
    pub label_style: String,
    /// 反代 IP 标注后缀。
    pub proxy_suffix: String,
    /// 决赛复测轮数：每一轮都达标才进最终列表。
    pub confirm_rounds: usize,
    /// 日常复测时复测上次优胜者的数量。
    pub quick_top: usize,
    /// 后台补扫：每次复测顺带重扫全量的 1/N。
    pub rescan_parts: usize,
    /// 不可用的段隔多少天才复查。
    pub dead_recheck_days: u64,
    /// 手动导入：IP、CIDR、域名。
    pub manual: Vec<String>,
    /// 抓取第三方来源时使用的代理（如 http://127.0.0.1:7890），留空直连。只影响来源抓取，不影响探测。
    pub fetch_proxy: String,
    /// 网页界面监听地址。
    pub listen: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            domain: String::new(),
            ports: vec![443],
            concurrency: 200,
            max_latency_ms: 500.0,
            max_loss: 0.25,
            min_speed_mbps: 0.0,
            regions: vec![],
            speed_count: 20,
            speed_url: "https://speed.cloudflare.com/__down?bytes=25000000".into(),
            speed_secs: 4.0,
            total: 20,
            per_region: 5,
            domain_count: 3,
            proxy_count: 5,
            ipv6: false,
            proxy: true,
            label_style: "cc".into(),
            proxy_suffix: "反代".into(),
            confirm_rounds: 3,
            quick_top: 200,
            rescan_parts: 20,
            dead_recheck_days: 7,
            manual: vec![],
            fetch_proxy: String::new(),
            listen: "127.0.0.1:8787".into(),
        }
    }
}

impl Config {
    pub fn sanitize(&mut self) {
        self.domain = clean_host(&self.domain);
        self.ports.retain(|p| *p != 0);
        self.ports.dedup();
        if self.ports.is_empty() {
            self.ports = vec![443];
        }
        self.concurrency = self.concurrency.clamp(1, 2000);
        self.max_loss = self.max_loss.clamp(0.0, 1.0);
        if self.max_latency_ms <= 0.0 {
            self.max_latency_ms = 500.0;
        }
        self.speed_secs = self.speed_secs.clamp(1.0, 30.0);
        self.confirm_rounds = self.confirm_rounds.clamp(1, 10);
        self.rescan_parts = self.rescan_parts.max(1);
        self.total = self.total.max(1);
        self.regions = self
            .regions
            .iter()
            .map(|r| r.trim().to_uppercase())
            .filter(|r| !r.is_empty())
            .collect();
        self.manual = self
            .manual
            .iter()
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .collect();
    }

    /// 验证用的域名；没填自定义域名时退回到 CF 测速站（结果可能略偏乐观）。
    pub fn verify_host(&self) -> &str {
        if self.domain.is_empty() {
            FALLBACK_DOMAIN
        } else {
            &self.domain
        }
    }
}

/// 允许用户粘贴 https://a.b.c/path 这种写法。
pub fn clean_host(s: &str) -> String {
    let s = s.trim();
    let s = s.split("://").last().unwrap_or(s);
    let s = s.split(['/', '?', '#']).next().unwrap_or(s);
    let s = match s.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.contains(':') => h,
        _ => s,
    };
    s.trim().trim_end_matches('.').to_lowercase()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Official,
    Third,
    Proxy,
    Domain,
}

impl Category {
    pub fn zh(&self) -> &'static str {
        match self {
            Category::Official => "官方段",
            Category::Third => "第三方优选",
            Category::Proxy => "反代IP",
            Category::Domain => "优选域名",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub name: String,
    pub category: Category,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub method: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ipv6: bool,
    #[serde(default = "default_ttl")]
    pub ttl_hours: f64,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}
fn yes() -> bool {
    true
}
fn default_ttl() -> f64 {
    6.0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceFile {
    #[serde(default)]
    pub source: Vec<Source>,
}

/// 数据目录：配置、来源、缓存和各网络的历史都在这里。
#[derive(Debug, Clone)]
pub struct DataDir(pub PathBuf);

impl DataDir {
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self> {
        let dir = match explicit {
            Some(p) => p,
            None => match std::env::var_os("CFPICK_HOME") {
                Some(p) => PathBuf::from(p),
                None => {
                    let home = std::env::var_os("HOME")
                        .or_else(|| std::env::var_os("USERPROFILE"))
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("."));
                    home.join(".cfpick")
                }
            },
        };
        std::fs::create_dir_all(dir.join("networks"))
            .with_context(|| format!("无法创建数据目录 {}", dir.display()))?;
        Ok(Self(dir))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn config_path(&self) -> PathBuf {
        self.0.join("config.toml")
    }
    pub fn sources_path(&self) -> PathBuf {
        self.0.join("sources.toml")
    }

    pub fn load_config(&self) -> Result<Config> {
        let p = self.config_path();
        let mut c = if p.exists() {
            let s = std::fs::read_to_string(&p)?;
            toml::from_str::<Config>(&s)
                .with_context(|| format!("配置文件格式错误：{}", p.display()))?
        } else {
            let c = Config::default();
            self.save_config(&c)?;
            c
        };
        c.sanitize();
        Ok(c)
    }
    pub fn save_config(&self, c: &Config) -> Result<()> {
        write_atomic(&self.config_path(), toml::to_string_pretty(c)?.as_bytes())
    }

    pub fn load_sources(&self) -> Result<Vec<Source>> {
        let p = self.sources_path();
        if !p.exists() {
            write_atomic(&p, DEFAULT_SOURCES.as_bytes())?;
        }
        let s = std::fs::read_to_string(&p)?;
        let f: SourceFile =
            toml::from_str(&s).with_context(|| format!("来源文件格式错误：{}", p.display()))?;
        Ok(f.source)
    }
    pub fn save_sources(&self, list: &[Source]) -> Result<()> {
        let f = SourceFile {
            source: list.to_vec(),
        };
        let body = format!(
            "# cfpick 来源配置（字段说明见项目 README 或 assets/sources.default.toml）\n\n{}",
            toml::to_string_pretty(&f)?
        );
        write_atomic(&self.sources_path(), body.as_bytes())
    }
    pub fn reset_sources(&self) -> Result<Vec<Source>> {
        write_atomic(&self.sources_path(), DEFAULT_SOURCES.as_bytes())?;
        self.load_sources()
    }
}

pub fn default_sources() -> Vec<Source> {
    toml::from_str::<SourceFile>(DEFAULT_SOURCES)
        .expect("内置来源文件无效")
        .source
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data).with_context(|| format!("写入 {} 失败", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("写入 {} 失败", path.display()))?;
    Ok(())
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_sources_parse() {
        let s = default_sources();
        assert!(s.len() > 40);
        assert!(s.iter().any(|x| x.category == Category::Official));
        assert!(s.iter().any(|x| x.label == "乌克兰官方"));
        let mut names: Vec<_> = s.iter().map(|x| x.name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), s.len(), "来源名必须唯一");
    }

    #[test]
    fn clean_host_variants() {
        assert_eq!(clean_host(" https://A.b.com/x?y "), "a.b.com");
        assert_eq!(clean_host("a.b.com:443"), "a.b.com");
        assert_eq!(clean_host("a.b.com."), "a.b.com");
    }

    #[test]
    fn config_roundtrip() {
        let c = Config::default();
        let s = toml::to_string_pretty(&c).unwrap();
        assert_eq!(toml::from_str::<Config>(&s).unwrap(), c);
        let partial: Config = toml::from_str("domain = \"x.com\"\nports = [443, 2053]").unwrap();
        assert_eq!(partial.total, 20);
    }
}
