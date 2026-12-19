# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.7.0] - 2026-12-19

### Added

- Access tokens are validated at startup: at least 32 visible ASCII characters
  with no internal whitespace, distinct values, and fail-closed startup.
- Optional `JUST_PRINT_PREVIOUS_TOKEN` for zero-downtime rotation and
  `JUST_PRINT_READ_TOKEN` for read-only `GET`/`HEAD` access to `/api`.
- `GET /api/auth` reports the presented token's scope (`full` or `read`);
  `401` responses include `WWW-Authenticate: Bearer`, and scope violations
  return `403 forbidden`.
- Failed authentication is throttled per peer IP (20 failures per 60-second
  window, then `429 too_many_requests` with `Retry-After`), logged with request
  id, method, route, peer and reason, and counted by a new `auth_failures`
  metric; scope denials increment `authz_failures`.
- `/readyz` caches its CUPS result for up to 1 second so unauthenticated probe
  bursts do not repeatedly query CUPS.
- Frontend: numeric print options are validated in place and block submission
  until corrected; removing a file, canceling a print job and clearing finished
  jobs now ask for confirmation; print-job cancel shows an in-flight state.
- Frontend: preview can be closed (aborting an in-flight fetch) or retried;
  cancelling an upload reports that pending files were kept; the printer panel
  distinguishes initial loading from an empty printer list; toast messages pause
  auto-dismiss while hovered or focused; a skip link and a before-unload prompt
  protect keyboard navigation and in-progress uploads/print submissions.

### Changed

- Deployment examples and quick-start commands publish the service port on
  `127.0.0.1`; the docs require a TLS reverse proxy before external exposure.
- The web login flow validates the token through `GET /api/auth`, rejects
  read-only tokens with an explanatory message, focuses the token input, and
  explains the minimum token length before sending a request.

### Fixed

- Closing the document preview now aborts its pending fetch instead of letting
  the response reopen the preview later.

## [0.6.0] - 2026-12-18

### Added

- Adopted the `rust-agents-template` delivery process: layered `githooks/`,
  shared GitHub composite actions, docs-only CI classification, tag-driven
  `CHANGELOG.md` release notes, draft-first GHCR image releases with a
  CycloneDX SBOM and build attestations, a scheduled security workflow, and
  manual test builds from any commit.
- Added a release profile (`LTO`, one codegen unit, abort on panic, stripped
  symbols), `deny.toml`, a docs-alignment gate, and the template documentation
  layout (`docs/checks`, `lint-policy`, `release`, `structure`).
- Raised frontend linting to the backend's strictness: TypeScript `strict`
  with `noUncheckedIndexedAccess`, and type-aware ESLint
  `strictTypeChecked` + `stylisticTypeChecked` with `jsx-a11y` strict.

### Changed

- Reworked CI and release policy around the template: `just verify`,
  `just build-release`, `just deps` and `just image` are the shared entry
  points, and the runtime image is the only release artifact.
- README is now the English landing page (`README.md`); the Chinese landing
  page moved to `README.zh.md`. Product docs are bilingual pairs under `docs/`.
- The frontend package no longer carries its own version; `Cargo.toml` is the
  single version source.
- Polling and upload-progress updates now re-render only the components that
  select the changed state slice; unchanged poll results keep the previous
  state object. The touch-device top bar drops the backdrop blur to avoid
  scroll-time repaints.

### Fixed

- Multiple copies selected in the UI now print on the `CUPS-PDF` debug queue:
  the entrypoint marks its PPD with `*cupsManualCopies: True` so CUPS 2.4.10 /
  cups-filters 1.28.x `pdftopdf` generates the copies instead of assuming the
  `cups-pdf` backend handles them. Existing persisted debug queues are
  regenerated at startup.
- The release workflow authenticates to GHCR before pushing the image build
  provenance attestation, so a tagged release can finish publishing.

### Removed

- Removed `docs/releases/` and all per-release note files; `CHANGELOG.md` is the
  only release-notes source.
- Removed the old `.githooks/`, gate-light/gate-heavy scripts and their
  supporting tool configurations.

## [0.5.0] - 2026-12-17

### Added

- Batch upload of up to 50 files, per-file conversion status, and one-action
  batch printing; every file gets its own CUPS job and `Idempotency-Key`.
- Partial-failure retry reuses the original keys, so files that already
  succeeded are replayed instead of printed twice.

### Changed

- The frontend now defaults to the printer-reported resolution instead of the
  highest supported one, reducing long gaps between pages.
- Active-job polling asks CUPS only for unfinished jobs; printer refresh and
  polling use generation guards; shutdown shares one budget between HTTP
  draining and print reconciliation.
- IPP discovery failure no longer prevents the service from starting; notices
  are deduplicated and scroll within a bounded list.

### Fixed

- Stale printer snapshots are dropped when CUPS reports a missing/unavailable
  printer during submission.
- Accessibility fixes for the hidden file input, tooltips and job-list live
  announcements.

### Security

- Updated Vite and its transitive dependencies to clear a critical development
  server advisory.

## [0.4.4] - 2026-12-14

### Fixed

- Mobile landscape, foldable and short-viewport layouts: top bar, login page,
  confirm-dialog actions, touch targets, safe areas and viewport units.
- The top bar no longer depends on backdrop blur to stay readable; iOS focus
  zoom and text-size adjustment are handled explicitly.
- Runtime images refresh Debian packages on every build via `APT_REFRESH`.
- Updated `serde_json` and other dependencies to clear new advisories.

## [0.4.3] - 2026-12-06

### Changed

- Updated `rmcp`, `url`, `cross-spawn` and other dependencies; runtime images
  now apply system security upgrades.
- Added a documented `cargo-audit` waiver for the unmaintained `chrono`
  transitive dependency.

### Fixed

- Lost `Print-Job` responses and failed reconciliation no longer drop the
  idempotency key or print twice.
- Uploads waiting for conversion no longer occupy temporary disk space; CUPS
  "try again" status codes map to `503` with `Retry-After`.
- Unknown API routes and methods now use bounded metric labels.
- Frontend fixes for long-running task lists and request boundaries.

## [0.4.2] - 2026-11-06

### Security

- Updated `pulldown-cmark` to 0.13.6 for RUSTSEC-2026-0433. The affected
  `ENABLE_WIKILINKS` option is not enabled by this project.

## [0.4.1] - 2026-11-01

### Added

- `JUST_PRINT_PUBLIC_BASE_URL` for MCP upload URLs behind reverse proxies.
- `printer_id` filtering on `GET /api/jobs` and bounded device/endpoint caches.
- Optional `JUST_PRINT_MAX_TEMP_BYTES`; `/readyz` gets its own timeout budget.

### Changed

- MCP upload URLs no longer trust `X-Forwarded-Proto`; generated curl commands
  shell-quote URLs and use `--fail-with-body`.
- Job filtering happens before `limit`; canceled job metadata is retained;
  previews hold their file reference until the stream ends.
- Graceful shutdown waits for accepted print submissions.

### Fixed

- Internal MCP print calls now receive request context.
- MCP device names and caches are bounded and return retryable errors at
  capacity.
- Tickets are consumed only after an upload slot is acquired.

## [0.4.0] - 2026-10-28

### Fixed

- Restored the broken `just audit` recipe for cargo-audit 0.22+.
- Cleared seven high-severity frontend development-dependency advisories.
- Corrected three documentation/code mismatches.

### Changed

- Updated ten Rust dependencies and several frontend development dependencies.
- Version numbers in `Cargo.toml` and `frontend/package.json` were synchronized.

## [0.3.14] - 2026-10-23

### Added

- MCP endpoint at `/mcp` with seven atomic tools, per-device header scoping,
  one-time upload tickets and deterministic `Idempotency-Key` values.
- `rust-toolchain.toml` pinning stable with clippy and rustfmt.
- MCP steps in the container smoke test.

### Changed

- Container builders moved to stable Rust; updated `tower-http`, `tokio`,
  `uuid`, `serde_json` and other dependencies.

### Security

- Updated `rustls-webpki` and `webpki-root-certs` for two emSign advisories.

## [0.3.13] - 2026-10-16

### Fixed

- Dismissing an upload error no longer discards an already converted document.
- Active jobs have their own display budget, so finished jobs stay visible.
- Logout no longer leaves polling requests with an empty token; removed the
  client-only `.log` extension.

### Security

- Updated rustls for four advisories.
- CI gate layers now share entry scripts; container health checks use exec
  form and hadolint is pinned.

## [0.3.12] - 2026-10-06

### Fixed

- A client disconnect during `Print-Job` no longer strands an idempotency key
  in "in progress"; a detached submission finishes and later retries replay it.
- Same-key retries wait for an in-flight request and take over on failure.
- Interrupted uploads clean up their temporary files and LibreOffice profiles.

## [0.3.11] - 2026-09-27

### Fixed

- PDF passthrough no longer queues behind LibreOffice conversion slots.
- Upload requests get a client-side timeout and a specific gateway-timeout
  message.

## [0.3.10] - 2026-09-22

### Added

- Tooltip component and reduced frontend visual noise.
- In-process fake IPP server integration tests for the full upload/print/job
  flow.

### Fixed

- Idempotency eviction no longer removes in-progress entries.
- `GET /api/jobs` no longer returns 404 when a removed printer has stale jobs.
- Markdown guard paragraphs now cover documents that start with lists, tables
  or HTML blocks.

## [0.3.9] - 2026-09-19

### Fixed

- Mobile narrow-screen layout: toast/modal stacking, top-bar wrapping, touch
  targets, safe areas, dialog height and keyboard hints.
- Printer refresh failures preserve the current panel; empty numeric options
  use printer defaults; stale option keys are filtered before submission.

## [0.3.8] - 2026-09-19

### Changed

- Removed cross-vendor fuzzy PPD matching; driver selection now uses trusted
  device-id candidates or the generic PCL fallback.
- `lpadmin` failures are logged instead of swallowed.
- Removed dead PPD-era frontend constants.

## [0.3.7] - 2026-09-19

### Changed

- Runtime base upgraded from Debian 12 to Debian 13 (CUPS 2.4.10,
  Ghostscript 10.05.1, LibreOffice 25.2).
- No fallback or post-processing filter was added.

### Fixed

- Duplex output that printed single-sided with PCL-XL on Ghostscript 10.0.0.

## [0.3.6] - 2026-09-19

### Fixed

- Resolution selected in the UI is no longer silently ignored by CUPS PPD
  queues; the backend adds a PPD-style `Resolution=<N>dpi` alias.

## [0.3.5] - 2026-09-19

### Fixed

- Candidate PPDs are validated line by line against vendor/model, preventing
  unrelated drivers such as Apollo 2100 from being selected.

## [0.3.4] - 2026-09-19

### Fixed

- Invalid `JUST_PRINT_USB_PPD` values fall back through generic PPDs instead of
  dropping the printer.
- Corrected the GHCR image name typo in earlier release notes.
- Quadlet example uses `PodmanArgs=--memory=2g` for Podman 5.4.

### Changed

- Clarified that only `JUST_PRINT_TOKEN` is required and documented the
  `EnvironmentFile` token handling.

## [0.3.3] - 2026-09-19

### Fixed

- USB driver matching now uses the IEEE 1284 device-id through
  `lpinfo -m --device-id`, preventing Lenovo printers from matching HP PPDs.
- Removed cross-vendor fuzzy model matching.

## [0.3.2] - 2026-09-19

### Fixed

- When `lpadmin` rejects a `JUST_PRINT_USB_OPTIONS` entry, the queue is
  recreated without options instead of disappearing.

## [0.3.1] - 2026-09-19

### Added

- Bundled HPLIP PCL driver for USB queue setup.
- `JUST_PRINT_USB_OPTIONS` for installable PPD options such as duplexers.
- Entrypoint pure-logic tests.

### Fixed

- USB printers can expose duplex options through vendor PPDs.

## [0.3.0] - 2026-09-19

### Added

- Standard IPP/HTTP CUPS integration replacing `lp`/`lpstat`/`lpoptions`
  subprocesses, with printer and job TTL caches.
- Idempotent `POST /api/print` with `Idempotency-Key`, job-name reconciliation
  and duplicate-print protection.
- New endpoints: `/api/formats`, `/api/jobs`, `/api/jobs/{id}`,
  `DELETE /api/files/{id}`, `/readyz` and `/api/metrics`.
- Streaming uploads, CSP/security headers, CSPRNG ids, Prometheus metrics and
  environment-tunable limits.
- Redesigned frontend design tokens, Gruvbox themes, accessibility and polling
  improvements.

### Changed

- **Breaking:** printer option keys now use standard IPP job attribute names
  with typed `kind` unions; job ids use `<printer>-<job>`.
- **Breaking:** CUPS failures map to `503`/`504`/`502`, and `/api/print`
  supports idempotency conflict semantics.

### Fixed

- Missing printers return an empty list instead of a 500.
- Bare job numbers are ambiguous across printers; task cleanup and upload
  resource risks were addressed.

## [0.2.5] - 2026-08-13

### Added

- Three-step flow indicator, sticky translucent header, file-type badges,
  collapsible PDF preview, refresh button, relative job times, clear-completed
  action and better login/theme controls.
- Graceful shutdown and structured CUPS call logging.
- Unified API error envelopes and request tracing.

### Fixed

- Conversion failures clean up LibreOffice profiles, intermediate HTML and
  partial PDFs.

## [0.2.4] - 2026-08-05

### Added

- Markdown renders to print-styled HTML before PDF conversion, escaping raw
  HTML.
- Streaming PDF previews with `Content-Length`.
- English README and frontend visual-inspection guide.

### Fixed

- Empty uploads return `400`; `lpstat` states other than idle parse correctly;
  failed conversion paths no longer leak temporary files.

## [0.2.3] - 2026-08-05

### Added

- Common print defaults: A4 when supported, maximum resolution, long-edge
  duplex when available.
- Symbola emoji font bundled in the image; CI checks font embedding.

### Changed

- GitHub Actions upgraded to Node 24 runtimes.

## [0.2.2] - 2026-08-05

### Added

- Gruvbox visual polish, portrait/tablet layout, 44px touch targets, localized
  CUPS options and job cards with filenames and full ids.
- `AGENTS.md` and Vite `/api` proxy.

## [0.2.1] - 2026-08-05

### Added

- Automatic USB printer queue creation with model-matched PPDs and
  `JUST_PRINT_AUTO_USB` / `JUST_PRINT_USB_PPD`.

## [0.2.0] - 2026-08-04

### Added

- 172 LibreOffice-readable upload formats, including legacy Office, images,
  HTML, CSV and RTF.
- Mobile layout improvements, repository link in the header and split technical
  documentation.

### Fixed

- Restored `.txt` upload support in the format whitelist.

## [0.1.1] - 2026-08-04

### Added

- PCL printing with duplex control, more robust printer discovery, polished
  Gruvbox UI and MIT license.

## [0.1.0] - 2026-08-04

### Added

- First Rust + Preact rewrite: PJL device discovery, upload and LibreOffice
  conversion, bearer token, preview, FIFO print workers, in-memory job queue,
  TTL cleanup, Gruvbox frontend, single OCI image and Compose/Quadlet examples.
