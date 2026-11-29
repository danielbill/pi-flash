# 095-1-T2 验收用例：唤醒接线（S7）+ 前台 sleep 守卫

对应卡 `pi-flash-6o3g`；设计稿 `095-1-异步任务系统.md` §4.5、§8.1，`095-0-事件总线与完成唤醒.md` §4-A。

本卡只做两件事：
1. **S7 接线**：任务台账 `<会话>.tasks.jsonl` 的新增行 → 总线 → 095-0 Wake；`task.started` 盖当前 gen，`settled` 到达时 gen 过期只进历史（不注入）。
2. **sleep 守卫**（照 zcode，不自创变体）：`pi.on("tool_call")` 拦前台 `sleep N ≥ 25s`，拒绝文案指向 `run_async`，阈值常量与 `run_async` 描述同源。

## 1. 自动化（每次改动必跑）

```bash
# 扩展侧（含守卫 9 例 + 入口钩子 2 例；全套 52 例）
cd extensions/pf-taskrunner && node --test test/*.test.ts

# Rust 侧
cargo build -p app
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash      # 615 绿（本卡 +8）
RUST_MIN_STACK=16777216 cargo test -p pi-link --lib           # 307 绿（台账路径反解）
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
| `services/eventbus/sources/task_file.rs` | 三种行 | started/updated = `View`，settled = `Wake`；eventId 带 seq |
| 同上 | 坏行 / 非台账路径 | 静默跳过，绝不投给错会话 |
| 同上 | 游标增量 + 半行 + UTF-8 跨块 + 轮转 | 只吐完整新行，中文不劈 |
| `session/pool/wake.rs` | `started_gen_wins_over_settled_gen` | 开场 gen 2、当前 gen 1 → 丢弃；gen 2 → 放行 |
| 同上 | `view_events_never_touch_the_session` | View 批在池/不在池都不注入 |
| `services/eventbus/mod.rs` | `batch_delivery_picks_the_strongest…` | 同窗 started+settled 仍 Wake；注入文本跳过 started 行 |

## 2. 真机链路（手动，配 `PI_FLASH_TASKRUNNER=1`）

taskrunner 默认关（`dev_flags::default_for("taskrunner") == false`），T3 才接设置页。验证前：

```bash
PI_FLASH_TASKRUNNER=1 PI_FLASH_PERF=1 cargo run -p app
```

1. **run_async → 唤醒**
   - 会话里让 agent 调 `run_async("sleep 3 && echo hi")`，工具立即返回、turn 结束；
   - 约 3s 后会话自动起一轮；消息前缀 `[PF 事件|task.settled|s7.task_file:…]`；
   - stderr 见 `[perf] eventbus.s7: …`（读+解析段）与 `[perf] eventbus.wake: …`（唤醒器）——两者之和即 §10 的唤醒延迟预算（p95 < 1.5s）。
2. **台账即日志**
   - `<PF数据目录>/pfctx.log` 的 `eventbus` tag 每次投递一行：
     `t=… inject kind=task.settled target=… events=1 first=s7.task_file:<id>:<seq> latency_ms=…`
   - `latency_ms` 是「入总线 → 投递」，就是 §10 的现场数字。
3. **退役重开**
   - 让带任务的会话空闲到任务窗退役（30s 快窗），任务再 settled：日志应为 `reopen`，会话自动秒开并追投。
4. **gen 过期（C 阶段生效）**
   - A/B 期 `branch_gen` 恒 0，此路径永远放行；095-0-C 填入真 gen 后，fork 前开的任务 settled 应记 `dropped_gen`（只进历史视图，不注入）。单测已把判定钉死。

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
