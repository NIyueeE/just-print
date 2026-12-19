# Project structure

> English | [简体中文](structure.zh.md)

| Path | Purpose |
|------|---------|
| `src/main.rs` | Rust service entry point: config, tracing, cleanup task, HTTP server |
| `src/api/` | Web API handlers, middleware, auth, uploads, printers, print, jobs, health |
| `src/cups/` | CUPS integration over standard IPP/HTTP, option catalog and encoding |
| `src/mcp/` | MCP endpoint and its atomic tools |
| `src/conversion.rs` | PDF passthrough, Markdown rendering and LibreOffice conversion |
| `src/store.rs` | In-memory upload store with reference counting and TTL cleanup |
| `src/tickets.rs` | One-time upload tickets for the terminal/MCP data path |
| `src/idempotency.rs` | `Idempotency-Key` store with replay and conflict semantics |
| `src/jobs.rs` | In-memory job metadata registry |
| `src/metrics.rs` | Dependency-free Prometheus registry |
| `src/config.rs` | Environment-variable config and fail-closed validation |
| `src/auth_throttle.rs` | Per-peer failed-authentication window limiter (`429` + `Retry-After`) |
| `src/state.rs` | Shared application state and temporary directory |
| `src/error.rs` | Unified JSON error envelope and CUPS error mapping |
| `src/ids.rs` | CSPRNG id generator |
| `frontend/` | Preact + Vite + TypeScript UI and Vitest tests |
| `Containerfile` | Multi-stage image: Bun frontend build, Rust backend build, Debian runtime with CUPS/LibreOffice |
| `container/entrypoint.sh` | CUPS startup, optional CUPS-PDF, IPP discovery and USB queue setup |
| `container/entrypoint.test.sh` | Pure-logic tests for entrypoint helpers |
| `examples/` | Compose, Quadlet and environment examples |
| `Cargo.toml` | Manifest: package metadata, strict `[lints]`, tuned release profile |
| `Cargo.lock` | Committed lockfile |
| `rust-toolchain.toml` | `channel = "stable"` + clippy/rustfmt components |
| `justfile` | `setup` / `fmt` / `test` / `backend` / `frontend` / `shell` / `verify` / `build-release` / `image` / `deps` / `freshness` / `docs-gate-selfcheck` / `tag-check` / `tag` / `check` |
| `deny.toml` | cargo-deny policy: licenses, bans, advisories and sources |
| `.cargo/audit.toml` | cargo-audit waiver for the upstream unmaintained `chrono` advisory |
| `githooks/pre-commit` | fast gates: fmt, secrets, machete, docs, clippy; docs-only two-gate path |
| `githooks/pre-push` | heavy gates: `just verify` and `just deps`; docs-only path; tag review dispatch |
| `githooks/pre-tag` | release review: tag↔version, `Cargo.lock`, changelog shape, clean tree / absent tag, checklist |
| `githooks/docs-only` | change-set classifier shared by hooks and CI |
| `githooks/check-docs` | docs ↔ code alignment gate: hook commands, lints, recipes, mirrors, CI/release wiring |
| `githooks/check-secrets` | secret scan on staged changes or a commit range in CI |
| `.github/actions/rust-setup/action.yml` | composite setup: Rust toolchain, cache, cargo tools, Bun, optional `just` |
| `.github/actions/rust-gates/action.yml` | composite gates: `just verify` / `build-release` / `deps` / `image` |
| `.github/targets.json` | release and test-build target data: Linux amd64 container image |
| `.github/workflows/ci.yml` | classify; diff secret scan; shared gates; image scan and compose validation; actionlint/shellcheck/check-docs self-test; always-present `full check chain` gate |
| `.github/workflows/release.yml` | tag push (`v*`) → preflight → draft release + SBOM + GHCR image + attestations → protected publish |
| `.github/workflows/test-build.yml` | manual per-commit container image test builds |
| `.github/workflows/security.yml` | weekly/manual `cargo audit`, `cargo deny check`, frontend audit; advisory freshness |
| `.github/dependabot.yml` | weekly grouped actions and cargo dependency updates |
| `.github/ISSUE_TEMPLATE/` | bug report and feature request forms |
| `.github/PULL_REQUEST_TEMPLATE.md` | PR checklist |
| `AGENTS.md` | rules for AI coding agents (and humans) |
| `HANDOFF.md` | agent-facing working state, decisions and open threads |
| `CONTRIBUTING.md` | how to contribute |
| `SECURITY.md` | vulnerability reporting policy |
| `CHANGELOG.md` | release notes source; Keep a Changelog format |
| `LICENSE` | MIT license |
| `README.md` / `README.zh.md` | bilingual landing pages |
| `docs/` | bilingual modular documentation (this directory) |
| `scripts/smoke.sh` | end-to-end container smoke test used by `just image` and CI/release |
| `tests/check-docs.sh` | self-test: a broken docs mirror must fail |
| `.agents/skills/` | project-level skill root; `.gitkeep` keeps the empty directory tracked |
| `.editorconfig`, `.gitignore`, `.dockerignore` | editor, Git and image-build context rules |

See also: [Checks](checks.md) · [Lint policy](lint-policy.md) · [Release](release.md)
