# Just Print

![CI](https://github.com/NIyueeE/just-print/actions/workflows/ci.yml/badge.svg)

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
- Bearer single-token access; the service refuses to start without a token
  (fail-closed); security headers and CSP are on by default.
- `/healthz` liveness, `/readyz` readiness and `/api/metrics` Prometheus metrics.
- Gruvbox-themed frontend with upload, preview, controls and job states, plus
  dark/light themes and full keyboard operation. The layout adapts to phone
  portrait and landscape, foldables and display cutouts.

## Quick start

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"

docker run -d --name just-print -p 8080:8080 \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

For Podman, replace `docker` with `podman`. More deployment options in
[docs/deployment.md](docs/deployment.md):

- Compose: `docker compose -f examples/compose.yaml up -d`
- Podman Quadlet: [examples/just-print.container](examples/just-print.container)
- Build locally: `just container`

## Supported formats

Uploaded formats are converted to PDF before being submitted to CUPS; CUPS
decides the final printer language based on the driver / PPD. The full
extension list is in [docs/api.md](docs/api.md).

## Documentation

- [Web API v1](docs/api.md)
- [MCP integration](docs/mcp.md)
- [Deployment guide](docs/deployment.md)
- [Architecture](docs/architecture.md)
- [Local development](docs/development.md)

## License

[MIT](LICENSE)
