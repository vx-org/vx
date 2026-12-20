## 背景

PIP-3180（`docs/ci-cd/GORELEASER.md` 宣传了不存在的 scoop 安装）已通过 [PR #90](https://github.com/loonghao/FerroCP/pull/90) 合并。代码审核在 exact-head review 中提出两项同仓库遗留项，产品已 live 复核属实，单开本条收尾。

## 已复核的事实（2026-09-19 live 查询）

1. **Homebrew 段落是同类假承诺**：`loonghao/homebrew-tap` 的 `Formula/` 目录只有 `shimexe.rb`，**无 `ferrocp.rb`**；`.goreleaser.yml` 中无 `brews:` publisher。而 `docs/ci-cd/GORELEASER.md` 的 `### Homebrew (macOS/Linux)` 一节仍给出可直接复制执行的 `brew tap loonghao/tap` + `brew install ferrocp`。
2. **README 存在无效命令**：`README.md` 第 264 行为 `uv sync --group benchmark`，但 `pyproject.toml` 的 `[dependency-groups]` 只有 `dev/testing/linting/docs/build/all`，**无 `benchmark` 组** —— 该命令必然失败。

## 范围（仅文档，不改产物 / 不改配置）

1. `docs/ci-cd/GORELEASER.md` 的 Homebrew 段落：沿用 PR #90 已建立的模式 —— 移除可复制命令，改为 `> **Status: not available yet.**` 状态块，写明原因（无 `ferrocp.rb`、无 `brews:` publisher、唯一 release `v0.0.0` 资产数为 0）；预期安装路径仅以散文记录，并指向当前真正可用的源码构建路径（`uv sync --group all` + `uv run maturin develop --release`）。
2. `README.md` 第 264 行：改为实际存在的依赖组（benchmark 相关工具 `pytest-benchmark` / `pytest-codspeed` 已包含在 `testing` 组内）或直接删除该行；同时核对同段其余 `uv sync --group X` 示例的组名是否都存在。

## 不要做

- **不要**改 `.goreleaser.yml`、不要发版、不要补 Homebrew / Scoop 发布产物、不要改 `loonghao/homebrew-tap` 或 `loonghao/scoop-bucket`。
- 「是否补齐发布产物」是独立的产品 / 发布决策（需要 release pipeline 工作），不在本条范围内，只做记录。

## 验收

- `docs/ci-cd/GORELEASER.md` 中不再出现任何可执行的 `brew ...` 安装命令；
- 报告 `GORELEASER.md` 与 `README.md` 中 brew 相关文案的完整命中列表；
- `README.md` 中所有 `uv sync --group X` 示例的 X 均存在于 `pyproject.toml` 的 `[dependency-groups]`；
- 提交信息 public-safe 英文，**禁止任何 AI 工具署名 footer**。

## 备注

非阻塞，可与 PIP-3166 的其余工作并行。
