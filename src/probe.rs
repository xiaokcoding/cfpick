//! 探测：TCP 握手延迟、TLS + HTTP 可用性验证（带自定义域名）、WebSocket 节点验证、下载测速。
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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

#[derive(Debug, Clone)]
enum Bind {
    Addr(std::net::IpAddr),
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    Dev(String),
}

static BIND: std::sync::RwLock<Option<Bind>> = std::sync::RwLock::new(None);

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

/// 只检查写法和地址是否可用，不改变当前的绑定。
pub fn check_bind(s: &str) -> Result<(), String> {
    parse_bind(s).map(|_| ())
}

/// 强制直连：之后所有探测连接都从这个本机 IP / 网卡发出。空串取消绑定。
pub fn set_bind(s: &str) -> Result<(), String> {
    *BIND.write().unwrap() = parse_bind(s)?;
    Ok(())
}

async fn dial(addr: SocketAddr) -> std::io::Result<TcpStream> {
    let b = BIND.read().unwrap().clone();
    let Some(b) = b else {
        return TcpStream::connect(addr).await;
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
            sock.bind(SocketAddr::new(ip, 0))?;
        }
        Bind::Dev(_d) => {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            sock.bind_device(Some(_d.as_bytes()))?;
        }
    }
    sock.connect(addr).await
}

const UA: &str = "Mozilla/5.0 (cfpick)";

#[derive(Clone)]
pub struct Prober {
    tls: TlsConnector,
}

#[derive(Debug, Clone)]
pub struct Trace {
    pub colo: String,
    /// CF 看到的来源 IP：直连时是本机出口 IP，经反代时是反代服务器的 IP。
    pub ip: String,
    pub ms: f64,
}

#[derive(Debug, Clone)]
pub struct SpeedUrl {
    pub host: String,
    pub path: String,
}

impl SpeedUrl {
    pub fn parse(url: &str) -> Result<Self, String> {
        let rest = url
            .trim()
            .strip_prefix("https://")
            .ok_or_else(|| "测速地址必须以 https:// 开头".to_string())?;
        let (host, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let host = host.split(':').next().unwrap_or(host).to_lowercase();
        if host.is_empty() {
            return Err("测速地址缺少域名".into());
        }
        Ok(Self {
            host,
            path: path.to_string(),
        })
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
        }
    }

    /// TCP + TLS 握手（非加密端口只做 TCP）。证书必须对 `host` 有效，否则失败。
    async fn connect(
        &self,
        addr: SocketAddr,
        host: &str,
        to: Duration,
    ) -> Result<Box<dyn Stream>, String> {
        let name = ServerName::try_from(host.to_string()).map_err(|_| "域名无效".to_string())?;
        let tcp = timeout(to, dial(addr))
            .await
            .map_err(|_| "TCP 超时".to_string())?
            .map_err(|e| format!("TCP 失败: {}", e.kind()))?;
        let _ = tcp.set_nodelay(true);
        if is_plain(addr.port()) {
            return Ok(Box::new(tcp));
        }
        timeout(to, self.tls.connect(name, tcp))
            .await
            .map_err(|_| "TLS 超时".to_string())?
            .map_err(|e| {
                let s = e.to_string();
                if s.contains("certificate") || s.contains("Certificate") {
                    "证书无效".to_string()
                } else {
                    format!("TLS 失败: {}", s.chars().take(60).collect::<String>())
                }
            })
            .map(|s| Box::new(s) as Box<dyn Stream>)
    }

    /// 用指定域名请求 /cdn-cgi/trace：返回 200 且带机房才算可用。
    pub async fn verify(
        &self,
        addr: SocketAddr,
        host: &str,
        to: Duration,
    ) -> Result<Trace, String> {
        let t = Instant::now();
        let mut s = self.connect(addr, host, to).await?;
        let req = format!(
            "GET /cdn-cgi/trace HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {UA}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
        );
        timeout(to, s.write_all(req.as_bytes()))
            .await
            .map_err(|_| "请求超时".to_string())?
            .map_err(|e| format!("请求失败: {}", e.kind()))?;
        let body = timeout(to, read_some(&mut s, 8192))
            .await
            .map_err(|_| "响应超时".to_string())?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let text = String::from_utf8_lossy(&body);
        let (status, kv) = parse_trace(&text);
        match status {
            Some(200) => {}
            Some(c) => return Err(format!("HTTP {c}")),
            None => return Err("响应无效".into()),
        }
        let colo = kv
            .iter()
            .find(|(k, _)| *k == "colo")
            .map(|(_, v)| v.to_string());
        let ip = kv
            .iter()
            .find(|(k, _)| *k == "ip")
            .map(|(_, v)| v.to_string());
        match colo {
            // 机房代码只接受短的字母数字串：非加密端口上的响应可能被篡改
            Some(colo)
                if !colo.is_empty()
                    && colo.len() <= 8
                    && colo.chars().all(|c| c.is_ascii_alphanumeric()) =>
            {
                Ok(Trace {
                    colo,
                    ip: ip.unwrap_or_default(),
                    ms,
                })
            }
            _ => Err("不是 Cloudflare 响应".into()),
        }
    }

    /// 向域名发 WebSocket 升级请求，返回 HTTP 状态码。edgetunnel 的 Worker 会回 101。
    pub async fn ws_status(
        &self,
        addr: SocketAddr,
        host: &str,
        path: &str,
        to: Duration,
    ) -> Result<u16, String> {
        let mut s = self.connect(addr, host, to).await?;
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {UA}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: Y2ZwaWNrLWNmcGljay1jZg==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        timeout(to, s.write_all(req.as_bytes()))
            .await
            .map_err(|_| "请求超时".to_string())?
            .map_err(|e| format!("请求失败: {}", e.kind()))?;
        let mut buf = [0u8; 256];
        let n = timeout(to, s.read(&mut buf))
            .await
            .map_err(|_| "响应超时".to_string())?
            .map_err(|e| format!("读取失败: {}", e.kind()))?;
        parse_status(&String::from_utf8_lossy(&buf[..n])).ok_or_else(|| "响应无效".to_string())
    }

    /// 下载测速，返回 MB/s。非 200、数据太少都算失败并给出原因。
    pub async fn speed(&self, addr: SocketAddr, url: &SpeedUrl, secs: f64) -> Result<f64, String> {
        let to = Duration::from_secs(4);
        let mut s = self.connect(addr, &url.host, to).await?;
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {UA}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            url.path, url.host
        );
        timeout(to, s.write_all(req.as_bytes()))
            .await
            .map_err(|_| "请求超时".to_string())?
            .map_err(|e| format!("请求失败: {}", e.kind()))?;

        // 读响应头
        let mut head = Vec::with_capacity(2048);
        let mut buf = vec![0u8; 64 * 1024];
        let body_start;
        loop {
            let n = timeout(to, s.read(&mut buf))
                .await
                .map_err(|_| "响应超时".to_string())?
                .map_err(|e| format!("读取失败: {}", e.kind()))?;
            if n == 0 {
                return Err("连接被关闭".into());
            }
            head.extend_from_slice(&buf[..n]);
            if let Some(i) = find(&head, b"\r\n\r\n") {
                body_start = i + 4;
                break;
            }
            if head.len() > 32 * 1024 {
                return Err("响应头过大".into());
            }
        }
        let status =
            parse_status(&String::from_utf8_lossy(&head[..body_start])).ok_or("响应无效")?;
        if status != 200 {
            return Err(format!("测速地址返回 HTTP {status}"));
        }
        let mut bytes = (head.len() - body_start) as u64;
        let t = Instant::now();
        let limit = Duration::from_secs_f64(secs);
        loop {
            let left = limit.saturating_sub(t.elapsed());
            if left.is_zero() {
                break;
            }
            match timeout(left, s.read(&mut buf)).await {
                Err(_) => break,
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => bytes += n as u64,
                Ok(Err(_)) => break,
            }
        }
        let el = t.elapsed().as_secs_f64();
        if bytes < 64 * 1024 || el <= 0.0 {
            return Err(format!("只下载到 {} KB", bytes / 1024));
        }
        Ok(bytes as f64 / 1e6 / el)
    }
}

/// TCP 握手延迟（毫秒）；失败返回 None。
pub async fn tcp_ping(addr: SocketAddr, to: Duration) -> Option<f64> {
    let t = Instant::now();
    match timeout(to, dial(addr)).await {
        Ok(Ok(_s)) => Some(t.elapsed().as_secs_f64() * 1000.0),
        _ => None,
    }
}

async fn read_some<S: AsyncReadExt + Unpin>(s: &mut S, cap: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(1024);
    let mut buf = [0u8; 2048];
    while out.len() < cap {
        match s.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

pub fn parse_status(text: &str) -> Option<u16> {
    let line = text.lines().next()?;
    if !line.starts_with("HTTP/") {
        return None;
    }
    line.split_whitespace().nth(1)?.parse().ok()
}

/// 解析 trace 响应：状态码 + 正文里的 k=v。
pub fn parse_trace(text: &str) -> (Option<u16>, Vec<(&str, &str)>) {
    let status = parse_status(text);
    let body = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
    let kv = body
        .lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    (status, kv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_parsing() {
        let t = "HTTP/1.1 200 OK\r\nServer: cloudflare\r\nContent-Type: text/plain\r\n\r\nfl=1f1\nh=a.com\nip=1.2.3.4\ncolo=HKG\nwarp=off\n";
        let (st, kv) = parse_trace(t);
        assert_eq!(st, Some(200));
        assert!(kv.contains(&("colo", "HKG")));
        assert!(kv.contains(&("ip", "1.2.3.4")));
        // 分块编码的正文也能解析
        let t = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2a\r\nfl=1\ncolo=NRT\n\r\n0\r\n\r\n";
        assert!(parse_trace(t).1.contains(&("colo", "NRT")));
        assert_eq!(parse_trace("HTTP/1.1 403 Forbidden\r\n\r\n").0, Some(403));
        assert_eq!(parse_trace("garbage").0, None);
    }

    #[test]
    fn speed_url() {
        let u = SpeedUrl::parse("https://speed.cloudflare.com/__down?bytes=1").unwrap();
        assert_eq!(u.host, "speed.cloudflare.com");
        assert_eq!(u.path, "/__down?bytes=1");
        assert!(SpeedUrl::parse("http://x.com/a").is_err());
        assert_eq!(SpeedUrl::parse("https://x.com").unwrap().path, "/");
    }
}
