use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SOURCES: &str = include_str!("../assets/sources.default.toml");
pub const SCHEMA: u32 = 4;
pub const FALLBACK_DOMAIN: &str = "speed.cloudflare.com";

/// 所有可调参数，都有默认值，不调也能用。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// 你的 edgetunnel 自定义域名，用它验证「真正能当节点用」。
    pub domain: String,
    /// 测试端口。第一个是主端口，其余端口只对进入决赛的地址再验证。
    pub ports: Vec<u16>,
    /// 每个决赛地址对每个端口都验证，取延迟最低的可用端口；false 时只轮流分配一个端口。
    pub all_ports: bool,
    /// TCP 阶段并发数。
    pub concurrency: usize,
    /// 延迟上限（毫秒）。
    pub max_latency_ms: f64,
    /// 延迟下限（毫秒），低于它的当作被代理劫持的假延迟丢弃；0 表示不限。
    pub min_latency_ms: f64,
    /// TCP 握手失败率上限（0~1）。
    pub max_loss: f64,
    /// 速度下限（MB/s），0 表示不限。
    pub min_speed_mbps: f64,
    /// 指定地区：国家/地区代码（HK、JP）或机房代码（HKG、NRT），空表示不限。
    pub regions: Vec<String>,
    /// 测速数量（前 N 名）。
    pub speed_count: usize,
    /// 测速地址。
    pub speed_url: String,
    /// 备用测速地址：主地址被限流或不可用时依次改用。
    pub speed_urls_extra: Vec<String>,
    /// 单个地址测速时长（秒）。
    pub speed_secs: f64,
    /// 输出总条数。
    pub total: usize,
    /// 每个地区保留几条，0 表示不限。
    pub per_region: usize,
    /// 同一个 /24 段最多保留几个 IP，0 表示不限。
    pub per_seg: usize,
    /// 好段深挖：把延迟最低的 N 个 /24 段整段扫一遍，0 表示关闭。
    pub dig_segs: usize,
    /// 评分权重：速度、延迟、丢包、抖动、响应头延迟。
    pub w_speed: f64,
    pub w_latency: f64,
    pub w_loss: f64,
    pub w_jitter: f64,
    pub w_http: f64,
    /// 强制直连：探测连接绑定到这个本机 IP 或网卡名（网卡名仅 Linux），绕开 TUN 代理；留空不绑定。
    pub bind: String,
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
    /// 决赛复测时每个地址再发几次 HTTPS 请求（0 关闭），用来识别「TCP 通但 HTTPS 时断时续」的地址。
    pub https_rounds: usize,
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
    /// 配置文件版本，升级时用来判断要不要迁移旧默认值。
    pub schema: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            domain: String::new(),
            ports: vec![443],
            all_ports: false,
            concurrency: 200,
            max_latency_ms: 500.0,
            min_latency_ms: 0.0,
            max_loss: 0.25,
            min_speed_mbps: 0.0,
            regions: vec![],
            speed_count: 20,
            speed_url: "https://speed.cloudflare.com/__down?bytes=25000000".into(),
            speed_urls_extra: vec![
                "https://cloudflaremirrors.com/archlinux/iso/latest/archlinux-x86_64.iso".into(),
                "https://download.parallels.com/desktop/v17/17.1.1-51537/ParallelsDesktop-17.1.1-51537.dmg".into(),
            ],
            speed_secs: 4.0,
            total: 50,
            per_region: 0,
            per_seg: 2,
            dig_segs: 0,
            w_speed: 45.0,
            w_latency: 25.0,
            w_loss: 15.0,
            w_jitter: 5.0,
            w_http: 10.0,
            bind: String::new(),
            domain_count: 10,
            proxy_count: 5,
            ipv6: false,
            proxy: true,
            label_style: "cc".into(),
            proxy_suffix: "反代".into(),
            confirm_rounds: 3,
            https_rounds: 3,
            quick_top: 200,
            rescan_parts: 20,
            dead_recheck_days: 7,
            manual: vec![],
            fetch_proxy: String::new(),
            listen: "127.0.0.1:8787".into(),
            schema: SCHEMA,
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
        self.min_latency_ms = self.min_latency_ms.max(0.0);
        self.dig_segs = self.dig_segs.min(200);
        self.bind = self.bind.trim().to_string();
        for w in [
            &mut self.w_speed,
            &mut self.w_latency,
            &mut self.w_loss,
            &mut self.w_jitter,
            &mut self.w_http,
        ] {
            if !w.is_finite() || *w < 0.0 {
                *w = 0.0;
            }
        }
        if self.w_speed + self.w_latency + self.w_loss + self.w_jitter + self.w_http <= 0.0 {
            self.w_latency = 1.0;
        }
        self.speed_urls_extra = self
            .speed_urls_extra
            .iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty() && *u != self.speed_url.trim())
            .collect();
        self.speed_secs = self.speed_secs.clamp(1.0, 30.0);
        self.confirm_rounds = self.confirm_rounds.clamp(1, 10);
        self.https_rounds = self.https_rounds.min(10);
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
    /// 内置清单专用：该来源从哪个配置版本开始加入（或改了分类），升级时只补这些。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub since: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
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

    /// 读配置。只读不写：数据目录的升级整理在 `migrate` 里，启动时做一次。
    pub fn load_config(&self) -> Result<Config> {
        let p = self.config_path();
        let mut c = if p.exists() {
            let s = std::fs::read_to_string(&p)?;
            toml::from_str::<Config>(&s)
                .with_context(|| format!("配置文件格式错误：{}", p.display()))?
        } else {
            Config::default()
        };
        c.sanitize();
        Ok(c)
    }

    /// 把数据目录整理到当前版本，启动时调一次（重复调用无副作用）：
    /// 第一次运行写入默认的配置和来源文件；旧版配置换掉仍是旧默认值的输出配额；
    /// 新版本加入的内置来源补进来源文件，用户已有的、改过的都不动。
    pub fn migrate(&self) -> Result<()> {
        let sources = self.sources_path();
        if !sources.exists() {
            write_atomic(&sources, DEFAULT_SOURCES.as_bytes())?;
        }
        let p = self.config_path();
        if !p.exists() {
            // 只有来源文件、没有配置文件：来源文件可能是旧版留下的
            self.merge_new_default_sources(None)?;
            self.save_config(&Config::default())?;
            return Ok(());
        }
        let s = std::fs::read_to_string(&p)?;
        let mut c = toml::from_str::<Config>(&s)
            .with_context(|| format!("配置文件格式错误：{}", p.display()))?;
        // 旧版没有 schema 字段：把仍是旧默认值的输出配额换成新默认值，并补上新增的内置来源
        let old = s
            .parse::<toml::Table>()
            .map(|t| !t.contains_key("schema"))
            .unwrap_or(false);
        let mut changed = false;
        if old {
            let d = Config::default();
            if c.total == 20 {
                c.total = d.total;
            }
            if c.per_region == 5 {
                c.per_region = d.per_region;
            }
            if c.domain_count == 3 {
                c.domain_count = d.domain_count;
            }
            self.merge_new_default_sources(None)?;
            changed = true;
        }
        // 内置来源有新增：补进用户的来源文件
        if c.schema < SCHEMA {
            self.merge_new_default_sources(Some(c.schema))?;
            c.schema = SCHEMA;
            changed = true;
        }
        if changed {
            self.save_config(&c)?;
        }
        Ok(())
    }
    pub fn save_config(&self, c: &Config) -> Result<()> {
        write_atomic(&self.config_path(), toml::to_string_pretty(c)?.as_bytes())
    }

    /// 读来源清单。只读不写：没有文件时用内置清单（`migrate` 会把它写进数据目录）。
    pub fn load_sources(&self) -> Result<Vec<Source>> {
        let p = self.sources_path();
        if !p.exists() {
            return Ok(default_sources());
        }
        let s = std::fs::read_to_string(&p)?;
        let f: SourceFile =
            toml::from_str(&s).with_context(|| format!("来源文件格式错误：{}", p.display()))?;
        Ok(f.source)
    }
    /// 升级后把新增的内置来源补进用户的来源文件（已有的、改过的都不动）。
    /// `from` 是升级前的配置版本：只补这之后加入的来源，用户删掉的旧来源不会回来；
    /// `None` 表示版本未知，内置清单里缺的都补。
    fn merge_new_default_sources(&self, from: Option<u32>) -> Result<()> {
        if !self.sources_path().exists() {
            return Ok(());
        }
        let mut mine = self.load_sources()?;
        let before = mine.clone();
        for mut d in default_sources() {
            let fresh = from.is_some_and(|f| d.since > f);
            if from.is_some() && !fresh {
                continue;
            }
            d.since = 0;
            // 同名同地址的内置来源在新版本改了分类：跟着改
            if let Some(m) = mine
                .iter_mut()
                .find(|m| fresh && m.name == d.name && !d.url.is_empty() && m.url == d.url)
            {
                m.category = d.category;
                m.label = d.label;
                continue;
            }
            let dup = mine.iter().any(|m| {
                m.name == d.name
                    || (!d.url.is_empty() && m.url == d.url)
                    || (!d.items.is_empty() && m.items == d.items)
            });
            if !dup {
                mine.push(d);
            }
        }
        if mine != before {
            self.save_sources(&mine)?;
        }
        Ok(())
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
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .context("目标文件路径缺少文件名")?
        .to_string_lossy();

    for _ in 0..16 {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{file_name}.{}.{}.tmp", std::process::id(), id));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("创建 {} 失败", tmp.display())),
        };

        let result = (|| {
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return result.with_context(|| format!("原子写入 {} 失败", path.display()));
    }

    anyhow::bail!("无法为 {} 分配唯一临时文件名", path.display())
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
        assert!(s.iter().any(|x| x.label == "乌克兰外交部"));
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
        assert_eq!(partial.total, 50);
    }

    fn upgraded(schema_line: &str, sources: &str) -> Vec<Source> {
        let tmp = std::env::temp_dir().join(format!(
            "cfpick-test-{}-{}",
            std::process::id(),
            sources.len() + schema_line.len()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let dir = DataDir::resolve(Some(tmp.clone())).unwrap();
        std::fs::write(dir.config_path(), schema_line).unwrap();
        std::fs::write(dir.sources_path(), sources).unwrap();
        // 只读：读配置不会触发迁移
        assert_eq!(dir.load_config().unwrap().total, 50);
        assert_eq!(
            std::fs::read_to_string(dir.config_path()).unwrap(),
            schema_line
        );
        assert_eq!(
            std::fs::read_to_string(dir.sources_path()).unwrap(),
            sources
        );
        dir.migrate().unwrap();
        assert_eq!(dir.load_config().unwrap().schema, SCHEMA);
        let out = dir.load_sources().unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
        out
    }

    #[test]
    fn upgrade_adds_only_new_sources() {
        // 用户在版本 2 时只留了两条：一条旧内置、一条分类已过时的 vps789-top20
        let mine = r#"
[[source]]
name = "uouin"
category = "third"
url = "https://api.uouin.com/cloudflare.html"

[[source]]
name = "vps789-top20"
category = "third"
url = "https://vps789.com/openApi/cfIpTop20"
"#;
        let s = upgraded("schema = 2\n", mine);
        assert!(s.iter().any(|x| x.name == "LancelotRar-top400"));
        assert!(
            s.iter().all(|x| x.name != "hostmonit"),
            "删掉的旧来源不该回来"
        );
        let v = s.iter().find(|x| x.name == "vps789-top20").unwrap();
        assert_eq!(v.category, Category::Domain);
        assert!(s.iter().all(|x| x.since == 0));
        // 已是当前版本：不动
        assert_eq!(upgraded(&format!("schema = {SCHEMA}\n"), mine).len(), 2);
    }

    #[test]
    fn reads_do_not_write_and_migrate_is_idempotent() {
        let tmp = std::env::temp_dir().join(format!("cfpick-fresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = DataDir::resolve(Some(tmp.clone())).unwrap();
        // 什么文件都没有：只读调用给默认值，但不写盘
        assert_eq!(dir.load_config().unwrap(), Config::default());
        assert_eq!(dir.load_sources().unwrap().len(), default_sources().len());
        assert!(!dir.config_path().exists());
        assert!(!dir.sources_path().exists());
        // 迁移写出默认文件；再跑一次内容不变
        dir.migrate().unwrap();
        let (c1, s1) = (
            std::fs::read_to_string(dir.config_path()).unwrap(),
            std::fs::read_to_string(dir.sources_path()).unwrap(),
        );
        dir.migrate().unwrap();
        assert_eq!(std::fs::read_to_string(dir.config_path()).unwrap(), c1);
        assert_eq!(std::fs::read_to_string(dir.sources_path()).unwrap(), s1);
        // 配置写坏了：迁移报错、文件不动，留给用到配置的命令去报错
        std::fs::write(dir.config_path(), "domain = [broken").unwrap();
        assert!(dir.migrate().is_err());
        assert_eq!(
            std::fs::read_to_string(dir.config_path()).unwrap(),
            "domain = [broken"
        );
        assert!(dir.load_config().is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn concurrent_atomic_writes_use_distinct_temporary_files() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("cfpick-atomic-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("state.json");
        std::fs::write(&path, b"initial").unwrap();

        let writers: Vec<_> = (0..12)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let contents = format!("writer-{i}-{}", "x".repeat(4096));
                    write_atomic(&path, contents.as_bytes()).unwrap();
                    contents
                })
            })
            .collect();
        let expected: Vec<_> = writers.into_iter().map(|w| w.join().unwrap()).collect();

        let actual = std::fs::read_to_string(&path).unwrap();
        assert!(expected.contains(&actual));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
