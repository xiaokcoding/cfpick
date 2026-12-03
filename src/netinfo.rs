//! 识别当前网络（运营商 / 出口 IP）和本机代理状态。
use crate::model::NetInfo;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .connect_timeout(Duration::from_secs(3))
        .user_agent("curl/8.5.0")
        .build()
        .unwrap_or_default()
}

fn json_str(v: &serde_json::Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// 按运营商（ASN）识别网络；查不到运营商时退回到出口 IP 的前两段。
pub async fn identify() -> NetInfo {
    let c = client();
    let mut info = NetInfo::default();

    if let Ok(r) = c
        .get("http://ip-api.com/json/?fields=status,query,isp,as,country,regionName&lang=zh-CN")
        .send()
        .await
    {
        if let Ok(v) = r.json::<serde_json::Value>().await {
            if json_str(&v, "status") == "success" {
                info.ip = json_str(&v, "query");
                info.isp = json_str(&v, "isp");
                info.asn = json_str(&v, "as")
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                info.location =
                    format!("{} {}", json_str(&v, "country"), json_str(&v, "regionName"))
                        .trim()
                        .to_string();
            }
        }
    }
    if info.asn.is_empty() {
        if let Ok(r) = c.get("https://ipinfo.io/json").send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                let org = json_str(&v, "org");
                if !org.is_empty() {
                    info.ip = json_str(&v, "ip");
                    let (asn, isp) = org.split_once(' ').unwrap_or((&org, ""));
                    info.asn = asn.to_string();
                    info.isp = isp.to_string();
                    info.location =
                        format!("{} {}", json_str(&v, "country"), json_str(&v, "region"))
                            .trim()
                            .to_string();
                }
            }
        }
    }
    if info.ip.is_empty() {
        for u in [
            "https://www.cloudflare.com/cdn-cgi/trace",
            "https://1.1.1.1/cdn-cgi/trace",
        ] {
            if let Ok(r) = c.get(u).send().await {
                if let Ok(t) = r.text().await {
                    for l in t.lines() {
                        if let Some(v) = l.strip_prefix("ip=") {
                            info.ip = v.to_string();
                        }
                        if let Some(v) = l.strip_prefix("loc=") {
                            info.location = v.to_string();
                        }
                    }
                    if !info.ip.is_empty() {
                        break;
                    }
                }
            }
        }
    }

    if !info.asn.is_empty() {
        info.id = info.asn.clone();
        info.name = format!(
            "{} ({})",
            if info.isp.is_empty() {
                "未知运营商"
            } else {
                &info.isp
            },
            info.asn
        );
    } else if let Ok(ip) = info.ip.parse::<IpAddr>() {
        let p = match ip {
            IpAddr::V4(a) => format!("{}.{}", a.octets()[0], a.octets()[1]),
            IpAddr::V6(a) => format!("{:x}-{:x}", a.segments()[0], a.segments()[1]),
        };
        info.id = format!("ip-{p}");
        info.name = format!("出口 {p}.x.x");
    } else {
        info.id = "unknown".into();
        info.name = "未识别网络".into();
    }
    info
}

/// 检测本机代理，返回提示（空表示未发现）。
pub async fn detect_proxy(domain: &str) -> Vec<String> {
    let mut w = vec![];

    // 1. 透明代理 / TUN：连一个保留测试地址，正常网络下不可能握手成功
    let probes = ["192.0.2.1:443", "198.51.100.1:443"];
    let mut hijacked = 0;
    for p in probes {
        let addr: SocketAddr = p.parse().unwrap();
        if crate::probe::tcp_ping(addr, Duration::from_millis(1200))
            .await
            .is_some()
        {
            hijacked += 1;
        }
    }
    if hijacked > 0 {
        w.push("检测到本机流量被代理接管（TUN / 透明代理）：保留测试地址也能连通。此时测到的是代理出口的效果，请先关闭代理再测。".into());
    }

    // 2. fake-ip DNS
    let host = if domain.is_empty() {
        "www.cloudflare.com"
    } else {
        domain
    };
    if let Ok(addrs) = tokio::net::lookup_host((host, 443)).await {
        let fake = addrs.into_iter().any(|a| match a.ip() {
            IpAddr::V4(v) => v.octets()[0] == 198 && (v.octets()[1] & 0xfe) == 18,
            IpAddr::V6(v) => v.segments()[0] == 0xfc00,
        });
        if fake {
            w.push("DNS 返回了 fake-ip 地址（198.18.x.x），说明代理软件的 TUN / 增强模式开着，结果会失真，请先关闭。".into());
        }
    }

    // 3. TUN 网卡（Linux / 软路由）
    #[cfg(target_os = "linux")]
    if let Ok(rd) = std::fs::read_dir("/sys/class/net") {
        let names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                let l = n.to_lowercase();
                ["tun", "utun", "meta", "clash", "mihomo", "sing"]
                    .iter()
                    .any(|k| l.starts_with(k))
            })
            .collect();
        if !names.is_empty() && hijacked == 0 {
            w.push(format!(
                "发现疑似代理的虚拟网卡（{}）。如果它接管了全部流量，结果会失真。",
                names.join("、")
            ));
        }
    }

    // 4. 系统代理 / 环境变量：不影响直连探测，只提示
    let envs: Vec<&str> = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ]
    .into_iter()
    .filter(|k| std::env::var(k).is_ok_and(|v| !v.is_empty()))
    .collect();
    #[allow(unused_mut)]
    let mut sys = !envs.is_empty();
    #[cfg(target_os = "windows")]
    {
        if let Ok(o) = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
                "/v",
                "ProxyEnable",
            ])
            .output()
        {
            if String::from_utf8_lossy(&o.stdout).contains("0x1") {
                sys = true;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(o) = std::process::Command::new("scutil").arg("--proxy").output() {
            let s = String::from_utf8_lossy(&o.stdout);
            if s.lines().any(|l| {
                let l = l.trim();
                (l.starts_with("HTTPEnable")
                    || l.starts_with("HTTPSEnable")
                    || l.starts_with("SOCKSEnable"))
                    && l.ends_with(": 1")
            }) {
                sys = true;
            }
        }
    }
    if sys && hijacked == 0 {
        w.push("检测到系统代理已开启。探测走直连不受影响，但如果代理软件同时开着 TUN / 全局模式，请先关闭。".into());
    }
    w
}
