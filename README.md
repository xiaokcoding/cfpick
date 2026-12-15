# cfpick

在本机测试 Cloudflare IP 和域名，按当前网络下的表现生成优选列表。

```
104.18.x.x:443#HK
mfa.gov.ua:443#乌克兰外交部
23.27.x.x:443#JP-反代
```

单个可执行文件，带命令行和本地网页界面。结果保存在本机，可复制或导出。

## 使用

到 [Releases](https://github.com/xiaokcoding/cfpick/releases/latest) 下载 Windows x64 版；其他系统自己编译：`cargo build --release`。

```bash
cfpick                                  # 打开网页界面 http://127.0.0.1:8787
cfpick run --domain 你的验证域名         # 测试并打印列表（域名会记住）
cfpick run                              # 再次运行自动走日常复测
cfpick run --full                       # 强制全量扫描
cfpick run -o best.txt --total 30       # 写到文件，输出 30 条
cfpick run --regions SJC,HKG            # 只在这些机房里挑
cfpick export --format csv              # 用上次结果重新导出，不重测
cfpick config set total 30              # 改参数；cfpick config 查看全部
cfpick sources                          # 查看来源清单
cfpick update                           # 更新到最新版本
```

- **建议填写自己的验证域名**。留空时使用 `speed.cloudflare.com` 验证，结果可能不适用于你的域名。
- 请关掉代理（或用 `--bind` 强制直连）再运行，否则测到的是代理出口的效果。
- 更多选项见 `cfpick run --help`。

## 检查更新

网页的「检查更新」和命令行 `cfpick update --check` 优先查询 GitHub API。连接失败时，同时查询官方发布文件和三个备用镜像，优先采用官方版本号。只有镜像可用时，取有效响应里的最高版本号。

下载时先访问 GitHub Releases，失败或 SHA-256 不匹配时依次尝试 `gh-proxy.com`、`ghfast.top` 和 `ghfile.geekertao.top`。内置镜像提供的程序必须通过 GitHub API 或官方发布页提供的 SHA-256 校验。无法取得官方校验值时，程序会停止安装，可设置抓取代理 `fetch_proxy` 后重试。

设置 `CFPICK_UPDATE_URL` 后只使用指定的更新目录。该目录需提供 `version.txt`、`SHA256SUMS` 和对应平台的可执行文件，请仅指定自己信任的来源。

## 流程

1. **候选**：Cloudflare 官方 IP 段抽样、第三方优选 IP、反代 IP、优选域名、手动导入，可选 IPv6。
2. **筛选**：TCP 延迟 → 对你的域名做 TLS + HTTP 验证并识别机房 → 多轮复测 → WebSocket 握手。
3. **测速与排序**：先按最近一次实测速度筛选，再按速度、延迟、连接失败率、抖动、HTTP 响应头耗时加权评分。日常模式优先复用 24 小时内同一测速来源的达标记录，全量模式重新测试首批候选。两种模式都会按剩余名额补测，候选不足时允许少于目标条数。
4. **输出**默认按综合评分取前 100 条达标结果，标注后带实测延迟和速度（`label_metrics`，如 `#HK 45ms 12.3MB/s`）。达标的不够数时会自动从可用地址里继续补测。

历史按网络（出口 ASN）分开保存。再次运行只复测上次的优胜者、来源里的新候选和一小部分官方段，所以很快。每个网络会保留最近 30 次完整结果和走势概况，可在「历史记录」里查看旧结果或导出。

## 配置

数据目录默认 `~/.cfpick`，都可以在网页界面里改：

- `sources.toml`：来源清单，内置清单见 `assets/sources.default.toml`。升级后新增的内置来源会自动补进来，你改过的不动。
- `config.toml`：参数，也可用 `cfpick config set 名称 值`。

常用参数：

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `domain` | 空 | 你的验证域名 |
| `ports` | [Cloudflare 默认代理的 13 个端口](https://developers.cloudflare.com/fundamentals/reference/network-ports/) | 首个端口 443 用于初筛。决赛比较 6 个 HTTPS 和 7 个未加密的 HTTP 端口，结果可能选中 HTTP 端口 |
| `all_ports` | 开 | 配置多个端口时，决赛阶段比较所填端口并取最优。来源已指定端口的地址保持不变 |
| `total` | 100 | 输出总条数 |
| `domain_count` / `proxy_count` | -1 / -1 | 域名、反代 IP 的名额。-1 不限，0 不选该类，正整数优先保留指定数量 |
| `per_region` / `per_seg` | -1 / -1 | 每个地区、每个 /24 段的 IP 上限。-1 不限，0 不选 IP，域名不受影响 |
| `regions` | 空 | 指定地区：国家代码（HK）或机房代码（HKG） |
| `max_latency_ms` / `max_loss` | 500 / 0.25 | 延迟上限 / 连接失败率上限 |
| `min_speed_mbps` | 5 | 速度下限（MB/s），设为 0 仍要求实测速度大于 0。与 `speed_count` 同时为 0 时关闭测速 |
| `speed_count` / `speed_secs` | 100 / 4 | 全量首批测速 IP 数量 / 单个测速时长（秒） |
| `ipv6` / `proxy` | 关 / 开 | IPv6 开关 / 反代 IP 开关 |
| `manual` | 空 | 手动导入的 IP / CIDR / 域名 |
| `fetch_proxy` | 空 | 抓取来源用的代理 |
| `listen` | 127.0.0.1:8787 | 网页界面监听地址 |

指定名额仍受输出总条数和达标数量限制，反代 IP 还受地区、网段上限限制。名额冲突时按评分优先，剩余位置按评分补齐。其余参数见 `cfpick config`。

## 开发

网页界面源码在 `web/`，使用 Svelte 5 + TypeScript + Vite，构建产物固定为 `assets/index.html`、`assets/app.js`、`assets/style.css`，由 Rust 编译时内嵌进单个可执行文件。

```bash
npm --prefix web ci
npm --prefix web run check   # 类型检查
npm --prefix web run build   # 重新生成 assets/ 下的前端产物
cargo build --release
```

开发界面时先运行 `cargo run -- serve --no-open`，再在另一个终端运行 `npm --prefix web run dev`；Vite 会把 `/api` 与 `/map.json` 代理到 `127.0.0.1:8787`。
