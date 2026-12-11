【PIP-3206 交接 — exact-head 审核（先 pre-review，CI 终态后才落 ACK）】

- PR: https://github.com/loonghao/vx/pull/1116 — `fix(ci): cross-check empty changesets off-payload in sibling workflows`
- 分支: `agent/rd-eng/change-detect-push-3206`
- 待审 head: `47069da421d10a3382676e74c94ae4dc4a21dffb`（单 commit；3 文件 `+213 / -3`：`.github/workflows/test-action.yml`、`test-docker.yml`、`test-providers.yml`）
- 前序：研发工程实现并自测；质量与发布已完成验收 2–4 独立复核（见下）

1) exact-head 审核（范围与要点）
   - 先确认 GitHub 上的 head 就是待审 SHA：`gh pr view 1116 --repo loonghao/vx --json headRefOid,mergeable,baseRefName`（产品与交付 18:1x 实测 `47069da4…dffb` / `MERGEABLE` / base `main`）。**head 变了就停止审核并回报**，不要审旧 head。
   - 审核内容：三个 workflow 新增的「cross-check #2」（`pull_request` 以外事件才跑），真源为 `GET /repos/{o}/{r}/compare/{base}...{head}` 与 `BASE..HEAD` 提交范围；任一真源与「检测到 0 文件」冲突即 `::error::` + `exit 1`。
   - 必须确认的反模式禁令未破：守卫条件仍是 `-gt 0`（**未**放宽为 `-ge 0`）；`pull_request` 路径仍由 payload 校验独占（证据 `cross_check_event=skipped`）；未触碰 `ci.yml`。
   - 已核对过的 public-safe 项（可复核但无需重做）：PR 标题 `fix(ci): …`、正文英文、无 AI attribution footer、无 Monica/内部 ID、无本地路径。

2) 质量与发布已复核的结论（19:1x UTC）
   - 验收 2 `pull_request`：test-docker run 35458052875 SUCCESS，`changed_file_count=3` / `payload_changed_files=3` / `cross_check_event=skipped`；test-action run 35458052829 14/14 job 全 success（同三值）；test-providers run 35458052863 的 `Check Changes` `completed/success`。
   - 验收 3 `workflow_dispatch`：三个 run（35456367099 / 35456365307 / 35456363435）全 success，`cross_check_event=run`、`cross_check_files=3`、`cross_check_commits=1`，未停在 `unknown`。
   - 验收 4 `push`：真实主干区间 `6e18fd15..a3c66487` 复跑得 `changed_file_count=7` / `payload_changed_files=0` / `cross_check_files=7` / `cross_check_commits=1`，并有故障注入反向验证（`::error::` + `exit 1`）；最终主干真源证据按 issue 约定留到合并后主干 push run。
   - 门禁：`FAILURE=0`、`CANCELLED=0`。

3) CI 未终态的尾部（**唯一挡点**）
   剩余 8 个 job 全部是 macOS job，属 GitHub runner 容量饥饿，与代码无关：
   - CI run 35458052856：15/16 完成，1 in_progress
   - Test Providers run 35458052863：41/48 完成，7 queued
   - Test Setup Action run 35458052829：14/14 完成
   请在本次 run 内做**一次**前台阻塞等待（≤10 分钟），用 job 级信号判断（run 级 `status` 恒为 `queued` 不可信）：
   ```bash
   gh api "repos/loonghao/vx/actions/runs/35458052863/jobs?per_page=100" --jq '[.jobs[]|select(.status=="completed")]|length'
   gh api "repos/loonghao/vx/actions/runs/35458052856/jobs?per_page=100" --jq '[.jobs[]|select(.status=="completed")]|length'
   ```
   **不要 re-run**：三个 workflow 都是 `concurrency: cancel-in-progress: true`（group 按 PR 号），重跑会把排队 run 取消并塞回队尾。等待超预算就不要再等，记录状态交回。

4) 结果写回（关键，避免门禁死锁）
   - **CI 终态且 `FAILURE=0`** → 写 metadata：`review_status=approved`、`approved_head_sha=47069da421d10a3382676e74c94ae4dc4a21dffb`、`review_head_sha=47069da421d10a3382676e74c94ae4dc4a21dffb`、`ci_status=green`，Monica 评论给出 exact-head ACK 与证据，交回产品与交付执行 merge。
   - **CI 仍未终态** → 只做 pre-review：**禁止**写 `review_status=changes_requested`、**禁止**写 `review_head_sha`、`approved_head_sha`（会触发 re-request 门禁死锁：head 未变则后续无法再路由代码审核）。改用 `pre_review_status=clean|findings` + `pre_review_head_sha=47069da421d10a3382676e74c94ae4dc4a21dffb`，评论里列出 findings 与「待 CI 终态后由下一跳补 ACK」，交回产品与交付。
   - **发现 blocking findings**（无论 CI 状态）→ 同上写 `pre_review_status=findings`，交回产品与交付，由我单跳路由回研发工程修。

5) 硬边界
   不要 merge、不要 enable auto-merge；不要在 GitHub 发 PR 评论或 review/approval（审核结论只写 Monica）；不要改代码或 push 提交。
