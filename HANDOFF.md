# HANDOFF.md — working state for agents

Agent-facing handoff notes. AGENTS.md owns the **rules**; this file owns the
**state**: where the project stands, which decisions were made and why, and
what is still open. Update this file (in the same commit) whenever you change
something the next session needs to know.

## Quick orientation

- What this repo is: `just-print` — a single-container printing web service
  with a Rust/axum backend, Preact frontend, CUPS and LibreOffice.
- Read order: AGENTS.md (rules) → this file (state) → docs/ (topic pages).
- Local loop: `just setup` (once) → `just check` (local hooks) → commit/push.
  CI/release use the context-free `just verify`, `just build-release`,
  `just deps` and `just image`.
- Tests: `just test` (cargo-nextest when installed, otherwise cargo test);
  `just verify` adds the frontend and entrypoint checks.

## Current state (2026-12-19)

- Released baseline: `v0.7.0` (2026-12-19), released from tag commit
  `229d7f9a91f19b9a740c17a607226d60341e369b`.
  - Release workflow run `50436807559` passed checks, SBOM, image smoke/scan,
    GHCR push, attestations and publish; the public release is
    <https://github.com/NIyueeE/just-print/releases/tag/v0.7.0> with
    `sbom.cdx.json` and `image-digest.txt`.
  - GHCR `ghcr.io/niyuee/just-print` is public and has `v0.7.0` and `latest`
    (image digest `sha256:b5963d8c562e3c14f37d5d91590d9e6cf8bd624c36e90823b9ca5697219e30b5`).
  - CI run `50436581091` passed for the tagged commit.
  - The first `v0.7.0` tag push failed the image smoke test because
    `scripts/smoke.sh` still passed a short default token; the tag was deleted
    and re-cut after fixing the default token (no public release was published
    before the retry). The previous release `v0.6.0` remains recorded at tag
    `abe991b58ca4c60d3c5b7a9eb1cd050bcc2ffb13`, workflow run `50219036812`.
- v0.7.0 changes:
  - Access hardening: tokens are validated at startup (at least 32 visible
    ASCII characters, no internal whitespace, distinct values, fail-closed).
    `JUST_PRINT_PREVIOUS_TOKEN` provides full-access rotation overlap and
    `JUST_PRINT_READ_TOKEN` allows only `GET`/`HEAD` under `/api`.
    `GET /api/auth` reports `full` or `read`; unauthorized responses carry
    `WWW-Authenticate: Bearer`; scope violations return `403 forbidden`.
  - Failed authentication is throttled per peer IP (20 failures per 60-second
    window, then `429 too_many_requests` + `Retry-After`; valid tokens bypass
    and reset the counter), logged with request id/method/route/peer/reason
    (never the token), and counted in `auth_failures`; scope denials count in
    `authz_failures`. `/readyz` caches its CUPS result for up to 1 second.
  - Frontend interaction improvements: in-place numeric option validation;
    confirmation dialogs for file removal, job cancellation and clearing
    finished jobs; cancel-in-flight state; preview close/retry (close aborts
    the fetch); upload-cancel feedback; explicit printer-list loading state;
    toast auto-dismiss paused on hover/focus; token-gate focus/min-length
    guidance; skip link; before-unload prompt for pending uploads or a print
    submission in progress.
  - Deployment examples and README quick starts bind to `127.0.0.1:8080`;
    docs require a TLS reverse proxy before external exposure.
- Validation before tagging: `just verify`, `just check` and the local
  `just image` smoke test passed on this state (`just check` includes the local
  pre-commit and pre-push gates).

## Decision log (why things are the way they are)

- Bilingual docs (`*.md` + `*.zh.md`) — template convention; mechanically
  enforced by `githooks/check-docs`. Repository meta files (`AGENTS.md`,
  `HANDOFF.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`) stay
  English-only.
- Release notes come only from `CHANGELOG.md`; a missing, duplicated, undated
  or empty section fails the release by design.
- Commits are free, `v*` tags are deliberate (AGENTS.md §5) — agents never
  tag without an explicit human request.
- The runtime image is built by `just image` (full Debian/CUPS/LibreOffice
  image, not a scratch binary image), and CI/release reuse the same recipe.
- Release binary archives were intentionally dropped: the project is
  container-only. `.github/targets.json` therefore has one `linux/amd64`
  target, and `test-build.yml` uploads a container image tarball for 7 days.
- The frontend package has no `version` field; `Cargo.toml` is the single
  version source, matching the template's release review.
- The template's `using-this-template` authoring guide was not copied: Just
  Print is a derived application, not a template to derive from.
- CI is context-free on purpose: `just check` invokes local hooks, so CI uses
  `just verify` / `build-release` / `deps` / `image` and adds its own diff
  secret scan. This keeps the secret scan from silently becoming a no-op in
  CI.
- The image job runs Trivy and compose validation in CI/release even though
  the template does not; this project ships a large Debian runtime image and
  these checks were already part of its quality bar.
- `deny.toml` allows `CDLA-Permissive-2.0` for `webpki-root-certs` and waives
  RUSTSEC-2026-0543 (unmaintained `chrono`) in both cargo-deny and
  `.cargo/audit.toml`; remove the waiver when upstream migrates.
- CI does not use workflow-level `paths-ignore`: the required `full check
  chain` context must exist on docs-only PRs too.
- Pushing an image attestation to GHCR needs registry credentials in the job;
  `release.yml` logs in with the job token before `push-to-registry: true`.
  The first v0.6.0 tag push failed at that step and was re-cut once after the
  fix, with no public release published before the retry.
- Access-token policy: `JUST_PRINT_TOKEN` is the required full-access token;
  `JUST_PRINT_PREVIOUS_TOKEN` is the rotation overlap and `JUST_PRINT_READ_TOKEN`
  is GET/HEAD-only under `/api` (never `/mcp`). All three are validated as at
  least 32 visible ASCII characters, distinct, with leading/trailing whitespace
  trimmed. Weak placeholders such as `test-token` are intentionally rejected
  only by `Config::from_env`; test constructors build `Config` directly.
- Failed-auth throttling uses the peer address from axum `ConnectInfo`; behind
  a reverse proxy all clients share the proxy's bucket, but a valid token still
  bypasses the throttle and resets the counter. The throttle is bounded to
  1024 tracked peers and windows expire after 60 seconds.
- `/readyz` is unauthenticated, so its CUPS result is cached for up to 1 second
  (cache hits increment `readiness_cache_hits`); `ready_timeout` still bounds
  each real probe.
- The runtime smoke script's fallback token must also meet the 32-character
  minimum; it uses an obviously non-secret `dummy-smoke-token-...` value so both
  the app and the local/CI smoke test stay fail-closed without weakening the
  validation.
- Frontend destructive actions use the existing `ConfirmDialog` rather than
  browser confirm; clearing finished jobs is local-list-only and the dialog
  states that CUPS history is unaffected. `beforeunload` is active only while
  an upload is queued/uploading/converting, a selected file is unuploaded, or a
  print submission is in progress.

## Open threads

- Branch protection on `main` is not configured yet: it should require the
  `full check chain` context and forbid force-pushes.
- The `release` GitHub environment exists but has no protection rules or
  required reviewers; releases publish automatically once the draft assets
  are ready. Add a reviewer in repository settings if a manual approval gate
  is desired.
- `test-build.yml` has not been dispatched from this container yet.
- `cargo outdated` remains advisory in the scheduled security workflow; no
  MSRV is declared.
- `test-build.yml` uses a full commit SHA, branch, or tag as `ref`; an
  abbreviated SHA is not a valid checkout ref.

## Gotchas

- Bun may not be on `PATH` in fresh shells; add `$HOME/.bun/bin` and
  `$HOME/.local/bin` before running frontend checks.
- `git` HTTPS to github.com may fail with a TLS handshake error; this clone
  uses `http.version=HTTP/1.1`.
- Never use `--no-verify` (AGENTS.md §4) and never bypass a gate (§2).
- Private vulnerability reporting must stay enabled in repo settings.
- `docs/release.md` documents the release environment and image flow; update
  it together with workflow changes.
