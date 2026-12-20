## 问题

`.github/workflows/ci.yml` 里残留同一个事实错误的 CI 版本：真实 crate 是 `crates/vx-runtime-core/`，不存在 `crates/vx-core/`。

- **L276**：`echo "core=$(check_pattern '^crates/vx-core/')" >> $GITHUB_OUTPUT` — 该路径永不命中，`core` 输出恒为 `false`。
- **L312**：`AFFECTED+=("vx-core" "vx-runtime" "vx-resolver" "vx-extension" "vx-project-analyzer" "vx-cli" "providers")` — 包名 `vx-core` 也不存在，最终会进 `TEST_PKGS`（`cargo test -p vx-core` 必失败）。

## 为什么现在是「保护性」死模式，修起来有风险

L276 恒 false → L311「Core layer 影响全部下游」的 fan-out **永不触发** → L312 也就永远执行不到。所以这个 bug 目前**掩盖了它自己的硬失败路径**。

**修它必须把 L276 的正则与 L312 的包名一起改成 `vx-runtime-core`**。只改一处会把 CI 从「静默失效」变成「硬失败」。

## 实测证据（2026-09-29，base = main @ `2c46efcd`）

```text
L276           echo "core=$(check_pattern '^crates/vx-core/')" >> $GITHUB_OUTPUT
L312             AFFECTED+=("vx-core" "vx-runtime" "vx-resolver" "vx-extension" "vx-project-analyzer" "vx-cli" "providers")
L469           echo "| vx-core | ${{ steps.filter.outputs.core }} |" >> $GITHUB_STEP_SUMMARY
```

- `crates/` 下 31 个目录，**无** `vx-core`，**有** `vx-runtime-core`
- 工作区 `Cargo.toml` members 内有 `crates/vx-runtime-core`，**无** `crates/vx-core`

## 验收标准

1. L276 正则改为 `^crates/vx-runtime-core/`，L312 包名改为 `vx-runtime-core`，L469 的 summary 标签同步改名（三处一致）。
2. 用一个真的动了 `crates/vx-runtime-core/` 的 PR 验证 `core` 输出变为 `true`，且 `TEST_PKGS` 里的包名真实存在（跑一次 `cargo test -p vx-runtime-core` 能成功解析）。
3. 另用一个**没动**该目录的 PR 验证 `core` 仍为 `false`（不误伤 fan-out）。
4. CI 终态绿，无 skipped-through 的假绿。

## 备注

- 由 [PIP-3870](mention://issue/01a0e89a-e55f-714e-87f8-caecf74ed0b5)（AGENTS.md Repo layout 修 `vx-core` → `vx-runtime-core`）的 exact-head 复审发现，代码审核 advisory P2。
- 不要在修 AGENTS.md 的那类 docs PR 里顺手改这个 —— 改 CI 必须有上述第 2/3 条的动态验证。
