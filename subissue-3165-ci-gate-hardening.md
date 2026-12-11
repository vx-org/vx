## 背景

PIP-3160 已完成：[PR #1097](https://github.com/loonghao/vx/pull/1097)（变更检测修复）已在 `main` 合并，**不回滚**，实测有效。
PIP-3164 在盯 `main` 首个 run 时登记了两项 `ci.yml` 门禁缺口，本 issue 负责修这两项。它们是**在 #1097 之上的加固**，不是回归修复。

范围仅限 `.github/workflows/ci.yml`，与 PIP-3163（[PR #1101](https://github.com/loonghao/vx/pull/1101)，改 `test-action.yml` / `test-docker.yml` / `test-providers.yml`）**文件不重叠，可独立推进**。

## 修复项 1（P0）：`CI Success` 把 `cancelled` 当通过

证据（已复核）：run [35432421697](https://github.com/loonghao/vx/actions/runs/35432421697)（commit `4562a26a`）中 `Test (Linux-x86_64) - Full` / `Test (Windows-x86_64) - Full` / `Test (macOS-x86_64) - Full` 三条结论均为 `cancelled`，同一 run 的 `CI Success` 仍为 `success`。

要求：

- `cancelled` 必须视为失败（与 `failure` 同等处理），不得再被聚合门禁算作通过。
- `skipped` 仍按既有设计视为可接受 —— 变更集未命中的 job 本就应该 skip，这条**不要动**。
- 并发取消（`cancel-in-progress`）是常态，改完后被取消的 run 会转红，这是**期望行为**。不要为了让 run 变绿而把 `cancelled` 重新归类为成功。

## 修复项 2（P0）：空变更集自证在 `push` / `workflow_dispatch` 路径是空转

证据（已从 job log 逐行复核）：run [35433827435](https://github.com/loonghao/vx/actions/runs/35433827435)（push，head `6e18fd15`）的 Detect Changes 输出：

```text
base=4562a26afd426aa56f7775a7454d27bc9612de0c
changed_file_count=3
payload_changed_files=0
```

守卫条件是 `[ -n "$EXPECTED" ] && [ "$EXPECTED" != "null" ] && [ "$EXPECTED" -gt 0 ]`，`EXPECTED=0` 时整段跳过；`workflow_dispatch` 下 `EXPECTED` 为空 → 输出 `unknown` → 同样跳过。**只有 `pull_request` 路径真正生效**（#1097 PR run 显示 `5 / 5` 一致）。

后果：`main` 上若 base 解析失败算出 0 文件，仍会走「全 job skip → `CI Success` 报绿」，也就是 PIP-3160 要修的假绿路径**在主干上不受守卫保护**。

要求：

- push 路径需要一份**独立于 push payload 的交叉校验真源**。可用方向：`gh api repos/{owner}/{repo}/compare/{BASE}...{HEAD} --jq '.files | length'`，或校验 `BASE..HEAD` 提交范围非空。算出 0 而真源 > 0 时硬失败（`::error::` + exit 1）。
- `workflow_dispatch` 路径同理要给出确定结论，不要停在 `unknown`。
- **反模式（不要做）**：把守卫条件从 `-gt 0` 放宽到 `-ge 0`。本仓实测 push payload 的文件列表不可靠（`changed_file_count=3` 时 payload 报 0），放宽会让每一个 push 都误报失败。

## 不在范围内

- 不改动 `pull_request` 路径已生效的逻辑。
- 不动 `coverage` 仅 `workflow_dispatch && force_full_ci=true` 运行的既有设计。
- 不动 `test-action.yml` / `test-docker.yml` / `test-providers.yml`（PIP-3163 范围）。

## 验收标准

1. 一个 PR 覆盖 `ci.yml`，改动只落在这一个文件；标题用 `fix(ci): ...`。
2. PR 的 `pull_request` 路径下，Detect Changes 仍输出 `changed_file_count` 与 payload 自证值一致。
3. 用 `workflow_dispatch`（**不**勾 `force_full_ci`）在分支上实跑一次，证明空变更集自证不再空转 —— 要给出确定结论，不是 `unknown`。
4. 验证 `CI Success` 不再把 `cancelled` 算作通过。若无法安全构造取消场景，允许用代码分支条件的静态证明 + 日志佐证，但必须在结论里注明这是静态证明，不是实跑。
5. CI 全绿且 head 稳定后交回产品与交付，由我做 exact-head 代码审核路由。**不要自行 merge。**

## 分支与提交纪律

- 新建 `agent/rd-eng/...` 分支；先 `git fetch origin`，rebase 到 `origin/main`（当前 main head `6e18fd15`）。
- 追加 commit，不 force-push；不碰 `main`。
- 提交信息用英文 conventional commit；PR title/body 用英文且 public-safe（不含 Monica issue ID、`mention://`、本地路径、内部链接、Augment 之类自动化署名）。
