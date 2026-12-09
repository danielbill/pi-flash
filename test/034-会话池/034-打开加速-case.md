# 034 会话打开加速验收用例：启动深度预热 + 打开期加载态 ≤3s（pi-flash）

> 2026-12-10；用户报障「进入会话后要等好几秒 footerbar / 导航面板 / 模型思考
> 强度才加载完，一开始秒进都是假象」+「新会话页思考档位全量，而默认模型却加载
> 出来了，不合理」。
> 用户令：①app 启动时预载「用户选用模型清单」；②启动最多给 1s 延迟做这些准备；
> ③会话打开直接给加载动画，但加载时长不得超过 3s。
>
> **二轮（同日，用户复验「打开还是一样」）**：一轮两处归因错——菜单全档的真因是
> **缓存旧条目遮蔽磁盘真值**（不是缓存丢字段）；打开慢的真因是**进程内首次扩展
> 装载**（不是 node 冷启动）。两处均已改，本文档为准。

## 根因（四件独立的事叠在一起）

| 现象 | 根因 | 落点 |
|---|---|---|
| 草稿期思考菜单全档（**二轮修正**） | `load_globals` 是「缓存在前 + `dedupe` 保留首次」：catalog-cache 里存量 4 键旧条目（无 reasoning/thinkingLevelMap）把 models-store.json 同键真值**永久遮蔽**。一轮只修缓存 round-trip，旧条目不会自己变新 | `startup/globals.rs` `union_catalog` |
| 草稿 pill 默认模型跌到「序第一」 | `mc_creds` 只在设置页装载，启动后为空 → `new_session_default` 链②恒失败 | `settings/models/catalog.rs` `reload_model_defaults` |
| 打开后几秒跳变（**二轮修正**） | tail 预渲染让消息「秒上屏」，但模型名/思考档/容量环/footer 全要等 pi 建完会话；贵的是**进程内首次 `DefaultResourceLoader.reload`**（实测 2.46~2.83s，一次性；同清单第二次 0.08s）。node 起来 45s 后首个 session_new 仍 3.3s | `multiplex.mjs` `handlePrewarm` + `multiplex_pool.rs` `prewarm_deep_wait` |
| 进程已答到真值菜单仍全档 | `catalog_model` 只查 `pool.globals.models`，不查 `models_by_cwd` | `session/menu_rows.rs` |

### 分段实测（2026-12-10，vendored node，真实 11 路径扩展，两个全新进程）

| 阶段 | 进程内首次 | 稳态 |
|---|---|---|
| mux 同款静态装载（进程启动期已付） | 1.4~1.7s | — |
| `ModelRuntime.create` | 0.33~0.36s | 0.03~0.10s |
| **`DefaultResourceLoader.reload`** | **2.46~2.83s** | **0.08~0.10s** |
| `createAgentSessionServices` 整体 | — | 0.16~0.19s |
| `SessionManager.open`（53MB / 1849 条） | 0.19s | 0.21s |

日志历史样本（`pooled spawn ok → ext-loader`，近 22 次）：热池 +0.20~0.86s；
冷池首个会话 +3.3~9.0s；全量 last60 中位 0.86s / p90 5.53s / n=288。

## 阶段 1：启动期（≤1s 预算，全部后台线程）

### 1a 缓存完整 serde round-trip
`cache_load_from` = `serde_json::from_value::<ModelInfo>` 过滤空 id/provider；
`cache_save_to` = `serde_json::to_value(m)`。旧版四键条目照常读入（缺键=None）。

**单测**（`startup/globals.rs` tests）：
- `cache_roundtrip_keeps_thinking_metadata`：reasoning/maxTokens/input/cost/thinkingLevelMap
  全保真；`supported_thinking_levels` == `[off,low,medium,high,max]`（minimal 隐藏、
  xhigh 需显式映射）。
- `cache_load_accepts_legacy_four_key_entries`：旧条目不破。

### 1a′ `union_catalog`：同键碰撞磁盘胜（二轮）
`load_globals` 改 `union_catalog(cache.models, disk_models())`：序保持缓存序，碰撞
**就地换成磁盘条目**，磁盘独有追加，缓存独有保留（2026-11-01 回归的集合不变）。

**单测** `union_catalog_lets_disk_win_on_key_collision`：缓存旧 4 键 `zai/glm-5.3-flash`
+ 磁盘同键带真值 → 结果序 `[zai/glm-5.3-flash, inline-x/only-in-cache, disk-only/d1]`，
`supported_thinking_levels == [low, high, max]`。

### 1b `reload_model_defaults` 装 `mc_creds`
`self.cfg.mc_creds = pi_link::auth_json::kinds().unwrap_or_default()`。

**断言（真机）**：auth.json 有该商凭据 + pi settings.json 有默认模型 + PF 无星标 →
启动后首个草稿 pill 直接显示 pi 默认模型（此前跌到显示名序第一）。

### 1c 深度预热（dev-flag `pool_prewarm`，默认开）
揭幕后 `std::thread::spawn(prewarm_pool(cwd))`：按「当前 cwd 的新草稿」走 `spawn()`
**同一段装配**（池键不会漂移），出口换成 `PoolHandle::prewarm_deep_wait`：
1. `ensure_ready` 单飞拉起进程；
2. 投 `EnvelopeOut::Prewarm { cwd, extensions, noExtensions }`；
3. mux `handlePrewarm`：`ModelRuntime.create` 一次 + 同清单 `DefaultResourceLoader.reload`
   一次——**不建会话**（不跑 session_start、不连 MCP、不读会话文件），产物即弃；
4. 等 `prewarm_done`（轮询，≤30s）。

**单测**：`out_prewarm_shape_and_in_prewarm_done_decode`（信封两端形状）、
`prewarm_ack_is_delivered_once_and_later_prewarm_supersedes`（回执通道：投递一次、
后到覆盖前者、错误原样传回）、`script_carries_envelope_entrypoints` 加
`handlePrewarm` / `prewarm_done` / `noExtensions: params.noExtensions` 锚。

**断言（真机）**：
1. 启动日志 `[perf] pool prewarm deep ok pid=N exts=K mux_ms=M total=…`；首个真实
   会话的 `pooled spawn ok pid=` 与之**同 pid**（池键一致铁证）。
2. 预热完成后首开一个有历史的会话：`pooled spawn ok → ext-loader` 落在热池区间
   （+0.2~0.9s；预热前冷池首个 +3.3~9.0s）。
3. 预热期间不出现任何会话事件（无 `session_new_done`、无 setStatus、无 MCP 连接）——
   证明没建会话。
4. `PI_FLASH_POOL_PREWARM=0` 启动：无 prewarm 日志、首开照旧（功能可关）。
5. 启动总耗时（splash → 揭幕）不变：预热在后台线程，不占启动预算。
6. 启动后 3s 内立刻点开会话（预热未完）：会话照常建（预热与会话建并行，只是慢），
   加载条 ≤3s 散去。

## 阶段 2：会话打开（既有加载页直出，≤3s 硬上限）

> **三轮**（用户：「打开会话时为什么不使用加载页？我记得加载页已经实现，专门为了
> 加载慢而设置」）：一轮/二轮在「tail 秒上屏」的页面上叠加载条 + footer 骨架，
> 没按原令「会话打开直接给加载动画」做。既有加载页（2026-11-07）之所以没走到：
> 它的放行条件是「内容已到」，而 `open.rs` 的 tail 预渲染把 `messages_loaded`
> 置成「tail 非空」→ 有历史的会话**永远绕过加载页**，显示尾窗内容 + 草稿默认值
> 撑的门面（模型名/思考档/footer），几秒后跳真值 = 「秒进是假象」。

### 2a 打开窗口 = 既有加载页
- `SessionRuntime::begin_open_wait()`：**只有 `Chat::open_session` 的真实打开路径
  调**（显式置位）。
- `open_loading()` = 已置位 ∧ 未散去（`rpc_ready` ∨ `rpc_wait_timeout`）∧ 起点起算
  < `OPEN_RPC_TIMEOUT`（3s；硬上限写进判据——闸的 timer 没赶上，下一次重绘也会
  散去）。
- `session/mod.rs` `loading_page` = 文件绑定 ∧ ¬streaming ∧ ¬keep_on_empty ∧
  （`open_loading` ∨（内容空 ∧ ¬`messages_loaded`））：**打开窗口内无论 tail 是否
  有内容都直出加载页**；散去时 tail 已在内存，即时接上；空尾窗继续等 get_messages
  投影（真空会话落正常空列表）。
- 加载页主体 `loading_body` = 居中旋转弧（`ui::spinner` 14px）+「会话载入中…」；
  composer / footer 不渲染。
- 置位：response 臂 `get_state` **成功** → `mark_rpc_ready`（emit Changed）。
- 3s 闸：`open.rs` 后台臂 `timer(OPEN_RPC_TIMEOUT)` 到点未就绪 →
  `rpc_wait_timeout=true`、status=`session.open_slow`。
- **陷阱（观察窗）**：子代理只读观察窗 / 任务会话是「文件绑定但永不 spawn」的
  runtime——加载态若按「文件绑定 ∧ 未就绪」推断，观察窗会**永久钉在加载页**。
  所以加载态必须显式置位，不推断。

**单测**（`session/runtime/open_loading_tests.rs`，7 个）：草稿不参与；文件绑定但
未置位不出（观察窗形态回归锚）；置位后可见、首个 get_state 成功散去；3s 闸散去后
RPC 仍可置 ready；硬上限判据独立于闸；`mark_rpc_ready` 幂等；get_state 失败不放行。

**断言（真机）**：
1. 点开一个有历史的会话：**立即整页加载动画**（不再先出尾窗内容）；模型 pill /
   思考档 / footer **不出现**（不拿草稿默认值撑门面）。
2. 加载页散去那一刻：消息 + 真值模型名/思考档 + footer 同时出现，之后不再跳变。
3. 池内切换（已开会话之间切 tab）：无加载页（未置位，即时）。
4. 子代理观察窗 / 任务会话 tab：**不得**出现加载页（回归锚）。
5. 人为拖慢（`PI_FLASH_POOL_PREWARM=0` 启动后 3s 内点开大会话）：加载页最长 3s
   消失，出现尾窗内容 + 状态行「进程启动缓慢，已先显示离线内容」。
6. 空尾窗会话（文件刚建）：加载页延续到 get_messages 投影落定，落正常空列表。
7. 加载页期间 fn bar / 导航槽位置稳定（不跳）；composer 不在（无处输入）。

### 2b RPC 顺序
`GetState → GetSessionStats → GetMessages → refresh_anchors → GetCommands → GetAvailableModels`
（小而关键的先发；mux 建会话期间按序暂存，排前面 = 建完第一时间执行）。

### 2c `catalog_model` 进程答案优先
签名 `(c: &Chat, cx: &App, provider, id)`，先查 `models_by_cwd[rt.cwd]` 再回落 globals。
进程答复经 `parse_model_list` 完整 serde，带 `thinkingLevelMap`。

**断言**：打开老会话（进程已答 models）→ 思考菜单档位按该模型 thinkingLevelMap 裁剪。

### 2d（已撤销）composer 加载条 / footer 骨架
一轮/二轮的 `open_loading_strip` 与 footer 空骨架在三轮删除：加载页下 composer
与 footer 都不渲染，两者是死代码；i18n `session.restoring` 同步移除。

## 不做（本次范围外）

- 不改 tail 预渲染、不动 Settings 模块、不动 vendored pi（multiplex.mjs 是 PF 自有
  资产，新增 `prewarm` 控制消息属本任务范围）。
- 不改退役/池键算法。

## 验收命令

```bash
cargo test -p pi-link
cargo test -p app union_catalog
cargo test -p app open_loading   # 含观察窗回归锚 file_bound_without_open_wait_never_loads
cargo test -p app cache_roundtrip
# 真机链路探针（预热回执 + 首开会话耗时）
cargo test -p pi-link --test live_multiplex_probe -- --ignored --nocapture
```

pif-ui 链路：按 `.agents/skills/pi-flash-ui-test/SKILL.md` 起 dev 实例，open 会话后
`wait` get_state（日志 `pool-ev`/`=== response`）→ `snapshot` 断言加载页
（「会话载入中…」）出现与消散时序，以及散去同帧模型 pill / footer 已是真值。
