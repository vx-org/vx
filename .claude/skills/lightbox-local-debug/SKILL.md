---
name: lightbox-local-debug
description: 在真实 THM/Lightbox 和 DCC 环境验证本地包，排查旧代码、解析与临时覆盖问题。
license: Internal
allowed-tools: ""
metadata:
  author: lightbox-dev@group.woa.com
  version: "2.0.0"
  data-classification: internal
  audit-level: low
  category: 研发流程
  tags: [debug, thm, rez, dcc, user-packages]
---

# Lightbox 本地真实验证

裸 Python、import 测试或构建成功不能证明 Lightbox/DCC 可用。验证必须复用目标的包请求、
配置上下文、宿主版本和启动入口。

## 先发现

1. 读取目标仓库 `package.py`、实际构建入口、tox 环境和测试。
2. 从目标客户端/DCC 的真实 resolve 获取待替换包请求；`thm packages` 只用于发现可用版本。
3. 确认当前 THM 的本地包目录和配置搜索路径。当前源码常以 `%USERPROFILE%\packages`
   为本地包根，但安装配置可覆盖它。
4. 记录目标 `.thm`/launcher 命令、area 与宿主版本，不从示例项目复制。
5. 验收包的兼容范围时，按 `lightbox-package` 枚举声明内全部 DCC/Python 版本，逐行
   执行真实路径；当前已打开或已安装的一个版本只能证明该版本，不代表整个范围。

隔离 worktree 若使用按目录名生成 `[rez]name` 的 `tox_rez`，让末级目录与包名一致，
并核对实际 `--package-name`。出现包名/版本解析错误时先检查生成命令，不修改包版本
掩盖目录名差异；其它版本若已从 `package.py` 取名则不需要这个限制。

## 选择最小路径

| 场景 | 做法 |
|---|---|
| 目标配置已引用该包 | 用仓库现有 build/build-test 入口构建目标请求的版本，再走正常客户端入口 |
| 需要临时改变多个包或配置 | 在当前本地配置搜索路径放最小同名覆盖，验证后删除 |
| 新包尚未进入目标配置 | CLI 显式 `--user-packages +p <package-request>`，再运行真实宿主命令 |

THM CLI 当前默认不包含用户包，因此命令行验证应显式启用：

```text
thm -a <area> --user-packages +p <package-request> run <target-command>
```

Lightbox 当前上下文可能通过配置启用本地包，但执行时仍要检查实际环境；不要假设所有入口
都与客户端相同。

## 闭环

1. 先运行 `thm dev --ignore-standard-cmd tox -a` 发现环境；标准 Rez 包提交前运行
   `thm dev --ignore-standard-cmd tox -e build-test <version>`，其它 tox env 复用同一前缀。
2. 启动真实客户端/DCC，而不是另一个桌面 Python 或替代宿主。
3. 同时检查：
   - `REZ_USED_RESOLVE`/解析图包含预期请求；
   - 关键模块的 `__file__` 指向本次本地产物；
   - 用户报告的精确交互完成：例如主按钮左键、右键动作、菜单清理分别验证，
     不能用其中一个成功代表另一个；
   - 涉及启动注册或菜单残留时，在重启后核对幂等性及旧功能。
4. 只删除本次创建且已核对的本地包/配置覆盖。
5. 重新启动一次，确认已恢复远端解析，避免残留覆盖污染后续工作。

若 build-test 仅因本机未安装目标 DCC 被阻断，记录缺失宿主、原命令和非宿主检查结果，
再转到具备该宿主的机器或 CI；不允许把这类例外报告为本地通过。

## 常见误判

- “最新发布版本”不一定是目标客户端正在解析的版本；以真实 resolve 为准。
- 本地存在同名包不代表 CLI 会使用；未启用用户包时 THM 会排除 local packages。
- 多包联调不天然要求复制整份 cfg；能由现有配置解析时，只构建对应本地版本即可。
- 不使用任意高版本号抢占解析；构建版本必须与测试请求和发布契约一致。
- 不清空整个用户包目录或配置目录，只清理精确的任务产物。

## 边界

DCC-MCP 项目的应用界面验证使用项目自有 `dcc-cua`/`ui-control`，首次观察或输入前
报告 provider、运行时版本、目标 PID 和 HWND；路由不可用时报告阻塞。详细路由约束
见 `lightbox-dcc-mcp`；无界面的构建与解析检查无需加载界面技能。

- 正式修改 `.thm`/cfg：`lightbox-cfg-updater`
- 包字段、版本范围和构建器：`lightbox-package`
- THM/tox 当前语法：`thm-usage`
- DCC 专项启动与部署：`lightbox-dcc-deploy` 及对应专项 skill
