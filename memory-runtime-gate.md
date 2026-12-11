路由前先查 runtime 是否 online：`monica agent get <agent-id>` 取 `runtime_id`，再用 `monica runtime list` 比对 `status`。
实例：代码审核 `32ae990e-957f-4ec5-8865-f359a474c86f` 绑定 runtime `Dsh (HALLONG-PC8)` (`460d95d3-4fcc-44d0-bf35-c07c93323a4c`)，**2026-09-21 起 offline**；向它委派的任何任务都会以 `queued_expired` / "runtime unavailable while task was queued" 结束且无自动重试，agent 自身状态仍显示 `idle`，看起来可接收。
离线时重路由必然再失败（已验证连续两次），应改为：记录阻塞（metadata）+ 单次人工升级，不要第三次重路由。
