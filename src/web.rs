//! 本地网页界面：只是引擎的一层壳。
use crate::config::{now, Config, DataDir, Source};
use crate::engine::{self, Mode, RunOpts};
use crate::model::{Event, Reporter, RunMode, RunResult};
use crate::output::{format_csv, format_list, select};
use crate::store::{list_networks, NetState, RunMeta};
use anyhow::{Context, Result};
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::Stream;
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

const INDEX: &str = include_str!("../assets/index.html");
const STYLE: &str = include_str!("../assets/style.css");
const SCRIPT: &str = include_str!("../assets/app.js");

/// 历史文件的签名（路径、修改时间、大小）和对应读出的历史。
type NetsCache = (Vec<(PathBuf, Option<SystemTime>, u64)>, Vec<NetState>);

#[derive(Clone)]
struct App {
    dir: DataDir,
    rep: Reporter,
    running: Arc<AtomicBool>,
    /// 本次运行已发生的事件，页面刷新后可以补上进度。
    backlog: Arc<Mutex<Vec<Event>>>,
    /// 本进程里最近一次跑完的网络。
    current: Arc<Mutex<Option<String>>>,
    /// 实际监听地址，用来校验 Host。
    local: SocketAddr,
    /// 监听非本机地址时启用：接口请求必须带上它。
    token: Option<String>,
    /// 各网络的历史和对应文件的签名，文件没变时不重复读盘。
    nets: Arc<Mutex<Option<NetsCache>>>,
}

struct ApiErr(anyhow::Error);
impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("{:#}", self.0) })),
        )
            .into_response()
    }
}
impl<E: Into<anyhow::Error>> From<E> for ApiErr {
    fn from(e: E) -> Self {
        ApiErr(e.into())
    }
}
type Api<T> = std::result::Result<T, ApiErr>;

pub async fn serve(dir: DataDir, listen: Option<String>, open: bool) -> Result<()> {
    let cfg = dir.load_config()?;
    let listen = listen.unwrap_or(cfg.listen.clone());
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| format!("无法监听 {listen}（端口被占用？可用 --listen 换一个）"))?;
    let addr = listener.local_addr()?;
    // 监听非本机地址时局域网里都能连上来，接口请求必须带 token
    let token = if addr.ip().is_loopback() {
        None
    } else {
        Some(new_token())
    };
    let app = App {
        dir,
        rep: Reporter::new(),
        running: Arc::new(AtomicBool::new(false)),
        backlog: Default::default(),
        current: Default::default(),
        local: addr,
        token,
        nets: Default::default(),
    };
    let host = if addr.ip().is_unspecified() {
        format!("127.0.0.1:{}", addr.port())
    } else {
        addr.to_string()
    };
    let mut url = format!("http://{host}/");
    if let Some(t) = &app.token {
        url.push_str(&format!("?token={t}"));
    }
    eprintln!("网页界面：{url}  （Ctrl+C 退出）");
    if app.token.is_some() {
        eprintln!("注意：正在监听非本机地址，局域网内其他设备要带上地址里的 token 才能打开。");
    }
    // 把事件攒进 backlog
    let mut rx = app.rep.subscribe();
    let backlog = app.backlog.clone();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(e) => {
                    let mut b = backlog.lock().unwrap();
                    if let Event::Stage { id, name, .. } = &e {
                        // 同一阶段只留最新进度
                        if let Some(Event::Stage {
                            id: last,
                            name: last_name,
                            ..
                        }) = b.last()
                        {
                            if last == id && last_name == name {
                                b.pop();
                            }
                        }
                    }
                    b.push(e);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    });
    let router = Router::new()
        .route("/", get(|| async { Html(INDEX) }))
        .route(
            "/style.css",
            get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE) }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    SCRIPT,
                )
            }),
        )
        .route(
            "/map.json",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    include_str!("../assets/map.json"),
                )
            }),
        )
        .route("/api/state", get(state))
        .route("/api/config", post(save_config))
        .route("/api/config/reset", post(reset_config))
        .route("/api/sources", post(save_sources))
        .route("/api/sources/reset", post(reset_sources))
        .route("/api/run", post(start))
        .route("/api/cancel", post(cancel))
        .route("/api/events", get(events))
        .route("/api/export", get(export))
        .route("/api/update", get(check_update).post(apply_update))
        .layer(axum::middleware::from_fn(json_posts_only))
        .layer(axum::middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app);
    if open {
        open_browser(&url);
    }
    // 进度推送是长连接，优雅关闭会一直等它；Ctrl+C 直接退出
    tokio::select! {
        r = axum::serve(listener, router) => r?,
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}

/// 所有 POST 必须是 JSON：别的网站用表单跨站提交不了 JSON（会先触发预检，这里不应答）。
async fn json_posts_only(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let is_json = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if req.method() == axum::http::Method::POST && !is_json {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Json(json!({ "error": "只接受 JSON 请求" })),
        )
            .into_response();
    }
    next.run(req).await
}

/// 只接受 Host 与实际监听地址一致的请求：别的网站把域名解析到本机，也冒充不了这个页面（防 DNS rebinding）。
/// 监听非本机地址时，接口请求还必须带上启动时生成的 token。
async fn guard(
    State(app): State<App>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let host_ok = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| host_matches(h, app.local));
    if !host_ok {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Host 与监听地址不一致" })),
        )
            .into_response();
    }
    if let Some(tok) = &app.token {
        if req.uri().path().starts_with("/api/") {
            let given = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(str::to_string)
                .or_else(|| {
                    req.uri().query().and_then(|q| {
                        q.split('&')
                            .find_map(|kv| kv.strip_prefix("token="))
                            .map(str::to_string)
                    })
                });
            if given.as_deref() != Some(tok.as_str()) {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "缺少 token：请用启动时打印的完整地址打开" })),
                )
                    .into_response();
            }
        }
    }
    next.run(req).await
}

/// `Host` 头的主机必须是本机监听的地址（或 localhost），端口必须是监听端口。
fn host_matches(h: &str, local: SocketAddr) -> bool {
    let (host, port) = match h.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((ip, tail)) => (ip, tail.strip_prefix(':')),
            None => return false,
        },
        None => match h.rsplit_once(':') {
            Some((a, b)) => (a, Some(b)),
            None => (h, None),
        },
    };
    if port.and_then(|p| p.parse::<u16>().ok()) != Some(local.port()) {
        return false;
    }
    let lip = local.ip();
    if host.eq_ignore_ascii_case("localhost") {
        return lip.is_loopback() || lip.is_unspecified();
    }
    // 监听 0.0.0.0 时接受任何本机 IP，但 Host 必须写成 IP，不能是域名
    host.parse::<IpAddr>()
        .is_ok_and(|ip| lip.is_unspecified() || ip == lip)
}

fn new_token() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn open_browser(url: &str) {
    let r = if cfg!(target_os = "windows") {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open")
            .arg(url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    let _ = r;
}

impl App {
    /// 各网络的历史；文件没变时用上次读到的结果，不必每个请求都读盘。
    fn networks(&self) -> Vec<NetState> {
        let mut sig: Vec<(PathBuf, Option<SystemTime>, u64)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.dir.path().join("networks")) {
            for e in rd.flatten() {
                if e.path().extension().is_some_and(|x| x == "json") {
                    if let Ok(m) = e.metadata() {
                        sig.push((e.path(), m.modified().ok(), m.len()));
                    }
                }
            }
        }
        sig.sort();
        let mut c = self.nets.lock().unwrap();
        if let Some((s, v)) = c.as_ref() {
            if *s == sig {
                return v.clone();
            }
        }
        let v = list_networks(&self.dir);
        *c = Some((sig, v.clone()));
        v
    }
}

#[derive(serde::Serialize)]
struct HistoryItem {
    started: u64,
    mode: RunMode,
    stable: usize,
    rows: usize,
    secs: f64,
    /// 完整结果是否还在（旧版本只存了走势概况）。
    available: bool,
}

impl HistoryItem {
    fn from_meta(m: &RunMeta, available: bool) -> Self {
        Self {
            started: m.started,
            mode: m.mode,
            stable: m.stable,
            rows: m.rows,
            secs: m.secs,
            available,
        }
    }
}

/// 一个网络的全部已知运行：归档的完整结果 + 当前 last + 旧版本只留下的走势概况。
fn history_items(s: &NetState) -> Vec<HistoryItem> {
    let mut items: Vec<HistoryItem> = s
        .history
        .iter()
        .map(|m| HistoryItem::from_meta(m, true))
        .collect();
    if let Some(l) = &s.last {
        if !items.iter().any(|x| x.started == l.started) {
            items.push(HistoryItem::from_meta(&RunMeta::from_result(l), true));
        }
    }
    for p in &s.runs {
        let covered = if p.started > 0 {
            items.iter().any(|x| x.started == p.started)
        } else {
            items.iter().any(|x| x.started.abs_diff(p.t) <= 300)
        };
        if covered {
            continue;
        }
        items.push(HistoryItem {
            started: if p.started > 0 { p.started } else { p.t },
            mode: p.mode,
            stable: p.stable,
            rows: 0,
            secs: p.secs,
            available: false,
        });
    }
    items.sort_by_key(|x| std::cmp::Reverse(x.started));
    items
}

fn pick_result(
    app: &App,
    network: Option<&str>,
    run: Option<u64>,
) -> Result<(Option<RunResult>, Vec<Value>)> {
    let nets = app.networks();
    let want = network
        .map(|s| s.to_string())
        .or_else(|| app.current.lock().unwrap().clone());
    let chosen = want
        .as_ref()
        .and_then(|w| nets.iter().find(|s| &s.network.id == w))
        .or_else(|| nets.first());
    let res = if let Some(started) = run {
        Some(
            chosen
                .and_then(|s| s.load_result(&app.dir, started))
                .context("找不到这次历史结果")?,
        )
    } else {
        chosen.and_then(|s| s.last.clone())
    };
    let list = nets
        .iter()
        .map(|s| {
            json!({
                "id": s.network.id, "name": s.network.name,
                "last_run": s.last.as_ref().map(|l| l.started).unwrap_or(0),
                "last_full": s.last_full,
                "mode": s.last.as_ref().map(|l| l.mode).unwrap_or_default(),
                "stable": s.last.as_ref().map(|l| l.rows.iter().filter(|r| r.stable).count()).unwrap_or(0),
                "segs": s.segs.len(), "good": s.good.len(),
                "runs": s.runs,
                "history": history_items(s),
            })
        })
        .collect();
    Ok((res, list))
}

#[derive(Deserialize, Default)]
struct StateQ {
    network: Option<String>,
    run: Option<u64>,
}

async fn state(State(app): State<App>, Query(q): Query<StateQ>) -> Api<Json<Value>> {
    let cfg = app.dir.load_config()?;
    let sources = app.dir.load_sources()?;
    let (result, networks) = pick_result(&app, q.network.as_deref(), q.run)?;
    let list = result
        .as_ref()
        .map(|r| select(&r.rows, &cfg))
        .unwrap_or_default();
    let picked: Vec<String> = list.iter().map(|r| r.key()).collect();
    Ok(Json(json!({
        "version": crate::update::VERSION,
        "now": now(),
        "config": cfg,
        "defaults": Config::default(),
        "sources": sources,
        "running": app.running.load(Ordering::SeqCst),
        "backlog": *app.backlog.lock().unwrap(),
        "result": result,
        "networks": networks,
        "list": format_list(&list, cfg.label_metrics),
        "picked": picked,
        "data_dir": app.dir.path().display().to_string(),
    })))
}

async fn check_update(State(app): State<App>) -> Api<Json<Value>> {
    let cfg = app.dir.load_config()?;
    Ok(Json(json!(crate::update::check(&cfg).await?)))
}

async fn apply_update(State(app): State<App>) -> Api<Json<Value>> {
    if app.running.load(Ordering::SeqCst) {
        return Err(anyhow::anyhow!("正在测试，等测试结束后再更新").into());
    }
    let cfg = app.dir.load_config()?;
    let v = crate::update::apply(&cfg, false).await?;
    Ok(Json(json!({ "ok": true, "version": v })))
}

async fn save_config(State(app): State<App>, Json(mut cfg): Json<Config>) -> Api<Json<Value>> {
    cfg.sanitize();
    if let Err(e) = crate::probe::check_bind(&cfg.bind) {
        return Err(anyhow::anyhow!("「强制直连」设置无效：{e}").into());
    }
    if let Err(e) = crate::sources::check_fetch_proxy(&cfg) {
        return Err(anyhow::Error::msg(e).into());
    }
    app.dir.save_config(&cfg)?;
    Ok(Json(json!({ "ok": true, "config": cfg })))
}

async fn reset_config(State(app): State<App>) -> Api<Json<Value>> {
    let old = app.dir.load_config()?;
    let cfg = Config {
        // 只重置「参数」页里的项；域名、手动导入、抓取代理、监听地址保留
        domain: old.domain,
        listen: old.listen,
        manual: old.manual,
        fetch_proxy: old.fetch_proxy,
        ..Default::default()
    };
    app.dir.save_config(&cfg)?;
    Ok(Json(json!({ "ok": true })))
}

async fn save_sources(State(app): State<App>, Json(list): Json<Vec<Source>>) -> Api<Json<Value>> {
    let mut seen = std::collections::HashSet::new();
    for s in &list {
        if s.name.trim().is_empty() {
            return Err(anyhow::anyhow!("来源名称不能为空").into());
        }
        if !seen.insert(s.name.clone()) {
            return Err(anyhow::anyhow!("来源名称重复：{}", s.name).into());
        }
        if s.url.is_empty() && s.items.is_empty() {
            return Err(anyhow::anyhow!("来源「{}」需要填网址或内容", s.name).into());
        }
        if !s.url.is_empty() && !s.url.starts_with("http://") && !s.url.starts_with("https://") {
            return Err(
                anyhow::anyhow!("来源「{}」的网址要以 http:// 或 https:// 开头", s.name).into(),
            );
        }
    }
    app.dir.save_sources(&list)?;
    Ok(Json(json!({ "ok": true })))
}

async fn reset_sources(State(app): State<App>) -> Api<Json<Value>> {
    app.dir.reset_sources()?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize, Default)]
struct StartReq {
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    refresh: bool,
    #[serde(default)]
    rescan_all: bool,
}

async fn start(State(app): State<App>, Json(req): Json<StartReq>) -> Api<Json<Value>> {
    if app.running.swap(true, Ordering::SeqCst) {
        return Err(anyhow::anyhow!("已经在运行了").into());
    }
    let loaded = app
        .dir
        .load_config()
        .and_then(|c| Ok((c, app.dir.load_sources()?)));
    let (cfg, sources) = match loaded {
        Ok(x) => x,
        Err(e) => {
            app.running.store(false, Ordering::SeqCst);
            return Err(e.into());
        }
    };
    app.backlog.lock().unwrap().clear();
    app.rep.reset();
    let opts = RunOpts {
        mode: req.mode,
        refresh_sources: req.refresh,
        rescan_all: req.rescan_all,
        network: None,
    };
    tokio::spawn(async move {
        let r = engine::run(&app.dir, &cfg, &sources, &opts, &app.rep).await;
        let ev = match r {
            Ok(res) => {
                *app.current.lock().unwrap() = Some(res.network.id.clone());
                Event::Finished {
                    ok: true,
                    error: String::new(),
                }
            }
            Err(e) => Event::Finished {
                ok: false,
                error: format!("{e:#}"),
            },
        };
        app.running.store(false, Ordering::SeqCst);
        app.rep.send(ev);
    });
    Ok(Json(json!({ "ok": true })))
}

async fn cancel(State(app): State<App>) -> Json<Value> {
    app.rep.cancel();
    Json(json!({ "ok": true }))
}

async fn events(
    State(app): State<App>,
) -> Sse<impl Stream<Item = std::result::Result<SseEvent, Infallible>>> {
    let st = BroadcastStream::new(app.rep.subscribe()).filter_map(|e| {
        let e = e.ok()?;
        Some(Ok(SseEvent::default().data(serde_json::to_string(&e).ok()?)))
    });
    Sse::new(st).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct ExportQ {
    #[serde(default)]
    format: String,
    network: Option<String>,
    /// 指定某次历史运行的开始时间；不传用最新一次。
    run: Option<u64>,
    /// all=1 导出全部决赛行，否则只导出最终列表。
    #[serde(default)]
    all: u8,
}

async fn export(State(app): State<App>, Query(q): Query<ExportQ>) -> Api<Response> {
    let cfg = app.dir.load_config()?;
    let (res, _) = pick_result(&app, q.network.as_deref(), q.run)?;
    let res = res.context("还没有结果")?;
    let rows = if q.all == 1 {
        res.rows.clone()
    } else {
        select(&res.rows, &cfg)
    };
    let (body, mime, ext) = match q.format.as_str() {
        "csv" => (
            format!("\u{feff}{}", format_csv(&rows)),
            "text/csv; charset=utf-8",
            "csv",
        ),
        _ => (
            format!("{}\n", format_list(&rows, cfg.label_metrics)),
            "text/plain; charset=utf-8",
            "txt",
        ),
    };
    Ok((
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"cfpick.{ext}\""),
            ),
        ],
        body,
    )
        .into_response())
}
