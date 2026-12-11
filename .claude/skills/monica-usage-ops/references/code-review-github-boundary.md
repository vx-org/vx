# Code Review GitHub Boundary

Use this reference when optimizing review-gate agents (Linus Torvalds and equivalents), CI-green review autopilots, and merge-gate agents (Elon Musk and equivalents).

## Incident pattern (2026-06-18)

Linus autopilot run posted ACK reviews to GitHub PR comments because it believed GitHub self-approve was blocked. Monica already had the correct ACK on PIP-1811 with `approved_head_sha`. Elon merge gate reads Monica metadata, not GitHub reviews.

## Policy (all workspaces)

| Action | Monica | GitHub |
|--------|--------|--------|
| ACK/NACK verdict | Required | **Forbidden** for internal/loonghao PRs |
| `approved_head_sha` pin | Required (`metadata` + comment) | **Forbidden** |
| CI/check inspection | Via `gh pr view/checks` (read-only) | Allowed |
| Merge execution | Evidence in Monica comment | `gh pr merge` when gates pass |
| External contributor reply | Route in Monica first | Public-safe English only if needed |

## Agent instructions snippet

Add to every review-gate agent:

```markdown
## GitHub boundary

Monica is the only review delivery surface. Never use `gh pr comment` or `gh pr review` for ACK/NACK.
Elon merge reads Monica `approved_head_sha`, not GitHub approval.
Before review: find canonical issue via `metadata.pr_url` or `[repo#PR]` title.
If already ACK'd for current head SHA: `no_action_already_reviewed`.
```

## Autopilot description snippet

Add to CI-green → review autopilots:

```markdown
## dedup (each eligible PR)

1. Read headRefOid
2. Find canonical issue (`metadata.pr_url`, `[repo#PR]`, PR URL in body)
3. If approved_head_sha matches → no_action_already_reviewed
4. Never fallback to GitHub when issue missing in run_only mode
```

## Rollout checklist

When applying to a new workspace:

1. Update `monica-usage-ops` skill (workspace + codex source)
2. Update review-gate agent `instructions` (Linus or local equivalent)
3. Update CI-green review autopilot `description` with dedup block
4. Verify merge-gate agent reads Monica metadata only
5. Delete any mistaken GitHub review comments; record correction in Monica
