# 项目结构

> [English](structure.md) | 简体中文

| 路径 | 用途 |
|------|------|
| `src/main.rs` | Rust 服务入口:配置、追踪、清理任务、HTTP 服务 |
| `src/api/` | Web API handler、中间件、鉴权、上传、打印机、打印、任务、健康检查 |
| `src/cups/` | 基于标准 IPP/HTTP 的 CUPS 集成、选项目录与编码 |
| `src/mcp/` | MCP 端点及其原子工具 |
| `src/conversion.rs` | PDF 直通、Markdown 渲染与 LibreOffice 转换 |
| `src/store.rs` | 带引用计数与 TTL 清理的内存上传存储 |
| `src/tickets.rs` | 终端/MCP 数据路径的一次性上传票据 |
| `src/idempotency.rs` | 带回放与冲突语义的 `Idempotency-Key` 存储 |
| `src/jobs.rs` | 内存任务元数据登记表 |
| `src/metrics.rs` | 无第三方依赖的 Prometheus 注册表 |
| `src/config.rs` | 环境变量配置与 fail-closed 校验 |
| `src/auth_throttle.rs` | 按来源的认证失败窗口限流（`429` + `Retry-After`） |
| `src/state.rs` | 共享应用状态与临时目录 |
| `src/error.rs` | 统一 JSON 错误信封与 CUPS 错误映射 |
| `src/ids.rs` | CSPRNG id 生成器 |
| `frontend/` | Preact + Vite + TypeScript 界面与 Vitest 测试 |
| `Containerfile` | 多阶段镜像:Bun 构建前端、Rust 构建后端、Debian 运行时含 CUPS/LibreOffice |
| `container/entrypoint.sh` | CUPS 启动、可选 CUPS-PDF、IPP 发现与 USB 队列配置 |
| `container/entrypoint.test.sh` | 入口脚本辅助逻辑的纯逻辑测试 |
| `examples/` | Compose、Quadlet 与环境变量示例 |
| `Cargo.toml` | 清单:包元数据、严格 `[lints]`、调优后的 release profile |
| `Cargo.lock` | 入库提交的锁文件 |
| `rust-toolchain.toml` | `channel = "stable"` + clippy/rustfmt 组件 |
| `justfile` | `setup` / `fmt` / `test` / `backend` / `frontend` / `shell` / `verify` / `build-release` / `image` / `deps` / `freshness` / `docs-gate-selfcheck` / `tag-check` / `tag` / `check` |
| `deny.toml` | cargo-deny 策略:许可证、禁用项、通告与来源 |
| `.cargo/audit.toml` | cargo-audit 对上游 `chrono` 无人维护通告的豁免 |
| `githooks/pre-commit` | 快门:fmt、secrets、machete、docs、clippy;仅文档改动走两门路径 |
| `githooks/pre-push` | 重门:`just verify` 与 `just deps`;仅文档路径;标签审查分发 |
| `githooks/pre-tag` | 发布审查:标签↔版本、`Cargo.lock`、changelog 形态、干净树 / 标签不存在、人工清单 |
| `githooks/docs-only` | hook 与 CI 共用的改动集分类器 |
| `githooks/check-docs` | 文档与代码对齐门:hook 命令、lint、recipe、镜像、CI/发布接线 |
| `githooks/check-secrets` | 暂存区密钥扫描,或在 CI 中扫描 commit range |
| `.github/actions/rust-setup/action.yml` | composite setup:Rust 工具链、缓存、cargo 工具、Bun、可选 `just` |
| `.github/actions/rust-gates/action.yml` | composite gates:`just verify` / `build-release` / `deps` / `image` |
| `.github/targets.json` | release 与 test-build 目标数据:Linux amd64 容器镜像 |
| `.github/workflows/ci.yml` | 分类;diff 密钥扫描;共享检查;镜像扫描与 compose 校验;actionlint/shellcheck/check-docs 自测;始终存在的 `full check chain` 门 |
| `.github/workflows/release.yml` | 打 `v*` 标签 → preflight → draft release + SBOM + GHCR 镜像 + attestations → 受保护的发布 |
| `.github/workflows/test-build.yml` | 手动为任意 commit 构建容器镜像测试产物 |
| `.github/workflows/security.yml` | 每周/手动 `cargo audit`、`cargo deny check`、前端审计;建议性新鲜度检查 |
| `.github/dependabot.yml` | 每周分组升级 actions 与 cargo 依赖 |
| `.github/ISSUE_TEMPLATE/` | bug 报告与功能请求表单 |
| `.github/PULL_REQUEST_TEMPLATE.md` | PR 检查清单 |
| `AGENTS.md` | AI 编码代理(以及人类)的守则 |
| `HANDOFF.md` | 面向 agent 的当前状态、决策与开放事项 |
| `CONTRIBUTING.md` | 贡献指南 |
| `SECURITY.md` | 漏洞报告政策 |
| `CHANGELOG.md` | 发布说明唯一来源;Keep a Changelog 格式 |
| `LICENSE` | MIT 许可证 |
| `README.md` / `README.zh.md` | 双语落地页 |
| `docs/` | 双语模块化文档(本目录) |
| `scripts/smoke.sh` | `just image`、CI 与发布共用的容器端到端冒烟测试 |
| `tests/check-docs.sh` | 自测:坏掉的文档镜像必须失败 |
| `.agents/skills/` | 项目级 skill 根目录;`.gitkeep` 用于跟踪空目录 |
| `.editorconfig`、`.gitignore`、`.dockerignore` | 编辑器、Git 与镜像构建上下文规则 |

延伸阅读:[检查](checks.zh.md) · [Lint 策略](lint-policy.zh.md) · [发布](release.zh.md)
