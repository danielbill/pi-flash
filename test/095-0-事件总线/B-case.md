# 095-0-B 验收用例（TaskRegistry 跨源聚合视图）

> 状态：**已实现**（2026-11-29，bd `pi-flash-0s49`）。
> 设计依据：`docs/模块设计/095-事件总线和异步任务/095-0-事件总线与完成唤醒.md` §4-B。

## 1. 落点

| 件 | 位置 | 职责 |
|---|---|---|
| 统一六态 `TaskStatus` | `crates/pf-context/src/domain/tasks.rs` | running + zcode 六终态；`impl From<Outcome>` 单向收敛；`from_wire` 未知→`lost` |
| 聚合器 | `crates/app/src/tasks/registry.rs` | 四源投影 / 排序裁剪 / 签名变迁 / 后台扫台账 |
| Chat 接线 | `shell/chat.rs` 字段 `registry`；`session/pool/wake.rs::bus_pump` | 1s 自限刷新；变迁发 `registry.changed`（`Delivery::View` 广播） |
| 启动扫描 | `startup/pumps.rs` → `registry::spawn_scan()` | 后台线程 `pf-scan-tasks`，扫会话根全部 `*.tasks.jsonl`（单文件尾 64KB，`[perf] tasks.registry_scan`） |
| 快照断言面 | `automation/snapshot/settings_dialogs.rs` 键 `task_registry` | `{running, subagents_running, rows[{id,source,title,status,started_at,ended_at,detail}]}` |

**实有四源**（设计稿「五源」修正：bot 源在本仓不存在，script 子进程归 046 `TaskKind::Script`）：

| Source | 事实源 | 读取方式 |
|---|---|---|
| `session` | runtime 池 `agent_running` | 内存 |
| `auto_agent` / `auto_script` | 046 `TasksState.runs`（DB 缓存） | 内存，按 `spec.kind` 分源 |
| `agent_task` | `<会话>.tasks.jsonl` | 当前会话按 mtime 增量重读；跨会话启动扫一次尾 64KB |
| `subagent` | `SessionRuntime.subagents` 派发账本 | 内存（`records()` / `running_count()`，T4 复用） |

**映射表（唯一来源，T4 子代理按钮不得另立）**：

| 原状态 | TaskStatus |
|---|---|
| `Outcome::Running` / `ChildStatus::Running` | `running` |
| `Outcome::Ok` / `ChildStatus::Completed` | `completed` |
| `Outcome::Failed` / `ChildStatus::Error` | `failed` |
| `Outcome::Timeout` / 台账 `killed` | `killed` |
| `Outcome::Skipped` / `ChildStatus::Rejected` / 台账 `cancelled` | `cancelled` |
| `ChildStatus::Aborted` / `ChildStatus::MaxTurns` / 台账 `stopped` | `stopped` |
| 孤儿 pid 探活死 / 未知线缆字面 | `lost` |

## 2. 自动化

```bash
RUST_MIN_STACK=16777216 cargo test -p pf-context          # 62 passed（含 task_status_maps_outcomes_and_wire）
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash tasks::registry   # 5 例
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash  # 634 passed, 2 ignored
RUST_MIN_STACK=16777216 cargo test -p pi-link --lib       # 309 passed
```

registry 单测覆盖：运行中在前/历史裁剪、同状态重复刷新不报变迁、终态翻转报变迁、
046 映射与脚本/Agent 分源、子代理六态映射、同 id 去重（实读优先于扫描快照）、
扫盘只认 `*.tasks.jsonl`。

## 3. pif-ui 真机（隔离实例）

夹具同 `test/095-1-异步任务/ui.md` §2（`PI_FLASH_DIR` + `PI_CODING_AGENT_SESSION_DIR`，
会话与 `<stem>.tasks.jsonl` 并排）。

1. 启动：`PI_FLASH_DIR=… PI_CODING_AGENT_SESSION_DIR=… PI_FLASH_AUTOMATION=auto ./target/debug/pi-flash.exe`
2. `pif-ui wait --path app.booted --truthy`
3. `pif-ui exec session.open --arg path=<fixture>.jsonl`
4. **台账三态**：`pif-ui snapshot dialogs` 断言
   `task_registry.running == 1`、`task_registry.rows` 含
   `{status:"running"}`（真活 pid）、`{status:"completed"}`、`{status:"lost"}`（假 pid 4000000 经孤儿探活）
5. **变迁广播**：向 `<stem>.tasks.jsonl` 追加一条 `settled` → 等 ≤1.5s →
   `running` 减一、`status` 变 `completed`；`pfctx.log` 出现
   `tasks: registry changed: running=N done=M`（tag `tasks`）
6. **详情/标题**：`rows[].detail` = 输出文件路径；`rows[].title` = description，缺省回落 command
7. **零打扰**：面板未打开时 registry 照常刷新（数据面不依赖 UI）

## 4. 本卡不做（留给后续卡）

- 视觉接线（状态栏「运行中 N」段 / 任务页分段）→ 095-1-T4 / 046 页后续迭代
- bot 源：本仓无 wxbot/锁文件代码；将来入仓再加 `Source::Bot`（接口不变）
- 跨实例聚合（V3 管家范畴），不做
