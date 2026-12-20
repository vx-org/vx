## Problem

`chore: release v0.9.33` (#1099) cannot be merged: its merge state is `BLOCKED`
even though every check on it passes.

The `main` ruleset requires two status checks, `PR Title` and `CI Success`.
`ci.yml` reports `CI Success` from its `ci-success` job, but a release pull
request is opened with `GITHUB_TOKEN`, so no `pull_request` event fires and
`ci.yml` never runs for it. The release gate is the only thing that can satisfy
the requirement for those pull requests — and it posted its status as
`CI / CI Success`, the display form `gh pr checks` shows, not the required
context. The required check never matches, so the release pull request stays
`BLOCKED` with nothing red to look at.

## Fix

Post the release gate status under the required context `CI Success` in both
publishers:

- `release-please.yml` (the push path that reports the head directly)
- `ci-release-pr.yml` (the `pull_request_target` fallback)

## Verification

- `scripts/tests/test_release_please_workflow.py` gains
  `test_release_statuses_use_the_required_check_names`, which asserts both
  publishers use `CI Success` and neither reintroduces `CI / CI Success`.
- Full scripts suite: 137 tests, all passing.
- Both workflow files parse as valid YAML.
