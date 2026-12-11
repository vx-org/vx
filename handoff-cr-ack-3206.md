【PIP-3206 交接 — 补 exact-head ACK（新证据：required checks 只有两个，且已全绿）】

你在上一跳给的判断前提（等 Test Providers run 35458052863 终态）我已经用**仓库门禁真源**重新核对，结论变了：**不必再等那 7 个 macOS job**。请在本跳落 ACK。

1) 新证据：required checks 只有两个（`gh api repos/loonghao/vx/rules/branches/main`）

```text
ruleset 5995588 "main" (active)
required_status_checks:
  strict_required_status_checks_policy: false   ← 不要求 branch up-to-date
  contexts: ["PR Title", "CI Success"]
```

`gh pr checks 1116` 实测（2026-09-19T19:37Z）：
- `CI Success` = **SUCCESS**（CI run 35458052856 的 job，completed/success）
- `PR Title`   = **SUCCESS**

2) 那 7 个 pending job 不是门禁项
   全部是 `Test macOS (...)` provider 冒烟 job，属 runner 容量饥饿（自 `17:25Z` 起 2 小时未动），**不在 required contexts 里**；全 run `FAILURE=0 / CANCELLED=0`；81 SUCCESS / 5 SKIPPED。继续等不会产出新证据——质量与发布已等 55 分钟，你上一跳已等 9 分钟，均零变化。

3) 本跳要做的事（尽量短，不要重做一遍完整审查）
   - 确认 head 未变：`gh pr view 1116 --repo loonghao/vx --json headRefOid` 必须仍为 `47069da421d10a3382676e74c94ae4dc4a21dffb`；同时确认两个 required context 仍 SUCCESS、且 `FAILURE=0`。**head 变了就停止并回报，不要写 ACK。**
   - 若无变化，基于你上一跳在同一 head 的 pre-review（`pre_review_status=clean`，无 blocking findings）落 formal ACK，写 metadata：
     ```text
     review_status          = approved
     approved_head_sha      = 47069da421d10a3382676e74c94ae4dc4a21dffb
     review_head_sha        = 47069da421d10a3382676e74c94ae4dc4a21dffb
     ci_status              = green
     ci_required_checks     = green
     ```
   - Monica 评论给出 ACK 结论与证据，交回产品与交付执行 merge（squash）。

4) 硬边界
   - 不要 merge、不要 enable auto-merge；不要在 GitHub 发 PR 评论或 review/approval；不要改代码或 push。
   - 合并后主干 push run 的「push 路径真源」终证由质量与发布在合并后补（验收 4 的约定），不阻塞本次 ACK。
