# 034 会话打开加速验收用例：启动预热 + 打开期加载态 ≤3s（pi-flash）

> 2026-12-10；用户报障「进入会话后要等好几秒 footerbar / 导航面板 / 模型思考
> 强度才加载完，一开始秒进都是假象」+「新会话页思考档位全量，而默认模型却加载
> 出来了，不合理」。
> 用户令：①app 启动时预载「用户选用模型清单」；②启动最多给 1s 延迟做这些准备；
> ③会话打开直接给加载动画，但加载时长不得超过 3s。

## 根因（三件独立的事叠在一起）

| 现象 | 根因 | 落点 |
|---|---|---|
| 草稿期思考菜单全七档 | `catalog-cache.json` 只存 provider/id/name/contextWindow 四键、读回 `reasoning` 硬置 None → 缓存模型永远「无元数据」→ `supported_thinking_levels` 不裁剪 | `startup/globals.rs` `cache_load_from`/`cache_save_to` |
| 草稿 pill 默认模型跌到「序第一」 | `mc_creds` 只在设置页 `reload_settings_panel` 装载，启动后为空 → `new_session_default` 链②（pi settings 默认模型需该商有凭据）恒失败 | `settings/models/catalog.rs` `reload_model_defaults` |
| 打开后几秒跳变 | tail 预渲染让消息「秒上屏」，但模型名/思考档/容量环/footer 状态带全要等 pi 进程建完会话（mux `deferredBySid` 按序暂存，node 冷启动 1~3s） | `session/pool/open.rs`、`session/runtime/mod.rs` |
| 进程已答到真值菜单仍全档 | `catalog_model` 只查 `pool.globals.models`，不查 `models_by_cwd` | `session/menu_rows.rs` |

## 阶段 1：启动期（≤1s 预算，全部后台线程）

### 1a 缓存完整 serde round-trip
`cache_load_from` = `serde_json::from_value::<ModelInfo>` 过滤空 id/provider；
`cache_save_to` = `serde_json::to_value(m)`。旧版四键条目照常读入（缺键=None）。

**单测**（`startup/globals.rs` tests）：
- `cache_roundtrip_keeps_thinking_metadata`：reasoning/maxTokens/input/cost/thinkingLevelMap
  全保真；`supported_thinking_levels` == `[off,low,medium,high,max]`（minimal 隐藏、
  xhigh 需显式映射）。
- `cache_roundtrip_accepts_legacy_four_key_entries`：旧条目不破。

### 1b `reload_model_defaults` 装 `mc_creds`
`self.cfg.mc_creds = pi_link::auth_json::kinds().unwrap_or_default()`。

**断言（真机）**：auth.json 有该商凭据 + pi settings.json 有默认模型 + PF 无星标 →
启动后首个草稿 pill 直接显示 pi 默认模型（此前跌到显示名序第一）。

### 1c 共车池预热（dev-flag `pool_prewarm`，默认开）
揭幕后 `std::thread::spawn(prewarm_pool(cwd))`：按「当前 cwd 的新草稿」走 `spawn()`
**同一段装配**（池键不会漂移），出口换成 `pool.prewarm()` = `ensure_ready` 单飞，
不建会话。

**断言（真机）**：
1. 启动日志 `[perf] pool prewarm ready pid=N exts=K took=…`；took 与首开会话的
   `pooled spawn ok` 间隔 ≥ took（预热先完成）。
2. 首开一个有历史的会话：`open → get_state` 耗时较预热前下降（冷启动税已付）。
3. `PI_FLASH_POOL_PREWARM=0` 启动：无 prewarm 日志、首开照旧（功能可关）。
4. 预热进程与首开会话同 pid（`pooled spawn ok pid=` 与 prewarm pid 相等）= 池键一致铁证。
5. 启动总耗时（splash → 揭幕）不变：预热在后台线程，不占启动预算。

## 阶段 2：会话打开（≤3s 硬上限）

### 2a 加载态 + 3s 硬闸
- `SessionRuntime` 新字段：`rpc_ready` / `rpc_wait_started` / `rpc_wait_timeout`。
- `open_loading()` = `file.is_some() && !(rpc_ready || rpc_wait_timeout)`（草稿不参与）。
- 置位：response 臂 `get_state` **成功** → `mark_rpc_ready`（emit Changed）。
- 3s 闸：`open.rs` spawn 臂 `timer(OPEN_RPC_TIMEOUT)` 到点未就绪 →
  `rpc_wait_timeout=true`、status=`session.open_slow`、emit Changed。
- UI：composer 胶囊顶部 `open_loading_strip`（spinner + 「正在恢复会话…」）；
  footer 空条时若 `open_loading` 画同尺寸骨架（避免条突然冒出的跳变）。

**单测**（`session/runtime/open_loading_tests.rs`）：
- 草稿永不进入加载态；首个 get_state 成功散去 + emit；3s 闸散去后 RPC 仍可置
  ready；`mark_rpc_ready` 幂等；get_state 失败不放行。

**断言（真机）**：
1. 打开有历史的会话：消息立即上屏（tail），composer 顶部出现「正在恢复会话…」，
   footer 有骨架条；get_state 到达后加载条消失、footer 骨架换成真条目。
2. 人为拖慢（冷池 + 大会话文件）：加载条最长 3s 后消失，状态行出现
   「进程启动缓慢，已先显示离线内容」。
3. 加载条存在期间输入框可用（只是提示，不锁输入）。

### 2b RPC 顺序
`GetState → GetSessionStats → GetMessages → refresh_anchors → GetCommands → GetAvailableModels`
（小而关键的先发；mux 建会话期间按序暂存，排前面 = 建完第一时间执行）。

### 2c `catalog_model` 进程答案优先
签名 `(c: &Chat, cx: &App, provider, id)`，先查 `models_by_cwd[rt.cwd]` 再回落 globals。

**断言**：打开老会话（进程已答 models）→ 思考菜单档位按该模型 thinkingLevelMap 裁剪
（此前缓存旧条目无元数据 = 全档）。

### 2d footer 骨架
`bar()` 在 items 空 + muted 空 + `open_loading` 时返回空骨架（同尺寸同底色），
避免条在 pi 就绪那一刻突然冒出。

## 不做（本次范围外）

- 不改 tail 预渲染、不动 Settings 模块、不动 multiplex.mjs / vendored pi。
- 不改退役/池键算法。

## 验收命令

```bash
cargo test -p pi-link
cargo test -p app open_loading cache_roundtrip
cargo test -p app --lib 2>/dev/null
```

pif-ui 链路：按 `.agents/skills/pi-flash-ui-test/SKILL.md` 起 dev 实例，open 会话后
`wait` get_state（日志 `pool-ev`/`=== response`）→ `snapshot` 断言 composer 加载条 /
footer 骨架出现与消散时序。
