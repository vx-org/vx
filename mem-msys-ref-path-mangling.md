---
Git Bash(MSYS) 会篡改 `ref:path` 参数，导致文件存在性检查误报 ABSENT
---

在 Git Bash / MSYS 环境下，`git cat-file -e "origin/main:scripts/check_lockfile_drift.py"` 这类 `<ref>:<path>` 参数会被路径转换改写：参数实际变成 `origin\main;scripts\check_lockfile_drift.py`，git 报 `Not a valid object name`，于是 `&& echo PRESENT || echo ABSENT` 走到 ABSENT 分支——**文件其实存在**。

我曾据此误判 main 上缺少某个工作流文件，差点写出错误结论（`git grep -l` 却能在同一 ref 上找到该文件，这个矛盾就是信号）。

修法：在命令前加 `export MSYS_NO_PATHCONV=1`，或用 `git ls-tree <ref> <dir>/` 交叉验证，或对同一结论用两种命令核对。

`origin/main:Cargo.lock`（冒号后直接跟文件名）不会触发转换，`origin/main:.github/workflows/x.yml`（冒号后以 `.` 开头）会触发——同一个循环里两种结果并存，最易被忽略。

关联：[[vx-lockfile-drift-check]]
