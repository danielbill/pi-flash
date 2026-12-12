# bash 优化基线（常驻项）

> 状态：**常驻**——不是一次性用例，是「bash 优化」提案的准入测量。
> 来源：bd `pi-flash-uy0p`「bash加速优化」实测后关闭（2026-12-12）；辩论用的
> 脚本当时落在系统临时目录，用户令入库为常驻项。
> 判据（用户 2026-12-12 定规）：**预估提升不到 5% 性能，不优化。**
> 「提升」的口径 = 占总耗时（LLM + bash）的**净**节省比例：先减掉提案自身
> 引入的新开销（脚本生成、补取往返），再比 5%。

## 1. 怎么用

提任何 bash 相关优化（零 spawn / 常驻执行器 / 批量执行 / 输出蒸馏 / 进程树
回收 / 就绪通知…）之前，先跑一遍拿数：

```bash
bash "test/性能测试/run.sh"                              # 全量：五个画像 + 冷启动基准（约 3 分钟）
bash "test/性能测试/run.sh" --since=2026-12              # 只看某日期之后的会话
node "test/性能测试/profile-bash.mjs" --sessions=<dir>   # 单跑某个 / 指定会话根
```

- 全程只读：不写会话、不改配置，只输出聚合数字（不输出命令与结果正文）。
- 会话根默认 `~/.pi/agent/sessions`，尊重 `PI_CODING_AGENT_DIR` /
  `PI_CODING_AGENT_SESSION_DIR`。
- 需要 Node ≥ 24：bench-spawn 直接加载 pf-taskrunner 的 `shell.ts`，取生产同款 shell。
- 回归点：改了 bash 热路径（`bash.ts` 的 spawn 形状、pf-taskrunner 输出链）后
  重跑，看 profile-bash 的「带 bash 的 LLM 轮耗时」和 bench-spawn 的 F 段有没有变差。

## 2. 脚本与口径

| 脚本 | 回答什么 |
|---|---|
| `profile-bash.mjs` | bash 在真实会话里是什么样：调用占比、耗时分布、输出大小、命令分级、每轮几条 |
| `batch-bound.mjs` | 批量执行能省多少往返：连续只读串、削减上限、可合并对、时间账 |
| `codemode-adoption.mjs` | codemode 实际被用了多少：采用率（总 / 按模型 / 按月）、批量度、出错率 |
| `output-tokens.mjs` | 输出字节花在哪；bash 结果乱码率及来源 |
| `polling.mjs` | 模型自己写轮询占多少时间 |
| `bench-spawn.mjs` | 每条命令的固定开销：冷启动地板、绕过 shell、进程内地板、孤儿句柄、两路径同速性 |
| `lib.mjs` | 公共件：会话根 / 遍历 / 投影 / 命令分类——分类规则只此一份，各脚本才能对账 |

口径要点：

- 样本 = 本机全部历史会话（含子代理会话；分叉的公共前缀重复计入，看量级不追去重）。
- 「轮」= 一条含工具调用的 assistant 消息；耗时取记录自带的 `durationMs`。
- codemode 脚本里的嵌套调用在 transcript 里不可见：不计入 bash 调用；脚本的
  批量度按源码静态数，是下限。
- 命令分级（L0~L3）、只读判定、真依赖都是静态启发式，只用量级。

## 3. 基线（2026-12-12，280 份会话 / 8,324 次 bash）

### 3.1 用量

| 项 | 值 |
|---|---|
| bash 占全部直调工具调用 | 57.5%（8,324 / 14,486） |
| 单条 bash 耗时 | 中位 251 ms，p75 504 ms，p90 4.3 s，p99 25 s |
| 带 bash 的 LLM 轮耗时 | 中位 4.4 s，p75 8.5 s，p90 18 s |
| bash 占 LLM+bash 总耗时 | 12.8%（19,270 s / 150,804 s） |
| 每轮只发 1 条 bash | 94.5% |
| 输出大小 | 中位 0.6 KB，p90 3.5 KB；>16 KB 仅 0.9%（占输出字节 17.1%） |
| 命令分级 | L0 17.0% / L1 2.6% / L2 51.2% / L3 29.2% |
| codemode 采用率 | 1.5%；glm-5.3-flash 0.3%，glm-5.4 0.2%；出错率 4.9% |
| 工具输出字节 | bash 29.6%，web_search 29.0%（511 次，中位 22 KB），read 18.6% |
| bash 结果乱码 | 0.84%，来源 powershell / grep / python / tasklist / taskkill / reg |
| 轮询类调用 | 112 次，占总耗时 0.8% |

### 3.2 冷启动（bench-spawn）

| 项 | 基线值 | 同日波动 |
|---|---|---|
| 现状地板 `bash -c true` | 88 ms | 79~95 ms |
| 三段管道 `echo \| grep \| wc` | 200 ms | 178~209 ms |
| 绕过 shell 直接起 git / rg | 31 / 21 ms | 29~35 / 18~23 ms |
| PowerShell `-NoProfile` | 341 ms | 294~373 ms |
| 进程内读目录 / stat | 50 / 17 µs | 49~83 / 8~21 µs |
| 孤儿句柄：exit vs 管道 EOF | 132 ms vs 3.15 s | — |
| 接管路径 vs 内置路径 | 89 vs 91 ms | 同速 |

### 3.3 batch 时间账

| 脚本轮耗时假设 | 自愿采用 | 强制 only |
|---|---|---|
| 乐观（只比直调多 1 s） | 7.1% | −0.8% |
| 实测 codemode 轮中位 | 5.8% | −13.7% |
| 实测 codemode 轮均值 | 4.5% | +0.2% |

上限参照：连续只读串占调用 35.9%；假设串内互不依赖，每批 2 / 3 / 4 条削减
往返 10.9% / 14.0% / 15.4%；扣掉字面依赖后不重叠可合并对 1,127 对（8.9% 的轮）。

## 4. 判读——提案来了看哪里

| 提案 | 看哪里 | 上限怎么估 | 基线结论 |
|---|---|---|---|
| 零 spawn / 常驻执行器 | bench-spawn A/B/D；profile-bash 分级 | 可走快路径的调用数（L0+L1+L2）× 每条省的 spawn ÷ 总耗时 | 约 0.5%，不做 |
| 批量执行（再造 batch 工具） | batch-bound；codemode-adoption | 时间账「自愿采用」的净省 | 4.5%~7.1%，强制 only 可能为负，不做 |
| bash 输出蒸馏 | profile-bash 输出分布 | 超 16 KB 的调用占比 | 0.9%，不做 |
| 输出预算 | output-tokens | 各工具输出字节占比 | web_search 29.0%：属 pi-web-access 的 `maxInlineContentChars`（默认 30000），是配置项 |
| Job Object 进程树回收 | bench-spawn E | 非性能项（稳健性） | 检查时孤儿进程 0，暂不需要 |
| 就绪通知（wait_for） | polling | 轮询耗时占比 | 0.8%，不做 |
| 非 UTF-8（GBK）回退 | output-tokens 乱码段 | 乱码率 | 历史基线 0.84%；**已修**（2026-12-12，pf-taskrunner `decode.ts` 落盘前按行转 UTF-8）——旧会话仍计入，修后看新会话（`--since`） |

## 5. 已知局限

- bench-spawn 是墙钟微基准：绝对值随机器负载波动（见 3.2「同日波动」一列）。
  看同一次运行内的比值（绕过 shell 约为经 shell 的 1/4、进程内不到千分之一），
  不要跨运行比绝对值。
- 真依赖代理只认字面 token：判「可合并」偏乐观，语义依赖认不出。
- 乱码只认 U+FFFD：被直接剥掉的非法字节、恰好拼成合法 UTF-8 的不会计入。
- 孤儿进程是即时快照，bench 不含，要查得另跑进程列表。
