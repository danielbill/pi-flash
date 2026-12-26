# pf-runaway-guard — Agent 输出护栏

PF 的 **Agent 输出护栏插件**：在 pi 进程内盯 Agent 的输出流，命中规则即
`ctx.abort()` 掐断、通知人、告知模型重做（同 `pi-antiloop` 模式）。

目前只有第一条规则：**工具参数流失控**（空白复读 / 累计超限）。以后 Agent
输出时的各类错误——乱码、重复调用、越界……——都作为新规则加进
`src/rules.ts` 的 `DEFAULT_RULES`。

## 加一条新护栏（三步）

1. 写规则：实现 `src/rule.ts` 的 `GuardRule`——`check(sample)` 看
   `bytes / tail / delta / toolName`，命中返回 `{ rule, label, detail }`，
   否则 `null`。规则只看客观信号，不猜语义、不针对具体模型。
2. 注册：加进 `src/rules.ts` 的 `DEFAULT_RULES`（宿主按序问，先命中先赢）。
3. 测试：`test/runaway-guard.test.ts` 加规则单测 + 用 `mountFakePi([规则])`
   走一遍钩子流程（abort → 通知 → agent_settled 重试）。

宿主（`src/index.ts`）统一管：按 tool contentIndex 分账的字节/尾窗累计器、
`cut` 防重复 abort、连续失控计数与重试上限、用户 Esc 不干预。

## 规则一：工具参数流失控

模型在写工具参数时退化成"空白复读"（ `\n\n\n…`、`    \n    \n…` ），能跑
几十分钟直到把宿主拖死。

## 事故实录

| 日期 | 模型 | 工具 | 原始参数 | 时长 | 结局 |
| --- | --- | --- | --- | --- | --- |
| 2026-12-21 | zai/glm-5.3-flash | bash | 780 KB（`    \n` ×130,065） | 350 s | 人工停 |
| 2026-12-26 | zai/glm-5.3-flash | edit | 1,028,760 B（984,065 裸换行） | 1,528 s | PF 无响应 |

两次都是小模型在长上下文 + JSON 结构衔接处崩掉：第一个 edit 写完多吐一个
引号，接下来该写键名的位置开始吐空白——空白是 JSON 里唯一"写多少都合法"
的字符，吐一个后上文自我强化，爬不出来。

## 为什么在 pi 扩展层踩刹车

整条链路原本没有一处能停：

- 模型侧输出上限（若设）远高于 1 MB，不触发；
- `pi-antiloop` 只在回合边界判"反复调同一工具"，中途无效；
- PF 看门狗只测"静默"（25 s 无输出），洪流不算静默；且失控流拖慢界面线程时
  PF 自己的巡检也被拖慢。

pi 进程不受界面卡顿影响，`message_update` 钩子里能看到每个 delta，`ctx.abort()`
立即可用。刹车放在这里，界面卡不卡都能踩。

## 判定规则（客观字节量，不猜语义）

| 规则 | 条件 | 处理 |
| --- | --- | --- |
| 软：空白复读 | 累计 ≥ 1 KB **且** 最近 1,024 字符空白占比 ≥ 98% | 掐 + 重试 |
| 硬：超限 | 累计 ≥ 1 MB | 掐 + 重试 |

"空白"：ASCII 空格/制表/回车/换行各算 1；JSON 转义 `\n` `\t` `\r` 两字符算 2
（bash 事故写法）；`\\` 是字面反斜杠不计。窗口只看尾巴——前面正常、尾巴崩掉
一样命中；1 KB 空白 = 一千多个空行，正常参数里不存在（缩进/空行最多几十字符），
正经 Markdown / 代码空白占比远低于 98%，不会误伤。

## 掐断之后

1. `ctx.abort()` + `ctx.ui.notify(..., "error")`；
2. `agent_settled`（`aborted: true`）→ `pi.sendUserMessage(...)` 告知模型：
   > [runaway-guard] 上一个工具调用（edit）的参数输出失控：累计 1.1 KB，
   > 最近一段空白占比 100%，已被自动中止。请重新执行这一步。（第 1/2 次重试）
3. 连续失控 > 2 次 → 只停不重试，通知人；用户手动 Esc 不干预。
4. 模型看不到自己那段垃圾（pi 发请求时整条跳过 aborted 消息），无需清上下文。

干净完成一轮即归零连续计数。

## 为什么不加 penalty / 不改提示词

采样惩罚和"请小步 edit"提示都是把今天的模型缺陷固化进配置，对以后的模型
不公平。刹车只对已经坏掉的输出动手——好模型永远碰不到它。

## 挂载

PF 启动 pi 时 `-e extensions/pf-runaway-guard/src/index.ts`（`crates/pi-link/src/runaway_guard.rs`
定位，两条 spawn 路径自动都挂）。随包分发登记在 `scripts/release.sh` `SHIP_EXTS`。

开发旗标 `runaway_guard` 默认开；回滚 `PI_FLASH_RUNAWAY_GUARD=0`；
`PI_FLASH_RUNAWAY_GUARD_EXT=<path>` 显式指定入口。

## 开发

```bash
cd extensions/pf-runaway-guard && node --test test/*.test.ts   # Node ≥ 22.19，直跑 .ts
```
