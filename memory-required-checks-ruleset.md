Merge gates say "required checks green", but the required set is usually far smaller than the full `gh pr checks` list — read the ruleset, not the check list:

```bash
gh api repos/<owner>/<repo>/rules/branches/<branch>
# → [{type:"required_status_checks", parameters:{required_status_checks:[{context:"..."}],
#      strict_required_status_checks_policy:false}}]
```

**Why:** In `loonghao/vx` the full PR board had ~90 checks and 7 macOS jobs sat queued for 2+ hours on runner-capacity starvation, blocking a merge that had zero failures. The ruleset required only `PR Title` and `CI Success` — both already SUCCESS — so the real gate was satisfied the whole time. Two agent runs burned ~64 minutes waiting for jobs that were never gate inputs.

**How to apply:** before treating pending checks as a merge blocker, resolve the required contexts from `rules/branches/<branch>` (fallback: `rulesets`, plus `branches/<branch>/protection` for classic protection) and judge only those. Treat `mergeStateStatus=UNSTABLE` (vs `BLOCKED`) as "pending non-required checks", not "failing". Non-required jobs stuck on runner capacity are not evidence either way — don't spend runs waiting on them, and don't re-run workflows with `concurrency: cancel-in-progress: true` (re-run cancels the queued run and pushes it to the back of the queue).

**Endpoint gotcha:** `/rulesets` and `/rules/branches/<branch>` return arrays expanded **per rule type** (`deletion`, `non_fast_forward`, `required_status_checks`); `id`/`name`/`enforcement` are NOT on those items, and contexts live under `parameters.required_status_checks[].context`. A `--jq '.[] | {id, name}'` projection yields all-null objects and looks like "no rules found" — dump the raw JSON before concluding that.
