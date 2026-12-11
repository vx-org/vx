## 背景

承接 [PIP-3166](mention://issue/01a0b8c7-507d-7db6-9f01-c259e0e6c61f)（统一规划 Scoop 分发）只读盘点时的**附带发现**，与 Scoop 本身无关，属发版缺口，因此单开。

## 事实

| 项 | 值 |
| --- | --- |
| 仓库 | `loonghao/shimexe` |
| 最新 release | **v0.5.15（2026-04-29）** |
| 仓库最近推送 | **2026-09-15**（仍在活跃开发） |
| `scoop-bucket/bucket/shimexe.json` | **0.5.15** —— 与 release 同步 |

即：**manifest 与 release 是同步的，落后的是 release 本身**，仓库已约 5 个月没有发版。用户通过 Scoop 装到的「最新版」是 2026-04-29 的代码。

注意：这与 [vx#1061](https://github.com/loonghao/vx/issues/1061) 中 reporter 的抱怨（shimexe manifest 过期）**不是同一件事** —— 那条 loonghao 已于 2026-08-17 手工修复。

## 为什么单开而不是并入 PIP-3166

PIP-3166 的范围是「manifest 与自动化」，本条是「是否发版」。发版是 human-gated 动作（release-please 触发 / 手工发布），不属于自动化派单可直接推进的范围。

## 待决策

**是否要切一个新 release（v0.5.16）**，把 2026-04-29 以来 5 个月的改动交付给用户？

- **推荐：是。** 仓库仍在活跃推送，说明改动是真实存在的；不发版等于这些改动对用户不可见。
- **风险**：跨 5 个月的 release note 整理成本；需确认 release-please 链路本身是否健康（`release: published` 对 release-please 不触发这个 bug class 在 shimexe 上已确认存在，其 scoop 推送 job 的 bot 提交为 0 次）。
- **不做的代价**：Scoop / Homebrew（`homebrew-tap` 同样 stale，最后提交 2025-07-06）用户长期停留在 4 月的构建。
- **影响**：无 deadline 压力。

## 执行前需确认

1. 自 v0.5.15 以来是否有未完成的 breaking change 需要先处理；
2. `loonghao/shimexe` 的 release-please 配置是否仍在正常工作（盘点中未验证其发布链路，只验证了 scoop 推送链路）。

## 备注

对外 PR / release notes 一律 public-safe 英文。
