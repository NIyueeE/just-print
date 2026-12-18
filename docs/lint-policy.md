# Lint policy

> English | [简体中文](lint-policy.zh.md)

Declared in the `[lints]` table of `Cargo.toml`:

| Lint | Level |
|------|-------|
| `unsafe_code` | forbid |
| `missing_docs` | deny |
| `non_ascii_idents` | forbid |
| `warnings` | deny |
| clippy `all` | deny |
| clippy `pedantic` | deny |
| clippy `cargo` | deny |
| clippy `multiple_crate_versions` | allow |
| clippy `unwrap_used` / `expect_used` | deny |
| clippy `panic` | deny |
| clippy `indexing_slicing` | deny |

The pre-push and CI chains also pass `-D warnings`, and the manifest already
denies warnings, so every lint warning becomes a hard error. `multiple_crate_versions`
is allowed because the IPP/rustls dependency tree pulls in two versions of
`tower-http`; the application cannot reconcile versions owned by upstream
crates. The frontend has its own strictness: `tsc -b`, ESLint with
`jsx-a11y`, Prettier and Vitest run as part of `just verify`.

## Frontend

The frontend is held to the same standard as the Rust backend:

- TypeScript enables `strict`, `noUncheckedIndexedAccess`, `noImplicitOverride`,
  `noPropertyAccessFromIndexSignature`, `noUnusedLocals`, `noUnusedParameters`,
  `noFallthroughCasesInSwitch`, `allowUnreachableCode: false` and
  `allowUnusedLabels: false`.
- ESLint runs the type-aware `strictTypeChecked` and `stylisticTypeChecked`
  presets, `jsx-a11y` strict, and errors on explicit `any`, non-null
  assertions, floating/misused promises, unsafe values, unnecessary
  conditions, `console`, `alert` and non-exhaustive switches.
- A rule waiver follows the same discipline as Rust: no global relaxation; an
  inline disable must be minimal, carry a reason, and only cover a genuine
  false positive (for example a flag mutated inside a closure callback).

## Waivers

Fix the code first. A waiver is a last resort and applies only in code.

- Never "make errors disappear" by editing `[lints]`, the hooks, or CI. The
  single `multiple_crate_versions` allowance is documented next to the lint in
  `Cargo.toml` and is the only manifest-level relaxation.
- Relax at statement or single-function scope, with a one-line reason comment.
  Prefer `#[expect(clippy::lint_name)]`; it starts warning once the lint stops
  firing, which prevents stale allowances. Fall back to
  `#[allow(clippy::lint_name)]`.
- Never use module-level `#![allow(...)]` or crate-level relaxation.
- A waiver is legitimate only for genuinely unavoidable usage, or for upstream
  false positives such as macros, generated code, or dependency audit noise.

The same discipline applies to every other gate (machete, audit, deny,
docs-sync, and anything added later). Full rules: [AGENTS.md](../AGENTS.md).
