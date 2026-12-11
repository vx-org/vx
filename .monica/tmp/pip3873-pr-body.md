## Summary

The crate `vx-core` was merged into `vx-runtime-core` (see `CHANGELOG.md`: "merge vx-core into vx-runtime-core"). `crates/vx-core/` no longer exists on disk, but several docs still referenced the old name, so following them sent the reader to a crate that is not there.

This is a factual documentation error, not a style issue.

## Changes

13 occurrences across four files:

| File | Count |
|------|-------|
| `docs/architecture/OVERVIEW.md` | 7 |
| `docs/CONVENTIONS.md` | 2 |
| `docs/advanced/contributing.md` | 3 |
| `llms-full.txt` | 1 |

`llms-full.txt` is a generated artifact. The repository's `llms-txt-generator` skill (`.codebuddy/skills/llms-txt-generator/SKILL.md`) describes an agent-driven workflow rather than shipping an executable script, so the file was updated by following that workflow: the affected architecture block was re-synced from the source docs and kept byte-width aligned with the surrounding box (all rows in that block are 59 display columns wide). No other part of the generated file was touched.

## Dependency column correction in OVERVIEW.md

The renamed name also appeared in the `Key Dependencies` column of the crate tables, so every dependency listed there was re-checked against the crates' `Cargo.toml` manifests on `main`.

A literal find-and-replace would have produced `vx-runtime-core | Runtime trait extensions | vx-runtime-core` — a crate depending on itself — and three rows named a dependency the crate does not actually have. Those cells now state the real dependencies:

| Crate | Was | Now | Evidence (`crates/<name>/Cargo.toml`) |
|-------|-----|-----|---------------------------------------|
| `vx-runtime-core` | `vx-core` | `vx-versions` | depends on `vx-versions` |
| `vx-runtime-archive` | `vx-core` | `—` | no internal dependencies |
| `vx-runtime-http` | `vx-core, vx-cache` | `vx-runtime, vx-cache, vx-paths, vx-console` | matches manifest |
| `vx-runtime` | `vx-core, vx-runtime-*, vx-paths` | `vx-runtime-core, vx-cache, vx-versions, vx-paths, vx-manifest, vx-system-pm` | matches manifest |
| `vx-system-pm` | `vx-core` | `vx-ecosystem-pm` | depends on `vx-ecosystem-pm` |
| `vx-ecosystem-pm` | `vx-core` | `—` | no internal dependencies |

`—` is the convention already used in the same column by the `vx-console` and `vx-metrics` rows.

Every crate name remaining in that column was verified to resolve under `crates/` on `main` via the GitHub contents API. `crates/vx-core` was the only name in the column that returns 404, which is exactly the defect being fixed.

## Scope

Documentation only. No file under `crates/` was modified.

Left unchanged deliberately:

- `crates/vx-cli/tests/init_detection_tests.rs` — the `crates/vx-core` string there is a test fixture (a generated `Cargo.toml` body), not a path reference.
- `CHANGELOG.md` and `docs/rfcs/**` — historical records that describe the repository as it was at the time; rewriting them would make them wrong.
- `.github/workflows/` — out of scope.

## Verification

- `grep -n vx-core` returns no match in any of the four files.
- `crates/vx-runtime-core/` exists; `crates/vx-core/` does not.
- `docs/advanced/contributing.md` is in the VitePress sidebar, so `docs-build-standalone` renders the changed page in CI.
- Commit author: `loonghao <hal.long@outlook.com>`.

## Follow-ups found but not fixed here

The same stale name survives in a few places outside the agreed scope of this change. They are separate concerns and were left alone to keep this diff reviewable:

- `docs/advanced/architecture.md` (3 occurrences) and `docs/zh/advanced/architecture.md` (3) — the Chinese mirror of the same architecture page.
- `docs/zh/advanced/contributing.md` (3) and `docs/advanced/plugin-development.md` (1) — a `vx-core = { workspace = true }` dependency snippet.
- `scripts/check-architecture.sh` — its `Layer 0` loop iterates a hard-coded crate list that starts with `vx-core`, so that crate is silently never checked. This is a functional gap, not just a label.
- `scripts/test.sh` — `vx-core` appears only in a usage comment.
- `docs/architecture/OVERVIEW.md` lists `vx-runtime-core` in both the Layer 0 and Layer 1 tables. The two rows were distinct before the merge and the rename makes the duplication visible; `vx-runtime-core` depends only on `vx-versions`, so it belongs in Layer 0. Collapsing them into one row is a structural edit that was kept out of this change.

Note: `docs/integrations/cursor.md` references `.cursor/rules/vx-core.mdc`, which is a real file on disk and correctly named. It is not a crate reference and was not touched.
