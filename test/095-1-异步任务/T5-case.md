# 095-1-T5 验收用例（孤儿裁决容错窗：活任务误标「已失效」修复）

> 状态：**已实现/已核实**（2026-12-07）。设计依据：
> `docs/模块设计/095-事件总线和异步任务/095-1-异步任务系统.md` §6「容错窗」。

## 1. 事故回顾（根因证据链）

- 现场：任务弹窗里一条 **bash 进程全程存活**的后台任务（started→settled 全链
  完整，`durationMs=59296`）显示「已失效 · 用时 0s」；运行期内被翻失**两次**
  （07:03:09.338 / 07:03:14.319），中间被台账 updated 重读恢复过 running。
- 判定振荡：同字节台账、同活 pid，探活结果假（09.338）→ 真（~11.3 重读，无
  flip 日志）→ 假（14.319）。探针（OpenProcess/GetExitCodeProcess/GetProcessTimes
  + 创建时间门）对同输入不可能振荡 ⇒ 触发源为**瞬时环境扰动**（时钟阶跃/AV/
  调度抖动等，未定位；独立 Rust 探针 + node 复刻均无法按需复现）。
- 排除项：台账解析（started/updated/settled 全链核对）、from_wire、pid 复用
  门（2026-12-03 事故口径）、轮转、S7 watcher、聚合口径、多实例干扰。

## 2. 修复设计（crates/app/src/tasks/agent/orphan.rs）

- 行级 `probe_fails: u32` 纯内存计数（`AgentTaskRow`，非持久化）：
  - 探活真 → 清零；
  - 探活假 → +1；连续 `PROBE_FAIL_GRACE=3` 拍假才翻 `Lost`；
  - 容错窗内保持 Running 显示；全量重读重建行 ⇒ 计数自然归零。
- 代价：真死任务的「已失效」显示延迟 ~3s（1s 探测节拍 ×3）。
- 诊断：翻转时落 `orphan flip: task=<id> pid=… started_at=… pid_alive/times_ok/
  creation/delta/gate`（`pi_link::proc_alive::pid_alive_since_detail`，仅翻转时
  调用）——再犯可直接看失败环节定位触发源。

## 3. 断言（单测：`orphan.rs::tests`）

1. `dead_or_missing_pid_turns_lost_after_grace`：死 pid/无 pid 前 2 拍不翻，
   第 3 拍翻 Lost；
2. `transient_probe_failure_recovers`：失败 1 拍后探活转真，计数清零、保持
   Running；
3. 既有用例 `live_pid_stays_running_and_terminal_rows_are_untouched` 保持绿
   （活 pid 不翻、终态行不动）。

## 4. 手工验收路径

1. 起 PF，跑长后台任务（`sleep 60`），开任务弹窗：全程「运行中」，无瞬时
   「已失效」闪烁；
2. `taskkill /F` 杀该 bash：~3s 内变「已失效」（延迟可接受）；
3. 正常结束的任务：settled 行落账后显示「已完成」，无 lost 闪现。
