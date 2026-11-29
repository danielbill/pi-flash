# 095-0-C 验收用例（branch generation fencing）

> 状态：**已实现**（2026-11-29，bd `pi-flash-9fpl`）。
> 设计依据：`docs/模块设计/095-事件总线和异步任务/095-0-事件总线与完成唤醒.md` §4-C。

## 1. 落点

| 件 | 位置 | 说明 |
|---|---|---|
| `branch_gen` | `session/runtime/mod.rs`（`SessionRuntime`） | 与进程 epoch 正交；初始 0，fork/clone 落地 +1 |
| 递增点 | `session/fork.rs::on_fork_response(success)` | fork 与 clone 共用落地端；FileBound 只换 pool key、实体不重建 |
| 投递侧比对 | `session/pool/wake.rs` | `gen_allows` = **同代才放行**（`g == current`）；`started_gen` 章值 = 到达时目标会话当前代号 |
| 队列闸 | `session/runtime/queue.rs` | `QueuedInput.branch_gen: Option<u64>`；flush 前过滤 `Some(g) < current`（用户输入 None 永不过闸） |
| 子代理 settle | `session/runtime/subagents.rs` | 不命中时记 `settle missed: child=… gen=N (other branch?)` |

## 2. 语义表

| 场景 | event gen | current | 放行 |
|---|---|---|---|
| 普通外部事件（无分支语义） | 未盖章 None | 任意 | ✅ |
| 会话内事件（盖章=到达时 0） | 0 | 0 | ✅ |
| fork 后新分支事件 | 1（盖章=到达时 1） | 1 | ✅ |
| fork 后父分支旧事件 | 0（started 盖章） | 1 | ❌ 只记 `dropped_gen` |
| 未盖章事件自带 gen > 0（异常源） | 2 | 1 | ❌ 超前不可信 |
| 排队中的事件注入（fork 前入队） | `Some(0)` | 1 | ❌ flush 丢弃并记 `queue fencing` 日志 |
| 排队中的用户输入 | `None` | 1 | ✅ |

> 2026-11-29 修订：任务完成通知改走 pi 原生 `sendMessage`（同 subagent），S7 三类行全
> `View`，**不再经 Wake**；上表保留为 Wake 的通用 gen 语义（外部事件/未来源）。

## 3. 自动化

```bash
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash session::pool::wake
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash session::runtime::queue
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash session::
RUST_MIN_STACK=16777216 cargo test -p app --bin pi-flash          # 全量
```

新增/修改用例：

- `wake::tests::gen_fencing_requires_same_generation`（同代才放行）
- `wake::tests::parent_branch_events_do_not_enter_forked_branch`
  （父代 task.settled 章 0 vs current 1 → 拒；未盖章事件恒放行）
- `queue::tests::stale_event_inputs_are_fenced`（None/同代/旧代三态）
- `subagents` 相关既有用例随 `settle(..., gen)` 新签名更新

## 4. 真机（可选，隔离实例）

> 2026-11-29 修订：任务 settled 已改 pi 原生通知，不再经 Wake；原「任务结算演练」
> 失效。gen fencing 现由 §3 单测覆盖；真机演练待后续 PF 外部事件源（S1/S2 当前
> 均为广播/Refresh，不产生 Wake 注入）。

## 5. 本卡不做

- rewind fencing（PF 无 rewind，面比 zcode 小）
- 跨会话 `child_id` 归属判定（只记台账，不跨会话检索）
