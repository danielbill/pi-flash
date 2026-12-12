# pf-taskrunner

095-1 异步任务系统：让长命令**脱离当前轮**跑，结束时由 PF 的事件总线唤醒模型——
不是让模型在 `bash` 里写 `sleep` 循环等结果。

## bash 接管（zcode `auto_on_timeout` 等价物，2026-12-06 终版）

**执行权在 harness，不在模型**：本扩展注册同名 `bash` 覆盖内置（官方支持，
无警告），只注入 `operations.exec`——shell 解析/环境/截断/`BashToolDetails`/
renderer 全部仍由内置实现负责，我们只接管「等多久」。

- **前台等待两档：默认 15s；`to_async_timer: 0` 直接异步**（2026-12-06 用户三轮拍板
  收敛：「是 0 和 15，15 是默认值」；zcode `ASSISTANT_BLOCKING_BUDGET_MS = 15_000` 是
  assistant-mode 阻塞预算的原型）。入口是 bash 的 per-call 参数 **`to_async_timer`**——
  **0 = 不等前台，派发即转后台**（显式异步声明，zcode `run_in_background` 收编进同一
  参数，避免双出口误选）；缺省或任何非 0 值 = 15s 前台等待（没有连续区间，非 0 一律
  归默认档）。不做全局开关：作用域就是这次调用，模型清楚自己为何选档。预算内完成 →
  与内置逐字一致的输出；预算耗尽 →
  **不杀进程**，转后台 + 立即返回回执（**旧 `run_async` 原文，一字不改**——模型不需要知道内部
  为何转后台），退出时照常唤醒模型
  （`runner.arm()` 摘掉静默位）。
  注意别跟 120s 混：`DEFAULT_BASH_TIMEOUT_MS = 120s` 是 zcode bash 自己的 timeout
  缺省值（CLI 里兼作前台 deadline），拿它当阻塞窗口 = 每条长命令白占 turn 两分钟。
- **`timeout` 参数 = 任务总时长上限**，不是耐心值，也**不是等待窗口**。未声明走默认
  **600s**（`DEFAULT_TASK_TIMEOUT_MS`）；声明了就按声明走，只有超过绝对上限 **7200s**
  （2h，2026-12-09 拍板）才钳到上限，到点杀整棵进程树 + 结算通知（`killed`，通知必达）。
  前台只等两档之一（默认 15s / 0 直接异步；声明 `timeout` 比预算短则按声明）：
  **声明再长也不会跳过等待**——2026-12-06 真机教训：模型习惯给 `grep`/`sed` 写
  `timeout:15`，早期「声明 > 预算即派发转后台」把它们全丢后台，输出不回内联，
  预算形同虚设。
- **abort 也转后台**：中止的是等待，不是命令（zcode 同向）。
- **面板不洗屏**：前台命令转后台之前**不写台账**（`hidden: true`），预算内完成就地销
  输出文件；只有真转后台才补写 `started` 行入账。任务面板只应有真正的后台任务——
  早前每条 `grep`/`sed` 都挂一张「foreground bash 已完成」卡片。
- **面板标题 = 命令本体**：前台接管不传 `description`，PF 面板回落用 `command`（点击
  看全文），不再是一堆同名「foreground bash」分不清谁是谁。
- 回执整份换 `backgroundReceipt()`（旧 `run_async` 那套话术 + 已产出尾巴），模型
  看到的东西与历史完全一致，零迁移成本。
- 应急开关：`PI_FLASH_BASH_BUDGET=0` 不注册覆盖（回落内置 bash）；正数覆盖预算秒数。
- `run_async` 工具**已删除**（2026-12-06）：后台化是 harness 的内部行为，两个都
  能跑命令的出口只会诱发误选（模型曾把它当等待器用）。

## 工具面（两件，**刻意没有 wait_task，也没有读输出工具**）

| 工具 | 语义 |
|---|---|
| `bash`（接管） | 预算内同步返回真实结果；超预算 → 转后台，回 `taskId` + 输出文件路径 |
| `bash_bg_task(action, ...)` | 两 action：`list` = registry 内存快照（状态/耗时/退出码/输出大小；`running_only=1` 只回 running；单次上限 20 行（最近优先））；`stop` = 先标 `stopped` 再杀整棵进程树 |

没有 `wait_task`：等待是 runtime 的 promise，不是模型的时间片。给出 wait 工具，
模型就会把它当 `sleep` 用，阻塞语义原地复活。

没有读输出工具：回执带输出文件路径，模型用自带 `read` 工具读尾巴即可
（zcode `TaskOutput` DEPRECATED 同向；2026-11-29 用户拍板减工具面）。

## 前台 sleep 守卫（照 zcode，T2）

`pi.on("tool_call")` 在 `bash` 执行前拦「第一个顶层元素是 `sleep N`（N ≥ 25s）」的
前台命令，返回 `{block: true, reason}`——进程根本不启动。拒绝文案指向
bash 的 until 循环（会被自动转后台），并明确禁止「拆成小 sleep 绕过」。

- 阈值 `FOREGROUND_SLEEP_MIN_SECONDS = 25` 独立于前台预算常量（两个数不能混）；
- 只查第一个顶层元素（`echo a; sleep 30` 放行）、`<25s` 放行、`cmd`/`legacy-shell`
  方言放行、后台不可用放行——自限与 zcode 一致，不做额外花样。
- 这是 zcode 那唯一一道硬闸的逐字同构版本（`bash-semantics.ts:335-385`）。

## 闸门清单（一道硬闸 + 一套接管）

| 层 | 判据 | 与 zcode 的关系 |
|---|---|---|
| sleep 闸 | 首顶层元素是裸 `sleep N`，N ≥ 25 → block | **完全相同**（阈值/放行面/文案结构均照抄） |
| bash 接管 | 前台等待 120s 后转后台（非拦截） | `auto_on_timeout` 等价物：到位就转后台，模型零感知 |

**两个数不能混**（2026-12-06 两轮复盘，真机各栽一次）：

- 25s 是 zcode 拦前台 **sleep 命令** 的口径（`bash-semantics.ts:340`），**不是预算**。
  曾把它套到 `timeout` 参数上（>25 一律拦）→ 误伤 `cargo test`+`timeout:120` 这类
  zcode 默认预算内的正当用法，更制造出「模型退守写 `timeout:15`」的数学边界
  （Goodhart），随后演化成 echo 空转毛病。
- 120s 才是预算（zcode `DEFAULT_BASH_TIMEOUT_MS`），现在是**等待上限**，由接管
  实现，不再是参数闸。曾经既拦过 `timeout>25` 也拦过 `timeout>120`：后者在真机
  里 `bash capture.py`（**不带 timeout**）照样阻塞几分钟，闸根本没参手——这条
  死路是「参数级闸只能拦声明，拦不住模型不写参数」的最终证据。

**已删的闸（不再复活）**：裸 echo 空转闸——无界枚举（`true`/`pwd`/`date`/`:`/`printf`
换原语即绕过）+ 可绕性高（无 running 上下文就放行），zcode 也没有此闸：
它的 echo 一样瞬回，伪等待无收益靠**循环结构 + 提示词**治理，不靠拦命令。

## 等待协议全局节（第四层引导，2026-12-06 zcode 对齐档1）

硬闸只拦已发生的伪等待；动机消解靠引导。`before_agent_start` 向
`systemPromptOptions.sections` 注入 `background_wait` 节（`wait-protocol.ts`）：
从第 1 个 turn 就告诉模型——结束回合=挂起等闹钟（唤醒必达）、timeout 是
时长上限不是等待时长、无操作原语等不到任何东西、等待条件用 bash until-loop
（会被自动转后台）、未收到通知前不要预测/编造后台结果。pi 对 sections 自带 diffing，
每 turn 重设同一文本零成本幂等；刻意不走 `systemPrompt` 返回路径（整段替换
打爆提示词缓存）。

落地形态：zcode 式「timeout 改写」不在提示词层做（pi 的 bash **无默认击杀
上限**，摘除 timeout 会让挂死命令永久挂起），而是**接管执行权**——同一个
120s 预算，到点转后台而不是杀，模型连 timeout 都不用写。

## 落点（与 PF 侧同规则，两侧各自算、不传参）

会话文件 `…/<主名>.jsonl` 旁：

- 台账 `…/<主名>.tasks.jsonl`（append-only；行类型 `started` / `updated` / `settled`）
- 输出 `…/<主名>.tasks/<taskId>.out`（stdout+stderr 直写，永不进内存缓冲；Windows
  管道路径落盘前经 `decode.ts` 转成 UTF-8——系统编码的输出不在入口转，前台回灌 /
  台账 tail / 模型事后 `read` 会同时变替换字符）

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
  正式开放）：T1 骨架阶段曾默认关，导致真机首装看不到后台工具。
- 分发 = 随包 `extensions/pf-taskrunner`，必须在 `scripts/release.sh` 的
  `SHIP_EXTS` 登记（漏登记 = 静默缺席，0.5.0 实录）。
- shell 解析照 pi 自己口径（`docs/shell-aliases.md`）：Windows 依次找 Git Bash
  固定路径 → `git.exe` 同级 → PATH；Unix `/bin/bash` → PATH `bash` → `sh`。
  `PF_TASKRUNNER_SHELL` 可覆盖（排障用——模型写的是 bash 语法，落到 cmd.exe 会
  语法错）。
- 输出里的非 UTF-8 字节按行判定后回退系统编码（`decode.ts`）：Windows 上回退编码
  按 `Intl` 默认区域推断（简中 gbk / 繁中 big5 / 日 / 韩，表外不猜），非 Windows
  不回退。`PF_TASKRUNNER_FALLBACK_ENCODING` 可覆盖（取值须是 TextDecoder 认的
  标签，如 `gbk`、`big5`；设成 `utf-8` 等于关闭回退）。

## 测试

```bash
cd extensions/pf-taskrunner && node --test test/*.test.ts
```

单测跑真实子进程（不 mock spawn）；台账用注入时钟测节流与轮转。
