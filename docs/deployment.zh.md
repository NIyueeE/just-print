# 部署指南

> [English](deployment.md) | 简体中文

## 镜像

镜像从 GitHub Container Registry 拉取：

- `ghcr.io/niyueee/just-print:latest`
- 发布 tag（`v*`）后同时提供 `ghcr.io/niyueee/just-print:vX.Y.Z`

## Docker / Podman 直接运行

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"

docker run -d --name just-print -p 127.0.0.1:8080:8080 --stop-timeout 45 \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

这些示例只把端口发布到回环地址。对外提供服务前，请在前端加 TLS 反向代理
（见 [TLS 与访问控制](#tls-与访问控制)）。若要在可信局域网内直连而不使用代理，
请显式绑定 `0.0.0.0:8080` 并用防火墙限制来源；明文 HTTP 不得跨越不可信网络。

使用 USB 打印机时，需要将 USB 设备目录映射进容器：

```bash
docker run -d --name just-print -p 127.0.0.1:8080:8080 \
  --device /dev/bus/usb:/dev/bus/usb \
  --device /dev/usb:/dev/usb \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

## Compose

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"
docker compose -f examples/compose.yaml up -d
podman-compose -f examples/compose.yaml up -d
```

## Podman Quadlet

按 [examples/just-print.container](../examples/just-print.container) 顶部注释部署：

```bash
sudo mkdir -p /etc/containers/systemd /etc/just-print
sudo cp examples/just-print.env.example /etc/just-print/just-print.env
sudo chmod 600 /etc/just-print/just-print.env
sudoedit /etc/just-print/just-print.env   # 必须设置 JUST_PRINT_TOKEN
sudo cp examples/just-print.container /etc/containers/systemd/
sudo systemctl daemon-reload
sudo systemctl enable --now just-print.service
```

## 环境变量

只有 `JUST_PRINT_TOKEN` 是必填项（不设置则 fail-closed 拒绝启动）；其余变量都有
默认值，**通常无需显式设置**。例如 `JUST_PRINT_ADDR`、`JUST_PRINT_WEB_DIR`、
`JUST_PRINT_CUPS_URI` 已由镜像设为下表默认值，`JUST_PRINT_AUTO_USB=1`、
`JUST_PRINT_CUPS_PDF=0`、`JUST_PRINT_DISCOVER_IPP=0` 由入口脚本默认——把它们写进
unit / compose 只是冗余。

> 令牌请放进 `EnvironmentFile`（600 权限），不要写 `Environment=JUST_PRINT_TOKEN=...`：
> 后者会出现在 `systemctl show` / `podman inspect` 中，而且 systemd 对 `Environment=`
> 会做 **% 说明符展开**（`%%` 变成 `%`，含 `%` 的令牌会被静默改写）；`EnvironmentFile`
> 按字面读取，不做说明符展开。生成令牌用 `openssl rand -hex 32`。

所有令牌（主令牌、轮换令牌、只读令牌）都至少需要 32 个可见 ASCII 字符，且不能
包含内部空白；首尾空白会被去除。三个值必须互不相同；主令牌缺失或任意已配置令牌
校验失败时服务拒绝启动。轮换客户端期间可用 `JUST_PRINT_PREVIOUS_TOKEN` 保留旧
令牌；只需读取 `/api`（例如 Prometheus 抓取 `/api/metrics`）的监控客户端可用
`JUST_PRINT_READ_TOKEN`，它只允许 `GET`/`HEAD`。

最小可用配置（Quadlet）示例：

```ini
[Container]
Image=ghcr.io/niyueee/just-print:latest
PublishPort=127.0.0.1:8080:8080
EnvironmentFile=/etc/just-print/just-print.env   # 只放 JUST_PRINT_TOKEN
Tmpfs=/tmp
```

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `JUST_PRINT_TOKEN` | 无 | 必填的完整权限令牌；至少 32 个可见 ASCII 字符（不能含内部空白），建议 32 字节以上随机值；未配置或不合法时拒绝启动（fail-closed） |
| `JUST_PRINT_PREVIOUS_TOKEN` | 空 | 可选的轮换期完整权限令牌；强度和字符规则相同，必须与主令牌不同 |
| `JUST_PRINT_READ_TOKEN` | 空 | 可选的只读令牌：只允许 `/api` 下的 `GET`/`HEAD`（不能访问 `/mcp`）；强度和字符规则相同，必须与其它令牌不同 |
| `JUST_PRINT_ADDR` | `0.0.0.0:8080` | 后端监听地址；对外发布端口请绑定回环，并由云负载均衡 / Ingress / 反向代理终结 TLS |
| `JUST_PRINT_WEB_DIR` | `/usr/share/just-print/web` | 前端静态文件目录（镜像内已内置） |
| `JUST_PRINT_CUPS_URI` | `http://127.0.0.1:631` | CUPS 地址；`https://` 会使用 IPPS |
| `JUST_PRINT_CUPS_PDF` | `0` | 设为 `1` 时入口脚本添加 `CUPS-PDF` 调试打印机 |
| `JUST_PRINT_DISCOVER_IPP` | `0` | 设为 `1` 时启动 mDNS/Avahi 并用 `ippfind` 自动添加 IPP Everywhere 打印机 |
| `JUST_PRINT_AUTO_USB` | `1` | 启动时自动枚举 USB 打印机并创建 CUPS 队列 |
| `JUST_PRINT_USB_PPD` | 空 | 自动添加 USB 打印机时固定的 PPD；留空按型号匹配（镜像内置 HPLIP PCL 驱动） |
| `JUST_PRINT_USB_OPTIONS` | 空 | USB 队列的额外 PPD 选项（逗号或空格分隔的 `key=value`），用于声明硬件事实，如双面器 `Option1=True` |
| `JUST_PRINT_PUBLIC_BASE_URL` | 空 | MCP 生成上传地址使用的对外 origin（如 `https://print.example.com`）。反代/HTTPS 部署必须配置；只允许无路径、无查询串的 `http(s)://host[:port]` |
| `JUST_PRINT_MAX_UPLOAD_BYTES` | `67108864` | 单文件上传上限（字节，默认 64 MiB） |
| `JUST_PRINT_MAX_TEMP_BYTES` | `1073741824` | 已转换文件占用临时目录的总字节上限（默认 1 GiB）；达到上限后新上传返回可重试的 503 |
| `JUST_PRINT_UPLOAD_SLOTS` | `4` | 并发上传上限 |
| `JUST_PRINT_CONVERSION_SLOTS` | `2` | 并发 LibreOffice 转换上限 |
| `JUST_PRINT_CONVERSION_TIMEOUT_SECS` | `120` | 单次转换超时（秒） |
| `JUST_PRINT_TEMP_TTL_SECS` | `1800` | 无引用临时文件保留时长（秒） |
| `JUST_PRINT_CLEANUP_INTERVAL_SECS` | `60` | 后台清理周期（秒） |
| `JUST_PRINT_IPP_TIMEOUT_SECS` | `15` | 单次 IPP 请求超时（秒） |
| `JUST_PRINT_PRINTER_CACHE_SECS` | `10` | 打印机快照缓存时长（秒） |
| `JUST_PRINT_JOB_CACHE_SECS` | `2` | 任务状态缓存时长（秒） |
| `JUST_PRINT_IDEMPOTENCY_TTL_SECS` | `600` | 幂等键保留时长（秒） |
| `JUST_PRINT_IDEMPOTENCY_WAIT_SECS` | `15` | 同键重试等待在途请求完成的最长时间（秒）；超时才回 `409` + `Retry-After` |
| `JUST_PRINT_REQUEST_TIMEOUT_SECS` | `300` | 单个 HTTP 请求处理超时（秒） |
| `JUST_PRINT_SHUTDOWN_TIMEOUT_SECS` | `30` | 停机收尾总预算（秒）：在途 HTTP 连接最多占用一半，其余用于等待已受理的打印提交完成对账 |
| `JUST_PRINT_READY_TIMEOUT_SECS` | `3` | `/readyz` 查询 CUPS 的超时（秒）；应短于容器健康检查的 5 秒超时 |
| `RUST_LOG` | `info` | tracing 日志过滤（如 `just_print=debug`） |

除 `JUST_PRINT_TOKEN` 外，上表所有变量都可以省略；`examples/` 下的 Compose /
Quadlet / env 示例只保留必填项，可选项均以注释列出。

以下组合约束会在启动时校验，不满足则拒绝启动：

- `JUST_PRINT_IDEMPOTENCY_TTL_SECS` 至少为 `3 × JUST_PRINT_IPP_TIMEOUT_SECS`，
  保证一次提交及其失败对账期间幂等键不会提前过期。
- `JUST_PRINT_TEMP_TTL_SECS` 必须大于 `JUST_PRINT_CONVERSION_TIMEOUT_SECS`，
  避免兜底清理删除仍在转换中的中间文件。
- `JUST_PRINT_MAX_TEMP_BYTES` 不能小于 `JUST_PRINT_MAX_UPLOAD_BYTES`。
- `JUST_PRINT_PREVIOUS_TOKEN` 与 `JUST_PRINT_READ_TOKEN` 同样需要满足最小长度与
  可见 ASCII 规则，并且必须与主令牌及彼此互不相同。

编排器/容器运行时的停止宽限期应大于 `JUST_PRINT_SHUTDOWN_TIMEOUT_SECS`（默认
30 秒）。Docker 使用 `--stop-timeout 45`；Compose 示例设置
`stop_grace_period: 45s`；Quadlet 示例设置 `TimeoutStopSec=45`。否则运行时会在
HTTP 连接关闭或打印提交完成对账前发送 SIGKILL。

## 打印机配置

CUPS 在容器启动时由入口脚本拉起，打印机可以通过以下任一方式配置：

- 自动发现：使用 `ippfind` 发现局域网内的 IPP Everywhere 打印机，并以
  `lpadmin -m everywhere` 添加（需 `JUST_PRINT_DISCOVER_IPP=1`）。
- 显式配置：挂载自定义 CUPS 配置，或进入容器后用 `lpadmin` 指定打印机 URI 与
  PPD，例如 `lpadmin -p printer -E -v ipp://... -m /path/to/ppd`。
- 调试：`JUST_PRINT_CUPS_PDF=1` 时入口脚本自动添加 `CUPS-PDF` 打印机，输出 PDF
  到容器内 `/var/spool/cups-pdf/<用户名>`，适合没有真实打印机的 WSL 环境。
- USB 自动配置：默认开启（`JUST_PRINT_AUTO_USB=1`）。入口脚本启动时通过
  `lpinfo` 枚举 USB 打印机，用 USB URI 里的厂商/型号拼出 **IEEE 1284 device-id**，
  交给 `lpinfo -m --device-id` 取候选 PPD，再**逐行校验**候选是否真的属于该厂商/
  型号（CUPS 的 device-id 过滤会把大量无关 PPD 一并返回，直接取第一行会选错驱动）；
  没有可信候选就回落到通用 PCL，并在日志里提示。**不做任何「按型号猜驱动」的跨厂商
  模糊匹配**（猜错会打出乱码），需要指定厂商驱动时用 `JUST_PRINT_USB_PPD`。
  已有同名队列会跳过，但仍会应用 `JUST_PRINT_USB_OPTIONS`。
- 手动管理：进入容器后用 `lpadmin` / `lp` 自行管理。

### 驱动是怎么选的（以及为什么无法全自动）

CUPS 选择驱动只有两条正路：

1. **IPP Everywhere / driverless**：打印机支持 IPP（含 IPP-over-USB）时用
   `-m everywhere`，完全不需要厂商驱动，能力（含双面）由设备自己上报。
   `JUST_PRINT_DISCOVER_IPP=1` 的局域网发现走的就是这条路。
2. **传统 PPD**：老式 USB 打印机按 IEEE 1284 device-id 匹配 PPD。镜像里没有的
   厂商专有驱动（联想、爱普生、佳能等）**无法凭空生成**，只能退到镜像自带的通用
   PPD（PCL6 / PCL / PostScript），或用 `JUST_PRINT_USB_PPD` 指定厂商 PPD。

所以「自动加载驱动」的边界是：设备能自我描述（IPP）时全自动；只能给 1284
device-id 且驱动不在镜像里时，用通用驱动或人工指定 PPD。

以联想 LJ4000D 为例（官方参数：PCL6 / BR-Script3，标配双面单元，Debian 无对应包）：

```ini
# 通用 PCL6 单色驱动 + 声明双面器已安装
Environment=JUST_PRINT_USB_PPD=lsb/usr/cupsfilters/pxlmono.ppd
Environment=JUST_PRINT_USB_OPTIONS=OptionDuplex=True
```

镜像自带的通用 PPD 可在容器内用 `lpinfo -m` 查看（如
`lsb/usr/cupsfilters/pxlmono.ppd`、`lsb/usr/cupsfilters/pxlcolor.ppd`、
`drv:///sample.drv/generpcl.ppd`）。

### USB 打印机与 PPD 选项

`lpoptions -p <队列> -l` 列出的是 PPD 的全部选项，但 **`GET /api/printers` 返回的是
CUPS 通过 IPP 上报的能力，两者可能不一致**。典型例子是双面打印：

```text
$ lpoptions -p MFG-MODEL -l
Duplex/2-Sided Printing: *None DuplexNoTumble DuplexTumble
Option1/Duplexer: *False True
```

PPD 里双面受一个**可安装选项**（`Option1` / `OptionDuplex`，人类名 「Duplexer」）
约束；如果它默认 `False`，CUPS 生成 `sides-supported` 时会检测到冲突
（`ppdInstallableConflict`），于是只上报 `one-sided`——界面自然只有「单面」。
硬件是否安装双面器无法从 USB 自动探测，因此需要部署者声明：

- 固件/驱动里声明的厂商与型号必须**同时**匹配才会选中该 PPD（CUPS 的
  `lpinfo -m --device-id`），所以联想之类的机型不会被误配成 HP 驱动。
- 镜像内置 **HPLIP PCL 驱动**（`printer-driver-hpcups`），HP 机型可按 1284
  device-id 命中厂商 PPD；HPLIP 的 PPD 不把 Duplex 绑定到可安装选项，通常直接
  就能上报双面。
- 若某机型的 PPD 仍把双面绑定到可安装选项，用 `JUST_PRINT_USB_OPTIONS` 声明：

  ```ini
  Environment=JUST_PRINT_USB_OPTIONS=Option1=True
  ```

  通用 PCL PPD 的选项名通常是 `Option1`，HPLIP PPD 是 `OptionDuplex`；多个选项用
  逗号分隔。可以在容器内 `grep -iE 'Installable|UIConstraints' /etc/cups/ppd/<队列>.ppd`
  确认实际选项名。
- 想完全固定驱动，用 `JUST_PRINT_USB_PPD`（驱动 URI 或 PPD 文件路径）。
- 改完在界面点「刷新」（或请求 `GET /api/printers?refresh=true`）即可看到新能力。

`JUST_PRINT_USB_OPTIONS` 的合法取值**没有固定清单**，它就是 `lpadmin -o key=value`
的透传，因此由该队列 PPD 的选项决定：

- 查可用的 key/value：`lpoptions -p <队列> -l`，输出形如
  `Keyword/显示名: *默认值 取值1 取值2`——`/` 前是 key，`:` 后是该选项的全部合法
  取值（`*` 标记默认值）。也可直接查 PPD：
  `grep -nE '^\*(OpenUI|Default|Option)' /etc/cups/ppd/<队列>.ppd`。
- **可安装选项**（ppdc 的 `Installable` 指令生成）固定是布尔，取值只有
  `False` / `True`：通用 PCL PPD 是 `Option1=False|True`（显示名 Duplexer），
  HPLIP PPD 是 `OptionDuplex=False|True`（显示名 「Duplexer Installed」）。
- 其它 PPD 选项同样可传（如 `InputSlot=Tray2`、`PageSize=A4`），但它们大多是
  作业级默认值；对「解锁硬件能力」起作用的主要是可安装选项。
- 多个选项用逗号分隔：`JUST_PRINT_USB_OPTIONS=OptionDuplex=True,InputSlot=Tray2`。
  取值按 PPD 原样拼写（大小写敏感）。
- 取值写错时：不带 `=` 的条目会被忽略并打 warning；若 `lpadmin` 拒绝该选项，入口
  脚本会退回「不带任何选项」重新建队列，保证打印机不会因为一个拼写错误而消失。

### 分辨率选项为什么不用手配

CUPS 在 PPD 队列上把 `printer-resolution` 的取值交给 `cupsMarkOptions()`，而它只按
PPD choice 名（通常是 `<N>dpi`）匹配；cupsd 自己序列化出来的却是 `1200x1200dpi`，
两者对不上，标准属性会被**静默忽略**、分辨率悄悄退回 PPD 默认值——`gs` 拿到的是
`-r600x600` 而不是界面选的 1200dpi（v0.3.5 及更早版本的行为）。

v0.3.6 起后端会自动附带一个 PPD 风格的同值属性 `Resolution=<N>dpi`（见
[架构文档](architecture.zh.md)），无需部署者额外配置。排查时可在容器内确认：

```bash
grep 'Ghostscript command line' /var/log/cups/error_log | tail -1   # 看 -r 是否等于界面选择
```

只有 CUPS 中可见的打印机会出现在 `/api/printers`；前端控制项直接来自 IPP 的
`*-supported` / `*-default` 打印机属性，而不是 PPD / `lpoptions` 名称或 PJL 能力查询。

### 份数选项为什么可能需要 PPD 标记

镜像内置的 CUPS 2.4.10 / cups-filters 1.28.x 中，`pdftopdf` 依据 PPD 属性
`*cupsManualCopies` 决定 `copies` 由过滤器链生成还是交给打印机硬件。
`CUPS-PDF` 自带 PPD 缺少该标记，且 `cups-pdf` 后端忽略份数，所以入口脚本给
这个调试队列补上 `*cupsManualCopies: True`。如果自定义 PPD 队列上报了
`copies-supported`，却因为后端不支持硬件复制而静默只打一份，可在容器内检查
并设置同一 PPD 标记：

```bash
grep -n '^\*cupsManualCopies' /etc/cups/ppd/<队列>.ppd
```

真正由硬件复制份数的打印机不要设置该标记，否则过滤器链和设备会各复制一次。

### 逐页打印间隔很长

分辨率越高，容器里的 CUPS 过滤器需要为每一页生成的光栅数据越多。默认选最高档
（例如 1200dpi）时，CPU 跟不上打印机速度，就会在两张纸之间出现长等待。Web 界面
从 v0.5.0 起默认使用打印机上报的分辨率，用户仍可手动选择更高档位。

如果降到打印机默认分辨率仍然间隔明显，可以对比单面与双面是否只在双面时出现：
只在双面时出现通常是打印机换面或等待墨水干燥，与容器无关。需要确认是渲染慢还是
设备等待时，查看容器内 `/var/log/cups/error_log` 中相邻页面的过滤器时间戳。

## 可观测性

- `GET /healthz`：进程存活探针，容器 `HEALTHCHECK` 使用。
- `GET /readyz`：就绪探针，会真实查询 CUPS；适合作为 Ingress/K8s readiness。
  结果最多缓存 1 秒，避免未认证的探针突发反复查询 CUPS。
- `GET /api/metrics`：Prometheus 文本指标（需要 Bearer 令牌，抓取端配置
  `authorization: { credentials: <token> }` 即可）。
- 日志为 `tracing` 结构化输出，每个请求带 `request_id`；认证失败日志包含方法、
  路由、来源地址和原因（绝不记录令牌），打印提交会写审计日志。

## TLS 与访问控制

- 后端只提供 HTTP，证书在云网关（ALB / Ingress / Caddy / nginx 等）处终结，再
  转发到已发布的 8080 端口。
- Compose、Quadlet 与 README 示例默认只把端口发布到 `127.0.0.1`。最小的 Caddy
  前端配置为：

  ```caddyfile
  print.example.com {
    reverse_proxy 127.0.0.1:8080
  }
  ```

  只有在反向代理或防火墙已经保护该端口时，才把绑定改为 `0.0.0.0`。
- 使用 MCP 且经过反代时设置 `JUST_PRINT_PUBLIC_BASE_URL=https://<对外域名>`；
  MCP 不信任可伪造的 `X-Forwarded-Proto`，未配置时只会生成 `http://` 地址。
- 除健康检查外，`/api/*` 与 `/mcp` 请求必须携带
  `Authorization: Bearer <token>`（对每个已配置令牌都做常量时间比较）。
  `JUST_PRINT_READ_TOKEN` 仅限 `/api` 下的 `GET`/`HEAD`；写操作与 `/mcp` 返回
  `403 forbidden`。`GET /api/auth` 返回当前令牌的范围。不使用 Cookie 与会话，
  无 CSRF 问题。
- 认证失败按来源 IP 限流：60 秒内失败 20 次后，后续失败请求返回
  `429 too_many_requests` 与 `Retry-After`。合法令牌在窗口内仍会被接受，并清零
  该来源的失败计数。
- CUPS 默认只监听容器内部 `127.0.0.1:631`，不对外暴露。

## USB 设备透传

CUPS 的 `usb` 后端基于 **libusb**（Debian 打包的后端直接链接 `libusb-1.0.so.0`，
代码里没有任何 `/dev/usb/lp*` 路径），它通过 `/dev/bus/usb`（usbfs）访问设备，
因此**只需要映射 `/dev/bus/usb`**：

```ini
AddDevice=/dev/bus/usb:/dev/bus/usb
```

- **不要映射 `/dev/usb/lp*`**：那是旧 `usblp` 内核驱动的字符设备，libusb 路径不使用；
  而且该节点通常不存在（需宿主机加载 `usblp` 且打印机恰好是 `lp0`），
  `AddDevice=` 指向不存在的设备会让容器**直接启动失败**。
- libusb 后端在需要时会自行 detach `usblp`（日志里可见
  `Failed to detach "usblp" module ...`）；若 detach 失败，多半是宿主机上有其它
  进程占用设备，可在宿主机屏蔽该模块（`modprobe.blacklist=usblp`）。
- rootless Podman 下，运行容器的用户需要对 `/dev/bus/usb/*` 有读写权限
  （通常加入 `lp` 组，或配置 udev 规则）。
- 容器启动后新增的 USB 设备可能不会自动出现，通常需要按宿主机 udev 策略处理或
  重启容器；自动枚举依赖 `/dev/bus/usb` 已映射进容器。

## 临时文件

文档转换使用容器内 `/tmp`。Compose 与 Quadlet 示例均将其挂为 `tmpfs`：容器重启
即清空，避免残留。后端会清理无引用且超过 TTL（默认 30 分钟）的临时文件，并对
已转换文件总量执行 `JUST_PRINT_MAX_TEMP_BYTES` 上限；达到上限时新上传返回可重试
的 `503`，已有任务不受影响。

## 常用 CUPS 命令

```bash
lpstat -p -l                                   # 查看打印机与状态
lpoptions -p PRINTER -l                        # 查看可用选项及合法值
lp -d PRINTER -o media=A4 -o sides=two-sided-long-edge file.pdf
lpstat -W not-completed -o PRINTER             # 查看未完成任务
cancel JOB_ID                                  # 取消任务
ippfind                                        # 发现 IPP Everywhere 打印机
```
