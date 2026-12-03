# 048 会话共享 node 子进程 — app 层验收用例

设计文档：`docs/模块设计/048-会话共享node子进程.md`。
SDK 层（信封/单飞/竞态）由 pi-link `tests/live_multiplex_probe.rs` 覆盖；本目录补 **app 层与量化对账**。

> **2026-12-03 口径修正**：`multiplex_pool` 此前**默认关**，于是文档写着「P4 全量切换 ✅」、
> 用户机器上却从没生效——10 会话 10 个 node（各 ~83MB）的 O(N) 底价照旧，1400MB 峰值截图
> 就是缺省路径跑出来的。现默认**开**（回滚 `PI_FLASH_MULTIPLEX_POOL=0`），并新增 T0 把
> 「缺省即共车」变成断言——参数默认值也是验收对象，测试不能把「功能没上线」判成绿。

## 台架构成

| 文件 | 作用 |
|---|---|
| `fixture.mjs` | 生成夹具会话（5 具名 + s01..s10 十会话组 + 1 个真实拷贝），落 `tmp/mem-048/fixture/sessions` |
| `run.sh` | 用例执行器：隔离 `PI_FLASH_DIR`、pif-ui 数据面断言、PowerShell 内存采样 |

合成夹具（跨 2 个 cwd，验证 cwd 不在池键）：`a-small` 120 条、`a-mid` 320 条、`b-small` 120 条、
`tiny` 16 条，另 `s01..s10` 各 120 条（T10 十会话规模用，奇偶交替 cwd）；`real` = 真实库最新
>1MB 会话拷贝（头行 cwd 改写，正文含 usage/压缩历史原样保留）。模型引用统一
**zai / glm-5.3-flash / thinking=low**；装载零模型请求（`PI_CODING_AGENT_SESSION_DIR` 指夹具根）。
池化路径必须真 vendored pi（`compute_key` 用 `vendor_dir()`），台架用 dev 实例内置 pi 满足。

## 用例

### T0 缺省即共车（P4 落地的可观测锚）
不设任何 env、干净 `PI_FLASH_DIR`：开 a-small / a-mid / b-small →
`pooled spawn ok` ≥1、distinct pid = **1**、`=== spawn`（solo 标记）= 0、node 子进程 = 1。
旗标默认值回归 = 这条用例红。

### T13 pool=1：共车铁证 + 历史完整 + 重启复原（验收①②③）
1. 依次 open 三个夹具会话（跨 2 cwd）；
2. 共车铁证：`pooled spawn ok` ≥3、distinct pid = 1、solo spawn 0、node 子进程 1、`runtimes` ≥3；
3. 切换往返：a-mid → a-small → b-small，各 `active_msgs` 与装载值相等（P2c 延迟队列回归）；
4. footer/导航：open real → `ext_status` ≥1 条，日志有 `pool-ev: ui method=`（3.3.2 this 绑定锚）；
5. 重启复原：quit → 重启 → 重开全组，计数逐位复原、pid 仍单一、footer 条目数不变。

### T2 solo 回滚对照（`PI_FLASH_MULTIPLEX_POOL=0`）
1. 同序 open 同三会话：`=== spawn` ≥3、`[multiplex-pool]` 行 0、node 子进程 3、3 个 distinct pid；
2. 投影确定性：各会话 `active_msgs` 与 T13 共车基线逐会话相等（同构建同夹具）；
3. real 会话 footer 两模式逐条相等（归一化相对时间/配额百分比后 diff）；
4. 内存采样 = solo 数字源。

### T4 崩溃演练（P3 广播 + 池清表回 Idle）
共车开满三会话后 `taskkill /F` 杀唯一 node：
1. 三会话逐一 switch → `has_process = false`（泵死亡轮整组广播）；
2. open tiny → 新 pid ≠ 旧 pid、全程 distinct pid = 2（清表回 Idle → 干净重建）；
3. 切回死会话仍 `has_process=false`（不自愈，重连 = 用户动作，与 solo 等价）。

### T10 十会话规模量化（用户真实场景口径）
同一 10 个夹具会话，两侧各开一遍：缺省（共车）vs `=0`（独立）。
断言：共车侧 1 node / 1 pid / solo spawn 0；solo 侧 10 node / 10 pid / mux spawn 0。
输出 `[t10] node 侧：solo X MB - pool Y MB = 省 Z MB ≈ 9 份 V8 底座`。

### T5 retire 平移（SLOW=1，~4min）
共车开 a-small + a-mid → 活跃切到 a-small，等 a-mid 失焦退役（60s 窗 + 30s tick）：
1. `loaded=false` 但 node 进程仍在、pid 不变（N=1 留车）；
2. 重开 a-mid → 同进程复接（分叉 + `--session` 重放，零新进程）；
3. a-small 也失焦 → N=0 → node 进程消失（整进程杀）。

> **T5 是真 bug 的现场**（2026-12-03）：首轮实测 a-mid 240s 不退役。三打点
> （`PI_FLASH_RETIRE_DEBUG=1`）钉死根因：usage/配额类扩展每 ~60s 给**所有**会话推一批
> `setStatus`，`runtime/pump.rs` 对任何事件批无条件 `rt.touch()` → 停放会话 idle 被反复
> 重置（实测 22.5→52.5→22.8→52.8… 永远过不了 60s 窗）→ **047 空闲退役在长跑实例里
> 全程失效**，任何存活 >60s 的会话永不退役（用户「切走 10 个会话仍然 1.4GB」的第二个
> 结构性原因，与共车无关）。修法：泵只在「非状态类」批次 touch
> （`session::retire::batch_counts_as_activity`），回归锚
> `crates/app/src/session/runtime/retire_touch_tests.rs`。

## 判定口径

- **结构优先**：pid 数（共车 =1、solo =10）、进程数、日志标记——wire 日志两条路径都打
  `=== spawn`，按 `multiplex` 标记区分；boot 有 `draft-0` 占位 runtime，装载断言用
  `sessions[].loaded` / `active_msgs` 计数，不用 `runtimes` 键长。
- **默认值也是断言**：T0 钉「缺省 = 共车」。功能默认关就是没上线，不能判绿。
- **装载收敛**：open 后 `active_msgs` 先尾窗回灌（~8 条）→ 全量投影换入终值（~2-10s 视体量）；
  合成会话终值是定常（a-small/a-mid/b-small/tiny/s01..s09 = 120/320/120/16/120）。
- **池键 = `sessions[].path` 原样**（`/` 与 `\` 混合分隔符），禁止转写；`session.switch`
  只接受池内已有 key。
- **footer 条目有时限**：两模式必须在 open 后 +1s 同协议抓取才能逐条 diff。
- **内存采样**：`MEM label=... app_ws_mb=... node_ws_mb=... node_n=...`，×5 取中位
  （WorkingSet64，按 ParentProcessId 圈定 node 子进程），同夹具同序 A/B 对账。
- **误差预期**：共车省的是每会话 V8 底座 + pi 模块图（debug ~140MB/会话，release ~83MB/会话）；
  **不省** per-session 上下文堆（查新闻吞网页正文/工具结果，40~70MB/会话）与每会话
  `pi-mcp-adapter` 自起的 MCP 子进程。量化结论只对 node 侧成立，别把宿主+MCP 算进收益。

## 运行

```bash
bash test/048-共车内存/run.sh           # T0 T13 T2 T4 T10（~10min）
SLOW=1 bash test/048-共车内存/run.sh    # + T5 retire（~4min 额外）
```

## 实测

### 第 5 轮（debug 构建，3 会话夹具）

```
PASS=3 FAIL=0   T13 / T2 / T4 全绿        ← 当轮 T2 还是「缺省关」，等于把没上线判成绿
```

### 共车铁证（T13, pool=1）

| 断言 | 实测 |
|---|---|
| pooled spawn ok | 3 条（3 会话全走池） |
| distinct pid | **1**（a-small/a-mid/b-small 跨 2 cwd 共一进程） |
| mux spawn 行 | 1，solo spawn 行 0 |
| node 子进程 | 1；runtimes 键 4（3 会话 + draft-0 占位） |
| 切换往返 | a=120 m=320 b=120 与装载值逐位相等 |
| real 装载 | 711 条投影，footer 2 条（mcp+usage），pool-ev 16 行 |
| 重启复原 | 计数 120/320/120 逐位复原，pid 仍单一，footer 2 条不变 |

### solo 对照（T2, 回滚旗标 =0）

| 断言 | 实测 |
|---|---|
| spawn 结构 | `=== spawn` 3 条（非 multiplex）、multiplex 行 0、`[multiplex-pool]` 行 0 |
| 进程拓扑 | 3 node / 3 pid（每会话独立 V8） |
| 投影确定性 | 120/320/120 与共车实例逐位相等 |
| footer 一致性 | 两模式条目集合相等（归一化相对时间/滑窗配额后逐字节 diff） |

### 崩溃演练（T4）

| 断言 | 实测 |
|---|---|
| 整组广播断线 | 三会话 has_process=false ✓ |
| 池清表回 Idle | 新 pid ≠ 旧 pid，全程 distinct=2 ✓ |
| 干净重建 | tiny 装载 16 条无残留；死会话不自愈 ✓ |

### 内存效果（debug 构建，3 会话，×5 取中位，WorkingSet64）

| 侧 | app 宿主 | node 子进程合计 | 进程数 |
|---|---|---|---|
| pool（3 会话共车） | 207.8 MB | **264.7 MB** | 1 |
| solo（3 会话独立） | 163.6 MB | **422.7 MB** | 3 |

3 会话下 node 侧省 158MB（-37%），宿主 +44MB，净省 ≈114MB；差距随会话数线性拉大
（每会话底座 ~140MB debug / ~83MB release）。

### 待补（不要用旧数字外推）

- **T10 十会话数字**：用例已进 run.sh（缺省共车 vs =0），本轮尚未跑；跑完把
  `[t10] node 侧：…` 行原样贴这里。
- **T5 重跑**：修了「状态推送重置空闲窗」后按 `SLOW=1` 重跑，期望 a-mid ~90s 内退役。
- **release 口径**：以上均为 debug 构建；release 每 node 底座更小（用户机上 ~76-99MB/会话），
  但**方向与 pid 数断言不变**。用户 10 会话压测的绝对值以 release 实例实测为准。

### 已知边界（不在本用例范围）

- 每会话 `pi-mcp-adapter` 自起 MCP 子进程：共车不合并，MCP 面仍是 O(N)。
- per-session 上下文堆：共车不省，靠 048-P3.5 投影分页 / pi 侧工具结果裁剪。
- 堆上限是**每车一份**（047 的 `PI_FLASH_NODE_HEAP_MB`，缺省 3072）：10 会话共车后堆
  上限共享，OOM 会带走整车，调参需与 P3.5 一起看。
