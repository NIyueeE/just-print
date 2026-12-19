# Local development and checks

> English | [简体中文](development.zh.md)

The project uses [just](https://github.com/casey/just) for its local task
runner. It needs Rust, Bun and `just`; building the runtime image needs Podman
or Docker.

## Common commands

| Command | Purpose |
| --- | --- |
| `just setup` | Activate git hooks and install missing Rust check tools (once per clone) |
| `just check` | Run the full local hook chain (pre-commit + pre-push) |
| `just verify` | Run the deterministic CI/release gates: backend, frontend, shell and docs |
| `just backend` | Rust formatting, strict clippy and locked tests |
| `just frontend` | Frozen-lockfile install, type check, ESLint, Prettier, Vitest and production build |
| `just shell` | Entrypoint syntax check and pure-logic tests |
| `just image` | Build the runtime image and run the end-to-end container smoke test |
| `just build-release` | Build the release profile (`LTO/panic=abort/strip`) |
| `just deps` | cargo-machete, cargo-audit, cargo-deny and frontend audit |
| `just test` | Rust tests (cargo-nextest when installed, otherwise cargo test) |
| `just tag-check` | Run the release review without creating a tag |
| `just tag` | Run the release review and create the local annotated `v*` tag |
| `cd frontend && bun run dev` | Vite dev server proxying `/api` to `http://localhost:8080` |

The Vite dev server proxies `/api` to `http://localhost:8080`. To work on the
API, start the backend first (`cargo run` with `JUST_PRINT_TOKEN` set).

## Layered checks

Local hooks and CI share the same entry points. The layers keep fast feedback
local and make the remote gate repeatable:

| Layer | Entry | Contents | When |
| --- | --- | --- | --- |
| fast | `githooks/pre-commit` | fmt, secrets, machete, docs alignment, strict clippy | every commit |
| heavy | `githooks/pre-push` | `just verify` + `just deps` | every branch push |
| release | `githooks/pre-tag` | tag↔version, lockfile, changelog shape, clean tree, checklist | before `just tag` / tag push |
| full | `.github/workflows/ci.yml` | verify, build-release, deps, image smoke/scan, workflow/hook lint | every PR and push to `main` |

A docs-only change skips the Rust and frontend gates but still runs the secret
scan and docs alignment; see [Checks](checks.md) for the full gate table.

### Required tools

| Tool | Use | If missing |
| --- | --- | --- |
| `just`, `cargo`, `bun` | required entry points | commands fail directly |
| `cargo-machete` | unused dependencies | `just setup` installs it |
| `cargo-audit` | RustSec advisories | `just setup` installs it |
| `cargo-deny` | license / ban / advisory policy | `just setup` installs it |
| `cargo-outdated` | advisory freshness | `just setup` installs it |
| `docker` or `podman` | `just image` smoke test | image checks fail locally; CI has Docker |

`cargo fmt` and `cargo clippy` come from the toolchain declared in
`rust-toolchain.toml`. CI installs the cargo tools and Bun through
`.github/actions/rust-setup`; `just setup` installs missing cargo tools and
activates the hooks.

## Git hooks

Run this once per clone:

```bash
just setup
```

This runs `git config core.hooksPath githooks` and installs any missing cargo
check tools. The hooks live in `githooks/` and are versioned with the
repository: `pre-commit` runs the fast gates, `pre-push` runs the heavy gates
and dispatches the release review for `v*` tags, and `pre-tag` is the release
review itself. A failed hook aborts the commit or push.

The intent is to catch problems locally: the fast gates return format, secret
and lint feedback quickly, while the heavy gates run the full backend,
frontend, shell and dependency checks before a push. CI repeats the
context-free gates as the final guard. To bypass a hook temporarily, use
`git commit --no-verify` / `git push --no-verify` only in an emergency and say
why in the commit message.

## CI gates

`.github/workflows/ci.yml` uses the same scripts and recipes as the local
hooks:

| CI job | Local equivalent |
| --- | --- |
| `classify change set` | `githooks/docs-only` on the diff |
| `rust gates` | diff secret scan, `just verify`, `just build-release`, `just deps`, `just image`; then Trivy image scan and compose validation |
| `docs alignment` | docs-only: diff secret scan and `githooks/check-docs` |
| `workflow and hook lint` | `actionlint`, `shellcheck -x githooks/* tests/check-docs.sh`, `tests/check-docs.sh` |
| `full check chain` | always-present required context; requires the matching path above |

`.github/workflows/release.yml` is tag-driven. It verifies the tag is on
`main`, checks the version and `CHANGELOG.md` section, reruns `just verify`
and `just deps`, then creates a draft release, builds the SBOM and GHCR image,
attests them, and publishes only after the protected `release` environment
approves. It does not reuse `ci.yml` through `workflow_call`; the release
preflight repeats the deterministic gates from the tag commit.

## Code organization

- Rust backend: handlers under `src/api/`, CUPS integration under `src/cups/`,
  document conversion in `src/conversion.rs`, temporary-file management in
  `src/store.rs`, MCP in `src/mcp/`.
- Preact frontend: reusable UI under `frontend/src/components/`, API types and
  calls in `frontend/src/api.ts`, shared state in `frontend/src/state.ts`.
  Components subscribe to the smallest state slice with `useAppStateSelector`
  (whole-state `useAppState()` is for tests only); polling actions keep the
  previous state object when their data is unchanged.
- Runtime container: `Containerfile` and `container/entrypoint.sh`; the
  entrypoint logic tests are in `container/entrypoint.test.sh`.

More implementation detail is in [architecture.md](architecture.md).

## Responsive and browser compatibility conventions

No single breakpoint covers every device and browser. These constraints catch
most layout collapses; use them when changing the frontend layout:

- Let layout flow: use `minmax(0, 1fr)` for grids and `min()` / `clamp()` for
  sizes; breakpoints (640px, 1080px) only choose one or two columns and touch
  target heights, never a specific device model.
- Write `vh` as the fallback, then upgrade to `svh` / `dvh` where needed:
  `dvh` where the viewport follows the address bar, `svh` where height must
  stay stable (preview frame, notification height limit).
- Use `viewport-fit=cover` together with `env(safe-area-inset-*)` on all four
  sides. In landscape the notch is on the left or right, so top-only padding
  can hide buttons.
- Detect touch with `(pointer: coarse)` / `(hover: none)`, not viewport width.
  iOS zooms the page when focusing controls below 16px, so use 16px form text
  in the touch media query.
- Give new features a fallback: wrap `color-mix()` and `backdrop-filter` in
  `@supports`. The translucent top bar depends on backdrop blur; without it,
  fall back to an opaque background or scrolling content sits under the title.
- Handle short viewports separately: under
  `(orientation: landscape) and (max-height: 520px)`, stop the top bar from
  sticking and reduce vertical spacing; the login page scrolls as a whole, and
  dialogs scroll only the summary while keeping actions fixed at the bottom.
- Use `horizontal-viewport-segments` for foldables as progressive
  enhancement: compute the two-column gap from the hinge width. Browsers that
  do not support it simply miss that extra layer.

Regular check sizes: 320×568, 390×844, 568×320 and 844×390 (landscape),
344×882 and 673×841 (foldable outer/inner), 768×1024, 1024×768, 1280×800. Run
the same set in Chromium, Firefox and WebKit. Engine differences concentrate
on native control appearance and scrollbar width; the layout constraints above
keep the result stable. Screenshot method is in the next section.

## Frontend visual inspection (no container)

When the host has no CUPS or LibreOffice, the real backend cannot provide
useful data (`/api/printers` returns `503 service_unavailable`, conversion
returns `422`). Use “Vite + mock API + headless browser” to inspect frontend
states locally without changing project files.

### 1. Start Vite

Bind IPv4 explicitly: Vite defaults to `localhost` (which may resolve to
`::1`), while a headless browser visiting `127.0.0.1` would get
`ERR_CONNECTION_REFUSED` and screenshot a browser error page.

```bash
cd frontend && bun run dev -- --host 127.0.0.1 --port 5173 --strictPort
```

### 2. Provide API data

- Real backend: `cargo run` (set `JUST_PRINT_TOKEN` first).
- No CUPS / LibreOffice: run a mock API on the Vite proxy target
  `localhost:8080` (bind `0.0.0.0` to avoid IPv6 resolution surprises).
  Responses must match the [API contract](api.md): unified error envelope,
  `201/202` status codes, field names, IPP option `kind` unions and
  `JobView` fields.
- Endpoints to mock: `GET /api/auth`, `GET /api/formats`, `GET /api/printers`,
  `POST /api/files`, `GET /api/files/{id}`, `POST /api/print` (echo
  `Idempotency-Key` behavior), `GET /api/jobs`, `GET /api/jobs/{id}`,
  `DELETE /api/jobs/{id}`.
- Capture job state transitions: the frontend polls
  `GET /api/jobs?active=true`; the mock can return
  `queued → printing → completed` on successive calls.
- The preview endpoint (`GET /api/files/{id}`) must return a valid PDF with a
  correct `Content-Length`. Even a minimal PDF needs correct `xref` offsets
  and stream `Length`, otherwise the iframe preview fails.

### 3. Screenshot

For static pages, Chromium's command line is enough:

```bash
chromium --headless=new --disable-gpu --no-sandbox --hide-scrollbars \
  --window-size=1280,900 --virtual-time-budget=8000 \
  --screenshot=/tmp/shot.png http://127.0.0.1:5173/
```

For interactions (inject token, upload, click), use Playwright
(`playwright-core` plus the local Chromium executable). Notes:

- The token is stored in `sessionStorage` under `just_print_token` (see
  `TOKEN_STORAGE_KEY` in `frontend/src/api.ts`); inject it and reload. The
  login page validates the token with `GET /api/auth` and expects
  `{"scope":"full"}`; the mock must make that request succeed.
- The upload input is `#uploader-file-input`, accessible name “选择要打印的文件”;
  use `getByLabel` or `setInputFiles`. Conversion completion is marked by the
  PDF iframe (`#uploader-preview-frame`) or `.uploader__preview`; give
  `waitForSelector` enough timeout.
- The preview iframe is tall and the job list is often below the fold. Use
  `fullPage: true` or scroll to the bottom for viewport screenshots.
- The print button is disabled until a document is uploaded; locate it by
  `hasText` rather than exact text (it contains an icon).
- For cross-engine checks use Playwright's Firefox and WebKit builds
  (`npx playwright install firefox webkit`) and swap the launcher. WebKit
  covers Safari grid and dialog layout, but cannot simulate iOS address-bar
  collapse, notch safe areas or the software keyboard.

### 4. Analyze screenshots

Use the imageread skill to inspect each screenshot (for small UI text use
`--mode ocr --budget large`) and compare the copy with the actual code in
`frontend/src/components/`. If the result is a browser error page (for example
`ERR_CONNECTION_REFUSED`), check the listen address and proxy target, then
re-capture. If two screenshots are byte-identical, suspect the capture timing
or content below the fold before assuming the UI did not change.

### 5. Clean up

Stop Vite and the mock process afterwards; screenshots can stay in `/tmp` and
do not enter the repository.
