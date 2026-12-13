use anyhow::{bail, Context, Result};
use cfpick::config::{Config, DataDir};
use cfpick::engine::{self, Mode, RunOpts};
use cfpick::model::{Event, Reporter, RunResult};
use cfpick::output::{format_csv, format_list, select};
use cfpick::store::list_networks;
use clap::{Args, Parser, Subcommand};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "cfpick",
    version = cfpick::update::VERSION,
    about = "在本机测试 Cloudflare IP 和域名，输出「地址:端口#标注」格式的优选列表"
)]
struct Cli {
    /// 数据目录（配置、来源、历史），默认 ~/.cfpick
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// 测试并输出优选列表（有历史就日常复测，没有就全量扫）
    Run(RunArgs),
    /// 启动本地网页界面（不带子命令时默认执行这个）
    Serve {
        /// 监听地址，默认取配置里的 listen（127.0.0.1:8787）
        #[arg(long)]
        listen: Option<String>,
        /// 不自动打开浏览器
        #[arg(long)]
        no_open: bool,
    },
    /// 查看来源清单
    Sources {
        /// 恢复为内置来源清单
        #[arg(long)]
        reset: bool,
    },
    /// 查看或修改参数：`config` 显示全部，`config set total 30`
    Config {
        #[command(subcommand)]
        op: Option<ConfigOp>,
    },
    /// 用上一次的结果重新导出列表（不重新测试）
    Export(ExportArgs),
    /// 查看各网络的历史
    History,
    /// 更新到最新版本：下载最新的可执行文件并替换自身（数据目录不动）
    Update {
        /// 只检查有没有新版本，不下载
        #[arg(long)]
        check: bool,
        /// 版本相同也重新下载安装
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum ConfigOp {
    /// 修改一项：值按 TOML 写，如 `set domain a.example.com`、`set ports "[443,2053]"`
    Set {
        key: String,
        #[arg(allow_negative_numbers = true)]
        value: String,
    },
    /// 显示配置文件路径
    Path,
}

#[derive(Args, Default)]
struct ExportArgs {
    /// 输出总条数
    #[arg(long)]
    total: Option<usize>,
    /// 每个地区最多保留几个 IP（-1 不限）
    #[arg(long, allow_negative_numbers = true, value_parser = clap::value_parser!(i32).range(-1..))]
    per_region: Option<i32>,
    /// 优选域名名额（-1 不限）
    #[arg(long, allow_negative_numbers = true, value_parser = clap::value_parser!(i32).range(-1..))]
    domains: Option<i32>,
    /// 输出格式：txt / csv / json
    #[arg(long, default_value = "txt")]
    format: String,
    /// 写到文件，不指定就打印到屏幕
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// 指定网络名：export 时选哪个网络的结果（默认最近一次）；run 时不自动识别、历史记在这个名字下
    #[arg(long)]
    network: Option<String>,
}

#[derive(Args)]
struct RunArgs {
    /// 强制全量扫描
    #[arg(long, conflicts_with = "quick")]
    full: bool,
    /// 强制日常复测
    #[arg(long)]
    quick: bool,
    /// 自定义验证域名（会保存到配置）
    #[arg(long)]
    domain: Option<String>,
    /// 端口，逗号分隔，如 443,2053
    #[arg(long, value_delimiter = ',')]
    ports: Option<Vec<u16>>,
    /// 指定地区，逗号分隔，如 HK,JP,SJC
    #[arg(long, value_delimiter = ',')]
    regions: Option<Vec<String>>,
    /// 打开 IPv6
    #[arg(long)]
    ipv6: bool,
    /// 不要反代 IP
    #[arg(long)]
    no_proxy: bool,
    /// 并发数
    #[arg(long)]
    concurrency: Option<usize>,
    /// 延迟上限（毫秒）
    #[arg(long)]
    max_latency: Option<f64>,
    /// 测速数量
    #[arg(long)]
    speed_count: Option<usize>,
    /// 延迟下限（毫秒），低于它的当作假延迟丢弃
    #[arg(long)]
    min_latency: Option<f64>,
    /// 好段深挖：把延迟最低的 N 个 /24 段整段扫一遍
    #[arg(long)]
    dig: Option<usize>,
    /// 强制直连：探测连接绑定到这个本机 IP 或网卡名（网卡名仅 Linux）
    #[arg(long)]
    bind: Option<String>,
    /// 忽略来源缓存，全部重新抓取
    #[arg(long)]
    refresh: bool,
    /// 全量扫时连已知不可用的段也重扫
    #[arg(long)]
    rescan_all: bool,
    #[command(flatten)]
    out: ExportArgs,
}

#[tokio::main]
async fn main() {
    if let Err(e) = real_main().await {
        eprintln!("错误：{e:#}");
        std::process::exit(1);
    }
}

async fn real_main() -> Result<()> {
    let cli = Cli::parse();
    cfpick::update::cleanup_old();
    let dir = DataDir::resolve(cli.data_dir)?;
    // 升级整理（补新来源、写默认文件）。整理失败不拦着：配置或来源文件写坏了，
    // 用到它们的命令会给出同样的错误；`sources`、`history` 这些命令照常能用
    if let Err(e) = dir.migrate() {
        eprintln!("整理数据目录失败：{e:#}");
    }
    match cli.cmd.unwrap_or(Cmd::Serve {
        listen: None,
        no_open: false,
    }) {
        Cmd::Serve { listen, no_open } => cfpick::web::serve(dir, listen, !no_open).await,
        Cmd::Run(a) => run(dir, a).await,
        Cmd::Sources { reset } => {
            let list = if reset {
                dir.reset_sources()?
            } else {
                dir.load_sources()?
            };
            println!(
                "来源清单：{}（可直接编辑，或在网页界面里管理）\n",
                dir.sources_path().display()
            );
            for s in &list {
                let what = if s.url.is_empty() {
                    format!("{} 项内置", s.items.len())
                } else {
                    s.url.clone()
                };
                println!(
                    "{} [{}] {}{}  {}",
                    if s.enabled { "✓" } else { "✗" },
                    s.category.zh(),
                    s.name,
                    if s.ipv6 { "（IPv6）" } else { "" },
                    what
                );
            }
            println!(
                "\n共 {} 个，启用 {} 个",
                list.len(),
                list.iter().filter(|s| s.enabled).count()
            );
            Ok(())
        }
        Cmd::Config { op } => match op {
            None => {
                print!("{}", toml::to_string_pretty(&dir.load_config()?)?);
                Ok(())
            }
            Some(ConfigOp::Path) => {
                println!("{}", dir.config_path().display());
                Ok(())
            }
            Some(ConfigOp::Set { key, value }) => {
                let cfg = dir.load_config()?;
                let mut t = toml::Value::try_from(&cfg)?;
                let tbl = t.as_table_mut().unwrap();
                let old = tbl
                    .get(&key)
                    .with_context(|| format!("没有这个参数：{key}"))?
                    .clone();
                let new = match format!("v = {value}").parse::<toml::Table>() {
                    Ok(mut x)
                        if x["v"].same_type(&old) || (old.is_float() && x["v"].is_integer()) =>
                    {
                        let v = x.remove("v").unwrap();
                        if old.is_float() {
                            toml::Value::Float(
                                v.as_integer().map(|i| i as f64).or(v.as_float()).unwrap(),
                            )
                        } else {
                            v
                        }
                    }
                    _ if old.is_str() => toml::Value::String(value.clone()),
                    _ if old.is_array() => toml::Value::Array(
                        value
                            .split(',')
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty())
                            .map(|s| {
                                s.parse::<i64>()
                                    .map(toml::Value::Integer)
                                    .unwrap_or_else(|_| toml::Value::String(s.into()))
                            })
                            .collect(),
                    ),
                    _ => bail!("{key} 的值格式不对：{value}"),
                };
                tbl.insert(key.clone(), new);
                let mut cfg: Config = t
                    .try_into()
                    .with_context(|| format!("{key} 的值格式不对：{value}"))?;
                cfg.sanitize();
                dir.save_config(&cfg)?;
                println!("已保存");
                Ok(())
            }
        },
        Cmd::Export(a) => {
            let cfg = dir.load_config()?;
            let nets = list_networks(&dir);
            let st = match &a.network {
                Some(n) => nets
                    .iter()
                    .find(|s| &s.network.id == n || &s.network.name == n),
                None => nets.first(),
            };
            let res = st
                .and_then(|s| s.last.as_ref())
                .context("还没有结果，先执行 cfpick run")?;
            emit(res, &cfg, &a)
        }
        Cmd::Update { check, force } => {
            let cfg = dir.load_config()?;
            let c = cfpick::update::check(&cfg).await?;
            println!("当前版本：{}\n最新版本：{}", c.current, c.latest);
            if check {
                println!(
                    "{}",
                    if !c.available {
                        "已经是最新版本"
                    } else if c.supported {
                        "有新版本，执行 cfpick update 更新"
                    } else {
                        "有新版本，但只发布 Windows x64 的预编译版本，这个平台请用 git pull && cargo build --release 更新"
                    }
                );
                return Ok(());
            }
            if !c.available && !force {
                println!("已经是最新版本");
                return Ok(());
            }
            if c.supported {
                println!("正在下载…");
            }
            let v = cfpick::update::apply(&cfg, force).await?;
            println!("已更新到 {v}。如果 cfpick 正在运行，重启后生效。");
            Ok(())
        }
        Cmd::History => {
            for s in list_networks(&dir) {
                let (n, when, mode) = s
                    .last
                    .as_ref()
                    .map(|l| {
                        (
                            l.rows.iter().filter(|r| r.stable).count(),
                            l.started,
                            l.mode,
                        )
                    })
                    .unwrap_or_default();
                let ago = cfpick::config::now().saturating_sub(when) / 60;
                println!(
                    "{}（{}）  上次：{} 分钟前，{}，达标 {} 个；已知段 {} 个，优胜者 {} 个",
                    s.network.name,
                    s.network.id,
                    ago,
                    mode.zh(),
                    n,
                    s.segs.len(),
                    s.good.len()
                );
            }
            Ok(())
        }
    }
}

/// 命令行给了值就覆盖配置里的同名参数。
macro_rules! or_keep {
    ($cfg:expr, $field:ident = $arg:expr) => {
        if let Some(v) = $arg {
            $cfg.$field = v;
        }
    };
}

async fn run(dir: DataDir, a: RunArgs) -> Result<()> {
    let mut cfg = dir.load_config()?;
    if let Some(d) = &a.domain {
        cfg.domain = d.clone();
        cfg.sanitize();
        dir.save_config(&cfg)?;
    }
    or_keep!(cfg, ports = a.ports);
    or_keep!(cfg, regions = a.regions);
    if a.ipv6 {
        cfg.ipv6 = true;
    }
    if a.no_proxy {
        cfg.proxy = false;
    }
    or_keep!(cfg, concurrency = a.concurrency);
    or_keep!(cfg, max_latency_ms = a.max_latency);
    or_keep!(cfg, speed_count = a.speed_count);
    or_keep!(cfg, min_latency_ms = a.min_latency);
    or_keep!(cfg, dig_segs = a.dig);
    or_keep!(cfg, bind = a.bind);
    // 输出配额也决定决赛名单大小，要在测试前生效
    or_keep!(cfg, total = a.out.total);
    or_keep!(cfg, per_region = a.out.per_region);
    or_keep!(cfg, domain_count = a.out.domains);
    cfg.sanitize();
    let sources = dir.load_sources()?;
    let opts = RunOpts {
        mode: if a.full {
            Mode::Full
        } else if a.quick {
            Mode::Quick
        } else {
            Mode::Auto
        },
        refresh_sources: a.refresh,
        rescan_all: a.rescan_all,
        network: a.out.network.clone(),
    };
    let rep = Reporter::new();
    let mut rx = rep.subscribe();
    let tty = std::io::stderr().is_terminal();
    let printer = tokio::spawn(async move {
        let mut open_line = false;
        loop {
            match rx.recv().await {
                Ok(Event::Log { level, msg }) => {
                    if open_line {
                        eprintln!();
                        open_line = false;
                    }
                    eprintln!("{}{msg}", if level == "warn" { "⚠ " } else { "" });
                }
                Ok(Event::Stage {
                    name,
                    done,
                    total,
                    passed,
                    finished,
                    ..
                }) => {
                    if total == 0 {
                        continue;
                    }
                    if tty {
                        eprint!("\r\x1b[K{name}：{done}/{total}，通过 {passed}");
                        let _ = std::io::stderr().flush();
                        open_line = !finished;
                        if finished {
                            eprintln!();
                        }
                    } else if finished {
                        eprintln!("{name}：{done}/{total}，通过 {passed}");
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    });
    let rep2 = rep.clone();
    let sig = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            rep2.cancel();
        }
    });
    let res = engine::run(&dir, &cfg, &sources, &opts, &rep).await;
    sig.abort();
    let _ = sig.await;
    drop(rep);
    let _ = printer.await;
    let res = res?;
    emit(&res, &cfg, &a.out)
}

fn emit(res: &RunResult, cfg: &Config, a: &ExportArgs) -> Result<()> {
    let mut cfg = cfg.clone();
    cfg.total = a.total.unwrap_or(cfg.total);
    cfg.per_region = a.per_region.unwrap_or(cfg.per_region);
    cfg.domain_count = a.domains.unwrap_or(cfg.domain_count);
    let rows = select(&res.rows, &cfg);
    let text = match a.format.as_str() {
        "txt" => format_list(&rows, cfg.label_metrics),
        "csv" => format_csv(&rows),
        "json" => serde_json::to_string_pretty(&rows)?,
        f => bail!("不支持的格式：{f}（可用 txt / csv / json）"),
    };
    match &a.output {
        Some(p) => {
            std::fs::write(p, format!("{}\n", text.trim_end()))?;
            eprintln!("已写入 {}（{} 条）", p.display(), rows.len());
        }
        None => {
            if a.format == "txt" {
                eprintln!("\n── 优选列表（{} 条）──", rows.len());
            }
            println!("{}", text.trim_end());
        }
    }
    Ok(())
}
