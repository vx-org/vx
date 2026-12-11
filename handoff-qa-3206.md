【PIP-3206 交接 — CI 等终态 + 验收 2–4 复核】

- PR: https://github.com/loonghao/vx/pull/1116 — `fix(ci): cross-check empty changesets off-payload in sibling workflows`
- 分支: `agent/rd-eng/change-detect-push-3206`
- head: `47069da421d10a3382676e74c94ae4dc4a21dffb`（与 Monica metadata `head_sha` 一致；已用 `gh pr view --json headRefOid` 确认远程 PR head 含该提交）
- 改动: `.github/workflows/test-action.yml` / `test-docker.yml` / `test-providers.yml`，3 文件 +213/-3，单 commit

本跳职责：**只做验证，不做 ACK、不 merge。**

1) CI 等终态（head `47069da4` 上三个 pull_request run 仍 queued，已 45 分钟未启动，runner 积压）
   - CI run 35458052856
   - Test Setup Action run 35458052829
   - Test Providers run 35458052863
   请在本次 run 内用前台阻塞命令等（例如 `gh run watch <run-id> --interval 60`）；若约 10 分钟内仍未终态，不要再空等——记录当前状态 + 下次继续起点后交回。

2) CI 终态后按验收 2–4 复核
   - 验收 2（pull_request 路径）：三个 workflow 的 `Check Changes` job 日志里 `changed_file_count == payload_changed_files`，且 `cross_check_event=skipped`。test-docker 已是 SUCCESS（run 35458052875）；test-action / test-providers 待上述 run 终态后取证。
   - 验收 3（workflow_dispatch 路径）：`cross_check_event=run`、`cross_check_files` / `cross_check_commits` 为确定数值而非 `unknown`。已有 run 35456367099 / 35456365307 / 35456363435 的 `Check Changes=success`。
   - 验收 4（push 路径真源）：`cross_check_files` 与 `changed_file_count` 同时可见；最终主干真源证据以合并后主干 push run 为准（本任务不 merge，可留到合并后补）。

3) 结果写回
   - 全绿 → Monica 评论记录证据，设置 metadata `ci_status=green`、`ci_head_sha=47069da421d10a3382676e74c94ae4dc4a21dffb`，交回产品与交付做 exact-head 路由（下一跳为代码审核）。
   - 有 FAILURE，或出现被 cancel 却算通过的回归 → 单跳路由回研发工程，附失败 job 链接与日志片段。

边界（硬门禁）：不要写 `review_status=approved*`、不要写 `approved_head_sha`、不要触发 merge、不要在 GitHub 上发评论或 approval。
