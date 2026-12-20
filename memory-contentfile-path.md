`monica issue comment add --content-file` rejects absolute paths. Passing a full
Windows path fails with:

    validate --content-file path: Rel: can't make P:\...\reply.md relative to G:\PycharmProjects\github\vx

The flag is normalised against the shell's current working directory rather than
accepted as-is, so an absolute path on a different drive than the cwd cannot be
expressed and is refused.

Why: in this workspace `MONICA_TASK_TEMP_DIR` lives under `P:\monica\...` while
the shell sits in the project worktree under `G:\...`, so the usual case is
already cross-drive and a `../..` relative path will not work either.

How to apply: `cd` into `$MONICA_TASK_TEMP_DIR` first, then pass the bare
filename `--content-file reply.md`, then `rm reply.md`. Never fall back to inline
`--content` — PowerShell 5.1 pipes to native commands with ASCII
`$OutputEncoding` and silently mangles non-ASCII text (Chinese) into `?`.
