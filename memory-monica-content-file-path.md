`monica issue comment add --content-file` rejects absolute paths outside the current working directory: `validate --content-file path: Rel: can't make <abs path> relative to <cwd>`. Fix: run the CLI from inside the file's directory and pass the bare filename, e.g. `( cd "$MONICA_TASK_TEMP_DIR" && monica issue comment add <issue-id> --parent <cid> --content-file reply.md --output table )`.

**Why:** the path validator resolves the argument relative to cwd and errors on any absolute path outside it, so the documented PowerShell `Join-Path $env:MONICA_TASK_TEMP_DIR 'reply.md'` pattern fails when the shell is not launched from that directory.

**How to apply:** write `reply.md` into `MONICA_TASK_TEMP_DIR`, then use a subshell `cd` (so cwd does not persist) and pass a relative filename. Do not fall back to `--content-stdin` (PowerShell 5.1 drops non-ASCII), and do not copy the file into the repo working tree.
