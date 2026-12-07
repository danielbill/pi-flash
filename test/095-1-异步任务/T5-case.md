# 095-1-T5 验收用例（孤儿裁决容错窗：活任务误标「失联」修复）

> 状态：**已实现/已核实**（2026-12-07）。设计依据：
> `docs/模块设计/095-事件总线和异步任务/095-1-异步任务系统.md` §6「容错窗」。

## 1. 事故回顾（根因证据链）

- 现场：任务弹窗里一条 **bash 进程全程存活**的后台任务（started→settled 全链
  完整，`durationMs=59296`）显示「失联 · 用时 0s」；运行期内被翻失**两次**
  （07:03:09.338 / 07:03:14.319），中间被台账 updated 重读恢复过 running。
- 判定振荡：同字节台账、同活 pid，探活结果假（09.338）→ 真（~11.3 重读，无
  flip 日志）→ 假（14.319）。探针（OpenProcess/GetExitCodeProcess/GetProcessTimes
  + 创建时间门）对同输入不可能振荡 ⇒ 触发源为**瞬时环境扰动**（时钟阶跃/AV/
  调度抖动等，未定位；独立 Rust 探针 + node 复刻均无法按需复现）。
- 排除项：台账解析（started/updated/settled 全链核对）、from_wire、pid 复用
  门（2026-12-03 事故口径）、轮转、S7 watcher、聚合口径、多实例干扰。

## 1.5 根因判定与终极修复（2026-12-07 补，身份锚点）

- 用户长期观察：失联行事后都会回来（list 最终反映正常）——与振荡证据互证：
  失联是**暂态误判**，台账权威数据在重读时自愈。且用户指出设计病灶：
  **wall clock 对表本身就是衍生信息**——两个读数来自同一只钟的不同瞬间，
  任何时钟步进（Hyper-V/NTP）都能倒置比对，1.5s 容差只是把击穿面缩小到
  「回拨 > 1.5s」。正确做法是不对表：**记录内核事实，内核对内核相等**。
- 实现：行级 `first_seen_creation`（纯内存）——PF 首见该行时读进程创建时间
  （内核快照，终生不变）锚定为身份；之后每拍只比对相等。pid 活且等 ⇒ 确定
  在跑；不等 ⇒ 确定复用；读不到 ⇒ 确定已死。首见准入（孤儿无锚点场景）
  用一次 `creation ≤ startedAt + 1.5s` 挡复用幽灵。活进程不可能再被标失联。
- 命名：状态定「失联」（暂态、可自愈），不「失效」（暗示终态）；
  i18n `agent_task.status.lost` 已回改。

## 1.5 根因判定与二次加固（2026-12-07 补）

- 用户长期观察：失联行事后都会回来（list 最终反映正常）——与振荡证据互证：
  失联是**暂态误判**，台账权威数据在重读时自愈。
- 最可疑触发源：**创建时间门被时钟回拨击穿**。bash spawn→台账落账仅差几 ms，
  `creation ≤ startedAt` 在这个窗口内经不起任何毫秒级时钟回拨（本机为
  Hyper-V VM，宿主会静默校正客机时钟）；门一旦被穿，每拍探活全败直到
  settled 收口——与「翻失两次、中间靠重读恢复」的形态完全吻合。
- 加固：`pid_alive_since` 门加 `CREATION_SLACK_MS=1500`（真实 PID 复用的创建
  晚于落账几秒到几小时，防线不受损）；配合容错窗双保险。
- 命名：状态定「失联」（暂态、可自愈），不「失效」（暗示终态）；
  i18n `agent_task.status.lost` 已回改。

## 2. 修复设计（crates/app/src/tasks/agent/orphan.rs）

- 行级 `probe_fails: u32` 纯内存计数（`AgentTaskRow`，非持久化）：
  - 探活真 → 清零；
  - 探活假 → +1；连续 `PROBE_FAIL_GRACE=3` 拍假才翻 `Lost`；
  - 容错窗内保持 Running 显示；全量重读重建行 ⇒ 计数自然归零。
- 代价：真死任务的「失联」显示延迟 ~3s（1s 探测节拍 ×3）。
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
   「失联」闪烁；
2. `taskkill /F` 杀该 bash：~3s 内变「失联」（延迟可接受）；
3. 正常结束的任务：settled 行落账后显示「已完成」，无 lost 闪现。
