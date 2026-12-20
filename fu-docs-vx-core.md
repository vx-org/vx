## 问题

`AGENTS.md` 里的 `crates/vx-core/` 已在 [vx#1173](https://github.com/loonghao/vx/pull/1173) 修掉，但**同一事实错误**在其余文档里还有残留。真实 crate 名是 `crates/vx-runtime-core/`。

这些是文档事实错误而非风格问题：按文档指路去读代码的 agent 会 404 或读错 crate。

## 实测证据（2026-09-29，base = main @ `2c46efcd`）

```text
docs/architecture/OVERVIEW.md   L41  | `vx-core` | Core traits: `Runtime`, `Provider`, `PackageManager` |
docs/architecture/OVERVIEW.md   L52  | `vx-runtime-core` | Runtime trait extensions | vx-core |
docs/architecture/OVERVIEW.md   L53  | `vx-runtime-archive` | Archive extraction (tar, zip, xz) | vx-core |
docs/architecture/OVERVIEW.md   L54  | `vx-runtime-http` | HTTP client wrapper | vx-core, vx-cache |
docs/architecture/OVERVIEW.md   L64  | `vx-runtime` | ... | vx-core, vx-runtime-*, vx-paths |
docs/architecture/OVERVIEW.md   L68  | `vx-system-pm` | ... | vx-core |
docs/architecture/OVERVIEW.md   L69  | `vx-ecosystem-pm` | ... | vx-core |
docs/CONVENTIONS.md             L19  - Prefix: `vx-` (e.g., `vx-core`, `vx-resolver`)
docs/CONVENTIONS.md             L81  Layer 0: vx-core, vx-paths         (Foundation)
docs/advanced/contributing.md   L160  │   ├── vx-core/             # Core types and traits
docs/advanced/contributing.md   L247  │              vx-core │ vx-paths (Foundation)                 │
docs/advanced/contributing.md   L255  | `vx-core` | All crates that depend on it (runtime, resolver, extension, etc.) |
llms-full.txt                   L193  │  vx-core / vx-paths / vx-cache / vx-versions            │
```

共 4 个文件、13 处。其中 `OVERVIEW.md` 多处把 `vx-core` 当作「被依赖的 crate 名」写进 Depends on 列，属于**结构性**错误（改掉会连带影响依赖关系的表述）。

`llms-full.txt` 是生成物 —— 改源文件后需重新生成，不要手改。

## 验收标准

1. 上述 13 处全部改为 `vx-runtime-core`，且 `crates/` 下确实存在对应目录。
2. `docs/architecture/OVERVIEW.md` 的 Depends on 列在改名后仍然成立（逐个核对被依赖 crate 真实存在）。
3. `llms-full.txt` 通过重新生成同步，不手改；生成后与源文档一致。
4. 只动文档，不碰 `crates/`。
5. CI 终态绿。

## 备注

- 由 [PIP-3870](mention://issue/01a0e89a-e55f-714e-87f8-caecf74ed0b5) 的 exact-head 复审发现，代码审核 advisory P2。
- 不在 PIP-3870 的验收范围内（PIP-3870 只修 `AGENTS.md`），故单独开单。
- 已知**不需要**改：`crates/vx-cli/tests/init_detection_tests.rs` 里的 `crates/vx-core` 是测试 fixture（拼接的 `Cargo.toml` 文本，非路径声明），保留。
