#!/usr/bin/env bash
# Self-test for githooks/check-docs: the current tree passes, a broken mirror
# fails. It copies the working tree (not just the last commit) into a fresh
# temporary Git repository so uncommitted edits are covered too.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$tmp/repo"

tar -C "$root" \
  --exclude='./.git' \
  --exclude='./target' \
  --exclude='./frontend/node_modules' \
  --exclude='./frontend/dist' \
  --exclude='./dist' \
  --exclude='./bin' \
  --exclude='./sbom.cdx.json' \
  -cf - . | tar -C "$tmp/repo" -xf -

cd "$tmp/repo"
git init --quiet
git add -A

githooks/check-docs >/dev/null

# Remove the second level-2 heading from the Chinese checks page: the mirror
# must no longer have the same heading structure as its English counterpart.
awk '/^## / { n++; if (n == 2) next } { print }' docs/checks.zh.md > "$tmp/checks.zh.md"
mv "$tmp/checks.zh.md" docs/checks.zh.md

if githooks/check-docs >/dev/null 2>&1; then
  echo "check-docs self-test failed: a broken mirror was accepted" >&2
  exit 1
fi

echo "check-docs self-test passed"
