# cfpick

在本机一键测出当前网络下最好的 Cloudflare 优选 IP 和优选域名，生成 [edgetunnel](https://github.com/cmliu/edgetunnel) 可直接粘贴的优选列表：

```
104.18.x.x:443#HK
mfa.gov.ua:443#乌克兰官方
23.27.x.x:443#JP-反代
```

单个可执行文件：核心引擎 + 命令行 + 本地网页界面。不会自动写入 edgetunnel 后台，也不保存后台地址和密码。

## 使用

```bash
cargo build --release          # 产物：target/release/cfpick

cfpick                         # 打开本地网页界面 http://127.0.0.1:8787
cfpick run --domain 你的edgetunnel域名   # 命令行：测试并打印列表（域名会记住）
cfpick run                     # 再次运行：自动走日常复测，十几秒
cfpick run --full              # 强制全量扫描
cfpick run -o best.txt --total 30 --per-region 3
cfpick run --regions SJC,HKG   # 只在这些机房里挑
cfpick run --full --dig 10     # 把延迟最低的 10 个 /24 段整段扫一遍
cfpick run --bind 192.168.1.5  # 强制直连：探测从这个本机 IP（Linux 也可填网卡名）发出
cfpick export --format csv     # 用上次结果重新导出，不重测
cfpick config                  # 查看参数；cfpick config set total 30
cfpick sources                 # 查看来源清单
cfpick history                 # 各网络的历史
```

**一定要填你自己的 edgetunnel 自定义域名。** 不填时用 `speed.cloudflare.com` 兜底验证，有些 IP 对它可用、对你的域名不可用。

请在不开代理（或让本工具直连）的情况下运行。检测到 TUN、全局代理、fake-ip 时会提示结果可能失真。

## 测什么

1. **候选**：Cloudflare 官方 IP 段（在线拉取、离线兜底，每个 /24 抽一个，约 6000 个）、约 20 个第三方优选来源、优选域名（解析后参测）、反代 IP 来源、手动导入的 IP / CIDR / 域名、可选 IPv6。
2. **连通与延迟**：TCP 握手。
3. **可用性与机房**：对你的域名做 TLS（校验证书）+ HTTP，读 `/cdn-cgi/trace` 得到机房。TCP 通但不可用的段在这里被筛掉。反代 IP 要连续通过两次。
4. **决赛复测**：多轮延迟 / 丢包，每一轮都达标才算稳定；填了域名时再做一次 WebSocket 握手验证。
5. **测速**：只对前 N 名下载测速。主测速地址被限流或不可用时自动改用备用地址。
6. **排序**：速度、延迟、丢包、抖动、首字节延迟按权重综合评分（权重可调），连续多次达标的加分。

输出默认取综合评分最高的 50 条（其中最多 10 个域名、5 个反代 IP），不按地区分配；想按地区均摊可设置「每个地区最多几条」。

端口：80/8080/8880/2052/2082/2086/2095 按非加密端口测，其余按 TLS。来源里写了端口的反代 IP（如 `1.2.3.4:8443`）用它自己的端口测试和输出。

## 重复运行为什么快

- 历史按网络（出口 ASN）分开保存，换网络自动识别。
- 日常复测只测：上次的优胜者、来源里新出现的候选、官方段的 1/20（轮流补扫，20 次扫完一遍）。
- 不可用的段记下来，默认 7 天后才复查。
- 验证域名变了，该网络的历史自动作废重扫。
- 指定了地区时，已知落在这些机房的段每次都重测。

## 来源与参数

- 来源清单在 `~/.cfpick/sources.toml`，可在网页界面增删改、启停，也可直接编辑；内置清单见 `assets/sources.default.toml`。单个来源失败不影响整体，会用它上次成功的结果。
- 参数在 `~/.cfpick/config.toml`：端口、并发、延迟上下限、丢包上限、速度下限、指定地区、测速数量、主 / 备用测速地址、评分权重、好段深挖、强制直连、输出总条数、每地区 / 每段上限、域名个数、IPv6 开关、反代开关、标注样式等。
- 改输出条数这类参数不需要重测，列表立即按新参数重新生成。

## 不做的事

不自动写入 edgetunnel、不做定时运行、不处理 PROXYIP。

## 代码结构

| 文件 | 作用 |
| --- | --- |
| `src/engine.rs` | 流程编排：候选 → 探测 → 复测 → 测速 → 评分 → 存档 |
| `src/probe.rs` | TCP / TLS / trace / WebSocket / 测速 |
| `src/sources.rs` | 来源抓取、解析、缓存 |
| `src/store.rs` | 各网络的历史 |
| `src/netinfo.rs` | 网络识别、代理检测 |
| `src/output.rs` | 选取与格式化 |
| `src/main.rs` / `src/web.rs` | 命令行 / 网页界面，都只调用引擎 |
