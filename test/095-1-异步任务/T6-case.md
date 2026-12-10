# 095-1-T6 验收用例（子代理统一记账：同一张台账，carrier 分流）

> 状态：**已实现**（2026-12）；设计依据：
> `docs/模块设计/095-事件总线和异步任务/095-1-异步任务系统.md` §5 子代理行 + 决策 #22
> （修订 #10）、`docs/模块设计/044-子代理/044-5-subagent管理.md` §7。
> 用户拍板：同属后台任务可一起记账；v1 只统一统计（psp/topbar/计数/孤儿裁决），
> 095-1 面板只列 shell 行；行只记起止不写 updated。

## 1. TS 写手（pf-taskrunner + pf-subagents）

单测：`extensions/pf-taskrunner/test/subagent-ledger.test.ts`（5）、
`extensions/pf-subagents/test/ledger.test.ts`（9）。

- `TaskLedger::appendRaw`：通用 append 入口，seq 续号不断号；settled 行计
  `#settledRows`（轮转触发口径不变）；子代理行必带 `carrier:"subagent"`
- `TaskRunner::ensureSession` replay **按 carrier 过滤**：只有 shell 行进
  registry（模型 query_tasks 永远看不到子代理幽灵行）
- 轮转剪掉 started 后的孤立 settled 行：replay 最小史实仍标 `carrier:"subagent"`
  （settled 行落盘带 carrier）
- rotate：settled 的子代理组与 shell 组同规则按 cap 裁剪；running 组恒保留
- `subagentTaskId` = `sub:<子会话文件名>`：确定性（childId 跨重启重编号不能当
  key）、resume 同一子会话文件 = 同一行
- 六态映射：completed→completed、aborted/max_turns→cancelled、error→failed
  （stopReason 原样随行）
- 幂等门：同一 taskId 尾部已有 settled 则不重复落（session_start 孤儿补账重推安全）
- draft（无子会话文件 / 无宿主会话文件）静默跳过不落盘

## 2. manager 生命周期三条路全收敛（不留幽灵 running）

- accept 成功 → started 行；#settle（正常/中断/轮次用尽/关停 shutdown）→ settled 行
- accept 失败（prepare 已成）：无 started（开工后才算），只落 failed settled 墓碑
- prepare 失败：台账零行
- 单测见 ledger.test.ts「manager 台账钩子」组

## 3. Rust 投影（唯一台账路径不变，载体分流）

单测：`crates/app/src/tasks/agent/index.rs`（carrier_rows_are_separated_by_count_by、
subagent_settle_clears_only_subagent_count、settled_only_subagent_row_keeps_carrier、
psp_filter_via_mod_rows_only_shell）。

- `AgentCarrier::{Shell,Subagent}`（from_wire：缺省/未知 = shell，旧文件兼容）
- `count_by`/`total_running_by`：psp/topbar 按载体取数；同会话 shell+subagent 各 1 时
  两口径互不污染
- 子代理 settled 落盘 → 只清 subagent 计数，shell 计数不动
- `AgentTasksState::rows()`（095-1 面板 + pif-ui 快照共用）只回 shell 载体
- 095-0-B 聚合（registry::from_agent_row 派生环）只派 shell 载体

## 4. 端到端手工复核点（build 后）

1. 任意会话派发一个子代理（后台）→ 该会话 psp 行出现 monitor-play（轮歇时）或
   bot（无 shell 任务时）→ topbar 两个指示分别 +1（n=shell 数、m=subagent 数）
2. `subagent({ action: "interrupt" })` / 完成 → m-1；台账尾部多一条 settled，无重复
3. 委派后立即杀 PF → 重启 → 该会话 psp 行亮（孤儿探针标 Lost 只进视图）
   → 重新打开会话 → 扩展补 settled aborted（幂等，重开不重复）
4. query_tasks（模型）→ 只见 shell 任务，无 `sub:*` 行
