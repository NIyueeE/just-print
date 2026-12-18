# Task runner for just-print.
# `just` (no arguments) lists all recipes.

default:
    @just --list

# One-time setup per clone: activate git hooks + install missing Rust check tools.
# Bun and just are prerequisites and are installed separately.
setup:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "$(git rev-parse --show-toplevel)"
    git config core.hooksPath githooks
    echo "hooksPath -> githooks"
    for tool in cargo-machete cargo-audit cargo-outdated cargo-deny; do
        if command -v "$tool" >/dev/null 2>&1; then
            echo "ok:      $tool"
        else
            echo "install: $tool"
            cargo install "$tool" --locked
        fi
    done
    if ! command -v bun >/dev/null 2>&1; then
        echo "warning: bun is required for the frontend checks (https://bun.sh)" >&2
    fi
    echo "setup complete"

# Auto-fix Rust formatting.
fmt:
    cargo fmt --all

# Run Rust tests (cargo-nextest when installed, otherwise cargo test).
test:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "$(git rev-parse --show-toplevel)"
    if command -v cargo-nextest >/dev/null 2>&1; then
        cargo nextest run
    else
        cargo test
    fi

# Backend deterministic checks (format, strict lints, tests).
backend:
    cargo fmt --all -- --check
    cargo clippy --all-targets --all-features -- -D warnings
    cargo test --locked --all-features

# Frontend checks shared by local development and CI.
frontend:
    cd frontend && bun install --frozen-lockfile
    cd frontend && bun run typecheck
    cd frontend && bun run lint
    cd frontend && bun run format:check
    cd frontend && bun run test:run
    cd frontend && bun run build

# Entrypoint syntax check and pure-logic tests (no container needed).
shell:
    sh -n container/entrypoint.sh
    sh container/entrypoint.test.sh

# Deterministic gates for CI and release preflight: no Git context, no network audit.
verify: backend frontend shell
    githooks/check-docs

# Build the release profile (LTO/panic=abort/strip are exercised here).
build-release:
    cargo build --release --locked

# Build the full runtime image, then run the end-to-end container smoke test.
# IMAGE and SOURCE_URL are forwarded to scripts/smoke.sh.
image:
    scripts/smoke.sh

# Dependency policy: unused deps, advisories, licenses and frontend advisories.
deps:
    cargo machete
    cargo audit
    cargo deny check
    cd frontend && bun audit --audit-level=high

# Advisory-only freshness check; not part of the blocking chain.
freshness:
    cargo outdated --root-deps-only

# Run only the release review (githooks/pre-tag) without creating a tag.
tag-check:
    githooks/pre-tag

# Release review + create the local annotated v* tag for Cargo.toml's version.
# Pushing the tag is the deliberate release act — the review fires again inside
# pre-push; see AGENTS.md §5 and docs/release.md.
tag:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "$(git rev-parse --show-toplevel)"
    version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
    githooks/pre-tag --tag "v${version}"
    git tag -a "v${version}" -m "v${version}"
    echo "tagged v${version} — push it deliberately: git push origin v${version}"

# Self-test the docs-alignment gate: a broken mirror must fail.
docs-gate-selfcheck:
    tests/check-docs.sh

# Run the full local check chain (pre-commit + pre-push hooks).
check:
    #!/usr/bin/env bash
    set -euo pipefail
    cd "$(git rev-parse --show-toplevel)"
    githooks/pre-commit
    githooks/pre-push
