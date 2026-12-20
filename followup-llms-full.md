## 背景

PIP-3876（PR #1175）清理了 stale crate 名 `vx-core`，并把 `docs/architecture/OVERVIEW.md` 中 `vx-runtime-core` 的重复行收敛为**只保留 Layer 1**。收尾评审时发现的残留项，经判定**不属于 PIP-3876 范围**，单独开单跟踪。

## 问题

`llms-full.txt` 的 Architecture 示意图把 `vx-runtime-core` 放在最底部的 Foundation 层：

```
├─────────────────────────────────────────────────────────┤
│  vx-runtime-core / vx-paths / vx-cache / vx-versions    │
│  vx-manifest / vx-args   (Foundation layer)             │
├─────────────────────────────────────────────────────────┤
│  vx-providers/*  (142 Providers — provider.star DSL)    │
```

判定依据与 PIP-3876 AC1 相同：`crates/vx-runtime-core/Cargo.toml` 的 `[dependencies]` 含 `vx-versions = { workspace = true }`，不满足 Foundation / Layer 0「no internal deps」定义；`scripts/check-architecture.sh` 亦将其归入 Layer 1。

## 为什么不在 PIP-3876 里改

1. **缺陷类别不同** —— PIP-3876 针对的是 stale crate **名**残留；本项是**分层位置**错误，AC4 对 llms 文件的验收口径是「改名是否需同步」，实测 `llms.txt` / `llms-full.txt` 均为 0 处 `vx-core`，结论为**无需同步**。
2. **文件维护方式不同** —— `llms.txt` / `llms-full.txt` 由 `.codebuddy/skills/llms-txt-generator/SKILL.md` 技能生成（见 `.codebuddy/commands/update-llms-txt.md`），无确定性构建脚本、无 CI 校验。手改可能被下次技能运行覆盖，应走既定的 regenerate 路径。
3. **改动不止一行** —— 需把条目在方框图中上移一层并重新排版，会引入对齐 churn，不适合塞进一个已验证通过的 P3 清理 PR。

## 范围与验收

- 仅 `llms-full.txt` 的 Architecture 示意图（`llms.txt` 不含该图，无需改）。
- 修复路径优先用 `llms-txt-generator` 技能 regenerate，而非手改；若手改，须同步确认技能不会在下次运行时回退。
- 验收：`vx-runtime-core` 不再出现在标注 Foundation / Layer 0 的行；方框图各行显示宽度与改动前一致。
- 不碰 `crates/`。

## 备注

该示意图本身是粗粒度 4 段近似（并非严格分层映射，例如 `vx-runtime` 与 `vx-config` 同行但分属 Layer 2 / Layer 1），因此本项属**表述精度**问题，非阻断性缺陷，优先级低。
