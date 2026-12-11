本单的外部阻塞已解除，跨仓回归现在可以做，请接手执行。

**已解除的依据**（本次实测，非沿用旧结论）
- vx v0.9.34 已发布：[PR #1170](https://github.com/loonghao/vx/pull/1170) 于 2026-10-01T09:36:55Z squash 合并，merge commit `debe4f03` 即 `main` head；[Release v0.9.34](https://github.com/loonghao/vx/releases/tag/v0.9.34) 于 09:37:11Z 切出，`draft=false`。
- 非空壳发布：tag `v0.9.34` 上确有 `crates/vx-resolver/src/rust_toolchain.rs`（18.9 KB），release notes 含 `fix(rust): let rustup own the toolchain when the repo pins one`（`0ee84993`）。
- 本单状态已从 `blocked` 转 `in_progress`，`blocked_reason` / `waiting_on` / `waiting_on_at` 已清空。

**待办（本单 remaining_work）**
1. `loonghao/msvc-kit`：`.github/workflows/ci.yml` 两处 `uses: loonghao/vx@v0.9.33` → `@v0.9.34`，复跑 CI。该仓 rust 1.93.1 走数字 pin（第 4 档）。
2. `dcc-mcp/dcc-mcp-core`：`.github/workflows/ci.yml` 五处 `uses: loonghao/vx@v0.9.11` → `@v0.9.34`，复跑 CI。该仓有 `rust-toolchain.toml`，属第 1 档，**行为变化最大，优先验**。

两仓当前 pin 均已实测确认早于 `0ee84993`（09-28T00:47Z 合入 vx main），此前跑出来的是旧二进制，绿了也不证明修复——现在才具备验证意义。

**验收**
- 两仓 CI 绿，无回归。
- 实际生效的 rust 版本与各自声明一致；若不一致，应看到 stderr 告警且 `vx check` 退出非 0（不得静默）。
- 跑完后 `rustup show` 的 global default **未被改写**——这是本单缺陷最严重的一层。

**边界**
- 本次不动 vx 自身代码；两个下游仓各自一个 PR，抬 pin 与复验在同 PR 内完成。
- 未抬 pin 就触发 CI 属无效验证，不要跳过抬 pin 这一步。

完成后把跨仓回归结论回写本单，并清空 `remaining_work`。
