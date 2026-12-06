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
- 这是 zcode 那唯一一道硬闸的逐字同构版本（`bash-semantics.ts:335-385`）。

## 闸门清单（两道：sleep + 前台预算）

| 闸 | 判据 | 与 zcode 的关系 |
|---|---|---|
| sleep | 首顶层元素是裸 `sleep N`，N ≥ 25 | **完全相同**（阈值/放行面/文案结构均照抄） |
| 前台预算 | 显式 `timeout > 120s` | 翻译 `auto_on_timeout`：zcode 到 120s 预算**转后台**，pi 只能阻塞到点**被杀**，所以派发前拒绝并指向 `run_async` |

**两个数不能混**（2026-12-06 两轮复盘，真机各栽一次）：

- 25s 是 zcode 拦前台 **sleep 命令** 的口径（`bash-semantics.ts:340`），**不是预算**。
  曾把它套到 `timeout` 参数上（>25 一律拦）→ 误伤 `cargo test`+`timeout:120` 这类
  zcode 默认预算内的正当用法，更制造出「模型退守写 `timeout:15`」的数学边界
  （Goodhart），随后演化成 echo 空转毛病。
- 120s 才是预算（zcode `DEFAULT_BASH_TIMEOUT_MS`）。一度把预算闸也删了（极端版
  「只留 sleep 闸」）→ 模型立刻改成前台 `bash` + `timeout: 240` 阻塞跑
  capture.py：**比空转更贵**，阻塞 turn 四分钟且到点被 kills、活全白干。

**已删的闸（不再复活）**：裸 echo 空转闸——无界枚举（`true`/`pwd`/`date`/`:`/`printf`
换原语即绕过）+ 可绕性高（无 running 上下文就放行），zcode 也没有此闸：
它的 echo 一样瞬回，伪等待无收益靠**循环结构 + 提示词**治理，不靠拦命令。

## 等待协议全局节（第四层引导，2026-12-06 zcode 对齐档1）

三道闸只拦已发生的伪等待；动机消解靠引导。`before_agent_start` 向
`systemPromptOptions.sections` 注入 `background_wait` 节（`wait-protocol.ts`）：
从第 1 个 turn 就告诉模型——结束回合=挂起等闹钟（唤醒必达）、timeout 是
击杀上限不是等待时长、无操作原语等不到任何东西、等待条件用 run_async
until-loop、未收到通知前不要预测/编造后台结果。pi 对 sections 自带 diffing，
每 turn 重设同一文本零成本幂等；刻意不走 `systemPrompt` 返回路径（整段替换
打爆提示词缓存）。

复查不落地的决策：zcode 式「timeout 参数改写/摘除」不可行——pi 的 bash
**无默认击杀上限**（不传 timeout 就不设 timer），摘除会让挂死命令永久挂起；
而 ≥25s 显式 timeout 已被闸②拦、裸 echo+timeout 已被闸③拦，可误读路径已
全覆盖，拦+教优于静默改写。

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
