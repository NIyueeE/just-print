# Just Print

[![CI](https://github.com/NIyueeE/just-print/actions/workflows/ci.yml/badge.svg)](https://github.com/NIyueeE/just-print/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A printer web service container built with Rust + Preact: the image bundles
CUPS, headless LibreOffice and fonts, converts uploaded documents to PDF and
hands them to CUPS for printing. Supports 172 formats including common office
documents, images, web pages and plain text, plus IPP Everywhere, USB and
network printers. Linux only; ships as a single OCI image compatible with
Docker and Podman.

## Features

- Single image delivery: backend, frontend, CUPS, LibreOffice and fonts in one.
- All 172 LibreOffice-readable formats are converted to PDF with online preview.
- Select several files at once, upload them as a batch and print them with one action; each file becomes its own CUPS job, and retrying a partial failure replays the files that already succeeded.
- Printers, queues and job states are managed by CUPS; USB printers are
  auto-queued with model-matched vendor PPDs (HPLIP PCL driver bundled), and
  `JUST_PRINT_USB_OPTIONS` lets you declare installable hardware such as a
  duplexer.
- The backend talks to CUPS over standard IPP/HTTP with no per-request
  subprocesses, and caches printer/job snapshots with a short TTL.
- `POST /api/print` honours the standard `Idempotency-Key` header, so retries do
  not produce duplicate prints and a lost response is reconciled via `job-name`.
- Job list, status and cancel endpoints; upload, preview, print and retry all
  run from the UI.
- A built-in MCP endpoint: Claude Code and Cursor can inspect the device, upload
  a PDF and submit it for printing from the terminal. One connection is bound to
  one printer, file bytes travel through a one-time ticket, and the token never
  enters the model context (see [docs/mcp.md](docs/mcp.md)).
- Markdown prints as rendered documents: headings, code blocks, tables and
  blockquotes are laid out as a document instead of raw source text.
- Bundled Chinese (Noto CJK) and Symbola emoji fonts, so emoji never render as
  tofu boxes.
- The frontend pre-fills print options with common preferences (A4, long-edge
  duplex, the printer's default resolution) and asks for confirmation before printing.
- Bearer token access with enforced strength, optional rotation and read-only
  tokens, failed-auth throttling and audit logging; the service refuses to
  start without a valid token (fail-closed); security headers and CSP are on by
  default.
- `/healthz` liveness, `/readyz` readiness and `/api/metrics` Prometheus metrics.
- Gruvbox-themed frontend with upload, preview, controls and job states, plus
  dark/light themes and full keyboard operation. The layout adapts to phone
  portrait and landscape, foldables and display cutouts.
- Strict frontend checks matched to the Rust lint policy: TypeScript strict
  mode, type-aware ESLint (`strictTypeChecked` + `stylisticTypeChecked`),
  `jsx-a11y` strict, Prettier and Vitest.

## Quick start

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"

docker run -d --name just-print -p 127.0.0.1:8080:8080 \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

For Podman, replace `docker` with `podman`. More deployment options are in
[docs/deployment.md](docs/deployment.md):

The example binds the container to loopback. Put a TLS reverse proxy in front
before exposing it beyond the host; never publish plain HTTP directly to an
untrusted network. For direct LAN access without a proxy, bind `0.0.0.0:8080`
explicitly and firewall it to trusted clients.

- Compose: `docker compose -f examples/compose.yaml up -d`
- Podman Quadlet: [examples/just-print.container](examples/just-print.container)
- Build and smoke-test locally: `just image`

## Supported formats

Uploaded formats are converted to PDF before being submitted to CUPS; CUPS
decides the final printer language based on the driver / PPD. The full
extension list is in [docs/api.md](docs/api.md).

## Documentation

| Document | Content |
|----------|---------|
| [Web API](docs/api.md) | HTTP contract, errors, idempotency and uploads |
| [MCP](docs/mcp.md) | terminal-first MCP endpoint and one-time tickets |
| [Deployment](docs/deployment.md) | image, Compose, Quadlet, environment and printer setup |
| [Architecture](docs/architecture.md) | backend structure, IPP integration and failure semantics |
| [Development](docs/development.md) | local commands, hooks, CI, browser conventions and visual checks |
| [Checks](docs/checks.md) | gate layers, docs-only path, CI and scheduled security |
| [Lint policy](docs/lint-policy.md) | every lint and its level, waiver rules |
| [Release](docs/release.md) | tag review, GHCR image, SBOM, attestations and test builds |
| [Project structure](docs/structure.md) | what every file in this repository is for |
| [HANDOFF.md](HANDOFF.md) | agent handoff: current state, decisions, open threads |
| [CONTRIBUTING.md](CONTRIBUTING.md) | how to contribute |
| [SECURITY.md](SECURITY.md) | reporting vulnerabilities |
| [AGENTS.md](AGENTS.md) | rules for AI coding agents (and humans) |
| [CHANGELOG.md](CHANGELOG.md) | release notes and release history |

Every page under `docs/` has a `*.zh.md` 简体中文 counterpart; the README pair
is mirrored too. Repository meta files (`AGENTS.md`, `HANDOFF.md`,
`CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`) are English-only.

## Development

The backend is a Rust 2024 edition service; `rust-toolchain.toml` declares
`channel = "stable"` with clippy and rustfmt. The frontend is Preact + Vite +
TypeScript under `frontend/`.

```bash
git clone https://github.com/NIyueeE/just-print.git
cd just-print

# one-time setup per clone: activate hooks + install missing cargo tools
just setup   # runs git config core.hooksPath githooks

# run the full local check chain (pre-commit + pre-push)
just check

# build and smoke-test the runtime image locally
just image
```

Commits run the fast gates (format, secrets, machete, docs, clippy); pushes run
`just verify` and `just deps`. Releases are tag-driven: `just tag` reviews the
release state, and pushing the tag builds and publishes the GHCR image, SBOM
and attestations with notes extracted from `CHANGELOG.md`. See
[Checks](docs/checks.md) and [Release](docs/release.md).

## Contributing

PRs are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Distributed under the MIT license. See [`LICENSE`](LICENSE) for details.

© 2026 NIyueeE (100502009+NIyueeE@users.noreply.github.com)
