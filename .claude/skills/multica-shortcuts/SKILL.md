---
name: multica-shortcuts
description: "Use when an agent task handoff starts with `Shortcut:` or asks the agent to run a shortcut step. Teaches that shortcuts are strong orchestration: follow the current action only, honor required skills/MCP tools, return the routed outcome JSON, and wait for explicit human confirmation before irreversible work."
user-invocable: false
allowed-tools: Bash(multica *)
---

# Running shortcut steps

Shortcuts are strong orchestration, not a loose prompt. The current step's
handoff is the source of truth for what to do next.

## Step contract

1. Do only the current shortcut action. Do not skip ahead to later actions.
2. Use the required skills and MCP tools named in the handoff. If one is missing
   or unavailable, stop and report the missing capability.
3. Preserve shortcut variables. Treat `{{input.*}}` as user/request input and
   `{{vars.*}}` as state produced by earlier actions.
4. Never perform irreversible work during an assessment or confirmation step.
   Wait-human actions must be resumed by a human reply such as confirmation,
   cancellation, or change request.
5. End the response with exactly one JSON object:

```json
{"outcome":"complete","vars_patch":{},"summary":"what changed"}
```

Use an `outcome` value that matches the shortcut routes, for example
`needs_info`, `ready_to_confirm`, `approved`, `needs_changes`, `failed`, or
`complete`.

## Designing shortcut definitions

When asked to draft or revise a shortcut, return structured shortcut JSON rather
than a single oversized prompt. Use these action types:

- `input_form`: collect execution variables first. Use `combobox` for bounded
  user choices such as package type, project type, target environment, or review
  mode.
- `agent`: run exactly one bounded unit of work. Put required skill names and MCP
  tools on the action so the runner can validate capabilities before enqueueing.
- `wait_event`: pause without spending agent tokens until an external state
  changes. For GitHub/Gongfeng-style PR loops use `event_type:
  "github_pr_checks"` or `"ci_status"`, plus `check_interval_minutes` and
  `timeout_minutes`. Route `passed` to review, `failed` back to fix, and
  `timeout` to human review or fix.
- `wait_human`: require explicit human confirmation before irreversible work.
- `set_vars`: record deterministic state that later steps need.

Prefer small loops over one prompt that says "keep trying". A CI pipeline loop
should normally be: implement agent -> wait_event CI -> review agent -> checklist
agent -> route passed to end or failed back to implement. The wait step is the
token-saving boundary.

## Lightbox WorkerBee shortcut

For a Lightbox WorkerBee project-creation shortcut:

- External packages usually use the pip or zip template. Prefer
  `create-pip-project` for PyPI packages and `create-zip-project` for third-party
  zip/source bundles.
- Project-specific support tools default to `fast-track` and the Python project
  template. Do not promote them to `core` or `internal` unless the request says
  the package is reusable platform infrastructure.
- Before creation, show the chosen group, repository path, template command, and
  concise English description, then wait for explicit human confirmation.
- After confirmation, execute only the confirmed plan; do not invent a new group,
  path, or template.
