# 095-1-T2 验收用例：唤醒接线（S7）+ 前台 sleep 守卫

对应卡 `pi-flash-6o3g`；设计稿 `095-1-异步任务系统.md` §4.5、§8.1，`095-0-事件总线与完成唤醒.md` §4-A。

本卡只做两件事：
1. **通知接线**：任务台账 `<会话>.tasks.jsonl` 的新增行 → 总线（三类行全 `View`，只刷任务面板）；扩展结算后走 subagent 同款三件套：`appendEntry("task-settled")` + `ctx.ui.notify`（人的通知 = 扩展消息 toast）+ `pi.sendMessage({customType:"task-completion", display:false})`（只给 agent），空闲 `triggerTurn`、流式 `steer`；PF transcript 零接触（三路径过滤，2026-11-29 二改）。
2. **sleep 守卫**（照 zcode，不自创变体）：`pi.on("tool_call")` 拦前台 `sleep N ≥ 25s`，拒绝文案指向 `run_async`，阈值常量与 `run_async` 描述同源。

## 1. 自动化（每次改动必跑）

```bash
# 扩展侧（守卫 9 例 + 入口/通知钩子；全套 54 例）
cd extensions/pf-taskrunner && node --test test/*.test.ts

# Rust 侧
cargo build -p app
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash      # 638 绿
RUST_MIN_STACK=16777216 cargo test -p pi-link --lib           # 309 绿（台账路径反解）
```

| 层 | 用例 | 钉住什么 |
|---|---|---|
| `test/sleep-guard.test.ts` | 阈值 25 / 24.9 | `FOREGROUND_SLEEP_MIN_SECONDS` 与行为一致 |
| 同上 | standalone / followed by | 拒绝描述格式照 zcode |
| 同上 | `&`、重定向、`#注释`、`0025`、`25.0` | 四条绕过路径都判 sleep |
| 同上 | `echo a; sleep 30`、`FOO=1 sleep 30`、`/bin/sleep`、`timeout 40 sleep`、`sleep 25s` | 自限：只查第一个顶层元素、非裸 sleep 放行 |
| 同上 | `(sleep 30)`、`{ … }`、`if … fi`、引号 | 子 shell/控制结构按原文判 |
| 同上 | cmd 方言、后台不可用 | 拦了给不出替代 → 放行 |
| `test/index.test.ts` | `tool_call` + `bash sleep 30` | 返回 `{block:true, reason}` 且含 `run_async` |
| 同上 | `sleep 20` / 非 bash 工具 / 无 input | 放行（返回 undefined） |
| 同上 | `PF_TASKRUNNER_SHELL=cmd.exe` + `sleep 300` | cmd 方言放行 |
| 同上 | 结算 → `appendEntry` + `notify` + `sendMessage` | `task-completion`、`display:false`、details 带 taskId；空闲 `triggerTurn`、流式 `steer` |
| `services/eventbus/sources/task_file.rs` | 三种行 | started/updated/settled 全 `View`；eventId 带 seq |
| 同上 | 坏行 / 非台账路径 | 静默跳过，绝不投给错会话 |
| 同上 | 游标增量 + 半行 + UTF-8 跨块 + 轮转 | 只吐完整新行，中文不劈 |
| `session/runtime/custom_msg_tests.rs` | `task_completion_msg_is_hidden_from_transcript` | live 流不落 transcript（人的通知 = toast） |
| `session/messages/model/actual_ctx_tests.rs` | `task_completion_custom_msg_is_not_in_transcript`（磁盘重放） | 重开会话也不渲染，transcript 零接触 |
| `session/pool/wake.rs` | `view_events_never_touch_the_session` | View 批在池/不在池都不注入 |

## 2. 真机链路（手动，配 `PI_FLASH_TASKRUNNER=1`）

taskrunner 默认关（`dev_flags::default_for("taskrunner") == false`），T3 才接设置页。验证前：

```bash
PI_FLASH_TASKRUNNER=1 PI_FLASH_PERF=1 cargo run -p app
```

1. **run_async → pi 原生唤醒**
   - 会话里让 agent 调 `run_async("sleep 3 && echo hi")`，工具立即返回、turn 结束；
   - 约 3s 后会话自动起一轮；模型收到 `task-completion` custom message（display:false）；
   - 用户在屏幕右上看到扩展消息 toast「后台任务完成 · task_x · 3.0s」（与「子代理完成」同款），
     **transcript 无任何新增元素、没有 InputPanel 队列卡**；
   - 任务面板同步显示 done（台账 → S7 View）。
2. **台账即视图**
   - `<PF数据目录>/pfctx.log` 的 `eventbus` tag 只应见 `view`/`refresh`，**不应再出现 `inject kind=task.settled`**；
   - `[perf] eventbus.s7` 是读+解析段耗时，用于面板刷新预算。
3. **通知只在 toast 与面板**
   - InputPanel 不出现 `[PF 事件|…]` 队列卡；消息流**零新增元素**（custom message 已过滤）；
   - 任务终态在 toast（瞬时）与任务面板（持久）可查，面板仍是操作入口。
4. **fork**
   - native 通知由 pi 会话自身承载，PF 不再对完成通知做 gen 判定；S7 全 View，fork 后旧分支只影响面板历史行，不产生注入。

## 3. sleep 守卫行为表（真机）

用带 `bash` 工具的会话直接试：

| 输入 | 期望 |
|---|---|
| `bash {"command":"sleep 30"}` | 被拦：`Blocked: standalone sleep 30. … call run_async … Do not chain shorter sleeps…` |
| `sleep 30 && echo hi` | 被拦：`sleep 30 followed by: echo hi` |
| `sleep 30 &` / `sleep 30 > /dev/null` / `# note\nsleep 30` | 被拦（绕过路径不成立） |
| `sleep 24`、`sleep 24.9` | 放行 |
| `echo a; sleep 30` | 放行（自限：只看第一个顶层元素，与 zcode 一致） |
| `run_async("sleep 30 && echo hi")` | 放行（守卫只拦前台 `bash`） |

## 4. 本卡不做（留给后续）

- PF 侧任务视图/面板/fn bar 按钮、孤儿 pid 探活 → T3。
- `autoBackgroundMs`（前台超时自动转后台）属 pi core，扩展只能 block/改输入 → T5 上游。
- sleep 守卫的「同轮累计拦截」「首错只教学不拦」等自创变体：**明确不做**（照 zcode）。
