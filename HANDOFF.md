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

## Current state (2026-12-18)

- The project was migrated onto the `rust-agents-template` process:
  - `githooks/` replaces the old `.githooks/` and the old gate-light /
    gate-heavy scripts.
  - CI and release use `.github/actions/rust-setup` and
    `.github/actions/rust-gates`; CI keeps the docs-only path and the
    always-present `full check chain` required gate.
  - Releases are tag-driven and draft-first. Notes come from `CHANGELOG.md`;
    the release publishes the GHCR image, a CycloneDX SBOM, an image digest
    file and build attestations. There are no binary archives: the image is
    the only deliverable.
  - Docs follow the template layout: README pair, `docs/checks`,
    `lint-policy`, `release`, `structure` and the product docs are bilingual
    pairs. `docs/releases/` was removed; `CHANGELOG.md` now carries the release
    history.
  - Frontend linting was raised to the backend's strictness: TypeScript
    `strict` + `noUncheckedIndexedAccess`, and type-aware ESLint
    `strictTypeChecked` + `stylisticTypeChecked` with `jsx-a11y` strict.
- Released baseline: `v0.5.0` (tag still points at the pre-migration release
  commit). The migration itself is recorded under `## [Unreleased]`; no new
  tag has been created.
- Post-migration fixes under `## [Unreleased]`: the `CUPS-PDF` debug PPD is
  marked `*cupsManualCopies: True` so CUPS 2.4.10 / cups-filters 1.28.x
  `pdftopdf` generates requested copies (the `cups-pdf` backend ignores
  `argv[4]`), with an entrypoint regression test and a smoke assertion for
  `copies=2`. The frontend state moved from whole-tree context subscriptions
  to a selector-based store; unchanged poll results preserve state identity,
  option fields subscribe only to their own value, upload progress only
  re-renders the uploader/actions, and the touch-device top bar skips
  backdrop blur. Preact remains the frontend framework (bundle/startup cost is
  low; the lag was render fan-out, not framework overhead).
- The migration workspace passed `just check`, `just verify`,
  `just build-release`, `just deps`, actionlint, shellcheck and the
  docs-gate self-test. `just image` built the full runtime image and passed
  `scripts/smoke.sh` end to end on the local Podman daemon.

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

## Open threads

- Branch protection on `main` should require the `full check chain` context
  and forbid force-pushes.
- The `release` GitHub environment needs a required reviewer before a public
  release can be published. The first GHCR package may need manual visibility
  changes in package settings.
- The first post-migration CI run and a `test-build.yml` dispatch have not been
  observed from this container. Verify them after pushing the migration.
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
