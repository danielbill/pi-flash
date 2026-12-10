# 044-3 会话 subagent 信息检索（现行设计）

> 状态：**现行**。
> 上游：`044-0`（观测数据面）、`044-5`（扩展侧机制）、`044-1`（Settings 页）。
> 本文只管一件事：**宿主从哪里拿到子代理观测信息**。UI 形态、字段语义见 044-0。
> 落点：`crates/app/src/session/subagent_panel/mod.rs`、`crates/app/src/session/runtime/subagents.rs`、`crates/app/src/session/pool/open.rs`。

## 1 主会话自足推导

宿主对子代理的全部观测都来自父会话消息与 pi 事件流，零读盘轮询；`SubagentDescriptor` 仅内存（`children` 工具实时统计可读），子会话不回补主会话任何东西——主会话对子代理只有无状态引用（`agent` 工具卡）。父会话转录里子代理相关条目只有扩展写入的终态两件：`subagent-settled` custom entry（结算当帧）与 `subagent-completion` custom 消息（模型可见正文）。

| 消费方 | 事实源 |
|---|---|
| ~~导航轮卡第三行点阵~~ | **已删**（2026-11-30 用户定夺）：不再引用/计算；fn bar【子代理】菜单为唯一状态展示面。`SubagentLedger`（内存账本）保留：重开时从 `agent` ToolCall 块投影种子（label/profile/duration/child_id 同源回放），运行中由派发/结算事件增量喂——codemode 嵌套派发在转录里不留独立块，只能走事件 |
| caller 交付卡片（状态/错误/开子会话） | 工具 result details（扩展 `tool.ts success()`：child_id / stop_reason / session_file / error_code / duration_ms 全齐） |
| background 交付卡片终态 | 双通道按 childId 折进 ToolCall details：`subagent-settled` custom entry（`entry_appended` 当帧，live）+ `subagent-completion` custom 消息（`messages::apply_completion_messages`，装载 / 磁盘链路 / live 事件三处收口） |
| 子会话 tab 标题 | 主会话反查 agent 调用 args：`label → profile → prompt 首行`，查不到占位「子代理」（任务会话先走 046 run 台账反查） |
| 面板行点标题开子会话 | 行自带 `session_file`（账本 `ChildRecord.session_file`：实时取派发 details——流式首帧/ack，快照重建取块 details）直接开。**不按 child_id 反查**：childId 旧实现每次进程重启从 sub-1 重编号（2026-12-10 起会话内单调编号，见 044-5 §4.6；旧转录里仍可能同号），重开的会话里历史与本轮的 sub-2 并存，取首条会开到别的子会话（2026-12-10 真机：菜单末项点开不是它自己的续跑会话） |
| 面板行 = 一个代理（2026-12-10 用户定稿） | `subagent_list_sync` 建行后过纯函数 `merge_by_lineage`（`subagent_panel/mod.rs`）：按归一化 `session_file`（`services::workspace::path_key`，Windows 大小写不敏感）把同一子会话文件的多次运行（spawn → 被打断 → resume）并成一行——脸面 = **最新一次未被拒的运行**（状态 / child_id / 开始与收尾时刻 / 时长），名字 = 最早的非空 label（spawn 起的）；没有 session_file 的行各自独立。续跑后原行改状态、按续跑时刻回到顶部，**不冒新行**。账本配套（`runtime/subagents.rs`）：`start()` 对 resume 立即落 `session_file`（参数里就有，首帧即可归组），`finish()` / `touch()` 用 details 回填继承来的 label / profile（message 前缀凑的兜底标题被盖掉，模型显式给的 label 不被盖） |
| 卡片点开子会话（details 缺 session_file 窗口期，兜底） | 卡片自己的 details.session_file → `Chat::session_file_for_child`：主会话消息**从最新往回**按 details.child_id 反查（刚派发的那张卡最可能是它） |

## 2 结构：无轮询、单一状态

**不变量**：一个子会话只有一个状态——重载后不允许出现「先运行中灰点、后终态青点」的两段式渲染。

- 终态一次性归一：`messages::apply_completion_messages(msgs)` 把
  `subagent-completion` 消息折进派发卡 details + `result_arrived`，
  三处收口——(1) `project_rpc_messages`（装载）、(2) `msgs_from_tail`
  （秒开 tail / 观察窗 / 外部追加对账 / leaf 修复，全部磁盘链路）、
  (3) live custom 消息摄入臂。幂等：值相同零变更零 notify。
- ~~第三行点阵~~ 已删（2026-11-30 用户定夺）：`NavData` 不再有
  `turn_agents`；账本仍由内存 `runtime/subagents.rs::SubagentLedger` 维护
  （fn bar【子代理】菜单数据源）：会话重开时 `reset_and_seed` 用纯函数
  `subagent_panel::project_turn_agent_calls(&msgs)` 一次性种子，
  运行中由 `tool_execution_*` / settled / completion 事件增量更新。
  账本是唯一的会话状态层，渲染层不另存一份、无定时器。
- 旧宿主标记 `SubagentPanel`（`dlg.subagent_panel` + 自动化快照
  `subagent_panel` 键）已随点阵一并移除。

## 3 尾段垃圾行会话文件的兜底

尾段含垃圾行的历史会话文件由两个独立兜底处理：

1. `pi_link::sessions::read_tail_messages`：尾窗 renderable < 10 时倍增窗口
   重读（256KB → 2MB 封顶）——tail 秒开不被垃圾尾段击穿卡「载入中」
2. 空 tail 不写 `session_tail_cache` / 启动预载；leaf-repair 只增强不闸门（RPC 快照先投影放行）

## 4 验收

推导不变量（轮序归属 / 首帧即终态 / 归一幂等 / 非 agent 忽略 / 点色口径）由 `cargo test -p app` 的 `subagent_panel::dots_tests`、`rows::tests` 与 `messages::model` settled 用例钉住；功能回归项见 `test/44-子代理/`。
