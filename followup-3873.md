## 背景

PIP-3873（[PR #1174](https://github.com/loonghao/vx/pull/1174)）已把 4 个文件的 13 处 `vx-core` 改为 `vx-runtime-core`。本单收尾其**明确范围外**的残留项，并纠正 PIP-3873 交付说明中两处经复核不成立的判断。

## 实测结论（2026-09-29，base `main`，PR head `6216b072`）

### 1. `OVERVIEW.md` 的 `vx-runtime-core` 重复行 —— 删 Layer 0 那一行，保留 Layer 1

改名后同一 crate 同时出现在两张表：

- **Layer 0: Foundation (no internal deps)** 表首行「Core traits: `Runtime`, `Provider`, `PackageManager`」
- **Layer 1: Infrastructure (depends on Layer 0)** 表首行「Runtime trait extensions | vx-versions」

**应删除 Layer 0 的那一行，保留 Layer 1。** 依据 `crates/vx-runtime-core/Cargo.toml`：

```toml
[dependencies]
# Internal dependencies
vx-versions = { workspace = true }
workspace-hack = { version = "0.1", path = "../workspace-hack" }
```

`vx-runtime-core` 有内部依赖 `vx-versions`，因此**不满足 Layer 0「no internal deps」的定义**；`scripts/check-architecture.sh` 亦将其归入 Layer 1（`CRATE_LAYER` 赋值循环）。

> ⚠️ PIP-3873 交付说明建议「折叠成 Layer 0 一行」，**方向是反的**——照做会把该 crate 放进一个它的依赖所违反的层。以本单为准。

### 2. 仍有 `vx-core` 残留的文档（PIP-3873 未覆盖）

- `docs/advanced/architecture.md` (3)
- `docs/zh/advanced/architecture.md` (3)
- `docs/zh/advanced/contributing.md` (3)
- `docs/advanced/plugin-development.md` (1)

### 3. `scripts/check-architecture.sh` —— 死条目，非功能性缺口（优先级下调）

```bash
# Layer 0: Foundation
for crate in vx-core vx-paths vx-cache vx-versions vx-manifest vx-args; do
    CRATE_LAYER[$crate]=0
done
```

`CRATE_LAYER[vx-core]=0` 是**死配置**：脚本遍历的是 `crates/vx-*/` 的**实际目录**，而 `crates/vx-core/` 不存在，该条目永远不被查询——删与不删，脚本行为完全一致。

> ⚠️ PIP-3873 交付说明称其「导致该项静默不被检查，属于功能性缺口，不只是文案」——**此判断不成立**。没有 `vx-core` crate 可供检查，不存在被跳过的检查项。仍建议清理，但理由是 hygiene：这个脚本本就是拦截此类文档漂移的守卫，守卫自身已经漂移。

### 4. 确认不改（已复核）

- `.github/workflows/ci.yml` 的 `core=$(check_pattern '^crates/vx-core/')` → 属 PIP-3872。
- `docs/integrations/cursor.md` 引用的是真实存在的 `.cursor/rules/vx-core.mdc`，非 crate 名。
- `crates/vx-cli/tests/init_detection_tests.rs` 中的是测试 fixture（拼接的 `Cargo.toml` 文本）。

## 验收标准

1. `docs/architecture/OVERVIEW.md` 中 `vx-runtime-core` 只出现在 Layer 1 表；Layer 0 表无此行。
2. 第 2 节 4 个文件内 `grep vx-core` 无匹配。
3. `scripts/check-architecture.sh` 的 Layer 0 循环移除 `vx-core`（仅此一处，其余 crate 不动）。
4. 改动后复检 `llms-full.txt` / `llms.txt` 是否需同步（PR head 上两文件当前均为 0 处 `vx-core`）。
5. 只动文档与脚本，不碰 `crates/`；CI 终态绿。

## 备注

- 依赖 [PR #1174](https://github.com/loonghao/vx/pull/1174) 先合并；本单在其之后开工，避免与 `OVERVIEW.md` 冲突。
- 由 [PIP-3873](mention://issue/01a0e8c7-b4fd-7147-920d-e7318aae3054) 收尾评审拆出。
