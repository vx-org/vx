# VX Testing Scripts

This directory contains helper scripts used around repository validation. For provider coverage, the **current source of truth** is the `vx test --ci` flow plus the recipes in `justfile`.

## CI change selection

`ci_plan.py` reads the GitHub event and Git history using Python 3.11+ before
any native build. CI, CodeQL, benchmark, Docker, Action and Provider workflows
use its outputs. Run the routing tests with
`vx python -m unittest discover -s scripts/tests -p test_ci_plan.py`.

- PRs use the branch point and the PR head. Pushes use the full before/after
  range. Both sides of a rename count. Missing or suspect diffs select full
  validation, as do manual runs. The full CI input also enables coverage.
- README changes use offline link checks. Site changes build VitePress once,
  in CI on PRs and in the Pages workflow on main.
- Source changes include downstream packages from Cargo.lock. Test changes
  select the owning package. Keep the extra build-script edges in sync with
  `crates/vx-cli/build.rs` and the smoke-test inputs with their workflows.
- The required CI gate checks the selected jobs. Release validation and
  publishing keep their own triggers and evidence.

## Recommended Provider Test Entry Points

### Local development

Use the `justfile` recipes first:

```bash
# Static provider checks (fastest)
vx just test-providers-static

# Full provider CI flow in a temporary store
vx just test-providers

# Full provider CI flow with JSON output
vx just test-providers-json

# Focus on a runtime subset
vx just test-runtimes "node,go,uv"

# Match the quick CI smoke set
vx just test-ci-quick
```

These commands map directly to the runtime-aware `vx test --ci` implementation and stay aligned with the repository workflow.

### GitHub Actions

The repository provider workflow lives in:

- `.github/workflows/test-providers.yml`
- `.github/scripts/discover-providers.sh`
- `.github/scripts/summarize-test-results.sh`

That workflow dynamically discovers CI-testable runtimes, chunks them per platform, and runs `vx test --ci` across Linux, macOS, and Windows.

## Legacy Helper Scripts

The repository still includes:

- `test-all-providers.sh`
- `test-all-providers.ps1`

They are convenience helpers for ad-hoc local experimentation, but they are **not** the authoritative CI path. When you need parity with the main workflow, prefer `vx just test-providers`, `vx just test-runtimes`, or the GitHub Actions workflow above.

## Common Workflows

### Fast validation before a PR

```bash
vx just test-providers-static
vx just test-ci-quick
```

### Investigate a specific runtime failure

```bash
vx just test-runtimes "python"
vx just test-runtimes "node,go"
```

### Reproduce the full provider matrix locally

```bash
vx just test-providers
```

## Notes

- Prefer `vx just ...` over calling tools directly.
- Prefer `vx test --ci` over older manifest-specific assumptions.
- For cacheable CI runs, use `--vx-root` instead of `--temp-root`.
