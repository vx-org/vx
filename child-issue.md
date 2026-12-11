## 依据

- 基线表（固定 URL，PR #1162 合并后生效）：`https://github.com/loonghao/vx/blob/main/docs/guide/tool-pin-baseline.md`
- 决策记录：[PIP-3737](mention://issue/01a0e3e7-5ffd-7edb-a202-e25cea135955)
- 规则浓缩：三个工具类别（运行时 / 构建工具 / 产物工具）+ 五条规则 R1–R5

## 本次范围：不含 `rust` 行

**`rust` 行必须等 S1（PIP-3732，rust-toolchain 归属）发布后再改。** 在 S1 之前 vx 仍会忽略
`rust-toolchain.toml`、装 `stable` 并改写 rustup default；此时提前删掉 `rust` pin，会让
`auroraview` / `msvc-kit` / `fpt-cli` 静默跑到 `stable` 上 —— 正是 S1 要修的故障。rust 行
单独排期（S1 发布后开工）。

本 issue 只做 python / node / uv / 产物工具 / `[settings]` / `vx.lock`。

## 逐仓改动（2026-09-28 GitHub API 实测，非推测）

| 仓库 | python | node | uv / 产物工具 | `[settings]` | `vx.lock` |
|---|---|---|---|---|---|
| `dcc-mcp/dcc-mcp-core` | `3.12` 保留 | `22` 保留 | `maturin = "latest"` → 钉 minor + 注释 | 删 | 保留 |
| `dcc-mcp/dcc-mcp-photoshop` | `3.12` 保留 | — | `uv = "latest"` 保留 | 删 | **新增** |
| `dcc-mcp/dcc-mcp-unreal` | `3.12` 保留 | — | — | 无 | **新增** |
| `dcc-mcp/dcc-cua` | — | `22` 保留 | — | 无 | **新增** |
| `loonghao/fpt-cli` | `3.12` 保留 | `22` 保留 | `uv = "latest"` 保留 | 删（含 `parallel_install`） | 保留 |
| `loonghao/shotgrid-mcp-server` | `latest` → **`3.12`** | — | `uv = "0.7.12"` → **`latest`** | 无 | **新增** |
| `loonghao/auroraview` | `3.11` → 升 `3.12` 或补原因注释 | — | `uv = "latest"` 保留 | 删 | 保留 |
| `loonghao/vx` | `3.11` → 升 `3.12` 或补原因注释 | `latest` → **`22`** | `uv = "latest"` 保留 | 删 | 保留 |
| `loonghao/msvc-kit` | — | `22` 保留 | — | 删 | 保留 |
| `loonghao/rez-next` | `3.14.4` 保留 + **补原因注释** | — | `uv = "latest"` 保留；`maturin` 钉 minor | 删 | **新增** |
| `loonghao/transx` | `3.12` 保留 | — | `uv = "latest"` 保留 | 删 | 保留 |
| `loonghao/rez-lsp-server` | — | `22` 保留 | — | 无 | **新增** |

汇总：删 `[settings]` **8 个仓**（core / photoshop / fpt-cli / auroraview / vx / msvc-kit /
rez-next / transx）；新增并提交 `vx.lock` **6 个仓**（photoshop / unreal / cua / shotgrid /
rez-next / rez-lsp-server）。

> 注：父 issue PIP-3731 的审计认为 photoshop / unreal / transx 没有 `[settings]`，实测
> photoshop 与 transx 都有 —— 以本表（GitHub API 实测）为准。

## 门禁（每个仓都要过）

```bash
# R2：运行时不得浮动
if grep -qE '^[[:space:]]*(python|node|rust)[[:space:]]*=[[:space:]]*"(latest|stable|nightly|\*)"' vx.toml; then
  echo "runtime pinned to a floating channel"; exit 1
fi
# R4：settings 不得重复默认值
if grep -qE '^[[:space:]]*(auto_install[[:space:]]*=[[:space:]]*true|cache_duration|parallel_install)' vx.toml; then
  echo "[settings] restates vx defaults"; exit 1
fi
# vx.lock 存在且与 vx.toml 一致
test -f vx.lock || { echo "vx.lock missing; run 'vx lock'"; exit 1; }
vx lock --check
```

## 验收

- 12 个仓的 `vx.toml` 都通过上面的门禁脚本
- 6 个仓新增 `vx.lock` 并提交；已有 lock 的 6 个仓在 `[tools]` 改动后重新 `vx lock`
- 8 个仓的 `[settings]` 段落删除（只重复默认值的那 8 个）
- 每个 `[tools]` 条目都能在基线表里找到对应类别；偏离基线的都有行内原因注释
- 每仓一个独立 PR，CI 绿后交代码审核

## 注意

- **改完 `[tools]` 必须重新 `vx lock`**：`vx.lock` 覆盖 `vx.toml`，`resolved_from` 对不上
  会让 `vx lock --check` 报 `VersionMismatch` 并退出非 0。
- `vx lock --check` 在 lock 文件**不存在时返回 0**，所以「文件存在性」必须单独检查。
- `python = "3.11"` / `"3.14.4"` 若保留，必须按 R3/R5 补一行原因注释。
- `maturin` 属于**产物工具**（版本会进入构建出的 wheel），不能留 `latest`。
- 不要在共享工作区 `G:\PycharmProjects\github\vx` 里提交 —— 本 issue 的改动分布在 12 个
  远端仓库，请用 `monica repo checkout` 拿独立分支。
