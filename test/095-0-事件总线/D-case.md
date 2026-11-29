# 095-0-D 验收用例（G6 轮询收敛）

> 状态：**已实现**（2026-11-29，bd `pi-flash-qqvu`）。
> 设计依据：`docs/模块设计/095-事件总线和异步任务/095-0-事件总线与完成唤醒.md` §4-D。

## 1. 收敛结果

G6 的 3 条独立长跑循环（120ms / 3s / 30s）收敛为 **1 条 120ms 主泵**：

| 节拍 | 原实现 | 现实现 | 语义 |
|---|---|---|---|
| svc outbox | 主泵 `%3` ≈ 360ms | 主泵**每拍** 120ms | 设计优先项；远程消息呈现延迟 ≤120ms |
| 插件弹窗重取 | 主泵每拍 + 内部 1s 自限 | 不变 | 1s parity |
| 3s 外部追加观察 | 独立 `cx.spawn` 循环 | S2 watcher **起不来时**主泵每 25 拍（3s）派生 | watcher 正常时零成本 |
| 30s recents 对账 | 独立 `cx.spawn` 循环 | 主泵每 250 拍（30s），读盘走 `background_spawn` | 不占 UI |
| 120ms 泵本体 | 独立循环 | 唯一节拍 owner | 其它节拍由拍数派生 |

代码：`crates/app/src/startup/pumps.rs`（`spawn_pump_120ms(cx, poll_external)`；
`spawn_external_append_watch` / `spawn_recents_poll` 已删除）。

## 2. 不并入的三处（含理由）

| 项 | 位置 | 理由 |
|---|---|---|
| 500ms token_probe 轮询 | `services/token_probe.rs` | 单次探针内的**有界等待**（等子进程写 dump，≤30s）；不是常驻 timer，并入会引入任务生命周期状态 |
| 500ms script 轮询 | `tasks/run.rs` | 单个脚本任务的 `try_wait` 循环（到任务超时/中止）；同上 |
| 150ms fs 泵 `try_recv` | `startup/pumps.rs`（`spawn_fs_watch_pump`） | **纪律：带实测数字再动**。本次不改，行为等价 |
| 60s 空闲退役 / 046 20s 调度 | `session/retire.rs` / `services/scheduler.rs` | 各自领域的生命周期泵，不属 G6 五处 |

## 3. 行为等价断言（自动化）

```bash
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash          # 639 passed, 2 ignored
RUST_MIN_STACK=16777216 cargo test -p pi-link --lib               # 309 passed
cargo build -p app
```

无新增常驻 timer：`grep -rn "timer(std::time::Duration" crates/app/src/startup/pumps.rs`
→ 主泵 120ms、fs 泵 150ms（本轮按纪律不动）、启动页闸门 60ms（启动期短跑）。
G6 范围内新增 timer 数 = 0。

## 4. 真机实测（2026-11-29，隔离实例 `tmp/ui-095-accept`）

夹具：一个持有活 pid 的 `running` 台账行、一个已结算行、一个死 pid 孤儿行；
第二个项目下的会话用于 recents。全程 pif-ui，未抢真实屏幕、未用 OS 截图。

| 项 | 操作 | 实测 | 结论 |
|---|---|---|---|
| 启动扫台账 | 启动后读 `pfctx.log` | `[tasks] registry scan: 3 ledger row(s)`；1s 后 `registry changed: running=2 done=1` | ✅ 启动即回灌台账 |
| 孤儿裁决 | 等后台探活 | `[agent_tasks] orphan adjudication: 1 task(s) marked lost` | ✅ 死 pid → lost |
| S2 外部追加 | 外部 append 一条合法 assistant entry | 台账 `[wake] refresh kind=s2.external_append … latency_ms=610`；界面 `messages.count 1→2`，**1.8s** 可见 | ✅ watcher 生效（1s 去抖 + 读盘） |
| 30s recents | `touch` 另一项目会话文件 | `session-recents.json` 的 `last_active_ms` 在 **8s** 后更新 | ✅ 拍数派生节拍在跑（窗口边界命中） |
| svc 120ms | 向 `pf-svc/sessions/probe-out.jsonl` 写一行，轮询文件被消费（size→0） | 5 次：**141 / 165 / 154 / 159 / 164 ms** | ✅ 与 120ms 拍一致（旧 `%3`≈360ms 下界应 ≥240ms） |
| 空闲负载 | 15s CPU 采样（debug） | 0.56s / 15s = **3.8%** 单核；WS 163MB | ✅ 无常驻重活（debug 构建，仅作量级参考） |
| 无新增 timer | `grep timer` + 代码 | 仅主泵 120ms + 启动页闸门 60ms | ✅ |

未覆盖：**插件弹窗 1s 重取**需要已装 PF 插件（隔离实例插件数=0，代码路径本卡未改）；
**3s 外部追加退路**需要 watcher 起不来才启用，正常环境无法自然触发（代码保留、S2 正常时零成本）。

验收截图：`tmp/ui-095-accept/accept.png`（后台任务弹层：运行 1 / 完成 2，含「已失联」行；
外部追加消息；无任务完成卡片）。

## 5. 真机抽查步骤（复跑）

1. 启动隔离实例，`pif-ui wait --path app.booted --truthy`
2. **外部追加**：watcher 正常时用外部工具改会话文件 → 2s 内界面重读（S2 走 watcher，不等 3s）
3. **recents**：外部改其它会话文件 → 30s 内会话清单活跃时间回灌（`[perf]`/日志无报错）
4. **svc**：注入一条 `*-out.jsonl` 信箱事件 → 文件在 ~120ms 拍内被消费（此前 ~360ms）
5. **插件弹窗**：打开插件弹窗，QR/内容 1s 刷新一次（不因 svc 提速变快）
6. 空闲 2 分钟：无新增周期性日志/CPU 抖动（只有 120ms 泵一拍的空转）

## 6. fs 泵实测待办（未动）

若后续确需把 150ms `try_recv` 轮询并入主泵，须先补：

- `[perf] fs_watch: poll_wakes=N / idle_wake_ratio / batch_latency_us` 前后对比
- 目标：空闲唤醒次数下降且批延迟不劣化（100ms 去抖 + 150ms 轮询 → 120ms 节拍）
