//! 自更新：从 GitHub Releases 下载最新的可执行文件并替换自身。
use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// 发布版由 CI 写入版本号；本地 `cargo build` 的是 `x.y.z-dev`。
pub const VERSION: &str = match option_env!("CFPICK_VERSION") {
    Some(v) => v,
    None => concat!(env!("CARGO_PKG_VERSION"), "-dev"),
};

const DEFAULT_BASE: &str = "https://github.com/xiaokcoding/cfpick/releases/latest/download";

/// 下载地址前缀，可用环境变量 `CFPICK_UPDATE_URL` 换成镜像。
fn base_url() -> String {
    std::env::var("CFPICK_UPDATE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE.to_string())
}

/// 当前平台对应的发布文件名；没有预编译版本的平台返回 None。
pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("cfpick-windows-x86_64.exe"),
        _ => None,
    }
}

fn parse_version(v: &str) -> Option<Vec<u64>> {
    let v = v.trim().trim_start_matches('v');
    let nums: Option<Vec<u64>> = v.split('.').map(|p| p.parse().ok()).collect();
    nums.filter(|n| !n.is_empty())
}

/// 本地编译的版本（带 `-dev`）无法比较，一律认为有更新。
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        (Some(_), None) => true,
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub current: String,
    pub latest: String,
    pub available: bool,
    /// 当前是本地编译的版本
    pub dev: bool,
    /// 这个平台有预编译版本，可以自动更新
    pub supported: bool,
}

fn client(cfg: &Config) -> reqwest::Client {
    let mut b = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .connect_timeout(Duration::from_secs(10))
        // https 的地址不允许被重定向到明文 http
        .https_only(base_url().starts_with("https://"))
        .user_agent(concat!("cfpick/", env!("CARGO_PKG_VERSION")));
    if !cfg.fetch_proxy.trim().is_empty() {
        if let Ok(p) = reqwest::Proxy::all(cfg.fetch_proxy.trim()) {
            b = b.proxy(p);
        }
    }
    b.build().unwrap_or_default()
}

/// 可执行文件和校验值来自同一个地址，明文 HTTP 下两者都能被中途替换，只允许本机地址用。
fn allowed_base(base: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(base) else {
        return false;
    };
    match u.scheme() {
        "https" => true,
        "http" => matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

async fn get(c: &reqwest::Client, name: &str) -> Result<Vec<u8>> {
    let base = base_url();
    if !allowed_base(&base) {
        bail!("更新地址必须是 https：{base}");
    }
    let url = format!("{base}/{name}");
    let hint = "连不上 GitHub 时，可在「参数」里填抓取代理（fetch_proxy）后重试";
    let r = c
        .get(&url)
        .send()
        .await
        .with_context(|| format!("下载失败：{url}（{hint}）"))?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("还没有发布版本，或这个版本里没有 {name}");
    }
    if !r.status().is_success() {
        bail!("下载失败：{url} 返回 {}", r.status());
    }
    Ok(r.bytes()
        .await
        .with_context(|| format!("下载中断：{url}（{hint}）"))?
        .to_vec())
}

async fn latest_version(c: &reqwest::Client) -> Result<String> {
    let body = get(c, "version.txt").await?;
    let v = String::from_utf8_lossy(&body).trim().to_string();
    if parse_version(&v).is_none() {
        bail!(
            "版本信息格式不对：{}",
            v.chars().take(40).collect::<String>()
        );
    }
    Ok(v)
}

pub async fn check(cfg: &Config) -> Result<Check> {
    crate::sources::check_fetch_proxy(cfg).map_err(anyhow::Error::msg)?;
    let latest = latest_version(&client(cfg)).await?;
    Ok(Check {
        current: VERSION.to_string(),
        available: is_newer(&latest, VERSION),
        dev: parse_version(VERSION).is_none(),
        supported: asset_name().is_some(),
        latest,
    })
}

fn expected_sha(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (sum, file) = (it.next()?, it.next()?);
        (file.trim_start_matches('*') == name).then(|| sum.to_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 下载最新版并替换当前可执行文件，返回新版本号。`force` 为 true 时版本相同也重装。
pub async fn apply(cfg: &Config, force: bool) -> Result<String> {
    let name = asset_name().with_context(|| {
        format!(
            "只发布 Windows x64 的预编译版本，这个平台（{} {}），请用 git pull && cargo build --release 更新",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    crate::sources::check_fetch_proxy(cfg).map_err(anyhow::Error::msg)?;
    let c = client(cfg);
    let latest = latest_version(&c).await?;
    if !force && !is_newer(&latest, VERSION) {
        bail!("已经是最新版本（{VERSION}）");
    }
    let sums = String::from_utf8_lossy(&get(&c, "SHA256SUMS").await?).to_string();
    let want = expected_sha(&sums, name).with_context(|| format!("校验文件里没有 {name}"))?;
    let bin = get(&c, name).await?;
    let got = hex(&Sha256::digest(&bin));
    if got != want {
        bail!("下载的文件校验不通过（可能没下完整），没有替换，请重试");
    }
    replace_exe(&exe_path()?, &bin)?;
    Ok(latest)
}

/// 可执行文件的位置，只在第一次调用时解析（启动时由 `cleanup_old` 触发）：
/// Linux 上文件被替换后，`current_exe` 会变成带 ` (deleted)` 的路径。
fn exe_path() -> Result<PathBuf> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        Some(exe.canonicalize().unwrap_or(exe))
    })
    .clone()
    .context("找不到当前可执行文件的位置")
}

/// 用专门的后缀，避免误删用户自己留的 `cfpick.old` 备份。
const OLD_SUFFIX: &str = ".cfpick-old";

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    exe.with_file_name(name)
}

/// 把 `bin` 写到同目录的临时文件再换上去；中途失败时原文件保持不动。
pub fn replace_exe(exe: &Path, bin: &[u8]) -> Result<()> {
    let tmp = sibling(exe, ".new");
    let denied = || {
        format!(
            "无法写入 {}（没有权限？可用管理员权限重试，或手动下载替换）",
            exe.display()
        )
    };
    // 先删再独占创建：不跟随别人预先放在这里的符号链接
    let _ = std::fs::remove_file(&tmp);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(bin).and_then(|_| f.sync_all()))
        .with_context(denied)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(exe)
            .map(|m| m.permissions().mode() | 0o111)
            .unwrap_or(0o755);
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
            .with_context(denied)?;
    }
    let done = if cfg!(windows) {
        // Windows 不能覆盖正在运行的文件，但可以改名：先把旧的挪开
        let old = sibling(exe, OLD_SUFFIX);
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).and_then(|_| {
            std::fs::rename(&tmp, exe).inspect_err(|_| {
                let _ = std::fs::rename(&old, exe);
            })
        })
    } else {
        std::fs::rename(&tmp, exe)
    };
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.with_context(denied)
}

/// 启动时清掉上次更新留下的旧文件（Windows 上更新时删不掉正在运行的自己）。
pub fn cleanup_old() {
    if let (Ok(exe), true) = (exe_path(), cfg!(windows)) {
        let _ = std::fs::remove_file(sibling(&exe, OLD_SUFFIX));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("0.1.12", "0.1.9"));
        assert!(is_newer("v0.2.1", "0.1.99"));
        assert!(!is_newer("0.1.9", "0.1.9"));
        assert!(!is_newer("0.1.8", "0.1.9"));
        assert!(is_newer("0.1.1", "0.1.0-dev"));
        assert!(!is_newer("<html>", "0.1.0"));
    }

    #[test]
    fn base_must_be_https() {
        assert!(allowed_base(DEFAULT_BASE));
        assert!(allowed_base("http://127.0.0.1:8931"));
        assert!(!allowed_base("http://mirror.example.com/cfpick"));
        assert!(!allowed_base("ftp://example.com"));
    }

    #[test]
    fn sha_lookup() {
        let sums = "AAaa  cfpick-linux-x86_64\nbbbb *cfpick-windows-x86_64.exe\n";
        assert_eq!(expected_sha(sums, "cfpick-linux-x86_64").unwrap(), "aaaa");
        assert_eq!(
            expected_sha(sums, "cfpick-windows-x86_64.exe").unwrap(),
            "bbbb"
        );
        assert!(expected_sha(sums, "cfpick-macos-aarch64").is_none());
    }

    #[test]
    fn replace_keeps_exec_bit() {
        let dir = std::env::temp_dir().join(format!("cfpick-upd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("cfpick");
        std::fs::write(&exe, b"old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        replace_exe(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(!sibling(&exe, ".new").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
