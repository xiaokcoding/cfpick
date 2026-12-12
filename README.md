# cfpick

在本机实测当前网络下最好的 Cloudflare 优选 IP 和优选域名，生成 [edgetunnel](https://github.com/cmliu/edgetunnel) 可直接粘贴的列表：

```
104.18.x.x:443#HK
mfa.gov.ua:443#乌克兰外交部
23.27.x.x:443#JP-反代
```

单个可执行文件，带命令行和本地网页界面。不会写入 edgetunnel 后台，也不保存后台地址和密码。

## 使用

到 [Releases](https://github.com/xiaokcoding/cfpick/releases/latest) 下载 Windows x64 版；其他系统自己编译：`cargo build --release`。

```bash
cfpick                                  # 打开网页界面 http://127.0.0.1:8787
cfpick run --domain 你的edgetunnel域名   # 测试并打印列表（域名会记住）
cfpick run                              # 再次运行自动走日常复测
cfpick run --full                       # 强制全量扫描
cfpick run -o best.txt --total 30       # 写到文件，输出 30 条
cfpick run --regions SJC,HKG            # 只在这些机房里挑
cfpick export --format csv              # 用上次结果重新导出，不重测
cfpick config set total 30              # 改参数；cfpick config 查看全部
cfpick sources                          # 查看来源清单
cfpick update                           # 更新到最新版本
```

- **一定要填你自己的 edgetunnel 域名**，不填时用 `speed.cloudflare.com` 兜底验证，结果可能对你的域名不可用。
- 请关掉代理（或用 `--bind` 强制直连）再运行，否则测到的是代理出口的效果。
- 更多选项见 `cfpick run --help`。

## 流程

1. **候选**：Cloudflare 官方 IP 段抽样、第三方优选 IP、反代 IP、优选域名、手动导入，可选 IPv6。
2. **筛选**：TCP 延迟 → 对你的域名做 TLS + HTTP 验证并识别机房 → 多轮复测 → WebSocket 握手。
3. **测速与排序**：下载测速，按速度、延迟、连接失败率、抖动、HTTP 响应头耗时加权评分。
4. **输出**：默认 100 条，其中优选域名 20 个、反代 IP 最多 10 个；标注后带实测延迟和速度（`label_metrics`，如 `#HK 45ms 12.3MB/s`）。达标的不够数时会自动从可用地址里继续补测。

历史按网络（出口 ASN）分开保存。再次运行只复测上次的优胜者、来源里的新候选和一小部分官方段，所以很快。

## 配置

数据目录默认 `~/.cfpick`，都可以在网页界面里改：

- `sources.toml`：来源清单，内置清单见 `assets/sources.default.toml`。升级后新增的内置来源会自动补进来，你改过的不动。
- `config.toml`：参数，也可用 `cfpick config set 名称 值`。

常用参数：

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `domain` | 空 | 你的 edgetunnel 自定义域名 |
| `ports` | 443 | 测试端口，第一个是主端口 |
| `total` / `domain_count` / `proxy_count` | 100 / 20 / 10 | 输出总条数 / 域名名额 / 反代 IP 上限 |
| `per_region` / `per_seg` | 0 / 2 | 每个地区、每个 /24 段最多几条，0 不限 |
| `regions` | 空 | 指定地区：国家代码（HK）或机房代码（HKG） |
| `max_latency_ms` / `max_loss` | 500 / 0.25 | 延迟上限 / 连接失败率上限 |
| `min_speed_mbps` | 0 | 速度下限（MB/s），0 不限 |
| `speed_count` / `speed_secs` | 100 / 4 | 测速数量 / 单个测速时长（秒） |
| `ipv6` / `proxy` | 关 / 开 | IPv6 开关 / 反代 IP 开关 |
| `manual` | 空 | 手动导入的 IP / CIDR / 域名 |
| `fetch_proxy` | 空 | 抓取来源用的代理 |
| `listen` | 127.0.0.1:8787 | 网页界面监听地址 |

其余参数见 `cfpick config`。
