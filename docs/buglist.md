# PF Bug 追踪

> 约定：条目按时间倒序；已修复条目只留「根因 / 修法 / 验证」，展开细节见 `docs/progress.md`
> 与 `docs/agents/*.md`。`待复验` 条目 = 当前待跑的手工清单。2026-11-11 全文压缩：过程
> 叙事与返工史删去，需要时查 git 历史。

## 已修（2026-12-31）——断线自动重试时等待行翻出屏幕、整屏刷新（m00001）

- 现象：断线重试（第 2/3 次）时「出错，5s 后自动重试」那一行一下子被推出屏幕、像向上翻了一页，随后整屏刷新；很少出现。
- 根因：失败回复流式长过一屏（跟尾态）→ AutoRetryStart 把它从屏幕上 pop → 内容骤缩到不足一屏；本该翻回钉顶，但 `settle_spacer`/`follow_decision_stale` 的运行态拦截（防轮中工具卡缩水乱跳）把「跟尾→钉顶」回翻挡住，重试期间 `agent_running` 恒 true → 卡在「跟尾 + 垫片 0 + 内容短」的中间态整个退避窗：Bottom 对齐把整块内容拽到屏底、顶部露出上一轮、等待行推到屏底边（探针 `[pop]` 实测 top=170/phase=810）；重试重启再跳一次、轮末才重钉。屏幕 pop 本身是多余的——pi 的 `context_edit(null)` 只剔模型上下文，它 TUI 活体重开都不摘。
- 修法：`on_event.rs` AutoRetryStart 不再 pop 尾部失败尝试（不摘、不重钉顶，用户定夺）；中间失败回复留在屏幕上；`turn_outcome_tests` 改锁「屏幕上全留」；`docs/agents/pi-rpc.md` 重试剔除条改口径。磁盘回放读路径仍应用投影（重开后中间失败尝试不显示），与 pi TUI 不一致，暂留未定夺。
- 分级展示（同日用户定调，重试 N=1/2/3 不一样烦）：轮末整形尾随兑底循环里，末条 error assistant 保留原框（限速黄/其它红），其余 error 降为一行 placeholder 色小字「自动重试未成功：<friendly_error_message 截 80>」（`render.rs::retry_attempt_dim_row`，不画模型名/半截内容/框）；运行中平铺分支本就跳过无可见块的失败消息，退避期只有等待行，不动。判定纯函数 `last_error_gix` 单测锁定。
- 验证：`cargo test -p app --bin pi-flash turn_outcome_tests` + `retry_dim_tests` + i18n 审计全绿；真机复验（2026-12-31 用户）：完全不跳。

## 已修（2026-12-22）——设置页幽灵商：插件卸了它的商还在，「移除」等于没按

- 现象：卸掉带 provider 的插件（llm7）后，设置→模型侧栏仍有该商且开关 2/2；点「移除」、
  重开两次都在（dev 实例实测）
- 根因：三处残留互相拾活——pi 把扩展商的模型持久化进了 `~/.pi/agent/models-store.json`
  （pi 不删已消失的商）；侧栏规则「不在内置表、不在 models.json → 扩展商 → 无凭据也入列」；
  「移除」只删 api_key，没凭据的商等于没按。启动 sweep 成功时只清内存+缓存，磁盘源
  下次启动又捞回内存，再被任意一次回写塞回缓存（复活循环）；sweep 超时则原样
- 修法：①`catalog::store_remove_provider`（路径版 `store_remove_provider_from`）摘
  models-store 条目（缓存性质，pi 需要时重拉）；②sweep 用 `startup::ext_ghost_providers`
  先算「整商掉线」名单，收敛后顺手清它们的 store 条目——开关 enabledModels 不动（项目级
  扩展商不在 sweep 进程里，误判只丢一条可重拉缓存）；③「移除」：`provider_is_unbacked`
  为真时连清三处（内存目录+缓存、store 条目、`mc_prune_patterns` 清 enabledModels）
- 验证：`cargo test -p pi-link --lib catalog`（13，含 store 摘键用例）+ `cargo test -p app
  --bin pi-flash ext_ghost_providers` + `cargo check -p app`；真机待复验（dev 实例启动或点一次「移除」）

## 已修（2026-12-20）——限速一轮回 4 条错误卡 + 提示黄变红

- 现象：429 限速一轮连回 4 条红色错误卡（用户：出错回 1 条就够）；且限速提示从记忆中的黄色变成红色。
- 根因：pi 对可重试错误自动重试（默认 3 次），每次退避前把失败尝试 `context_edit(replacement:null)` 从模型投影永久剔除；PF 两侧都没投影——活体 MessageEnd 照单全收、盘上回放（read.rs）把 context_edit 落 `_=>None` 丢弃、原样渲染全部 raw 消息；fb2635ea（12-13）的尾随兑底循环把这 4 条全画成红框。黄字倒计时（等待行/TTFT 副行）一直在，只是被红框抢戏；限速本就该是黄档（pi-ai retry.js 可重试类）。
- 修法：①pi-link `read.rs` 尾窗/叶链两遍法应用 context_edit 投影（replacement:null 剔除目标；edit 紧跟目标条目窗口内即闭环；叶链拓扑注册不跳过防断链）；②app AutoRetryStart 同步摘尾部失败尝试（对齐 pi 投影）+ 旗标回溯最后一条 assistant 重算（**2026-12-31 已撤**：屏幕上不再摘，见顶部条目）；③镜像 retry.js 的 `is_transient_error`（429/5xx/过载/上游断流，状态码词边界）+ `friendly_error_message`（抽 metadata.raw 人话），终局错误框瞬时类降档黄字「限流或服务波动（已自动重试仍未成功）」，402/401 等不可重试保持红档——fb2635ea 的 402 终局可见性不受影响。
- 验证：`cargo test -p pi-link --lib`（364，含 context_edit 投影回放用例）+ `cargo test -p app --bin pi-flash turn_outcome_tests`（18，含 ARS 摘除/终局保留）+ `transient_tests`（4）+ i18n 审计（7）全绿。

## 已修（2026-12-19）——md 编辑器退格删全角括号崩进程（crash-1797691024）

- 现象：编辑 `OpenRouter Harness Top 20 10-11月.md` 标题行 `## 深度结论（手工填写）`，退格删尾部全角括号 `）` 即崩，两连复现；普通编辑模式（wysiwyg 未启用）也崩。
- 根因：vendored gpui-component `input/state.rs` `push_history` 用 `text.slice(range)` 取旧文，ropey 只收字符边界索引；编辑本体 `RopeExt::replace` 内部先 clip 消毒（静默裁剪）而 push_history 拿原始区间去 slice——坏偏移区间（utf16 往返 / IME marked / 脏光标携带，可落进多字节字符中间）装上 `）` 的 3 字节中间即 panic；且替换后光标用原始 range.start 写回，坏偏移自我延续。panic 点 stack 含 tree_sitter_json 符号（Windows 符号化噪音）。
- 修法：vendor patch——`InputState::clip_range_to_boundaries`（start=Left/end=Right，与 replace 内部裁剪同口径）+ 两个编辑入口（replace_text_in_range / replace_and_mark_text_in_range）与公开选区入口（set_selected_range* / move_to / select_to / IME 组合串 caret 落点）全量消毒，脏偏移不再进任何 ropey 切片或 tree-sitter InputEdit；光标在首次编辑即自愈。升级复核点已标（`clip_range_to_boundaries` 函数头）。完整机制与入口清单见 `docs/agents/gpui.md` 同日条目。
- 验证：`cargo test -p app --test vendor_input_backspace`（6 用例：脏光标退格整字删 / 半坏选区 / set_selected_range 钳制 / set_cursor_offset 钳制 / 标题行连续退格回归 / 纯 ASCII 不回归）；修复前 `backspace_at_mid_char_deletes_whole_char` 在 push_history panic。

## 已修（2026-12-16）——装完扩展包 Provider 不进模型面板（扫链只在启动跑一次）

- 根因：`spawn_ext_catalog_sweep` 只在启动 pump 调一次且读启动时包快照；
  会话中途装包（pi-our-free-model）/开关切换后无人重扫 → 面板无该商，
  直到重启 PF（用户侧“老 bug 又在”）。另外重型包（OFM 移植版 gateway
  冷启动单独实测 ~18s）挤破 25s 死线，ext-ui.log 近两次 sweep FAILED。
- 修法：①装/卸/更 op 泵收尾（boot.rs）+ 单开关 + 总开关三处触发
  `spawn_ext_catalog_sweep`（读已同步的 globals.packages，防抖旗标
  `ext_sweep_inflight` 拒重叠，异步块首行无条件清零）；②死线 25s→45s。
- 验证：`cargo check -p app` + `cargo test -p app --lib settings::models::catalog`；
  真机——装包后不重启，设置-模型页出现 our-free-model。

## editor：gif 加载观感仍慢于 zed——无占位屏（zed 秒开观感 = 容器常驻棋盘格）（2026-12-13 修，待真机验收）

- 现象：二期去掉衬底后，图片已双向居中 ✓，但 gif 打开瞬间纯空白且无
  占位屏，观感仍比 zed 慢。
- 破案：解码耗时两边同为 vendored gpui 全帧解码后台 Task（对齐），差距在
  **观感**——zed image_viewer 容器背景**常驻棋盘格**（image_viewer.rs:59
  `div().bg(checkerboard(panel_background, BASE_SQUARE_SIZE))`），打开瞬间
  整个区域就是格子，图片后台解码完叠上；PF 无衬底 → img pending 期间纯
  空白 → 观感「卡了」。
- **附：加载时长差异终破案（同日 bench 实测，用户确认解决）**：同一
  4.5MB/312 帧 gif，全帧解码 release **1.25s** vs debug **21.8s**（17 倍，
  bench 工具 tmp/bench_gif/，不入库）。PF `cargo run` = debug → 用户实测
  十多秒即此性质；zed = release。解码代码与 zed 同源同构零额外开销，
  **纯构建配置差异，非代码问题**；用户 release 验证通过后拍板无须再优化
  （首帧即显方案未做：需改 vendored fetch 管线，性价比不足）。
- 修法：棋盘格重做（对照 zed HEAD `gpui_wgpu/shaders.wgsl` 原文），本次
  **顶点端补全**：
  ① `color.rs`：`BackgroundTag::Checkerboard = 3` 枚举 + Debug/is_transparent
  臂 + `pub fn checkerboard(color: impl Into<Hsla>, size: f32)`（zed 同构）；
  ② `style.rs`：border_color 取样 match 加 Checkerboard 臂；
  ③ `shaders.wgsl` + `shaders.hlsl`：fragment 端 `gradient_color` case 3
  （`a *= saturate((floor((x-origin)/size) + floor((y-origin)/size)) % 2)`）
  + **顶点端 `prepare_gradient_color` 补 `tag == 3` 分支**（`output.solid =
  hsla_to_rgba(solid)`——上轮红色的根因即此处缺失，varying 未赋值残留
  垃圾色）；
  ④ `surfaces.rs`：容器 `.bg(checkerboard(bg_panel, 32.0))`——解码前全区域
  格子占位屏，加载完图片双向居中叠上，透明像素永久透格子（zed 同语义）。
- 验收：gif/png 打开瞬间即见全区域棋盘格（不再空白），图片加载完双向居
  中叠上；格子颜色 = bg_panel/编辑区底双色（不再是红色）；大图缩小全可
  见；状态栏四段。

## editor：图片/GIF 打开慢且无预占位——渲染帧每帧 fs::read+全量 hash，未对齐 zed（2026-12-13 修）

- 现象：打开 gif 明显比 zed 慢；图片非双向居中（贴顶）。
- 根因：`render_image_surface` 在**渲染帧内** `fs::read` + `Image::from_bytes`
  （内容 hash 全量字节）——gif 播帧期间每帧重读重散列 4MB+，违反热路径铁律；
  zed 是 ImageItem 一次持有 `Arc<gpui::Image>`，渲染复用零 IO。外层
  `items_start` 仅水平居中。
- 修法：`FileTab` 增 `image_data: Option<Arc<gpui::Image>>`（open 认领时一次
  构建）+ `image_meta: Option<ImageMeta>`（新模块 `editor/image_meta.rs`，zed
  ImageMetadata 同构：header 同步头解析，colors 后台单帧解码回填）；渲染帧只
  克隆 Arc。渲染布局改双向居中（justify_center + items_center）+ 双向钳制
  （img max_w_full + max_h(relative(1.0))：小图居中、大图缩到窗口内全可见）。
  底部状态栏 `statusbar::image_statusbar`（zed ImageInfo 状态项同构：WxH •
  大小 • 色型 • 格式）随图挂载；i18n 新键 `editor_statusbar.image_channels`。
- **棋盘格衬底方案试错撤回（2026-12-13，同日已重启）**：首版移植只补了
  fragment 端 case 3，**顶点端 `prepare_gradient_color` 无 tag 3 分支**，
  `output.solid` 未赋值，varying 寄存器残留垃圾色 → 真机渲染出红色棋盘格，
  当日全量撤回；后经破案（见上条）重做并补全顶点端，条目保留作教训：
  **shader case 新增时顶点端/fragment 端必须同步**。
- 验收：打开 gif/png 首屏即显，图片上下左右居中；大图缩小到窗口内全可
  见；gif 播帧 CPU/流畅度对齐 zed（无每帧重读）；底部状态栏四段。

## editor：先开 gif 再开 png 必崩——图片查看器静态元素 id 串帧游标（2026-12-13 修，待真机验收）

- 现象：先打开 gif 再打开 png，PF 整 app 崩溃。panic 点为 vendored gpui
  `RenderImage::size` 的 `self.data[frame_index]` 索引越界。
- 根因：`surfaces.rs::render_image_surface` 的 img 用静态 id `"fv-img-view"`。
  gpui 把 `ImgState`（frame_index/last_frame_time）按 GlobalElementId 跨帧持久，
  gif 播帧期间 frame_index 一直推进（`request_animation_frame` 让状态常驻
  rendered_frame）；切到 png tab 后同一元素 id 路径拾到旧 gif 的 ImgState，
  而 png `frame_count()==1` 跳过重置分支，`render_size(旧 frame_index)` 直接
  越界。反向 png→gif 不崩（frame_count>1 分支会 `% frame_count`），与用户
  报告的单向复现完全吻合。md 图片块早前已踩过同款坑（现用 `("md-img", seq)`）。
- 修法：对齐 zed image_viewer 的 `("image-viewer-image", entity_id)`——img id
  改 `("fv-img-view", 路径散列)`（DefaultHasher，同文件跨帧稳定、异文件隔离）。
- 验收：先开 gif（播几秒）再开 png 不崩；gif 在查看器内仍正常播帧；
  gif/png 两 tab 来回切换不崩。

## 待复验（2026-12-13 修复）——会话打开后加载页散去，历史/导航条/底部插件区依旧空白（m00001）

- 现象：打开会话（加载页消失后）有的会话立刻就位，有的会话历史、导航条、
  footer 插件区**三面同时空白**且持续「在加载」；用户初判「底部插件区拖慢」。
- 实测（证伪该猜测）：footer = `session/footer_bar.rs` 的 30px 状态带，纯
  `ext_status` 内存渲染，无 IO 无 await；去掉它不会让 RPC 变快。
- 真因（`~/.pi-flash/logs/ext-ui.log` 114 个会话 `pooled spawn ok`→
  `ext-loader` 差值）：池进程里**首次建会话** p50=1.1s、p90=22s、max=85s；
  而独立进程同会话同扩展清单 `create-phases` 只需 1.16s
  （settings=9 sessionManager=12 services=1149 modelScope=10）。即：慢在
  mux 单进程内建会话，不在命令面、不在 footer。
- 空白三面同源：内容区等 `get_messages` 投影、导航条由消息重建、footer 靠
  扩展 `ctx.ui.setStatus`（随会话绑定后才发）。三者都要**会话建完**才落地；
  加载页只在 `open_loading` 窗口（≤3s）内直出，窗口散去而投影未到 → 空白。
- 修法（本轮）：① 打开期磁盘直出——`spawn_open_prefill`（nav.rs）在尾窗
  空的老会话上后台读全量 leaf 先填历史 + 重建导航，RPC 到达照旧整表覆盖
  （权威仍在 RPC）；守卫只认文件身份，不认 epoch（同 `load_disk_msg_count`
  的教训）。② 定位埋点：mux 新增 `create-phases` / `create` diag（建会话
  分段毫秒）与 `loop-lag` 看门狗（主循环卡顿 >500ms 即报），下一次复现即可
  定性 20s 落在装载面还是模型面。
- 待复验：打开老大会话（如 2.9MB `01a26a6c`）：加载页散去后历史/导航立即可
  见；`ext-ui.log` 里该 sid 的 `create-phases` 各段耗时与 `loop-lag` 是否
  出现（>500ms）。
- 2026-12-13 追加实测（dev 实例，`pi-flash-dev/logs/ext-ui.log`）：三个会话
  `createMs` 全是 **21.7s**（`01a268c9`=21669、`01a26a02`=21701、
  `01a26a6c`=21935），`create-phases` 的 `inner=` 把慢处钉在**一次
  `DefaultResourceLoader.reload()`=21.5s**（`ModelRuntime.create` 只 346ms、
  settings/session/modelScope 个位数）；`loop-lag` 一次没报 ⇒ 是异步等待
  （网络类）非同步计算。同机 standalone 同清单只需 `loader.reload=0.67~1.0s`。
  故“有的会话就位有的不就位”不是 create 快慢差异（都一样 21.7s），而是
  内容能否先由磁盘直出。下一步：`slow-io` 看门狗（fetch/dns/net.connect
  >5s 打调用栈）冷启一次即能点名等着的那条连接。
- 另案（不是加载慢）：22 条会话插件台账里 **20 条没有 `pi-usage`**，这些
  会话 footer 恒无 usage 行（实测 loaded=15 只到 antiloop/mcp/pf-tools-preset/
  pf-plan 四条 setStatus）；与打开速度无关，是台账选择面问题。
- 2026-12-13 二次实测（本机 dev，`01a26a02` vs `01a269f8` 同一轮打开）：
  - 导航条空的真因**不是** create 慢：该会话 1.75MB/723 行/694 条
    renderable，但**只有 3 条 user 消息**，最后一条 user 距文件尾 1.52MB。
    打开时只预载 256KB 尾窗（最多 100 条）→ 窗口里 0 条 user → 导航条
    按 user 锚点建 turns 整条空着，直到 RPC 全量投影（= create 完成）。
    扩尾窗路线试过后撤销：`read_tail_window` 出口按 max=100 条 drain，
    694 ≫ 100，扩窗永远带不回锚点。
  - create 慢的放大器是**预热与首开撞车**：日志 `pool prewarm deep
    incomplete pid=29796: prewarm ack timeout (took=30.8s)` 与同一
    create 里两条 5.5s `loader.reload` 同窗；pool 侧 `prewarm_ack` 是
    `Option`（后到覆盖 → 先发的等待方永远等不到假超时），mux 侧每次
    prewarm 请求都真跑一轮完整 reload。
  - 修法（本轮）：① mux 预热**单飞**（同清单重复 prewarm 不开第二车，
    回一条 `coalesced` 回执；不同清单串行）；② create 见同清单预热在飞
    先等它（上限 8s）——模块图暖了再建；③ pool `prewarm_ack` 改
    `Vec<Sender>`（同时喂多位等待方，消除假超时）。顺带补埋点：
    `create-phases.inner` 新增 `pkg.resolve/pkg.srcs/settings.reload/ext.load/
    skills.scan` 五段（旧只有 loader.reload 一个总数）。
  - standalone 实测（`node tmp/prewarm-race.mjs`，同 17 项扩展清单）：两份
    prewarm 并发 → 只付一轮冷装 `ms=1136 (model=389 loader=747)`，两条
    回执都兑现（第二条 coalesced=true）；随后 create
    `total=177 inner="ModelRuntime.create=33 ext.load=22 loader.reload=69"`
    （同一清单冷建基线 `total=1209 loader.reload=741`）⇒ 合流后建会话
    快 6.8 倍。
  - 待复验：重启 dev 实例后，`ext-ui.log` 里同一轮的 `prewarm_done`
    应只出现一次真装载（其余 `coalesced`），`create-phases.total` 应落在
    亚秒量级；`[page]` 行新增 `users=<n>`（导航锚点数）可判断某会话导航
    条空是「无 user 锚点」还是「数据未到」。
  - 2026-12-13 三次实测（用户复验「全部修复了」）：`prewarm deep ok pid=32740
    exts=17 mux_ms=3707`，**再无 ack timeout**；`01a26a02` open → +1.9s
    `status_n=3`（footer 就位）→ +2.4s `users=3`（导航锚点全量投影）→ +2.5s
    usage 真值，全程 ≈2.5s（修前 11.5s+ 仍未就位）。四轮 create-phases
    `total=1705/1634/3005/1618`（旧 6055/3776/21701/41570）。
  - 新暴露的大头：`create-phases.inner` 里 **`pkg.srcs=1469~2634ms`** 占 create
    总时长 85~90%——`DefaultPackageManager.resolvePackageSources` 每次 create
    都把 9 个 `npm:`/`git:` 包源重走一遍（`installedNpmMatchesConfiguredVersion`
    逐包读 package.json，`collectPackageResources` 递归扫各包
    extensions/skills/prompts/themes 目录）。
  - 修法（第三轮）：`crates/pi-link/assets/multiplex.mjs` 加两个进程级缓存——
    ① `DefaultPackageManager.prototype.resolve` 按「cwd + agentDir + 信任态 +
    settings.json + npm/package.json 指纹」缓存整份解析产物，命中 deep clone
    返回（调用方只读遍历）；② `resolveExtensionSources` 同法缓存（仅全本地
    路径清单；npm:/git: 临时源要现查更新）。带 `onMissing` 回调或带
    `installFailures` 的结果不缓存（宁慢勿误），settings 一改指纹即失效。
    另补慢步骤点名：`walk:<包名>` / `npmver:<包名>` / `extsrc:n<N>`（≥80ms 才记）。
  - standalone 实测（`node tmp/pkg-cache-probe.mjs`，同 17 项扩展清单，同进程
    连开两会话）：首个 `create-phases total=1159 inner="pkg.srcs=16 pkg.resolve=33
    extsrc=3 ext.load=621 loader.reload=694"`；第二个 `total=135 inner="pkg.resolve.hit=0
    extsrc.hit=0 ext.load=21 loader.reload=49"` ⇒ 包源解析一次付清，建会话
    1.16s → 135ms。
  - 2026-12-13 四次实测修正：**真正的慢源不是 9 个 npm 包（`pkg.resolve=19~33ms`
    早已缓存），而是 17 个 `-e` 临时源里的 `git:` 项**：`extsrc:n17=1522~3544ms`。
    settings 里 `git:github.com/microsoft/TokenEconomizer` 这类源在 pi 里按
    temporary scope 解析，每次 create 都要 `refreshTemporaryGitSource`（联网）+
    往 `~/.pi/agent/tmp/extensions/git-<host>/<hash>` 另 checkout 一份。
  - 修法（第四轮，结构性）：照 npm 源同款思路把 git 源也换成本地目录——
    `pi_link::extensions::managed_git_source_path`（`<agent dir>/git/<host>/<path>`
    优先、`<cwd>/.pi/git` 兜底，含 `git:` 简写 / 协议 URL / `@ref` / `.git`
    后缀解析，未安装则 None 回退原样），接进
    `session::tools_recipe::resolve_ext_sources_at`；`extsrc` 缓存键改为
    「cwd + agentDir + 信任态 + 排序后清单 + `agentDir/tmp/extensions` 指纹」，
    不再限制「全本地清单」（git/npm 项现已极少，装目录一变指纹即失效）。
  - 测试：`cargo test -p pi-link --lib extensions::` 3 passed（含新
    `git_source_resolves_to_managed_install_path` 覆盖 6 种写法 + 穿越拒绝）；
    `cargo test -p app --bin pi-flash tools_recipe` 7 passed；`cargo check -p app` 干净。
- 2026-12-21 复发（用户：「侧边导航条有时候加载很慢，会话都加载完了，它还是
  单独一条」）：ext-ui.log `[open]`/`[page]` 时间线实锤——大会话 `01a26ed0`
  （7.5MB）打开 `tail_msgs=22 users=1`，+1.6s 加载页散去仍 `users=1`（导航条
  整条弱色），+3.3s RPC `get_messages` 到才 `users=54`；`01a27646` 一例
  +3.0s 散页 `users=3` → **+19.2s** 才 `users=74`。根因：12-13 加的
  `spawn_open_prefill` 守卫是 `messages_loaded || !messages.is_empty()`，而
  `open_session` 先装尾窗预渲染（末 256KB，大会话常只含末 1~5 轮）且 tail
  非空就置 `messages_loaded` ⇒ 直出被自己的守卫挡死，全量只能等 RPC
  （池进程建会话 p90 数秒）；内容区看底部察觉不到缺，导航条段数一眼穿帮。
- 修法：runtime 新增 `rpc_projected`（仅 `project_rpc_messages` 置位），
  prefill 闸门改认它——尾窗非空照常后台全量直出整表替换；用户已在尾窗上
  开跑（`agent_running` / 回显在途）不覆盖。顺带 `nav_gutter` 打开窗口期
  （`open_loading`）不按尾窗画刻度，散页时已是全量。
- 验证：`cargo test -p app --bin pi-flash leaf_repair_tests`（含新
  `open_prefill_replaces_tail_prerender` / `open_prefill_skipped_while_running_on_tail`）；
  待真机复验：`[page]` 应在 `open_loading=true` 内就跳到全量 `users`。
- 修复自带的回归（用户点会话即崩 `0xC0000409`）：`nav_gutter` 把 n_turns 置 0
  但刻度轨 / 预览面板守卫仍看 `summary.turns` 非空（尾窗带 1 轮）→ 进轨后
  `tick_of_turn` 里 `tick_count - 1` 对 0 无符号下溢，panic 穿 GPUI 窗口回调
  abort。修法：轮↔段映射收成 `TickMap::new(n) -> Option`（0 轮构造不出），
  守卫一律按它；纯算术单测 `tick_map_tests`（0 轮无映射 / ≤10 恒等 /
  任意轮数单调+边界互逆）。

## 待复验（2026-12-13 修复）——定时任务产出行漏摘：后台子代理场景首轮轮终即结算（pi-flash-63mk，046）

- 现象：同日两次「立即运行」，「国产大模型最新消息」日志行带产出行 chip，
  「光计算芯片最新动态」同样写了归档文件却不出产出行。
- 根因（台账 + pfctx.log + 会话 JSONL 时间线实锤）：046 `on_turn_settled`
  把第一次 TurnSettled 当运行终并取走 pending 上下文。后台派发的子代理
  toolResult 只是 ack，主 agent 派完即收轮 → 08:00:42 就结算 ok（耗时
  88s、files 空）；三个子代理完成后扩展 triggerTurn 各唤醒一轮续跑，归档
  文件 08:10:08 才在续跑轮写出——此时 pending 已空，钩子直接返回。对照组
  首轮内就写文件，结算时摘到。结果点 / 耗时同样提前定局。
- 修法：轮终 ≠ 运行终——`on_turn_settled` 经统一口径
  `Chat::session_has_background_work` 判会话仍有后台活、进程在世、用户未
  叫停则不结算，上下文留 pending 等后续轮终（tasks/run.rs）。边界：停止
  即结算（轮在跑打 `stop_requested`，该轮轮终按「用户停止」回报；主 agent
  空闲、只剩后台活则就地结算——`on_stop_requested`，行尾 stop 与
  InputPanel 停止同接）；等不到轮终的兜底清扫（调度 tick
  `sweep_lost_sessions`：进程已退出 → 失败；后台已空 + 空闲 60s 仍无收尾
  轮终 → 末轮结局）；未结算的任务会话不退役（047 退役泵）。
- 验收：见 `test/046-自动任务/case.md`「轮终 ≠ 运行终」节人工验收 6 项。

## 待复验（2026-12-12 修复）——跨项目新会话不进「最近更新」列表，须进项目分组点开项目才出现（m00001）

- 现象：Flat 最近更新列表下，在非最近活动项目起新会话（如最近在 pi-flash，切
  ghzw 发首条消息），该会话不出现；切到 Grouped 点开该项目后才刷出来。
- 根因（本机 ext-ui.log 时间线实锤，19:00:34 起新会话 → 19:01:13 落盘）：
  用户在 ghzw 草稿发出首条消息后（等模型弹窗期间）把注意力切回 pi-flash
  会话 tab——switch_pool_rt 跨项目重挂把 `ws.cwd` 换回 pi-flash；之后
  FileBound/ListDirty 全走 `refresh_sessions()`（用 ws.cwd 扫描），四重刷新
  （ListDirty/FileBound/+300ms/AgentEnd）全扫错项目，ghzw 组永不更新；且
  `apply_session_scan` 的 all 装配只替换 cwd 组、其余组沿用旧缓存。两处
  ws.cwd 盲区叠加，新会话 Flat/Grouped 双盲，直到用户重新进入该项目
  （open_session/switch_project → remount → refresh(ghzw)）才被捞出来。
- 修法：清单刷新携带触发会话自己的项目：`refresh_sessions_in(cwd)`（在飞
  queued 记住补扫项目）；on_file_bound 与 runtime_link ListDirty 改用
  `rt.cwd` 口径（与 2026-10-15 折叠自动展开同源对齐）；`apply_session_scan`
  组缺失时不再整轮丢弃新鲜扫描（平铺进 rebuild 自然建组）。
- 验收：①ghzw 草稿发首条消息后立即切回别的项目 tab → Flat 顶部几秒内出现
  新会话；②Grouped 下 ghzw 组同步含新会话；③轮末（AgentEnd）不切注意力也
  补刷；④原 ws.cwd 口径场景（remount/删除/清理）行为不变。

## 待复验（2026-12-31 修复）——变更树目录不自动展开且点不开：点目录被 039 的「开 diff」抢走（pi-flash）

- 现象：变更树形态只见压缩链目录行（如 `npm/bin`）不见里面的变更文件；目录折叠着，
  点击目录不展开而是弹 diff 页——折叠目录没有任何展开入口，树形态不可用。
- 根因：①038-4 种子在 refresh_git 首个回执即烧号（`git_tree_seeded` insert 不看数据），
  启动时干净树 → 变更中途出现（会话/agent 改文件）就永远不播种；②039「点目录 = 开
  diff」是扁平列表时代定案，onu1 树形态沿用到目录行后与折叠语义冲突。
- 修法：种子独立成 `seed_changes_tree_expand`（祖先目录入 expanded_dirs，不 rebuild）。
  调用点：refresh_git 首个**有数据**回执；进「只看变更」树形态；List→Tree 切换。
  目录行点击改展开/收拢（`expanded_dirs` toggle + rebuild_tree，Zed git panel Tree 同
  语义；row.path = 压缩链尾，与 flatten_changes_tree 展开判据同钥匙）；diff 入口只剩
  文件行。用户手动折叠跨常规刷新持久（fs 事件刷新不再重播种）。
- 验收：①启动后让会话改一个新目录下的文件 → 变更树自动展开到文件可见；②启动时干净
  树、中途再改 → 首次变更出现的那笔刷新即展开；③点目录行 = 展开/收拢，不再弹 diff；
  ④手动收拢后 fs 事件刷新不回弹；⑤三态勾选/文件行开 diff 不受影响。

## 已修复（2026-12-09）——无项目态喊一次刷新，之后 git 状态到重启都不更新（refresh_git / refresh_diff 在途标志卡死）

- 现象：启动落在无项目态时只要有一次 `refresh_git`（自动化 `git.refresh`、
  文件操作等），开项目后文件树「只看变更」/徽章到重启都是空的，显式 refresh
  也无效。`refresh_diff` 同款顺序（需无根 + tab 开着才触发，较难碰到）。
- 根因：在途标志在「无树根」早退分支**之前**置 true，而摘标志的只有落地回调
  ——没起后台任务就永不再来 → 之后每次刷新都走进途合并只标 dirty 被丢弃
  （Zed keyed-job skip 的在途合并要求 begin 紧贴 spawn）。
- 修法：`refresh_git`（连同 gen）/ `refresh_diff` 的置位挨到无根早退之后、
  `cx.spawn` 之前——没起任务就不置位。全仓审计其余在途标志（sessions_scan /
  leaf_watch 置位后立即 spawn；tab_restore_busy 两处同函数内无条件复位）无同款。
- 验证：新旧二进制隔离实例对照（无项目态 → `git.refresh` → 开 ghzw → 再
  refresh）：旧 `snapshot git` files 持续 `[]`；新两次都加载出
  `.beads/interactions.jsonl`（Modified）。`cargo test -p app git_diff` 7/7。
  用例 test/039 #14。

## 已修复（2026-12-09）——切项目 + 开「未提交变更」内存飙到 4G（pi-flash，039）

- 现象：几个项目间来回切、每次点开「未提交变更」tab，私有内存台阶式上涨
  0.3G → 2.4G → 4.2G…，关 tab 不回落；隔离实例 5 轮 10G
  `memory allocation of 5240782848 bytes failed`。句柄/线程全程不变；只切项目
  不开 diff 不漏；只有大 diff 项目（story-factory 119 个未跟踪 txt 46 万行）
  开过之后，再切任何项目开 diff 都 +1.8G。
- 根因（三处叠加）：① `refresh_diff` 换根只清 `diff_rows`，`diff_list_state`
  里旧项目 46 万条不清；② `rebuild_diff_rows` 的 splice old 段取
  `diff_rows.len()`（清空后恒 0）→ `splice(0..0, n)` 变前插，残留跨切换累积；
  ③ `render_row` 越界返回 0 高度 `div()`，gpui::list 前向循环靠累计高度终止，
  在 0 高度区迭代到底——下一项目首次开 diff 那帧把全部残留项渲染一遍，
  全局元素 arena（chunk 只 reset 不释放）撑到 GB 级永久驻留。
- 修法：行表与 ListState 收敛到唯一写点 `flatten_rows`（splice old 取
  `item_count()`，换根清空只清文件集）；越界占位占一行高；`snapshot git`
  增 `diff.{rows,list_items}` 断言面；单测 2 条 + case #13；gpui.md 新增
  「gpui::list 清数据必须连 ListState 一起清」节。
- 验证：单测 `cargo test -p app git_diff` 7/7（新增 2 条）；隔离实例 release
  修复版 story-factory（46.4 万行）→ ghzw → 观宏知微 → pi-flash 循环 5 轮，
  每轮落地后 `diff.list_items == diff.rows`（464226 / 20 / 79341 / 260），私有
  内存基线 230–267MB 不台阶增长（SF 开 diff 峰值 ~410MB；修复前同场景
  2.1 → 3.9 → 6.5G，每轮 +1.8G）。

## 待复验（2026-12-10 修复，同日二轮返工）——打开会话「秒进是假象」：footer/导航/思考档几秒后才到，新会话页思考档全量而默认模型已出（pi-flash）

- 现象：进入会话后要等好几秒 footerbar、导航面板、模型思考强度才加载完，
  一开始秒进都是假象；新会话页思考档位全档，而默认模型却已加载出来。
  **一轮修完用户复验「打开还是一样」**——两处归因错，二轮才打中。
- 根因（四件独立的事叠在一起）：
  - ①（**二轮修正**）菜单全档：`load_globals` 是「缓存在前 + `dedupe` 保留首次」，
    catalog-cache 里存量 4 键旧条目（无 reasoning/thinkingLevelMap）把
    models-store.json 同键真值**永久遮蔽**。一轮只修缓存 round-trip，旧条目不会
    自己变新——存量缓存永不升级。
  - ②`mc_creds` 只在设置页装载，启动后为空 → `new_session_default` 链②恒失败，
    草稿 pill 跌到「序第一」。
  - ③（**二轮修正**）打开慢：tail 预渲染让消息「秒上屏」，但模型名/思考档/容量环/
    footer 全要等 pi 建完会话。贵的是**进程内首次 `DefaultResourceLoader.reload`**
    （实测 2.46~2.83s，一次性；同清单第二次 0.08s），**不是 node 冷启动**——进程
    拉起 45s 后首个 session_new 仍 3.3s。日志近 22 次：热池 +0.2~0.86s、冷池首个
    +3.3~9.0s。打开期又无任何加载提示。
  - ④`catalog_model` 只查 `pool.globals.models` 不查 `models_by_cwd`。
- 修法（用户令：启动≤1s 预算、打开加载≤3s 硬上限）：
  - 阶段 1（启动期，全后台线程）——①`cache_load_from`/`cache_save_to` 完整 serde
    round-trip + **`union_catalog`：同键碰撞磁盘条目胜**（缓存序不变、就地替换、
    磁盘独有追加）；②`reload_model_defaults` 装 `mc_creds`；③**深度预热**：
    dev-flag `pool_prewarm`（默认开）+ `SessionRuntime::prewarm_pool(cwd)` 按新草稿走
    `spawn()` 同一段装配（池键不漂移）→ `PoolHandle::prewarm_deep_wait` 投
    `EnvelopeOut::Prewarm` → mux `handlePrewarm` 跑一次 `ModelRuntime.create` + 同清单
    `reload()`，**不建会话**（不跑 session_start/不连 MCP/不读会话文件）→
    `prewarm_done` 回执。日志 `[perf] pool prewarm deep ok pid= mux_ms=`。
  - 阶段 2（打开期，**三轮定案**）——既有加载页（2026-11-07）直出。一轮/二轮
    在「tail 秒上屏」页面上叠加载条 + footer 骨架，用户追问「为什么不使用加载页」
    才发现既有加载页被 tail 预渲染绕过（`messages_loaded` = tail 非空）。改：
    `SessionRuntime::begin_open_wait()` 显式置位（只有 `open_session` 真实打开路径
    调——只读观察窗/任务会话永不 spawn，按「文件绑定 ∧ 未就绪」推断会把它们永久
    钉在加载页）；`open_loading()` = 已置位 ∧ 未散去 ∧ <3s（硬上限写进判据）；
    `loading_page` 条件并入 `open_loading`（tail 有内容也直出）；加载页加旋转弧；
    `get_state` 成功置 ready，3s 闸到点强制散去 + 状态行「进程启动缓慢，已先显示
    离线内容」；RPC 顺序 GetState→Stats→Messages→Anchors→Commands→Models；
    `catalog_model` 先查 `models_by_cwd` 再回落 globals。加载条/骨架已删。
- 验证：单测 `union_catalog_lets_disk_win_on_key_collision`（碰撞条目
  `supported_thinking_levels == [low,high,max]`）、`cache_roundtrip_*`、
  `open_loading_*` 7 个（含观察窗回归锚）、信封 `out_prewarm_shape_and_in_prewarm_done_decode`、
  `prewarm_ack_is_delivered_once_and_later_prewarm_supersedes`、脚本锚
  `handlePrewarm`/`prewarm_done`；live 探针
  `probe_pool_prewarm_deep_then_first_session`（`--ignored`）。真机清单见
  `test/034-会话池/034-打开加速-case.md`（真机探针：预热 mux_ms=2585、预热后首个 session_new=302ms、预热 pid 与首开会话 pid 相等；预热后
  `spawn ok → ext-loader` 落热池区间；打开即整页加载动画、最长 3s；`PI_FLASH_POOL_PREWARM=0` 可关）。

## 待复验（2026-12-05 修复）——agent 输出有时无法精准划选，流式/子代理返回选不中（pi-flash-qr4z）

- 现象：聊天区 agent 输出有时划不准（跨两行拖动只选中竖着的一块，首行右段
  与末行左段丢失）；流式中的正文、思考块、工具输出一律选不中；子代理返回
  更是选不中（2026-12-05 用户报障）。
- 根因：两层。①覆盖面——只有定稿文本块接了可划选 TextView，流式块走自研
  渲染器（防抖 200ms 在流式下永远等不到静默，一期因此排除），思考块/工具
  卡参数与结果体是裸 div；子代理卡是 044-0 定稿的紧凑行，不渲染 result
  正文。②选区模型——上游 TextView 把划选建成归一化矩形逐字符命中，
  `single_line = (bottom-top) <= line_height` 把「跨两行、按下/松开纵向位置
  相近」的拖动判成单行 → 两行各只留 x 区间内字符 = 矩形列选区。
- 修法（2026-12-05 当场修）：vendor 选区改方向性线性判定（`text/selection.rs`）；
  TextView 防抖改冷却节流 + 代际号，流式可用且追加增长保留选区，新增纯文本
  模式；按语言编译查询进程级缓存。app 侧流式块/思考块/工具卡参数与结果体/
  告警条/自定义消息全部接 TextView；id 去文本哈希改稳定 id；流式期未闭合
  mermaid 只显源码。顺带修 `ARGS_FIELDS_CACHE` 重复 push。
- 验证：自动化 22 项全绿（`vendor_text_selection` 16 含真实窗口鼠标拖选回归、
  `vendor_highlight_diff` 3、`vendor_tab_map` 3），app 单测 701 绿；真机观感待复验，清单见
  `test/032-会话消息面板/消息划选-case.md`（两行拖选、流式中划选不被冲掉、
  思考块/工具输出可选、会话切换不闪旧文、`PI_FLASH_PERF=1` 下
  `textview.parse sync=false` 节奏）。未动：子代理卡正文（产品决策）。

## 待复验（2026-12-04 修复）——计划审批卡后台到达静默丢失，切回不重放（pi-flash-tahr）

- 现象：计划模式第二次 present_plan 后审批卡从不出现，会话「工作中」转
  9 分 21 秒，用户点停止后工具以 aborted 收场（2026-12-04 21:46–21:55
  真机实录；transcript 三段时序铁证：#1 63s 正常裁决 / #2 561s 无卡被停
  / #3 35s 正常裁决，同会话同进程）。
- 根因：`PlanPresent` 消费守卫 `is_active && approval.is_none()`
  （pool/runtime_link.rs:190）——**非活跃会话的审批卡静默丢弃且永不重放**
  （代码注释自认「后台会话不弹……P4 待验收项」，缺口一直没补）。用户在
  #1 意见反馈后 44s 内切去另一会话干活，#2 到达即落进此丢弃路径；切回
  后无卡无提示（overlay 寄存只救「切走时在屏」的卡，「切走期间到达」
  的卡无人接），观感 = 卡死。与 ask_card/ext_ui 的既有解法不对称：
  后两者后台到达会入队（ext_queue）+ 橙点徽标 + toast 召回，计划卡
  三样都没有。上一次修复（98a6da5b）只治生成期不可见（进度行+流看门
  狗），审批期 × 多会话这条路当时未覆盖——不是回归，是缺口。
- 修法（2026-12-04 当场修）：①到达三分（runtime_link.rs PlanPresent 臂）：
  活跃→`plan_card_open`（新收口，mode/state.rs；卡在屏则换内容——同一
  时刻仅一个挂起裁决，前一份已随工具结果落账）；非活跃→直写 runtime
  `plan_pending`（既有广播投影字段，消费点补写保时序确定性）+ 未读点
  + toast「后台会话「X」有计划待裁决」（对齐 ext_queue 姿态）；
  ②switch_to 浮层复位同位点重水合（全局槽空才上屏，双挂起防呆）；
  ③ToolExecutionEnd(present_plan) 兜底清账（裁决/流产都以工具结果
  落地），进程重建路原有清账不变。双写链（广播解析 b.pending + 消费
  点）同值幂等，扩展无周期重播不会意外回填。
- 验证：cargo check/test -p app 绿；手工复验清单——A 会话计划卡挂起时
  切 B 会话 → 出 toast+未读点；切回 A → 卡重水合可批准/否决；活跃期
  间第二份计划到达 → 换卡内容；工具终局后切回无幽灵卡。
- 证据链：session JSONL `--D--ai_workspace-pi-flash--/2026-12-04T13-22-30-*`
  （13:46:12 toolCall → 13:55:33 aborted，期间 wire 全静默；13:51:17
  第二会话开跑 = 用户切走铁证）；plan_mode.ts:276（aborted 文案出处 =
  信号触发，即用户点停/Esc）；switch_to 无 abort（排除切换误杀）；
  retire agent_running 硬闸 + 活跃豁免（排除 047）；stall 窗口
  message_start..end（排除看门狗，#1 等 63s 无恙旁证）。

## 已修复（2026-12-04）——输入框鼠标移动崩进程（tab 反算下溢，pi-flash-0q4q）

- 现象：真机鼠标移入输入框即崩（行首为 tab 的行、指针落缩进左侧），
  `pi-flash-dev/logs/crash-1796337777-8744`：`attempt to subtract with
  overflow`；panic 在 Win32 window_procedure 内不可 unwind → 进程 abort。
- 根因：鼠标路径是移植发明的行级表反算（显示列 −indent +seg_start →
  `TabExpansion::expanded_to_source` 过半落右），段起点 `exp - count + 1`
  因结合序先算 `exp - count`，tab 段贴行首（−indent 打到 0）时 0-1 下溢。
  zed 无此路径：点击走链（显示列 → collapse_tabs 带守卫，Bias::Left），
  发明反算 + 发明减 indent + 发明过半落右三层全是偏差来源。
- 修法（彻底移植）：三处鼠标点换算（state.rs index_for_mouse_position /
  fold_pos_for_mouse / utf16 命中）收口进 dqjd S1 移植的链叶子
  `tab_point_to_fold_point`（新 `display_point_to_fold_point`，
  `display_point_to_offset` 委托）；`expanded_to_source` + 过半落右启发
  式删除（map/is_tab 渲染层保留）；点击 = Bias::Left 落 tab 起点（zed
  to_point 同款）。首版修复曾只补守卫（有界运算逐位等价），后按「所有
  bug 源自不直接移植」收敛为拆发明路径。
- 验证：`cargo test -p app --test vendor_tab_map` 绿（zed 参考实现
  expected_collapse 双 bias 逐位对拍 + 事故签名扫 + Left 语义钉值；测试
  缝 `pif_tab_point_to_fold_point`）。

## 待复验（2026-12-03 修复）——空闲退役永不触发（扩展状态推送重置空闲窗）

- 现象：048-T5 台架实测 a-mid 失焦 240s 不退役（窗 60s + tick 30s，应 ~90s 退）；
  真机对应「切走的大批会话驻留不回收」，内存只涨不落。
- 根因：usage/配额类扩展每 ~60s 给**所有**会话（含停放会话）推一批 setStatus；
  `runtime/pump.rs` 对任何事件批无条件 `rt.touch()` → 停放会话 idle 被反复重置
  （PI_FLASH_RETIRE_DEBUG 实测 22.5→52.5→22.8→52.8… 永远过不了 60s 窗）。
  047 的退役机制在大池实例里**全程失效**，与共车无关。
- 修法：活动判定收口 `session::retire::batch_counts_as_activity`——只有「非状态类」
  批次才 touch；阻塞件（select/confirm/input/editor）照算（靠 P0-4 保护窗兜底）。
  回归单测 `session/runtime/retire_touch_tests.rs`；诊断打点留 `PI_FLASH_RETIRE_DEBUG=1`。
- 验证：`cargo test -p app`；真机复验 = `SLOW=1 bash test/048-共车内存/run.sh`（T5 段）。

## 待复验（2026-12-07 修复）——重启后子代理面板完成行全显几秒（ack 延迟冒充运行时长）

- 现象（真机截图）：重启后打开会话，子代理面板历史行全显「完成 7s / 9s /
  6s」——三个并行调研任务实际各跑了数分钟；实时路径同会话内计数正常，
  只有重启回放露馅。
- 根因：后台派发（`delivery: parent`）的 `agent` 调用 toolResult 只是
  ack（几秒即达），装载解码 `merge_tool_result` 按条目时间戳把块
  `duration_s` 算成 **ack 延迟**；真实终态只在 `subagent-completion` 消息
  / `subagent-settled` 条目里。两层缺失叠加：
  ① 旧扩展 completion details 落盘**无 `durationMs`**（扩展
  `completion.ts` 只在 result 带时长时才写）——首轮修复只认得新数据，
  真机复验仍 7s/9s/6s（用户二次确认）；
  ② `settled_patch_fields` 折叠时丢 `durationMs`；且 childId 每轮从
  sub-1 重新编号，同 cid 多轮派发卡折叠时全量覆盖互相污染。
  重启后 `reset_and_seed` 快照重建拿块 `duration_s` 兑底显面板，全显
  ack 时长（与 885d6ccd 标题变 call 号同一重建链路的姊妹 bug）。
- 修法：`settled_patch_fields` 提取 `durationMs` 进合并键集；
  `patch_agent_block` 统一块补丁（`duration_ms` 不进 details，换算秒写
  **块的** `duration_s`）。装载路径（`apply_completion_messages`）重写：
  childId 冲突时按「同 cid、未认领、块消息 ts ≤ settle ts、取最近派发」
  贪心认领；`durationMs` 缺失（旧扩展）以 completion 消息自身 Msg.ts
  （快照投影 epoch ms）− 派发消息 ts 兑底块时长（含 pre-call 轻微高估，
  量级正确）。实时 settled 条目 / stream completion 同源受益，前台派发
  （不走此通道）不受影响。
- 验证：`settled_patch_fixes_ack_duration_for_replay`（新数据精确时长）
  + `completion_replay_falls_back_to_settle_minus_dispatch`（旧数据兑底
  345s）+ `completion_replay_routes_sibling_rounds_by_time`（同 cid 多轮
  各归其位 284s/37s）；本仓真实会话数据验算兑底后应显 284s/37s/106s。
  app 全量 666 过 + 本轮新增 2 绿；另 2 失败在 tasks::run bat 用例
  （环境缺 chcp，净树 stash 验证同样失败，与本改动无关）。待真机：
  重启重开本会话，完成行显真实时长。

## 待复验（2026-12-01 修复）——任务页 MCP 菜单接错宿主（写全局 mcp.json、不读任务配方）

- 现象（真机截图）：任务页指令区「选择 MCP」显示「已开启 0/2」、ghzw /
  opengame 全未勾——**即便任务 spec 里就有 `mcp:["ghzw"]`**（agent 经
  `schedule_task update` 写入、接口校验通过）；点勾改的是全局
  `~/.pi/agent/mcp.json` 并标 `pending_mcp_reload` 把背后会话拉去重绑，
  任务配方一个字节也不变。
- 根因：`session/input/bar/mod.rs::mcp_button` + `session/mcp_picker.rs`
  只有会话一套逻辑（勾选写全局文件、清单只列 `Global && enabled`）。
  tools / extensions 都做了 `ContentView::Tasks` 分流，**MCP 没做**——
  二段式改造只落了 add/update/spawn 三段，UI 这一段漏了。
- 修法：
  ① `TaskPage` 新增 `mcp: Option<Vec<String>>`，`FormSnap.mcp` + 
     `build_spec` 透传 → 随【保存】进 `spec.agent.mcp`；载入回填 /
     新建清空；
  ② `McpPicker.entries` + `host`（`Global`/`TaskPage`/`Session`）：任务页
     **打开瞬间快照一次** `mcp::load(任务项目)` 全清单（全局 ∪ 项目、含
     disabled；渲染帧不读盘）；普通会话保持原行为；
  ③ 勾选分流：任务页写 `tasks.page.mcp` 白名单（`None` 先物化成全局
     启用集再增删，避免「勾一个丢其余」；按全清单序归一，dirty 比对
     稳定），不写文件、不标重绑；会话区照旧写 `enabled` + 重绑；
  ④ 计数分流：会话 `[n]` = 全局启用数、任务页 = 配方条数；菜单头
     n/total = 勾选数 / 全清单数；
  ⑤ **全清单**（用户令）：菜单与 `schedule_task` 的 `select` 候选都改
     成全量（全部已装包 / 全部已配置 server），`enabled` 标全局开关态；
     任务页 disabled 行标「· 全局关→任务启用」。
  ⑥ 运行侧兑现：spawn 前写**会话级 MCP 快照**（`<数据目录>/tmp/mcp/<key>.json`，
     选中 `disabled:false`、其余 `disabled:true` 的完整开关表）并给 argv 加
     `--mcp-config <该文件>`——pi-mcp-adapter 认这个开关，按字段合并在全局
     定义之上；不落项目文件、不改全局（写 `enabled:true` 无效，adapter 只认
     `disabled`）。否则勾了也白勾（真机 2026-12-01：任务跑起来 `mcp` 工具报
     `0/0 servers (2 disabled)`，agent 转去试 `/mcp-adapter enable`）。
  ⑦ 一致性（2026-12-01）：任务跑出的会话里，MCP 菜单与胶囊 `[n]` 改读会话
     快照开关表（否则真机现「菜单 0/0 / 没有已配置的 MCP 服务器，但 ghzw
     明明可用」）；菜单勾选只改本会话快照 + 配方镜像，下一轮发送前重绑生效
     （turn 级），不碰 `~/.pi/agent/mcp.json`。
- 清理：快照是临时件，两个回收口——`purge_session_state`（会话删除即删本会话
  路径键）+ `spawn_tmp_sweep`（揭幕后后台清 mtime > 7 天的孤儿，不挂 dev-flag，
  只删 PF 自产文件）。任务被删后遗留的 `draft-N` 快照走后者。
- 已知边界：pi 装载期按 mcp.json `enabled` 过滤、本体无 CLI 开关，但
  adapter 的 `--mcp-config` 可做**会话级**开关面（实测，见 `pi-rpc.md`），
  所以默认不向用户项目写任何文件。未启用 adapter 时该旗标被忽略、内置 MCP
  仍只读全局 `enabled`；adapter 之外的额外源（~/.agents、mcp-adapter.json）
  里的 server 靠 `--exclude-tools` denylist 兼底；项目 `.pi/mcp.json` 里
  显式写死的条目合并在后（会盖过快照的 `disabled`）。
- 验证：**待 rebuild 复验**（遵 2026-12-01 禁编译令，本轮未跑 cargo）：
  ① 打开该 agent 任务详情，MCP 菜单应勾上 ghzw、头显示 1/2；
  ② 取消勾选 → 保存钮点亮 → 保存后重开仍为未勾；
  ③ 勾选/取消后再点「立即运行」，spawn 日志应出现「任务 MCP 会话快照：
     开 [ghzw] 关 [opengame]」；
  ④ 任务跑出来的会话里点 MCP 胶囊：应显示全清单（ghzw 已勾），而非
     「没有已配置的 MCP 服务器」；胶囊 `[n]` = 配方条数（不再是 0）；
     在该会话里取消勾选 → 只改该会话快照，下一轮发送前重绑。

## 待复验（2026-12-01 修复）——schedule_task 建的任务工具能力与承诺脱节（二段式改造）

- 现象：agent 经 schedule_task 建任务，prompt 承诺「可使用 web_search」
  等扩展工具；到点 spawn 后用不了——任务默认档 full 的 `--tools` 是注册
  级 allowlist（只点名内置 7 件），扩展文件虽挂上但扩展工具连注册都进
  不去；且 agent 不知道有哪些 ext/MCP 可选（工具面无清单、上下文不可
  前置），承诺与配置脱钩。
- 修法（用户拍板二段式）：工具面 `tools` 参数收敛为只有 `full+`
  一项（add 缺省即 full+，映射 spec 内部键 custom；其它档报错，面板
  UI 五档不动）。add 结果 `select` 字段回显候选（extensions = 全局启用
  集源串，mcp = 全局∪项目 enabled server 名）+ 引导文案；清单只在
  需要时进上下文（不前置、不占工具描述）。`update` 新增 `extensions`
  / `mcp` 字段二次选择（数组覆盖，[] = 空配方；mcp 名单校验全集 =
  `pi_link::mcp::load(project)`）。落盘：AgentSpec 新增 `mcp:`
  `Option<Vec<String>>`（serde default 存量兼容）；spawn 侧 task_mcp_servers
  非空名单外的 enabled server 用 `--exclude-tools mcp__<名>__*` 通配
  反向排除——**与 acp_delegate 段合并单参数**（pi cli args.js 的
  --exclude-tools 是 last-wins 赋值语义，重复 push 会覆盖前段）。
  schedule_task.ts 契约自检补 full+/select/extensions/mcp 断言。
- 验证：cargo check（pf-context/app）绿；pf-context lib 62 测试全过
  （含 domain tasks 14）；app 内嵌测试因开发中 exe 锁不可跑（本仓惯例，
  协议/领域测试在 pi-link/pf-context）；ts 契约断言 grep 验过。**真机
  待复验**：① schedule_task add agent 任务 → tool result 含 select
  清单（带 ext 包描述/mcp 描述）与引导；② update 传 extensions/mcp
  后到点 spawn，任务会话里扩展工具与名单内 MCP 工具可用、名单外 MCP
  工具不可见；③ 面板建的老任务（full 档）行为不变。

## 待复验（2026-12-01 修复）——任务页工具预设 pill 被会话运行态误拦（「运行中不能更换工具预设」）

- 现象：agent 运行中打开任务页，点指令区工具预设 pill（full∨）弹
  「运行中不能更换工具预设」，选不了——但那个 pill 管的是**任务 spec**，
  与正在跑的会话无关。
- 根因：任务页指令区 = 真 InputPanel 嵌入态（`input_area(task_form=true)`
  整链复用，靠参数分流）。分流清单漏了**门禁层**：显示端（pill 标签读
  `tasks.page`）、选中端（pill.rs 直写 `tasks.page.tools` 不走重绑链）、
  外门（`composer_bar` 实参任务页强传 `streaming=false` → pill 不置灰）
  都分流了，唯独点击 listener 内门直接读 `rt().agent_running` 拦+提示
  （bar/mod.rs）——外门任务页口径放行、内门会话口径拦截，自相矛盾。
  守卫前提（换预设 = kill+respawn 重绑会话进程）只对 InputPanel 成立，
  任务页碰不到在跑的进程。同款漏网：+ 钮的 `compacting` 静默守卫。
- 修法：bar/mod.rs 两处守卫加 `content_view != Tasks` 前提（口径同
  pill.rs 选中端）；`mc_set_tools_preset` 兜底守卫不动（会话链专用，
  任务页选中端直写不经过它）。模型/思考 pill 本无运行态守卫（实时
  RPC 语义），不受影响。
- 验证：cargo check -p app 绿；**真机待复验**：agent 运行中任务页
  切工具预设/模型/思考、点 + 钉菜单，均正常且不再弹锁定提示；会话侧
  InputPanel 运行中锁仍生效。

## 待复验（2026-12-01 修复）——046 任务页长指令把底部工具栏顶出视口

- 现象：agent 经 schedule_task 工具创建的任务（指令文本长），任务页表单
  打开后【指令】编辑器底部工具栏（+/full+/[5]/[0]/模型/思考 pills）不可
  见；短指令任务正常。截图复现两例（长指令 vs 正常任务）。
- 根因：任务页【指令】是真 InputPanel 嵌入态（工具栏有渲染），但编辑器
  容器只有 `min_h(160)`，vendored multi-line 的 AutoGrow 地板随内容增长
  （min 3 行 → max 10 行，高至 10×行高），胶囊被撑高——工具栏被挤到详情
  列滚动视口之外（列虽可滚，工具栏滚丢了，UX 不可接受）。
- 修法（定高，2026-12-01 用户令「textarea 默认高度就是设计高度，回车换
  行不得向下延伸」）：① vendored `InputState::set_auto_grow(min,max)` 运
  行时改行数边界（min==max 即定高地板）；② vendored `has_vertical_overflow`
  定高模式落回 bounds 实测比较（滚动条时机才对）；③ `ComposerInput`
  加 `fixed_height` + `set_fixed_height`（同步改行数字段，已建实体热更）
  + 编辑器 wrapper `h_full`（父链 definite 才能让 vendored 的
  height:100% 生效）；④ `input_area` 任务分支容器 `min_h(160)` 改
  `h(160)` + 每帧镜像 `set_fixed_height(task_form)`（实体共用一份，同值
  跳过分流）。高度链：容器 h(160) → 根拉伸 156 → wrapper h_full →
  GpInput height:100%=156 definite；地板 3×行高≤135（字号档 10–30）恒
  压得住；长文本组件内滚动，会话区行为不变。
- 验证：cargo check -p app 绿；**真机待复验**：长指令任务表单工具栏可见
  且编辑器内滚动、短任务外观不变、会话区编辑器仍自增高。

## 待复验（2026-12-18 修复）——问题卡/计划弹窗脱离会话窗口：切会话后浮层漂进新会话页

- 现象：ask_user_question 问题卡 / 计划审批弹窗（扩展阻塞弹窗同病）在屏时
  切换会话，浮层跟着渲染进新会话窗口；此时隔窗点批准/应答，命令路由到
  **新活跃会话的进程**（`ext_send` / `mc_plan_approve` 走 `self.rt()`）——
  错账。删除活跃会话时更糟：runtime 先摘出池再 `switch_to`，浮层直接漂进
  新建会话页。
- 根因：三浮层数据壳全挂 Chat 全局槽（`aux.ask` / `aux.ext_dialog`+waiting
  +sel_ix+双输入框 / `dlg.plan.approval`），渲染点却在各会话 chat-wrap——
  全局槽本应只镜像活跃会话，但没有换手机制。
- 修法（寄存/放回，非渲染门控）：`session::runtime::SessionOverlay` 寄存
  结构挂进 SessionRuntime；`switch_to` 收臂（`old != rt` 分支、composer
  镜像换手后）在屏浮层收进出场 runtime，空手切走不落寄存；放臂
  （active_key 换手后、尾部 ext_queue 兑现前）按原路放回——扩展件走
  `ext_enqueue`（ext_show 重布防 placeholder/prefill/Enter 链），ask 卡回灌
  other_text 到全局输入框，用户半截输入在 ext_show 清零语义之后回灌；
  `delete_session` 被删活跃会话的在屏浮层就地弃（进程死 handler 死，无泄漏）。
  验收表：`test/052-会话管理/052-浮层寄存-case.md`。
- 验证：cargo check -p app 绿（测试构建被运行中实例占用未跑全量，用户验收）。
  **真机待复验**：上表 11 条手工清单（跨会话漂移/半截输入回灌/隔窗应答路由/
  删除弃浮层/退役无幽灵弹窗）。

## 待复验（2026-11-30 修复）——更新扩展永远失败，toast 只见「pi {} 失败： {}」

- 现象：设置·扩展页 / 新会话页【更新全部】每次都失败，提示恒为字面量
  `pi {} 失败： {}`（占位符没被替换，真错误被吞）。
- 根因两层：① `extensions.pi_failed` 模板用 `{}` 空占位，而 `i18n::tf`
  只替换命名占位 `{cmd}`/`{err}`——错误文案永远原样吐出；② 真实失败：
  `pi update --extensions` 把全部过期包合成一条 `npm install a@latest
  b@latest …`，其中 pi-agent-browser-native 0.9.49 起声明 `os` 不含
  win32（上游弃 Windows），npm EBADPLATFORM 整批失败——只要这个包在列，「更新全部」永远全灭。
- 修法（082 v4）：① 模板改命名占位；② `mc_update_all_packages` 改逐包
  循环 `update --extension <src>`，单包失败不拖累其余，收尾发一条消息：
  部分失败报包名（新键 `extensions.updated_partial`），全灭带首包错误；
  ③ 新增 `compact_cli_err`：真因在 `npm error` 行（EBADPLATFORM 等不在
  末行），取 code 行 + 首条 notsup 行拼合、截 240 字符，`mc_cli_op` 共用；
  ④ 检测侧 v4.1：registry 裁剪文档每版本含 `os`，latest 平台不符 → 按
  `up_to_date` 安静处理不提示（`npm::os_compatible` 对齐 npm-install-checks，
  任一条目赞成即兼容），该包钉住旧版继续用、不再出现「永远有更新」。
- 验证：cargo test -p app 全绿（含 compact_cli_err 3 条 + os_compatible
  4 条新测试）。
  **真机待复验**：更新全部后其余扩展正常升级；pi-agent-browser-native
  不再出现在更新列表（v4.1 平台过滤），无需卸载。

## 待复验（2026-11-30 修复）——删除带子会话/脚本任务的会话整 app 消失（两连崩）：trash 在 UI 线程撞 COM apartment

- 现象：删除「有级联目标」的会话（子代理子会话或脚本任务产物非空）点确认后
  整 app 闪退；无级联目标的会话删除正常。`~/.pi-flash/logs/` 同签名 crash log
  ×2（16:27 / 18:34），正文只剩 `panic in a function that cannot unwind`
  ——原 panic 真实位置被同秒同名覆盖（见下）。Windows 事件日志 0xc0000409
  + 数据 7，faulting offset 两连崩完全一致（0x2cacdf4）。
- 根因：`73ec5e91`（今日级联删除）首次把 `trash::delete` 带上 **UI 线程**。
  UI 线程被 gpui `OleInitialize` 成 **STA**（platform.rs:93），而 Cargo.toml
  给 trash 定的是 `coinit_multithreaded`（后台池线程必须 MTA，见该注释）——
  trash 5.2.9 `ensure_com_initialized` 的 thread_local 首用在此线程跑
  `CoInitializeEx(MTA)` → **RPC_E_CHANGED_MODE (0x80010106)** → trash
  `panic!("Call to CoInitializeEx failed...")`（windows.rs:344）→ unwind 撞
  gpui WndProc `extern "system"` nounwind 边界 → Rust guard `panic_cannot_unwind`
  → abort。crash log 同秒双写（原 panic + 卫 panic）秒级文件名同名互相覆盖，
  原始位置丢失——崩溃日志文件名改带进程内 seq（`crash-<ts>-<pid>-<seq>.log`）。
- 定位手法（可复用，buglist 2026-10-17 条同款 + 增强）：CrashDumps 转储 + python
  `minidump` 库扫栈内存取全模块返回地址 + `pdb` crate 公共符号表（tmp/crash-1130/pdbtool）
  逐 RVA 解名；PDB 无私有符号时公共符号退化为「最近导出」需按邻域判读。
- 修法：`pool::open.rs::delete_session` 回收站搬运（子会话 + 脚本任务产物）移到
  gpui 后台池线程（`cx.background_executor().spawn`，与 052 自动清理同款通道，
  后台线程 COM 已是 MTA 不 panic）；`purge_session_state` 改回主线程、仅在
  trash 成功后执行（保住「trash 失败该子会话留在列表」旧语义）；主文件
  `remove_file` 本就无 COM 保持同步。
- 验证：cargo test -p pi-link 317 绿 / -p app 642 绿（含 crash log 同秒双写
  两份并存的回归锁）。**真机待复验**：删除「光计算」等带子会话的会话不再崩、
  子会话与产物进回收站。
- 备注：Nov 22 两条 `input/element.rs:936` char boundary 崩溃属另一族（gpui-component
  输入元素 seg 切片未过字符边界，11-19 已有两例同签名），未修，另行跟踪。

## 已修（2026-11-30，73ec5e91）——主会话删除不级联子代理子会话 / 自动清理误清在引用子会话

- 现象（用户问询确认现状）：① 手动删除主会话只删主文件，transcript 里
  引用的子代理子会话全部残留永无清理；② 自动清理按 mtime 全量扫 *.jsonl
  不分类型——pin 老主会话时其子会话会被先清掉（观察窗/续跑断链），
  Task 会话也被独立清。
- 根因：子代理委派事实不落盘（pi-flash-9eck），子会话 marker 无爹指针；
  删除链路从未建立「主→子」级联。
- 修法：① pi-link 新增 sessions/cascade.rs
  collect_subagent_session_files——主文件删除前原始 jsonl 行级扫
  "session_file" 字段（substring 预筛），归一后限定 sessions root 下
  .jsonl 且非主自身（防注入误删）；delete_session 接线：先扫后删，
  子会话 trash::delete 进回收站 + purge_session_state 摘台账。
  ② stale_session_files 收窄只选 SessionKind::User（Sub 随主生死，
  Task 归 046 域）；052 与 pool::delete_session 的台账清单抽
  purge_session_state 同源。
- 验证：cascade 收集（三源去重/噪声+root 外+非 jsonl 全滤/主文件缺失
  空返回）+ stale kind 过滤（User 入选/Sub/Task 跳过）新增 3 测；
  pi-link 313/313、app 645/645 全绿，check 零新增警告。设计取舍记录于
  docs/模块设计/052-会话管理.md「子代理子会话级联」节。

## 已修（2026-11-30，885d6ccd）——会话重开后子代理面板行标题变 call 号

- 现象：app 重启后载入会话，子代理面板历史行标题全变 `call_a05ff…`（实时
  路径同会话内显示正常，如「长跑数文档行数」）。
- 根因：快照重建 `reset_and_seed` 把 `label/profile` 硬写 `None`——面板行
  标题 label→profile→call_id 三级退回兜到 call 号；而 transcript 的 `agent`
  块里 **args 就在**（观察窗 `label_for_child` 重启后正是从 args 解析的）。
- 修法：`project_turn_agent_calls` 投影升级为 `AgentCallSeed`（id/tone/
  label/profile），块 args 同源提取（宽松解析，args_partial/非法 JSON →
  None，与实时 `SubagentLedger::start` 同口径）；`reset_and_seed` 落账；
  点阵投影只取 tone 零变化。
- 验证：`seed_picks_up_labels_from_call_args` 三态断言 + 点阵不受影响；
  app 全量 645/645 绿。真机：重启后历史行标题恢复 label/profile。

## 待复验（2026-11-30 修复）——人工打断子代理被报成「完成」：stopReason 不透传 aborted

- 现象：子代理面板【停止】掊掉长跑子代理后，面板行显示「完成 5s」、通知链报
  `stopReason: "completed"`，「结言」是它开工第一句话（截断前最后一段文本）——
  通知/面板/模型三方都无法区分「真跑完」和「被掊」（用户复现实证 sub-3）。
- 根因：pf-subagents 扩展 `backends/local.ts` `LocalChild.result()`：pi 的
  `session.abort()` **不会让 prompt() reject**（被掊的 run 正常收尾），于是
  `#failure` 为空、预算未超 → 落 completed 分支；停因真值只存在于
  `agent_settled {aborted}` 事件里，而 `#onEvent` 只消费 `message_end`。
- 修法：LocalChild 追踪中止态——① `#onEvent` 增消费 `agent_settled{aborted}`
  （真源）与 `agent_start`（新 run 清零，停因只描述最后一段 run）；② `interrupt()`
  先置位再 abort（不回事件的会话兑底）；③ `result()` 判定顺序 `#failure` →
  `#budget.exceeded`（max_turns 必须在前，否则预算自伤被误报成用户中断）→
  `#aborted` → completed。前后台两条交付路径都经 result()，一处修好两头受益；
  下游（面板橙点/Stopped 卡片/「was stopped before it finished」结言）本就支持
  aborted，零改动。
- 验证：`node --test test/local-provider.test.ts` 28/28 绿，新增 4 条（打断报
  aborted+descriptor phase=interrupted / 会话自报 aborted / 打断后续跑算完成 /
  max_turns 优先于 aborted）；扩展全量 191 条中 10 条失败系他人进行中的
  profile 文案工作（stash 验证 HEAD 同样失败）。**真机待复验**：面板停止 →
  行显「已打断」橙点、toast「子代理结束（aborted）」、结言带续跑提示。

## 待复验（2026-11-29 修复）——扩展更新提示永动：pi-agent-browser-native「更新全部」成功后提示又回来

- 现象：新会话页「扩展更新」卡恒亮（n=1）；点【更新全部(1)】报成功，重检后提示
  复现，无限循环。
- 根因：082 v2 检测与执行 registry 分叉。检测（ureq 直连）硬编码打
  registry.npmjs.org（latest 0.9.47 > 实装 0.9.46 → 提示）；执行（`pi update --extensions`
  → `npm install pkg@latest`）走用户 `.npmrc` 配置的 npmmirror（同步滞后 latest 仍 0.9.46
  → 原样重装、npm exit 0 → 报成功）；op 泵收尾重检 → 提示回归。npmjs 发新版但镜像滞后的
  整个窗口期内永动，普通用户无法用 `PI_FLASH_NPM_REGISTRY` 自救。
- 修法（082 v3）：检测 registry base 与执行侧 npm 同源——`PI_FLASH_NPM_REGISTRY` >
  `npm_config_registry`/`NPM_CONFIG_REGISTRY` env > `<pi-cli-cwd>/.npmrc` > `~/.npmrc`
  的裸 `registry=` > 默认 npmjs（`npm::resolve_registry_base`，纯函数拆 `resolve_registry_from`
  + `npmrc_pick` 供测）；鉴权仍不解析（私有源 401 → error 不进 UI，边界不变）。
- 验证：`cargo test -p app pi_extension_updates` 17/17 绿（含优先级/非法值/末尾斜杠/
  npmrc 注释-BOM-末条生效-scoped 不取 5 个新用例）；本机 `~/.npmrc` registry=npmmirror，
  解析后检测 base=镜像 → latest=实装 0.9.46 → 提示消失。**真机待复验**：新会话页不再
  出「扩展更新」卡；镜像同步 0.9.47 后提示出现且更新后消失。

## 待复验（2026-11-27 修复）——gpui 截断排版 run 边界错位：右键第一条会话详情卡即崩（六连崩）

- 现象：会话侧栏第一条（「认证都3天了…」）右键弹详情卡瞬间整 app 消失；
  其他会话右键正常。`~/.pi-flash/logs/` 同签名 crash log ×6（08:06–08:07），
  均为 `vendor\gpui\src\platform\windows\direct_write.rs:595:41: byte index
  122 is not a char boundary; it is inside '…' (bytes 120..123)`。
- 根因：与「第几条」无关，纯数据巧合。该会话标题 = pi preview 按 120 字节
  截断补 '…'（123 字节，'…' 占 120..123）。右键详情卡标题带
  `line_clamp(3)+text_ellipsis`（`psp_hover_card.rs`），走 vendor gpui
  `elements/text.rs` 的截断排版：测量闭包被 taffy 以不同可用宽度调多趟，
  而 `truncate_line` **原地改写** runs，runs 在闭包外只建一次——「第一趟
  窄宽截断（文本变 122 字节、runs=[122]）、第二趟不再截断（返回 123 字节
  原文，runs 还是 [122]）」→ direct_write 按 run.len 字节切片正切进
  '…' 中间 → panic。只有这条会话同时满足「标题宽度落在截断/不截断临界
  + 失效边界落多字节字符内」；纯 ASCII 标题踩中也不崩（静默错排）。
- 修法（beads pi-flash-t2hb，vendor 补丁登记见 `docs/agents/gpui.md` 版本
  要点节）：
  1. 根修 `vendor/gpui/src/elements/text.rs`：每趟测量重建 runs
     （`runs_template.clone()`，截断只污染本趟副本）；
  2. 兜底 `vendor/gpui/src/platform/windows/direct_write.rs`：layout_line
     两处 run 切片过新私有 `floor_char_boundary`（钳 len + 回退最近字符
     边界），同类错排降级不崩进程。
- 验证：`cargo test -p app --test vendor_text_boundary` 2/2 绿（事故原件
  123 字节 + run len 122/123/999 三变体直达切片点，修复前第一例即 panic）；
  `cargo check -p app` 过。**真机待复验**：右键那条会话不再崩、详情卡正常。

## 待复验（2026-11-23 修复）——046 任务页扩展清单不落任务 spec：勾到只剩 web-access 保存后，重开详情又变回全局 4 个

- 现象：任务页【指令】区把扩展勾到只剩 web-access 并保存，每次点开该任务
  详情，plug 计数回【4】（= 设置页全局启用的 4 个包）。
- 根因：任务页【指令】= 嵌入的真 InputPanel（2026-11-17 拍板），工具档/
  思考/模型三样菜单有 task_form 分支（写 tasks.page），**扩展这一路没有**
  ——`plugin_button` / `open_pi_extension_picker` / `apply_ext_selection` 全走
  `self.rt()`，读写的是背后那个会话 runtime 的 `ext_sources` +
  session-ext.json。`AgentSpec` 无扩展字段，spec 只存下 `tools=custom`；
  派发时 fresh runtime 回落全局启用集（run.rs 注「v1 不做每任务配方」）。
  副作用：在任务页勾扩展会静默改掉背后会话的扩展集。
- 修法（beads pi-flash-jt44）：
  1. `AgentSpec.extensions: Option<Vec<String>>`（`#[serde(default)]`：
     存量 spec = None 沿用全局启用集；Some = 每任务配方，空表合法；空串
     条目拒写）；
  2. `TaskPage` / `FormSnap` / `build_spec` 带清单（勾选即 dirty，保存钮
     亮）。任务页嵌入态 plug 按钮读表单档位 + 计数（`tasks::ext_count`，
     读启动缓存 `globals.packages`，零分配不走盘）；勾选面板种子 = 任务
     清单，写入 `tasks.page.extensions`，不碰会话 runtime / 台账；
  3. 派发 `dispatch_ext_sources`：Some = 任务清单 + 写台账 draft 键（bind
     迁会话键，任务会话日后再打开仍按当时配方挂载）；None = 全局启用集；
     两种都先清 draft 键残留（`draft-N` 序号跨实例复用，上一实例同名草稿
     的自选清单会被 `SessionRuntime::new` 当初始清单读入）；
  4. 自动化：`session.tools_preset` 任务页分支改写表单（原直调会改背后
     会话）；快照 `dialogs.tasks` 增 `tools/ext/ext_count`、
     `app.plugin_menu` 增 `count`。
- 验证：pf-context 61 / pi-link 300 / app（tasks+picker 过滤）27 全绿；
  pif-ui 隔离实例端到端（`test/046-自动任务/ui.md` 执行记录 10）：勾到
  只剩 web-access → 背后会话仍 4 条、不写台账 → 保存后库内
  `extensions=["npm:pi-web-access"]` → 新建再重选仍 1 → 旧格式 spec
  加载 = null / 4 → 重启后仍 1。**真机待复验**：任务实际运行时会话只挂
  web-access（本轮未触发真实运行，派发清单由单测固化）。
- 已知限制：勾选面板宇宙 = 全局 + **当前打开项目**的包（任务选了别的项目
  时，那个项目的项目级包不出现在面板）；修复前保存的存量任务扩展选择
  从未落库，需在任务页重勾一次并保存；台账不表达「显式空表」（任务再开
  的会话回落全局集，运行期以 spec 为准）。

## 待复验（2026-11-22 修复）——046 任务列表行尾动作钮显影失效：icon 恒不可见（tip/点击正常）

- 现象：hover 任务列表行，「立即运行」tip 正常弹出、22px 动作钮可点击
  （trash → 确认浮层 → 删除成功），但 play/eye-off/trash 三颗 icon 全程
  不渲染（pif-ui 多帧多坐标像素裁切确认）。
- 根因：`task_row_actions`（crates/app/src/tasks/view.rs）把 `.group(reveal)`
  与 `.group_hover(reveal)` 挂在同一 div；gpui paint 时
  `compute_style_internal`（div.rs:1798，查 GroupHitboxes）先于本元素自身
  `GroupHitboxes::push`（div.rs:1846）→ 自引用 group 查不到 hitbox，
  opacity(1) refinement 永不生效。settings agents 行同款显影正常，因其
  group 挂在祖先行容器（agents/view.rs:104/:131 两元素分离）。
- 修法：`.group("task-row-act-{def_id}")` 挪到 task_row 的 sidebar_item 行
  容器（when_some(select) 分支内），icons div 只留 group_hover。
- 验证：新实例复测 = hover 行三 icon 显影（▷/眼斜杠/垃圾桶像素裁切）+
  trash tip「移除」+ 删除链 defs=0；app 534 全绿。陷阱落
  `docs/agents/gpui.md`。

## 待复验（2026-11-15 修复）——轮末文件 chips 点击「读取失败 D:\softwares\...\文章/7 前沿论文\x.md」：相对路径接到安装目录 + 正反斜杠混写

- 根因：`turn_written_files`（messages/diff_view.rs）把 write/edit/apply_patch 工具参数
  里的相对路径 join 到 `std::env::current_dir()`——GUI 进程 cwd 是启动目录（安装包快捷
  方式 = `payload` 安装目录），不是会话项目目录；`Path::join` 又保留右参数原样正斜杠，
  `安装目录\文章/7 前沿论文\x.md` 混写形态直接进了 chips 存储、tab 身份与状态条
  （beads pi-flash-8db3）。
- 修法：`turn_written_files` 改收渲染层传入的 `SessionRuntime.cwd`（本会话项目目录，
  跨项目开历史会话也归位；`render_assistant_turn` 加 `turn_cwd` 参从 fn_bar 调用点下传）；
  解析结果与 `open_file_tab` 入口统一过 `workspace::normalize_seps`（Windows `/`→`\`，
  POSIX 原样——`\` 是合法文件名字符）。同类潜伏 bug：`plugin_ctx_json` 的 ctx.cwd 也用
  进程 cwd（契约 = 当前项目目录）→ beads pi-flash-fepy，090-4 闭环内修。
- 验证：app 524（+5 新单测：会话 cwd join 归一 / 绝对正斜杠归一 / 无 cwd 跳过 / 分隔符
  变体去重 / normalize_seps 分平台）+ pi-link 298 + pf-context 59 全绿。真机复验 = 打开
  历史会话点轮末文件 chip → 正常开进文件 tab，状态条不再出现安装目录前缀。

## 已验证（2026-11-10）——新会话手选模型，等待首轮响应期间胶囊跳回默认模型

- 根因：spawn 带 `--model` 用 `take()` 当下清掉 `pending_model`；pi 冷启动 1-3s 期间首个
  get_state 未到，胶囊标签链（pending → state → 默认）跌进默认再跳回（割裂）。
- 修法：spawn 读 `pending_model.clone()` 不 take；清账挪到首个 get_state 响应臂（state 即
  真值源，`--model` 解析失败回落默认时也不被旧手选遮蔽）。
- 验证：pif-ui 全流程 pill 恒为手选；`pending_model_tests` 3 例 + app 474 / pi-link 278 全绿。

## 待复验（2026-11-06 修复）——子代理 044-0 真机实测 B1-B5（代码 d5ecf742→ac33bdee，真机验收未做）

### 验收①：观察窗挤掉主会话，tab 栏找不回（464e1fa5 → 返工 aa637453）

- 根因：topbar 会话 tab 是固定单槽，open_session 的 switch_to 直接换槽内会话，旧会话无 tab
  可回；标题兜底「新会话」的根子 = 子会话被写进 last-open，启动恢复成子会话（父 catalog 无从解析）。
- 修法：子会话观察窗 = 自由区普通 tab（`PanelTab::Observer`，追加末尾、标题 = 任务名、× 可关、
  可拖拽/右键）；固定段恒一枚 primary 主会话 tab（最近激活的非 observer 会话）；observer 不写
  last-open + boot_target 过滤子会话恢复目标。
- 验证：面板行 → tab 区末尾新增任务名 tab，固定段主会话不动；互切无损；重启不落子会话。

> 取证环境：委派 explorer×4 复现；一次性脚本 `vendor/pi/tmp-repro{,2,3}.mjs`（探针，用完可删）；
> bd：pi-flash-3ghh / -es8m / -y26f / -g9pn / -mtc1。

### B1 行二统计只在 settle 后出现（pi-flash-y26f，d5ecf742）

- 根因：manager.ts watcher 守卫 `state !== "active"`，而运行期全在 settling 内，每轮上报被拦，
  usage 也只在 settle 落盘。
- 修法：守卫改 settled/failed 才拦；watch 通道升级 `ChildProgress{stats,usage}`（usage 随
  message_end 累计，settle 的 result.usage 同口径）。
- 验证：委派 ≥2 轮任务，第 1 轮结束 1s 内行二出轮次/发言/工具/token。

### B2 运行中面板行不可点击打开子会话（pi-flash-3ghh，d1172ea9）

- 根因：descriptor.sessionFile 只在 #settle 回写，in-flight 条目无 sessionFile。
- 修法：prepare 返回即回写 session_file()（accept 失败的 failed descriptor 同样带）。
- 验证：运行中点行 → 只读观察窗且随子会话追加刷新。

### B3 并发满即拒的第 4 个委派完全不可见（pi-flash-g9pn，2e33cc2f）

- 根因：CAPACITY_REACHED 满即拒不排队；被拒调用无 descriptor；PF 把 tool_execution_update
  整体丢弃（WireEvent 空臂），onUpdate 分片到不了 UI。
- 修法：失败路径先发 onUpdate(failed, error_code) 再返回 failure（details snake_case）；PF
  接收 agent 工具 partialResult.details 合入 ToolCall 块；工具描述注容量上限+「等槽位释放
  重派」引导；被拒委派也落 failed descriptor（面板红行 + 内联分码）。
- 验证：并发 3 派 4，第 4 条立即在转录与面板显 [失败]+CAPACITY_REACHED；槽位释放后补派可见。

### B4 面板头部合计时长与行时长矛盾（pi-flash-mtc1，61cc503a）

- 根因：头部用 stale 的 updatedAt−startedAt，行用 live now−startedAt，两套口径。
- 修法：`row_secs` 唯一口径函数（运行中 live / 终态 updatedAt），头部与行同走。
- 验证：运行中合计 ≥ 最大单行且随 tick 增长。

### B5 会话流 compact 卡状态点恒绿（pi-flash-es8m，ac33bdee）

- 根因：render_subagent_card 的 done 条件把「结果未到」也算 done。
- 修法：done = result 到且 stopReason==completed；其余非终态黄 spin；中止/轮次用尽橙点；
  失败红点+分码（B3② 分片即时上卡）。
- 验证：派出即黄 spin，settle 后才变绿/红/橙。

### 信息项（非 bug）

- 内置组只见 2 枚 / explorer 带「覆盖内置」：用户 `~/.pi/agent/agents/explorer.md` 同名自定义
  覆盖内置（by design），删自定义文件即恢复。
- 「看不到 subagent 工作内容」：compact 卡按 044-0 设计不带 prompt/正文；检视 = 面板行点开子会话（B2）。
- 只读观察窗外部追加跟随（~3s）依赖 B2，随本轮一并复验。

## 待复验（2026-11-07 修复）——验收⑥导航第三行/悬浮菜单哑火：descriptor 丢 parentToolCallId（fcf1a069）

- 根因：扩展 `DelegationContext` 收了 `parentToolCallId` 但 `manager.start` 没传、
  `SubagentRequest` 类型上无此字段 → descriptor 落盘即缺，宿主按轮归组无钥匙可用，第三行/菜单
  恒空。PF 侧接线核验完整，锅在扩展。
- 修法：types.ts +字段 → tool.ts 透传 → manager.ts 两处 createDescriptor（含 B3③ 满拒）带上；
  npm test 114 绿（含成功/满拒回归）。
- 老会话不可追溯：修复前落盘的 descriptor 已缺字段，JSONL 只追加——老会话第三行/菜单永不出现，
  属数据现实非 bug。
- 验证：重启 PF → 新派一轮（≥1 个 agent 工具调用）→ 轮卡出第三行 `[bot] ●●●`（完成青/异常红/
  运行 accent），hover 弹 400px 扩展菜单；断言用 `pif-ui snapshot dialogs` 的
  `subagent_panel.turns`。

## 已修（0.4.1 复盘，2026-11-03）——0.4.0 发布包缺子代理扩展

- 根因：f848fdfa 把内置子代理扩展改名 `pi-subagents` → `pf-subagents`（避 pi 市场同名），
  release.sh 随包分发段未同步，`-d` 探测旧名不中，打警告照常出包。
- 修法：release.sh 三处同步（91feed63）；0.4.1 包内 `extensions/pf-subagents/src/index.ts` 在位。
- 0.4.0 已发布资产不可改（RELEASE.md §0.4），受影响用户升级 0.4.1 即得。

## 已修（0.4.0 发版测试，2026-11-03）——微信插件「绑定后重启即哑」：台账挂载路径卡在旧版本目录

- 根因：绑定微信时把 `pi_extensions` 绝对路径写进会话台账，而市场布局含版本目录
  （`plugins/<pkg>/<ver>/pi/index.mjs`）；插件升级清掉旧版本目录后，重启恢复把死路径当 `-e`
  传给 pi，pi 加载失败即退出 → ext 无处安身，微信发消息无响应。
- 修法：`pi_link::session_ext::resolve_sources`（版本层重定位 / 死条目摘除 / 去重，非插件包
  路径原样保留）+ 首次自愈回写；消费点全过闸（SessionRuntime::new / spawn / 
  plugin_attach_pi_exts / has_live_service 抹版本段 / 005 预热判据）。见 90-4 §9。
- 验证：`resolve_mount` 5 例 + `has_live_service_tests` 4 例；真机——台账还原 0.1.4 死路径后
  启动自愈成 0.2.0，pi 存活、`svc_log` 出 boot、`notice_log` 补「已连接」。
- 已知边界（by design）：服务生命期 = 绑定会话进程生命期（005 定案不保活）；重启后需先打开
  绑定会话 ext 才起。打破需「绑定会话后台常驻」策略，待拍板。

## 已修（2026-11-02 晚）——新会话模型列表点行不出 ✓ / pi 死后选不中、发送转圈

- 根因：① 退出臂不清 `agent.session`，SetModel 写进死管道且 `ensure_spawned` 不重 spawn；
  ② ✓ 只读 `state.model`，草稿/死进程只记 `pending_model`。外因 = 下一条（1.5.0 拒载残缺 cost）。
- 修法：退出臂 `agent.session = None`；✓ / pill / snapshot 统一 pending → state → 兜底链；
  新 op `model.pick` + dialogs 面 `model_current_ref` 供断言。
- 验证：`test/042-1/picker-current/run.sh` 13/13；真机点行出 ✓、转圈会话重开可发。

## 已修（2026-11-02 晚）——发送空转 / 模型列表选不中：models.json 残缺 cost 让 pi 整份拒载

- 根因：pi 的 cost 是 `ModelCostSchema` 四键全必填（只有 modelOverrides 是 Partial）；【自动
  填参】只写目录给的键，models.dev 多数条目无缓存价 → 落成 `{input, output}` → pi 对整份
  models.json 报 schema 错丢弃 → 自定义商全消失、`--model` 退出、会话转圈；PF validate 只查
  值是数字不查键，放行了。
- 修法：`models_json::complete_cost`（四键补 0，已有值不动）填参落盘前调；`ensure_model_defaults`
  normalize 补齐；validate 四键必在（最后一道闸）；`models_json::repair` + `mj_repair_models_json`
  启动/设置页对存量自愈（有改动才写）；pi 退出时 stderr 末行挂进 status。
- 验证：单测 `partial_cost_is_completed_and_rejected_until_repaired`；run.sh CASE10 33/33；
  真机重启即自愈、MY-GLM 可选、发送有回复。

## 已修（0.3.2 发版后，2026-11-02）——自定义商勾选的探测模型对话出错 + 详情页只读

- 根因：253ca038 给 `mj_materialize_selection` 加「仓命中 → 原样复制」分支提前返回，没走
  `upsert_provider + save`；探测拉到的模型必在仓里 → 勾选只改内存，models.json 永远没有它 →
  pi 不认识（对话出错）、详情页落只读覆盖视图。验收能过是当时账本模型由旧路径写入，发版后新建
  商必踩。
- 修法：纯变换下沉 `pi_link::models_json::materialize_model`（单一出口，3 单测）；详情页一律
  可编辑——仓有账无的模型以「追加槽 + 仓定义预填」草稿打开，保存只进仓；装载时
  `mj_reconcile_custom_selection` 对账补物化（仅显式勾选，all_enabled 零写盘）；探测解析补
  max_output_tokens/input_modalities/effort + 仓 merge 字段级补缺。
- 验证：`test/042-1/custom-model-materialize/run.sh` 27 断言；CASE11 真端点；真机 myds 自愈、
  对话成功、详情页可编辑。

## 待复验（0.3.2 验收）——设置-模型上组混入已删除的测试商 ds/glm，重启后又消失

- 根因：测试商从 models.json 删除后条目仍留在 `catalog-cache.json`，`merge_models` 并集永不
  淘汰；「不在注册表 ∧ 不在 models.json」落进 `sidebar_providers` 扩展兜底桶 → 上组恒入列；
  `catalog_for` 实时槽优先，所以答复前显示、答复后隐藏（"重启消失"只是时序，缓存里还在）。
- 修法：`Globals.catalog_provisional`（种子期标记）；首个 Models 事件先 `purge_ghosts`（删既
  不在实时答复、也不在 models.json ∪ registry 的条目）再并集，有删除即回写自愈。不动缓存
  格式与归属三分法。
- 验证：单测 `purge_ghosts_drops_only_unbacked_providers`；手工——启动后开一个会话，
  catalog-cache 不含 ds/glm，上组无二者、dds 在分隔线下、freeflow 在上组。
- 【2026-12-10 废除】该机制拿首条会话答复当全量真值清洗缓存，误杀扩展注册商
  （freeflow 全局停用期首答复不挂它 → 30 条缓存模型被清 → 冷启动设置页永久失去）。
  职责移交启动期扩展 sweep（`spawn_ext_catalog_sweep` → `replace_ext_provider_entries`），
  0.3.2 幽灵场景由 sweep 快照收敛覆盖，见 010-启动.md §2。

## 2026-12-10——freeflow 插件不生效（设置-模型页无该商）✅ 修复

- 根因链：`settings.json` packages 里 `npm:pi-freeflow` 处于停用形态（对象、资源四数组
  全空）→ 所有新会话不装载 → 无实时答复供给；缓存残留又被首个答复 `purge_ghosts`
  （局部真值清洗）清掉 → 磁盘/缓存/会话三处皆无 → 启动后设置-模型页无 freeflow。
  purge 是放大器非源头，但其设计前提（任意首答复 = 全量真相）本身错误，整体废除。
- 修法：①废除 `purge_ghosts` + `catalog_provisional`（会话答复只增不删）；②启动期
  扩展 sweep（隐藏 pi 进程挂全部启用全局包，答复 = 扩展商条目全量真值：并入 + 收敛
  扩展商桶 + 回写 + 刷新）；③用户侧恢复包启用（设置-Pi 扩展开关）。
- 验证：单测 `replace_ext_entries_sweep_reply_is_whole_truth` / `replace_ext_entries_empty_reply_purges_ext_bucket`
- 二次修复（bb093e42 后真机仍无 freeflow）：sweep 进程未带 `-ne` → pi 默认还装载
  agent 目录自动发现扩展，pi-web-access 同名工具双份冲突 → pi fatal exit → 15s 超时
  FAILED。修：sweep args 加 `-ne`（token_probe 同款隔离装载），deadline 15s→25s
  （实测 6 包装载 ~14s）。探针 + 真机双验：~14s 后 freeflow 出现 ✅
  （0.3.2 幽灵场景入列回归）；真机——重启不开会话设置页 freeflow 在，停用包重启后消失。

## 结构债务（0.3.2 口径复核放行）——check_arch 行数红线 5 处超线 ✅ 已偿清

- 债务：0.3.1→0.3.2 期间 settings/custom_models.rs（651→2017 行）、settings/models.rs
  （1483→1842）与 pf_plugin 两函数（parse_manifest 384 / render_node_inner 307 /
  mj_model_modal_overlay 315）超当时红线（文件 1500 / fn 300），所有者 2026-11-02 放行发版、
  发后偿还。
- 偿清：2026-11 vh67 收官，基线人工重写归零（FILE×0 + FN×0，commit 407712cf）；现红线已收紧为
  文件 1000 / fn 400（023ba6de）。

## 已验证——新建 Provider 弹窗偶发「读取注册表」几十秒

- 根因：弹窗缓存未命中时起一次性 node dump，脚本尾 `listCredentials()` 走默认 AuthStorage，
  撞 `auth.json.lock` 孤儿锁等满 SDK staleMs 30s（干净 1.78s / 有锁 30.8s）；修一次后缓存落盘
  故「偶发」。
- 修法：DUMP_SCRIPT 传只读 `ReadOnlyAuthStorage`（裸读 auth.json 零锁，dump 只消费
  providerId→type 元数据）。
- 验证：30.8s → 2.1s，42 providers / 1599 models / 4 凭据无损；陷阱记 `pi-rpc.md`。

## 已验证——「🔌 MCP: 1 server enabled」反复出现在 PF 发往微信的消息里

- 根因：pi 冷启动把横幅作为独立 assistant 消息发进 RPC 流；泄漏进程跑的是横幅过滤入库之前的
  旧构建（TextEnd 过滤与 flush 行剔除两道防线都不在）。
- 修法（第三道总闸）：`RemoteControl::send`（微信出站唯一内容出口）对「整条消息即横幅」拦一道
  （单行 + 含 mcp:/server + enabled 收尾，先剥 ANSI），命中即内部消化；多行聊 MCP 的真回复不误杀。
- 验证：回归 `send_gate_swallows_pure_banner_messages`（实抓文案 + 变体 + 反例）。
- ⚠️ 遗留（未定位）：同批 dump 显示同文偶发双发（seq 相邻重复），非横幅专属，疑双 flush 或
  重复喂入，另开任务排查。

## 待复验——跨项目开文件顶掉活跃会话：switch_project 新增「进行中会话保留」

- 根因：`sync_tree_to_file` 走完整 switch_project（树定位刚需），尾部「新项目无 last-open 就
  new_session」把进行中对话顶出会话标签。
- 修法：无 last-open 时当前会话进行中（已绑会话文件、非空白草稿）则原地保留，只有空白草稿才落新。
- 验证：app 398 + pi-link 197 全绿。待手工：聊天中开别项目文件 → 树定位新项目、标签仍是原对话；
  新项目有 last-open 照旧恢复；psp ＋ 新建会话不受影响。

## 待复验——微信 Bot 开关/扫码成功后主进程卡死最长 90 秒

- 根因：`Transport::drop` 逐个 join 线程，poll 线程大概率阻塞在 getupdates 的 90s 服务端挂住
  里（POLL_TIMEOUT=90s）；触发 = 关开关与扫码后泵检测 token 变化（UI 线程 200ms 一拍）。
- 修法：drop 改「置 stop + detach」，UI 不等在途长轮询；游标未 ack 下个轮询者重收这批（重复
  而非丢失）；token 变化的 state 读按 1s 节流。
- 验证：wxprobe 117 / app 383 全绿。待真机：扫码瞬间与关开关不冻结；关后 90s 内重开不丢消息。

## 待复验——微信 Bot 出站「受理不投递」：client_id 固定复用被 iLink 去重吞掉

- 根因：`sendmessage` 的 client_id 协议要求每条消息唯一，PF 用 state 里写死的稳定实例 id 长期
  复用 → iLink 受理（返回新 message_id）但不投递；此前「拿到 message_id = 出站已通」是误判，
  那只是受理回执。
- 修法：`poller::send_text` 内部拼 `{client_id}-{millis}-{seq}`。
- 验证：固定 id 不达 / 唯一 id 送达对照实验 + 用户真机确认全部连通；wxprobe 115 全绿。

## 待复验——启动卡死数秒：内层 wasm 插件验签把编译放在主线程

- 根因：`spawn_plugin_scan` 只把清单扫描放后台，`PluginInstance::load` + init 在主线程
  `this.update` 闭包跑 cranelift 全量编译（4.6MB 组件 debug 实测 7.2s，且每插件各建 Engine）。
- 修法：清单扫描后台落位（JS 插件立即可见）；wasm 编译等 `pool.booted` 后交 background_executor，
  结果回主线程只写状态栏；proof 钩子 thread_local → 进程级 RwLock，Engine 进程内共享；新增
  `load_cached`（产物按 wasm sha256 落 cache，原子写留最近 8 份，命中 deserialize+instantiate，
  失配自动重编）。每次启动仍真跑 init 验签门。
- 验证：冷 9.24s(debug) / 0.62s(release) → 热 7–10ms。待真机：启动到可操作无停顿；验签结论
  一律不展示（只进 stderr）。

## 待复验——微信 Bot 回复石沉大海：出站只认桌面选中态 + 投递静默丢 + 横幅泄漏

- 根因三层：① 出站门只认 is_active（桌面选中态），入站固定投 wx_session → 桌面一切换，回复
  永远进不了微信缓冲；② 目标会话没打开（重启后 runtime 不存在）时自愈落空即丢；③ pi 启动
  横幅（带 ANSI）从 assistant 通道混进回复缓冲。
- 修法：出站门对齐入端口径（is_active || wx_session）+ buf_key 双源防串线；轮末冲刷改看缓冲
  来源运行态；`open_session_detached` 后台唤醒（不动桌面注意力）再投递，失败必有微信回执
  （RemoteSend 三态，排队不报错）；出站门只在 agent_running 轮内转发。
- 验证：app 383 全绿（含换源冲刷断言）。待用户：多项目连发每条收到回复、无横幅碎片；切桌面
  项目不影响微信线；异常时 `PI_FLASH_RPC_LOG=1` 抓。

## 待复验——微信 Bot「渠道运行中、扫码成功」却收不到任何消息

- 根因三层：渠道在扫码前被拉起 → 轮询线程一次性捕获旧 bot token（重扫码使旧会话失效，
  getupdates 全 `errcode:-14`）；pump 见渠道活着就跳过装新 token；扫码成功分支不清
  buf/chat_id/user_id/context_token，state 游标嵌旧 bot，重启也救不回。三重不可见（Err 分支
  吞错、面板只看 transport.is_some、传输层失败不落 dump）。
- 修法：扫码成功即 reset_session_fields；QR Done 时 force_restart_if_token_changed（运行中
  token ≠ state 现值则重拉）；`Transport.last_poll_error` 上面板「最近错误」+ warn_once。
  顺手：出站剥 ANSI；wire.rs 扩展名比对 bug（`Path::extension()` 对 `"res.txt"` 永不命中）
  改按文件名后缀。
- 验证：wxprobe 115 / app 382 / pi-link 185 全绿。待用户：更新后重新扫码一次（清磁盘残留旧
  游标）应恢复响应。

## 待复验——固定到任务栏的图标，更新一次就点不开

- 根因：pin 的 lnk 记固定那一刻窗口进程的 exe 绝对路径，而 081 启动链让窗口常年运行在
  `payload-<版本>\pi-flash.exe`；更新落位后 cleanup_older 删旧目录 → pin 目标消失。
- 修法：`services/win_pin.rs` Chrome 三件套——① 开窗前设进程级 AUMID `dev.piflash.app`；
  ② 开始菜单建同 AUMID 稳定入口 lnk → `payload\pi-flash.exe`；③ 启动后台自愈改写在版化载荷
  目录上的坏 pin。
- 验证：`shortcut_roundtrip_with_aumid`（真 COM）+ `pin_matching_scope`（只碰版本化载荷目录
  的 pin，稳定入口/开发 exe/别人的 lnk 不动）；updater 16 测全绿。

## 待复验——思考中插话，整屏消息落到屏幕下半部分

- 根因：打断投递写成无条件 `pager.release()`——钉顶期退役 = 摘掉整屏垫片，`layout_items`
  覆盖条件立刻成立，Bottom 胶水把整块短内容拽到屏底。
- 修法：打断只退役跟尾期锚点（新 `ChatList::release_if_following`）；钉顶期保留锚点，插话追加
  在当前屏内内容之后，长过一屏再交还胶水。
- 验证：`interrupt_while_pinned_keeps_position` + `steer_while_pinned_keeps_anchor`；app 324 全绿。

## 待复验——展开文件夹卡几秒（真凶：git status 无 pathspec 扫整仓 270 万条）

- 根因三层：`git status -uall` 无 pathspec，子目录项目也扫整仓（270 万条 / 414MB / 99.9s）；
  点击文件夹在 UI 线程同步 rebuild_tree（flatten 270 万条下限 7.5s）→ 冻结；porcelain 路径是
  仓库根相对，`cwd.join()` 拼成假路径（徽标失效 + 34 万假祖先目录）；`-z` rename 按 TAB 切
  永不命中。
- 修法（services/git.rs）：status/numstat 加 `-- .` 钉 cwd（99.9s → 0.095s）；rev-parse 定根后
  重定基到 cwd；rename/copy 消费第二条 NUL。行为变化（有意）：文件树/git 面板只显示项目内变更。
- 验证：status_tests 5 例 + app 311+7 / pi-link 166 全绿。跟进项入 bd（在途扫描无取消、flatten
  map 每击重建、load_project_files 死代码、子目录无分支）。
- 备注：测试并发裸 spawn git 撞 0xC0000142，复用 `git_cmd`（CREATE_NO_WINDOW），坑记
  engineering.md。

## 待复验——树/标签切项目后发消息，会话落在旧项目、列表上「消失」

- 根因（双语义分叉）：界面处处显示 ws.cwd，composer 发送却跟 pool.active_key 的 runtime cwd；
  切项目「只改 cwd 不动活跃会话」→ 旧项目草稿继续接收发送 → 新会话绑到旧项目，四个查找去处
  全落空 → 列表隐形。
- 修法（定案「cwd 就是活跃项目，不存在两个语义」）：sync_tree_to_file / tree_proj_menu_pick
  改走完整 switch_project，废除「活跃会话不动」，内容视图保存/恢复；曾加的 send 门（cwd 不一致
  重落草稿）确认是第二语义残渣，已删。
- 验证：app 300 + pi-link 146 全绿；pif-ui 双路径断言（B 中开 A 文件 → cwd=A、view=file 保持；
  树下拉切 B → cwd=B、活跃 draft=B）。

## 待复验——pin/布局/项目记忆集体失忆（真凶：测试夹具写穿真实配置）

- 根因：`purge_app_paths_in_map` 注释写「纯内核」却在 removed>0 时调全局 set_memory；不带
  PI_FLASH_DIR 裸跑 `cargo test -p app` 时夹具 map 整表写进真实 workspace.json（冲掉
  __pins/__last/__ui/__window），后续 save_tree_state 再 merge，每次裸跑复发。
- 修法：内核真纯化（只改传入 map），`purge_app_install_memory` 在 removed>0 时才 set_memory。
- 验证：app 300 全绿。被冲掉的 pins 无备份（原子写 tmp+rename）救不回。

## 已修（2026-10-20）——「重复发送」复发：停止按钮不撤回已排队消息

- 根因：pi 的 Abort 只掐当前 run 不清 followUp/steering 队列；停止后消息留在队列，下一条跑完
  时被 drain 当新轮执行。pi 自带 clear_queue RPC，PF 从未调用，queue_update 事件也被忽略。
- 修法：① pi-link 新增 `Command::ClearQueue`；② abort_stream 后配对发 clear_queue（删乐观气泡
  + 摘 pending_echoes + 原文回填输入框 `SessionEvent::RecallInput`，pi-web parity）；③ 微信
  /停止 同口径；④ queue_update 拆 typed 事件，状态行显示「已排队 N 条」。
- 验证：pi-link 181 全绿；验收交用户。

## 已修（2026-10-17）——agent 工作时排队发送的内容隔几分钟「重复发送」

- 根因：RPC follow_up 不校验 isStreaming；PF 本地猜 agent_running，猜「在跑」而 pi 恰好收尾
  时消息入到空闲 agent 的队列，无人消费，下轮 prompt 跑完才被 drain 冲出。
- 修法（pi-web parity）：`Command::Prompt` 增 `streaming_behavior`（followUp/steer）——排队与
  否由 pi 以自身 isStreaming 原子判定，失败方向安全；笔记归档 `pi-rpc.md`。

## 待复验——切项目后点「＋ 新建会话」直接崩（进程消失）

- 根因：① switch_project 自抄换 cwd 重挂流程，漏刷 Pin 收藏夹（按项目存，只有 remount_workspace
  刷）→ flatten_pins 对旧 pins `strip_prefix().unwrap()` panic，落在鼠标事件回调（不可 unwind）
  → 进程 abort；② is_abs_path_ignored 的 Some 分支比 RepoExclude 分支少一句归属检查。
- 修法：switch_project 改调 remount_workspace（与池命中同一条）；Some 分支补齐跨 base 交上一层。
- 验证：`flatten_pins_survives_out_of_project_pin`（两向锁）+ app 296 / pi-link 142 全绿；pif-ui
  走原崩溃序列零 panic。
- 定位手法（可复用）：Windows 事件日志 0xc0000409 + 数据 7 = panic 撞不可 unwind 边界（栈溢出
  是 0xc00000fd）；`%LOCALAPPDATA%\CrashDumps` 转储 + pdbtool（pdb crate）翻函数名；按栈上
  panic 字面量用 debug 构建复现拿行号。

## 待复验——每次启动都从 payload 目录启动（未注册的安装目录常驻项目列表）

- 根因三层：交接 spawn 不设 cwd → 子进程继承老 payload 目录；exe 目录探针只认「cwd == exe
  目录」，新 exe 在 payload-<版本> 不命中 → 老 payload 被当用户项目 + 经 set_last_open 写脏
  __last（自我延续）；projects.rs::purge_app_paths 写了没人调，存量不洗。
- 修法：交接 spawn 在「cwd == 自己 exe 目录」（双击签名）时显式给 current_dir（终端/薄壳场景
  保持继承）；新纯函数 `workspace::cwd_inside_install_root`（安装根内一律按 exe 目录处理，
  PI_FLASH_CWD 显式指定不参与放宽）；boot 第一步洗注册表；set_last_open 等四个写入口拒记安装
  根内路径。顺带：cleanup 测试版本写死 0.1.11 改相对 current_version() 推导。
- 验证：app 295 + pi-link 142 全绿。待真机：双击老 payload 交接后落上次工作区、项目列表无
  payload 条目。

## 待复验——用户消息鼠标穿透（滚轮同帧连动会话列表）

- 根因：v63-3 为修操作栏悬停删掉用户气泡 occlude()；gpui 滚轮派发给所有命中 hitbox（含祖先）
  → 长用户气泡内滚时气泡与外层会话列表同帧同滚。
- 修法：turn.rs ububble 挂 on_scroll_wheel 边界拦截（滚动前已在对应边界才放行外层；未溢出恒
  放行）。gpui 坑（详见 gpui.md）：offset 域 [-max, 0]；同 div 内滚动 handler 注册晚于自定义
  listener 且 bubble 相位逆序 → 判边界须减回本次 delta（EPS 1px）。
- 验证：app 293 全绿。待真机：滚长用户气泡，气泡独滚、到边界再滚一档列表接续。

## 待复验——editor 点击可见行，该行瞬移屏幕底部

- 根因（vendor input/state.rs）：滚轮路径钳 scroll_size（含垫底允许 overscroll），点击 →
  move_to → scroll_to 在光标已完整可见时仍无条件把 offset 重钳回纯内容范围并写
  deferred_scroll_offset → 停在垫底区的滚动位被拽回内容底。
- 修法：内容钳制收进上下两支越界分支（只作用于「解」）；函数尾只在 scroll_offset 变化才写
  deferred + notify——可见时滚动位一字节不动。

## 待复验——editor 打开 minified js 卡到死（单行 94 万字符）

- 根因（vendor，两条都在每帧路径）：① highlight_lines 按逻辑行取整行送 SyntaxHighlighter::
  styles → 94 万字符 ~20 万 capture 进 unique_styles 二重扫；② layout_lines 对可见行全部软
  换行段逐段 shape_line + 物化整段 String（~6000 段 / 941KB 每帧）。
- 修法（视口字节窗）：prepaint 按段 y 算与视口相交的字节窗（上下各留 2 行），highlight_lines
  逐行查询先与窗求交，layout_lines 窗外段垫等 len 空 ShapedLine（段数/字节 len/y 槽位全保留），
  paint 跳空 text 段。
- 回归（首轮实测抓到）：窗裁剪后样式区间不再从可见文本 0 起连续平铺，消费端按顺序吃 run.len
  不读 range.start → 边界整体错位，开 py 崩 char boundary（纯 ASCII 只是悄悄错位）。修法：窗前/
  窗后各补默认样式 filler 恢复平铺不变式（同时纠正滚动后高亮整体错位的暗病）。顺带钳
  calculate_visible_range 非等高路径初始值（软换行行数当逻辑行号，pagedown 到深处 panic）。
- 验证：稳态 app.info 45-70ms（修复前分钟级假死）；94 万字符行整屏换行 + 高亮正常；pagedown×45
  /方向键/六文件连开全程存活。已知边界：超长行内打字仍整行 rewrap（~0.1-0.5s/键）；首开全量
  wrap + parse 一次 1-2s（debug）。

## 待复验——外部改动不同步：cwd 外文件根本没挂监听

- 根因：attach_fs_watch 只递归 watch cwd——工作区外打开的文件（Obsidian 库、pick_open_files、
  远程 FILE_OPEN）从未被监听。
- 修法（对齐 Zed single-file worktree）：watcher::watch_dir（非递归）+ retain_file_watches 为
  cwd 外打开文件按父目录挂监听（共享同一 fs 信号通道），打开/关闭/切项目后重算；目录级信号统一
  交 check_external_file_changes 按 (mtime,len) 复查。顺带对齐 zed 两语义：vendored
  `InputState::reload_value`（整文换新保留光标偏移与滚动）；markdown 预览块数变化记锚还原，有
  未保存修改时预览取缓冲区文本。
- 验证：app 181 全绿 + pif-ui 隔离实例（外部写 → watch_roots 命中同步；脏缓冲 + 外部写 →
  conflict="Changed" 两按钮；file.reload 后清；预览显本地缓冲；删文件 → Deleted）。待真机：
  Obsidian 改文件自动跟随，源码态光标与阅读滚动保留。

## 待复验——023 fileView：面包屑 `D:\` 拆两段 + 预览/编辑器都不自动回行

- 根因：① Windows 上 Prefix("D:") 与 RootDir 是两个组件 → 两段 crumb，且累积路径固定从
  chat.cwd join → 工作区外文件每段拼成假路径，面包屑兄弟文件菜单指向错目录；② 预览内容段
  flex_span 的自动最小尺寸 = min-content（gpui 在 MinContent 下 wrap_width=None）→ 正文永远
  拿不到可用宽；③ ensure_file_editor 显式 soft_wrap(false)。
- 修法：抽 `content::breadcrumb_segments(cwd, path)`——前缀组件与紧随 RootDir 合成一段，累积
  路径真累积（渲染与自动化快照共用）；内容段 `.min_w(px(0.))`；编辑器 soft_wrap(true)。取舍：
  全部语言开 soft wrap，超长单行慢一点换可读性。
- 验证：app 179 全绿 + 3 条分段单测 + pif-ui 快照与截图（源码/预览都折行）。

## 待复验——新会话页「模型 ∨」弹窗列表空（no models match）

- 根因：`Chat::filtered_models` 直读 models_by_cwd（unwrap_or(&[]) 无回落），目录口径早已改成
  「进程答案优先、回落全局清单」的 `Chat::catalog_for`，只此弹窗漏改；触发 = 该 cwd 无活进程
  答过 get_available_models（切项目建惰性无进程草稿，借不到 runtime 就什么都不发，设计如此）。
- 修法：改走 catalog_for 与其余入口同源。顺带补自动化口 `model.picker_open` + dialogs 面
  `model_rows`（此前零自动化入口故漏测）。
- 验证：pif-ui 对拍——根因版 0 行 / 修复版 5 行。

## 待复验——文件树 / 设置·可用模型列表「滚不动」

- 根因：`ui::vlist` 每帧 `UniformListScrollHandle::new()`。gpui 契约是句柄存在视图里、滚动位
  在句柄内部——每帧新建 = 滚轮写进已丢弃句柄 → 下一帧以 0 重画（thumb 永远钉顶端）。三个
  调用点同源全中。
- 修法：句柄表收进 vlist——`scroll_handle(id)` 按 id 复用（thread_local HashMap；本 app 单窗口
  单线程渲染，等价「挂在视图上」）。约束：同一 id 同屏只出现一次。
- 验证：app 115 全绿（含「滚轮 → 下一帧仍按新偏移构建行」真布局锁；改回 new() 立刻红）。
- 附带：设置页滚列表时页面同滚（gpui 滚轮派发祖先 hitbox），要「内滚到底才带动外层」需给 vlist
  加拦截，等手感反馈再定。

## 待复验——操作栏「复制」图标不显示

- 根因：copy.svg 在磁盘但没写进 `assets!()` 列表 → Assets::load 返回 None → gpui 对取不到的
  svg 静默画空白（不报错不 warn）。用户行与 agent 轮两处同源。
- 修法：补登记 + `assets::tests::every_icon_file_and_call_site_is_registered` 双向锁（磁盘 svg
  全登记 + 源码每个 icon("x") 有资产；旧测试只遍历宏列表正是漏网盲区）。

## 待复验——用户消息操作栏悬停不显影

- 根因：用户气泡挂 occlude() → gpui hit_test 命中即 break，比它先插入的全部祖先 hitbox（含挂
  行级 on_hover 的 msgrow）连 ids 都进不去 → is_hovered 恒 false；连带滚轮在气泡上失效。
- 修法：删 occlude()；两段内联 on_hover 合并 `messages::bar_hover_wired` 唯一接线；字段并
  `Chat.bar_hover`（用户行 = msg_ix，agent 轮 = 轮首 msg_ix，永不撞车）。
- 验证：app 90 全绿（bar_hover_hit_test 正反锁——不遮挡必须触发、遮挡必须被吞）。

## 待复验——发言钉顶 / 回复占满整屏（一批滚屏修复）

- 顶出屏幕不跟尾：快流下 sync 第 5 步把轮首条目打回 Unmeasured，每事件翻转钉顶/跟尾判定 →
  第 5 步避开轮首条目；下边距 135→150。
- 锚点被胶水夺位（用户消息消失）：钉顶垫片在「锚下填不满视口」时被 gpui 丢逻辑位改贴底 →
  垫片改常数（一整屏内容区高），覆盖条件恒不成立。
- 流式第②步就折叠：改事件驱动 agent_running 判「工作中」（原 get_state.is_streaming 过期快照，
  一轮内无人重拉恒 false）。
- 内容形状一变锚点错位：take_frame_sync 增每帧垫片自检。
- 发送后不在屏顶/整片白：垫片公式漏减列表上下内边距（22+135=157）。
- 流式增长往屏顶漂：bounds_for_item 对逻辑位之前条目返回 None → 垫片只结算一次。
- 轮末从屏顶跳屏底：轮末不退锚点，只让垫片收敛（pi-web 同）。
- 细节见 progress.md「v59 滚屏三修」。

## 0.1.0（全部修复于 0.1.1）

导航选中项目后对话列表不显示；新建页空态；文件浏览器默认导航栏半高；输入框不聚焦/思考强度
误循环切换/工具配置、压缩、声音按钮无反应；右侧面板宽度可拖 + 多标签（pi-web parity）；
顶部命令面板未实现。

## 其它已修复（本轮小项）

- 首个 token 前无等待动画：phase_waiting 兼任回显去重标记被 pi 回显清零 → 拆 `pending_echo`
  只做去重，phase_waiting 仅由 assistant 事件/agent_settled/prompt 失败/Esc 清零；补模型名 +
  「正在思考…」循环；shimmer 骨架条按用户要求删除（设计 §13 作废）。
- 中文输入第二个字崩（0xc0000409）：IME 组合路径把 char 下标当字节下标 → 改
  `utf16_to_byte_offset` + `safe_replace_range` 夹取对齐 + from_utf16_lossy。遗留：composer 是
  全项目唯一手写输入框（无选区/方向键/粘贴），根治 = 换 `ui::TextInput`。

## 2026-10-05「新分支」按钮

- 点了没反应：serde_json 默认递归上限 128 丢嵌套整行 → `json::parse_value` unbounded + 16MB
  栈 reader 线程；长会话 pi 自身 get_tree 爆栈 → 新增 get_entries 扁平链回溯算锚点（pi-web
  同源）；fork 进程内 rebind 未跟随 → follow_session_file 换 file/pool key。
- 入口反 + 克隆重名：入口从用户消息栏移到 agent 轮操作栏（fork 只能 before，分支点 = 该轮之后）；
  分支名截原名前 20 字。
- 等待回复时滚一下跳底、之后滚轮失灵：任何非贴底滚动被判用户主动离底 → 退役锚点摘垫片 → 内容
  短于视口后余量归零。修法：free_scroll 软状态（只暂停重钉与跟尾翻转，锚点/垫片保留，滚回贴底
  自动恢复）+ vendor elements/list.rs 滚轮只应用本事件 delta 与真实行高（**升级 vendor 需重套**）。

## subagent 建设期备忘（2026-10-19 各批合并，非 bug）

- 内置 profile = explorer + general-purpose（dsh 无出厂内置，对齐 ZCode；不写 tools = 继承全部，
  maxTurns 0 = 无软限）；profile.ts 与 `pi-link/agents.rs` 两侧逐字同步
  （`builtins_match_extension_docs` 对账）——**`BUILTIN_PROFILE_DOCS` 双份必须同步**。
- 委派语义（2026-10-19 拍板）：不点名 = 裸委派兜底（全继承），不设默认 profile；委派清单
  （id+description+tools）进工具描述，另带「When to delegate」政策段（对照 ZCode：任务匹配
  profile、或需横扫大量文件只要结论 → 委派并继续主线、不自己重跑委派过的检索；单一已知文件
  直接动手）；executionMode parallel 同帧真并行；容量池默认 8（DEPTH_LIMIT 错误反馈兜底，
  「深度到顶提示」未做）。
- 面板：行两行版式（标题+状态 / profile·多久前 + ⏱时长·tokens），头部聚合、运行中排前；整行
  点击开子会话；descriptor.usage 可选落盘（老数据显示 "—"）；常驻轮询开 1s / 关 5s（polling
  守卫防重复 spawn，poll 内比对 rt file 自愈换会话）。
- subagent 总开关：`<PF数据目录>/dev-flags.json` 的 `{"subagents": true}` 才开，env
  `PI_FLASH_SUBAGENTS=1/0` 最高优先，改动重启生效；关态 7 处生效点（不注入 -e / --tools 不点名
  agent / 设置页隐藏 / 按钮隐藏 / 不建面板缓存零 IO 等）。
- dev-flags 机制泛化：pi-link `dev_flags.rs` KNOWN 键注册表 + enabled(key)（env > 文件 > false，
  坏文件 fail-closed）；app `dev_flag_enabled`（OnceLock 快照，渲染安全）；接入约定 = KNOWN 加键
  + 消费点调 dev_flag_enabled。
- 回归注意（M4-M6 坑）：agent-workspace.sh 克隆 remote 指错（set-url 重指）；Settings 内置态
  TextInput 无禁用 API → 只读态渲染静态文本；parse_iso_secs 时区折算；面板流式扫父会话 JSONL
  半行保护；perf_probe 需 `tmp/perf/perf-80k.txt`（gitignore，新克隆从黄金仓拷，缺文件报
  NotFound 属环境非代码）。遗留：pif-ui 自动化断言未写。

## pif-secret.exe 未随包发布，秘钥保存 dev 自嗨（2026-11-01 修）

- 现象：auth.json 的 `!cmd` 标记指向 dev 绝对路径（pi 无 keyring 能力，042-1 退役 env 注入后
  `!cmd` 是唯一桥），release.sh 组装清单漏复制 exe → 用户机上取 key 全灭，PF 不可用。
- 修法：release.sh 补 `cp target/release/pif-secret.exe dist/pi-flash/`（缺源硬失败），包内与
  pi-flash.exe 同目录（绿色包根 / npm payload / payload-<版本> 自动带上）；RELEASE.md §3.1/§5、
  080 §0 同步；用例 test/042-1/pif-secret-packaging/。dev 路径条目是本机 debug 构建正常产物，
  无需迁移。

## pif-secret 绝对路径绑定版本化载荷目录，升级即崩（0.4.0→0.4.1 实录，2026-11-04 修）

- 根因：上一修让 exe 进 `payload-<版本>\`，但 auth.json 标记写该目录绝对路径 → 升级后
  cleanup_older 清旧目录 → pi `!` 命令取 key 全灭 → 全部 provider「未配置」。路径随版本化载荷
  目录必然漂移，写死任何安装树内路径都逃不掉。
- 修法（051 扩展，治本 = 标记去路径化）：pif-secret 落用户级稳定目录 `%LOCALAPPDATA%\pi-flash\bin`
  并加入 HKCU Path（判重追加 / 保 REG_EXPAND_SZ / WM_SETTINGCHANGE 广播 / 本进程同步，全幂等）；
  标记改写零路径裸命令 `!pif-secret get <provider>`（pi 的 `!` 整串交 bash -c/execSync，走 PATH
  解析）。启动最前（抢先升级 cleanup）+ 更新落位后 + 保存 key 三处 ensure_installed；存量路径
  形态标记（含用户手改的）启动自动迁裸形态，oauth/用户明文/用户引用零触碰，不可读拒写；PATH
  模式失败回落老绝对路径行为。用例 test/042-1/marker-pathless/。

## agent 流式时整 app 卡死、切快捷面板冻结（v0.4.3 实录，2026-11-06 修）

- 根因：非死锁，主线程饱和——三个增量条件同期成立：①插件钩子机制（每 notify broadcast tick +
  tick_session「notified==0 重试」+ 徽标/fn_bar 渲染路径同步插件调用 + 面板首拍 reset）；
  ②用户装 quick-panel（wasm 插件）后扇出有了真实对象；③快模型（116 t/s）把 delta 间隔压到
  8.6ms。
- 修复（pi-flash-yftj）：泵批处理 30ms（2000 唤醒→13）+ notify 33ms 节流 + markdown 流式尾
  150ms 解析门 / est 250ms 门 + 扇出就绪检查禁隐式首装 + tick_session 派发即记账（派发风暴
  87→2）+ wasm 一律后台装载（根除产物失效 UI 线程重编 / compile_lock 等锁）。
- 台架 test/030-流式卡死/（S1 极限洪水可交互 + S2 批处理零丢失），实测对比见 case.md。

## subagent 错误集合
1、并发数量上限和下限应该写入内部配置，

## settings 界面错误集合
1、鼠标点击穿透，点击配置项时，会点击到会话区的链接从而报错
2、

## 重启后会话 tab 仍显示「新会话」（2026-11-07 修，复发两次）

- 根因：tab 标题取值顺序快照 `pool.tab_labels` 优先于活值 `session_title_of`，兜底词「新会话」
  三路共用；启动恢复链（spawn_boot_restore → open_session → switch_to）在 psp 分组/会话清单
  未建时把兜底词写进快照成毒值，之后不发消息永不触发 ListDirty → refresh_sessions，毒值钉死
  tab。「改了好几遍仍复发」= 每遍只堵了一条写入路。
- 修复（三处叠加根治）：① 毒源——switch_to 不再把兜底词入快照，真值取不到留空（与 sync 的
  「兜底词永不入快照」同规）；② 启动治愈——restore 分组建好后立刻 sync_primary_tab_label，
  不等 ListDirty；③ 素材缺口——psp_title_of 加 pool.sessions 兜底。标题整形收拢
  `tab_title` 三路同源同形。

## 问卷卡末题回车确认即崩（2026-11-08 修）

- 根因：on_submit 回调在 ask_input 自己的 update 里发起（gpui.md 双租节），末题直连
  ask_confirm → `ask_input.read(cx)` 撞 double_lease_panic，panic 落 window_procedure
  （cannot unwind）→ 进程消失。前几题不崩 = 焦点不在框上（ask_switch_tab 同 read/set_value
  同族隐患）。
- 修复：boot.rs on_submit 接线改 `cx.defer`——回调里只调度，ask_enter 整段推迟到本轮 flush
  尾部（栈上实体已归还）。同族已排除：ext_input 的 ext_respond 用回调参数，不摸实体。

## 输入卡顿：repeat() 动画满帧率整窗重绘烧满一核（2026-11-09 修，待构建验收）

- 根因：打字每键付「整窗每帧渲染 13-18ms(debug)」的钱，卡不卡取决于屏上有没有别的帧源在抢
  ——repeat() 动画不限帧，屏上有 spinner 时用户实例单核 102%（~66fps × 15ms ≈ 100%）；无
  spinner 隔离实例仅 2.3%。「subagent 后开始卡」= agent 运行窗口变长，spinner/点阵常驻变长。
  机制见 gpui.md「repeat() 动画不限帧」节。
- 修复：vendored gpui `Animation` 新增 `.with_fps(n)`（min_frame_interval + 每窗口共享 pending
  续帧）；四个 repeat() 站点全部上限（spark/spinner=24、working_dots=15、nav 计时=2）。预期
  spinner 常驻期单核 102% → ~35%(debug) / ~6%(release)。
- 遗留：①「pump 批处理耗时 699ms」单批卡顿（大会话后 4s 零帧同期出现）待查；② user_row
  loader 900ms oneshot 转一圈就停——已修（11-10）改走 `ui::spinner` + with_fps(24)；③
  PI_FLASH_SUBAGENTS=0 设了但启动日志 subagents=on（dev_flags env 解析待查）；④ debug 每帧
  成本回退已证实（基线 e145a3d8 空闲帧 avg 10.5ms → HEAD 18.5ms，+76%）——动画限帧之外每帧
  本身的增量（拆分/spark 时代引入）待另行拆解定位。

## 问卷卡输入框内 Enter 一次连跳两题（2026-11-09 修，待构建验收）

- 根因：gpui-component 的 InputState 对 Enter/数字键不停传播（vendor 仅 otp_input
  stop_propagation），冒泡到问卷卡浮层 on_key_down → 同帧两条路径各调一次 ask_enter
  （① 输入框 on_submit→defer；② 浮层监听器同步）→ Q1 直落 Q3。同族隐患：自定义答案里打
  数字会顺带选中第 N 个选项（同一冒泡路径）。
- 修复：`render_ask_card` 的 keys 闭包先查 `ask_input.focus_handle_in(cx).is_focused(window)`，
  输入框持股焦点时整卡键盘处理让位（Enter 归输入框，数字只作正文）。

## 问卷卡答完三题后又弹「坏掉的窗口」（2026-11-09 修，待构建验收）

- 现象：整卷答完、卡收走后又冒 legacy 扩展弹窗（题面 + 选项 + "Type your answer:"）。ext-ui.log
  实锤：这一卷发了 4 个阻塞请求（select → input → select → input），题只有 3 道；前 3 个按下标
  正确应答，第 4 个到时 next_request 已到卷尾 → 重解析 title mismatch (idx=0) → 落 legacy。
- 根因：路由假设「一题一请求、按序自增」，与 rpiv-ask-user-question 的 rpc-fallback 实际时序
  不符——多选走 ui.input、单选走 ui.select，自定义答案还追一条 ui.input，追问数不与题数对齐。
- 修复：请求 ↔ 题目改按 title 含题面匹配（`AskCard::match_question`），不按下标/条数；卷标识 =
  tool_call id（新 id = 新卷，旧卡先 cancelled 再作废）；已作答题的请求静默应答，未作答才挂起
  弹卡；确认后卡不销毁（open=false、pending=None），专为接住最后那条追问；`AskCard::finished()`
  （全答完 + 无挂起）让自动化快照 `dialogs.ask` 维持旧语义。新增 `ask: reply id=… q=… value=…`
  留痕，追问再现时可直接对账。

## 子代理：点第一个委派卡打开窗口错误，挤掉主会话 tab（2026-11-10 修，pi-flash-iqkg）

- 根因①（架构）：子代理卡点击明知是子会话却走通用 open_session，在打开层靠文件嗅探反推身份、
  判否即按普通会话开 → 抢占固定段第一位、污染侧栏/last-open。嗅探函数还有确定性 bug 放大触发
  面：头部 64KB 窗口整段 UTF-8 解码，窗口末字节切在多字节字符中间即整体失败 → 误判普通会话
  （真机实锤：某子代理文件 65536 字节正落汉字内部，每次点必挤占）。委派后立刻点击（pi 懒持久化，
  首条消息前文件不存在）同病。
- 修法：新增 `Chat::open_subagent_session_window` 作观察窗唯一入口（子代理卡点击 / 观察窗 tab
  激活 / 会话搜索跳转直达）——身份由调用意图携带，不反推；open_session 只剩防呆闸（marker 命中
  即改道观察窗，只拦自动化 op 等未知来源，防两个 pi 同抢一份转录）；持久化指针守卫收拢
  `startup::restorable_session`（启动恢复 + switch_project 共用，堵历史污染 last-open 的姊妹雷）；
  嗅探改逐行字节解析（`is_subagent_head`，截断行自然跳过）带回归测试；SearchHit 携带 subagent
  标记供搜索跳转路由。
- 验证：pi-link 278 / app 474 全绿（含多字节截断回归）。真机口径：逐个点 4 个委派卡 → 全部开
  自由区末尾任务名 tab，固定段主会话恒在；会话查询命中子会话 → 跳只读观察窗；重启不恢复成子会话。

## 子代理：每次启动都出现已删除的 explorer（2026-11-10 修，pi-flash-7zdl）

- 根因：96bb7e82（11-06 profile 目录搬家）实现时顺手加的「启动迁移」非设计项——每次启动把旧
  目录 `~/.pi/agent/agents/*.md` copy 进 `<PF数据目录>/agents/`，只凭「新目录有无同名文件」判断
  迁过，旧文件又永不清除：新目录删掉的条目下次启动被当「还没迁」拷回来。
- 修法：整段删除迁移（legacy_agents_dir / migrate_legacy_agents / migrate_agents_from +
  startup/pumps.rs 启动调用 + 2 条迁移测试），不改造成带标记的一次性迁移；旧目录从此不读不迁。
- 验收：盘上被拷回的 explorer 删一次 → 重启不再出现。

## 输入卡顿（真机「越用越卡、重启才好」）：插件徽标负缓存无界增长（2026-11-29 修，待构建验收）

- 现象：会话列表（功能面板）开着时 InputPanel 打字/移动光标卡顿，agent 空闲也卡；关闭功能面板即
  愈；文件面板最大化不卡、会话列表最大化超级卡；重启后完全消失。真机状态克隆的隔离环境测不出来
  ——克隆态没有装载任何插件，而病根恰在插件路径。
- 根因：psp 每行每帧取插件徽标（`plugin_badge`）与 fn_bar chrome 的 1s TTL 负缓存
  （`plugins.row_cache` / `fn_bar_cache`）落账只 push 不清：TTL 到期即 miss、miss 即再 push，
  Vec 以 行×插件×秒 无界增长，每帧行查找 O(总量) 线性扫——真机挂数小时十万条级，每帧几十万次
  String 比较（秒级帧、光标闪烁帧照付）+ 数百 MB 内存。光标闪烁整窗重建（vendored gpui 无脏检查）
  是付账通道，dock 关闭 = 行不渲染 = 不调 plugin_badge = 不卡。
- 复现：`tmp/soak-badge.sh` A/B 台架（3 台架插件 + 真机克隆态）：坏版 row_cache 84→357 条单调
  爬升（3.5 分钟）、`frame.psp.badge` 1.46→2.01ms；修复版冻结在 21 条（=可见行×插件）、badge
  1.27→1.39ms 平。另有一组 1 插件 5 分钟曲线 0.94→2.10ms 同证。
- 修复：`entry::{row_cache_retain, fn_bar_cache_retain}`——miss 落账前同键换位 + 全表过期清扫，
  badge/fn_bar 三处落账统一过函数；回归 `repeated_miss_stays_bounded`（1000 轮 miss 缓存恒 1 条）。
- 仪器：`PI_FLASH_PERF=1` 新增 `frame.psp.badge` 探针（徽标取数帧累计）；`snapshot app` 新增
  `plugin_cache_len.{row,fn_bar}`（状态读、窗口无关）——真机「变卡」投诉先查缓存条数。
- 备注：同日改名卡 Enter 误插两处 `\n`（7ddb0ffb）疑似本卡顿连带——帧延迟数秒，用户以为未提交
  连按 Enter。另 11-09 输入卡顿遗留①（pump 批处理 699ms）与本条独立，未涉。

## MCP：普通会话勾选污染全局默认（2026-12-01 修，待构建验收）

- 现象：会话区 MCP 菜单勾选直接改 `~/.pi/agent/mcp.json` 的 `enabled` —— 会话内的临时选择
  变成全局默认（新会话也跟着挂、占上下文），用完要手动点回；任务会话却早已是会话快照口径。
  同日另证「菜单 0/0 但 ghzw 可用」（胶囊与菜单读全局、生效走快照）。
- 修法：普通会话与任务会话**同口径**——勾选写本会话快照（`tmp/mcp/<key>.json` 完整开关表）
  + 镜像 `rt.session_mcp_servers`（原 `task_mcp_servers` 改名，None=跟随全局）+ 标重绑；
  spawn 写快照传 `--mcp-config` 的逻辑原样复用；菜单/胶囊初始态回落全局 enabled；
  菜单底部新增「↺ 跟随全局默认」（仅普通会话：置 None + 删快照 + 重绑）；快照路径**终身稳定**
  （draft 名不随晋级改，孤儿交启动清扫；12-02 竞态教训后定稿，严禁 rename）；
  `~/.pi/agent/mcp.json` 从此只有设置页能写。宿主枚举
  `McpHost` 删 `Global` 变体（script 任务页并入 TaskPage 口径，配方字段对 script 无效但无害）。
- 验收：①普通会话勾全局关闭的 server → 下一轮工具出现，`mcp.json` 不变，快照出现；
  ②「跟随全局默认」→ 快照删、下一轮工具消失；③新会话先勾再发首条 → draft 名快照原地保留，
  下一轮重绑按当前 key 另写新份；④设置页改全局不影响已点过 MCP 的会话。

## MCP：定时任务快照悬空——晋级 rename 与 adapter 迟读竞态（2026-12-02 修，待构建验收）

- 现象：scheduled agent 任务（ghzw 配方）三连测，07:25/07:26 两轮网关报 `0/0 servers (2 disabled)`、
  工具不可用，子代理自行绕道 stdio 直连（其中一轮还擅自把全局 `mcp.json` 的 ghzw 改成 enabled——
  用户手动复位）；07:28 一轮 `mcp__ghzw__*` 直调成功。交互会话（不走 draft 晋级）从不复现。
- 根因：任务会话出生为 draft key，spawn 把 `draft-N.json` 写进 argv（`--mcp-config`）；
  晋级 rename（12-01 为防孤儿加的）把文件搬到会话路径键 → argv 路径悬空 → adapter 迟读
  不列 → 回落全局默认（双 `enabled:false`）→ 双 disabled。07:28 是竞态赢家。
- 修法：`session_ops` 删 rename，**快照路径终身稳定**（argv 持有原路径）；孤儿 `draft-N.json`
  由启动双窗清扫（draft 键 120h / 会话路径键 7 天，`SNAPSHOT_MAX_AGE`/`DRAFT_SNAPSHOT_MAX_AGE`）
  + purge 回收；下一轮重绑 spawn 本就按当前 key 重写新快照。文档同步 pi-rpc.md / 052。
- 验收：定时 agent 任务（带 ghzw 配方）三轮全绿——每轮网关 `1/2 servers`、`mcp__ghzw__*`
  直调成功、`tmp/mcp` 里 draft-N.json 原地保留（不再出现会话路径名的新 json）。
- 附带教训：子代理拿不到工具时会自行「修配置」（改全局文件）——任务 prompt 应明示
  「禁改 `~/.pi/agent/mcp.json`」；根治方向是任务工具面守卫（另案）。

## editor：wrap map 树被 fold 域行摘要毒化 → 渲染切段落在多字节字符中间 panic（2026-12-12 修，待真机验收）

- 现象：dev 实例打开全局搜索框（083）状态下编辑 `extensions/pf-taskrunner/src/tools.ts`，
  删除工具 description 长行（含两个全角破折号 —）时整 app 崩溃 ×2。panic 原文
  `panicked at vendor\gpui-component\src\input\element.rs:930:52: byte index 617 is not a
  char boundary; it is inside '—'`，CrashDumps 留有两份 dmp。同族 4 例历史崩溃
  （11-19 两例 + Nov 22 两例，签名 `input/element.rs:936` char boundary，见上文 426 行备注）
  一并收口——都是同一根因的不同落点。
- 根因：`WrapMap::sync`/`WrapSnapshot::new` 的行摘要域**没对齐 zed**。zed 全管线以
  tab 空间为域（`WrapChunks` 流式按字符累计、`text_summary_for_range` 的 lines =
  tab 域差）；PF 搬运时 `tab_text_summary_points` 把 `lines` 写成 `fold_snapshot 的
  Point 差`（tab 按 1 字节计）——多段编辑的 gap 段（未编辑行）行界列被毒化，树中
  后续所有 wrap 切点列累计漂移「tab 展开差」；`WrapSnapshot::new` 的 extent 同病
  （直取 fold 树摘要，zed 用 `tab_snapshot.text_summary()`）。渲染侧 element.rs:930
  按 `row_info` 的 seg_end 切展开行文本，漂移后的切点落在 '—' 字节中间 panic。
  渲染切段本身与 zed 等价，锅在上游树。
- 修法：wrap_map.rs 两处对齐——① `tab_text_summary_points` 的 lines 改为
  `range.end.0 - range.start.0`（tab 域差，first/last line chars 仍沿 fold 树摘要，
  维度换算只消费 lines）；② `WrapSnapshot::new` 的 extent.lines = tab
  `max_point().0`（O(1) 取 tab 域末行列，行数 tab/fold 同）。测试
  `test_update_gap_lines_tab_domain`（双 edit gap + 树切点 vs wrap 重放完备不变量）
  与 `test_new_extent_tab_domain`；red 验证：还原修复后树切点 = 真值 − 9（行 5
  tab 展开差），确定性红。
- 备注：zed `WrapSnapshot.interpolated` 标记属异步 rewrap 排程，PF 同步 rewrap
  无需对齐。测试依赖 `vendor/gpui-component/Cargo.toml` 尾部 `[patch.crates-io]
  gpui = { path = "../gpui" }`（主仓构建走 workspace patch 不受影响，独立
  cargo test 对齐 vendored gpui）。
- 验收：cargo test wrap_map 10 例全绿 / cargo check -p app 绿；真机：搜索框
  打开状态下编辑 tools.ts 长行（含全角标点）不再崩（待用户复验）。

## 模型工具参数流失控（空白复读）→ 25 分钟洪流把 PF 拖到无响应（2026-12-26 修，pi-flash-42wm，真机已验收）

- 现象：观宏知微会话（glm-5.3-flash，长上下文）后台跑 `edit`，25.5 min 后 PF 无
  响应。落盘：`stopReason: aborted`、`durationMs: 1528167`、`argumentsError:
  Expected ':' after property name in JSON at position 1028759`、原始参数
  1,028,760 B / 984,065 裸换行。有效内容仅 1,575 字——第一处 edit 写完多吐一个
  引号，第二处该写键名时开始吐换行，再也停不下来。历史同款：12-21 同模型 bash
  `    \n` ×130,065 = 780 KB，350 s 人工停。其余 argumentsError 都 <1 KB，是普通语法错。
- 根因（模型侧）：flash 档小模型长上下文在 JSON 结构衔接处崩；空白是 JSON/bash
  里唯一"写多少都合法"的字符，吐一个后上文自我强化爬不出来。
- 根因（链路侧）：全链无刹车——zai 输出上限未触发；pi-antiloop 只在 turn_end
  判"反复调同一工具"，单次调用写不完不防，steer 在 abort 后失效；PF 看门狗
  `stall.rs` 只测静默 25 s / TTFT 45 s，洪流不算静默。
- 排查中推翻的一条：一度怀疑 `classify_block` 对 1 MB 参数无缓存解析 + `tool_preview`
  缓存 miss 是卡死主因。读码后不成立：`classify_block` 对非 subagent 工具早退
  不解析；流式期 `args_partial` 既不走 `tool_preview` 也不 hash；`notify_list`
  限频 33 ms；`on_message_update` 只 `push_str`。每帧路径对 1 MB 是干净的。
  事故窗口 PF 日志已轮转，无法复核心跳节奏。
- 修法（用户拍板：不在第一层调 penalty、不在第二层加提示词——工具固定、模型会进化，
  不能把针对某模型的提示固化；只在第三层踩刹车）：新增 pi 扩展
  `extensions/pf-runaway-guard`，`message_update` 逐 delta 按 contentIndex 累计，
  累计 ≥1 KB 且最近 1,024 字符空白占比 ≥98%（或累计 ≥1 MB）即 `ctx.abort()` +
  notify；`agent_settled(aborted)` 时 `sendUserMessage` 告知模型"参数输出失控，请
  重做"（同 antiloop：掐断 → 告知 → 重试），连续 >2 次只停不重试；用户 Esc 不干预。
  pi 发请求时整条跳过 aborted 消息，模型看不到垃圾，无需清上下文。
- 接线：`crates/pi-link/src/runaway_guard.rs` 四步定位（env > exe 旁 > 上两级 >
  vendor 反推），dev-flag `runaway_guard` 默认开（回滚 `PI_FLASH_RUNAWAY_GUARD=0`），
  `client.rs host_mount_extensions` 追加（solo / 池化两条 spawn 自动都挂），
  `scripts/release.sh SHIP_EXTS` 登记。`tool_card/tool.rs render_tool_card` 加
  `[perf]` 哨兵：流式参数 ≥64 KB 时记每帧耗时（`PI_FLASH_PERF=1`），下次再出事
  有数可查；低于门槛一个 len 比较零开销。
- 验收：扩展 `node --test` 26 例全绿（含两次事故原文模式、中文 Markdown / 英文
  代码不误伤、多 contentIndex 分账、Esc 不投递、超限只停）；`cargo test -p pi-link
  --lib runaway dev_flags` 绿；`cargo check -p app` 绿。真机（2026-12-26）：edit
  参数灌裸换行，1.0 KB / 尾窗空白占比 98% 即掐并自动投递重试，文案与设计一致。
