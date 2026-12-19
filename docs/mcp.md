# MCP integration

> English | [简体中文](mcp.zh.md)

[MCP](https://modelcontextprotocol.io) lets terminal agents such as Claude Code
and Cursor call tools directly. Just Print includes an MCP endpoint in the
container: agents can inspect the device, upload a PDF, submit a print job and
follow job state.

Related documents: [Web API](api.md) · [Deployment guide](deployment.md) ·
[Architecture](architecture.md)

## Why upload takes a detour

Web upload feels natural because the **browser** runs on your machine: it
reads the file, sends a POST and the bytes go straight to the server.

MCP has no browser. Tool arguments are model-generated text; if the upload tool
accepted file content, the model would have to write every byte of the PDF
into the conversation — a 1 MB PDF is roughly 340k tokens, and retyping it
would corrupt the content.

So the control plane and the data plane are separate:

- **Control plane** over MCP: inspect the device, submit jobs, manage jobs.
- **Data plane** over the terminal: the agent runs one `curl` command and
  pushes the file from disk straight to the server.

The terminal is the browser of the MCP world. Nothing extra needs to be
installed — the agent only needs a shell.

## Configuration

The configuration has two explicit fields: the token and the device.

```json
{
  "mcpServers": {
    "just-print-office": {
      "url": "http://192.168.1.10:8080/mcp",
      "headers": {
        "Authorization": "Bearer <JUST_PRINT_TOKEN>",
        "X-Just-Print-Device": "office"
      }
    }
  }
}
```

Add it from the Claude Code command line:

```bash
claude mcp add --transport http just-print-office \
  http://192.168.1.10:8080/mcp \
  --header "Authorization: Bearer <token>" \
  --header "X-Just-Print-Device: office"
```

`X-Just-Print-Device` is a CUPS queue name and must be an `id` returned by
`GET /api/printers`; it accepts only letters, digits, dots, underscores and
hyphens, up to 64 bytes. A missing or invalid header returns `400`. To target a
second printer, add another entry — one connection maps to one device, so the
model can neither see other queues nor change the target.

When the service sits behind a reverse proxy or TLS gateway, set
`JUST_PRINT_PUBLIC_BASE_URL=https://print.example.com`. MCP uses it to generate
upload URLs and does not trust the client-spoofable `X-Forwarded-Proto`;
without it, an `http://` URL is derived only from a strictly validated `Host`.

The token appears only in HTTP headers, never in the model context or in
generated command lines.

## Tools

| Tool | Parameters | Purpose | Side effect |
| --- | --- | --- | --- |
| `get_device` | — | Device state and IPP option catalog | None |
| `create_upload_ticket` | `filename` | Issue a one-time upload ticket and return an executable curl command | None |
| `print_document` | `file_id`, `options?` | Submit a print job | **Prints paper** |
| `list_jobs` | `limit?`, `active?` | Jobs for this device | None |
| `get_job` | `job_id` | One job | None |
| `cancel_job` | `job_id` | Cancel a queued/printing job | Cancels a job |
| `delete_file` | `file_id` | Delete an upload that has not been printed | Deletes a temporary file |

Each tool does one thing: a successful upload does not mean a successful print,
and on failure the model can tell exactly which step stopped.

## Typical flow

The user says “print `~/reports/q3.pdf`”:

1. `get_device` — confirm the device is online and get valid values for
   `sides`, `copies` and other options.
2. `create_upload_ticket({"filename": "q3.pdf"})` — returns:

   ```json
   {
     "upload_url": "http://192.168.1.10:8080/uploads/9f1c0b7a...",
     "curl": "curl -sS --fail-with-body -X POST --data-binary @\"{path}\" -- 'http://192.168.1.10:8080/uploads/9f1c0b7a...'",
     "expires_in_secs": 300
   }
   ```

3. Run it in the terminal (replace `{path}` with the local path; use
   `--data-binary`, because `-d` strips newlines and corrupts the PDF):

   ```bash
   curl -sS --fail-with-body -X POST --data-binary @"$HOME/reports/q3.pdf" \
     -- 'http://192.168.1.10:8080/uploads/9f1c0b7a...'
   # {"id":"733d6aaf...","name":"q3.pdf","size":482913}
   ```

4. `print_document({"file_id": "733d6aaf...", "options": {"sides": "two-sided-long-edge"}})`
5. When progress is needed, `get_job({"job_id": "office-8"})`.

`upload_url` comes from `JUST_PRINT_PUBLIC_BASE_URL` when configured; otherwise
it is derived from a strictly validated authority in the `Host` header. Behind
a reverse proxy or over HTTPS, set the public base URL explicitly, or the
generated upload URL may be an internal address or `http://`.

## Upload tickets

The ticket is the security core of this path:

- **Single use**: redeeming invalidates it; replay returns
  `401 invalid_ticket`.
- **Expires after 5 minutes**: an unused ticket becomes invalid.
- **One capability**: create one PDF file. It cannot print, list jobs or
  delete anything.
- **Not bound to the token**: even if it appears in shell history or logs, the
  worst case is that one extra PDF is created.

The ticket path accepts only PDFs: it checks the `%PDF-` magic on write and
returns `415` for other formats, telling the caller to convert first. Conversion
is the agent's job; server-side LibreOffice conversion still serves only web
uploads.

## Idempotency

Printing has physical side effects, so `print_document` automatically
generates an `Idempotency-Key` (derived from `file_id`, device and options):

- Repeated calls with the same parameters during the retention window (default
  10 minutes) replay the first result with `replayed: true` and **do not print
  twice**. A retry after a network timeout falls into this case.
- To print a second copy, do not call twice; use `options.copies`.
- Uploading again produces a new `file_id`, which is a new logical action.

## Error codes

Tool errors carry the server error code and a self-correcting hint:

| Error | Meaning | What the model should do |
| --- | --- | --- |
| `invalid_ticket` | Ticket expired, already used or missing | Call `create_upload_ticket` again |
| `unsupported_media_type` | Upload is not a PDF | Convert to PDF first |
| `payload_too_large` | Exceeds `JUST_PRINT_MAX_UPLOAD_BYTES` | Compress first |
| `invalid_controls` | Option is not in the option catalog | Call `get_device` for valid values |
| `printer_unavailable` | Printer is stopped or rejected the job | Do not retry; tell the user to check the printer |
| `service_unavailable` / `gateway_timeout` | CUPS temporarily unreachable or busy, with `Retry-After` | Retry with the same parameters |
| `not_found` | File/job missing or expired | Upload again |

## Security

- The endpoint uses the same Bearer tokens as `/api` but requires full access:
  `JUST_PRINT_TOKEN` or the optional rotation token
  `JUST_PRINT_PREVIOUS_TOKEN`. The read-only `JUST_PRINT_READ_TOKEN` returns
  `403 forbidden`. Authentication happens before entering MCP; failed
  authentication attempts are logged and throttled per peer IP.
- The device is selected by the `X-Just-Print-Device` header; each connection
  operates only on that device, and `cancel_job` / `get_job` also verify the
  device prefix of `job_id`.
- Upload URLs come from explicit configuration or a strictly validated `Host`;
  `X-Forwarded-*` is never trusted, and the generated `curl` shell-quotes the
  URL.
- The service enables no CORS, so cross-site requests cannot obtain the token;
  the MCP endpoint therefore has no extra Origin allowlist (reverse-proxy
  domains vary, and an allowlist is easy to misconfigure).
- MCP and the web UI share full-access tokens; keep the service on an internal
  network or behind a TLS gateway, and publish the backend port on loopback.

## Limits

- The agent must be able to run a shell (Claude Code and Cursor agents can;
  GUI-only clients cannot).
- Only PDFs ≤ `JUST_PRINT_MAX_UPLOAD_BYTES` (default 64 MiB) are accepted.
- At most 32 device endpoints are cached. At capacity, idle devices with no
  in-flight requests are reclaimed; only when every device is serving a request
  does it return a retryable `503`, so new devices are never permanently
  rejected.
- Long-idle legacy MCP sessions may be closed when the device cache is
  reclaimed; the client can `initialize` again. The `2026-07-28` stateless
  protocol is unaffected.
