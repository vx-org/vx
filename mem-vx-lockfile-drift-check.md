---
vx renovate lockfile PR：CI 绿灯不等于没有倒退边
---

审核 vx 的 `Cargo.lock` / renovate 依赖 PR 时，CI 全绿不能作为"无依赖倒退"的证据：`.github/workflows/lockfile-drift.yml` 是后来才加到 main 的，任何在此之前的 head 都没有跑过这条门禁。

验证步骤（只读写 lockfile 文本，不构建、不执行 PR 代码）：

1. 确认门禁是否覆盖该 head：`git cat-file -e "<head>:.github/workflows/lockfile-drift.yml"`。head 与 base 都没有 → 该检查从未运行，CI 绿灯不覆盖倒退边。
2. 取 main 版本的检查器实跑：`git show origin/main:scripts/check_lockfile_drift.py > <dir>/check_lockfile_drift.py`，然后
   `python3 -I <dir>/check_lockfile_drift.py --base <分支点 base> --head <head> --title "<PR 标题>" --format text`
   exit 1 = 有倒退边。
3. 用**分支点 base** 而不是当前 main 做 base：PR 与 main 冲突时脚本会回退成 `merged from: head (merge conflict)`，结果会把 main 自身几个月的推进（libc/tokio/hyper 等几十条）算成该 PR 的倒退，误判。

根因形态：`windows-sys 0.52` 与 `0.61` 因 hakari 同时在 lockfile 里，而 `colored`/`errno`/`is-terminal`/`tempfile`/`winapi-util` 等用的是开区间 req（`>=0.52, <0.62`、`>=0.48, <=0.61`），所以这些边是"自由边"——`cargo update -p <crate> --precise <ver>` 每次都可能把它们从 0.61.2 翻回 0.52.0。判定时对比 main 上同版本依赖的边：main 没翻，就不是 bump 的必然后果，属于可避免的解析结果。

同时查一下 main 是否已经含有该 bump（`git show origin/main:Cargo.lock | grep -A2 'name = "<crate>"'`），以及是否有同名 bump 的 PR 已合并——重复 PR 合并后只剩倒退边，应建议关闭而不是 rebase。

关联：[[msys-ref-path-mangling]]
