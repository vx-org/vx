## What

Adds a normative baseline for how `[tools]` entries are written in `vx.toml`, plus the
`vx.lock` and `[settings]` policies that go with them.

- `docs/guide/tool-pin-baseline.md` (and the `docs/zh/` mirror)
- both guide sidebars in `docs/.vitepress/config.ts`

## Why

Twelve repositories in one organisation currently answer "how do I pin a tool?" five
different ways. Two of those ways are defects waiting to happen:

- the same tool pinned in two places that can disagree (`rust = "1.95"` in `vx.toml`
  next to a `rust-toolchain.toml`), where only one wins and nothing says which;
- floating pins (`python = "latest"`, `rust = "stable"`) that record no version at all.

## Rules

Three tool classes (runtime / build tool / artifact) and five rules:

- **R1** one source of truth per tool — a native pin file wins, `vx.toml` does not repeat it
- **R2** no floating channels (`latest` / `stable` / `nightly` / `*`) on runtimes
- **R3** exact patch and artifact pins carry a trailing comment with the reason
- **R4** no config that restates a vx default
- **R5** exceptions are inline comments, not external docs

`vx.lock` is committed and regenerated whenever `[tools]` changes, guarded by
`test -f vx.lock && vx lock --check` (the command exits 0 when the lock is absent, so the
existence check has to come first).

`[settings]` is deleted where it only restates defaults: `auto_install` already defaults to
`true`, and `cache_duration` / `parallel_install` are parsed and emitted by `vx init` but
never read during resolution.

## Scope

Documentation only — no resolver, provider, or CLI behaviour changes in this PR.
