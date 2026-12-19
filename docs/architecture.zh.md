# 架构与实现

> [English](architecture.md) | 简体中文

## 总体架构

```mermaid
flowchart LR
    FE[前端 Preact] -->|上传文件 / 选项 / 任务轮询| API[Web API]
    API -->|文档转换| CVT[LibreOffice · soffice 子进程]
    API -->|IPP over HTTP| CUPS[CUPS]
    CUPS -->|usb / ipp / socket / lpd 后端| PRINTER[打印机]
```

| 层 | 职责 |
| --- | --- |
| Web API | 上传与临时存储、LibreOffice 转 PDF、打印机与选项枚举、幂等打印提交、任务查询/取消、Bearer 认证、指标 |
| CUPS | 打印机发现与配置、过滤、队列调度、后端传输、作业状态 |
| 前端 | 上传文件、展示预览、构建 IPP 选项、展示任务状态、取消/重打 |

## 目录结构

```text
just-print/
├── Cargo.toml            # Rust 后端：axum + tokio + tower-http + ipp
├── src/
│   ├── main.rs           # 入口：配置、状态、后台清理、HTTP 服务
│   ├── api/              # Web API
│   │   ├── mod.rs        # 路由装配、安全响应头
│   │   ├── auth.rs       # 多令牌常量时间 Bearer 校验、范围与认证日志
│   │   ├── middleware.rs # 请求 id/追踪 span、指标、请求超时
│   │   ├── files.rs      # 流式上传、PDF 预览、删除
│   │   ├── formats.rs    # 支持的扩展名（前后端单一来源）
│   │   ├── printers.rs   # 打印机与选项目录
│   │   ├── print.rs      # 幂等打印提交 + 失败对账
│   │   ├── jobs.rs       # 任务列表/查询/取消
│   │   └── health.rs     # /healthz、缓存 /readyz、/api/metrics
│   ├── cups/             # CUPS 集成（标准 IPP over HTTP）
│   │   ├── mod.rs        # CupsClient：枚举/选项/提交/查询/取消 + 缓存
│   │   └── options.rs    # 从 IPP 属性提取选项并编码为 job 属性
│   ├── mcp/              # MCP 端点：一台设备一个连接
│   │   ├── mod.rs        # /mcp 路由、设备请求头、传输配置
│   │   ├── backend.rs    # 工具内部调用 /api 路由 + 错误翻译
│   │   └── tools.rs      # 七个原子工具
│   ├── config.rs         # 环境变量配置与 fail-closed 校验
│   ├── auth_throttle.rs  # 按来源的认证失败窗口限流（429 + Retry-After）
│   ├── conversion.rs     # LibreOffice 文档转 PDF
│   ├── idempotency.rs    # Idempotency-Key 存储
│   ├── jobs.rs           # 应用层任务登记表
│   ├── metrics.rs        # Prometheus 指标注册表
│   ├── store.rs          # 临时文件引用计数 + TTL
│   ├── tickets.rs        # 一次性上传票据（终端 curl 通道）
│   ├── ids.rs            # CSPRNG id 生成
│   ├── error.rs          # 统一错误信封与状态码映射
│   └── state.rs          # AppState 与临时目录
├── frontend/             # Preact + Vite + TypeScript 前端
├── docs/                 # 双语的 API、架构、部署、开发、检查、
│                         # lint 策略、发布与结构文档
├── Containerfile         # 多阶段镜像构建
├── container/entrypoint.sh
├── examples/             # compose / Quadlet / env 示例
├── githooks/             # 本地提交、推送、标签与文档/密钥检查
├── .github/actions/      # 共享的 Rust setup 与 gate composite actions
├── .github/workflows/    # CI、发布、测试构建与定时安全
└── CHANGELOG.md          # 发布说明唯一来源
```

## 打印后端：标准 IPP over HTTP

- 后端通过 `ipp` crate 直接与 CUPS 通信，使用 RFC 8011 操作：
  `CUPS-Get-Printers`（枚举）、`Get-Printer-Attributes`（选项）、
  `Print-Job`（提交文档）、`Get-Job-Attributes` / `Get-Jobs`（查询）、
  `Cancel-Job`（取消）。应用层不 fork `lp` / `lpstat` / `lpoptions` /
  `ipptool` 子进程。
- 打印选项直接读 IPP 的 `*-supported` / `*-default` 属性（`media`、
  `sides`、`print-color-mode`、`print-quality`、`printer-resolution`、
  `copies`、`number-up`、`media-type`、`output-bin`、
  `orientation-requested`、`finishings`），编码为 `Print-Job` 的 job 模板属性，
  不使用 PPD / `lpoptions` 名称。
- 分辨率额外发一个 CUPS 兼容属性：cupsd 把 IPP `printer-resolution` 序列化成
  `1200x1200dpi` 传给过滤器，而 libcups 的 `cupsMarkOptions()` 只拿取值去匹配
  PPD choice 名（通常是 `1200dpi`），标准属性因此被静默忽略、分辨率退回 PPD
  默认值。所以后端在标准属性之外附带同值的 PPD 风格属性
  `Resolution=<N>dpi`（`src/cups/options.rs`）：PPD 队列据此生效，其它队列把
  它当未知属性忽略。
- 在镜像内置的 CUPS 2.4.10 / cups-filters 1.28.x 上，`pdftopdf` 依据 PPD 的
  `*cupsManualCopies` 决定 `copies` 由过滤器链生成还是交给打印机硬件。
  `CUPS-PDF` 自带 PPD 缺少该声明且后端忽略份数，所以入口脚本给这个调试队列的
  PPD 补上 `*cupsManualCopies: True`；真实打印机的 PPD 仍以自身硬件复制能力为准。
- 打印机快照带 10 秒 TTL 缓存 + singleflight 刷新；任务状态带 2 秒 TTL 缓存。
  前端轮询因此不会放大成 CUPS 请求风暴。活动任务轮询只向 CUPS 请求
  `which-jobs=not-completed` 且 `my-jobs=true` 的任务，历史记录不会随每 3 秒
  一次的轮询反复传输与解析。
- 前端默认采用打印机上报的分辨率，不再强制最高档。最高档会显著增加 CUPS
  过滤链逐页栅格化的时间，在 CPU 较弱的容器里表现为两页之间等待很久。
- 队列由入口脚本创建：镜像内置 HPLIP PCL 驱动（`printer-driver-hpcups`），USB
  打印机按型号优先匹配厂商 PPD，找不到才回落到通用 PCL；硬件相关的可安装选项
  （如双面器）由 `JUST_PRINT_USB_OPTIONS` 声明，能力仍以 CUPS 上报的 IPP 属性为准。
- IPP 层的超时、连接与协议错误被映射为 `503 service_unavailable` /
  `504 gateway_timeout` / `502 bad_gateway`，而不是笼统的 500。CUPS 返回
  `server-error-busy` 这类 RFC 8011 定义为「稍后重试」的状态码同样映射为 `503`。

## 前端状态

- `frontend/src/state.ts` 持有一个 reducer 驱动的外部 store。组件通过
  `useAppStateSelector` 订阅，因此打印机/任务轮询与上传进度只会重渲染选中的
  值发生变化的订阅者；轮询结果没有变化时保持原 state 对象，避免每 3–5 秒
  重渲染整棵组件树。`useAppState()` 仅保留给测试与兼容调用。

## 幂等与失败语义

- `POST /api/print` 支持标准 `Idempotency-Key`：键 → 指纹 → 响应三元组保存在
  内存中（默认 10 分钟、容量 1024）。相同键与负载回放响应并标记
  `Idempotency-Replayed`；键被复用于不同负载返回 `409`。
- 同键同负载的重复请求（客户端超时重试、页面挂久后连接失效重试、用户手点重试）
  默认等待在途请求结束：成功则回放其结果，失败则接管重试，只有等待超时
  （`JUST_PRINT_IDEMPOTENCY_WAIT_SECS`，默认 15 秒）才返回 `409` +
  `Retry-After`。直接返回冲突会让用户在幂等键 TTL 内彻底提交不上去。
- 打印提交在独立任务中执行，生命周期与客户端连接无关：客户端断开不会取消已经
  受理的 `Print-Job`，幂等键仍会落到「已完成（成功）、已放弃（失败）或结果未知」
  的终态。
- 提交时把幂等键的短标记写在 IPP `job-name` 的最前面（`[xxxxxxxx] <文件名>`，
  截断到 255 字节后标记仍在）。`Print-Job` 超时、连接失败或响应无法解析时
  （任务可能已创建），后端按标记 `Get-Jobs` 对账：找到任务就回放它；确认没有
  任务才允许重试；对账查询本身也失败时幂等键停在「结果未知」，同键重试先对账
  而不是直接再次提交。
- 应用层不做自动重试；用户手动重试时复用同一幂等键（前端负责保持键稳定）。
- Web 界面一次可选择多个文件：上传队列并发 2（与默认转换槽一致），全部就绪后
  在一个确认对话框里提交。每个文件分别调用 `POST /api/print`，拥有独立的幂等键
  并成为独立的 CUPS 任务。批量中部分失败时确认框保留，重试会复用原键，已成功的
  文件由服务端回放，只有失败的文件真正重新提交。
- 队列由 CUPS 管理；打印机离线时任务按 CUPS 策略排队或挂起。取消通过
  `DELETE /api/jobs/{id}`。
- 上传文件存放在容器内 `/tmp/just-print`，使用引用计数 + TTL 清理，并受
  `JUST_PRINT_MAX_TEMP_BYTES` 总量与条数上限（16384）限制；预览的引用会保持到
  响应流结束。需要转换的上传先取得转换槽再落盘，排队中的请求不会在临时目录里
  留下源文件。被中断的上传（客户端断开、请求超时）由上传守卫就地删除半成品，
  转换模块的 RAII 守卫回收 `LibreOffice` profile、中间 HTML 与未完成 PDF，后台
  清理任务再按 mtime 兜底回收未登记残留。服务重启后临时文件丢失，CUPS 已接收的
  任务仍在其 spool 中。
- 停机时先停止 HTTP 接入，再在 `JUST_PRINT_SHUTDOWN_TIMEOUT_SECS` 内等待已被
  受理、但客户端已断开的打印提交完成幂等收尾，避免滚动更新留下结果未知的任务。

## 文档转换

- 镜像内置 LibreOffice 组件、`fonts-noto-cjk`、`fonts-liberation`、
  `fonts-symbola`、`poppler-utils`。
- `.pdf` 只校验 `%PDF-` 魔数后原样通过。
- `.md` 先用 `pulldown-cmark` 渲染为带打印样式的 HTML（原始 HTML 一律转义），
  再交给 LibreOffice；为规避 LibreOffice 的 HTML 导入吞掉正文首段的缺陷，
  渲染器在第一个段落/标题之前前置一个不可见占位段落。
- 其它格式通过 `soffice --headless --convert-to pdf` 转换，信号量限制并发
  （`JUST_PRINT_CONVERSION_SLOTS`，默认 2），单次超时
  `JUST_PRINT_CONVERSION_TIMEOUT_SECS`（默认 120 秒）。
- 每个转换进程使用独立 `UserInstallation` 目录，避免并行实例争用配置锁。

## 可观测性

- 每个请求——包括 `/api`、`/mcp`、票据上传与健康检查——都有 `x-request-id`
  （可透传）并建立带该 id 的追踪 span；打印提交写审计日志（请求 id、任务 id、
  打印机、文件名、选项）。
- 认证失败日志记录请求 id、方法、路由、来源地址和原因（绝不记录令牌），并按
  路由/原因递增 `auth_failures`；权限不足递增 `authz_failures`。
- `/api/metrics` 暴露 Prometheus 指标：HTTP/MCP 请求计数与耗时直方图、
  IPP 操作计数、就绪探针结果、上传/转换/打印结果计数、上传文件数与字节数、
  任务登记数、MCP 设备缓存数、有效票据数、在途打印提交数、认证失败/拒绝次数与
  就绪缓存命中数等。
- `/healthz` 是存活探针，`/readyz` 会真实查询 CUPS。

## 安全设计

- 准入使用 `JUST_PRINT_TOKEN`（完整权限）、可选的轮换令牌
  `JUST_PRINT_PREVIOUS_TOKEN`，以及只允许 `/api` 下 `GET`/`HEAD` 的只读令牌
  `JUST_PRINT_READ_TOKEN`。所有令牌至少需要 32 个可见 ASCII 字符且互不相同；
  主令牌缺失、过弱、非法或重复时启动 fail-closed。Bearer 校验对每个已配置令牌
  做常量时间比较，scheme 大小写不敏感；无会话与 Cookie。
- 未带令牌或令牌错误返回 `401`（附 `WWW-Authenticate: Bearer`）；令牌有效但权限
  不足返回 `403 forbidden`（MCP 端点要求完整权限）。
- 认证失败按来源 IP 限流：60 秒窗口内最多 20 次失败，之后返回
  `429 too_many_requests` 与 `Retry-After`。窗口内合法令牌仍会被接受，并清零失败
  计数。
- 前端令牌存于 `sessionStorage`，不写入 URL；PDF 预览用 blob URL，避免把令牌
  放进查询串。
- 所有响应带 `nosniff`、`Referrer-Policy: no-referrer`、`X-Frame-Options: DENY`
  与 CSP；`/api` 响应 `no-store`。
- 文件 id 使用 CSPRNG（UUID v4）。
- 传输安全由 TLS 反向代理负责；后端仅提供 HTTP，部署示例默认只发布到回环地址。
- 严格 lint：`unsafe_code`、`panic`、`unwrap_used`、`indexing_slicing` 均 deny，
  clippy 全量 pedantic deny，`missing_docs` deny。

## 已知限制

- 仅支持 Linux；容器是唯一交付与部署方式。
- 仅支持 `GET /api/formats` 列出的扩展名；未列出的格式返回 `415`。
- 打印机兼容性取决于 CUPS 后端、驱动与 PPD；不支持 IPP Everywhere 且没有可用
  PPD 的老式打印机可能无法提供控制项，或只能 raw 打印。
- 幂等键、任务登记表与上传文件都在内存/临时盘中，服务重启后丢失；CUPS 中的
  任务仍可查询。
- CUPS 及依赖会显著增加镜像体积，并引入 cupsd、D-Bus、Avahi 等常驻组件。
- 局域网打印机自动发现依赖容器内 mDNS / Avahi 配置。
- PCL-XL 队列的双面依赖上游 Ghostscript 的逐页正反面标记：Debian 12 的
  Ghostscript 10.0.0 会因页计数被「向上取偶」而把第 2 页起标成正面（表现为
  「选了双面却单面出纸」），v0.3.7 起镜像基于 Debian 13（10.05.1）已不再触发。
  仍在使用旧镜像的环境请升级镜像，而不要改用后处理过滤器。
