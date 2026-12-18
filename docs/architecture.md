# Architecture and implementation

> English | [简体中文](architecture.zh.md)

## Overall architecture

```mermaid
flowchart LR
    FE[Preact frontend] -->|upload / options / job polling| API[Web API]
    API -->|document conversion| CVT[LibreOffice · soffice subprocess]
    API -->|IPP over HTTP| CUPS[CUPS]
    CUPS -->|usb / ipp / socket / lpd backends| PRINTER[Printer]
```

| Layer | Responsibility |
| --- | --- |
| Web API | Uploads and temporary storage, LibreOffice-to-PDF conversion, printer and option enumeration, idempotent print submission, job query/cancel, Bearer auth, metrics |
| CUPS | Printer discovery and configuration, filtering, queue scheduling, backend transport, job state |
| Frontend | File upload, preview, IPP option controls, job state, cancel/reprint |

## Directory structure

```text
just-print/
├── Cargo.toml            # Rust backend: axum + tokio + tower-http + ipp
├── src/
│   ├── main.rs           # entry: config, state, background cleanup, HTTP server
│   ├── api/              # Web API
│   │   ├── mod.rs        # router assembly, security headers
│   │   ├── auth.rs       # constant-time Bearer check
│   │   ├── middleware.rs # request id/tracing span, metrics, timeout
│   │   ├── files.rs      # streaming upload, PDF preview, delete
│   │   ├── formats.rs    # supported extensions (single source for UI and API)
│   │   ├── printers.rs   # printers and option catalog
│   │   ├── print.rs      # idempotent print submission + failure reconciliation
│   │   ├── jobs.rs       # job list/query/cancel
│   │   └── health.rs     # /healthz, /readyz, /api/metrics
│   ├── cups/             # CUPS integration (standard IPP over HTTP)
│   │   ├── mod.rs        # CupsClient: enumerate/options/submit/query/cancel + caches
│   │   └── options.rs    # extract IPP option catalog and encode job attributes
│   ├── mcp/              # MCP endpoint: one device per connection
│   │   ├── mod.rs        # /mcp route, device header, transport config
│   │   ├── backend.rs    # tools call the /api routes internally + error mapping
│   │   └── tools.rs      # seven atomic tools
│   ├── config.rs         # environment config and fail-closed validation
│   ├── conversion.rs     # LibreOffice document-to-PDF conversion
│   ├── idempotency.rs    # Idempotency-Key store
│   ├── jobs.rs           # application-level job registry
│   ├── metrics.rs        # Prometheus metrics registry
│   ├── store.rs          # temporary-file reference counting + TTL
│   ├── tickets.rs        # one-time upload tickets (terminal curl path)
│   ├── ids.rs            # CSPRNG id generation
│   ├── error.rs          # unified error envelope and status mapping
│   └── state.rs          # AppState and temporary directory
├── frontend/             # Preact + Vite + TypeScript frontend
├── docs/                 # bilingual API, architecture, deployment, development,
│                         # checks, lint policy, release and structure docs
├── Containerfile         # multi-stage image build
├── container/entrypoint.sh
├── examples/             # compose / Quadlet / env examples
├── githooks/             # local commit, push, tag and docs/secret gates
├── .github/actions/      # shared Rust setup and gate composite actions
├── .github/workflows/    # CI, release, test builds and scheduled security
└── CHANGELOG.md          # release-notes source
```

## Print backend: standard IPP over HTTP

- The backend talks to CUPS directly through the `ipp` crate using RFC 8011
  operations: `CUPS-Get-Printers` (enumeration), `Get-Printer-Attributes`
  (options), `Print-Job` (submission), `Get-Job-Attributes` / `Get-Jobs`
  (queries) and `Cancel-Job` (cancel). The application never forks `lp` /
  `lpstat` / `lpoptions` / `ipptool` subprocesses.
- Print options are read directly from IPP `*-supported` / `*-default`
  attributes (`media`, `sides`, `print-color-mode`, `print-quality`,
  `printer-resolution`, `copies`, `number-up`, `media-type`, `output-bin`,
  `orientation-requested`, `finishings`) and encoded as `Print-Job` template
  attributes, not PPD / `lpoptions` names.
- Resolution also sends a CUPS-compatible attribute: cupsd serializes IPP
  `printer-resolution` as `1200x1200dpi` for filters, while libcups's
  `cupsMarkOptions()` matches the value against PPD choice names (usually
  `1200dpi`), so the standard attribute is silently ignored and resolution
  falls back to the PPD default. The backend therefore adds a PPD-style
  attribute with the same value, `Resolution=<N>dpi`
  (`src/cups/options.rs`): PPD queues honor it, other queues ignore it as an
  unknown attribute.
- Printer snapshots have a 10-second TTL cache with singleflight refresh; job
  states have a 2-second TTL cache. Frontend polling therefore does not become
  a CUPS request storm. Active-job polling asks CUPS only for
  `which-jobs=not-completed` and `my-jobs=true`; history is not repeatedly
  transferred and parsed on every 3-second poll.
- The frontend defaults to the printer-reported resolution instead of forcing
  the highest setting. The highest setting significantly increases per-page
  rasterization in the CUPS filter chain and appears as long waits between
  pages on weak CPUs.
- Queues are created by the entrypoint: the image bundles the HPLIP PCL driver
  (`printer-driver-hpcups`), and USB printers prefer a vendor PPD by model,
  falling back to generic PCL when none is found. Hardware-related installable
  options (such as a duplexer) are declared through
  `JUST_PRINT_USB_OPTIONS`; capabilities still come from IPP attributes reported
  by CUPS.
- IPP timeouts, connection errors and protocol errors map to
  `503 service_unavailable` / `504 gateway_timeout` / `502 bad_gateway`, not a
  generic 500. RFC 8011 "try again" status codes such as `server-error-busy`
  also map to `503`.

## Frontend state

- `frontend/src/state.ts` owns one reducer-backed external store. Components
  subscribe through `useAppStateSelector`, so printer/job polling and upload
  progress only re-render the subscribers whose selected value changed.
  Identical poll results keep the previous state object, avoiding a full tree
  render every 3–5 seconds. `useAppState()` remains as a whole-state test and
  compatibility helper.

## Idempotency and failure semantics

- `POST /api/print` supports the standard `Idempotency-Key`: key → fingerprint
  → response triple is kept in memory (default 10 minutes, capacity 1024). The
  same key and payload replay the response with `Idempotency-Replayed`; reuse
  with a different payload returns `409`.
- Repeated requests with the same key and payload (client timeout retry, a
  long-lived page losing its connection, a manual retry) wait for the in-flight
  request by default: success replays the result, failure takes over the retry,
  and only the wait timeout (`JUST_PRINT_IDEMPOTENCY_WAIT_SECS`, default 15
  seconds) returns `409` + `Retry-After`. Returning a conflict immediately
  would make the user unable to submit for the rest of the key's TTL.
- Print submission runs in a detached task whose lifetime is independent of the
  client connection: a disconnect does not cancel an accepted `Print-Job`, and
  the idempotency key still reaches a terminal state (completed/success,
  abandoned/failure, or unknown result).
- On submission, a short idempotency marker is written at the start of the IPP
  `job-name` (`[xxxxxxxx] <filename>`, truncated to 255 bytes while keeping the
  marker). When `Print-Job` times out, the connection fails or the response
  cannot be parsed (the job may already exist), the backend reconciles with
  `Get-Jobs` by that marker: if found, it replays the job; only after
  confirming no job exists may it retry; if the reconciliation query itself
  fails, the key stays "unknown result" and a same-key retry reconciles first
  instead of resubmitting directly.
- The application does no automatic retries; a manual retry reuses the same
  idempotency key (the frontend keeps the key stable).
- The web UI can select multiple files at once: the upload queue runs 2 at a
  time (matching the default conversion slots), and once all are ready they
  are submitted from one confirmation dialog. Each file calls
  `POST /api/print` separately with its own idempotency key and becomes its
  own CUPS job. When part of a batch fails, the dialog stays open and retries
  reuse the original keys: succeeded files are replayed by the server, and only
  failed files are resubmitted.
- Queues are managed by CUPS; when a printer is offline, jobs queue or wait
  according to CUPS policy. Cancellation uses `DELETE /api/jobs/{id}`.
- Uploaded files live in `/tmp/just-print` inside the container, with reference
  counting + TTL cleanup and limits on `JUST_PRINT_MAX_TEMP_BYTES` and entry
  count (16384); preview references are held until the response stream ends.
  Uploads that need conversion acquire a conversion slot before writing to
  disk, so queued requests leave no source files. Interrupted uploads (client
  disconnect, request timeout) delete partial files in place through the
  upload guard; conversion RAII guards reclaim LibreOffice profiles,
  intermediate HTML and partial PDFs; the background cleanup task also
  reclaims unregistered leftovers by mtime. Temporary files are lost on
  restart, while jobs already accepted by CUPS remain in its spool.
- On shutdown, HTTP intake stops first, then the service waits up to
  `JUST_PRINT_SHUTDOWN_TIMEOUT_SECS` for accepted print submissions whose
  clients disconnected to finish idempotent reconciliation, avoiding unknown
  results during rolling updates.

## Document conversion

- The image bundles LibreOffice components, `fonts-noto-cjk`,
  `fonts-liberation`, `fonts-symbola` and `poppler-utils`.
- `.pdf` passes through unchanged after checking the `%PDF-` magic.
- `.md` is rendered to print-styled HTML with `pulldown-cmark` (raw HTML is
  always escaped) and then handed to LibreOffice; to work around LibreOffice's
  HTML importer swallowing the first paragraph, the renderer prepends an
  invisible placeholder paragraph before the first paragraph/heading.
- Other formats convert through `soffice --headless --convert-to pdf`; a
  semaphore limits concurrency (`JUST_PRINT_CONVERSION_SLOTS`, default 2) and
  each conversion times out after `JUST_PRINT_CONVERSION_TIMEOUT_SECS` (default
  120 seconds).
- Each conversion process uses its own `UserInstallation` directory so parallel
  instances do not contend for the configuration lock.

## Observability

- Every request — `/api`, `/mcp`, ticket uploads and health checks — has an
  `x-request-id` (propagated when supplied) and a tracing span carrying that
  id; print submissions write an audit log (request id, job id, printer,
  filename, options).
- `/api/metrics` exposes Prometheus metrics: HTTP/MCP request counts and
  latency histograms, IPP operation counts, readiness probe results,
  upload/conversion/print outcome counts, upload file count and bytes, job
  registry entries, MCP device cache size, live ticket count and in-flight
  print submissions.
- `/healthz` is the liveness probe; `/readyz` actually queries CUPS.

## Security design

- Access relies only on the shared token `JUST_PRINT_TOKEN` (constant-time
  comparison, case-insensitive scheme); no sessions or cookies.
- The frontend keeps the token in `sessionStorage`, never in the URL; PDF
  previews use blob URLs so the token never enters a query string.
- Every response carries `nosniff`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY` and CSP; `/api` responses are `no-store`.
- File ids use CSPRNG (UUID v4).
- Transport security is handled by the cloud gateway / reverse proxy; the
  backend serves plain HTTP.
- Strict lints: `unsafe_code`, `panic`, `unwrap_used` and `indexing_slicing`
  are denied, clippy `pedantic` is fully denied, and `missing_docs` is denied.

## Known limitations

- Linux only; the container is the only delivery and deployment form.
- Only extensions listed by `GET /api/formats` are supported; others return
  `415`.
- Printer compatibility depends on the CUPS backend, driver and PPD; older
  printers without IPP Everywhere or a usable PPD may expose no controls or
  only raw printing.
- Idempotency keys, the job registry and uploaded files live in memory or the
  temporary directory and are lost on restart; jobs in CUPS remain queryable.
- CUPS and its dependencies significantly increase image size and add daemons
  such as cupsd, D-Bus and Avahi.
- LAN printer auto-discovery depends on mDNS / Avahi configuration inside the
  container.
- Duplex on PCL-XL queues depends on upstream Ghostscript's page-side marking:
  Debian 12's Ghostscript 10.0.0 rounds the page count up and marks pages from
  page 2 onward as front sides (showing as duplex selected but single-sided
  output). Since v0.3.7 the image uses Debian 13 (10.05.1) and no longer
  triggers it. Environments still on old images should upgrade rather than add
  a post-processing filter.
