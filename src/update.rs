//! 自更新：从 GitHub Releases 下载最新的可执行文件并替换自身。
use crate::config::Config;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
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

const RELEASES: &str = "https://github.com/xiaokcoding/cfpick/releases";
const API: &str = "https://api.github.com/repos/xiaokcoding/cfpick/releases/latest";
const MIRRORS: [&str; 3] = [
    "https://gh-proxy.com",
    "https://ghfast.top",
    "https://ghfile.geekertao.top",
];
const META_LIMIT: usize = 1024 * 1024;
const BINARY_LIMIT: usize = 128 * 1024 * 1024;

/// 显式指定自建更新源时，只访问该源。
fn custom_base() -> Option<String> {
    std::env::var("CFPICK_UPDATE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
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

fn client(cfg: &Config, custom: Option<&str>) -> Result<reqwest::Client> {
    if let Some(base) = custom {
        if !allowed_base(base) {
            bail!("更新地址必须使用 HTTPS，本机地址除外");
        }
    }
    let mut b = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(Duration::from_secs(15))
        // https 的地址不允许被重定向到明文 http
        .https_only(!custom.is_some_and(|base| base.starts_with("http://")))
        .user_agent(concat!("cfpick/", env!("CARGO_PKG_VERSION")));
    if !cfg.fetch_proxy.trim().is_empty() {
        if let Ok(p) = reqwest::Proxy::all(cfg.fetch_proxy.trim()) {
            b = b.proxy(p);
        }
    }
    Ok(b.build()?)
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

async fn get(c: &reqwest::Client, url: &str, limit: usize) -> Result<Vec<u8>> {
    let mut r = c
        .get(url)
        .timeout(Duration::from_secs(if limit == META_LIMIT {
            10
        } else {
            120
        }))
        .send()
        .await
        .context("连接更新源失败")?
        .error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        if data.len() + chunk.len() > limit {
            bail!("更新文件超出大小限制");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn version(text: &str) -> Result<String> {
    let v = text.trim().trim_start_matches('v');
    if v.len() > 64 || parse_version(v).is_none() {
        bail!("更新源返回的版本号无效");
    }
    Ok(v.to_string())
}

struct Release {
    version: String,
    digest: Option<String>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    digest: Option<String>,
}

async fn github_release(c: &reqwest::Client) -> Result<Release> {
    let data = get(c, API, META_LIMIT).await?;
    let release: GithubRelease = serde_json::from_slice(&data)?;
    let digest = release
        .assets
        .iter()
        .find(|asset| Some(asset.name.as_str()) == asset_name())
        .and_then(|asset| asset.digest.as_deref()?.strip_prefix("sha256:"))
        .filter(|s| valid_sha(s))
        .map(str::to_ascii_lowercase);
    Ok(Release {
        version: version(&release.tag_name)?,
        digest,
    })
}

async fn version_file(c: &reqwest::Client, base: &str) -> Result<Release> {
    let data = get(c, &format!("{base}/version.txt"), META_LIMIT).await?;
    Ok(Release {
        version: version(std::str::from_utf8(&data)?)?,
        digest: None,
    })
}

async fn latest_release(c: &reqwest::Client, custom: Option<&str>) -> Result<Release> {
    if let Some(base) = custom {
        return version_file(c, base).await;
    }
    if let Ok(release) = github_release(c).await {
        return Ok(release);
    }
    let base = format!("{RELEASES}/latest/download");
    let mirrors = MIRRORS.map(|m| format!("{m}/{base}"));
    release_from_files(c, &base, &mirrors).await
}

async fn release_from_files(
    c: &reqwest::Client,
    base: &str,
    mirrors: &[String],
) -> Result<Release> {
    // API 不可达时并行查询，官方文件有效就直接返回，不等较慢的镜像。
    let backups = futures::future::join_all(mirrors.iter().map(|u| version_file(c, u)));
    tokio::pin!(backups);
    let official = version_file(c, base);
    tokio::pin!(official);
    let replies = tokio::select! {
        result = &mut official => match result {
            Ok(release) => return Ok(release),
            Err(_) => backups.await,
        },
        replies = &mut backups => {
            if let Ok(release) = official.await {
                return Ok(release);
            }
            replies
        }
    };
    // 镜像缓存可能不同步，取有效响应中的最高版本。
    replies
        .into_iter()
        .flatten()
        .max_by_key(|r| parse_version(&r.version))
        .context("GitHub 和备用镜像均未返回有效版本，请检查网络或设置抓取代理后重试")
}

pub async fn check(cfg: &Config) -> Result<Check> {
    crate::sources::check_fetch_proxy(cfg).map_err(anyhow::Error::msg)?;
    let custom = custom_base();
    let c = client(cfg, custom.as_deref())?;
    let latest = latest_release(&c, custom.as_deref()).await?.version;
    Ok(Check {
        current: VERSION.to_string(),
        available: is_newer(&latest, VERSION),
        dev: parse_version(VERSION).is_none(),
        supported: asset_name().is_some(),
        latest,
    })
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn expected_sha(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (sum, file) = (it.next()?, it.next()?);
        (file.trim_start_matches('*') == name && valid_sha(sum)).then(|| sum.to_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn download(c: &reqwest::Client, urls: &[String], want: &str) -> Result<Vec<u8>> {
    for url in urls {
        if let Ok(bin) = get(c, url, BINARY_LIMIT).await {
            if hex(&Sha256::digest(&bin)) == want {
                return Ok(bin);
            }
        }
    }
    bail!("所有更新源均下载失败或校验不通过，未替换程序。请检查网络或设置抓取代理后重试")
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
    let custom = custom_base();
    let c = client(cfg, custom.as_deref())?;
    let release = latest_release(&c, custom.as_deref()).await?;
    let latest = release.version;
    if !force && !is_newer(&latest, VERSION) {
        bail!("已经是最新版本（{VERSION}）");
    }
    // 固定版本，避免下载期间 latest 发生变化。内置镜像不能提供自己的校验值。
    let base = custom
        .clone()
        .unwrap_or_else(|| format!("{RELEASES}/download/v{latest}"));
    let want = match release.digest {
        Some(sha) => sha,
        None => {
            let sums = get(&c, &format!("{base}/SHA256SUMS"), META_LIMIT)
                .await
                .context("无法从可信更新源获取 SHA256SUMS，未替换程序。请设置抓取代理后重试")?;
            expected_sha(std::str::from_utf8(&sums)?, name)
                .with_context(|| format!("校验文件里没有 {name} 的有效 SHA-256"))?
        }
    };
    let mut urls = vec![format!("{base}/{name}")];
    if custom.is_none() {
        urls.extend(MIRRORS.map(|m| format!("{m}/{base}/{name}")));
    }
    let bin = download(&c, &urls, &want).await?;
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
    use axum::{routing::get as route, Router};

    #[tokio::test]
    async fn mirrors_skip_errors_html_and_stale_versions() {
        let app = Router::new()
            .route(
                "/html/version.txt",
                route(|| async { "<html>error</html>" }),
            )
            .route("/old/version.txt", route(|| async { "0.1.9" }))
            .route("/new/version.txt", route(|| async { "v0.1.18\n" }))
            .route("/wrong", route(|| async { "corrupt" }))
            .route("/right", route(|| async { "verified" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let bases = ["html", "old", "new"].map(|s| format!("{root}/{s}"));
        let release = release_from_files(&c, &root, &bases).await.unwrap();
        assert_eq!(release.version, "0.1.18");
        assert!(release.digest.is_none());
        let official = release_from_files(&c, &bases[1], &bases).await.unwrap();
        assert_eq!(official.version, "0.1.9");
        assert!(release_from_files(&c, &root, &bases[..1]).await.is_err());

        let urls = ["missing", "wrong", "right"].map(|s| format!("{root}/{s}"));
        let want = hex(&Sha256::digest(b"verified"));
        assert!(download(&c, &urls[..2], &want).await.is_err());
        assert_eq!(download(&c, &urls, &want).await.unwrap(), b"verified");
        server.abort();
    }

    #[test]
    fn checksum_must_match_the_requested_file() {
        let sha = "AB".repeat(32);
        let sums = format!("invalid  app.exe\n{sha}  *app.exe\n");
        assert_eq!(expected_sha(&sums, "app.exe"), Some(sha.to_lowercase()));
        assert_eq!(expected_sha(&sums, "other.exe"), None);
    }
}
