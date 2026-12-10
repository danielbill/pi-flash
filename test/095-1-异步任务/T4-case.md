# 095-1-T4 验收用例（子代理按钮升级：六态对齐 + gen 判定 + 047 配合）

> 状态：**已实现/已核实**（2026-11-29，bd `pi-flash-rcoj`）；**2026-11-30 修订**：
> 导航第三行点阵整行删除（不再引用/计算），文中「点阵」相关步骤与断言（如
> §2 「旧代记录从点阵消失」、复测步骤「点阵灰转青蓝」）已失效，账本层面的
> gen/六态断言仍有效（turn_tones 保留为测试观察口）。设计依据：
> `docs/模块设计/095-事件总线和异步任务/095-1-异步任务系统.md` §11 T4。
> 设计依据：`docs/模块设计/095-事件总线和异步任务/095-1-异步任务系统.md` §11 T4。

## 1. 六态对齐（唯一映射）

代码层面只有一处语义定义：

- 枚举：`pf_context::domain::tasks::TaskStatus`（running + completed/failed/
  cancelled/killed/stopped/lost）
- 子代理映射：`crates/app/src/tasks/registry.rs::subagent_status(ChildStatus)`
- 视图只定色（**全仓唯一实现** `crates/app/src/tasks/registry.rs::status_color`，
  四桶：成功青 NOTICE / 错误红 danger / 叫停与意外中止黄 WARN
  （stopped·killed·lost）/ 取消灰 text_dim）：
  - 双菜单行首状态点 `session/fn_bar/panel.rs`（re-export 同一函数；色只画
    点，文字正常灰）
  - 子代理点色 `session/runtime/subagents.rs::ChildStatus::tone()` → 先过
    `subagent_status`，再映射 `DotTone`（运行中中性灰是视图特例，防后台轮看起来仍活动）
  - 046 结果点 `tasks/view.rs::run_slot`（Outcome → TaskStatus → 同色）

| ChildStatus | TaskStatus | DotTone |
|---|---|---|
| Running | Running | Muted（视图特例） |
| Completed | Completed | Notice |
| Aborted / MaxTurns | Stopped | Warn |
| Error | Failed | Danger |
| Rejected | Cancelled | Muted（不画点） |

单测：`subagents_tests::tones_come_from_the_shared_six_state_mapping`。

## 2. gen 判定（过期不渲染 / 不注入）

- `ChildRecord.branch_gen`：派发时记当前分支代号；`reset_and_seed` 用当前代盖章
- `on_fork_response` 成功 → `branch_gen +1` → `subagents.retain_branch(新代)`：
  旧代记录立即从点阵/面板消失（新分支历史由 transcript 重新 seed）
- `settle` 只认同代 child；旧代终态只记 `subagents: settle missed … gen=N`
- 唤醒侧同代放行与队列闸见 `test/095-0-事件总线/C-case.md`

单测：`fork_drops_old_branch_records`、`settle_requires_same_branch`。

## 3. 047 orderly 配合（核实，无代码改动）

| 场景 | 链路 | 结果 |
|---|---|---|
| 正常退出 | PF 关全部 pi → pi 发 `session_shutdown` → `manager.shutdown("session shutdown")` → 每个 handle `dispose()` | 子会话全杀（killed 语义） |
| 崩溃 | 无 `session_shutdown`（T0 实测） | 子会话可能存活 → 下次启动由 `tasks/agent/orphan.rs` 孤儿裁决（pid 探活 → lost） |
| 单会话关闭/退役 | 047 杀该 pi 进程 → 同上 `session_shutdown` | 只杀本会话子代理，不影响其他会话 |

退休双窗参数未改（600s/30s）；`session::retire` 5 例仍绿。

## 4. 自动化

```bash
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash session::runtime::subagents   # 10 passed
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash session::retire              # 5 passed
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash                             # 全量
```

## 5. 真机（可选，本次未执行）

> 2026-11-29 验收说明：T4 的真机路径需要**真实模型驱动的子代理 + 执行 fork**，
> 且当前 automation 方法表无 fork op（`pi_link::automation::method` 只有会话开/关/删）。
> 隔离实例不代跑真实模型请求（会消耗用户凭据），因此本节保留为人工步骤；
> 本卡结论由 §1–§3 的代码核实 + 单测支撑，任务面板的真机链路已由
> `test/095-1-异步任务/ui.md`（T3）覆盖。

1. 会话里派发 `subagent({ action: "spawn" })`（前台/后台各一）
2. 等其中一个结算：点阵该点由灰转青蓝；轮次用尽转橙（Warn）
3. 点【新分支】：分支打开瞬间旧点阵不残留（旧代 retain 掉）；分支内看不到父分支运行中的点
4. 父分支那个子代理此时结算：本分支无点变化，日志出现 `settle missed … (other branch?)`
5. 关闭该会话页（退役/关闭）：任务管理器无残留子代理进程（正常退出链）
