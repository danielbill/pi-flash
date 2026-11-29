# 095-1-T0 扩展能力边界 spike（可复跑）

> bead `pi-flash-ilf7` ｜ 2026-11-29 ｜ 结论表：`docs/agents/pi-rpc.md`「扩展能力边界」

## 六项结论（速览）

| # | 能力 | 结论 | 复跑方式 |
|---|---|---|---|
| 1 | 工具立即返回、事后再唤醒 | ✔ | 读 `extensions/pf-subagents/src/index.ts:842-844`（生产实跑） |
| 2 | `child_process` 可用 | ✔ | 探针日志 `load: spawn=function` |
| 3 | 会话路径 / cwd | ✔ | 探针日志 `session_start … sessionFile=…` |
| 4 | 退出收尾钩子 | ✔（崩溃除外） | 探针日志 `session_shutdown reason=quit` |
| 5 | tool result 进 transcript | ✔ | 任一会话 jsonl 里 `{"role":"toolResult",…}` |
| 6 | 加载 / 分发 | ✔ | `pi --help` 的 `-e/--extension` |

**无一不成立 → 095-1 设计稿的降级路径（退出档位靠 PF 超时 kill）暂不启用**，留作崩溃兜底。

## 复跑（Windows Git Bash，仓根执行）

```bash
rm -f tmp/probe-ext.log
timeout --signal=TERM 12 node vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/cli.js \
  --mode rpc -e "$(pwd)/test/095-1-异步任务/probe-ext.ts" > /dev/null 2>&1
cat tmp/probe-ext.log
```

> **必须传绝对路径**：`-e` 用「相对路径 + 中文目录」时 pi 静默不加载该扩展（2026-11-29 实测，
> 无报错、无日志，像没传 `-e`）；绝对路径正常。PF 自己挂扩展时用的是绝对路径（`client.rs:186`），
> 所以线上不受影响——但手工复跑别踩。

预期三行（路径/时间随机器变）：

```
load: spawn=function
session_start reason=startup sessionFile=C:\Users\<user>\.pi\agent\sessions\--D--…--\…jsonl sessionDir=… cwd=D:\ai_workspace\pi-flash sessionId=…
session_shutdown reason=quit
```

不给 `timeout` 就以 Ctrl+C 结束，同样会落 `session_shutdown reason=quit`。

## 两个必须记住的自限

1. **子进程是 pi 的子进程**：父进程被 SIGKILL 时不会随之收尾（Windows 无进程组级联）。
   → `detached: true` + pid 台账 + PF 侧探活，三件缺一不可。
2. **崩溃没有钩子**：SIGKILL / 断电 / OOM 不发 `session_shutdown`，台账 `running` 只能靠
   reload 时 pid 探活判 `lost`。别把「退出必收尾」当不变量。

## 判据（这条 spike 何时该重跑）

pi 升级跨 minor（`vendor/pi/package.json` 的 version）后重跑一次：第 2、3、4 项全靠
`node` 宿主与 `sessionManager` 表面，升级可能改名。第 1、6 项在 pi-link 符合性测试里已有覆盖。
