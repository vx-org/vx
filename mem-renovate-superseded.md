Before ACK-ing a Renovate dependency/lockfile PR, check whether the target version is **already on the default branch**. If it is, the PR is superseded: verdict is `changes_requested` with recommendation `close_pr_do_not_merge`, not an ACK — even when CI is green and the diff itself is technically correct.

Two cheap checks that settle it:

1. Read the lockfile at the default branch and compare the target crate version + checksum against the PR head:
   `gh api repos/<o>/<r>/contents/Cargo.lock?ref=<default-branch> --jq .content | base64 -d`
   Identical version + checksum ⇒ the headline change is a no-op against the default branch.
2. Read the PR's bot comments. Renovate states it plainly when a PR should die: `- abandoned` in the title, plus *"Edited/Blocked Notification"* and *"This PR has been flagged for autoclosing … Please close/delete it manually"*.

Why: a stale lockfile PR's remaining diff is re-resolution noise from an old dependency graph — e.g. vx-org/vx#1114 would have pulled `windows-sys` for 7 crates from 0.61.2 on main **down** to 0.52.0 and reverted `workspace-hack` to a three-week-old feature set. Green CI on the old branch validates nothing about the post-rebase result.

How to apply: superseded + `mergeStateStatus=DIRTY` + renovate autoclosing notice together are decisive — recommend closure to the repo maintainer, and do not populate `approved_*` gate fields. Verified on PIP-4780 (vx-org/vx#1114, hyper 1.11.1 already on main since 2026-09-20).
