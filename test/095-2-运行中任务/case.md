# 095-2 验收用例（子代理行与 bash 任务同频：变化点 + 清场 + 开机对账）

> 状态：**已实现**（2026-12-13，bd `pi-flash-lzj8`）；设计依据：
> `docs/模块设计/095-事件总线和异步任务/095-2-运行中任务信息上下文管理.md` 决策 #16/#17/#18。
> 用户报：agent 任务完成、子代理列表已清，但系统消息面板还挂着最后一个子代理任务
> （`pf-running-tasks` 快照），该任务早已完成；并令「以后台任务注入为准，查子代理
> 列表注入是否同频」。

## 1. 现象与根因

真机（会话 `01a26cb2`，2026-12-13）转录实录：

```
08:00:29~31  台账 started  sub-3 / sub-1 / sub-2     ← 派发时零推送
08:02:55     subagent-completion sub-3 → 唤醒新一轮
08:02:55     pf-running-tasks  [sub-1, sub-2]        ← 轮首 before_agent_start 才注入
08:02:59     subagent-completion sub-1 → 唤醒新一轮
08:02:59     pf-running-tasks  [sub-2]               ← 面板滞留的那条
08:09:24     subagent-completion sub-2 → 唤醒新一轮
             （空集合 → before_agent_start 直接 return，没有清除信号）
```

1. 清除信号（content 空壳）只挂在 pf-taskrunner 自己的 TaskRunner
   `onStarted/onSettled`（bash 任务）上；子代理起止在 pf-subagents，两扩展内存
   不共享、唯一共享的是台账文件——pf-taskrunner 只在轮首读它。
2. 轮首兜底遇空集合直接静默，不知道转录尾部还挂着一条非空快照。

## 2. 自动化

单测（`node --test test/*.test.ts`，两个扩展目录各跑一次）：

- `extensions/pf-taskrunner/test/index.test.ts`（+4）：子代理行变化点（派发即推 /
  结算递减 / N→0 空壳）、轮首兜底、开机对账（滞留撤下 / 无快照 / 已清 / 在册==实况）、
  关停后总线静默。用的是 pf-subagents 的真 `SubagentLedger` + 替身总线。
- `extensions/pf-taskrunner/test/running-section.test.ts`（改 1 + 新 1）：
  before_agent_start 清空后发空壳（原断言「清空静默」即本 bug）；`lastSnapshotInBranch`。
- `extensions/pf-subagents/test/ledger.test.ts`（+3）：onChange 真落行才回调；
  入口接线 emit 的频道与载荷；回调抛错不反噬记账（派发照常成功）。

真实 pi SDK 集成探针（单测的 pi 是替身，这里验真实形状；不占界面、不调模型、
不碰真实 agent 目录）：

```bash
node test/095-2-运行中任务/probe-running-tasks.mjs     # 12 项，退出码 0 = 全过
```

覆盖：开机对账撤下滞留快照 / 空壳经 `message_start` 广播 / 总线派发推快照 /
N→0 空壳 / 幂等门重复结算零消息 / `getBranch()` 尾部在册 / 落盘一致 /
context 钩子 keep-latest / 轮首兜底空壳走真实轮启动管线 / 撤下后静默。

## 3. 人工验收（UI）

- **A 新会话端到端**：让 agent 派 2 个后台子代理。系统消息面板（系统提示词 →
  「系统消息」tab）出现 `pf-running-tasks`，列出两个；第一个结束后快照只剩第二个；
  第二个结束后**条目消失**。子代理列表（fn bar / 子代理面板）同步清空。
- **B 存量会话自愈**：重开一个此前滞留的会话（如 `01a26cb2`）——不发消息，
  面板里的 `pf-running-tasks` 滞留条目打开即撤下。
- **C bash 后台任务回归**：转后台一条长命令 → 面板出现快照 → 结束后条目消失
  （行为与修复前一致）。
- **D 模型侧不变**：清空后模型不收到空壳（context 钩子滤除）；上下文里
  `pf-running-tasks` 恒只有最后一条非空快照 + 终态通知。
