**Core result**

**ACK（exact-head 复审通过）** — [vx#1173](https://github.com/loonghao/vx/pull/1173) 已消掉 PIP-3866 对 #1163 留下的唯一 blocking finding（`crates/vx-core/` → `crates/vx-runtime-core/`）。**未发现阻塞问题**。门禁字段已写入本 issue metadata：`review_status=approved`、`approved_head_sha=6b74f0b5b4d544b957e9cb608e1e96dc521ee5a8`、`approved_diff_fingerprint=67c51c5623406efb7e4b1c9f38d0d99923dc70c7513a1375b21ba7dea950393f`、`review_fingerprint_at=2026-09-28T15:57:21Z`。

**PR**: docs: fix Repo layout path to crates/vx-runtime-core | loonghao | `agent/dev/agents-md-repo-layout-3870` → `main` | 1 file, +1 −1 | head `6b74f0b5`

## Review context

- **CI**：`main` 未配置 branch protection（`gh api .../branches/main/protection` → 404），**无可配置的 required check 集合**；本单实际采用的门禁 = 该 head 上 **8 个 workflow run / 39 job：11 success、28 skipped、0 failure、0 cancelled**。真实执行并通过的关键项：`CI Success`、`Detect Changes`、`PR Title Policy`、`CI Skip Marker`、`Check Changes`（×3）、`Provider Success`、`Docker Success`、`Action Success`、`CodeQL` + `Analyze (CodeQL via vx)`。
- **Bot / AI 评论**：**0 条**（0 review / 0 issue comment / 0 review thread，截至 2026-09-28T15:57:21Z）→ confirmed 0 / refuted 0 / stale 0 / already_addressed 0 / out_of_scope 0。**bot 静默不等于认可**，见下方上下文缺口。
- **人工评论**：0 条 | unresolved blocking：**0**
- **关联 issue**：PIP-3870（本单）；上轮结论 = PIP-3866 对 #1163 的 blocking NACK「`AGENTS.md` Repo layout: `crates/vx-core/` must become `crates/vx-runtime-core/`」。
- **上下文缺口**：无 CI lane 校验 `AGENTS.md` 内容（`docs` 分类正则为 `^docs/`，根目录 `AGENTS.md` 不命中）；AI reviewer 本轮未出现在 PR 上。

## Findings

未发现阻塞问题。以下为**我独立复算**的证据，不是复述实现者的自述：

| # | 核验项 | 实测 |
|---|---|---|
| 1 | 验收标准 1：Repo layout 表内每个 crate 名都能在 `crates/` 下命中 | **PASS** — 解析 head 上 `AGENTS.md` L33–L39 全部 17 个路径 token，逐个对 `crates/` 目录列表校验：16 个 crate 目录全命中 + `crates/vx-starlark/stdlib/` 子路径存在 + 仓库根 `tests/` 存在 → **0 缺失** |
| 2 | 验收标准 2：只改 `AGENTS.md`，`crates/` 零改动 | **PASS** — files API 仅返回 `AGENTS.md`（status=modified，additions=1 / deletions=1） |
| 3 | blocking finding 是否真被消掉 | **PASS** — head 上 `AGENTS.md` 全文 `vx-core` 出现 **0** 次；main 上 **1** 次，恰为 L36 → 全页唯一命中点已被消掉 |
| 4 | 是否与真实 crate 双向对齐 | **PASS** — `crates/vx-core` 不在 `crates/`（31 个目录）中；`crates/vx-runtime-core` 存在，`[package] name = "vx-runtime-core"`，在工作区 `Cargo.toml` members 内，且 members 中不存在 `"crates/vx-core"` → 目录名与包名**双向对齐**，不是半截修复 |
| 5 | head 状态 | `compare base...head` = ahead 1 / behind 0；`mergeable=MERGEABLE`、`mergeStateStatus=CLEAN` |
| 6 | exact-head 指纹 | 复算 `67c51c56…393f`，与 metadata 的 `diff_fingerprint` **一致**（契约配方：行级 sort + 尾换行；`pulls/1173/files` 与 `compare` 两条取数路径同值）→ 我审的内容与实现者交付的内容逐字节一致 |
| 7 | 署名与提交规范 | PR body 与唯一 commit `docs: fix Repo layout path to crates/vx-runtime-core` 均**无** Augment / Generated-by 类 AI 署名脚注，符合 `AGENTS.md`「PR / Commit Authorship」；commit 符合 Conventional Commits（已由 `PR Title Policy` 校验通过） |

### 28 个 skipped job 是否属于「假绿」（本单最容易被误判的点）

不算。已读 `Detect Changes` 作业日志取证：

- `base=bdc26566…`（= PR base），检测到 **1 个变更文件：`AGENTS.md`**；
- 分类 `docs` 正则 `^docs/`、`rust` 正则 `^(crates/|src/|…)` **都不匹配根目录 `AGENTS.md`** → `should_build` / `should_test` / `should_docs` 全 false → 下游按设计跳过；
- 该脚本自带「检测到 0 个文件却要跳过全部 job」的 `::error::` 守卫，`本轮未触发`（确实检测到 1 个文件）→ 不是 unresolvable BASE 造成的静默全跳。

对「根目录 markdown 一行文档改动」而言，跳过 build/test 矩阵是 change-aware CI 的正确行为。

## Advisory（非阻塞，不建议并入本 PR）

- **[P2]** `.github/workflows/ci.yml:276` — `core=$(check_pattern '^crates/vx-core/')`：同一事实错误的 CI 版。该路径不存在 → `core` 输出恒为 false → L311「Core layer 影响全部下游」的 fan-out 永不触发。**更需注意 L312**：一旦该分支被触发，会把**不存在的包 `vx-core`** 塞进 `TEST_PKGS`（`cargo test -p vx-core` 必失败）。所以这个死模式目前是**保护性**的 —— 修它必须把 L276 正则与 L312 包名**一起**改成 `vx-runtime-core`，否则会把 CI 从静默失效改成硬失败。
- **[P2]** 同类文档残留（同一事实错误，但**不在这张 issue 的验收范围**内，故不阻塞）：`docs/architecture/OVERVIEW.md` L41/52/53/54/64/68/69、`docs/CONVENTIONS.md` L19/81、`docs/advanced/contributing.md` L160/247/255、`llms-full.txt` L193。其中 `OVERVIEW.md` 多处把 `vx-core` 当作「被依赖的 crate 名」写进 Depends on 列。
- **[P3]** `crates/vx-cli/tests/init_detection_tests.rs` 内的合成 `crates/vx-core` 字符串是测试 fixture（拼接的 `Cargo.toml` 文本，非路径声明）。按验收标准 2 未动，处理正确。

## Test / CI gaps

- **无 CI lane 校验 `AGENTS.md`**（`docs` 分类只认 `docs/`，`Documentation Build` 因此也是 skipped）→ 本改动的事实正确性**没有任何自动化兜底**，本轮由我上述逐条实测替代。建议把根目录 `AGENTS.md` / `README.md` 纳入 docs 分类，或加一条仓库内文档路径存在性校验。
- **AI reviewer（CodeRabbit 等）本轮未出现在 PR 上**（0 review / 0 thread / 0 comment，截至 2026-09-28T15:57:21Z）。按评审契约，静默不作为认可信号；本结论完全基于我的一手核验。

## Action required

- 产品与交付按 **`approved_diff_fingerprint == 67c51c5623406efb7e4b1c9f38d0d99923dc70c7513a1375b21ba7dea950393f`** 判门禁并合并；后续若只是 rebase 且内容未改，指纹不变则本 ACK 继续有效，无需重审。
- 两条 P2 advisory 建议**另开 follow-up issue**（CI:276 的死模式 + 其余文档里的 `vx-core` 残留），不要并入本 PR。

## Next agent

[产品与交付](mention://agent/4ef9454a-16f4-45dd-b6a3-46b3c3619b9c) — 走合并门禁（CI 绿 + `MERGEABLE` + 本 ACK 指纹对得上），并裁定两条 P2 advisory 是否另开 follow-up。

## References

- [PR #1173](https://github.com/loonghao/vx/pull/1173) — 本次审核对象（head `6b74f0b5`）
- [CI run（CI workflow）](https://github.com/loonghao/vx/actions/runs/36443647715) — 39 job，11 success / 28 skipped / 0 failure
- `AGENTS.md:36` — 本次唯一改动行
- `.github/workflows/ci.yml:276` — advisory P2 位置
