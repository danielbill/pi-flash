# 052 会话浮层寄存验收用例：问题卡/扩展弹窗/计划审批不跟切换漂

> 2026-12-18；用户报障「问题卡和计划弹窗脱离会话窗口——弹出时切换会话，
> 这玩意仍旧在新窗口上保持弹出状态」。
> 机制落点：`session::runtime::SessionOverlay`（寄存结构）+
> `Chat::switch_to` 收/放双臂（`session/pool/runtime_link.rs`）+
> `Chat::ext_overlay_restore`（扩展阻塞件原路恢复，`dialogs/ext_ui/actions.rs`）+
> `pool::open.rs::delete_session` 就地弃。

## 场景

三个浮层数据壳全挂 Chat 全局槽、渲染点却在各会话 chat-wrap：

| 浮层 | 全局槽 | 应答路由（走 self.rt() = 活跃会话） |
|---|---|---|
| ask_user_question 问卷卡 | `aux.ask` | `ask_route_request` 按 active_key 卷 |
| 扩展阻塞弹窗（ext_ui） | `aux.ext_dialog` + waiting + sel_ix + 双输入框 | `ext_send` |
| 计划审批弹窗（031） | `dlg.plan.approval` | `mc_plan_approve` / `mc_plan_reject` |

修复前：会话 A 弹着任一浮层时切到会话 B → 浮层跟着渲染进 B 的窗口（漂移）；
此时在 B 窗口点批准/应答，命令发进 **B 的进程**——隔窗错账。删除活跃会话时
更糟：runtime 先摘出池再 `switch_to`，寄存无从落，浮层直接漂进新建会话页。

修复后不变式：**全局槽只镜像活跃会话**。切走时在屏浮层收进出场 runtime 的
`overlay_stash`（空手切走不落寄存）；切回按原路放回——扩展件走 `ext_enqueue`
（队头 `ext_show` 重布防 placeholder/prefill/Enter 提交链，waiting 按原序回队），
ask 卡回灌 `other_text` 到全局输入框，用户半截输入在 `ext_show` 清零语义**之后**
回灌；计划审批直接挂回 `dlg.plan.approval`。

## 机制要点（代码导读）

- 收臂在 `switch_to` 的 `old != rt` 分支内、composer 镜像换手之后；放臂在
  `active_key` 换手之后、尾部 `ext_queue` 兑现之前（恢复后的卡要参与
  `ask_route` 的同卷归并）。
- 出场 ext 输入框值取实体现值（打字 on_change 镜像常驻全局输入框实体，即
  用户半截输入）；入站回灌必须在 `ext_enqueue` 之后（`ext_show` 会清值/盖
  prefill）。
- 寄存不拦退役：`retire_due` 仍只查 `ext_queue` 阻塞件 TTL——与现状同等，
  进程死则 handler 死，寄存结构随 runtime 实体丢弃，无泄漏。
- 放臂后 PlanPresent 后台到达臂（`is_active` 闸）语义不变：切走期间到达的
  弹窗请求被丢弃（P4 待验收项），不进寄存——寄存只收「已在屏」的。

## 单元测试

本机制横跨 Chat 全局状态 + SessionRuntime 实体图 + gpui 测试脚手架，现有
测试设施不覆盖（`#[gpui::test]` 先例见 `search/results/tests.rs`，但
Chat+双 runtime 图过重），按仓约定走编译绿 + 下表手工清单。类型层保证：
`SessionOverlay` 字段全 pub(crate)，收/放臂同构由编译器核对。

## 手工清单（真机验收表）

| # | 操作 | 期望 |
|---|---|---|
| 1 | 会话 A 收到 ask 问卷卡 → 切到 B | B 窗口无卡；B 正常可用 |
| 2 | 切回 A | 卡原样回来；active 题高亮/滚动位置保持；已答 other 文本在输入框 |
| 3 | 卡在 A 屏时切 B，在 B 打开新问题卡（B 也 ask） | 两会话各持一份；来回切各自恢复各自的卡与输入 |
| 4 | A 弹扩展阻塞弹窗（Input 型）→ 打半截字 → 切 B → 切回 | 弹窗回来；placeholder 保持；半截输入回灌在框内；Enter 提交进 **A** 的进程 |
| 5 | 同上但 Editor 型 | prefill 内容恢复 |
| 6 | 弹窗 + waiting 队列 ≥2 → 切走切回 | 队头弹窗 + 等待队列按原序恢复 |
| 7 | A 弹计划审批弹窗 → 切 B | B 无弹窗；切回弹窗回来；批准走 A 进程（transcript 见 plan-approve） |
| 8 | 切到观察窗/任务页签再切回 | 同 1/2/7（它们也走 switch_to） |
| 9 | A 弹着弹窗时**删除** A | 浮层就地弃；新建会话页干净无卡 |
| 10 | A 弹着弹窗切 B，等 10 分钟（>600s TTL）A 退役 | 切回无幽灵弹窗；阻塞件按既有 TTL 语义处理 |
| 11 | 回归：不切会话时三浮层的弹出/应答/取消行为与修复前一致 | 全部正常 |
