# 052 级联删除验收用例：子会话 + 脚本任务日志随主会话走

> 2026-11-30；对应提交 `73ec5e91`（子会话级联）→ `dc469a7c`（脚本任务日志级联）
> → 本用例（`CascadeTargets` 单一真相源 + 端到端场景测试）。
> 设计稿：`docs/模块设计/052-会话管理.md`「子代理子会话级联」「脚本任务日志级联」节。

## 场景

主会话 M：
- 委派 2 个子代理（子会话 S1、S2；transcript 内三源引用：`agent` details → S1、
  `subagent-settled` entry → S1、`subagent-completion` message → S2）；
- 跑 2 个后台脚本任务（pf-taskrunner：台账 `M.tasks.jsonl` 2 任务 5 行事件 +
  输出目录 `M.tasks/` 内 2 个 `.out`）；
- S1 里也跑过 1 个脚本任务（`S1.tasks.jsonl` + `S1.tasks/`，产物落子会话旁）；
- 邻居会话 N（无引用、无产物，也有台账文件——验证不误收）。

**删除 M 后**：M/S1/S2 三个会话文件 + 全部 4 份产物（2 台账 + 2 输出目录）
一并消失，N 及其台账完好。

## 1. 单元测试（真实文件形状，不 mock）

```bash
cargo test -p pi-link sessions::cascade
```

期望 5 passed / 0 failed，核心两条：

| 测试 | 钉住的不变量 |
|---|---|
| `cascade_targets_cover_two_subsessions_and_two_script_tasks` | 双清单完整（sessions=主+2子、artifacts=4 份产物）、邻居不误收、删除演练后 7 项目标全没、邻居完好 |
| `cascade_targets_without_side_files` | 无子会话/无产物 → `[main]`+空；主文件缺失 → 全空（删除竞态容忍） |

辅助两条：`collect_picks_referenced_child_sessions_only`（三源去重 + 噪声/root 外/
非 jsonl/自引用全滤）、`artifacts_lists_existing_ledger_and_output_dir_only`
（产物只收磁盘存在的，空目录也纳入）。

## 2. 判定测试（stale 不误清台账）

```bash
cargo test -p pi-link stale_session_files_skips_agent_task_ledger
```

`<名>.tasks.jsonl` 后缀尾巴也是 jsonl 且头扫缺省 User——不显式排除会被当超期
用户会话清掉（主会话活跃时任务历史先丢，2026-11-30 实陷）。

## 3. 消费方同源（人工核对）

- `pool::open.rs::delete_session`：`cascade_delete_targets` 先于 `remove_file`；
  子会话/产物 trash **走 gpui 后台池线程**（UI 线程是 STA，trash 的
  `CoInitializeEx(MTA)` 在 UI 线程必 panic → 撞 WndProc nounwind 边界整 app
  abort，2026-11-30 两连崩，见 `docs/buglist.md` 同日条）；`purge_session_state`
  回主线程、仅对 trash 成功的子会话执行。
- `services/session_clean.rs::spawn_session_auto_clean`：同源函数、删主前构建
  清单（防孤儿）、toast 数只计主会话；天然已在后台线程。
- 测试里删除演练用 `fs::remove_*` 模拟 trash 语义；回收站搬运本身归 app
  （pi-link 只保证清单完整），真机复核见 `docs/buglist.md` 2026-11-30 条。

## 4. 全量回归

```bash
cargo test -p pi-link   # 317 passed
cargo test -p app       # 651 passed
```
