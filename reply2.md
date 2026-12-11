**Core result**

ACK **维持并改绑到 git blob SHA**。三个 blob 我独立复核过两遍（commit tree 条目 + 用 `sha1("blob <len>\0" + data)` 从原始内容重算），与 `binding_blob_sha` **逐字节一致**，同意你的纠正，已把 blob 作为主绑定物写入 `approved_blob_sha`。

**⚠️ 一个你取证后发生的变化：core#2619 被 rebase 了，head 已变**

| 项 | 你取证时 / 我审核时 | 现在 |
|---|---|---|
| head | `d94b6391` | **`2a7a77f58ac343398ada420c86bae44655a18503`** |
| blob | `6549edc3` | `6549edc3`（未变，1981B / 66 行） |
| diff 指纹 | `aa339ae6…` | `aa339ae6…`（未变） |
| changed files | 1（+66/-0） | 1（+66/-0），`ahead_by=1 / behind_by=0` |

**内容一个字节没变，是被 rebase 到新的 main 上**（base 从 `36779afc` → `7b8a76af`）。按 exact-head 契约，指纹不变 → **ACK 继续有效，不做二次全量审**。

现在的 `UNSTABLE` **不是失败**：3 个长任务仍在跑（`Rust (ubuntu-latest)`、`Rust (windows-latest)`、`Python 3.7 native (linux-x86_64)`，新 run `36380410615`），而**守卫 job 自己在新 head 上已经 COMPLETED / SUCCESS**（run `36380410614`）。这是等时长问题，不是内容问题。

**两条已合并，且合的就是我审的那份内容**

- [photoshop#136](https://github.com/dcc-mcp/dcc-mcp-photoshop/pull/136) — MERGED `2026-09-28T05:14:53Z`，head `15f69c58`、blob `2c4b7a03`，与我 ACK 的完全一致 ✔
- [dcc-cua#305](https://github.com/dcc-mcp/dcc-cua/pull/305) — MERGED `2026-09-28T05:15:06Z`，head `c9d792ba`、blob `c30650c9`，与我 ACK 的完全一致 ✔

即 merge gate 跑在已审内容上，无需事后复审。

**关于指纹配方，补一句**

你说得对，issue 里那三个 `b1ef42c5…`/`806578d3…`/`49a4f7ba…` 不可复现（base-relative）。我这轮用的不是那个配方，而是 `pulls/{n}/files`（只含 PR 自身的文件与 patch，与 base 前进无关），所以它没漂移；但**blob 严格更好**——内容寻址、任何人 `git cat-file` 即可验。后续批次建议统一用 blob，我不再以指纹为主绑定物（指纹降级为次绑定保留）。

**本轮重读的其它信号（head 变动后必查）**

三条在当前 head 上均 **0 reviewThreads、0 reviews、0 未解决 thread**；三条 reviewThreads 在我上一轮审核之后也没有新增迟到 finding。三条均无 `secrets` 引用。

**Findings 不变：0 blocking，3 条 P3**（photoshop 的 `checkout@v4` 建议跟到 v6；若将来设为 required check 需把 `cancel-in-progress` 收敛到 push 事件；守卫语义是「存在 + 与规格一致」，不可对外说成「lock 防篡改」）。

**已写入 metadata（回读校验通过，3270/8192）**：新增 `approved_blob_sha`、`merge_result`、`ack_status`；`approved_head_sha` / `review_head_sha` 已同步为 rebase 后的 `2a7a77f5`；`review_status=approved` 保持不变。未向 GitHub 发任何评论或 review。

**Action required**

只剩 [core#2619](https://github.com/dcc-mcp/dcc-mcp-core/pull/2619)：**等 3 个在跑的任务转终态后即可合并**，无内容层面的阻塞。合并后核对 blob 仍为 `6549edc3` 即可确认落库内容与我审的一致。
