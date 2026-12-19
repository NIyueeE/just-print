# Deployment guide

> English | [简体中文](deployment.zh.md)

## Image

The image is pulled from GitHub Container Registry:

- `ghcr.io/niyueee/just-print:latest`
- after a release tag (`v*`), `ghcr.io/niyueee/just-print:vX.Y.Z` is also available

## Docker / Podman direct run

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"

docker run -d --name just-print -p 127.0.0.1:8080:8080 --stop-timeout 45 \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

These examples publish to loopback only. Front the service with a TLS reverse
proxy before exposing it beyond the host (see [TLS and access control](#tls-and-access-control)).
For direct LAN access without a proxy, bind `0.0.0.0:8080` explicitly and
firewall it to trusted clients; plain HTTP must not cross an untrusted network.

To use a USB printer, map the USB device directory into the container:

```bash
docker run -d --name just-print -p 127.0.0.1:8080:8080 \
  --device /dev/bus/usb:/dev/bus/usb \
  --device /dev/usb:/dev/usb \
  -e JUST_PRINT_TOKEN="$JUST_PRINT_TOKEN" \
  ghcr.io/niyueee/just-print:latest
```

## Compose

```bash
export JUST_PRINT_TOKEN="$(openssl rand -hex 32)"
docker compose -f examples/compose.yaml up -d
podman-compose -f examples/compose.yaml up -d
```

## Podman Quadlet

Deploy as described in the top comment of
[examples/just-print.container](../examples/just-print.container):

```bash
sudo mkdir -p /etc/containers/systemd /etc/just-print
sudo cp examples/just-print.env.example /etc/just-print/just-print.env
sudo chmod 600 /etc/just-print/just-print.env
sudoedit /etc/just-print/just-print.env   # must set JUST_PRINT_TOKEN
sudo cp examples/just-print.container /etc/containers/systemd/
sudo systemctl daemon-reload
sudo systemctl enable --now just-print.service
```

## Environment variables

Only `JUST_PRINT_TOKEN` is required (without it the service refuses to start,
fail-closed); every other variable has a default and **usually does not need to
be set explicitly**. For example, `JUST_PRINT_ADDR`, `JUST_PRINT_WEB_DIR` and
`JUST_PRINT_CUPS_URI` are already set to the defaults below by the image, while
`JUST_PRINT_AUTO_USB=1`, `JUST_PRINT_CUPS_PDF=0` and `JUST_PRINT_DISCOVER_IPP=0`
are defaults in the entrypoint. Repeating them in a unit or compose file is
redundant.

> Put the token in an `EnvironmentFile` (mode 600), not in
> `Environment=JUST_PRINT_TOKEN=...`: the latter appears in `systemctl show` /
> `podman inspect`, and systemd performs **% specifier expansion** on
> `Environment=` (`%%` becomes `%`, so a token containing `%` is silently
> rewritten). `EnvironmentFile` is read literally. Generate the token with
> `openssl rand -hex 32`.

Every token (primary, rotation and read-only) must be at least 32 visible ASCII
characters with no internal whitespace; leading/trailing whitespace is trimmed.
The three values must be distinct, and the service refuses to start when the
required primary token is missing or any configured token fails validation.
Use `JUST_PRINT_PREVIOUS_TOKEN` while rotating clients between tokens, and
`JUST_PRINT_READ_TOKEN` for monitoring clients that only need `GET`/`HEAD`
under `/api` (for example Prometheus scraping `/api/metrics`).

Minimal working Quadlet example:

```ini
[Container]
Image=ghcr.io/niyueee/just-print:latest
PublishPort=127.0.0.1:8080:8080
EnvironmentFile=/etc/just-print/just-print.env   # only JUST_PRINT_TOKEN
Tmpfs=/tmp
```

| Variable | Default | Meaning |
| --- | --- | --- |
| `JUST_PRINT_TOKEN` | none | Required full-access token; at least 32 visible ASCII characters (no internal whitespace). Use at least 32 random bytes; the service refuses to start when unset or invalid (fail-closed) |
| `JUST_PRINT_PREVIOUS_TOKEN` | empty | Optional full-access token accepted during rotation; same strength and character rules, must differ from the primary token |
| `JUST_PRINT_READ_TOKEN` | empty | Optional read-only token: only `GET`/`HEAD` under `/api` (not `/mcp`); same strength and character rules, must differ from the other tokens |
| `JUST_PRINT_ADDR` | `0.0.0.0:8080` | Backend listen address; keep the published port on loopback and terminate TLS at a cloud load balancer / Ingress / reverse proxy |
| `JUST_PRINT_WEB_DIR` | `/usr/share/just-print/web` | Static frontend directory (bundled in the image) |
| `JUST_PRINT_CUPS_URI` | `http://127.0.0.1:631` | CUPS address; `https://` uses IPPS |
| `JUST_PRINT_CUPS_PDF` | `0` | Set to `1` to let the entrypoint add the `CUPS-PDF` debug printer |
| `JUST_PRINT_DISCOVER_IPP` | `0` | Set to `1` to start mDNS/Avahi and add IPP Everywhere printers with `ippfind` |
| `JUST_PRINT_AUTO_USB` | `1` | Enumerate USB printers and create CUPS queues on startup |
| `JUST_PRINT_USB_PPD` | empty | Fixed PPD for automatically added USB printers; empty matches by model (HPLIP PCL driver bundled) |
| `JUST_PRINT_USB_OPTIONS` | empty | Extra PPD options for USB queues (comma- or space-separated `key=value`), used to declare hardware facts such as a duplexer `Option1=True` |
| `JUST_PRINT_PUBLIC_BASE_URL` | empty | Public origin used by MCP to generate upload URLs (for example `https://print.example.com`). Required behind a reverse proxy/HTTPS; only `http(s)://host[:port]` without path or query is allowed |
| `JUST_PRINT_MAX_UPLOAD_BYTES` | `67108864` | Per-file upload limit (bytes; default 64 MiB) |
| `JUST_PRINT_MAX_TEMP_BYTES` | `1073741824` | Total converted-file bytes allowed in the temporary directory (default 1 GiB); new uploads get a retryable 503 at the limit |
| `JUST_PRINT_UPLOAD_SLOTS` | `4` | Concurrent upload limit |
| `JUST_PRINT_CONVERSION_SLOTS` | `2` | Concurrent LibreOffice conversion limit |
| `JUST_PRINT_CONVERSION_TIMEOUT_SECS` | `120` | Per-conversion timeout (seconds) |
| `JUST_PRINT_TEMP_TTL_SECS` | `1800` | Retention for unreferenced temporary files (seconds) |
| `JUST_PRINT_CLEANUP_INTERVAL_SECS` | `60` | Background cleanup interval (seconds) |
| `JUST_PRINT_IPP_TIMEOUT_SECS` | `15` | Per-IPP-request timeout (seconds) |
| `JUST_PRINT_PRINTER_CACHE_SECS` | `10` | Printer snapshot cache duration (seconds) |
| `JUST_PRINT_JOB_CACHE_SECS` | `2` | Job status cache duration (seconds) |
| `JUST_PRINT_IDEMPOTENCY_TTL_SECS` | `600` | Idempotency-key retention (seconds) |
| `JUST_PRINT_IDEMPOTENCY_WAIT_SECS` | `15` | Longest wait for an in-flight request with the same key (seconds); only a timeout returns `409` + `Retry-After` |
| `JUST_PRINT_REQUEST_TIMEOUT_SECS` | `300` | Per-HTTP-request timeout (seconds) |
| `JUST_PRINT_SHUTDOWN_TIMEOUT_SECS` | `30` | Total shutdown budget (seconds): in-flight HTTP connections get at most half, the rest waits for accepted print submissions to finish reconciliation |
| `JUST_PRINT_READY_TIMEOUT_SECS` | `3` | Timeout for `/readyz` to query CUPS (seconds); keep it below the container health check's 5 seconds |
| `RUST_LOG` | `info` | tracing log filter (for example `just_print=debug`) |

Every variable except `JUST_PRINT_TOKEN` can be omitted; the Compose / Quadlet /
env examples under `examples/` keep only the required value and list optional
ones as comments.

The following combinations are validated at startup; the service refuses to
start when they do not hold:

- `JUST_PRINT_IDEMPOTENCY_TTL_SECS` is at least `3 × JUST_PRINT_IPP_TIMEOUT_SECS`,
  so an idempotency key cannot expire during a submission and its failed
  reconciliation.
- `JUST_PRINT_TEMP_TTL_SECS` must be greater than
  `JUST_PRINT_CONVERSION_TIMEOUT_SECS`, so fallback cleanup cannot delete
  intermediate files still being converted.
- `JUST_PRINT_MAX_TEMP_BYTES` must not be smaller than
  `JUST_PRINT_MAX_UPLOAD_BYTES`.
- `JUST_PRINT_PREVIOUS_TOKEN` and `JUST_PRINT_READ_TOKEN` must satisfy the
  same minimum-length/visible-ASCII rules as `JUST_PRINT_TOKEN` and must be
  distinct from the primary token and from each other.

The orchestrator/container runtime stop grace period should exceed
`JUST_PRINT_SHUTDOWN_TIMEOUT_SECS` (default 30 seconds). Docker uses
`--stop-timeout 45`; the Compose example sets `stop_grace_period: 45s`; the
Quadlet example sets `TimeoutStopSec=45`. Otherwise the runtime sends SIGKILL
before HTTP connections close or accepted print submissions finish
reconciliation.

## Printer configuration

CUPS is started inside the container by the entrypoint. Printers can be
configured in any of these ways:

- Auto-discovery: use `ippfind` to find IPP Everywhere printers on the LAN and
  add them with `lpadmin -m everywhere` (requires `JUST_PRINT_DISCOVER_IPP=1`).
- Explicit configuration: mount a custom CUPS configuration, or enter the
  container and use `lpadmin` with a printer URI and PPD, for example
  `lpadmin -p printer -E -v ipp://... -m /path/to/ppd`.
- Debugging: with `JUST_PRINT_CUPS_PDF=1` the entrypoint adds a `CUPS-PDF`
  printer that writes PDFs to `/var/spool/cups-pdf/<user>` inside the container,
  useful in WSL environments without a real printer.
- USB auto-configuration: enabled by default (`JUST_PRINT_AUTO_USB=1`). On
  startup the entrypoint enumerates USB printers with `lpinfo`, builds an
  **IEEE 1284 device-id** from the vendor/model in the USB URI, asks
  `lpinfo -m --device-id` for candidate PPDs, then **validates each line** to
  check that the candidate really belongs to that vendor/model (CUPS's
  device-id filter returns many unrelated PPDs, and taking the first line picks
  the wrong driver). With no trusted candidate it falls back to generic PCL and
  logs a note. It performs **no cross-vendor fuzzy matching by model** (a wrong
  guess prints garbage); use `JUST_PRINT_USB_PPD` to pin a vendor driver.
  Existing queues with the same name are skipped, but `JUST_PRINT_USB_OPTIONS`
  is still applied.
- Manual management: enter the container and manage printers with `lpadmin` /
  `lp` directly.

### How the driver is chosen (and why it cannot be fully automatic)

CUPS has only two legitimate driver paths:

1. **IPP Everywhere / driverless**: when the printer supports IPP (including
   IPP-over-USB), use `-m everywhere`. No vendor driver is needed; the device
   reports its own capabilities (including duplex). LAN discovery with
   `JUST_PRINT_DISCOVER_IPP=1` takes this path.
2. **Traditional PPD**: older USB printers match a PPD by IEEE 1284 device-id.
   Vendor drivers not present in the image (Lenovo, Epson, Canon, and so on)
   **cannot be conjured up**; fall back to the bundled generic PPDs (PCL6 / PCL
   / PostScript) or point `JUST_PRINT_USB_PPD` at a vendor PPD.

So the boundary of automatic driver loading is: devices that describe
themselves (IPP) are fully automatic; devices that only provide a 1284
device-id and whose driver is not in the image need a generic driver or a
manually selected PPD.

For a Lenovo LJ4000D (official specs: PCL6 / BR-Script3, duplex unit included,
no matching Debian package):

```ini
# Generic monochrome PCL6 driver + declare the duplexer installed
Environment=JUST_PRINT_USB_PPD=lsb/usr/cupsfilters/pxlmono.ppd
Environment=JUST_PRINT_USB_OPTIONS=OptionDuplex=True
```

The bundled generic PPDs can be listed inside the container with `lpinfo -m`
(for example `lsb/usr/cupsfilters/pxlmono.ppd`,
`lsb/usr/cupsfilters/pxlcolor.ppd`, `drv:///sample.drv/generpcl.ppd`).

### USB printers and PPD options

`lpoptions -p <queue> -l` lists every PPD option, but **`GET /api/printers`
returns the capabilities CUPS reports over IPP, and the two can disagree**. A
typical example is duplex printing:

```text
$ lpoptions -p MFG-MODEL -l
Duplex/2-Sided Printing: *None DuplexNoTumble DuplexTumble
Option1/Duplexer: *False True
```

In the PPD, duplex is constrained by an **installable option** (`Option1` /
`OptionDuplex`, human name “Duplexer”). When it defaults to `False`, CUPS
detects a conflict while generating `sides-supported`
(`ppdInstallableConflict`) and reports only `one-sided`, so the UI naturally
offers only “one-sided”. Whether the hardware has a duplexer cannot be detected
over USB, so the deployer must declare it:

- The vendor and model declared in the firmware/driver must **both** match
  before that PPD is selected (CUPS's `lpinfo -m --device-id`), so Lenovo and
  similar devices are not misconfigured with an HP driver.
- The image bundles the **HPLIP PCL driver** (`printer-driver-hpcups`); HP
  models can match a vendor PPD by 1284 device-id. HPLIP PPDs do not bind
  Duplex to an installable option and usually report duplex directly.
- If a model's PPD still binds duplex to an installable option, declare it with
  `JUST_PRINT_USB_OPTIONS`:

  ```ini
  Environment=JUST_PRINT_USB_OPTIONS=Option1=True
  ```

  The option name is usually `Option1` for generic PCL PPDs and `OptionDuplex`
  for HPLIP PPDs; separate multiple options with commas. Confirm the actual
  name inside the container with
  `grep -iE 'Installable|UIConstraints' /etc/cups/ppd/<queue>.ppd`.
- To pin the driver completely, use `JUST_PRINT_USB_PPD` (a driver URI or PPD
  file path).
- After changing it, click “Refresh” in the UI (or request
  `GET /api/printers?refresh=true`) to see the new capabilities.

`JUST_PRINT_USB_OPTIONS` has **no fixed list of valid values**: it is passed
through to `lpadmin -o key=value`, so the queue's PPD decides:

- Find available keys/values with `lpoptions -p <queue> -l`; output looks like
  `Keyword/Display name: *default value1 value2` — the key is before `/`, all
  valid values are after `:`, and `*` marks the default. You can also inspect
  the PPD directly:
  `grep -nE '^\*(OpenUI|Default|Option)' /etc/cups/ppd/<queue>.ppd`.
- **Installable options** (generated by ppdc's `Installable` directive) are
  always boolean, with only `False` / `True`: generic PCL PPDs use
  `Option1=False|True` (display name Duplexer), HPLIP PPDs use
  `OptionDuplex=False|True` (display name “Duplexer Installed”).
- Other PPD options can be passed too (such as `InputSlot=Tray2`,
  `PageSize=A4`), but most are job-level defaults; installable options are the
  main ones that unlock hardware capabilities.
- Separate multiple options with commas:
  `JUST_PRINT_USB_OPTIONS=OptionDuplex=True,InputSlot=Tray2`. Values are
  case-sensitive and must match the PPD spelling.
- When a value is wrong: entries without `=` are ignored with a warning; if
  `lpadmin` rejects the option, the entrypoint falls back to creating the queue
  without any options, so a typo never makes the printer disappear.

### Why the resolution option needs no manual configuration

On PPD queues CUPS passes `printer-resolution` values to `cupsMarkOptions()`,
which matches only PPD choice names (usually `<N>dpi`); cupsd itself serializes
`1200x1200dpi`, so the standard attribute is **silently ignored** and the
resolution quietly falls back to the PPD default — `gs` receives `-r600x600`
instead of the selected 1200dpi (behavior in v0.3.5 and earlier).

Since v0.3.6 the backend automatically adds a PPD-style attribute with the same
value, `Resolution=<N>dpi` (see [Architecture](architecture.md)); no extra
deployment configuration is needed. To check inside the container:

```bash
grep 'Ghostscript command line' /var/log/cups/error_log | tail -1   # is -r the selected value?
```

Only printers visible in CUPS appear in `/api/printers`; frontend controls come
directly from the IPP `*-supported` / `*-default` printer attributes, not from
PPD / `lpoptions` names or PJL capability queries.

### Why the copies option may need the PPD flag

In the bundled CUPS 2.4.10 / cups-filters 1.28.x stack, `pdftopdf` uses the PPD
attribute `*cupsManualCopies` to decide whether `copies` is generated by the
filter chain or left to printer hardware. The stock `CUPS-PDF` PPD omits the
flag and the `cups-pdf` backend ignores the copy count, so the entrypoint marks
that debug queue with `*cupsManualCopies: True`. If a custom PPD queue
advertises `copies-supported` but silently prints one copy through a backend
without hardware copy support, check and set the same PPD flag inside the
container:

```bash
grep -n '^\*cupsManualCopies' /etc/cups/ppd/<queue>.ppd
```

Do not set it on a printer that really performs hardware copies; otherwise the
filter chain and the device both generate copies.

### Long delay between pages

Higher resolution means more raster data for each page from the CUPS filters in
the container. With the highest setting (for example 1200dpi), the CPU may not
keep up with the printer and the gap between pages grows. Since v0.5.0 the web
UI defaults to the printer-reported resolution; users can still select a higher
setting manually.

If the gap remains noticeable at the printer's default resolution, compare
one-sided and duplex printing: a gap only in duplex is usually the printer
flipping the sheet or waiting for ink to dry, unrelated to the container. To
tell rendering slowness from device waiting, inspect the filter timestamps of
adjacent pages in `/var/log/cups/error_log` inside the container.

## Observability

- `GET /healthz`: process liveness probe, used by the container `HEALTHCHECK`.
- `GET /readyz`: readiness probe that actually queries CUPS; suitable for
  Ingress/Kubernetes readiness. Results are cached for up to 1 second so
  unauthenticated probe bursts do not repeatedly query CUPS.
- `GET /api/metrics`: Prometheus text metrics (requires the Bearer token; set
  `authorization: { credentials: <token> }` on the scraper).
- Logs are structured `tracing` output; every request carries a `request_id`,
  authentication failures are logged with method, route, peer address and
  reason (never the token), and print submissions write an audit log.

## TLS and access control

- The backend serves plain HTTP; certificates terminate at a cloud gateway
  (ALB / Ingress / Caddy / nginx, and so on), which forwards to the published
  port 8080.
- The Compose, Quadlet and README examples publish the port on
  `127.0.0.1` only. A minimal Caddy front is:

  ```caddyfile
  print.example.com {
    reverse_proxy 127.0.0.1:8080
  }
  ```

  Change the binding to `0.0.0.0` only when a proxy or firewall already
  protects the port.
- When MCP is used behind a reverse proxy, set
  `JUST_PRINT_PUBLIC_BASE_URL=https://<public domain>`. MCP does not trust the
  spoofable `X-Forwarded-Proto`; without the setting it generates only
  `http://` URLs.
- Except for health checks, `/api/*` and `/mcp` requests must carry
  `Authorization: Bearer <token>` (constant-time comparison against every
  configured token). `JUST_PRINT_READ_TOKEN` is limited to `GET`/`HEAD` under
  `/api`; writes and `/mcp` return `403 forbidden`. `GET /api/auth` reports the
  presented token's scope. No cookies or sessions are used, so there is no
  CSRF surface.
- Failed authentication attempts are throttled per peer IP: after 20 failures
  in 60 seconds, further failed attempts return `429 too_many_requests` with
  `Retry-After`. A valid token is still accepted during the window and resets
  that peer's failure count.
- CUPS listens only on `127.0.0.1:631` inside the container and is not exposed.

## USB device passthrough

CUPS's `usb` backend is based on **libusb** (the Debian package links
`libusb-1.0.so.0` directly; the code has no `/dev/usb/lp*` path). It accesses
devices through `/dev/bus/usb` (usbfs), so **only `/dev/bus/usb` needs to be
mapped**:

```ini
AddDevice=/dev/bus/usb:/dev/bus/usb
```

- **Do not map `/dev/usb/lp*`**: that is the old `usblp` kernel driver's
  character device, unused by the libusb path. The node often does not exist
  (it requires the host to load `usblp` and the printer to be exactly `lp0`),
  and pointing `AddDevice=` at a missing device makes the container **fail to
  start**.
- The libusb backend detaches `usblp` on demand (the log may show
  `Failed to detach "usblp" module ...`). If detach fails, another process on
  the host usually holds the device; blacklist the module on the host
  (`modprobe.blacklist=usblp`).
- Under rootless Podman, the user running the container needs read/write access
  to `/dev/bus/usb/*` (usually by joining the `lp` group or configuring a udev
  rule).
- USB devices added after container startup may not appear automatically;
  follow the host's udev policy or restart the container. Automatic enumeration
  depends on `/dev/bus/usb` already being mapped into the container.

## Temporary files

Document conversion uses `/tmp` inside the container. The Compose and Quadlet
examples mount it as `tmpfs`, so it is cleared on restart. The backend deletes
unreferenced temporary files past the TTL (default 30 minutes) and enforces
`JUST_PRINT_MAX_TEMP_BYTES` on converted files; at the limit new uploads get a
retryable `503`, while existing jobs are unaffected.

## Common CUPS commands

```bash
lpstat -p -l                                   # printers and states
lpoptions -p PRINTER -l                        # available options and valid values
lp -d PRINTER -o media=A4 -o sides=two-sided-long-edge file.pdf
lpstat -W not-completed -o PRINTER             # unfinished jobs
cancel JOB_ID                                  # cancel a job
ippfind                                        # discover IPP Everywhere printers
```
