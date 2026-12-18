# Release

> English | [简体中文](release.zh.md)

The released baseline is `v0.5.0`. Cutting the next release is a review plus
a tag push:

```bash
just tag                 # release review, then create the local vX.Y.Z tag
git push origin vX.Y.Z   # the deliberate release act
```

`just tag` reads the version from `Cargo.toml`, runs `githooks/pre-tag`, and
only creates the annotated tag when the review passes. If you create the tag
by hand, `githooks/pre-push` still runs the review for every `v*` tag, and
`.github/workflows/release.yml` checks the same invariants again.

Create the tag on the commit that contains the final release state. A docs
commit pushed after the tag is outside that release.

Just Print is Linux-only and ships as a single OCI image. The release target
lives in `.github/targets.json` (`linux/amd64`); there are no standalone
binary archives. The runtime image is built by the same `just image` recipe
used by CI and local development.

## Tag review

`githooks/pre-tag` is a short review of the release state. It runs before
`just tag` creates the tag locally, and inside `githooks/pre-push` for every
`v*` tag in a push. The push path reviews the tag's commit, not the working
tree, so re-pushing an old tag reviews that tag's state. To run the review
without creating a tag, use `just tag-check`.

| Check | What it rejects |
|-------|-----------------|
| tag name ↔ `Cargo.toml` version; `Cargo.lock` in sync | a tag that names a version the code does not carry |
| exactly one dated `## [x.y.z] - YYYY-MM-DD` section in `CHANGELOG.md`, with prose, and an empty `[Unreleased]` | a missing, duplicated, undated or empty section |
| clean working tree and an absent tag (local `just tag` only) | a tag that would miss uncommitted state, or a tag that already exists |
| advisory checklist | no mechanical check; a human or agent audits the changelog, docs and the `just check` result |

A tag-only push stops after the local review. The tagged commit's heavy gates
ran when its branch was pushed, and the remote workflow does not rely on that
history. It proves the tag commit is on `main`, verifies `Cargo.lock` with
`--locked`, and reruns `just verify` and `just deps` before building anything.
A tag cut from an unmerged commit or a red tree fails there.

## Container image (GHCR)

The release builds the complete runtime image from `Containerfile`: Bun
builds the frontend, Rust builds the backend, and the final Debian stage
contains CUPS, LibreOffice and fonts. `just image` is the recipe used locally,
in CI and by the release image job: it builds the image and runs
`scripts/smoke.sh` end to end. CI runs it on every code change, so a broken
Containerfile or image entrypoint is caught before a release.

The image is pushed to `ghcr.io/<owner>/<repo>` with the release tag and, for
stable releases only, `latest`. A pre-release tag (`vX.Y.Z-rc.N`) is marked as
a GitHub prerelease and does not move `latest`, matching the release itself.
The OCI `org.opencontainers.image.source` label links the package to the
repository. Before pushing, the release job scans the image with Trivy and
fails on unfixed HIGH/CRITICAL vulnerabilities.

GHCR package visibility is a repository setting: the first push creates a
private package. Make it public in the package settings if the image should
publish publicly.

The image job runs before the draft release is published. If it fails, the
GitHub Release stays a draft.

## Release assets

The release workflow is draft-first and tag-driven:

- `release.yml` extracts the notes from the matching `CHANGELOG.md` section
  and creates a draft release before building anything;
- `sbom` generates a CycloneDX SBOM for the Rust dependency graph and attaches
  `sbom.cdx.json` to the draft;
- `image` builds and smoke-tests the runtime image, scans it, pushes it to
  GHCR, records `image-digest.txt`, and leaves the GitHub Release in draft;
- `attest` creates GitHub build-provenance attestations for the SBOM, the
  image digest file and the GHCR image;
- `publish` runs in the protected `release` environment and only then makes
  the draft public.

A failed image, scan, SBOM or attestation leaves a draft, never a partial
public release.

## Test builds (not releases)

`.github/workflows/test-build.yml` builds and smoke-tests the container image
for a chosen commit without creating a release. Dispatch it from the Actions
tab (**Test build → Run workflow**), choose a `ref` (full commit SHA, branch,
or tag) and `targets` (`linux`). The image is exported as an artifact that
expires after 7 days and is never published as a Release. Releases stay
tag-driven.

## Notes

- Release notes come from `CHANGELOG.md` (Keep a Changelog format). Record
  changes under `## [Unreleased]`, then move that content into a dated
  `## [x.y.z] - YYYY-MM-DD` section before tagging. The release fails unless
  there is exactly one dated section with prose and `[Unreleased]` is empty.
  A duplicated empty section can publish empty notes, so the check requires
  exactly one section.
- The tag and `Cargo.toml` must agree. `githooks/pre-tag` checks it locally
  and `release.yml` checks it again on the tag; the version in `Cargo.toml`
  is the single source. The frontend package no longer carries a version.
- The release is draft-first. A tag creates a draft release; the SBOM, image
  digest, provenance and container image are attached while it is still a
  draft, and only the final `publish` job makes it public. A failed image or
  attestation leaves a draft, not a partial public release.
- Permissions are per job. Release jobs need `contents: write`; the image job
  needs `packages: write`; the preflight job only reads. The attestation job
  needs `id-token: write` and `attestations: write`.
- The SBOM job generates `sbom.cdx.json` with CycloneDX and uploads it to the
  draft. The attestation job downloads every release asset and creates GitHub
  build provenance for the SBOM and image digest, plus an attestation for the
  GHCR image digest.
- The `publish` job runs in the release environment, named `release`. That
  environment requires a reviewer before a public release; adjust the reviewer
  list in repository settings. The draft and all assets exist before the job
  starts.
- To retry a failed build, re-run the workflow from the Actions tab. A re-run
  does not modify a release that is already public. If the draft is gone,
  delete and re-push the tag (`git push origin :vX.Y.Z`). Deleting a tag is
  allowed only to fix a failed release.
- Verify a commit without releasing with the test build above; do not use a
  release tag as a build test.
