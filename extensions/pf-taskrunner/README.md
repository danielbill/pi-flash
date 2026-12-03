# pf-taskrunner

095-1 异步任务系统：让长命令**脱离当前轮**跑，结束时由 PF 的事件总线唤醒模型——
不是让模型在 `bash` 里写 `sleep` 循环等结果。

## 工具面（三件，**刻意没有 wait_task，也没有读输出工具**）

| 工具 | 语义 |
|---|---|
| `run_async(command, description?, timeoutMs?)` | spawn 后台任务，立即返回 `taskId` + 输出文件路径 |
| `query_tasks(status?, running_only?, includeTerminal?, limit?)` | registry 内存快照（状态/耗时/退出码/输出大小）；`running_only=1` 只回 running；单次上限 20 行（最近优先） |
| `stop_task(taskId)` | 先标 `stopped` 再杀整棵进程树 |

没有 `wait_task`：等待是 runtime 的 promise，不是模型的时间片。给出 wait 工具，
模型就会把它当 `sleep` 用，阻塞语义原地复活。

没有读输出工具：输出文件路径随 run_async 结果返回，模型用自带 `read` 工具读尾巴
即可（zcode `TaskOutput` DEPRECATED 同向；2026-11-29 用户拍板减工具面）。

## 前台 sleep 守卫（照 zcode，T2）

`pi.on("tool_call")` 在 `bash` 执行前拦「第一个顶层元素是 `sleep N`（N ≥ 25s）」的
前台命令，返回 `{block: true, reason}`——进程根本不启动。拒绝文案指向
`run_async`（until 循环 / 直接后台跑），并明确禁止「拆成小 sleep 绕过」。

- 阈值 `FOREGROUND_SLEEP_MIN_SECONDS = 25` 与 `run_async` 描述**读同一常量**；
- 只查第一个顶层元素（`echo a; sleep 30` 放行）、`<25s` 放行、`cmd`/`legacy-shell`
  方言放行、后台不可用放行——自限与 zcode 一致，不做额外花样。

## Stall 看门狗（6bxp/ctkv/1ut0 一鱼三吃）

结算由 child exit 事件驱动：命令永不退出（管道里 grep 等 EOF、测试 exe 孤儿
占管道）且 `timeoutMs` 未武装时，任务会无限 running 且**没有任何信号**。看门狗
补的就是这个信号：`#tick` 每 2s 喂 `outputBytes`，**持续 `STALL_NOTIFY_MS`（5min）
零增长 → 注入一条 advisory**，走 completion 同款渠道（toast 给人 + `task-stall`
custom message 只给 agent，空闲 `triggerTurn`/流式 `steer`）。

- **fire ≠ 挂死**：静默编译、管道块缓冲（grep/tail/sort）长一个样，文案必须
  传达 informational，引导结束回合继续等或一次核验后 `stop_task`，严禁
  echo 空转（1ut0 病根）；
- 任何字节增长即重置窗口与退避；通知指数退避封顶（`backoff^5` = 160min）；
- 终态即退役；重放恢复的 running 不看门（无 ticker，PF 探活管裁决）；
- 窗口可用 env 覆盖：`PF_TASKRUNNER_STALL_MS` / `PF_TASKRUNNER_STALL_BACKOFF`
  （运维调参 / 测试缩窗）；纯逻辑在 `stall.ts`，时间行为全部单测钉死。

## 落点（与 PF 侧同规则，两侧各自算、不传参）

会话文件 `…/<主名>.jsonl` 旁：

- 台账 `…/<主名>.tasks.jsonl`（append-only；行类型 `started` / `updated` / `settled`）
- 输出 `…/<主名>.tasks/<taskId>.out`（stdout+stderr 直写，永不进内存缓冲）

Rust 侧对应 `pi_link::paths::agent_task_ledger_path` / `agent_task_output_dir`。

## 三条边界

1. **通知走 pi 原生渠道（与 pf-subagents 完全同款）**：结算先写台账 + claim，
   再由 `index.ts` 走三件套——`appendEntry("task-settled")`（面板当帧切终态）+
   `ctx.ui.notify`（**人的通知 = 扩展消息 toast**，「子代理完成」同一条通道）+
   `pi.sendMessage({customType:"task-completion", display:false})`（只给
   agent）；空闲 `triggerTurn`、流式 `steer`。PF 不再向用户队列注入 Prompt。
2. **transcript 零接触**：started/updated 只进 `tasks.jsonl`；终态 custom
   message 只给模型读，PF 三路径过滤不渲染（2026-11-29 二改：不在会话
   渲染层写任何自定义元素）。
3. **崩溃不假装收尾**：pi 被 SIGKILL 时 `session_shutdown` 不会触发，台账留下
   `started` 待裁决；PF 侧用 pid 探活判 `lost`。正常退出（`reason=quit`）才全杀。

## 开关与分发

- 开发旗标键 `taskrunner`（`PI_FLASH_TASKRUNNER=0` 可强关），**默认开**（0.8.0
  正式开放）：T1 骨架阶段曾默认关，导致真机首装看不到 `run_async` 等工具。
- 分发 = 随包 `extensions/pf-taskrunner`，必须在 `scripts/release.sh` 的
  `SHIP_EXTS` 登记（漏登记 = 静默缺席，0.5.0 实录）。
- shell 解析照 pi 自己口径（`docs/shell-aliases.md`）：Windows 依次找 Git Bash
  固定路径 → `git.exe` 同级 → PATH；Unix `/bin/bash` → PATH `bash` → `sh`。
  `PF_TASKRUNNER_SHELL` 可覆盖（排障用——模型写的是 bash 语法，落到 cmd.exe 会
  语法错）。

## 测试

```bash
cd extensions/pf-taskrunner && node --test test/*.test.ts
```

单测跑真实子进程（不 mock spawn）；台账用注入时钟测节流与轮转。
