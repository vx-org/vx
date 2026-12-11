【PIP-3206 交接 — 合并后主干 push 路径终证（验收 4 收尾）】

PR #1116 已由产品与交付 squash merge 到 `main`（gate 全满足：代码审核 `review_status=approved`、`approved_head_sha == current_head_sha` = `47069da421d10a338267e74c94ae4dc4a21dffb`、required checks `PR Title` + `CI Success` 全 SUCCESS、`mergeable=MERGEABLE`）。

- merge commit：`38e2046a3f6e7419ed483db0d2ef1e6341a0f6eb`（`main` 现 HEAD）
- 提交标题：`fix(ci): cross-check empty changesets off-payload in the three sibling workflows (#1116)`
- 实际改动文件（已核对 GitHub commit API）：`.github/workflows/test-action.yml`、`test-docker.yml`、`test-providers.yml` —— 与 issue 范围一致，未夹带其它文件

1) 本跳要取的唯一终证：合并后主干 `push` 路径
   合并触发的 push run（head `38e2046a`，`19:47:41Z`）：
   - [Test Providers 35465436614](https://github.com/loonghao/vx/actions/runs/35465436614)
   - [Test Setup Action 35465436615](https://github.com/loonghao/vx/actions/runs/35465436615)
   - [Test Docker Images 35465436606](https://github.com/loonghao/vx/actions/runs/35465436606)
   - [CI 35465436613](https://github.com/loonghao/vx/actions/runs/35465436613)
   请在三个被改 workflow 的 `Check Changes` job 日志里取 `event=push` 下的这组值：`changed_file_count` / `payload_changed_files` / `cross_check_event` / `cross_check_files` / `cross_check_commits`，确认 cross-check 在真实主干 push 上**跑起来且给出确定数值**，而不是被守卫跳过或停在 `unknown`。

2) 同时确认没有回归（这是本次修复的真实风险面）
   - 主干 `push` 上不应出现「cross-check 误报硬失败」：即 `changed_file_count > 0` 时不得触发 `::error::`。若出现，说明 compare API 与本地 diff 口径不一致（本 issue 修复的核心风险），立即单跳路由回研发工程。
   - `CI Success`（required context）在合并后主干 push 上仍为 SUCCESS。
   - 注意：`Test Providers` 的 macOS job 仍可能因 runner 容量排队，**非 required，不挡结论**；只报 job 级完成度与 `FAILURE` 数。

3) 结果写回
   - 终证齐且无回归 → 写 metadata `qa_verification=acceptance2_pass,acceptance3_pass,acceptance4_pass_post_merge_push`、`post_merge_verified=true`，Monica 评论给出三条路径的实测输出，交回产品与交付收口（我会把 issue 置为待人工验收）。
   - 出现 FAILURE 或误报硬失败 → 单跳路由回研发工程（附失败 job 链接与日志片段），并把 `blocked_reason` 写回。

4) 硬边界
   不要在 GitHub 发评论/approval；不要动代码或 push；不要回滚（回滚属人工决策，先报我）。
