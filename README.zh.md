# Just Print

[![CI](https://github.com/NIyueeE/just-print/actions/workflows/ci.yml/badge.svg)](https://github.com/NIyueeE/just-print/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

基于 Rust + Preact 构建的打印机 Web 服务容器:镜像内置 CUPS、headless
LibreOffice 与字体,上传的文档统一转换为 PDF 后交给 CUPS 打印。支持常见办公
文档、图片、网页与纯文本等 172 种格式,以及 IPP Everywhere、USB 和网络打印机。
仅支持 Linux,交付形态为单一 OCI 镜像,兼容 Docker 与 Podman。

## 特性

- 单镜像交付:后端、前端、CUPS、LibreOffice 与字体一体。
- 172 种 LibreOffice 可读格式统一转 PDF,并提供在线预览。
- 一次可选择多个文件,批量上传后按列表顺序一键提交打印;每个文件独立成一个 CUPS 任务,部分失败重试不会重复提交已成功的文件。
- 打印机、队列与任务状态由 CUPS 管理;USB 打印机自动建队列并优先匹配厂商 PPD(内置 HPLIP PCL 驱动),可用 `JUST_PRINT_USB_OPTIONS` 声明双面器等硬件选项。
- 后端通过标准 IPP over HTTP 直接与 CUPS 通信,无逐请求子进程开销;打印机与任务状态带短 TTL 缓存。
- 打印提交支持标准 `Idempotency-Key`:重试不会重复出纸,并可在响应丢失后按 `job-name` 对账找回任务。
- 任务列表、状态查询与取消接口;上传、预览与失败重打都在界面上完成。
- 内置 MCP 端点:Claude Code / Cursor 在终端里直接查设备、上传 PDF、提交打印;
  一台设备一个连接,文件字节走一次性票据,令牌不进模型上下文(见 [docs/mcp.zh.md](docs/mcp.zh.md))。
- Markdown 按渲染样式打印:标题、代码块、表格与引用以文档排版输出,而非源码文本。
- 容器内置中文(Noto CJK)与 Symbola 表情符号字体,emoji 不会变成豆腐块。
- 前端按常用偏好预填打印选项:A4、双面长边装订与打印机默认分辨率;提交前有确认对话框。
- Bearer 令牌准入:强制令牌强度,支持轮换令牌与只读令牌,认证失败限流并写审计日志;
  未配置有效令牌时拒绝启动(fail-closed);安全响应头与 CSP 默认开启。
- `/healthz` 存活探针、`/readyz` 就绪探针与 `/api/metrics` Prometheus 指标。
- 前端采用 Gruvbox 配色,提供上传、预览、控制项与任务状态展示;支持暗/亮主题与键盘操作,
  并适配手机横竖屏、折叠屏与刘海安全区。
- 与 Rust lint 策略对齐的严格前端检查:TypeScript strict、带类型信息的
  ESLint(`strictTypeChecked` + `stylisticTypeChecked`)、严格
  `jsx-a11y`、Prettier 与 Vitest。

## 快速开始

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"

docker run -d --name just-print -p 127.0.0.1:8080:8080 \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

Podman 只需将 `docker` 换成 `podman`。更多部署方式见
[docs/deployment.zh.md](docs/deployment.zh.md):

示例只把端口发布到回环地址。对外提供服务前请在前端加 TLS 反向代理;不要把明文
HTTP 直接暴露到不可信网络。若要在可信局域网内直连而不使用代理,请显式绑定
`0.0.0.0:8080` 并用防火墙限制来源。

- Compose:`docker compose -f examples/compose.yaml up -d`
- Podman Quadlet:[examples/just-print.container](examples/just-print.container)
- 本地构建并冒烟:`just image`

## 支持格式

上传格式统一转换为 PDF 后提交给 CUPS;CUPS 根据驱动 / PPD 决定最终发送给打印机的
语言。完整扩展名列表见 [docs/api.zh.md](docs/api.zh.md)。

## 文档

| 文档 | 内容 |
|------|------|
| [Web API](docs/api.zh.md) | HTTP 契约、错误、幂等与上传 |
| [MCP](docs/mcp.zh.md) | 终端优先的 MCP 端点与一次性票据 |
| [部署指南](docs/deployment.zh.md) | 镜像、Compose、Quadlet、环境变量与打印机配置 |
| [架构与实现](docs/architecture.zh.md) | 后端结构、IPP 集成与失败语义 |
| [本地开发](docs/development.zh.md) | 本地命令、hook、CI、浏览器约定与视觉检查 |
| [检查](docs/checks.zh.md) | 检查分层、仅文档路径、CI 与定时安全 |
| [Lint 策略](docs/lint-policy.zh.md) | 每条 lint 与级别、放行规则 |
| [发布](docs/release.zh.md) | 标签审查、GHCR 镜像、SBOM、attestations 与测试构建 |
| [项目结构](docs/structure.zh.md) | 仓库里每个文件的用途 |
| [HANDOFF.md](HANDOFF.md) | 交接文档:当前状态、决策与开放事项 |
| [CONTRIBUTING.md](CONTRIBUTING.md) | 如何参与贡献 |
| [SECURITY.md](SECURITY.md) | 漏洞报告 |
| [AGENTS.md](AGENTS.md) | AI 编码代理(以及人类)的守则 |
| [CHANGELOG.md](CHANGELOG.md) | 发布说明与发布历史 |

`docs/` 下每个页面都有对应的 English 版本(同目录下去掉 `.zh` 后缀),
README 也是中英成对;仓库元文件(`AGENTS.md`、`HANDOFF.md`、`CONTRIBUTING.md`、
`SECURITY.md`、`CHANGELOG.md`)只提供英文。

## 开发

后端是 Rust 2024 edition 服务;`rust-toolchain.toml` 声明
`channel = "stable"` 并包含 clippy 与 rustfmt。前端是 `frontend/` 下的
Preact + Vite + TypeScript。

```bash
git clone https://github.com/NIyueeE/just-print.git
cd just-print

# 每个 clone 一次:激活 hook + 安装缺失的 cargo 工具
just setup   # 执行 git config core.hooksPath githooks

# 随时跑完整的本地检查链(pre-commit + pre-push)
just check

# 本地构建并 smoke test 运行时镜像
just image
```

提交运行快门(格式、secrets、machete、docs、clippy);推送运行 `just verify`
与 `just deps`。发布由标签驱动:`just tag` 审查发布状态,推送标签后构建并发布
GHCR 镜像、SBOM 与 attestations,说明来自 `CHANGELOG.md`。详见
[检查](docs/checks.zh.md) 与 [发布](docs/release.zh.md)。

## 参与贡献

欢迎提交 PR,参见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 许可证

基于 MIT 许可证分发,详情见 [`LICENSE`](LICENSE)。

© 2026 NIyueeE (100502009+NIyueeE@users.noreply.github.com)
