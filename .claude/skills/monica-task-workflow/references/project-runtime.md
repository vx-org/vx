# Project and runtime collaboration

## Code source and isolation
- Read the live project resource binding, selected repository, target branch, current runtime and its configured cache/work root. A local directory on another machine is not a usable checkout on this machine.
- When a repository is configured, inspect any existing checkout and its remote/branch/status. If no usable checkout exists, clone that repository into the selected runtime's configured root; prepare an isolated task branch/worktree from the agreed base. When Git was configured after the first run, re-resolve the binding before subsequent code changes; do not keep silently using an old empty scratch directory.
- Preserve uncommitted work and existing task directories. Never reset/clean/force-checkout a user's checkout to get a clean start. Fetch permission or network failures are blockers to repository work, not reasons to rebuild a substitute project.
- Use an existing repository for implementation. Creating a remote repository, changing group permissions, merging or publishing requires the relevant user authorization and project gate. A request to make a tool, a child task, a missing path or an available privileged token does not authorize repository creation.

## Paths and identity
- Resolve root configuration for the actual runtime/machine. Keep clones, worktrees, task scratch files and downloaded task attachments under the applicable configured roots; do not substitute another user's path or hardcode a default user-home cache. If the runtime API or permissions cannot apply that configuration, report the limitation rather than claiming it was fixed by a prompt.
- Keep different chat sessions in their own directories; preserve continuity within a session. Do not delete locks or move an active task merely to bypass a wait.
- Task authority comes from the initiating user's delegated context and project permissions. Do not substitute an Agent owner's, daemon's, hallong's, or another user's credentials when access is denied.
- Resolve commit identity from the user's/project's explicit configuration. For hallong's GitHub work use loonghao <hal.long@outlook.com>; other users retain their identity. Prefer command-scoped identity when worktrees share Git configuration. Never invent credentials.

## Delivery
- For an implementation task requiring shared collaboration, commit the scoped changes, push the authorized task branch, and create/update the project's PR (GitHub) or MR (Gongfeng) with test evidence. Honor an explicit local-only request. Read-only analysis does not require an empty commit or PR.
- Do not equate local changes with remote delivery or a PR with deployment. Verify the returned branch/PR/MR URL and current head. Report authentication blockers with the remaining action, without exposing tokens.
- Required checks must pass on the final head. Preserve existing exact-head reviewer ACK and release-value gates before merge/release. Keep internal Monica routing and identifiers out of public descriptions.
- For DCC-MCP UI tasks, use the project-owned dcc-cua/ui-control route and report provider version, PID and HWND before observation/input; do not silently replace the route with generic UI automation.
