# 015 系统消息面板：用例台账

总设计 `docs/模块设计/015-功能面板.md`「系统消息面板」节（消息聚合 =
渠道订阅者；0.9.6 唯一渠道 sche_task_log = 046 定时任务运行日志）。

## 单测矩阵（随码固化，cargo test -p app services::system_msgs）

| 用例 | 落点（测试名） | 断言要点 |
|---|---|---|
| 新 run push + 终态原位更新 | `sync_runs_new_then_settle_updates_in_place` | 同 run.id 不重复；运行中 ts=started_at → 终态 ts=finished_at、outcome 换 Ok |
| ts 倒序 + 台账窗口外条目保留 | `sync_runs_sorts_desc_and_keeps_stale_entries` | 聚合盒 FIFO 记忆不随台账 prune 收缩丢条目 |
| 100 条先进先出 | `sync_runs_fifo_cap_hundred` | 120 条喂入只留最新 100；def 已删 title 回落 def_id |
| 已阅线状态机 | `unread_and_mark_close_semantics` | ts>last_close 计未读（红点）；旧消息 dim 口径（ts≤last_close）；打开期到达的消息随关闭全部已阅；关闭后再到新消息红点复亮 |

## 真机验收（交用户，禁非授权 UI 测试）

- 状态栏「项目」tab 右侧出 mail tab（2 号位，插件顺序其后）；后台任务
  结算后红点亮（tab 右上角 8px danger 点）
- 点 mail tab → 系统消息面板：汇聚**所有**任务运行日志按时间倒序；晚于
  已阅线的行正常色、旧行 dim；agent 任务行名可点开会话、产出文件 chips
  可点开文件（与任务页日志同源行为）
- 打开面板红点随开随消；切回「项目」面板再结算新任务 → 红点复亮
- 重启：已阅线跨重启保留（UiState.sysmsg_close）——重启后未读态不重置

## 已知边界（有意行为）

- `mark_close` 的落盘走 `workspace::set_sysmsg_close`（纯 IO），时钟不可
  注入——单测以 `last_close` 直接赋值作可测替身覆盖状态机
- `panes_hidden`（整列收起）不算关闭面板：dock_panel 逻辑上仍开着，红点
  不出现；重开列回到系统消息面板，已阅语义照旧
- `SysMsg.channel` 当前单渠道无读点（015 文档要求的扩展标记），已标
  `#[allow(dead_code)]`，多渠道过滤时消费
