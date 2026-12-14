# 048 - 会话共享 node 子进程

> 上位：AGENTS.md 铁律「快是第一卖点」的内存面 + 047 内存削减的续篇。
> 2026-12-03 用户拍板立项。本文是**设计文档**（未落地，分阶段施工）。

## 0. 背景与实测依据

### 0.1 问题：每会话一个 node 子进程，成本 O(N)

PF 现状：每个会话 spawn 一个独立 node 进程跑 pi 引擎（挎斗模型，进程
所有权在 `pi-link/src/client.rs`）。实测（node v24.21，--max-old-space-size
=3072，真实历史会话样本，外部 Get-Process 同一把尺）：

```
单进程成本曲线（tmp/memexp2/multi_session_probe.mjs）：
  裸 node                    53.7MB   ← V8 + node 运行时
  + pi 模块图               128.2MB   ← 22MB dist bundle 展开成堆对象（+75）
  + 会话1（5.7MB/721条）     174.0MB   ← 会话态（+46）
  + 会话2（11.5MB/967条）    210.7MB   ←（+37）
  + 会话3（51MB/1720条）     406.3MB   ← 大投影瞬时峰值；GC 后全开 254.7MB
对照（独立进程，同三会话）：       391~414MB
```

成本模型：`N 会话 = N × (底价 ~128 + 会话态 ~40)`。底价是纯重复——
每个进程都重新加载一模一样的 pi 代码。3 个常驻会话 ≈ 500MB；8 个翻看
会话 ≈ 950MB。047 的失焦短窗退役只压「不活跃」的那部分，**活跃会话
的 O(N) 底价是结构问题，调参救不了**。

### 0.2 方案：会话共享 node 子进程

```
现在（一会话一进程）              改成（会话共享 node 子进程）
┌PF 宿主─────────┐              ┌PF 宿主─────────────┐
│ 会话A ─ node #1 │ ~110MB       │ 会话A ─┐            │
│ 会话B ─ node #2 │ ~110MB       │ 会话B ─┼─ node ×1   │ 底价 128MB
│ 会话C ─ node #3 │ ~110MB       │ 会话C ─┘ + N×40MB  │
└────────────────┘              └────────────────────┘
```

引擎实例（AgentSession）一人一份、软件层互相隔离；共享的只是承载它们的
node 进程：V8 + pi 模块图从付 N 次变付 1 次。预估 3 常驻会话 587 →
~300MB，8 个翻看会话省 ~500MB（含宿主 108MB 口径）。

### 0.3 可行性实验（已做）

单进程内 `createAgentSession` × 3（真实历史会话，不同 cwd）并存无冲突，
事件流各自独立，`dispose` 正常（脚本 `tmp/memexp2/multi_session_probe.mjs`
可复跑）。RPC vs SDK 等价性已证伪差异（047 §附，±5-10MB）——共享进程
在 SDK 形状上成立，收益直接适用于 PF。

## 1. 为什么稳定跑生产不容易（前人踩坑清单）

调研对象：**Zed**（`AgentConnectionStore`，本地 `D:\github\---zed---\zed`
commit 4c902c9，crates/agent_ui/src/agent_connection_store.rs +
crates/agent_servers/src/acp.rs）与 **deepseek-harness ACP 桥**
（`packages/acp/acp/src/index.ts`）。两者都跑单进程多会话多生产负载。

### 1.1 对抄清单（zed 生产级设计）

| 机制 | zed 实现 | PF 落点 |
|---|---|---|
| 进程池 | 按 (项目, agent) 缓存连接，键**不是会话**；每 Project 一个 store | client 1:N：键 = vendor 形状 + 扩展清单指纹 |
| 单飞建连 | `Shared<Task>` 合并并发请求 + `Connecting/Connected/Error` 状态机 | 并发开会话只 spawn 一个 node（ensure_spawned 升级） |
| 会话路由 | `sessions: HashMap<SessionId, _>`；通知按 id 查表分发；**未知 session 只 warn 丢弃** | sessionId 信封 + 解复用（§2.2） |
| 并发去重 | `pending_sessions` 去重并发 load；测试断言并发 load 只发 1 次 RPC | open 链同类去重 |
| 引用计数关闭 | 最后一个 handle 释放才 `close_session`（有测试钉死） | 会话退役 = close 实例；进程级 retire 只在 N=0 时杀进程 |
| 崩溃恢复 | 子进程退出 → **给所有会话广播 LoadError** → 显式重连 → 从存储重放恢复 | 整组断线广播 + tail 秒开/ensure_spawned 重连（现成） |
| 退出排空 | 子进程退出排空上限 250ms | kill 前给排空窗，防尾事件丢 |
| 资源回收 | 空闲线程 LRU 上限，淘汰 = close_session | 047 retire 语义平移（§3.4） |

### 1.2 dsh 桥补充语义（细节防御）

- **closed 标志 + 竞态防御**：连接关闭与 in-flight create/resume 竞争时
  「关掉刚建的会话再报错」，不留悬挂实例（真实 stdio 会 race，两处注释）
- **同 id 冒名拒绝**：路由表校验 agent 归属，防 session_id 冲突串流
- **cwd 失配即弃**：resume 时 cwd 不一致直接 close 该会话，不带病运行
- **建会话两段提交**：激活失败（flush 失败）先清理再抛；失败回滚不半挂
- **取消隔离**：每会话独立 AbortSignal；**通知失败有界**：transport-only
  失败 warn 降级，不炸桥
- **桥无状态**：会话状态走持久化服务，桥死可整体重建

### 1.3 zed 的两个「故意不抄」（PF 要补的）

1. **无自动 respawn**：进程死了暴露错误让用户重连——避免 crash loop。
   PF 补**有界退避重试**（同进程组：立即 1 次 → 2s 后 1 次 → 放弃挂
   错误态，错误态可手动/切回触发重建），比 zed 多一步但不无限。
2. **无超时、无真背压**（unbounded 队列，UI 节流兜底）。PF 桌面单用户
   可接受；底线是**投影分页**（§2.5）防大投影互顶堆峰值。

## 2. 设计

### 2.1 多路复用入口（multiplex.mjs）

pi 官方 CLI `--mode rpc` 一次只绑一个 `--session`——CLI 层限制而非引擎
层限制。PF 自建入口脚本（vendored pi 形状内新资产，`assets/` 现有
token_probe.mjs 同范式）：import SDK（createAgentSession/SessionManager），
读 stdin JSONL，按信封 sessionId 路由；会话实例表 `Map<SessionId, AgentSession>`。

### 2.2 协议：sessionId 信封（pi-link）

现 typed 协议（`pi-link/src/protocol/`）外面包一层信封：

```
→ {"v":1,"sid":"<会话键>","cmd":{...现命令形状...}}
← {"v":1,"sid":"<会话键>","ev":{...现事件形状...}}
控制面（无 sid）：spawn 探活 / 会话新建请求 / 进程级错误广播
```

wire 陷阱与升级复核点沿用 `docs/agents/pi-rpc.md`，新增「信封层」节。
**兼容策略**：入口脚本与 PF 同仓同版发布，不存在版本漂移；vendored pi
升级只复核 SDK API 面（createAgentSession/SessionManager/事件流），复核点
写进 pi-rpc.md。

### 2.3 进程所有权 1:N（client.rs）

- 键：vendor 形状 + 扩展清单指纹（不同扩展集不共车——隔离扩展故障域）
- 引用计数：runtime attach +1 / retire·detach -1；N=0 才杀进程
- spawn 单飞：并发 ensure_spawned 合并（Shared 状态机）
- stdin/stdout 管线：现 JSONL 读写循环不变，多一层 sid 分发
- 观察窗（044-0 只读子会话）不共车：驱动权归父 pi 进程，维持独立形状

### 2.4 崩溃与恢复

- 进程退出 → 广播该组全部会话「连接断开」事件 → 各会话泵进重连态
- 有界退避：立即重试 1 次 → 2s 再 1 次 → 挂错误态（UI 提示，切回/发送
  触发重建）；重连 = 新进程 + 逐会话 tail 秒开 + 未决发送链重投
- **运行中会话崩溃即丢轮次**：与现状（单会话进程崩溃丢轮次）等价，不劣化；
  消息全在磁盘 jsonl，重开不丢账

### 2.5 投影分页（配套）

大会话（51MB jsonl）get_messages 全量投影瞬时峰值 480MB，共车后互顶堆
峰值。翻看场景只看尾部：入口脚本支持「尾部 N 条 / 按需向上翻页」两段式
投影（物理尾窗 2MB 封顶已有，pi-link/src/sessions/read.rs 同口径）。
P3 落地。

### 2.6 CPU 隔离损失（接受 + 实测盯防）

node 单线程：一个会话 CPU 密集工具短暂阻塞同车事件吞吐。pi agent 循环
主要是 IO 等模型响应，工具侧大头（bash/文件读）也是子进程 IO；实测点：
多会话并发流式时各会话首字延迟/吞吐（pif-ui 自动化链路出数字，进本文档）。

## 3. 施工阶段

| 阶段 | 内容 | 验收 |
|---|---|---|
| P1 ✅ | multiplex.mjs 入口 + 信封协议 + pi-link 解析层（typed bridge 扩展） | pi-link 测试：信封编解码/路由/未知 sid 丢弃（✓ 2026-12-03：`protocol::envelope` + `src/multiplex.rs` 管线 + `tests/live_multiplex_probe.rs` 冒烟） |
| P2 ✅ | client 1:N 所有权 + 池键 + 单飞建连 + 会话 close 语义 | pif-ui：3 会话共 1 进程；任务管理器 WS 实测（目标：3 会话 ≤ 320MB 总量） |
| P3 ✅ | 崩溃广播 + 有界重试 + 投影分页 + retire 语义平移 | 杀进程演练：整组恢复 ≤ tail 秒开×N；LRU/retire 单测 |
| P4 ✅ | 全量切换 + 兼容旗标（dev-flags：共享车 on/off，出问题一键回退单进程形状） | 全量测试绿 + 真机 24h 灰度 |

**2026-12-03 口径修正（P4 真落地）**：P4 此前写成「全量切换 ✅」，但 dev-flags 键的
`default_for` **未包含 `multiplex_pool`** → 发版缺省关，用户机器从未走过共车路径（发版实例
`ext-ui.log` 里 `multiplex-pool` 0 次；10 会话 = 10 个 node，1.4GB 峰值截图即缺省路径）。
现改为**缺省开**（`dev_flags::default_for` 增键），回滚 = `PI_FLASH_MULTIPLEX_POOL=0` 或
dev-flags.json 写 `false`。验收用例补 T0（缺省即 1 pid），T2/T10-solo 的 solo 基线改显式 =0
（`test/048-共车内存`）——**参数默认值也是验收对象，测试不得把「功能没上线」判成绿**。

**施工状态（2026-12-03）**：P2／P2b／P2c／P3／P4 代码均落地，`cargo check -p app --all-targets` 绿，
pi-link **335 lib 测试全绿 + 2 个真进程探针绿**（`probe_multiplex_two_sessions_one_process`、
`probe_pool_three_sessions_one_process`，实测 5.4s，3 会话同 pid ＝ 单飞建连铁证；P2c 后探针
加竞态回归步）。**待用户侧验收**：① 真机任务管理器对账（缺省即共车；3 会话应共 1 个 node pid，
目标 ≤ 320MB；回滚 `PI_FLASH_MULTIPLEX_POOL=0`）；② 24h 灰度；
③ 重开后导航/内容区历史完整、footer usage/自动压缩条目恢复。
**P3 投影分页降为 P3.5 可选**（与共车主目标正交；当前 retire 直接 respawn `--session` 复接，
与单进程形状行为等价，分页只影响「整组重启后一次拉起 N 会话」的瞬时开销）。

P1 交付明细（2026-12-03）：`assets/multiplex.mjs`（rpc-mode.js 1:1 参数化镜像 + main.js createRuntime RPC 简化镜像，含代理链/builtInExtensions/scopedModels 同源）、`protocol/envelope.rs`（信封编解码 + 未知 ctrl 保原始 Value）、`src/multiplex.rs`（spawn/信封管线/stderr tail/rpc log/heap env 同 client.rs 口径）、`tests/live_multiplex_probe.rs`（ready→ping→双会话→路由→未知 sid→关实例→优雅退出全链路）。扩展审计结论落 §4。P2 前置：plan_mode.ts 改 factory 闭包 + env/cwd 依赖 per-session 化。

P2+P3+P4 交付明细（2026-12-03）：
- **P2 池本体** `src/multiplex_pool.rs`：池键（vendor 形状+script+扩展清单指纹+**env 白名单指纹**：PF_TASK_ENDPOINT/TOKEN、PF_SESSION_TYPE、PI_FLASH_DIR、PI_FLASH_SUBAGENTS_* 参键；PF_SESSION_KEY/PF_SVC_CONFIG 每会话唯一键排除，仍透传 params.env）分车；单飞建连（Spawning 占位 + Condvar 合并并发）；demux 线程按 sid 定向投递/控制面广播/无主 dropped 计数/Exited 广播清表回 Idle；同 sid 幂等重建（close→demux 见 `session_closed` 回执即按注册代号摘表→建新，上限 2s 强摘；app respawn 复用同 key）；两段提交（注册成功但建会话失败→摘表不留半挂）；N=0 不杀进程。
- **P2b app 接线**：`PiSession` 内部 transport 分派（Solo 进程 / Pooled 池会话），send/id/stderr_tail/Drop 同 API 同形状——app 消费方无感；`client::spawn_pooled(sid, params, envs)` 适配线程 Ev 解包转 Event、控制面吞、Exited→EOF（app 泵/死亡轮终天然兼容）；`AgentSession::spawn_pooled_with`；`runtime/spawn.rs` 装配尾部追加解析器（args→params，零回归：flag off 路径字节级不变）。
- **P3**：崩溃广播（池层 Exited 广播 + app 适配线程 EOF 等价）；有界退避（`Failed{err, failed_at}` 2s 窗内不重试 spawn）；retire 平移（`shutdown_process` → `session_close_pooled`：发 close dispose 会话实例，进程留同车其他会话；再激活走 spawn 分叉 --session 复接，与现状 retire→respawn 等价）。**投影分页降级 P3.5 可选**（与共车主目标正交，随验收实测再定）。
- **P4**：dev-flags `multiplex_pool`（2026-12-03 起缺省**开**——见 §3 口径修正；回滚 `PI_FLASH_MULTIPLEX_POOL=0` / dev-flags.json `false`；env 最高优先）；KNOWN 注册入启动日志 summary。24h 灰度 = 验收动作（用户侧）。

P2b 真机首跑修复（2026-12-03，commit `40134f35`）：重启后共车会话 8 个全挂上同一 pid（17596，node 共 321MB），
但 `agent` / `subagent_*` / `run_async` / `schedule_task` 工具面集体 not found。
根因：subagents / pfctx_manager / taskrunner 三处 `-e` 挂载写在 `client::spawn` 的 argv 装配里，
池化路径绕过了它——共车会话只吃到 tools_recipe 的显式扩展，宿主扩展全丢。
修法：收口 `pi_link::client::host_mount_extensions(subagents, pfctx, taskrunner)` 为两条 spawn 路径
唯一来源（solo 拼 argv、池化拼 `params.extensions`）；顺带补 `-ne` → `params.noExtensions` 映射
（否则池化会话额外装载用户全局扩展与 npm 包，工具面偏离单进程形状）。
**已知遗留**：`params.env` 在 mux 是进程级写入且不回收——`PF_SESSION_KEY`（当前无扩展消费方，无害）、
`PF_SVC_CONFIG`（仅执行域会话挂 shim，读点在 factory 内、建会话串行，当前安全）；
真 per-session env 化留后续（需扩展契约加会话上下文通道，或 mux 建会话前后快照/恢复 env）。

### 3.3.1 分发竞态（P2c，2026-12-03，第二轮真机）

重启后四症状（①导航历史空 ②内容区历史空 ③footer 扩展不挂 ④模型对不上）真因：**mux 分发竞态**。
读者回调是 `void(async …)()` 逐行并发，而 `session_new` 要 `await Controller.create`（加载全部
扩展 + 解析模型 + 开会话文件，数秒），期间 sid 只在 `pendingNew` 不在 `sessions` 表；app open
路径 spawn 一返回就发 `GetMessages`/`GetState`（pool 层 `session_new` 又是 fire-and-forget）——
这些命令全部命中 `sessions.get(sid)=undefined` 拿 `Unknown session` 错回执：
- 消息投影永不落地 → 导航 `build_nav_summary` 遍历的 `self.messages` 只剩尾窗+新消息（①②；
  pi 侧分支本身是全的——实测本会话活跃分支 1680 条目直溯文件头）；
- `get_state` 空转 → footer 状态陈旧/空（③④的显性面）。

修法（纯 mux 侧，不改协议、不改宿主）：
- **生命周期串行链** `lifecycleChain`：session_new / session_close 逐个排队，避免 close 撞在建；
- **建会话暂存队列** `deferredBySid`：目标 sid 在 `pendingNew` 期间的命令暂存，建完（成败都算，
  `finally`）按到达序放行——失败路径命令拿诚实 Unknown session 回执，不再静默悬空；
- 命令执行体抽 `dispatchSessionCommand`（原 handleCommand + 回执 + 背压语义单份化），
  正常路径与暂存放行路径共用；其他会话的并发分毫不动。

回归锚：`live_multiplex_probe` sess-b 步改为 session_new 后**不等 done 立即**发 get_state
（复刻 open 路径时序），断言必须 success。

#### 3.3.2 第三轮真机遗留二症（2026-12-03）

竞态修复后：①④愈（工具面板全对——sys_fold 权威源就是 get_messages，修复前只剩 live
流式 toolsAdded 增量，内置工具只在会话最初的 system 消息里）；②③残留，根因与竞态无关：

- **②内容区更早历史缺失 = leaf-repair 长度竞赛单位错配**。pi get_messages 返回压缩后
  有效视图（实测 n=888，含 410 条独立 toolResult + 1 compactionSummary）；PF 换入判断
  拿这个**原始数**与 `msgs_from_tail(read_leaf_messages())` 的**合并链**比——后者把
  toolResult 合并进前一条不增 len（实测 473）。`473 > 888` 永假 → 修复永不换入。老会话
  能工作纯因工具占比低两口径接近。修法：换入判断改用投影后 `proj_len`（同转换器同口
  径），触发条件（needle 原始计数）不变；`spawn_leaf_repair` 加参，两调用点传
  `messages.len()`。另加 `[leaf-repair]` 三处诊断日志（计数落地/修复落地/触发点）。
  **第四轮（同日）真机复现：单位修对后依旧不换入——真正断在触发环。**
  `load_disk_msg_count` 后台计数回灌时先过 `agent.epoch` 守卫（mismatch 直接
  return，日志在 return 之后，连痕迹都没有）：计数是**文件属性**、要几十 ms，而
  pi 进程 spawn（`epoch += 1`）常在几 ms 内就发生，打开时排的那份计数每次都被
  当「陈旧」丢掉 → `disk_msg_count` 恒 0 → `short` 恒 false、计数晚到补偿也不
  触发 → 内容区永远停在压缩点。实测（本仓 2026-12-03，7.7MB/45 轮会话拷贝、
  隔离实例 pif-ui）：修前打开后 messages.count=635（压缩后投影）、
  `[leaf-repair] get_messages rpc=1246 disk_count=0 short=false` 后无任何
  `disk_count=` 行。修法：该守卫只认**文件身份**（`r.file` 路径未变即认账），
  不认进程 epoch；重绑换文件由 `follow_session_file` 重置计数 + 旧路径守卫兜底。
  修后同会话 messages.count=1190（磁盘全文 45 轮换入）。
- **③footer 完全无条目（usage/自动压缩都没有）——已定位并修复（同日第五轮）**。
  真相：`multiplex.mjs` 的 `uiContext()` 返回**对象字面量**，其中 `setStatus` /
  `notify` / `setWidget` / `setTitle` / `setEditorText` 是**普通方法**——扩展以
  `ui.setStatus(...)` 调用时 `this` = ui 对象而不是 Controller，`emitEv(this.sid, …)`
  取到 `sid=undefined` → JSON 序列化丢掉 `sid` 键 → 宿主 `decode_line` 判 `BadShape`
  **静默丢弃**（只有 rpc_log 有痕迹，ext-ui.log 零行）→ footer 全空。而阻塞件
  （select/confirm/input/editor）走 `createDialogPromise` **箭头函数**（`this` 词法 =
  Controller）所以照常走通——这正是「blocking 对话框完整走通、fire-and-forget 全灭」
  的分型原因，也解释了为何 demux 无主丢弃日志零触发（事件根本没解成信封）。
  修法：`uiContext()` 顶部 `const ctl = this;`，对象内一切会话身份/挂起表走 `ctl`，
  并改为 `const ui = {...}; return ui;`（`pasteToEditor` 走 `ui`）。
  定位用的临时探针（保留轻量版）：mux 发 `ctrl=diag`（`ext-loader` 装载数/errors、
  `ui-call` 前 3 次 ui.* 调用、`bind-ext-error`）→ demux 按信封 `sid` 定向投递 →
  适配线程落 `ext-ui.log` 的 `pool-diag:` 行；加 `pool-ev: ui method=` 一行确认投递。
  真机复现口径：**同构建同数据目录同会话，只切 `PI_FLASH_MULTIPLEX_POOL=0/1`**——
  `=0` 底部有 `MCP: … | openrouter $… used`，`=1` 空白；修后 `=1` 同两行恢复，
  日志出现 `pool-ev: ui method=SetStatus { status_key: "mcp" … }`。
- **附：模型显示定案**。get_state 两次实测 glm-5.3-flash/zai + thinking=max = 文件真相
  （用户 04:34 点选的 GLM picker 是最后一次 model_change）——pi 恢复正确，症状②之模型
  面已愈，无需改码。

## 3.4 retire 语义平移（047 联动）

retire.rs 判定逻辑不变（硬闸 + 双窗），动作变化：
- 会话退役 = close 实例（进程留给同车其他会话）
- 进程退役 = 该车 N=0（全部会话已退/超窗）时整进程杀
- `agent_running` / `has_live_service` 硬闸按会话粒度照旧；
  task 窗 30s 对任务会话的 close 粒度不变

## 4. 风险与开放问题

| 风险 | 缓解 |
|---|---|
| vendored pi 升级耦合 SDK 内部 API 面 | 复核点清单进 pi-rpc.md；入口脚本薄（只 import + 路由，不含逻辑） |
| 一崩全崩 | 崩溃广播 + 有界重试 + tail 重放（§2.4）；dev-flags 一键回退单进程 |
| CPU 互阻塞 | §2.6 实测盯防；必要时按 (项目, agent) 分车天然限域 |
| 会话扩展集不同 | 池键含扩展清单指纹，不同集不共车（扩展故障域隔离） |
| MCP/扩展单例假设 | ~~P1 前审计~~ **已完成（2026-12-03 sub-2）**：可共车不串数据；2 处必改 **已於 P2 前置手术落地（2026-12-03）**：① plan_mode.ts 4 个模块级状态 + broadcast/persist/syncToolExposure/settle 下沉 factory 闭包（唯一真串源已清）；② schedule_task.ts 默认 project 改 `ctx.cwd`（原 process.cwd()）；session_type.ts 的 `PF_SESSION_TYPE` env 依赖由池键 env 指纹分车规避（task 会话独立车，per-session env 化留后续优化）；pf-subagents defaultProfilePaths 三处 process.cwd() **核实无害**——cwd 只参与 projectDir，三处全取 globalDir（env 注入的绝对路径，与 cwd 无关）。可接受共享：codemode 2 槽配额、adapter OAuth 回调单例口 + ui-server 8377-8396 仅 20 槽、rpiv inline 槽降级。另：pi-mcp-adapter 每会话各起一套 MCP 子进程（SDK 行为），收益打折已计入验收预期 |
| 大投影峰值 | 投影分页（§2.5） |
| stderr/日志混流 | 信封 sid 前缀 + 现有 PI_FLASH_RPC_LOG 线缆日志按 sid 分段 |
| per-session env 是进程级 | 池键加 env 集合指纹（不同 env 不共车）；P1 已在 session_new params 支持注入 |

## 5. 预期收益（验收数字）

| 场景 | 现状 | 目标 |
|---|---|---|
| 3 常驻会话总内存 | ~500MB（侧车部分） | ~250MB |
| 8 个翻看会话（已退役场景不变） | — | retire 语义不变，共车后翻看期峰值减半 |
| spawn 次数 | 每会话 1 次 | 每车 1 次（同项目同扩展集） |
