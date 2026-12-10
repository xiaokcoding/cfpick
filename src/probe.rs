//! 探测：TCP 握手延迟、TLS + HTTP 可用性验证（带自定义域名）、WebSocket 节点验证、下载测速。
use axum::body::Bytes;
use base64::Engine;
use http_body_util::{BodyExt, Empty};
use hyper::{body::Incoming, Request, Response};
use hyper_util::rt::TokioIo;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpSocket, TcpStream};
use tokio::time::timeout;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

/// Cloudflare 的非加密（HTTP）端口。其余端口一律按 TLS 处理。
pub const PLAIN_PORTS: [u16; 7] = [80, 8080, 8880, 2052, 2082, 2086, 2095];

pub fn is_plain(port: u16) -> bool {
    PLAIN_PORTS.contains(&port)
}

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// 探测失败的结构化原因。展示文案（中文）由 Display 给出；
/// 引擎按变体分类（比如区分「测速地址返回 HTTP 错误」和连接类错误），不再匹配文案。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProbeError {
    /// 域名不是合法的 TLS ServerName。
    InvalidHost,
    TcpTimeout,
    /// TCP 连接失败，附 io::ErrorKind。
    Tcp(String),
    TlsTimeout,
    CertInvalid,
    /// TLS 握手失败（非证书原因），附截断后的原因。
    Tls(String),
    WriteTimeout,
    Write(String),
    RespTimeout,
    Read(String),
    /// 验证请求收到非 200 响应。
    Http(u16),
    /// 测速地址收到非 200 响应：多半是测速地址的问题，不是这个 IP 的问题。
    SpeedHttp(u16),
    InvalidResponse,
    NotCloudflare,
    Closed,
    HeaderTooLarge,
    /// 测速下载到的数据太少，附字节数。
    TooSmall(u64),
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidHost => write!(f, "域名无效"),
            Self::TcpTimeout => write!(f, "TCP 超时"),
            Self::Tcp(k) => write!(f, "TCP 失败: {k}"),
            Self::TlsTimeout => write!(f, "TLS 超时"),
            Self::CertInvalid => write!(f, "证书无效"),
            Self::Tls(s) => write!(f, "TLS 失败: {s}"),
            Self::WriteTimeout => write!(f, "请求超时"),
            Self::Write(k) => write!(f, "请求失败: {k}"),
            Self::RespTimeout => write!(f, "响应超时"),
            Self::Read(k) => write!(f, "读取失败: {k}"),
            Self::Http(c) => write!(f, "HTTP {c}"),
            Self::SpeedHttp(c) => write!(f, "测速地址返回 HTTP {c}"),
            Self::InvalidResponse => write!(f, "响应无效"),
            Self::NotCloudflare => write!(f, "不是 Cloudflare 响应"),
            Self::Closed => write!(f, "连接被关闭"),
            Self::HeaderTooLarge => write!(f, "响应头过大"),
            Self::TooSmall(bytes) => write!(f, "只下载到 {} KB", bytes / 1024),
        }
    }
}

impl std::error::Error for ProbeError {}

/// 存档里只留了错误的文字：用它判断是不是测速地址限流（429），文案只在这一个文件里出现。
pub fn is_rate_limited(err_text: &str) -> bool {
    err_text == ProbeError::SpeedHttp(429).to_string()
}

#[derive(Debug, Clone)]
enum Bind {
    Addr(std::net::IpAddr),
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    Dev(String),
}

fn parse_bind(s: &str) -> Result<Option<Bind>, String> {
    let s = s.trim();
    if s.is_empty() {
        Ok(None)
    } else if let Ok(ip) = s.parse::<std::net::IpAddr>() {
        if std::net::TcpListener::bind((ip, 0)).is_err() {
            return Err(format!("{ip} 不是本机网卡上的地址"));
        }
        Ok(Some(Bind::Addr(ip)))
    } else if cfg!(any(target_os = "linux", target_os = "android")) {
        if !std::path::Path::new("/sys/class/net").join(s).exists() {
            return Err(format!("找不到网卡 {s}"));
        }
        Ok(Some(Bind::Dev(s.to_string())))
    } else {
        Err("这个系统上「强制直连」请填本机物理网卡的 IP 地址（不是网卡名）".into())
    }
}

/// 只检查写法和地址是否可用，不创建探测器。
pub fn check_bind(s: &str) -> Result<(), String> {
    parse_bind(s).map(|_| ())
}

const UA: &str = "Mozilla/5.0 (cfpick)";

/// 探测器：TLS 配置 + 本次运行的绑定 / 重定向，随运行传递，没有全局状态。
#[derive(Clone)]
pub struct Prober {
    tls: TlsConnector,
    bind: Option<Bind>,
    /// 测试专用：所有探测连接都改连这个地址。
    redirect: Option<SocketAddr>,
}

#[derive(Debug, Clone)]
pub struct Trace {
    pub colo: String,
    /// CF 看到的来源 IP：直连时是本机出口 IP，经反代时是反代服务器的 IP。
    pub ip: String,
    pub ms: f64,
}

/// 一次下载测速的吞吐和实际采样信息。
#[derive(Debug, Clone, PartialEq)]
pub struct SpeedMeasurement {
    pub mb_per_sec: f64,
    pub bytes: u64,
    pub seconds: f64,
    pub end_reason: &'static str,
}

#[derive(Debug, Clone)]
pub struct SpeedUrl {
    pub host: String,
    pub path: String,
    pub authority: String,
}

impl SpeedUrl {
    pub fn parse(url: &str) -> Result<Self, String> {
        let u = reqwest::Url::parse(url.trim()).map_err(|_| "测速地址无效".to_string())?;
        if u.scheme() != "https" {
            return Err("测速地址必须以 https:// 开头".into());
        }
        if !u.username().is_empty() || u.password().is_some() {
            return Err("测速地址不能包含用户名或密码".into());
        }
        let host = u
            .host_str()
            .ok_or("测速地址缺少域名")?
            .trim_matches(['[', ']'])
            .to_string();
        let authority = match u.port() {
            Some(p) => format!("{}:{p}", u.host_str().unwrap()),
            None => u.host_str().unwrap().to_string(),
        };
        let path = match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        };
        Ok(Self {
            host,
            authority,
            path,
        })
    }

    pub fn key(&self) -> String {
        format!("https://{}{}", self.authority, self.path)
    }
}

/// 取消、超时和提前返回时，同时停止 HTTP 连接任务，关闭底层连接。
struct ConnectionTask(tokio::task::JoinHandle<()>);
impl Drop for ConnectionTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Default for Prober {
    fn default() -> Self {
        Self::new()
    }
}

impl Prober {
    pub fn new() -> Self {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut cfg = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Self {
            tls: TlsConnector::from(Arc::new(cfg)),
            bind: None,
            redirect: None,
        }
    }

    /// 强制直连：这个探测器的所有连接都从这个本机 IP / 网卡发出。空串不绑定。
    pub fn with_bind(mut self, s: &str) -> Result<Self, String> {
        self.bind = parse_bind(s)?;
        Ok(self)
    }

    /// 测试专用：把所有探测连接重定向到本地模拟服务。
    pub(crate) fn with_redirect(mut self, a: SocketAddr) -> Self {
        self.redirect = Some(a);
        self
    }

    async fn dial(&self, addr: SocketAddr) -> std::io::Result<TcpStream> {
        let addr = self.redirect.unwrap_or(addr);
        let Some(b) = &self.bind else {
            let s = TcpStream::connect(addr).await?;
            // 握手类连接用完就丢，用 RST 关闭，避免留下大量 TIME_WAIT
            let _ = s.set_zero_linger();
            return Ok(s);
        };
        let sock = if addr.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        match b {
            Bind::Addr(ip) => {
                // 地址族不一致就绑不上；宁可这条探测失败，也不从默认路由发出去
                if ip.is_ipv4() != addr.is_ipv4() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AddrNotAvailable,
                        "强制直连的地址与目标的 IP 版本不一致",
                    ));
                }
                sock.bind(SocketAddr::new(*ip, 0))?;
            }
            Bind::Dev(_d) => {
                #[cfg(any(target_os = "linux", target_os = "android"))]
                sock.bind_device(Some(_d.as_bytes()))?;
            }
        }
        let s = sock.connect(addr).await?;
        let _ = s.set_zero_linger();
        Ok(s)
    }

    /// TCP 握手延迟（毫秒）；失败返回 None。
    pub async fn tcp_ping(&self, addr: SocketAddr, to: Duration) -> Option<f64> {
        let t = Instant::now();
        match timeout(to, self.dial(addr)).await {
            Ok(Ok(_s)) => Some(t.elapsed().as_secs_f64() * 1000.0),
            _ => None,
        }
    }

    /// TCP + TLS 握手（非加密端口只做 TCP）。证书必须对 `host` 有效，否则失败。
    async fn connect(
        &self,
        addr: SocketAddr,
        host: &str,
        to: Duration,
    ) -> Result<Box<dyn Stream>, ProbeError> {
        let name = ServerName::try_from(host.to_string()).map_err(|_| ProbeError::InvalidHost)?;
        let tcp = timeout(to, self.dial(addr))
            .await
            .map_err(|_| ProbeError::TcpTimeout)?
            .map_err(|e| ProbeError::Tcp(e.kind().to_string()))?;
        let _ = tcp.set_nodelay(true);
        if is_plain(addr.port()) {
            return Ok(Box::new(tcp));
        }
        timeout(to, self.tls.connect(name, tcp))
            .await
            .map_err(|_| ProbeError::TlsTimeout)?
            .map_err(|e| {
                let s = e.to_string();
                if s.contains("certificate") || s.contains("Certificate") {
                    ProbeError::CertInvalid
                } else {
                    ProbeError::Tls(s.chars().take(60).collect())
                }
            })
            .map(|s| Box::new(s) as Box<dyn Stream>)
    }

    async fn request(
        &self,
        addr: SocketAddr,
        host: &str,
        request: Request<Empty<Bytes>>,
        to: Duration,
    ) -> Result<(Response<Incoming>, ConnectionTask), ProbeError> {
        timeout(to, async {
            let stream = self.connect(addr, host, to).await?;
            let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
                .max_buf_size(32 * 1024)
                .handshake(TokioIo::new(stream))
                .await
                .map_err(http_error)?;
            let task = ConnectionTask(tokio::spawn(async move {
                let _ = connection.await;
            }));
            let response = sender.send_request(request).await.map_err(http_error)?;
            Ok((response, task))
        })
        .await
        .map_err(|_| ProbeError::RespTimeout)?
    }

    /// 完整解码 trace 正文；耗时记录为建连到收到完整响应头。
    pub async fn verify(
        &self,
        addr: SocketAddr,
        host: &str,
        to: Duration,
    ) -> Result<Trace, ProbeError> {
        let started = Instant::now();
        let request = request_builder(host, "/cdn-cgi/trace")
            .header("connection", "close")
            .body(Empty::new())
            .map_err(|_| ProbeError::InvalidHost)?;
        let (response, _task) = self.request(addr, host, request, to).await?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        if response.status() != 200 {
            return Err(ProbeError::Http(response.status().as_u16()));
        }
        let mut body = response.into_body();
        let bytes = timeout(to.saturating_sub(started.elapsed()), async {
            let mut bytes = Vec::new();
            while let Some(frame) = body.frame().await {
                let frame = frame.map_err(http_error)?;
                if let Ok(data) = frame.into_data() {
                    if bytes.len() + data.len() > 8192 {
                        return Err(ProbeError::InvalidResponse);
                    }
                    bytes.extend_from_slice(&data);
                }
            }
            Ok(bytes)
        })
        .await
        .map_err(|_| ProbeError::RespTimeout)??;
        let text = String::from_utf8_lossy(&bytes);
        let field = |key| {
            text.lines()
                .filter_map(|l| l.trim().split_once('='))
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
                .unwrap_or_default()
        };
        let colo = field("colo");
        if colo.is_empty() || colo.len() > 8 || !colo.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(ProbeError::NotCloudflare);
        }
        Ok(Trace {
            colo,
            ip: field("ip"),
            ms,
        })
    }

    /// 验证完整 WebSocket 升级响应和随机挑战；不代表代理协议数据流已验证。
    pub async fn ws_status(
        &self,
        addr: SocketAddr,
        host: &str,
        path: &str,
        to: Duration,
    ) -> Result<u16, ProbeError> {
        let key = base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 16]>());
        let accept = base64::engine::general_purpose::STANDARD.encode(
            ring::digest::digest(
                &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
                format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
            )
            .as_ref(),
        );
        let request = request_builder(host, path)
            .header("upgrade", "websocket")
            .header("connection", "Upgrade")
            .header("sec-websocket-key", key)
            .header("sec-websocket-version", "13")
            .body(Empty::new())
            .map_err(|_| ProbeError::InvalidHost)?;
        let (response, _task) = self.request(addr, host, request, to).await?;
        let status = response.status().as_u16();
        if status == 101 {
            let token = |name: &str, value: &str| {
                response
                    .headers()
                    .get_all(name)
                    .iter()
                    .filter_map(|h| h.to_str().ok())
                    .flat_map(|s| s.split(','))
                    .any(|s| s.trim().eq_ignore_ascii_case(value))
            };
            if !token("upgrade", "websocket")
                || !token("connection", "upgrade")
                || response
                    .headers()
                    .get("sec-websocket-accept")
                    .and_then(|h| h.to_str().ok())
                    != Some(accept.as_str())
            {
                return Err(ProbeError::InvalidResponse);
            }
        }
        Ok(status)
    }

    /// 下载测速。按解码后的正文计数，短响应使用总字节 / 总耗时。
    pub async fn speed(
        &self,
        addr: SocketAddr,
        url: &SpeedUrl,
        secs: f64,
    ) -> Result<SpeedMeasurement, ProbeError> {
        if !secs.is_finite() || secs <= 0.0 || secs > 3600.0 {
            return Err(ProbeError::InvalidResponse);
        }
        let started = Instant::now();
        let request = request_builder(&url.authority, &url.path)
            .header("connection", "close")
            .header("accept-encoding", "identity")
            .body(Empty::new())
            .map_err(|_| ProbeError::InvalidHost)?;
        let (response, _task) = self
            .request(addr, &url.host, request, Duration::from_secs(4))
            .await?;
        if response.status() != 200 {
            return Err(ProbeError::SpeedHttp(response.status().as_u16()));
        }
        if response
            .headers()
            .get("content-encoding")
            .is_some_and(|h| h != "identity")
        {
            return Err(ProbeError::InvalidResponse);
        }
        let mut body = response.into_body();
        let transfer = Instant::now();
        let limit = Duration::from_secs_f64(secs);
        let (mut total, mut warm_bytes) = (0u64, 0u64);
        let mut warm_end = None;
        let mut response_complete = false;
        loop {
            let left = limit.saturating_sub(transfer.elapsed());
            if left.is_zero() {
                break;
            }
            match timeout(left, body.frame()).await {
                Err(_) => break,
                Ok(None) => {
                    response_complete = true;
                    break;
                }
                Ok(Some(frame)) => {
                    let frame = frame.map_err(http_error)?;
                    if let Ok(data) = frame.into_data() {
                        total += data.len() as u64;
                        if secs >= 2.0
                            && warm_end.is_none()
                            && transfer.elapsed() >= Duration::from_millis(500)
                        {
                            warm_bytes = total;
                            warm_end = Some(Instant::now());
                        }
                    }
                }
            }
        }
        if total < 64 * 1024 {
            return Err(ProbeError::TooSmall(total));
        }
        // 只有预热后还有足够长、足够大的样本才排除预热，否则保留整份有限文件。
        let (bytes, elapsed) = match warm_end {
            Some(t)
                if total - warm_bytes >= 64 * 1024 && t.elapsed() >= Duration::from_millis(500) =>
            {
                (total - warm_bytes, t.elapsed())
            }
            _ => (total, started.elapsed()),
        };
        let seconds = elapsed.as_secs_f64().max(1e-6);
        Ok(SpeedMeasurement {
            mb_per_sec: bytes as f64 / 1e6 / seconds,
            bytes,
            seconds,
            end_reason: if response_complete {
                "response_complete"
            } else {
                "sample_window_elapsed"
            },
        })
    }
}

fn request_builder(host: &str, path: &str) -> hyper::http::request::Builder {
    Request::builder()
        .method("GET")
        .uri(path)
        .header("host", host)
        .header("user-agent", UA)
        .header("accept", "*/*")
}

fn http_error(error: hyper::Error) -> ProbeError {
    if error.is_parse_too_large() {
        ProbeError::HeaderTooLarge
    } else if error.is_parse() {
        ProbeError::InvalidResponse
    } else {
        ProbeError::Read(error.to_string().chars().take(100).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn speed_url() {
        let u = SpeedUrl::parse("https://speed.cloudflare.com/__down?bytes=1").unwrap();
        assert_eq!(u.host, "speed.cloudflare.com");
        assert_eq!(u.path, "/__down?bytes=1");
        assert!(SpeedUrl::parse("http://x.com/a").is_err());
        assert_eq!(SpeedUrl::parse("https://x.com").unwrap().path, "/");
        let u = SpeedUrl::parse("https://EXAMPLE.com:8443?bytes=1#ignored").unwrap();
        assert_eq!(
            (u.host.as_str(), u.authority.as_str(), u.path.as_str()),
            ("example.com", "example.com:8443", "/?bytes=1")
        );
        let u = SpeedUrl::parse("https://[2606:4700::1]:8443/file").unwrap();
        assert_eq!(u.host, "2606:4700::1");
        assert_eq!(u.authority, "[2606:4700::1]:8443");
        assert!(SpeedUrl::parse("https://user:password@example.com/").is_err());
    }

    #[test]
    fn error_display_and_class() {
        // 展示文案与旧版字符串一致（存档和前端直接显示这些文本）
        assert_eq!(ProbeError::Http(403).to_string(), "HTTP 403");
        assert_eq!(
            ProbeError::SpeedHttp(429).to_string(),
            "测速地址返回 HTTP 429"
        );
        assert_eq!(ProbeError::TooSmall(1024).to_string(), "只下载到 1 KB");
        assert_eq!(
            ProbeError::Tcp("ConnectionRefused".into()).to_string(),
            "TCP 失败: ConnectionRefused"
        );
        // 引擎按变体分类：测速地址的 HTTP 错误 ≠ 验证的 HTTP 错误
        assert!(matches!(
            ProbeError::SpeedHttp(500),
            ProbeError::SpeedHttp(_)
        ));
        assert!(!matches!(ProbeError::Http(500), ProbeError::SpeedHttp(_)));
        assert!(matches!(
            ProbeError::SpeedHttp(429),
            ProbeError::SpeedHttp(429)
        ));
        // 限流只认测速地址的 429；错误可以按变体归并计数
        assert!(is_rate_limited(&ProbeError::SpeedHttp(429).to_string()));
        assert!(!is_rate_limited(&ProbeError::SpeedHttp(500).to_string()));
        assert!(!is_rate_limited(&ProbeError::Http(429).to_string()));
        let mut by_kind: HashMap<ProbeError, usize> = HashMap::new();
        *by_kind.entry(ProbeError::TlsTimeout).or_default() += 1;
        *by_kind.entry(ProbeError::TlsTimeout).or_default() += 1;
        *by_kind.entry(ProbeError::TlsTimeout).or_default() += 1;
        assert_eq!(by_kind[&ProbeError::TlsTimeout], 3);
        assert_eq!(
            by_kind.keys().map(|k| k.to_string()).collect::<Vec<_>>(),
            vec!["TLS 超时"]
        );
    }

    #[tokio::test]
    async fn bind_is_per_prober() {
        // 绑定只影响这个探测器，不再是进程级状态
        let bound = Prober::new().with_bind("127.0.0.1").unwrap();
        let plain = Prober::new();
        assert!(bound.bind.is_some());
        assert!(plain.bind.is_none());
        // 空串不绑定；既不是 IP 也不是网卡名的报错
        assert!(Prober::new().with_bind("").unwrap().bind.is_none());
        assert!(Prober::new().with_bind("not-an-ip-or-dev").is_err());
    }
}
