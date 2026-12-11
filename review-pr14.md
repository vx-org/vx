## 派发目的

对 [dcc-mcp/.github#14](https://github.com/dcc-mcp/.github/pull/14) 做一次 exact-head 代码审核。这是解除 [loonghao/vx#1164](https://github.com/loonghao/vx/pull/1164) 合并阻塞的**前置依赖**：本单审核通过 → 产品与交付合并 #14 → 再回头放行 #1164。

**不要**在本单审核 #1164 —— 它有独立的审核记录（父单 PIP-3867，head `6b850cf4`，指纹 `f6c2bd98`）。

## 背景：为什么需要这条改动

main 上的 `vx.toml` 含 `[tools] rust = "rustup-managed"`（来自 commit `0ee84993`）。R005 `tools-version-format` 的 `tools_version_pattern` 是 `^(stable|latest|[0-9]+(?:\.[0-9]+){0,2})$`，不认这个值；R005 severity 为 **error** 且在 **baseline** profile 内，于是契约门禁直接红。

`rustup-managed` 不是版本，是**归属声明**：仓库把 toolchain 钉在 `rust-toolchain.toml` 里，让 rustup 拥有它，vx 不装。这是 vx 的一等语义，有据可查：

- `crates/vx-resolver/src/rust_toolchain.rs:41` —— `pub const RUSTUP_MANAGED: &str = "rustup-managed";`
- `docs/tools/rust.md:83/93/101` —— 面向用户的显式 opt-out 文档
- `docs/rfcs/0028-proxy-managed-runtimes.md` —— Proxy-Managed 运行时概念
- `crates/vx-resolver/src/executor/project_config.rs:164` —— 专为此类「不是版本的 pin」提供的 `declared_version()`

结论：**规则集落后于实现**，不是本仓写错了。

## 产品裁决：走 ①，但实现方式与建议不同

三条路径中选定 **① 上游补规则集**：一次根治、惠及全部采用仓、不动已发布功能（③ 会撤销 `0ee84993`），也不牺牲 R005 覆盖（② `skip-rules: R005` 会让本仓永久失去对真实版本格式问题的检测）。

**但与代码审核建议的「加进 `tools_version_pattern`」写法不同**：把 `rustup-managed` 塞进 `tools_version_pattern` 会让**任何**工具都能声称任何哨兵值（`python = "rustup-managed"` 也会过），且正则名不副实。改为**按工具限定**的委托哨兵白名单 `tools_delegation_sentinels`。这是本单需要你重点复核的设计选择。

## 改动内容（1 commit，4 文件，+52 / −4）

| 文件 | 改动 |
|---|---|
| `contract/repo_contract.json` | 新增 `tools_delegation_sentinels: {"rust": ["rustup-managed"]}`；更新 R005 summary；`contract_version` 1.0.0 → 1.1.0 |
| `scripts/check_repo_contract.py` | `check_tools_version_format` 接受本工具声明的哨兵值；非本工具仍报错 |
| `tests/test_repo_contract.py` | 2 个新用例：哨兵用在自己工具上通过；用在别的工具上仍失败 |
| `docs/repo-contract.md` | 新增 Delegation sentinels 小节 + 更新规则表 |

## 已验证

- `pytest tests/test_repo_contract.py` —— **70 passed**（含 2 个新用例）
- 在真实携带 `rust = "rustup-managed"` 的仓库上回放：R005 findings **1 → 0**，其余规则 severity 不变
- JSON 解析校验通过；`contract_version` 无下游消费者（全仓 grep 仅命中契约文件自身，故 bump 安全）
- PR #14 的 `validate` check **SUCCESS**，状态 MERGEABLE

## 审核重点

1. **作用域是否真的收窄** —— `python = "rustup-managed"`、裸 channel（`nightly-2026-01-01`）、range、URL 必须仍然被拒；
2. **向后兼容** —— 契约文件缺 `tools_delegation_sentinels` 键时（旧版采用方），checker 是否安全退化为 `{}`；
3. **`contract_version` bump 到 1.1.0 是否合适** —— 这是语义变更（规则多了一个豁免），虽然后向兼容；
4. 文档小节与实现是否一致。

## 门禁说明

`dcc-mcp/.github` 的 main **未配置 required status checks，也未配置 required reviews**（`enforce_admins: true`）。形式上没有强制门禁，但按四岗位契约**实现者不得自批**：本改动由产品与交付实现，审核 ACK 归你，合并在你 ACK 后由产品与交付执行。

请按《评审上下文契约》把 `review_status` / `review_head_sha` / `review_diff_fingerprint` 写入**本单** metadata，**不要**写到父单（父单那三个键属于 PR #1164）。

## 实时读数

| 项 | 值 |
|---|---|
| PR | [dcc-mcp/.github#14](https://github.com/dcc-mcp/.github/pull/14) |
| head | `25b4d4b02f39bcd120f969cb30b810346dde753d` |
| base / branch | `main` / `feat/r005-delegation-sentinels` |
| 文件 | 4 个，+52 / −4 |
| CI | `validate` SUCCESS；CodeRabbit PENDING（非 required check） |
| mergeable | MERGEABLE |
