# Just Print — Web API v1

> English | [简体中文](api.zh.md)

Related documents: [Deployment guide](deployment.md) ·
[Architecture](architecture.md) · [Local development](development.md)

There are two exceptions: `POST /uploads/{ticket}` authenticates with a
one-time ticket (see the end of this page), and `/mcp` is the MCP endpoint,
which still requires the same Bearer token plus the device header (see
[MCP integration](mcp.md)).

Except for `/healthz`, `/readyz` and the static frontend, every endpoint lives
under `/api` and requires `Authorization: Bearer <token>`
(`JUST_PRINT_TOKEN` for full access). `JUST_PRINT_PREVIOUS_TOKEN` is accepted
as full access during rotation, and `JUST_PRINT_READ_TOKEN` is accepted only
for `GET`/`HEAD` under `/api`. All tokens must be at least 32 visible ASCII
characters and distinct; when the required token is missing or any configured
token is invalid the service refuses to start (fail-closed). A missing or wrong
token returns `401` with `WWW-Authenticate: Bearer`; a valid token without the
required scope returns `403 forbidden`. After 20 failed authentication attempts
from the same peer IP within 60 seconds, further failed attempts return `429
too_many_requests` with `Retry-After`; a valid token is still accepted during
the window. Unknown `/api` paths return the unified `404 not_found` JSON
envelope instead of falling through to the frontend.

All `/api`, `/mcp` and `/uploads/{ticket}` responses carry
`Cache-Control: no-store`; every response carries
`X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
`X-Frame-Options: DENY`, `Content-Security-Policy` and `Permissions-Policy`.
Every response has an `x-request-id` (a client-supplied header of the same name
is propagated). `/api`, `/mcp` and ticket uploads share the same request
timeout, request metrics and tracing context.

## Common error format

Every error response is JSON:

```json
{
  "error": {
    "code": "not_found",
    "message": "Job does not exist or has expired"
  }
}
```

Error codes:

| code | HTTP | Meaning |
| --- | --- | --- |
| `unauthorized` | 401 | Missing or wrong Bearer token |
| `forbidden` | 403 | Valid token lacks permission (for example a read-only token on a write or MCP) |
| `too_many_requests` | 429 | Too many failed authentication attempts from this peer; includes `Retry-After` |
| `invalid_ticket` | 401 | Upload ticket is invalid, expired or already used |
| `bad_request` | 400 | Invalid request body or parameters |
| `not_found` | 404 | File, printer or job does not exist |
| `unsupported_media_type` | 415 | Upload format is not in the supported list |
| `payload_too_large` | 413 | Upload exceeds the size limit |
| `conversion_failed` | 422 | LibreOffice conversion failed |
| `printer_unavailable` | 409 | Printer is stopped or rejected the job |
| `conflict` | 409 | Resource-state conflict (file is being printed/previewed) |
| `idempotency_conflict` | 409 | Idempotency key is in progress or was used for a different request; includes `Retry-After` |
| `invalid_controls` | 400 | An option is not a valid value in the printer's option catalog |
| `bad_gateway` | 502 | CUPS returned a response that cannot be handled |
| `service_unavailable` | 503 | CUPS is temporarily unreachable or busy; includes `Retry-After` |
| `gateway_timeout` | 504 | CUPS timed out; includes `Retry-After` |
| `internal` | 500 | Other internal error |

## Health checks and readiness

- `GET /healthz` — liveness probe, always returns `200 ok` (does not depend on CUPS).
- `GET /readyz` — readiness probe, queries CUPS over IPP; `200 ready` on success,
  `503 cups unavailable` on failure. The result is cached for up to 1 second so
  unauthenticated probe bursts do not repeatedly query CUPS.
- `GET /api/metrics` — Prometheus text metrics (requires the token).
- `GET /api/auth` — returns the presented token's scope:
  `{"scope":"full"}` or `{"scope":"read"}`.

## POST /api/files

`multipart/form-data` with the field name `file`, up to 64 MiB (adjustable via
`JUST_PRINT_MAX_UPLOAD_BYTES`; a file exactly at the limit is accepted). The
request body is streamed to disk rather than buffered in memory (Markdown
rendering is the exception, because it needs the whole file); concurrent
uploads are limited by `JUST_PRINT_UPLOAD_SLOTS`. Formats that need conversion
acquire a conversion slot before writing to disk, so queued requests leave no
source files in the temporary directory.

Supported extensions match the `IMPORT` filters registered by the image's
LibreOffice, plus Markdown and plain text. The complete list is returned by
`GET /api/formats`; clients do not hard-code it. `.pdf` passes through after
checking the `%PDF-` magic; `.md` is rendered to print-styled HTML first (raw
HTML is always escaped) and then converted; other formats are converted to PDF
by the bundled LibreOffice.

Success (`201 Created`):

```json
{
  "id": "9f1c0b7a4e2d4f0f9c3b6a1d2e4f5a6b",
  "name": "report.docx",
  "size": 12345
}
```

Failures: `400` (missing file field or empty file), `413` (size limit),
`415` (unsupported format), `422` (conversion failed), `503` (upload/conversion
channel busy, or converted temporary files reached
`JUST_PRINT_MAX_TEMP_BYTES`).

## GET /api/files/{id}

Streams the converted PDF (with `Content-Length`), `Content-Type:
application/pdf`, `Content-Disposition: inline; filename="preview.pdf"`. A
missing or expired file returns `404`.

## DELETE /api/files/{id}

Deletes an uploaded file that is not referenced by a print or preview; `204` on
success, `404` when the file does not exist, `409 conflict` while it is
referenced.

## GET /api/formats

Success (`200`):

```json
{
  "extensions": ["pdf", "docx", "md", "..."],
  "max_upload_bytes": 67108864
}
```

## GET /api/printers

The optional query parameter `refresh=true` skips the server cache (default
cache 10 seconds, so frontend polling does not become a CUPS request storm).

Success (`200`):

```json
{
  "printers": [
    {
      "id": "CUPS-PDF",
      "name": "CUPS-PDF Printer",
      "state": "idle",
      "accepting_jobs": true,
      "make_and_model": "CUPS-PDF",
      "location": null,
      "options_error": null,
      "options": {
        "media": {
          "kind": "keyword",
          "default": "iso_a4_210x297mm",
          "values": ["iso_a4_210x297mm", "na_letter_8.5x11in"]
        },
        "sides": {
          "kind": "keyword",
          "default": "one-sided",
          "values": ["one-sided", "two-sided-long-edge", "two-sided-short-edge"]
        },
        "print-quality": {
          "kind": "enum",
          "default": "normal",
          "values": [
            { "value": 3, "name": "draft" },
            { "value": 4, "name": "normal" },
            { "value": 5, "name": "high" }
          ]
        },
        "printer-resolution": {
          "kind": "resolution",
          "default": "600x600dpi",
          "values": [
            { "cross_feed": 300, "feed": 300, "units": 3, "label": "300x300dpi" },
            { "cross_feed": 600, "feed": 600, "units": 3, "label": "600x600dpi" }
          ]
        },
        "copies": { "kind": "integer", "default": "1", "min": 1, "max": 999 },
        "number-up": { "kind": "integer_choices", "default": "1", "values": [1, 2, 4, 6, 9, 16] }
      }
    }
  ]
}
```

- `id` is the CUPS printer name and the `printer_id` used when submitting a job.
- `state`: `idle` / `printing` / `stopped` / `disabled` (from IPP
  `printer-state` and `printer-is-accepting-jobs`).
- `options` keys use standard IPP `job-*` attribute names; `kind` determines
  the frontend control type and the IPP value encoding on submission. A
  non-null `options_error` means the printer's option catalog could not be read
  (degraded to empty).
- When a printer has no available options, `options` is an empty object.
- When CUPS has no printers, the response is `200 {"printers":[]}`, not an error.

## POST /api/print

Request body:

```json
{
  "file_id": "9f1c0b7a4e2d4f0f9c3b6a1d2e4f5a6b",
  "printer_id": "CUPS-PDF",
  "options": {
    "media": "iso_a4_210x297mm",
    "sides": "two-sided-long-edge",
    "copies": "2"
  }
}
```

`options` is optional; when present, every key must come from the option
catalog returned by `/api/printers` and every value must be valid for that
option, otherwise `400 invalid_controls`.

The request body limit is 64 KiB; exceeding it returns `413 payload_too_large`.

One request submits one file. The web UI's batch print calls this endpoint once
per file and generates an independent `Idempotency-Key` for each file; when part
of a batch fails, retrying sends the same keys for the files that already
succeeded, and the server replays the original jobs without printing twice.

### Idempotency

Printing has physical side effects, so clients are **strongly encouraged** to
send the standard `Idempotency-Key` header (a UUID is recommended):

- The same key + payload produces only one CUPS job during the retention window
  (default 10 minutes, `JUST_PRINT_IDEMPOTENCY_TTL_SECS`); later requests replay
  the first response with `Idempotency-Replayed: true`. At most 1024 keys are
  kept; when full, the oldest completed entries are evicted, and a request with
  an evicted key is treated as a new submission.
- The same key + a different payload returns `409 idempotency_conflict`.
- The same key + the same payload while the first request is still in progress:
  the server waits up to `JUST_PRINT_IDEMPOTENCY_WAIT_SECS` (default 15 seconds)
  for it to finish. If the first request succeeds, the result is replayed (also
  with `Idempotency-Replayed: true`); if it fails, this request takes over the
  retry. Only a wait timeout returns `409 idempotency_conflict` with
  `Retry-After: 1`.
- **A client disconnect does not lose the submission**: after `Print-Job` has
  been accepted, even if the connection drops (browser timeout, long-lived page
  losing its connection, tab closed), the server finishes the submission and
  stores the result under the idempotency key. Later retries with the same key
  replay the same CUPS job, without duplicate printing or endless conflicts.
- When submission times out, the connection fails or the response cannot be
  parsed (the job may already exist), the server finds the created job in CUPS
  through the unique marker written into `job-name`, avoiding duplicate prints.
- If the reconciliation query itself fails (under CUPS overload both fail
  together), the idempotency key is not abandoned: later requests with the same
  key first reconcile with the original marker and resubmit only after
  confirming that CUPS has no matching job. During this period the response is
  `502` / `503` / `504`; retry with the same key as described above.
- Without the header, every request creates a new job.

Success (`202 Accepted`):

```json
{
  "job_id": "CUPS-PDF-8",
  "printer_id": "CUPS-PDF",
  "status": "queued",
  "created_at_ms": 1783173600000,
  "file_name": "report.pdf"
}
```

`job_id` is the application-level job id, in the form `<printer>-<CUPS job
number>`.

Failures: `404 not_found` (file or printer does not exist),
`400 invalid_controls`, `409 printer_unavailable` / `409 idempotency_conflict`,
`503` (CUPS unavailable), `504` (CUPS timeout).

## GET /api/jobs

Query parameters: `limit` (1–200, default 50), `active` (`true` returns only
queued/printing jobs), `printer_id` (only jobs for that CUPS printer, optional).
Filtering happens before `limit`, so historical jobs from other printers cannot
hide jobs from the target device.

Success (`200`):

```json
{
  "jobs": [
    {
      "id": "CUPS-PDF-8",
      "printer_id": "CUPS-PDF",
      "name": "[1a2b3c4d] report.pdf",
      "file_id": "9f1c0b7a4e2d4f0f9c3b6a1d2e4f5a6b",
      "file_name": "report.pdf",
      "status": "printing",
      "error": null,
      "created_at_ms": 1783173600000,
      "options": { "media": "iso_a4_210x297mm" }
    }
  ]
}
```

`status` is `queued` / `printing` / `completed` / `failed` / `canceled`; it is
`null` when CUPS has already cleaned the job up. `file_id` / `file_name` /
`options` come from the application-level registry and may be missing after a
restart (the jobs themselves remain in CUPS). After a job is canceled, its
metadata is kept until the TTL (default 24 hours), so a page refresh still shows
the canceled state and the file link needed to reprint.

## GET /api/jobs/{id}

`{id}` uses the `<printer>-<job>` form; a bare numeric job number is accepted
only when it matches exactly one entry in the registry, otherwise `400` (job
numbers can repeat across printers).

Success (`200`): returns a single `JobView` (same structure as above). If CUPS
has already cleaned the job from its spool, returns `404`.

## DELETE /api/jobs/{id}

Cancels a job. `204` on success; `404` when the job does not exist; CUPS
rejecting the cancel returns `409`/`502`.

## POST /uploads/{ticket}

The terminal upload path for MCP. It does **not** require a Bearer token: the
ticket itself is the capability, issued by the MCP tool `create_upload_ticket`,
single-use, expires after 5 minutes and can create only one file.

The request body is **raw file bytes** (not multipart); use `--data-binary`
(`-d` strips newlines and corrupts the PDF):

```bash
curl -sS -X POST --data-binary @report.pdf 'http://host:8080/uploads/<ticket>'
```

Only PDFs are accepted (the `%PDF-` magic is checked). Success `201`:

```json
{ "id": "733d6aaf...", "name": "report.pdf", "size": 482913 }
```

Failures: `401 invalid_ticket` (ticket invalid, expired or already used), `413`
(over the limit), `415` (not a PDF; convert it first).

## /mcp

MCP (Model Context Protocol) endpoint. It requires the same
`Authorization: Bearer` token as `/api`, but only a full-access token: a
read-only token returns `403 forbidden`. It also requires the
`X-Just-Print-Device` header (CUPS queue name); missing or invalid values
return `400`. Both `2026-07-28` (stateless, per-request `_meta`) and
`2025-11-25` (`initialize` handshake) protocol versions are supported.

The tool list, upload flow and error codes are in
[MCP integration](mcp.md).
