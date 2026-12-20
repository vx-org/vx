## 背景

承接 [PIP-3166](mention://issue/01a0b8c7-507d-7db6-9f01-c259e0e6c61f) 只读盘点的 Tier B 结论，单开处理。

## 问题

`loonghao/FerroCP` 的 `docs/ci-cd/GORELEASER.md` 已经把 Scoop 安装说明写进文档，但**该仓库从未真正发布过任何 release 资产**：

- 唯一 release：**v0.0.0（2025-05-07）**，**资产数为 0**；
- 文档里写的却是：

```powershell
scoop bucket add ferrocp https://github.com/loonghao/scoop-bucket
scoop install ferrocp
```

即：**文档给出了一个必然失败的安装路径**。这条属于「文档先行，产物没跟上」，是假承诺。

## 范围（本轮只做文档，不做产物）

**先修文档假承诺**，这是低成本且立刻消除错误承诺的一步。是否补 Windows 发布产物（修 GoReleaser 配置）作为后续判断，不在本轮范围。

具体：

1. 修改 `FerroCP/docs/ci-cd/GORELEASER.md`，移除或明确标注 Scoop 安装说明为「尚未发布」；
2. **排查 FerroCP 仓库内是否还有其他位置**提到 scoop 安装（盘点只命中 `docs/ci-cd/GORELEASER.md` 一处，但需确认文档/模板/其他 markdown 没有第二处）；
3. 若发现 GoReleaser 的 Windows 构建配置存在明显错误（如 `goos` 未包含 windows、或 archive 被 archive 过滤掉），**只记录结论不做修改**，回报后由产品决定是否单开「补产物」issue。

## 不要做

- **不要**改 `loonghao/scoop-bucket` —— FerroCP 没有可用资产，不该纳入 manifest；
- **不要**改 GoReleaser 配置或尝试发版。

## 验收

- `FerroCP/docs/ci-cd/GORELEASER.md` 不再给出当前无法成功执行的 scoop 安装命令；
- 报告仓库内 scoop 相关文案的完整命中列表；
- 提交信息 public-safe 英文，**禁止任何 AI 工具署名 footer**。

## 备注

本条不阻塞 PIP-3166 的 PR #2 review/merge；不同仓库，可并行。
