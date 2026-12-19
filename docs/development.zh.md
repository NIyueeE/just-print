# 本地开发与检查

> [English](development.md) | 简体中文

项目使用 [just](https://github.com/casey/just) 作为本地任务入口;需要 Rust、Bun
与 `just`,构建运行时镜像需要 Podman 或 Docker。

## 常用命令

| 命令 | 说明 |
| --- | --- |
| `just setup` | 激活 git hook 并安装缺失的 Rust 检查工具(每个 clone 一次) |
| `just check` | 跑完整本地 hook 链(pre-commit + pre-push) |
| `just verify` | 跑 CI/发布确定性检查:后端、前端、入口脚本与文档 |
| `just backend` | Rust 格式、严格 clippy 与带锁文件的测试 |
| `just frontend` | frozen-lockfile 安装、类型检查、ESLint、Prettier、Vitest 与生产构建 |
| `just shell` | 入口脚本语法检查与纯逻辑测试 |
| `just image` | 构建运行时镜像并跑容器端到端冒烟 |
| `just build-release` | 构建 release profile(`LTO/panic=abort/strip`) |
| `just deps` | cargo-machete、cargo-audit、cargo-deny 与前端审计 |
| `just test` | Rust 测试(安装了 cargo-nextest 时用 nextest,否则 cargo test) |
| `just tag-check` | 只跑发布审查,不创建标签 |
| `just tag` | 跑发布审查并创建本地 annotated `v*` 标签 |
| `cd frontend && bun run dev` | Vite 开发服务器,把 `/api` 代理到 `http://localhost:8080` |

Vite 开发服务器把 `/api` 代理到 `http://localhost:8080`。联调 API 时先启动后端
(`cargo run`,需设置 `JUST_PRINT_TOKEN`)。

## 门禁分层

本地 hook 与 CI 共用同一套入口。分层让快反馈留在本地,也让远端检查可复现:

| 层 | 入口 | 内容 | 触发时机 |
| --- | --- | --- | --- |
| 快 | `githooks/pre-commit` | fmt、secrets、machete、docs 对齐、严格 clippy | 每次提交 |
| 重 | `githooks/pre-push` | `just verify` + `just deps` | 每次分支推送 |
| 发布 | `githooks/pre-tag` | 标签↔版本、锁文件、changelog 形态、干净树、人工清单 | `just tag` / 标签推送前 |
| 全 | `.github/workflows/ci.yml` | verify、build-release、deps、镜像 smoke/扫描、workflow/hook lint | 每次 PR 与 main 推送 |

仅文档改动跳过 Rust 与前端检查,但仍运行密钥扫描与文档对齐;完整检查表见
[检查](checks.zh.md)。

### 本地需要的工具

| 工具 | 用途 | 缺失时 |
| --- | --- | --- |
| `just`、`cargo`、`bun` | 必需入口 | 命令直接失败 |
| `cargo-machete` | 未使用依赖 | `just setup` 安装 |
| `cargo-audit` | RustSec 安全通告 | `just setup` 安装 |
| `cargo-deny` | 许可证 / 禁用项 / 通告策略 | `just setup` 安装 |
| `cargo-outdated` | 建议性依赖新鲜度 | `just setup` 安装 |
| `docker` 或 `podman` | `just image` 冒烟 | 本地镜像检查失败;CI 有 Docker |

`cargo fmt` 与 `cargo clippy` 来自 `rust-toolchain.toml` 声明的工具链。CI 通过
`.github/actions/rust-setup` 安装 cargo 工具与 Bun;`just setup` 安装缺失的
cargo 工具并激活 hook。

## 提交钩子

每个 clone 执行一次:

```bash
just setup
```

它会执行 `git config core.hooksPath githooks` 并安装缺失的 cargo 检查工具。
hook 位于 `githooks/` 并随仓库维护:`pre-commit` 跑快门,`pre-push` 跑重门并为
`v*` 标签分发发布审查,`pre-tag` 就是发布审查本身。hook 失败会中止提交或推送。

设计意图是本地先拦一道:快门快速返回格式、密钥与 lint 反馈,重门在推送前跑
完整后端、前端、入口脚本与依赖检查。CI 再以无上下文检查作最终兜底。临时绕过
hook 只在应急时使用 `git commit --no-verify` / `git push --no-verify`,并在
提交信息里说明原因。

## CI 门禁

`.github/workflows/ci.yml` 与本地 hook 共用同一套脚本与 recipe:

| CI 作业 | 本地等价物 |
| --- | --- |
| `classify change set` | 对 diff 运行 `githooks/docs-only` |
| `rust gates` | diff 密钥扫描、`just verify`、`just build-release`、`just deps`、`just image`;随后 Trivy 镜像扫描与 compose 校验 |
| `docs alignment` | 仅文档:diff 密钥扫描与 `githooks/check-docs` |
| `workflow and hook lint` | `actionlint`、`shellcheck -x githooks/* tests/check-docs.sh`、`tests/check-docs.sh` |
| `full check chain` | 始终存在的必需 context;要求上面的对应路径成功 |

`.github/workflows/release.yml` 由标签驱动。它证明标签在 `main` 上,检查版本
与 `CHANGELOG.md` 小节,重跑 `just verify` 与 `just deps`,然后创建 draft
release、构建 SBOM 与 GHCR 镜像、生成 attestations,并在受保护的 `release`
environment 批准后才发布。它不通过 `workflow_call` 复用 `ci.yml`;发布
preflight 会从标签 commit 重跑确定性检查。

## 代码组织

- Rust 后端:handler 位于 `src/api/`,CUPS 集成位于 `src/cups/`,文档转换位于
  `src/conversion.rs`,临时文件管理位于 `src/store.rs`,MCP 位于 `src/mcp/`。
- Preact 前端:可复用 UI 位于 `frontend/src/components/`,API 类型与调用位于
  `frontend/src/api.ts`,共享状态位于 `frontend/src/state.ts`。
  组件用 `useAppStateSelector` 订阅所需的最小状态切片（整状态 `useAppState()`
  仅用于测试）；轮询数据没变化时 action 返回原 state 对象。
- 运行时容器:`Containerfile` 与 `container/entrypoint.sh`;入口逻辑测试位于
  `container/entrypoint.test.sh`。

更多实现细节见 [architecture.zh.md](architecture.zh.md)。

## 响应式与浏览器兼容约定

没有一套断点能同时覆盖所有设备与浏览器。下面这些约束能挡住大多数塌版,
改动前端布局时按它们自查:

- 宽度交给流式布局:栅格用 `minmax(0, 1fr)`,尺寸用 `min()` / `clamp()`;
  断点(640px、1080px)只决定单栏还是双栏、触控控件多高,不按设备型号分支。
- 视口高度先写 `vh` 兜底,再按需要升级到 `svh` / `dvh`:会跟随地址栏收放的
  地方用 `dvh`,需要高度稳定的(预览框、通知高度上限)用 `svh`。
- `viewport-fit=cover` 与四边 `env(safe-area-inset-*)` 一起用。横屏时刘海在
  左右两侧,只留顶部安全区会把按钮放进被遮挡的区域。
- 判断触屏用 `(pointer: coarse)` / `(hover: none)`,别用视口宽度。iOS 对字号
  小于 16px 的表单控件会在聚焦时放大整页,所以触屏媒体查询里统一 16px。
- 新特性都带降级:`color-mix()`、`backdrop-filter` 用 `@supports` 包住。
  顶栏的半透明背景依赖毛玻璃,没有毛玻璃就落回不透明底色,否则滚动内容会
  直接压在标题上。
- 短视口单独处理:`(orientation: landscape) and (max-height: 520px)` 下取消
  顶栏吸顶、压缩纵向留白;登录页整页可滚动,对话框只让摘要区滚动、操作按钮
  固定在面板底部。
- 折叠屏用 `horizontal-viewport-segments` 做渐进增强:双栏间距按铰链宽度计算,
  不支持的浏览器只是少这一层。

常规核对尺寸:320×568、390×844、568×320 与 844×390(横屏)、344×882 与
673×841(折叠屏外屏/展开)、768×1024、1024×768、1280×800。同一组尺寸在
Chromium、Firefox、WebKit 上各跑一遍;引擎差异集中在原生控件外观与滚动条宽度,
布局由上面的约束保证。截图方法见下一节。

## 前端视觉检查(无容器环境)

宿主机没有 CUPS / LibreOffice 时,真实后端无法提供可用数据(`/api/printers`
返回 `503 service_unavailable`,转换返回 `422`)。可用「Vite + mock API +
无头浏览器」在本地完整走查前端各状态,无需改动任何项目文件。

### 1. 启动 Vite

务必显式绑定 IPv4:Vite 默认只监听 `localhost`(可能解析为 `::1`),无头
浏览器访问 `127.0.0.1` 会得到 `ERR_CONNECTION_REFUSED`,截图出来是浏览器
错误页而不是应用。

```bash
cd frontend && bun run dev -- --host 127.0.0.1 --port 5173 --strictPort
```

### 2. 提供 API 数据

- 有真实后端:`cargo run`(需先 `export JUST_PRINT_TOKEN=...`)。
- 无 CUPS / LibreOffice:写一个 mock API 跑在 Vite 代理目标
  `localhost:8080`(绑定 `0.0.0.0`,避免 `localhost` 解析为 IPv6)。响应
  须与 [api.zh.md](api.zh.md) 契约一致(统一错误信封、`201/202` 状态码、字段名、
  IPP 选项 `kind` 联合类型、`JobView` 字段)。
- 需要 mock 的端点:`GET /api/auth`、`GET /api/formats`、`GET /api/printers`、
  `POST /api/files`、`GET /api/files/{id}`、`POST /api/print`(回显
  `Idempotency-Key` 行为)、`GET /api/jobs`、`GET /api/jobs/{id}`、
  `DELETE /api/jobs/{id}`。
- 截取任务状态流转:前端轮询 `GET /api/jobs?active=true`,mock 按调用次数依次
  返回 `queued → printing → completed` 即可截到不同状态。
- 预览接口(`GET /api/files/{id}`)返回带 `Content-Length` 的合法 PDF。
  最小 PDF 也要正确计算 `xref` 偏移和流 `Length`,否则 iframe 预览渲染失败。

### 3. 截图

静态页面用 Chromium 命令行即可:

```bash
chromium --headless=new --disable-gpu --no-sandbox --hide-scrollbars \
  --window-size=1280,900 --virtual-time-budget=8000 \
  --screenshot=/tmp/shot.png http://127.0.0.1:5173/
```

需要交互(注入令牌、上传、点击)时用 Playwright(`playwright-core` +
本机 Chromium 可执行文件),注意:

- 令牌存于 `sessionStorage`,键为 `just_print_token`(见
  `frontend/src/api.ts` 的 `TOKEN_STORAGE_KEY`);注入后需 `reload`。登录页会先用
  `GET /api/auth` 校验令牌(期望 `{"scope":"full"}`),mock 需要让该请求成功。
- 上传输入是 `#uploader-file-input`,可访问名称为「选择要打印的文件」,用
  `getByLabel` 或该 id 的 `setInputFiles`;转换完成以预览区出现 PDF iframe
  (`#uploader-preview-frame`)或 `.uploader__preview` 为标志,`waitForSelector`
  时给足超时。
- 预览 iframe 很高,任务状态区常在折叠线以下:视口截图会漏掉,需
  `fullPage: true` 或先 `scrollTo` 到底部。
- 未上传文档时「提交打印」按钮置灰,先完成上传再点;按钮按文案定位时用
  `hasText` 而非精确文本(按钮内还包含图标)。
- 跨引擎复核用 Playwright 自带的 Firefox 与 WebKit 构建
  (`npx playwright install firefox webkit`),同一份脚本换启动器即可。WebKit
  能覆盖 Safari 的网格与对话框布局,但模拟不了 iOS 的地址栏收放、刘海安全区和
  软键盘。

### 4. 分析截图

用 imageread 技能逐张分析(UI 小字用 `--mode ocr --budget large`),核对
截图文案与 `frontend/src/components/` 中的实际代码是否一致。若分析结果是
浏览器错误页(如 `ERR_CONNECTION_REFUSED`),先检查服务监听地址与代理目标,
再重新截图;两张截图字节完全相同说明页面没变化,优先怀疑截图时机或折叠线
以下内容,而不是分析工具。

### 5. 清理

结束后停掉 Vite 与 mock 进程;截图保留在 `/tmp` 即可,不进入仓库。
