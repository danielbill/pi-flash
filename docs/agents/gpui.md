# gpui 0.2.2（vendored）/ gpui-component 陷阱

改动会碰到的文件：`crates/app/src/**`（渲染层集中在 `ui/`、`session/`、`function_panel/`）。

依赖形态：gpui 0.2.2 与 gpui-component 经 `[patch.crates-io]` 指 `vendor/gpui`、`vendor/gpui-component`（workspace `exclude`；debug profile 给两者保留行号表，可断点进内部）。随踩随补。

## 订阅

- **`cx.subscribe` / `cx.observe` 返回的 `Subscription` 在 Drop 时就地退订——`let _ = cx.subscribe(..)` 等于「注册完当帧就失效」**：`subscription.rs:197 impl Drop` 直接跑 `unsubscribe.take()()`。写成 `let _ = ...`（本意「句柄不存也不退订」）是静默错误：实体事件永远到不了回调，界面看着一切正常，只是回调里的副作用（落盘/脏态/统计）从不发生。083-B 结果内编辑「改了内容无法保存」就是它——段订阅写了 `let _ = cx.subscribe(&ed, ..)`，打字不发 Change、失焦不落盘。正确写法：`cx.subscribe(..).detach()`（`subscription.rs:175` 清掉退订闭包，订阅活到实体释放），或把 `Subscription` 存进实体字段（编辑器 tab 那套，`editor/view.rs`）。`observe` / `on_release` 同病。

## 滚动

- `overflow_y_scroll`/`track_scroll` 只在 `Stateful<Div>`（先 `.id()`）；`visible_on_hover` 不存在 → `.group()` + `group_hover`。
- `list()` 虚拟列表条目**只认上下 padding**，左右无效 → 外层容器包 `.px()`；item 宽度语义不可靠（psp 弃用改全量 div）。
- `uniform_list` 契约 = 容器 fixed/max 高（Fill 需 relative+flex_1 外包 + absolute 定死四角，否则画全部内容）；**UniformListScrollHandle 必须跨帧复用**（每帧 `new()` = 滚动全丢）→ `ui::vlist` thread_local 句柄表按 id 复用。
- **滚动偏移向下滚为负**：`base_handle.set_offset` 写的是内容平移量（paint 侧 `scroll_top = -offset.y`），向下滚 = 负 y、写正 y 被 0 夹死（`ui::psp_scrollbar` 的 `-new_off` 即此约定）。定位列表行**禁手写偏移**，走 `scroll_to_item*` 家族——它只挂 `deferred_scroll_to_item`，下一帧 paint 才按真实视口高/行数夹紧执行；非 strict 变体目标已可见不动视口，strict 变体恒定位到策略位。`offset` 参数 = 自顶收缩视口的行数（Zed project_panel 的 sticky 链语义：reveal/选中跟随 `autoscroll` = `scroll_to_item_with_offset(ix, Center, sticky_count)`；sticky 链点击 = `scroll_to_item_strict_with_offset(ix, Top, sticky_index)` 再 +1px 脱钉）。实例：文件树 `reveal_tree_row` 手写正 y `set_offset` → 长树永不跳转（2026-10-16 修为 autoscroll 同款）。
- **普通 div 容器也有 `scroll_to_item(ix)`（不用手算偏移/量宽度）**：`overflow_x_scroll`/y 容器先 `.track_scroll(&handle)`（句柄必须存状态跨帧，见 vlist），gpui 每帧 prepaint 记全部子元素 bounds（`child_bounds`，**margin 不计入**）、再结算 `scroll_to_item` 挂的 `active_item`（横向分支同样生效，出界才补最小位移，paint 里再 `clamp(-max,0)`）。由 `bounds_for_item(ix)` 可反查子元素原位（`offset`/`max_offset`/`bounds` 也是公开读口）→ 自动化断言「激活项是否完整在视口内」直接 `bounds_for_item(ix) + offset - bounds.left()`。**索引口径 = 容器直接子元素的绘制序**（尾部占位元素也占下标）；margin 缺口会被扣掉（首项会贴边），要精确贴边就让间距进元素自己的 padding（zed `Tab` 按 position 给 padding 即此）。
- 滚轮派发给**所有**命中可滚动 hitbox 含祖先（嵌套 = 内外同时滚，非先内后外）。
- 滚屏铁律：Bottom 对齐下内容填不满视口 → 强制 logical=None 贴底（钉顶必须靠 spacer 垫片，常数化最稳）；`ListState::reset()` 清滚动位（notify 前存、后恢复）；`scroll_to*` 不触发 notify（程序化滚动自补通知 + window.refresh）；滚动回调内**严禁**触碰 ListState（BorrowMutError → 置标记渲染帧补账）。
- **会话区滚轮 = free_scroll 软状态（2026-10-15，session/chat_list）**：早期"滚轮即退役锚点摘垫片"（pi-web promptAnchorActive 同款）在短内容下是死局——垫片一摘内容高 < 视口，Bottom 胶水把整块内容拽到屏底且滚动余量归零（用户报障：等待回复稍一滚就跳底、之后滚轮失灵）。现滚轮只置 `free_scroll`：暂停 sync 第 6 步重钉与 settle 跟尾翻转拽底，**锚点与垫片保留**，滚回贴底（几何上≡钉顶位）自动恢复钉顶；`release`（真摘垫片）只留给发送失败/fork/整表重读。有意偏离 pi-web。
- **编辑器滚动手感对照 Zed（2026-10-16 排查结论，pi-flash 滚屏优化）**：Zed 滚动帧 = 视口行排版（gpui 两帧 LineLayoutCache 命中，只有新进入行 shape）+ 从 sum-tree 缓存读高亮（**无每帧树逃逸查询**）+ f64 滚动位置设备像素吸附；PF 已有同款排版缓存，差距在三处，均已修：
  1. **每帧高亮查询**：视口字节窗内每帧重跑 tree-sitter query + `unique_styles` 平方扫 + 每捕获 String 分配 → 捕获名 intern（highlighter.rs）+ unique_styles 边界扫描线 O(N log N)（语义经 app 侧差分测试 `crates/app/tests/vendor_highlight_diff.rs` 钉死，2000 组随机输入与旧实现全等）；
  2. **每 tick 双帧**：Scrollbar::paint 检测到 offset 变化会再 `cx.notify` 一次（scrollbar.rs），宿主（InputState）对同一变化已 notify → 每个 wheel tick 渲染两个全窗帧 → 改为 paint 时就地调度 FADE_OUT_DELAY 定时器，不再立即 notify。注意 PF 主题是 `ScrollbarShow::Always`（composer 常显，用户定夺），渐隐链路本就不跑，此改动对 PF 零视觉影响；
  3. **亚像素抖动**：行高默认 1.5×字号，非整倍缩放下是小数（1.5× 缩放、14px → 设备 31.5px），滚轮步进 = N×行高 → 整屏行落在小数设备像素 → `snap_line_height`（element.rs，request_layout/prepaint/paint 三处同一纯函数）吸附整设备像素。Zed 对应物是 editor element 的 pixel_snap。
  仍未对齐（结构性，另立项）：每次 notify 全 Chat 重建（见「交互与实体」节）；PF 侧 wheel 是 Lines 量化（WM_MOUSEWHEEL 系统行为，Zed Windows 同款），无 trackpad 像素路径。
- vendor 测试目标跑不了：`cargo test -p gpui-component` 报 "requires dev-dependencies and is not a member of the workspace"（workspace 排除所致，非编译错误）→ vendor 纯函数回归测试放 app 侧（见 crates/app/tests/vendor_highlight_diff.rs 模式：旧实现照抄做参照 + 差分）。
- **psp_scrollbar 多实例的事件状态必须按实例身份分槽（2026-10-24，两面板滚动条“联动”bug）**：gpui `on_mouse_event` 全局派发，同屏所有滚动条实例的监听器都收到同一批 mouse 事件；`ui/psp_scrollbar.rs` 的拖拽态曾是 thread_local 单例，在文件树滚动条上按下 thumb 后，会话列表滚动条的 mousemove handler 也看到 `is_some()` 且 `dragging()`（左键按住）成立，用自己的 hit_bounds + scroll handle 把自己的列表拉到同一比例位——点 A 条 B 条跟着跳。修法：vendor 给 `ScrollHandle` 加 `ptr_id()`（内部 Rc 地址，跨帧稳定的实例身份），DRAG/THUMB_HOVER/LAST_OFFSET 三份 thread_local 全按 ptr_id 分槽，mousemove/mouseup 身份不匹配直接 return。**升级 vendor 复核 `elements/div.rs` 的 `ScrollHandle::ptr_id`**。zed 无此问题：其拖拽态在 per-scrollbar 的 ScrollbarState Entity 里。

## 拖拽（窗口内 DnD）

- 0.2.2 API 面**全有**：`on_drag`（发起+造幽灵，Stateful 才行）/ `drag_over::<T>` /
  `on_drop::<T>` / `on_drag_move::<T>` / `can_drop` / `DragMoveEvent` /
  `cx.active_drag`·`has_active_drag`·`stop_active_drag` / OS 文件拖入
  （`ExternalPaths` + FileDropEvent）。**缺** `external_drag_payload` 一族——
  窗口内 drag 提升不成 OS 拖拽（拖不到资源管理器/其他窗口）。
- drop 派发 = MouseUp bubble 按**绘制逆序**（后代先）：监听器注册在子元素
  绘制之前（div.rs `paint_mouse_listeners` 先于 content 闭包），冒泡 `.rev()`
  → 第一个 TypeId 匹配且 hovered 的监听 `active_drag.take()` + refresh +
  stop_propagation。行上挂 `on_drop`、容器上挂兜底 `on_drop` 不会双触发；
  出了任何 drop 目标的 mouse-up = 整个拖拽取消（active_drag 置空 + refresh）。
- **拖拽期 hover 样式被抑制**（compute_style 在 `has_active_drag()` 时跳过
  hover/group_hover）→ `drag_over` 高亮是唯一落点反馈；拖动期每个 mouse-move
  全窗 refresh（幽灵跟随），drag_over 逐帧重估。
- 拖拽发起 = pending_mouse_down + 左键 + 位移 > `DRAG_THRESHOLD`(2px)。**按下
  即触发的动作（on_mouse_down）会在拖拽起手时先行误触发**——要拖拽的元素
  动作挂 `on_click`（mouse-up，与 drag 天然互斥：drag 起手会清 clicked_state）。
- `on_drag_move` 是 capture 相、**无悬停过滤**：所有在册元素每次 move 都收到，
  必须自查 `event.bounds.contains(&event.event.position)`；做「悬停自动展开」
  用它 + 目标去重状态 + 出界清目标 + timer 任务（pi-flash 文件树 500ms 案例在
  function_panel/file_tree/rows.rs `tree_drag_wiring`）。
- 挂 `drag_over`/`on_drop`/`on_drag_move` 只需 `InteractiveElement`（无 id 的
  div 也行）；`on_drag` 必须 `Stateful`（.id()）。
- PF 案例（021 文件树拖拽移动）：file_tree_drag.rs（payload/幽灵/落点判定）+
  file_tree/rows.rs `tree_drag_wiring` + file_actions_fs.rs `tree_move_commit`。
- **同容器内多个同类可拖元素，元素 id 必须逐个唯一**（`("前缀", ix)`）。
  `div().id()` 的 element_state 按 id 存，共用同一个字符串 id 时
  pending_mouse_down / drag_listener 也是同一条 → 在任意一个元素上起手
  拖，拿到的永远是**最后一个**的载荷（topbar 标签拖拽“黏连” bug 根因，
  2026-10-18；zed `Tab::new(ix)` 就是逐 ix 的 id）。同理 × 关闭钮等子元
  素 id 也会撞。
- 拖拽期“激活/选中”类动作挂 `on_click`（mouse-up），不要挂
  `on_mouse_down`：后者在起手阈值前已触发，拖一个未选中 tab 会把它顶成
  选中态（zed 全线 on_click）。

## 布局

- gpui div 默认 **block**（Style::default 显式 Display::Block，taffy block 流）：子级 `flex_1` 失效、**absolute 定位子元素不撑高父级**——包一层「flex_1 子元素 + absolute 列表」的容器若忘了显式 `.flex().flex_col()`，内层高度塌 0、整块内容不可见（数据/状态都正常，纯渲染消失；文件树滚动条改造 c565c61 翻过车，标题行横排 1fc0fe3 同源）。排查口：`pif-ui snapshot` 数据完好但 `shot` 空白，先查新包的 wrapper 有没有显式 flex。
- **自定义 Element 的 prepaint/paint 是同一实例同帧接力**：prepaint 里测出新的布局尺寸后若只写回数据源（`weak.update` 摸 tab/chat），元素自己的字段副本不同步，同帧 paint 用的还是构建时的旧值。终端区变矮的那一帧（shell 退出出横幅/拖窗缩小/字号调大）paint 按旧 rows 读已 resize 的网格 → alacritty `storage.rs` 越界断言崩（crash-1792490920）。规矩：**prepaint 算出的新值必须同帧写回 self.**，paint 只读元素副本；外部数据源作为下一帧的输入。

## overlay 与 hitbox

- overlay 必须 `absolute().inset_0()` + `occlude()`（防 0 高容器裁掉子元素 / 鼠标穿透）；但 `occlude()` 会**截断祖先 hitbox**（hit_test 从后往前 break）→ 行级 hover 失效、滚轮困死——消息气泡禁止加 occlude。
- hover 事件按绘制逆序派发：向下移动时上一行 leave 晚于下一行 enter → enter-only 置位。
- gpui 无逐元素 backdrop blur → 遮罩用 bg 色 80% 透明近似柔雾。
- **滚轮派发给所有命中 hitbox（含祖先）且同帧连动**：内层滚一半外层跟着滚，
  无「先内后外」。要嵌套语义得在内层挂 `on_scroll_wheel` 边界拦截：滚动前已
  在对应边界才放行（否则 `cx.stop_propagation()`）；未溢出（max_offset=0）
  恒放行。三个坑：① 滚动 offset 存储域是 **[-max, 0]**（0=顶，负向滚向
  底）；② 同 div 内置滚动 handler（`paint_scroll_listener`）注册晚于自定义
  listener，bubble 相位**逆注册序**派发 → 内置先滚、listener 后收，
  `offset()` 已含本次 delta，判边界要减回去取滚动前值；③ **拦截能不能生效
  全看注册时机**：谁后注册谁先收到。div 套 div 天然对（子级在父级 paint 内
  注册，晚于父级）；gpui `List` 原本先 paint 条目、末尾才注册自己的滚轮 ⇒
  列表比条目先滚，条目的 `stop_propagation` 永远晚一步（超高用户气泡「滚不
  动、只有整屏滚」的根因，v63-9）。已 vendor 补丁：`elements/list.rs` 的
  `List::paint` 把 `on_mouse_event` 挪到条目循环**之前**。回归锁
  `session/messages/user_row/tests.rs` 的 `mod bubble_wheel`（内层未到边界列表不动 /
  到边界才接手）。新增「列表里嵌滚动容器」的写法，先确认容器在列表条目里
  （自动满足），再写边界拦截。
- **鼠标事件注入（自动化）**：`Window::dispatch_event` 返回 pub(crate) 类
  型，外部 crate 直调报 private；vendor 加了 `dispatch_mouse_input`（pi-flash-hlo6）
  包一层只回 bool，配 pif-ui `input.mouse` op（click/down/up/move/rclick，
  x/y 绝对或 rx/ry 相对坐标）——穿透/命中类 bug 的可信复现通道，全程走真
  实 hit_test 事件链；与 input.keys 同因必须 `window.defer` 派发（防
  entity_map 重入）。
- **会话域居中浮层槽（机制，2026-11-05 定案）**：所有「以 InputPanel 为
  居中基准」的会话弹窗（ask_card 问卷卡 / ext_ui 扩展阻塞弹窗 / pf 插件
  弹窗 plugin_popup）统一挂 `session/mod.rs` main_column 的 chat-wrap
  尾部——absolute inset_0 随中栏定界，`items_center/justify_center` 自动
  对齐 composer 中轴。**勿挂全窗根**：会被左右侧栏挤偏（用户实测不对齐，
  ask_card 090 定案）。新增会话弹窗 = 在该槽位追加一个 if 挂载；z 序 =
  子节点绘制序，非模态（插件弹窗）在下、模态（问卷卡 → 阻塞弹窗）在上。
  切走 content tab 时弹窗随主栏同隐（状态保留，切回即见）。全窗模态
  （Dialog 枚举族、settings、确认浮层）仍挂 `shell/render/` 根，勿混。

## 文本与绘制

- **StyledText runs 的 font_size/font_weight 无效**（shape_text 只认容器继承链）→ 字号/加粗挂容器 div（markdown sized_text/weight 参数即此）。
- **flex_col 里的单行省略文本必须 `.w_full()`**（2026-11-29，095-1 任务面板 pif-ui 实测）：`div().flex_1().min_w_0().flex().flex_col()` 的列容器宽度正常（hit_probe 量到整行 378px），但子 div 只挂 `.min_w_0().single_line()`（SingleLine）时，两行文本都被测成近乎 0 宽、只渲染 `…`；给每个文本子 div 补 `.w_full()` 后恢复。判据：**行宽/文案都对、却只剩省略号 = 列内文本没拿到定宽约束**（同 markdown 表格「格内折行须包 w_full」是同一个测量陷阱）。
- 字节/字符边界：gpui highlight/切片 range 按字节且必须落字符边界（粘贴 panic 0xc0000409 两连的根源）。
- **`highlight_lines` 产出的样式 runs 数组必须从 doc 0 连续平铺**（2026-11-13，打开 sh 脚本滚屏即崩，pif-ui pagedown 复现）：`highlight_lines` 只覆盖视口窗（窗前/窗后 filler 补到 `visible_byte_range`），但消费端 `runs_for_range` 的 cursor **从 0 累计**（`TextRun` 无区间信息，数组第 i 项被当作从 doc 0 平铺）——2026-10-15 补丁的 filler 只从 `visible_byte_range.start`（视口首）起，两个"0"语义不一致：**滚动后（buffer_span.start>0）整体错位该字节数**，ASCII 行高亮悄悄漂移，CJK 行 run 边界切进多字节字符中间 → DirectWrite `byte index N is not a char boundary` panic（用户打开中文注释 sh 实机崩；诊断日志 pagedown 复现同栈）。修法 = 数组首项 filler 从 **doc 0** 起（`0..array_start`），让「数组起点」与「消费端原点」落在同一层级。判据记忆点：**滚动后才崩 / 首屏正常 = 坐标系原点错位**，先查 runs 数组起点与消费端 cursor 原点是否同一坐标系。
- **注入语言高亮（`<style>`→css / `<script>`→javascript）是每可见行成本**：
  `InputElement::highlight_lines` **逐可见行**调 `SyntaxHighlighter::styles()`，
  而 vendor 原 `handle_injection` 每次调用都 `parser.parse` 整块注入内容 + 在
  整棵注入树上跑全量 query（无缓存、无范围裁剪）→ 视口 N 行落在注入块内就是
  N 次整块 parse。实测 118KB 设计稿 HTML（32KB `<style>`）**每帧 ≈8s**：应用
  整体假死，连 pif-ui `snapshot` 都要等 6s+、`file.open` 一个**已开** tab
  （复用分支，不读盘）也要 9s——全是在等 UI 线程。
  已修（`vendor/gpui-component/src/highlighter/highlighter.rs`）：注入解析成品
  按 (语言, 注入节点字节范围) 缓存（`update()` 换文本时整表清空），查询用
  `set_byte_range` 裁到请求行在注入内容里的字节段。复测同文件 `app.info`
  8.1s → 0.18s，CSS/JS 高亮颜色不变（pif-ui `shot` A/B 目视）。
  **复核/回归只能走 app 侧 pif-ui 实测**：vendor/gpui-component 的 `cargo test --lib`
  编译不过（上游 `tests/fixtures/layout.json` 未 vendor；原 `input/text_wrapper.rs`
  测试的 SmallVec 推断障碍已随 dqjd 重写删 TextWrapper 消失，现况以实际跑为准），
  高亮单测跑不了。
  量法：隔离实例开文件后连打 `pif-ui exec app.info`，返回值 >1s 即此病复发。
- svg 未登记进 `assets!()` 会**静默画空白**（有双向一致性测试守卫）。
- **图标光学大小 = 笔迹占 viewBox 的比例，不是 size 参数**：`ui::icon` 的 size
  只决定把 viewBox 画布整体缩进多大的方形盒，meet 模式 scale 由 viewBox 长边
  决定。lucide 图标笔迹统一占 24×24 画布 75–85%（stroke 2/24 也一致），单独
  某图标显得偏小/偏大多半是它的 glyph 形状天然如此（plug 窄长，宽 fill 仅
  50%）。**glyph 本体不动是铁律**（2026-10-15 两轮手术均被用户否决：viewBox
  收紧 = glyph 连 stroke 等比放大，settings 15px 档直接巨大化；path 画宽 =
  破坏 lucide 造型，"越改越难看"）。观感要调只能在**渲染 size 档**上做文章，
  且必须走规范 §3 的五档，不新增杂值。
- **超大单行（minified js，94 万字符）每帧假死**：`visible_range` 是**逻辑行**
  粒度，旧实现把整行字节范围送进高亮查询与 shaping——`match_styles` 对
  94 万字符行产出 ~20 万条 capture，再进 `unique_styles` 的 O(区间×样式)
  二重扫（每帧 ~10^10 次比较，分钟级）；`layout_lines` 对该行 ~6000 段全量
  shape_line + 整段 String 物化（941KB/帧）。87K 的行只要落进 visible_range
  就已经是 ~10^8/帧 的卡。修法（2026-10-14，pi-flash-jtt）：prepaint 按行高
  几何算「视口字节窗」（上下各留 2 行余量供方向键/选区端点取 x），
  `highlight_lines` 逐行查询范围与窗求交；`layout_lines` 窗外段垫等 len 的
  空 `ShapedLine`（段数/字节 len/y 槽位全保留——光标/点击/选区的行内定位
  按 len 累加，x 取 0 只发生在屏外行）。**配套不变式（2026-10-15 补，缺它
  必炸）**：`highlight_lines` 返回的样式区间必须**从 visible 文本 0 起连续
  平铺**——消费端（layout_lines → runs_for_range → shape_text）按顺序吃
  run.len，不读 range.start；窗裁剪后窗前/窗后要补默认样式 filler 段，否则
  run 边界相对文本整体错位：ASCII 文件只是高亮悄悄错位不易察觉，含 CJK
  的文件在 direct_write shape_text 里被从多字节字符中间切开直接 panic
  （`byte index is not a char boundary`，0xc0000409）。另注意
  `gpui::combine_highlights` 是边界扫描线，输入有缺口输出就丢段——filler
  必须自己补，它不会兜底。配套：`closest_index_for_*`/
  `index_for_position` 的字节累加改用覆写后的 `len()`（垫段 text 为空）；
  `LineLayout::paint` 跳过空 text 段（省 ~6000 次 paint_layer/帧）。
  量法同注入修复：隔离实例开 echarts.min.js（1MB/45 行/末行 94 万字符），
  `pif-ui exec app.info` 稳态 45-70ms（修复前分钟级假死）。已知边界：在
  超长行内打字仍是整行 rewrap（wrapper 按逻辑行增量，~0.1-0.5s/键），
  打开/滚动/查看已顺。
- **`calculate_visible_range` 行空间混用（大单行滚到文件底 panic）**：
  visible_range 是逻辑行空间，但非等高路径初始值曾是 `text_wrapper.len()`
  （=软换行行数）——滚到文件底部 break 不触发时 end 跑到几千，与循环里
  赋值的逻辑行号混用。旧 `layout_lines` 靠 `slice_lines` 越界钳制掩住；
  改逐行迭代后直接 panic（`line should exists in text_wrapper`）。已钳到
  `lines.len()`，layout_lines 侧留防御性跳过。
- `icon_hover` 自定义元素在 list 虚拟条目里占位不绘制 → 用 `icon()`/`icon_current`。
- `WindowBounds::Maximized` 创建路径无效 → `zoom_window()`。

## 交互与实体

- **交互 handler（on_mouse_down/on_key_down/listener）漏 `cx.notify()` = 状态变 UI 不动。**
- **交互回调里 panic = 进程静默消失（无报错框）**：鼠标/键盘派发经 FFI 边界，
  unwind 出去就撞 `panic_cannot_unwind` → abort。事件日志 `Application Error`
  里异常码 `0xc0000409` + 异常数据 `7`（fastfail FAST_FAIL_FATAL_APP_EXIT）
  即此情形；**栈溢出是 `0xc00000fd`**，别混。release 崩了没日志时定位链：
  `%LOCALAPPDATA%\CrashDumps\pi-flash.exe.*.dmp` →（本地
  `target\release\pi-flash.exe` 与 payload 字节一致 + 带 `pi_flash.pdb`）
  自写小工具用 `pdb` crate 读全局符号表把栈上 RVA 翻成函数名；panic 消息
  字面量（release 里 panic 才格式化、dump 未必有，但**入栈的静态字符串指针**
  能在 `.rdata` 里认出来）常能直接认出是 `unwrap`/`expect`/索引类。
- 双重租约：事件派发期间同步 update/drop 正被派发的实体 → `cx.defer`；自动化 keys 同理（INPUT_KEYS 走 window.defer）。
- **实体自己的回调里回头读它自己 = 双租 panic = 进程直接消失。**
  `TextInput::set_on_submit/on_change` 的回调是在 TextInput 自己的 `update`
  里发起的，回调里再 `input.read(cx)`（哪怕绕经 `Chat` 的方法）立刻撞
  `cannot read … while it is already being updated`（`app/entity_map.rs:182`
  `double_lease_panic`）。**回调已经给了值就用回调参数**（`on_submit(&str)` /
  `on_change(&str)`），别回头摸实体。实例：插件市场搜索框回车即崩（040-1，
  2026-10-20），`pi_ext_search_now()` 读输入框 → 改成 `pi_ext_search_with(v)`，
  按钮路径才允许 `read`（按钮事件不在输入框的 update 里）。实例 2：问卷卡
  末题在自定义输入框内回车确认即崩（ask_card，2026-11-08）——boot.rs
  on_submit → ask_enter → ask_confirm/ask_switch_tab 回头 read + set_value。
  教训：下游还要摸实体（换题 set_value）时，回调参数救不全，改在回调里
  `cx.defer` 整段动作（flush 尾租约已释放，read/set_value 都安全）。
  实例 3：git 提交框回车即崩（038-3，2026-12-02，crash-1796195833）——
  `git_commit_staged` 无参签名内部 read 输入框拿 msg + set_value 清空，
  boot on_submit 回调栈内撞双租。修法：签名改收 `msg: &str`（回调参数
  直递），清空输入框 defer（`App::defer` 捕获输入框实体克隆，无 window
  传染）；按钮/automation 路径不在输入框栈内，各自 read 后传参。
- `window.update`/`chat.update` 不 flatten（catch_unwind 四层嵌套）；vendored `WeakEntity::update` 签名与 Zed 上游不同，别照抄；渲染期读取的实体会注册 window invalidator（InputState notify 即重渲染）。
- **vendored gpui 0.2.2 的 `Entity` 子元素每帧无条件重渲染**（view.rs `impl Element for Entity` 直接 `view.render()`，没有脏检查复用）；唯一复用路径是 `AnyView::cached(style)`（未 notify 即回收上一帧 layout+paint，`window.refresh()` 会击穿）。后果：composer 每键 `Chat` notify = **全窗口重建**（消息区 markdown 元素 + dock + chrome 全连坐）。消息列表是 `list()` 闭包不是实体，吃不到 cached——要隔离只有把轮次包实体 + cached（大手术）。在此前提下，Chat::render 每帧路径严禁 O(会话规模) 的分配：命令表/模型目录/全文拷贝都要门控或借用化（composer 打字卡顿 2026-10-12 排查的落点：slash_commands 深克隆、new_session_default 全目录扫描、set_value 镜像克隆）。
- **「每键全窗重建」同样吃设置页，且磁盘 I/O 比分配更狠（2026-11-04 模型详情页卡顿排查，2026-11-05 已修）**：弹窗里任何 TextInput 敲键（无 on_change 也一样——InputState notify 即窗口失效，见上行）→ 全窗重建 → 设置 Models 页每帧跑一遍 `mc_models_sidebar`，里面 `mj_doc()`/`models_json::read()` 是**同步读盘**且级联爆炸：`sidebar_providers()` 读 1 次 + 侧栏直读 1 次 + 每个 Provider 一遍 `mc_provider_counts → catalog_with_ledger → model_listing`（内部 `ledger_merge`/`sidebar_providers`/`provider_models_for_list` 各自再读）+ `mc_sorted_enabled` 整套再来一遍——实测 1 商 1 模型的隔离实例 **每帧 11 次读盘、sidebar 3-6ms、整帧 8-12ms**（debug），且光标闪烁 idle（2 renders/s）也在烧同样的帧。仪器：`PI_FLASH_PERF=1` 下 stderr 有 `frame.render/frame.settings/frame.models.sidebar/frame.mj_modal/frame.mj_reads_total` 五个探针（render.rs、models.rs 打点）。**修法（两层）**：① `services::mj_doc_cache`——models.json 读走 (path, mtime, len) 校验缓存，每次调用 stat 一次，任何写盘（含 pi/pi-web 外部）下一次读立即可见，PF 侧各 save 落点再显式 invalidate 兜底（`mj_doc`「不做内存副本」防覆盖语义不破）；② `mc_models_view` 合并目录一帧算一遍下传 sidebar，计数/启用列表在共享 listing 上单趟统计（`mc_provider_counts` 已删）。修后同场景：读盘 **11→0 次/帧**，sidebar 1.4-1.8ms→0.10-0.23ms（release），整帧 release 2.4-3.4→1.8-2.6ms。新增设置页渲染路径时照此办理：**读盘必须走 mj_doc_cache，清单必须一帧一份**。
- **合成环境不卡 ≠ 真机不卡：目录体量第二刀（2026-11-05 用户真机复测「光标偶尔卡」）**：把用户真 ~/.pi-flash + ~/.pi/agent **只读克隆**进隔离实例复测，每键整帧 **7.3-10.6ms**（合成种子只有 1.7-3.9ms）——大头在 `frame.models.listing`（`catalog_with_ledger` 一遍本身 3-5ms）：真机注册表 openrouter **静态 388 模型**（全量 1592），`provider_models_for_list` 每帧对它做「先整候选克隆再线性去重」O(n²)（~75k 次比较 ≈0.9ms）+ cred 循环对 out 再线性去重 O(n×m) + 每 Provider 一次整目录克隆（ledger_merge/model_listing/mc_provider_ids/pmf 各自 `catalog_for()`=整份 to_vec）。修法（models.rs）：① `catalog_slice_for()` 零借用视图，热路径只 clone 进结果集的条目；② `model_listing` 融合「账本并入+成员过滤」单趟（`ledger_merge` 已删）——非成员商目录行不再白克隆；③ 两处线性去重换 HashSet。修后真实克隆环境：listing 3-5→**1.5ms**、pmf(openrouter) 900→350µs、**整帧 7.3-10.6→3.9-4.2ms**。教训：性能验收必须用**真机内容克隆**，合成种子（1商3模型）测不出目录体量坑；新去重一律 HashSet，目录迭代一律 `catalog_slice_for`。子探针：`frame.settings.pane/frame.models.listing/frame.listing.{merge,members,creds,pmf}`（mod.rs/models.rs）。

## keymap 与快捷键

- **键盘派发顺序：绑定（keymap）先于 `on_key_down` 监听器**（`vendor/gpui/src/window.rs:3843-3857`：绑定命中 → 派发 action → 默认停传播，`finish_dispatch_key_event` 不再执行）——纯监听器兜不住「有绑定命中」的键（实例：消息划选 Ctrl+C 兜底监听器在 composer 焦点下永收不到，`ctrl-c→input::Copy`（Input context）总命中且空选区早退吞键）。要拦截 = 注册**同 context 深度、更晚注册**的绑定抢占（`keymap.rs:165` 同深度比注册序后注册赢），handler 分流：有目标态用之、否则 `window.dispatch_action` 转发原动作。**None-context 绑定深度=全栈长（`keymap.rs:208`），会在终端等任何焦点抢占**。两副面孔（082 三期引入、四期改为祖先上下文锚定）：三期曾用 None-context 做壳层专属键（Ctrl+←/→ 切标签），终端截断达成，但验收实证缺陷：焦点悬空/为空时派发路径只剩 node0，action 够不着根上 handler → **连续切换卡死**。四期正解 = Zed Pane 模式（见焦点节）：绑定锚定可聚焦祖先的 key context（"ContentTabs"），另配 `Some("Input")` 同深度后注册覆盖输入框（082 二期语义）。**要键到达终端/内容区的（Ctrl+C/V、方向键）禁 None/祖先上下文绑定**。修饰符精确匹配（`keystroke.rs:131`）使配对键不互斥：Ctrl+Shift+←/→ 不被 `ctrl-left` 绑定拦截，留给终端跳词（input_encode m=6 直出 `\x1b[1;6D/C`）。监听器只在「无绑定命中」区域兜底（如 chat 根焦点）。**实例 2（ask 问卷卡 Tab 死键，2026-11-05）**：gpui-component `Root` 把整个窗口根设为 `key_context("Root")` 并绑 `tab→Tab`（root.rs，handler=`focus_next`）——任意焦点下 tab 绑定都命中，问卷卡浮层 on_key_down 里的 `"tab"` 臂永远收不到。先按正解做过一版（浮层自带 `key_context("AskCard")` + `tab→AskTabNext` 绑定，锚定自元素上下文），终局用户拍板直接砍 Tab 键（与 Enter 表观重叠），action/绑定全撤，浮层键盘模型只剩 Enter/数字键监听器（这两键无 Root 层劫持，监听器直达）。**教训留存：任何「浮层监听器收 tab/方向键」的设计都要先查 Root 层同名绑定，监听器路线必死；真要接 tab 就走锚定上下文绑定。**
- 键串里的 `cmd-` 是 **platform 修饰键**（解析成 `modifiers.platform`，Windows 显示语义=Win），不是 ctrl 的别名；PF 不发 macOS，**禁注册 `cmd-*` 绑定**：`Kbd::binding_for_action` 反查走 `highest_precedence_binding_for_action`（= 注册序最后一条），gpui-component `Kbd::format` 把 platform 渲成字面 `"Win"` → tooltip 出现「Win+P」假键位（实际生效的仍是 ctrl-p）。全仓 keymap 注册点唯一：`main.rs` 初始化。

## 焦点

- 焦点分两层：`window.focus(&h)` 直接写 `Window.focus`（`is_focused()` 读的就是它，`focus()` 同值提前 return），而**帧焦点路径**（`rendered_frame.focus`）只由这一帧 prepaint 过的 `set_focus_handle` 写出。给一个这一帧**不在元素树里**的句柄聚焦（组件的 fallback 句柄、滚出视口的虚拟列表行里的输入框）= 路径为空：旧持有者收 blur、新持有者收不到 focus，键事件按 root 兜底，而 `Window.focus` 还留着那个悬空 id（下次渲染又「复活」）。改焦点一律先问「这个元素这帧渲染了吗」。
- `Chat::render` 的焦点级联每帧仲裁「谁持焦」（优先级：改名框/主动弹层 > 设置 > 各输入白名单（任务表单/搜索条/文件编辑器/市场/git 提交框/菜单搜索栏/终端/行内改名） > **异步弹出物（问卷卡/ext 弹窗/计划审批）** > composer 回家）。要在**存续期**持焦的行内输入框必须进这条级联；只挂一次性聚焦、靠 blur 收场的写法会被级联末级的 composer 回收逐帧打掉（文件树行内改名「焦点捕捉不到」的根因）。真夺焦（对话框/终端/编辑器/设置）走级联靠前分支，blur 收场照常。
- **异步弹出物不得排在输入白名单之前（2026-12-17 后台 agent 弹卡丢光标）**：问卷卡/ext 弹窗/计划审批是 agent·扩展驱动、可能**异步到达**——用户正在文件编辑器/md 里打字时卡弹出，若其抢焦点分支排在白名单前面，逐帧 `window.focus(dialog_focus)` 会把编辑器抢失焦：gpui-component `InputState::on_blur` → `blink.stop()`（epoch=0 循环死，visible 卡 false）+ `unselect`，**光标消失不再出现、打字失效**（用户报「光标闪烁丢失」）。正解 = 三分支沉到白名单之后、回家之前：白名单命中即让位（用户点卡自然归卡，`ask_other_select`/行点击均带焦点归途）；白名单判据都带视图条件（如 `file_editor_focus` 要求 `content_view==File`），用户切回会话视图后判据失效，弹出物分支重新接管 = 卡键盘模型（Enter/数字）照常活。前台弹卡（焦点在 composer 等中性锚点）不受影响——中性锚点不在白名单内，照样收给弹出物。终端白名单原是 home 分支守卫（`!(Term && terminal 持焦)`），异步弹出物前置后须提为独立分支，否则终端敲命令时弹出物先命中照抢。
- gpui-component `InputState` 内件首帧才建（`TextInput::ensure_state`）→ 首发聚焦走 `TextInput::focus_soon`（want_focus 在输入框自己的 render 里兑现，内件建好即同帧生效，Zed `focus_filename_editor` 请求同位）；此后兜底用 `has_inner()` + `focus_handle_in()`（内件未建时不要碰 fallback 句柄）。
- **弹层内嵌 TextInput 的持焦白名单（031-2 统一菜单搜索栏，2026-11-11）**：
  composer 弹层（挂在 input_area 的 absolute 槽）里放 `TextInput`（模型菜单
  过滤框 / 菜单搜索栏），焦点会话被逐帧仲裁收口——用户点进输入框后必须进
  `focus_arbitrate` 白名单（判据 = `is_focused(window)`，命中即本帧不抢），
  否则下一帧被 composer 回收、打字进不去。确认/切 tab/收起要回 composer
  焦点时置一次性 flag（`menu_refocus`，`std::mem::take` 消费）放行白名单，
  末级回家分支接管。↑/↓/Tab 绑定在 "Input" 上下文，弹层根挂同名
  `on_action` 即可接管来自内嵌输入框的派发（composer 焦点时由胶囊侧
  handler 接管，两处共用同一批 Chat 方法）。搜索词是输入实体的镜像值
  （on_change 下发），Esc 回调发生在 TextInput 自身 update 内——收起动作
  必须 `cx.defer`，同步摸实体会撞双租约（model_picker 同款）。
- **切 tab ≠ 聚焦内容区（082 四期 Zed Pane 模式）**：tab 切换是导航不是输入——`activate_content_tab`（editor/tabs.rs）只改状态，视图真变化即把焦点收回 content-main 可聚焦锚点（`layout.focus`，track_focus 永在树上；blur() 方案验收已证伪：空焦点派发路径只剩 node0，根上 on_action 够不着，连续切换卡死）。锚点宿主 = `content.rs content_main`，**勿上移 content-col**（见下行 NC 陷阱）。焦点归属由逐帧仲裁收口：Chat→composer、File+md 预览→预览容器（被动只读，`MdPreview` 上下文方向键滚动）、Term/File 源码→中性锚点（点击内容区才接管键盘）；显式打开手势（树点开/eye 切源码/md 链接）才置 `pending_focus_file`，且仅源码态消费（预览态树里无编辑器元素，聚焦实体句柄必悬空——即上行陷阱）。反例教训：给未渲染元素 `window.focus`（082 二期 cycle/切标签路径）+ 逐帧仲裁终端兑底分支 = 终端「永远持焦」假象，切进终端后所有键入 PTY、Ctrl+←/→ 也被 `terminal_key` 截走，键盘无逃生口。
- **track_focus 的 div 会吞 Windows 非客户区点击（窗口钮/拖拽杀手）**：`Interactivity::paint` 给每个 track_focus 元素注册全局 MouseDown 监听（div.rs：命中盒 hovered → `window.focus` + **`window.prevent_default()`**；内层先跑并 prevent，外层跳过——「最内层 track_focus 赢」）。Windows 平台把 NC 按下（WM_NCLBUTTONDOWN，点自绘窗口钮/拖拽区）伪装成普通 MouseDown 派进 app（events.rs `handle_nc_mouse_down_msg`）：**只要有人 prevent_default 就算 handled，平台不再记录 `nc_button_pressed`** → NC up 查无记录，最小化/最大化/关闭/HTCAPTION 拖拽/双击最大化全喳（16fdfba 实证：锚点挂 content-col，而 topbar_r 是其子树）。铁律：**track_focus 容器不得包住 `WindowControlArea` 区域**；锚点挂在纯视图宿主上（zed 不踩坑是因为其 titlebar 不在 pane 子树内）。

## gpui-component

- **`InputState::set_value` 在 `disabled` 时会被静默丢弃（单行走 `replace_text` → `replace_text_in_range` 首行的 `if self.disabled { return }`，多行分支自己也有一道）**：后果是「只读输入框永远显示旧值」——`set_value` 写进去的新值只在实体里，画面上还是上一帧的文本，`value()` 读回来却是对的，所以快照/断言完全看不出问题。042-1 内置模型详情「点哪个模型都显示上一次那个」就是这个（内置 = 只读 `set_disabled(true)`，自定义 = 可编辑，于是两个列表行为分叉）。vendor 已打补丁：`set_value` 里临时解禁再赋值（disabled 只该挡**用户输入**，不该挡宿主程序化赋值），多行同理。**升级 gpui-component 必须重套**。
- Input `set_value` 全文走 utf16 编辑管线（4.6MB ≈48ms）→ 大文本走 vendor state.rs 的 reset 路径（换 Rope + wrapper.reset）。
- **行号能力从 `InputMode::CodeEditor` 变体字段提升为 `InputState` 顶层字段（083-B，2026-12-12）**：原 `line_number: bool` 长在 CodeEditor 变体里，AutoGrow（auto_grow 按内容长高）模式开不了行号——结果搜索面板的摘录段编辑器 = AutoGrow + 行号（Zed 结果编辑器同义），开不了。vendor 补丁三件（**升级 gpui-component 必须重套**）：① `state.rs`：`InputState` 新增 `pub line_number: bool`（init false；`code_editor()` builder 改设此字段，变体字段弃用置 false）、`pub line_number_provider: Option<Rc<dyn Fn(u32) -> SharedString>>`（段内 `buffer_row`（0 基）→ 源文件行号映射）、`pub line_number_digits: Option<usize>`（结果集最宽行号同宽，Zed `widest_line_number()`）；`line_number()/set_line_number()` 写字段（去掉 debug_assert，全模式可用）、`show_line_number()` 读字段。② `element.rs`：三处读取改读顶层字段；`layout_line_numbers` 的 `line_number_len` 支持被 `line_number_digits` 覆盖（`.max()`）；prepaint 绑 provider 闭包，绘制 = `provider(row.buffer_row).unwrap_or(format!("{}", buffer_row+1))`，统一 `{:>width$}` 右对齐补齐（is_row_start 才画号、续行空位——dqjd S2 已有）。③ app 侧消费：`search/results/edit.rs sync_segment_frame` 每帧同步 provider/digits（字段交换不 notify，无帧循环）。注意：段内 `buffer_row` 是**段内顺序号**（0 基），行号要自己加段首行偏移。
- **InputState 不画 `TextRun.background_color`（083-B，2026-12-12）**：gpui 的 run 底色不在 `ShapedLine::paint` 里——`StyledText` 自己在绘制字形前调 `LineLayout::paint_background`，而 gpui-component 的 `input/element.rs` 文本绘制循环只调 `line.paint`。后果：挂在 `DecorationProvider` 上带 `background_color` 的 run **完全隐形**（搜索结果命中高亮在「结果内直接编辑」改造后全部消失，用户报「搜索词没有高亮」）。vendor 补丁：`input/line_layout.rs` 新增 `paint_backgrounds`（与 `paint` 同构：逐软换行段 `ShapedLine::paint_background`、空段跳过），`element.rs` 在文本绘制前调用，门槛 = `last_layout.decorations` 里真有 `background_color`（无底色的 md 装饰/普通输入不多走一遍）。**升级 gpui-component 必须重套**。
- **md 软换行 ⇄ WYSIWYG 解耦（2026-10-14 用户定夺）**：md 源码编辑器折行恒开（`editor/kind.rs` EditorConfig，stock 路径回行）；折叠与折行**结构互斥已解除**（原 element.rs 折叠分支 debug_assert 已随下方
dqjd 重写疤 A 删除，折叠+软换行经链自然组合），WYSIWYG 装饰挂上期间的关折行**只**收口在 `editor/markdown/doc.rs sync_live_decorations`（挂装饰原子关、摘装饰原子恢复；早退 `has_decorations()==live` 蕴含折行已同步）。别在别处单独动 md 编辑器的 soft_wrap，也别给 MdLiveProvider 之外的装饰路径默认开折行。

## 版本要点（0.2.2）

- `cx.spawn(async move |weak, &mut AsyncApp|)`；prompt_for_paths 返回 oneshot Receiver；HighlightStyle 无 builder（字段赋值）。
- 杂项：prepaint/paint 第 5 参是 prepaint state 非 hitbox；Pixels 字段私有（f32::from/除法）；move 闭包捕获 `&WeakEntity` 参数 E0521（闭包外 clone）；`unbounded()` 返回值不能别解构。
- **vendor 本地改动（升级必须重套）**：`elements/div.rs` `TOOLTIP_SHOW_DELAY` 500→350ms（用户定夺 2026-10-13，350ms 弹出体感更跟手；源码处有注释标记）。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `set_value` 在 disabled 态也照常赋值（单行分支临时解禁再 `replace_text`；多行去掉整句 return、末尾恢复）——不然后果见上「只读输入框显示旧值」（2026-11-01）。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `set_selected_range` 显式清 `selection_reversed`（不变式：该 setter 光标恒在选区尾）+ 新增 `set_selected_range_reversed`（光标锚选区**起点**，滚动保起点可见）——app `TextInput::select_all_on_focus` 全选改走它（改名框头部可见，2026-10-13 用户定夺）；`cursor()`/滚动早有 reversed 分支，此补丁只补公开设置口。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `set_soft_wrap` 抽出无 window 变体 `set_soft_wrap_cx`（上游签名里 window 参数本就被忽略）——app 渲染帧同步点（sync_live_decorations）手里只有 `Context<Self>`；`set_soft_wrap` 原签名保留并委托。
- **vendor 本地改动（⚠️ 留档：已被下方 dqjd 重写整体取代——TextWrapper/
  viewport_byte_window 已删，勿按此套补丁）**：`input/element.rs` 视口字节窗（`viewport_byte_window` + `EXTRA_SHAPE_ROWS`：`highlight_lines` 逐行查询与窗求交 + 窗前/窗后默认样式 filler 保「从 0 连续平铺」不变式、`layout_lines` 窗外软换行段垫等 len 空 ShapedLine、`calculate_visible_range` 非等高路径钳逻辑行数）+ `input/text_wrapper.rs`（`LineLayout::paint` 跳空 text 段；`closest_index_for_x`/`closest_index_for_position`/`index_for_position` 字节累加改用覆写后 `len()`）——超大单行（minified js）每帧假死修复，2026-10-14，pi-flash-jtt；平铺 filler 补丁 2026-10-15（CJK 文件 char boundary panic）。
- **vendor 本地改动（升级必须重套）**：`highlighter/highlighter.rs`（`capture_names`/`InjectionQuery.capture_names` 预建捕获名表 intern，`match_styles`/`handle_injection` 零分配；`unique_styles` 改边界扫描线 O(N log N) 并 `#[doc(hidden)] pub` 导出——语义由 app 侧 `crates/app/tests/vendor_highlight_diff.rs` 差分钉死）+ `input/element.rs`（`snap_line_height` 行高设备像素吸附，request_layout/prepaint/paint 三处统一）+ `scroll/scrollbar.rs`（paint 的 offset-change 不再立即 `cx.notify`，就地调度渐隐定时器——PF 主题 Always 常显下零视觉影响）——滚屏手感对齐 Zed 三项，2026-10-16。
- **vendor 本地改动（升级必须重套）**：`elements/div.rs` 滚轮累加后滚动位对齐设备像素格点（`(offset*scale).round()/scale`，039 补丁）——滚轮增量（`pixel_delta`）常为分数逻辑像素，累加后 1px 描边跨两格被 AA 发虚：列表 checkbox 竖排视觉不齐、125%/150% 分数缩放放大（上游同款缺陷，uniform_list 自滚路径未查）。2026-12-29。
- **图片格式全集（editor 打开路由，2026-10-16）**：`ImageKind::try_binary`（zed `create_gpui_image` 同款 match）认 Png/Jpeg/Gif/Webp/Bmp/Tiff/Ico/Pnm 八种，magic bytes 裁决（`image::guess_format`），avif/tga/dds/hdr/exr/qoi/farbfeld 过扩展门但解不出 → None 落灰屏。gpui `img()` 解码内部自己 re-sniff magic（`elements/img.rs` 里 `image::guess_format`，Gif/WebP 动画走专路），`Image::from_bytes` 声明的格式只是 hint，真图后缀配错字节也能渲染出真格式。
- **vendor 本地改动（升级必须重套）**：`platform.rs` `ImageFormat` 补 `Ico`/`Pnm` variant（zed HEAD 同款，Tiff 0.2.2 自带）+ `mime_type` 两臂 + `from_mime_type` 改 zed HEAD 遍历式（iter + `from_mime_type_alias` jpg/tif 别名）+ `to_image_data` 两臂；`platform/windows/clipboard.rs` `From<ImageFormat> for image::ImageFormat` 两臂；`platform/linux/x11/clipboard.rs` atom 表补 `ICO__MIME`/`PNM__MIME`（zed HEAD 同名）+ set_image match 两臂 + get_any 读数组 7→9；`platform/mac/platform.rs` `From<ImageFormat> for UTType` 补占位臂 + `try_clipboard_image` 对 Ico/Pnm 提前返回 None（UTType 无内建等价，zed HEAD 已重构掉该转换无官方写法）。wayland 走 `ImageFormat::iter()` 自动适配。
- **vendor 本地改动（升级必须重套）**：`text/`（TextView 消息划选一期，2026-10-15）：①`text_view.rs` 新增 `LastSelectionOwner` 全局 + `pub take_last_selected_text(cx)`（mouse-down 选区起点记归属，读时实时验 `has_selection`，陈旧归属安全）+ `on_action_copy` 空选区守卫（否则 `selection_text()` 返 `Some("")` 会写空串清剪贴板）；②`text/mod.rs` 新增链接路由钩子 `set_link_handler`/`dispatch_link`；③`inline.rs`/`node.rs` 两处链接点击 `open_url` 改走钩子（PF 在 main.rs 装 handler → `markdown::dispatch_md_link`：本地文件开应用内 tab，其余系统浏览器）。背景：TextView 从不持焦 → 其 "TextView" 键上下文的 ctrl-c 绑定永不可达，宿主在渲染根 `on_key_down` 兜底（shell/render.rs；**gpui 键盘派发绑定先于监听器**——composer 焦点场景须走 main.rs 同深度后注册的 `ctrl-c→CopyMessageSelection` 抢占 + 渲染根 on_action 分流，监听器只兜底 chat 根焦点，见 keymap 节）。另：`list()` 条目闭包里 `rt_view` 不可变借用锁死 cx——要在条目里构造 TextView 这类需要 `&mut Window` 的组件，包 RenderOnce 在 render 期自取（session/messages/textview.rs）。
- **vendor 本地改动（升级必须重套）**：`text/`（消息划选一期回归修复，2026-10-15）：①`text/mod.rs` 新增 `set_path_link_detector` 钩子——code span 文本命中探测器（PF 传 `markdown::as_file_path`）即追加 LinkMark 走 `dispatch_link`（旧渲染器 inline_code_box 可点 chip 的 parity；裸文本路径新旧渲染器都不可点，无回归）；②`node.rs` code mark 背景 `accent` 实色 → `secondary` 淡底，且**探测器命中的可点路径不加背景填充**、改链接色+下划线（与真链接同款，普通 code 字符保持淡底区分；app 侧 `sync_gpui_tokens` 须映射 `c.link = t.accent`——组件 `link` token 默认值近白，浅色主题下路径不可见，此坑已踩）；③`node.rs` `render_table` 表头行（row_ix==0）`secondary` 底色 + 单元格容器 `SEMIBOLD`（gpui StyledText 字重取容器继承链）、去单元格 `.truncate()`（单行省略号截断 CJK 长列）→ 自然换行；④列宽 = 列最大文本长钳制 **[6,44] 后归一化成和为 1 的分数**、全表共用——原实现 `relative(字节长)` 是 >100% 的分数靠 flex 收缩碰巧均摊，去 truncate 后各行必然漂移（自研渲染器 render_table 同坑已废，注释「flex_1 按内容分配导致每行列位漂移」即此；flex 子项宽度做**全表网格必须归一化**）；列长度量须按**显示宽度**（>0x2E80 计 2）而非字节——CJK 一字 3 字节，按字节比较系统性低估纯 ASCII 列（"2026E" 列被压到折行，`Paragraph::text_len` 已改，自研 cell_weight 同款）；⑤格内折行须包 `w_full` 定宽容器——cell 是 flex，段落子项按内容测宽会把长行撑出格缘（文本 min-content 测量不可靠不收缩），StyledText 拿到约束宽度才折行；⑥TextView mouse-down（起选区 + 点外清除）**不区分鼠标键**，右键会重置/清掉划选——已补丁为仅左键（浏览器同语义：右键开上下文菜单保留划选，PF 消息区右键菜单依赖此）。
- **vendor 本地改动（升级必须重套）**：`input/text_input.rs`（编辑器行距对齐 zed，2026-10-15）：原 `TextInput::render` 恒 `.line_height(1.25rem)` 把行高压死——code editor 模式改为吃容器继承的 `window.text_style().line_height`（gpui TextStyle 默认 phi=1.618 即 zed `BufferLineHeight::Comfortable` 默认档），单行/多行输入保持 1.25rem 紧凑不动。app 侧 `editor/view.rs` render_editor_surface 显式 `.line_height(relative(1.618))`。布局/绘制/popover 定位全走 `window.line_height()`/`last_layout.line_height`，无需另改。
- **vendor 本地改动（升级必须重套）**：`text/node.rs` + app `editor/markdown/mod.rs`（**表格列像素地板**，2026-10-20）：纯比例归一化分式没有 min-content 概念——一个大列（如关联说明锁到 44）撑大归一化分母后，窄列 frac（6/86≈7%）在千 px 级表宽下跌破内容宽，"002068" 断成 00206/8（150% DPI 正落临界区；前两修只治了字节度量与段落逃逸，这是第三个独立坑）。修法：每列 `min_w(像素地板)` = 列内最长**不可断 token**（换行只落在空白/CJK 边界，ASCII 连续段 002068、59.71、URL 是单一 token，长 CJK 列一字即断不会被撑宽）实测 advance + 内边距，TextView 侧用容器继承 `window.text_style()`（AgentMarkdown 容器已挂会话字体/字号）`text_system().layout_line` 实测；自研渲染器无 window，用 0.7em 估算（ASCII advance 0.5~0.63em，0.7 保守上限）。**实测宽必须 ×1.2**：layout_line 无 hinting/取整，paint 实际步进更大（15px 字号 6 位数字实测 48.5 vs 像素级实測 ≈52，差 ~7%；表头 semibold 再宽 3~5%）——首版 1.0 系数余量只剩 1px 照样折（pif-ui 隔离实例复现 + sharp 扫边框像素级定位才抓到）。地板只抬不压：其余列按 flex_shrink 让位，cell 原 `min_w_0` 移到内层定宽容器（格内超长仍收口换行）；`PI_FLASH_TABLE_DIAG=1` 可开列宽诊断 stderr。
- **vendor 本地改动（升级必须重套）**：`text/node.rs` + app `editor/markdown/blocks.rs`（**表格溢出口径改 pi-web 模式 + 表格守卫**，2026-12-10）：①列地板只抬不压，行/表框**不再折减、不再探测行宽**——Σmin 可超过行宽，由表框 `overflow_x_scroll()` + `restrict_scroll_to_axis(true)` 接住（pi-web `.markdown-table-wrap{overflow-x:auto}` 同款），格子永不破格；底色/分隔线/斑马纹全部落在**单元格层**（滚动溢出区才带色带线），表 id 用节点指针（同父多表不撞 Stateful 滚动状态）。**推上一版「按比例折减地板」与此版「彻底不折减」都踩过同一个坑的两种表现**：折减版窄列被压成走形条，不折减版窄列被整体推出视口。②真因不在布局而在**解析**：GFM 规范里表格只在「空行或另一个块级结构」处结束，pulldown-cmark 与 `markdown`(mdast) 都把紧跟表末行的**无竖线普通行**（pi 的 subagent 完成文案：`Structured result: {"childId":…}`，与表末行之间只有单换行）吞成一条缺格行；其中 ~200 字符 JSON 是唯一**不可断 token**，该列像素地板被抬到 > 表宽 ⇒ 其后列全被顶出视口（实测 2 列表第 2 列彻底不显示，`PI_FLASH_TABLE_DIAG=1` 的 `col=` 行直接把地板打在 stderr）。pi-web 走 react-markdown+remark-gfm（micromark 续行要求行内有竖线）故无此表：PF 用 `editor/markdown/table_guard.rs`（`terminate_tables`，fence 感知、无命中零分配）在 `AgentMarkdown::new` 里给这类行补一个空行请出表格，**只改显示文本不回写**。③防御：两个渲染器的列宽度量只吃**满格行**（列数取表头，GFM 短行补空格——pulldown 会给缺格行补空 cell，mdast 不补，故两侧都要滤/补）。坑：`mdast`/`pulldown` 都用**行内有无 `|`** 判续行，任何「表格后紧贴机器尾巴」的文案都会重演。
- **vendor 本地改动（升级必须重套）**：`text/node.rs` + app `editor/markdown/{blocks.rs,code_block.rs,hscroll.rs}`（**表格横向滚动条**，2026-12-21，beads pi-flash-ml0d）：用户报障「宽表末列被挤出消息框、没有横向滑动轴」。真相：表框只有 `overflow_x_scroll()` + `restrict_scroll_to_axis(true)`——gpui 核心不画滚动条，`overflow_x_scroll` 只 = 裁剪 + 滚轮监听（`elements/div.rs` `paint_scroll_listener`）；不 `track_scroll` 时滚动位存在 `InteractiveElementState.scroll_offset`（`pub(crate)`）外面够不着。所以此前横滚其实**根本不能滚**：gpui 的滚动范围只看滚动容器的**直接子元素布局盒**（`elements/div.rs` prepaint `content_size` = 子元素 bounds 并集），表格行 `w_full` 只占表框宽、格子撑出行盒的部分只被裁掉，`scroll_max` 恒为 0——光挂滚动条也没用。修法（表格与代码块同配方）：①句柄对 `ScrollHandle` + `ScrollbarState`——TextView 侧经 `window.use_keyed_state(("table-scroll", 节点指针), ..)` 存进 gpui 元素状态（只被本帧访问到的状态才留到下一帧，表滚出视口即回收，无泄漏；`Window::use_keyed_state` 内部 = `with_global_id` + `with_element_state`）；自研侧 `hscroll.rs` TLS 表按内容哈希键控（代码块原 `CodeScroll` 并入，>256 整表清空）；②表框 `.track_scroll(&handle)`，外套 `relative` 壳挂 absolute 细条（bottom 2、h 8）`Scrollbar::horizontal(&bar_state, &handle)`——**Scrollbar 自带 Absolute+100% 布局，直接挂滚动容器在 0.2.2 下测不出 thumb，必须套显式细条**（代码块既有坑）；不溢出零痕迹（prepaint `scroll_area_size <= container_size` 直接 continue、不插 bar hitbox）。③**选 overlay 细条不选预留槽**：预留槽要 layout 后才知道溢不溢出，条件槽必带「首帧矮一截再跳」且虚拟列表回收后重演；细条落在末行下内边距 + 行盒半行距里（bottom 2 时可见 thumb 6px 贴细条顶端），不盖字。④**细条只在真溢出时 `.id(..).block_mouse_except_scroll()`**（溢出与否读上一帧 layout 写进句柄的 `max_offset`，放得下的表末行贴底处照常可划选）：TextView 起选是裸监听且注册在子树 paint **之后**（冒泡相位先于子树里的 Scrollbar 收到 mouse-down），拖 thumb 会连带起文字选区；`BlockMouseExceptScroll` 让身后 hitbox `is_hovered()==false`（起选守卫拒绝）但 `should_handle_scroll()` 照旧 true（细条上滚轮仍给表框/外层列表；`occlude()` 是 BlockMouse 会连滚轮一起挡，别用）。⑤PF 主题 `ScrollbarShow::Always`（appearance/mod.rs）→ 溢出即常显；`Scrollbar` 的拖拽写入限速 8ms，测试拖前要真 sleep。⑥**行抬到 Σ列地板**（行 `.min_w(px(Σ col_min_w))`）：block/flex 子元素宽度 = 容器宽经 min/max 钳制（taffy block.rs `unwrap_or(container_inner_width).maybe_clamp(min,max)`），行宽 = max(表框宽, Σ地板)，表框才量得出可滚宽度；行内格子再按 flex_shrink 让位到恰好填满行宽（Σ地板 ≤ 行宽恒成立），末列不再被顶出行盒。⑦**表格细条必须与表框同宽（left/right 0）**，不能照抄代码块的 3：Scrollbar 判「溢不溢出」拿**细条宽**比内容宽，表格行宽 = 表框宽 − 边框、没有内边距（代码块有 px 14 内边距兜着），细条一内缩放得下的表就被判成溢出、画出一根满宽 thumb（真机截图才看得出，hit_probe 看不见）；同宽才有边框那 2px 余量；套表框圆角防底角戳出。⑧gpui 测试窗口 `TestWindow::mouse_position()` 恒为原点（不跟踪模拟事件坐标），事件派发时 `is_hovered` 按原点算——模拟 mouse-down 测不了「hitbox 遮挡起选」这类守卫（真机才会），遮挡关系改用 `Window::debug_hit_test_chain(点)` 直接断言 hover 链。回归锁：`crates/app/tests/vendor_table_scrollbar.rs`（真实 TextView：thumb 坐标处细条在 hover 链、身后 hitbox 不在 + 拖 thumb 滚前后同位置划选文字不同）+ `editor/markdown/blocks.rs` `mod table_scroll_tests`（自研：滚轮与拖 thumb 共用句柄、窄表细条惰性）。
- **vendor 本地改动（升级必须重套）**：`text/style.rs` + `text/node.rs` + app `session/messages/textview.rs` + `editor/markdown/code_block.rs`（**会话代码块复制钮 + 底色对齐 Markdown Preview**，2026-12-24，beads pi-flash-lamn 二期①）：会话代码块（vendor `CodeBlock`）原是光板无复制钮、底色 pi-web 口径 `mix(t.bg, t.bg_panel, 0.92)`；用户要求向 Editor Markdown Preview 靠齐（复制钮 + 底色 `md_code_bg`）。**不在 app 侧拆围栏自渲染**（会丢 TextView 划选、列表/引用内的围栏拆不出），改加钩子：`TextViewStyle.code_block_chrome: Option<Arc<dyn Fn(CodeBlockChrome{code, lang, key}) -> AnyElement + Send + Sync>>`，`CodeBlock::render` 把返回元素作为**最后一个**子元素挂进 relative 外壳（最后绘制者 hit-test 在最前）；`key` = 节点指针（同表格句柄），钩子不参与 `PartialEq`。复制钮配方抽成 `markdown::code_copy_button`（`pub(crate)`），Preview `render_code_block_doc` 与会话 `text_view_style` **共用一份**——两处对齐的落点，改它两边同步。陷阱：①复制钮必须 `.block_mouse_except_scroll()`（先 `.id()` 再调）：TextView 起选监听注册在子树 paint **之后**，冒泡相位逆注册序 → TextView **先于**钮收到 mouse-down，钮里的 `stop_propagation` 挡不住，只能靠遮挡让 TextView hitbox `is_hovered()==false`（同表格细条；`occlude()` 是 BlockMouse 会连滚轮一起挡，别用）；②gpui 0.2.2 `Interactivity::on_mouse_down` **不自动 stop_propagation**（只查 bubble + button + is_hovered），监听里要显式调——Preview 侧靠它阻断「点击退出预览」容器；③会话代码体是自动折行（Preview 是 nowrap+横滚），首行长到填满时右上角 22px 被钮底色盖住（Preview 同款行为）；④复制内容去尾换行（mdast code 节点 value 带尾 `\n`），与 Preview 口径一致。回归锁：`session/messages/textview.rs` `mod code_copy_tests`（`cargo test -p app --bin pi-flash code_copy_tests`）——真实链路 AgentMarkdown→text_view_style→code_copy_button：钮几何（右缘=块右缘−SP4、顶=SP3、边长 SM+2·SP2）+ 钮面 hover 链（身后 hitbox 不 hovered）+ 点钮剪贴板=全文且不起选 + 代码体照常可划选。验收清单：`test/032-会话消息面板/代码块复制钮-case.md`。
- **vendor 本地改动（升级必须重套）**：`text/style.rs` + `text/mod.rs` + `text/node.rs` + app `editor/markdown/{runs.rs,doc.rs,blocks.rs}`（**TextViewStyle 宿主样式钩子 mark_highlight + heading_margin_bottom，2026-12-30，beads pi-flash-ks7w——Editor md 预览划选一期**）：doc 预览的纯文本块（段落/标题/列表文本/引用内递归）换 vendor `TextView::markdown().selectable()`（复用会话划选链路：选区几何、chat 根 Ctrl+C 兑底、链接 handler 全现成），runs 先经 `runs_to_md` 序列化回 md——样式 run 必须带回定界标记（`**`/`*`/`***`/`~~`/`[text](<url>)`），文本段全 ASCII 标点反斜杠转义（行首结构性字符失效）、`\n`（Soft/HardBreak 折叠产物）发硬换行、code span 按最长反引号连击 +1 定界、URL 尖括号形（空格合法、<>>%3C/%3E）。vendor 钩子两枚：①`TextViewStyle.mark_highlight: Option<Arc<dyn Fn(&TextMark, &App) -> HighlightStyle>>`——接管 Paragraph 的硬编码强调映射（bold→BOLD/italic→italic/strike→1px），宿主用它复用自研 `runs::highlight` 同款映射消除漂移；vendor 后处理仍在其上叠：code 路径检测/真链接色+下划线不变，**code 淡底只在钩子未给 background 时才回填 secondary**（宿主可自给 tool_bg）；②`heading_margin_bottom: Option<Rems>`——上游硬编码标题 `.mb(rems(0.3))`，doc 的块间距全在外层条目 pt 模型，传 `Some(rems(0.))` 防 +4.8px 累积；两钩子均不入 `PartialEq`（同 code_block_chrome）。app 侧：`doc.rs` 新增 `DocSelectableText`（RenderOnce，render 期自取 window/cx——list 条目闭包 rt_view 锁死 cx 的既有配方）+ `doc_text_view_style`（heading_font_size 闭包=Obsidian 阶梯、paragraph_gap/heading_margin_bottom 归零、mark_highlight=runs::highlight 映射、优先级对齐自研解析器 Code>Strike>BoldItalic>Bold>Italic）；id 作用域 `md_sel_scope`（TLS 序数，每条目 reset，同 md_table_scope——内容哈希不行：两段相同文本共享 state 划选串扰）。换块门控：`paragraph_element` 仅纯文本 run（无 Code/Math/DisplayMath）且 doc_mode；标题分支排除 Math/DisplayMath（行内 code 可喂，vendor code span 底色=自研标题内 code 兑底同规）；富段/公式/mermaid/代码块/表格保留自研。已知偏差：h6 字重 vendor MEDIUM(500) vs Obsidian 600（罕见，接受）；真链接下划线走 vendor 口径（theme link 实线）与自研 45% 透明微差。回归锁：`editor/markdown/tests.rs` `runs_to_md_*` 十例（往返/转义/合并/空白移出定界/尖括号 URL/行首失效/标题往返）。
- **vendor 本地改动（升级必须重套）**：`global_state.rs` + `text/text_view.rs` + app `editor/markdown/{doc.rs,blocks.rs,mod.rs}`（**划选二期：选区作用域跨 TextView——doc 预览跨块/表格划选**，2026-12-31，beads pi-flash-ks7w 二期）：一期每块一个 TextView、选区各管各的，只能同块内选（用户报障：列表选中末项再往上拖选不到上一项；预览表格单元格自研渲染根本选不了）。修法 = 给 vendor 加**选区作用域**：`TextView::selection_scope(id)` builder（None = 原单视图行为不变，chat 不受影响），同 scope 的 selectable TextView 在 `GlobalState.scope_members` 登记（`(SharedString, WeakEntity<TextViewState>)`，死弱引用在登记/遍历时 prune）并共享 `scope_selection: Option<ScopeSelection{scope, driver: EntityId, dragging}>`。鼠标管线（`TextView::paint`）：左键按下且在自己 bounds 内且 hitbox hovered → `scope_begin_selection` 把**全体成员** clear + `start_selection(点击点)`（各按自身 bounds.origin 换本地坐标）、置 driver=自己、`LastSelectionOwner(None)` 清单视图 owner 防陈旧选区；拖动期**只有 driver** 注册 move/up 监听（一次事件一轮全体 `update_selection`，不搞 N 个成员 N 份监听）；抬起 → 全体 `end_selection` + 清 scope_selection、dragging 守卫 move 监听防松开后重画前残留事件。点不中任何成员（任一成员监听里判 any member bounds.contains(pos)）→ 清全 scope 选区（幂等；点中另一成员由它的 down 重建）。**选区几何零改动**：inline.rs `layout_selections` 仍读当前绘制成员自己的 `state.selection_positions`（现在被写成同一窗口锚/头的本地坐标），`selection.rs` line_rule/char_selected 天然把锚行 From、中间行 Whole、末行 To——跨块/跨格拖选就是自然结果，高亮绘制不变。`take_last_selected_text` 先走 `scope_selected_text`：遍历 scope_members（alive 且 has_selection）按 `bounds.origin (y,x)` 排序合并，每段先 `trim_matches('
')`（Root 节点会在 Paragraph 尾换行上再补一个 `
`），同 y（<1px）视为同行以空格连接（表格单元格，对齐 vendor table 复制口径），其余换行；无则回落 `LastSelectionOwner`。app 侧：`doc.rs` `DOC_SELECTION_SCOPE="md-doc-preview"` 所有 `DocSelectableText` 挂 scope；`md_sel_next` 的 id 改 `ix * SEL_STRIDE(1024) + k`（表格一块占多个 id，旧的「base=块序号、自增=块序号」会与下一块 keyed state 撞 id 共享 TextViewState）；`DocSelectableText::table_cell`（Math/DisplayMath → None 回退）；`blocks.rs` `render_table` 在 doc_mode 下表头/正文单元格换 TextView（表头 `spec.size` + SEMIBOLD，正文 `spec.size-1` + NORMAL，与旧 sized_text 同尺寸；含公式/空单元格回退 sized_text）；外层 div 挂 `.debug_selector(|| format!("md-sel-{seq}"))`（test-support 才生效，生产 noop）供测试 debug_bounds 定位。**陷阱**：①成员靠 paint 登记——虚拟列表滚出的块 Entity 释放 + 弱引用死 = 选区自然消失，不会残留陈旧文本；②scope 下 link 点击抑制（`is_selection`）随成员 state 走，点链接时 down 先重置选区再重画恢复；③`update_bounds` 宽度/行高变化会清选区，拖选期间不能让某成员布局变化；④单个 TextView 内复制走 `selected_text()` 的 Root 尾换行靠 trim 消化，跨成员合并必须逐段削尾换行否则段间空行。回归锁：`editor/markdown/selection_scope_tests.rs` 三例（`cargo test -p app --bin pi-flash selection_scope_tests`）——两个 scoped TextView 上下跨块双向拖选 + 点选区外清选；doc 预览列表末项往上拖选全四项；doc 预览表格四格拖选 Ctrl+C == `h1 h2
c1 c2` / 反向 / 单格 `c1`。右键复制：`render_preview_body` 容器加 `on_mouse_down(Right)`（仅当 `take_last_selected_text` 有选区才弹，无选区不弹空菜单）→ 置 `dlg.msg_menu` 复用 psp_menus `msg_menu_layer` 单项「复制」（复制快照 = `take_last_selected_text`，scope 合并生效）；TextView scope mouse-down 只看左键，右键不破坏既有选区。已知边界：富段（含行内 code/公式的自研 flex_wrap 段落）、代码块、mermaid 仍非 TextView 不可选（代码块有复制钮）；拖拽无自动滚动；doc scope 选区优先于 chat 单视图选区（同时存在时取 doc）。
- **vendor 本地改动（升级必须重套）**：`text/text_view.rs` + app `editor/markdown/{doc.rs,blocks.rs}`（**划选三期：表格公式列 + 行内富段碎片可选**，2026-12-30，beads pi-flash-ks7w）：用户报障①表格内直接点选不了/向上拖选不中最后一列备注；②表格上方含行内 code 的段落不可选。根因：①备注列 `$0/$0` 被解析成 `Style::Math` 行内公式，`DocSelectableText::table_cell` 遇公式返回 None 回退不可选自研 `sized_text`；②含 Code 的段落走自研 `flex_wrap` 富段分支，无任何 TextView。修法：①`table_cell` 不再拒 Math/DisplayMath——`runs_to_md` 已把公式按普通文本转义序列化（`$0/$0` 视觉/拷贝为 `0/0`），备注列回到同 scope TextView（真 LaTeX 表格公式会显示为源码文本，取舍换取可选）；②富段文本碎片换 `DocSelectableText::rich_chunk`（`max_w_full` 不独占行、`join_space=false`），行内 code 盒换 `DocSelectableText::inline_code`（自研圆角/描边/padding/mono/路径点击外观不变，文本层 `TextView::plain`），与周围碎片同挂 `md-doc-preview` scope，公式仍保留自研图片（复制时跳过）；③碎片各自单独解析 markdown 时行首/行尾普通空格被 CommonMark 剥掉（code 两侧空格丢失）——`encode_edge_spaces` 把每行首尾空格编码成数值字符引用 `&#32;`，vendor `markdown` crate 解码回普通空格；④vendor `TextViewState.selection_join_space` + `TextView::selection_join_space(bool)` builder：同视觉行成员合并时按钮 opt-in 补空格（表格格 true、富段碎片 false 直接拼接），`scope_selected_text` 改按纵向重叠分行（兼容表格顶对齐与富段 `items_end` 底对齐），行内按 x 排序、行间换行。回归锁：`selection_scope_tests.rs` 新增 `doc_rich_paragraph_and_math_cell_selectable_across_table`（表格含 `$0/$0` 备注列直接起选拷到 `0/0`；从表下段落向上拖到标题，富段碎片与 code 盒无缝拼接、跨表选区完整）。另：`DOC_MODE` 由全局 `AtomicBool` 改 `thread_local Cell`——并行测试互相翻转会让 doc 列表/表格偶发回退自研不可选（全量跑测暴露）。
- **vendor 本地改动（升级必须重套）**：`text/text_view.rs`（**起选遮挡守卫**，2026-10-15，pi-flash-hlo5）：selectable TextView 在 `prepaint` 插自身 Normal hitbox（`type PrepaintState = Hitbox`，插先于子树），起选 mouse-down **裸监听**加 `hitbox.is_hovered(window)` 守卫。根因：裸 `window.on_mouse_event` 收全窗所有事件，`bounds.contains` 只答「点在文本区内」不答「文本区在该点是否可见」——composer 悬浮胶囊（后绘 BlockMouse）叠在消息列上，胶囊上划选穿透选中身后的隐藏文本；`occlude()` 只挡 div 层命中路由，挡不住裸监听。语义：hit_test 从后往前走、遇 BlockMouse break，被遮挡者进不了 `mouse_hit_test.ids` → 守卫精确到点击点（同帧可见区照常起选），附带堵住被 content mask 裁掉的滚出区起选。**宿主悬浮层必须自挂 occlude 才享受此守卫**（回底钮 scroll-to-bottom 同期补挂——它无 BlockMouse hitbox 时身后文本照旧穿透）。
- **vendor 本地改动（升级必须重套）**：`text/`（**划选二期：方向性线性选区 + 流式可用**，2026-12-05，beads pi-flash-qr4z）。背景：一期只给定稿文本块接了 TextView，流式块留自研渲染器（防抖 200ms 在流式下永远等不到静默）→ agent 整轮运行期间末条正文不可选；且上游选区是「归一化矩形逐字符中心命中」，`single_line = (bottom-top) <= line_height` 把「跨两行、按下/松开纵向位置相近」的拖动判成单行——两行各只留 x 区间内字符 = 矩形列选区（用户报障「有时无法精准划选」的真因：同高度拖动的跨度恰等于行高，正中 `<=`）。修法：①新模块 `text/selection.rs`（**公开纯函数**，app 侧 `crates/app/tests/vendor_text_selection.rs` 直接测真实代码——vendor 测试目标照旧跑不了）：`line_rule`（锚点行 `From(x)` / 中间行 `Whole` / 末行 `To(x)` / 同行 `Between`，按 y 是否落在本行判定、与跨度无关；锚点落在段间空隙则从下一行起，落在块外则选到边缘）+ `char_selected`（字符中心落入区间；`\n` 按「光标永远在换行之前」——首行行尾入选、末行不入选）+ `classify_text_change`（Unchanged / Append / Replace）。②`inline.rs` `layout_selections` 改走上述判定；行尾字符右缘取实测（`line_layout_for_index` + 行内 `position_for_index`），不再拿半个行高估宽（CJK 行尾差约 4px）；零宽字符（组合符/连字/emoji 序列尾）跟随基字符；旧 `point_in_text_selection` 及其测试删除。③`text_view.rs` 文本更新由 200ms 防抖改**冷却节流**（`STREAM_PARSE_INTERVAL`=150ms，与旧流式渲染器的解析门同值）：追加（新文 `starts_with` 旧文）走后台任务，冷却定时器到期才解析下一次；非追加当帧同步重解析并作废选区；代际号（`generation`）丢弃陈旧结果，`Synced` 更新让后台任务只认领不再解析。冷却时长自适应：`cooldown(基准, 上次解析耗时) = max(150ms, 4×耗时)`——贵的长消息刷新慢一点，后台占用封顶约 1/4 单核。**选区保留**：`update_bounds` 只在宽度或行高变化时清选区（流式增长只长高度，已有行不动），追加重解析不清。④`TextView::plain`（纯文本模式：单个 Paragraph 原样装文本，不解析标记）。⑤`text/mod.rs` 新增 `set_parse_hook`（解析计时回调，**后台线程也会调**；PF 在 main.rs 接到 `perf_span`：`[perf] textview.parse bytes=… sync=…`）与 `parse_probe`（纯计时探查）。app 侧接线：`session/messages/textview.rs` 的 `AgentMarkdown` id 去掉文本哈希改稳定 id（同位换内容由变更分类当帧兜住），流式块与定稿块同走它；新增 `SelectableText`（纯文本可划选）接思考块全文、工具卡参数/结果体、告警条；自定义消息体/分支摘要/压缩摘要同样换 `AgentMarkdown`。**陷阱**：(a) `Context::spawn` 的异步闭包是两参 `|this, cx|`（`App::spawn` 才是单参）；(b) gpui 测试平台的窗口 notify 后**不自动重绘**，窗口用例每次状态变化后都要显式 `window.draw` 重画——按下后不重画就注册不上 move/up 监听，松开后不重画选区不结算；(c) 节流判定别读真实时钟（测试时钟不走，冷却永远不结束）——用「解析后起冷却定时器、到期再判 dirty」的状态机；(d) `TextViewStyle` 的 `PartialEq` 只比 paragraph_gap/heading_base_font_size/highlight_theme，code_block 底色变更不触发重解析，靠 app 侧 id 带主题名兜住（沿用一期）；(e) 冷却定时器用 `BackgroundExecutor::timer`（走调度器时钟，测试 `advance_clock` 能推），**别用 `gpui::Timer`**——它就是 `smol::Timer`，走 async-io 真实时钟，测试推不动；(f) `advance_clock` 自己会跑到期任务（含结果回灌），别在持有 App 借用的 `window.update` 闭包里调（`RefCell already borrowed`）；(g) 流式期未闭合的 mermaid 围栏只显源码（`AgentMarkdown::live` + 拆段的 `closed` 标记），否则源码每个 delta 都在变、逐帧同步渲染 SVG。验收清单：`test/032-会话消息面板/消息划选-case.md`。
- **vendor 本地改动（升级必须重套）**：`highlighter/highlighter.rs`（**按语言编译查询进程级缓存**，2026-12-05，beads pi-flash-qr4z）：上游 `SyntaxHighlighter::new(lang)` 每次都 `Query::new` 重编 tree-sitter 查询（主高亮 + 各注入语言），而查询只与语言相关——**`Query::new` 是码块高亮里最贵的一步**（本机实测，带 60 行 rust 码块：8KB 文本单次解析 104.5ms → 34.7ms；32KB 文本 191.7ms → 109.2ms；首次调用仍付一次约 80ms 的编译，每语言每进程一次）。此前每个码块、每次内容解析都重编：消息滚回视口重建状态 = UI 线程一次卡顿；流式后台重解析上线后更会变成持续负载。修法：`CompiledQueries`（查询 + 派生下标）经 `COMPILED_QUERIES: LazyLock<Mutex<HashMap<lang, Arc<_>>>>` 共享，`SyntaxHighlighter` 只留 `Arc` + 每实例可变状态（rope / parser / tree / 注入缓存）；后台线程也会取用，故 `Query` 须 `Send + Sync`。参考数字：`crates/app/tests/vendor_text_selection.rs::parse_cost_reference_numbers`（`-- --nocapture`）。
- **vendor 本地改动（升级必须重套）**：`window.rs` + `platform.rs` + `platform/windows/`（**窗口内容回读**，zed main 的 D3D11 staging 纹理回读 `Window::render_to_image` 移植，约 100 行）——`ui.screenshot` op / `pif-ui shot` 的底座（UI 自动化 §1，000-自动化测试.md）：进程内截最近一帧、不抢 OS 屏、被遮挡/最小化窗口也能截。
- **vendor 本地改动（升级必须重套）**：`elements/list.rs`（`list()` 虚拟列表滚轮，2026-10-15）：滚轮监听只应用**本事件**的 delta（原 `accumulated_scroll_delta` 跨事件累计再整包重放——同帧 N 个事件总位移 d₁·N+d₂·(N-1)+…，事件积压越多过量越狠；zed 上游同缺陷，平时一帧一事件掩盖，流式全窗重建拖长帧时滚轮一滚跳一大截）+ 行高硬编码 `px(20.)` 改真实 `window.line_height()`（div `paint_scroll_listener` 同款，随字号缩放）。app 侧配套 free_scroll 见「滚动」节。
- **vendor 本地改动（升级必须重套）**：`elements/list.rs`（**滚轮注册时机**，v63-9，`List::paint`）：`window.on_mouse_event` 原在**条目 paint 之后**注册 → 冒泡相位逆注册序派发，列表比条目先收到滚轮，条目内滚动容器的 `stop_propagation()` 永远晚一步 ⇒ 超高用户气泡「带滚动条却滚不动、只有整屏滚」，且列表 sync 的 free_scroll 被误置。修法：把注册挪到条目循环**之前**（`hitbox_id`/`height`/`scroll_top` 在 prepaint 已有）。回归锁 `session/messages/user_row/tests.rs` 的 `mod bubble_wheel`。**通用规则：滚轮嵌套语义靠注册顺序，谁后注册谁先收到——popup/悬浮滚动层想抢在列表之前处理，只要晚注册即可。**
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `scroll_to`（**光标移动鬼畜振荡修复**，2026-10-15）：①`edge_height` 固定 3 行 → `min(3行, 视口半高)`——视口 H < 2×edge（composer 3~5 行高必中）时上下「安全区」重叠为空，两支判据的解互落对方触发区（deferred 实测 0→-40→-20→-40…永不收敛），而 `move_to`（movement.rs，**每次光标移动都调 scroll_to**）逐键重算 → 滚动位逐键翻转、auto_grow 容器 3↔4 行交替，快速连按即鬼畜；静止不抖是因为 scroll_to 只在光标移动时被调。②解钳进内容滚动范围 `[-(wrapper.len()×行高-H).max(0), 0]`——此前光标贴底行即使内容放得下也把首行裁出视口且停住（解无下界）。量法：composer 灌 5 行中文、Ctrl+End 到末行、pif-ui keys left 连打逐帧 shot——修复前可见行数 3↔4 交替、修复后 11 帧行带全等且差异仅在光标水平位移。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `scroll_to`（**点击可见行瞬移屏幕底部修复**，2026-10-16）：滚轮路径 `update_scroll_offset` 钳的是含垫底的 `scroll_size`（半视口 overscroll），末行可合法停进视口中部；而 scroll_to 尾部曾**无条件**把 offset 重钳进纯内容范围并写 `deferred_scroll_offset`——点击视口中部的末行，停好的滚动位被拽回内容底、该行瞬移屏幕底部（10-15 那条「两钳制并存不冲突」的判断不成立，冲突在光标可见也落账）。修法：内容钳制收进上下两支越界分支（只作用于「解」），函数尾仅在 `scroll_offset != scroll_handle.offset()` 时写 deferred + notify——光标可见时滚动位不动，用户 overscroll 停车保留；分支解行为与 10-15 振荡修复一致（不越内容底、不裁顶）。
- **vendor 本地改动（升级必须重套）**：`platform/windows/events.rs` `handle_cursor_changed`（**拖拽期光标不切样式修复**，2026-10-16）：原实现只在 `current_cursor` 的 **Some/None 翻转**时 `SetCursor`，「有→有」的样式切换全押给系统 `WM_SETCURSOR`；而**拖拽（按住键）期间系统不再派发 WM_SETCURSOR** → 光标整段钉在起手样式，松手那一刻才被补上（项目行 OpenHand → `App::set_active_drag_cursor_style(ClosedHand)` 的握紧手错位一整段：悬停与拖动同显小手、放下才显抓住）。修法 = 句柄**变了**（含 None 翻转与句柄不同）即 `SetCursor`。诊断记忆点：**同一处光标在不同修饰状态（拖拽/按住键）下表现不一致 → 先怀疑 SetCursor 的触发时机，不要一路往渲染/命中查找**。
- **vendor 本地改动（升级必须重套）**：`platform/windows/cursor.rs`（新模块）+ `platform/windows/util.rs` `load_cursor`（**OpenHand/ClosedHand 自绘 grab 光标**，2026-10-16）：Windows 系统光标集只有指向手 IDC_HAND，OpenHand/ClosedHand 原本落 `_` 箭头兜底；新实现 = 内嵌手掌 SVG（用户供图：iconfont 实心路径 1024 视框，渲染 `fill="#fff" stroke="#000"` 白身黑线，Windows 箭头同款配方）→ `SvgRenderer::render_pixmap` 32×32 → `CreateDIBSection`（32bpp BGRA 直通 alpha、负高自上而下）+ 全零 AND 掩码 → `CreateIconIndirect`（HICON/HCURSOR 句柄互通，热点按位图实测 (17,0)/(16,2)），进程级缓存、失败回退箭头。**改图一轮的教训**：初版拿 lucide 描边图做「双层描边 + 洪泛填实心」，被用户否——描边画法修不出系统光标观感，且 lucide 路径不可直接填充；换天生实心的路径后仍波两次：纯白填充在浅色面板上边线发灰看不清 → 定稿白填充 + 黑描边（黑线保浅底、白身保深底，两主题都可辨）。**自绘光标图形要选「天生实心」的源；配色跟系统箭头走「白身 + 黑边」，单色在另一主题必踩坑**。配套陷阱：**div paint 光标注册逆序折叠后者胜**（`Frame::cursor_style` rev fold，窗口级 `set_window_cursor_style` 直接短路获胜）——注册晚的 overlay（如自绘滚动条对全面板 hitbox 注册 Arrow）会钉死整片光标；**拖拽幽灵以 `AvailableSpace::min_size()` 双轴约束布局**（window.rs draw_roots，不显式定宽即塌缩成内容宽）；拖拽期光标 = `AnyDrag.cursor_style`（源元素 base mouse_cursor 起值，可 `App::set_active_drag_cursor_style` 覆写，窗口级生效）。
- **vendor 本地改动（升级必须重套）**：`input/tab_map.rs`（新模块，**hard tab 渲染层**，2026-11-13，pi-flash-dv53 追修）+ `input/{mod,element,movement,state}.rs` 接线：DirectWrite 对 `\t` 渲染 0 宽——含 tab 的行（sh/Makefile/go）缩进整体消失。zed TabMap（display_map/tab_map.rs）是 transforms 树，PF 简化为**行级即时换算**（TabExpansion：展开文本 + map/is_tab 映射表，制表位 = tab_size 对齐按字符列、列 ≥256 不展开；`source_to_expanded`/`expanded_to_source`（tab 段内过半落 tab 后，近似 zed collapse bias））；shape 前展开（layout_lines 非 fold 段 + fold 分支行两处），`rerun_expanded` 按 map 重排 runs（tab 段继承源 tab 字节样式）；**所有行内索引换算统一走展开坐标**——`position_for_index`（正查 expand）与 `closest_index_for_position`（反查 collapse）共 15 处（layout_cursor 两分支/选区 quads/match_quads/update_preferred_column/move·select_vertical 四处 closest/scroll_to/index_for_mouse_position/fold_pos_for_mouse/IME bounds）。**陷阱**：(a) map 必须按**展开字节**存储（按字符构建则 CJK 行 `rerun_expanded` 的 exp_ix 字节遍历越界 panic——tab 实机踩过）；(b) 多字节字符与 tab 段在 map 里都是多对一，tab 判定用平行 `is_tab` 表（否则 CJK 字符内点击会被段内二分切到字符中间字节）；(c) LastLayout 带 `tab_size`（无 state 的换算点如 match_quads 用）；(d) tab_size 与 Tab 键入同源（mode.tab_size()，默认 2）。fold_row_texts 非 fold 时也填真实行文本（cvr 统一填充，供 match_quads 无 state 换算）。pif-ui 实测：tab 缩进 sh 渲染双层缩进+guides、点击 world 词中光标落词内、折叠 [[28,..]]→展开、CJK 文件滚屏 0 panic。
- **vendor 本地改动（升级必须重套）**：`input/tab_map.rs` 重写为 **TabMap 链层**（zed display_map/tab_map.rs 真实现移植，2026-11-14，beads pi-flash-dqjd S1）：zed 现行 TabMap **不是 SumTree**——是架在 FoldSnapshot 行文本上的懒换算层（快照=fold 快照+tab_size+max_expansion_column=256；fold_point_to_tab_point/tab_point_to_fold_point 按行即时展开）。换算数学 = zed 参考实现（tab_map.rs tests expected_expand/collapse_tabs）：制表位按**展开字符列**、守卫按 **collapsed byte < 256**、tab→fold 带 bias（Left 贴 tab 字节/Right 越过）、fold 点落 tab 字节取展开段起点；TabExpansion 渲染展开层守卫同步改 byte（与点换算同源，此前字符列守卫在 256 列外 CJK 行有偏差）；TabEdit=FoldEdit 透传（tab 无树，下游 wrap 按行消费）。InputState 挂 `tab_snapshot`，fold 同步/整文替换后 `sync_tab_snapshot` 前进（fold_map.rs 增 `FoldSnapshot::fold_point_to_buffer_point` 公开换算）。S2 显示行收口时 15 处 TabExpansion 行级调用点将被链换算整体替换。测试 = zed 参考实现对拍（expand/collapse×多 tab_size×双 bias）+ LCG 随机串（随机 max_exp）+ 超限 1 空格。
- **vendor 本地改动（升级必须重套）**：\`input/fold_map.rs\`（**deco 折叠链化 + fold() 归并游标**，2026-11-14，beads pi-flash-dqjd S3）+ \`input/{element,state}.rs\`：①md WYSIWYG 装饰折叠进变换链——\`rebuild_fold_snapshot_from_ranges\`（deco 折叠 = **空占位符 Transform**（Some("")，行内字节删除、行数不变），全量重建 + 链重置；区间归一化排序/空剔除/重叠并集归并）；element prepaint 每帧对账（provider 折叠集 vs 快照 ranges 不一致即重建、摘装饰清残留——**清残留判据 = `is_deco_folded()` 全树空占位符=deco 来源**：原 has_folds() 判定把 code editor 手动 gutter 折叠下一帧就抹掉（点箭头折叠挂不住，用户实测抓到）；手动折叠恒 FoldPlaceholder::default 非空占位符=用户态，任何帧不得清）。②**fold() 树重建改 usize 维度归并游标**——FoldRange 游标维度零值 = Default(0..usize::MAX)，对**字节 0 起始**的折叠（deco \`# \` 标记）任何全新游标的首 seek 都判 "cannot seek backward" panic（**zed 同款潜伏问题**：crease 恒从行尾 >0 起踩不到；真机 md reveal 两连崩抓到）——归并游标 = 等价 zed slice 交错语义 + 同区间去重，游标必须先 \`seek(&0usize)\`（item() 断言 did_seek）。③state 换算的 deco 旁路分支（doc_to_vis/vis_to_doc）全删——offset↔display/命中/IME 统一 wrap 链；movement 左右键的 dec.next_atomic 保留（doc 空间原子跳）。④app 契约 v2：\`Decorations.styles = 绝对 vis 坐标\`（旧视口切片 base0 相对坐标在滚动+折叠叠加时错位，MdLiveProvider 已改）；\`sync_live_decorations\` 摘除强制关软换行（**疤 B 死**——md 折行恒开在 WYSIWYG 态生效，行号仅段首）。pif-ui 实测：WYSIWYG 渲染 + 长段软换行 + 逐显示行映射 + 光标行 reveal 全对。
- **vendor 本地改动（升级必须重套）**：\`input/wrap_map.rs\`（新模块，**WrapMap 链层**，zed display_map/wrap_map.rs 移植·同步版，2026-11-14，beads pi-flash-dqjd S2）+ \`input/line_layout.rs\`（LineLayout 自 text_wrapper.rs 抽出，**TextWrapper 删除**）+ \`input/{element,state,movement,mode,text_input,tab_map,fold_map}.rs\` 接线：transforms SumTree（isomorphic | wrap(next_indent)——软换行的"换行"由本层合成、续行缩进 = gpui LineWrapper Boundary.next_indent）；与 zed 偏差三则（有意）：同步 rewrap（无后台任务/pending_edits）、不产 WrapPatch（消费方每帧重读快照）、行文本直取（tab 层 expand_row，无 TabChunks 位图迭代）。**显示换算收口**：InputState::offset_to_display_point/display_point_to_offset 两个唯一入口（deco 态 = 024 旁路 doc_to_vis；其余走 fold→tab→wrap 链），layout_cursor/quad_span/match_quads/index_for_mouse/scroll_to/IME 两方法/start_of_line+end_of_line（**升级为显示行语义** = zed stop_at_soft_wraps）/movement 四向/preferred_column（显示列）全部经它换算——**禁再写分支换算**。渲染显示行化：每显示行一条 ShapedLine（等高、y 闭式解），fold 行 runs 每行直查（row_segments+ts+占位灰显）、普通行 ts+diagnostics+document colors+IME 每行直查——旧「从 doc 0 连续平铺」filler 不变式、viewport_byte_window、三分支 layout_cursor 全删。**疤 A 删除**：\`element.rs\` 「折叠态必须关软换行」debug_assert 与 fold_mode 绕行分支尽删——折叠+软换行经链自然组合（fold 编辑 → tab 点编辑 → wrap 按行 rewrap）。fold_map.rs 增 \`sync_chain_after_edit\`/\`sync_chain_fold_edits\`（fold 编辑→tab→wrap 收口）+ FoldSnapshot::text_summary；IME 组合串路径补 fold 同步（原漏）。**陷阱**：(a) row_info 的 seek 必须 **Bias::Left**（行首点在 wrap 变换输出区间内含 indent=0 边界——Right 会把 indent=0 续行判成行首）；(b) wrap update 的行编辑区间 = tab 编辑端点**行号+1**（行粒度），old 端点在旧快照换算、new 端点在新快照（zed tab_map.rs:179-188）；(c) display_point_to_offset 列先钳本显示行长（越列 find 会落进后续变换）；(d) TabEdit 改 TabPoint 结构体（fold 字节编辑两端点按新旧快照分别映射）。测试：wrap 换算/clip/row_info/update 假 wrapper/interpolate/折叠显示图/同步管线收敛 95 lib 全绿；pif-ui：折叠+跨折叠导航/列保持/占位展开/Home-End/软换行跨段/跨折叠选区/行号跳跃+guides+tab 渲染。
- **vendor 本地改动（升级必须重套）**：`input/wrap_map.rs` **update/interpolate 的 gap 填充必须点区间**（zed `text_summary_for_range(TabPoint..TabPoint)`；2026-11-19 移植还原，用户实测 md 源码态回车即崩——安装版 11-15 一分钟内三次 `crash-*.log` 全同栈 `element.rs` 段切片 mid-char）：编辑 `old_rows.end` 的行首 seek 落点常停在**跨多行的 iso piece 内部**（软换行下「长行尾段 + 若干整行 + 下一段首段」push_or_extend 融合成一件）；PF 移植把 zed 的点区间误写成行区间 `old_rows.end..cursor.end().row()`——光标行中时行区间填空、suffix 从 `next()`（行中）续上，**输入流丢一段**（实测 248 字节 = 下一段首段），后续 wrap 边界整体错位（wrap 落列 0），`row_info` 产出 `seg=(0, 旧边界)` mid-char 段 → `element.rs` `expanded_text[seg_start..seg_end]` panic → 交互回调 unwind 出 FFI → abort（crash log 有栈：无盘符 backtrace + 「panic in a function that cannot unwind」）。修法 = `tab_text_summary_points`（tab→fold 点换算后走 FoldSnapshot::text_summary_for_range，折叠/行中感知），update 两处 + interpolate 三处全还原 zed 点区间；回归锁 `wrap_map::tests::repro_enter_edit_keeps_wrapped_row_content`（不变量：树内容字节总数 == 新文本、段界 char 对齐、段覆盖连续）。判据记忆点：**编辑后渲染崩在「光标所在行之外」的行 + 树坐标与 iso len 对不上（差值 ≈ 一段的字节数）= gap 填充丢了行中内容**；旧树 sum(input.len) 必须恒等于文本字节数，逐帧可断言。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `InputState::scroll_to` **可见行索引必须 checked_sub 守卫**（zed `scroll/autoscroll.rs` `autoscroll_horizontally` L427-431 同款谓词：目标行确属可见行才索引 layouts；2026-11-20 修，bead pi-flash-2pyq，用户实测 md 滚动态「替换全部」即崩，`crash-*.log` 全同栈 `panic_const_sub_overflow @ scroll_to`）：dqjd S2（6808ea6d）显示行收口把 pre-S2 的 `row.saturating_sub(visible_range.start)` 重写成裸减 `disp_row as usize - visible_range.start`。必崩姿势 = `SearchPanel::replace_all` 在 `replace_text_in_range_silent(0..len, 全文)` 后调 `scroll_to(0)`——**last_layout 还是上一帧的**（visible_range 停在旧滚动位），`offset_to_display_point` 走**新** wrap 快照，文档滚到中部时目标行 0 在视口上方 → `0 - N` 下溢 → panic unwind 出 FFI → abort。同入口受害：search.rs 命中跳转 363/371、replace_next 417、movement.rs:50 move_to——守卫一处全覆盖。**为什么 0.5.2 不崩**：当时 wrap_map gap bug（上一条）把 wrap 树弄歪，offset 0 被映射到错误高行恰好 ≥ visible_range.start 躲过裸减——修对 wrap 树反而把这颗潜伏雷露出来（「老版本是好的」可能是两个 bug 互相掩护）。修法 = `disp_row.checked_sub(visible_range.start as u32).and_then(get)`：目标行在视口上方时水平调整本就无意义（该行不可见），vertical 闭式解不依赖 lines 索引照常滚动，语义与 zed 守卫恒等。判据记忆点：**last_layout 是上一帧的，新快照映射出的显示行与旧 visible_range 不可比——凡「目标行可能不在可见行」的索引一律 checked_sub + get，禁裸减**；pif-ui A/B 复现脚本 `test/023-编辑器/replace-all-scroll-crash/run.sh`（未修复同手势必崩、修复后 53 处全替换 + 回顶）。
- **vendor 本地改动（升级必须重套）**：`input/search.rs` **fv-search Tab/shift-tab 必须对齐 zed cycle_field**（zed `search/src/buffer_search.rs` tab/backtab/cycle_field L1661-1690；2026-11-20 移植，bead pi-flash-8rzn，用户实测查询框 Tab 焦点落到编辑区而非替换栏）：上游 `on_action_tab` 是**故意**一步甩编辑器（Tab=离开面板），与用户肌肉记忆相悖。zed 语义 = 字段环转（查询框 → 替换框（replace 开时）→ 编辑器本体）取模轮转 + `cx.stop_propagation()`，且**截获靠 `capture_action`**（zed L462-463，捕获阶段祖先先于焦点元素）——zed 拦 `editor::Tab/Backtab`，PF 拦 InputState CONTEXT 现成绑定 `tab→IndentInline`/`shift-tab→OutdentInline`（state.rs L145/146），**无需新增键位或 action**；焦点落编辑器后面板退出焦点链，两键恢复缩进语义。同批对齐 zed `toggle_replace`（L1749-1761）：`show(replace=true)` 焦点自动落替换框（收起回查询框）——zed 用户靠 ctrl-h 续填，不必 Tab。判据记忆点：**字段焦点环转类语义先查 zed buffer_search.rs cycle_field；面板拦编辑器按键用 capture_action（祖先 capture 先于焦点元素自身 handler），新造 context 键位绑定会输给 InputState 深层 context 绑定（gpui 最深 context 优先）**；pif-ui 复现脚本 `test/023-编辑器/search-tab-focus/run.sh`（焦点落点 shot 目检，面板不在 snapshot 面）。
- **vendor 本地改动（升级必须重套）**：`input/element.rs` layout_cursor 软换行分支（**then_some 急切减法下溢 = 打开 md 直接崩溃**，2026-11-13，pi-flash-dv53 追修，`crash-*.log` 栈全在 `TextElement::prepaint→layout_cursor`）：`let disp_ix = (disp >= visible_range.start).then_some(disp - visible_range.start)` ——**`bool::then_some(v)` 的参数无条件先求值**（要惰性得用 `.then(|| …)`），软换行 md（text_wrapper 非 uniform）+ 滚动（visible_range.start>0：聊天流自动滚底/会话恢复滚动位）首轮 disp=0 < start → usize 下溢 panic。折叠移植（6b4dc84f）引入、abf9bf17 重写时保留；上游原文是 `ix >= visible_range.start` 无减法。修 = `disp.checked_sub(visible_range.start)`（Some 当且仅当 ≥，即原意图）。**判据记忆点：`then_some(算式)` 见到即疑——它在 guard 判定前就算完了算式**。
- **vendor 本地改动（升级必须重套）**：`input/fold_map.rs` `closing_bracket_indent_len`（**折叠块尾的闭合关键词保留在占位符后**，2026-11-13，pi-flash-dv53 追修）——zed `then⋯else`/`do⋯done` 折叠行的来源：zed closing_bracket_indent_len（display_map.rs:2267）用 `language_scope_at(row).brackets().any(|(pair,_)| line_text.starts_with(&pair.end))` **语言感知全量括号对表**（language.rs:1373 brackets() = config 全表，不做上下文过滤），fold 终点 = 闭合行缩进位 → 闭合行文本（else/fi/done/`}`）渲染在折叠占位符同一显示行且语法高亮照走（PF 端 row_segments 的 buffer 段）。PF 原硬编码 `['}',')',']','>']` 不认 bash 关键词对 → else 整行被吞掉到下一行（≠zed）。修 = `FOLD_BRACKET_ENDS` 静态表（**zed crates/grammars/src/<lang>/config.toml brackets 数组原样数据移植**：bash then→else/fi/elif、do→done、in→esac + rust/python/js/ts/go/json/css/yaml/c/cpp/proto/html/markdown/diff；不在 zed 参考仓的语言 java/csharp/swift/zig/cmake/elixir/graphql/scala/make/toml 沿用通用字符集兜底），语言名 = `InputMode::CodeEditor` 的 language（`fold_map_fold_at` 取出传入，zed language_scope 的 PF 对应物）。**语言配置类语义先查 zed crates/grammars/*/config.toml——括号对不只是标点，还有关键词对**。pif-ui 实测：sh if/else 折叠 = `then⋯else`（else 带关键词色、行号 1→2→6 跳跃）、展开 if/else/fi 同列。
- **vendor 本地改动（升级必须重套）**：`input/element.rs` fold 分支 runs 构建 + gutter 折叠标记（**折叠=整屏变灰 + 悬停底长条**，2026-11-13，pi-flash-dv53 追修）：
  - **折叠杀颜色的根因（行号基准错）**：fold_active 时正文走独立 runs 路径（`fold_row_texts.iter().enumerate()` 逐行 `row_segments` 重查 `hl.styles` 拼段）——`ix` 是**可视窗相对下标**（枚举起点 = visible_range.start），`row_segments` 要**绝对 fold 行号**。未滚动时相等掩住它；一滚动全体错位——第 k 行文字配第 k 行（另一行）的语法段，查到注释行整行灰、查到无捕获行整行默认色（用户实机截图整文件灰即此；同构建本机 pif-ui 折叠 agent-workspace.sh 复现 keyword 1082→0）。修 = `(last_layout.visible_range.start + ix)` 换绝对行号。**zed 不变色是因为它没有第二条路径——fold 只是 display map transform，高亮恒在 buffer 空间查询；PF 移植时给折叠态单开管线，就多一个行号基准要自己背**。
  - **悬停底改紧凑方钮**：zed Disclosure = IconButton（Subtle）——hover 底是图标外一圈（icon 14 + 各向 4px，rounded 4），非整个 fold 带（right_padding = 4ch）；字号一大整带宽就贴住行号/正文成"长条"（同截图）。折叠态 chevron = Selected、展开 = Muted 不变。
  - **判据**：缩略图不可信——浅底深蓝 #183691 在压缩缩略图里读作"黑"，颜色断言必须 `getdata` 数像素（本次两次误判全靠像素统计翻案）；fold 态取色排查先查 `row_segments` 的行号基准。
- **vendor 本地改动（升级必须重套）**：`highlighter/highlighter.rs` parse 读取回调 + `input/state.rs` IME 组合选区 + `input/mode.rs` InputEdit 旧坐标（**中文 md 编辑进程瞬间消失**，2026-10-20，用户实机三连崩 `crash-*.log` 全同栈）：
  - **炸点**：`update()` 里 `&chunk[offset - chunk_byte_ix..]` 裸切片。tree-sitter 在增量树与文本不自洽时会索要**落在多字节字符中间**的 offset（中文一字 3 字节），切片直接 panic；而该闭包被 tree-sitter 经 `extern "C"` 调回，panic **不可 unwind** → `panic_cannot_unwind` → abort（0xc0000409，无报错框、窗口直接消失）。crash log 记到的是 abort 那条（`library/core/src/panicking.rs:225 panic in a function that cannot unwind`），**原始 panic 消息会因 crash 日志按秒命名被同秒覆盖**——排查这类事故先改日志命名再谈复现。栈特征：`tree_sitter_json` / `_CxxFrameHandler3` / `RaiseException` / `CallWindowProcW`（符号解析只剩 C 静态库名，别被带偏去查 JSON 语法）。
  - **脏 offset 主源（根因）**：`replace_and_mark_text_in_range` 的 `new_selected_range_utf16` 是**新文本内**的选区（组合串 caret），转绝对偏移基准应为 `range.start`；原式尾端错加 `range.end`（旧替换区间末尾）→ 中文 IME 每次组合更新（替换已标记文本 M>0）选区末端多加 M 字节，越过插入文本落进后续汉字中间；脏区间随后经替换兜底路径直通 `InputEdit`。已改 `+ range.start` 并钳 `[start, text.len()]`。
  - **次源**：`mode.rs::update_highlighter` 三处 Point 全在**新文本**上算（`old_end_position` 语义丢失，多行/含换行替换时行号错）。已改为调用方传变异前快照（`update_highlighter(.., old_text: Option<&Rope>, ..)`，渲染帧零值路径传 None 退回新文本）。
  - **保命层**：回调里 offset 非字符边界时回退到前一字符边界（宁可给上游一段错位字节产生可恢复解析错误，不让它带走进程）。**通用规则：任何要交给 C/C++（tree-sitter、DirectWrite、平台回调）的闭包里，对用户文本的切片都必须过 `is_char_boundary` 守卫**——这类 panic 不是普通崩溃，是进程级 abort，catch_unwind 也兜不住。
  - 复现配方（本次定性用，探针已删）：`SyntaxHighlighter::new("markdown")` + 文章 rope 全量 parse 打底，再按 vendor 口径喂 `InputEdit` 做多行选区替换 / mid-char 脏区间，即可在 `highlighter.rs` 同点位复现同款 abort。
- **vendor 本地改动（升级必须重套）**：`input/movement.rs` + `input/state.rs`（**Shift+↑/↓ 选区按显示行逐行 + 保列**，2026-11-11，用户实机「按住 Shift 上下不是逐行跳而是按段跳，无法精准选取」）：上游 `select_up`/`select_down` 用 `start_of_line()`/`end_of_line()` 按**逻辑行**首尾跳——`select_up` 落「本逻辑行首 −1 再退一格」= 上一逻辑行行尾，`select_down` 落「本逻辑行尾 +1 再进一格」= 下一逻辑行第 2 字符。两个缺陷叠加：①软换行下一个段落 = 一个逻辑行，光标在段落中段按一次就跳过整段；②从不保列。而不带 Shift 的 ↑/↓ 走 `move_vertical`（显示行 + preferred_column）是对的，所以只有选区版坏。修法：movement.rs 新增 `select_vertical(move_lines)`，与 `move_vertical` 同一套换算（显示行、preferred_column 目标列、PF-024 折叠列换回 doc 偏移），终点改走 `select_to`（保留锚点端，越过锚点的翻转它现成处理）；`select_up`/`select_down` 改为转发 ∓1。配套两点：①`select_to` 的 `update_preferred_column` 由「仅空选区」改为**无条件**（目标列跟随选区头）——Shift+←/→、词选、行首尾选、鼠标拖选/shift+点击都经它移动选区头，不重算则目标列停在起选处，紧接着 Shift+↑/↓ 选区头横跳回锚点列；②`select_vertical` 在 `select_to` 之后显式恢复原 `preferred_column`（纵向粘性：经过短行/空行回到长行列不漂，同 `move_vertical`）。视口跟随不用另接 `scroll_to`——`element.rs` `layout_cursor` 的 `selection_changed` 分支本就按选区头逐帧跟随。**同族未修（已知偏差）**：`home`/`end` 与 `shift-home`/`shift-end` 仍按逻辑行（zed `stop_at_soft_wraps` 是先停显示行首尾），composer/编辑器共用同一 `InputState`，此补丁两处同时生效。
- **vendor 本地改动（升级必须重套）**：`input/assist.rs`（**新模块：输入辅助 typing assists**，2026-11-11，beads pi-flash-1rd8 P1a，全面对齐 zed）：以 ts_lang 名为键的静态语言辅助表（zed 用 grammars config.toml 驱动，PF 无语言配置层）。①auto-surround：code_editor 有选区时键入单字符开括号/引号（含 md `*` `~`）包裹选区、选区保留在内部（zed use_auto_surround）——钩子在 `input/state.rs` `replace_text_in_range` 顶部：纯键入路径（无显式 range、无 IME 组合串、单字符）先过 `try_type_assist`，backspace/paste/indent 等动作路径不进辅助；composer 等非 code_editor 模式不受影响。②列表续行族（zed extend_list_on_newline，仅 markdown 表）：`enter` 重写为 `enter_newline_assist`——`- ``* ``+ ` 续行、任务 `- [ ] ``- [x] ` 续行回未勾选、有序 `1.`→`2.`（zed pattern `(\d+)\. ` 非正则实现）；空列表项 Enter = 退列表（顶格清标记 zed ClearCurrentLine；带缩进退一个制表位保留标记 UnindentCurrentLine，连按逐级退出嵌套）；md wysiwyg 与源码态共用 InputState 同时生效。③默认换行缩进改 zed 语义：当前行缩进截到光标列（原 `indent_of_next_line` 取下行缩进——已删除）；光标贴住缩进末尾时编辑扩展到行首清残留空白（防尾随空格）。④整行复制/剪切：code_editor 空选区 Ctrl+C/X 取整行（含行尾换行；末行无换行补换行符进剪贴板文本），剪贴板带 `pf:entire-line` 元数据（gpui Windows 后端注册格式随 OS 剪贴板往返持久），空选区粘贴时插到当前行上方、光标落回原列（zed clipboard.rs entire_line 语义）——外部复制无标记走普通路径；composer 保持空选区吞键。pairs 表已登记 close/newline/surround 旗标，autoclose/overtype/成对删除/花括号三行结构/注释续行随 P1b 批次接入。
- **vendor 本地改动（升级必须重套）**：`input/assist.rs` + `input/state.rs` + `input/movement.rs`（**输入辅助 P1b：autoclose 族 + 注释续行**，2026-11-11，beads pi-flash-1rd8）：①autoclose：code_editor 空选区键入 close=true 开括号/引号 → 补闭合对、光标落对内（zed use_autoclose）——三条件对齐 zed：后文须行尾/空白/`autoclose_before` 表（"`;:.,=}])>`"）/闭合括号（压词字符不补）、引号前文非词字符（it's 中打 ' 不补）、引号本行前已有奇数个同符视为闭合引号不补。②autoclose 追踪（新字段 `state.autoclosed_pair`，zed AutocloseRegion 对应物）：随编辑平移/失效（replace_text_in_range 通用路径统一调整：对内编辑平移闭合符、触及括号本体或范围外编辑失效）；光标移出即失效（move_to/set_selected_range/set_selected_range_reversed 三口拦截——键盘移动+鼠标点击都汇经 move_to）。③overtype：光标恰在自动补入闭合符前键入同符 → 越过不插入（zed should_skip；`always_treat_brackets_as_autoclosed` zed 默认 false 未做）。④backspace 成对删除：仅对自动补入的括号对（结构校验兜底），单步 undo。⑤花括号/圆括号对内 Enter 三行结构（zed insert_extra_newline_brackets；中行按制表位一档缩进，无 indent query）。⑥注释续行（zed extend_comment_on_newline，优先级 comment > 块注释 > 列表）：行注释表（rust `/// ` `//! ` `// `、js/go/c `// `、python/toml/yaml `# `）光标过标记即续；块注释 `/* */`（prefix `* ` tab_size 1）——start tag 行三行结构（`*` 对齐星号位）+ `* ` 前缀行续行；「在块内」判定无 tree-sitter scope，用有限行向上扫描近似（光标行按光标前文本判 start/end 先后，平衡行中性继续；嵌套注释不计，仅 Enter 触发非热路径）。edition 2021 无 let-chains/无 is_none_or，写法注意。
- **vendor 本地改动（升级必须重套）**：`input/assist.rs` + `input/state.rs`（**输入辅助 P2：粘贴重缩进 / md URL 粘贴 / 缩进区退格**，2026-11-11，beads pi-flash-1rd8）：①多行粘贴重缩进（zed auto_indent_on_paste 的 Block 模式近似；PF 无 indent query）：以光标行缩进为锚、保持粘贴块相对缩进——行首粘贴（光标贴/在行首缩进内且行无前文）全行跟随，行中粘贴首行原样、后续行跟随；markdown 关（zed markdown config 显式 `auto_indent_on_paste=false`）、FALLBACK 关（无语言 no-op parity）；制表缩进按字符计列的近似。②markdown 选区上粘贴独立 URL → `[选区](url)`（zed edit_for_markdown_paste；`is_standalone_url` 为 linkify 的简化——http/https 前缀 + 全文无空白；选区本身是 URL 或空选区走普通路径）。③backspace 行首缩进区退格（zed editor.rs tab-stop 分支）：空选区、光标在行首缩进内（col>0 且 ≤ 行缩进）→ 一次退到上一制表位（floor((col-1)/unit)*unit），分支顺序 成对删除 > 制表位退格 > 默认删一字符。
- **vendor 本地改动（升级必须重套）**：`input/assist.rs`（**输入辅助 P3：语法感知缩进 #6/#7**，2026-11-12，beads pi-flash-1rd8，P1a-P2 收尾）：LangAssist 增四字段 `auto_indent`（#7 总门控，markdown/未知语言关）/`indent_after`（换行增档触发词尾：python+yaml `:`、rust+js `=>`、html `>`；开括号字符恒触发不进表）/`outdent_rules`（新行首词命中→锚行对齐，python else/elif/except/finally + c else，valid_after 锚词表 zed decrease_indent_patterns 同源）/`dedent_close`（#6 门控，md/未知关）。①#7 换行语法感知（zed suggested_indents 的 per-language 近似，zed 真实现 = tree-sitter indents query + 异步 autoindent pass，PF 无 tree-sitter）：`enter_newline_assist` 默认缩进改走 `syntax_indent_for_newline`，四判定——(a) 空白行 basis 向上找最近非空行（zed auto_indent_using_last_non_empty_line，cap 200 行），该行 `{`/`:` 等结尾则 +1 档；(b) 新行以闭合括号开头 → `find_matching_open_indent` 对齐开括号行缩进并吞残行首空白（zed @end capture/outdent + autoindent 重写整行缩进）；(c) 新行首词命中 outdent 规则 → 向上找首词 ∈ valid_after 且缩进更浅的锚行对齐（cap 200 行），找不到退一档；(d) before 剥行注释（strip_line_comment 取各标记最早出现处）后以开括号/indent_after 词尾结尾或净开括号>0（同行 `{(` 未闭合，zed indents range 跨行近似）→ +1 档。未命中回落 P1a 语义（当前行缩进截到光标列）。②#6 行首键入闭合括号反缩进（zed on-type formatting 的无 LSP 近似）：`try_type_assist` 空 sel 块 overtype 之后、`dedent_close` 门控——光标前全为行首空白时 `find_matching_open_indent` 回扫（同对字符计数、行 cap 200 + 字节 cap 512KiB 双预算）取开括号行缩进替换前缀再插闭合符（顶格且行尾时补缩进 = indent-up 向；顶格插行中内容前不动作）；两次 silent replace 同拍（history 1s group interval）并成一步 undo，autoclose 追踪经通用 replace 路径自动平移。③TABLE 扩容：cpp/csharp/java/swift 并入 C_LIKE（此前落 FALLBACK 仅基础括号对；P1b autoclose/P3 行为随之覆盖，zig 因无块注释保持 FALLBACK）。字符串/注释内同形括号不识别（无 tree-sitter 的启发式近似，已注明）；composer 非 code_editor、md 两态（auto_indent=false）行为不变。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `code_editor()` 默认 **tab_size 2→4**（2026-11-15，用户实测反馈）：zed settings/default.json:1658 全局默认 4（bash/sh 等多数语言无覆盖，仅 Dart 等少数语言设 2），组件库旧默认 2 会让 4 空格缩进文件的 indent guide 深度逐级**翻倍**（depth = indent.len/tab_size，2→4 时每级出一对 guide，4 列 vs zed 2 列）。Tab 键插入宽 / tab 字符渲染宽 / indent guide 深度三者同源于此值。zed 的 per-language tab_size 覆盖表（Dart=2 等）PF 尚未移植，需要时补语言注册表字段。
- **vendor 本地改动（升级必须重套）**：`input/fold_map.rs`（新模块，替代已删的 `input/fold.rs`）+ `Cargo.toml`（sum-tree 依赖 zed-sum-tree 0.2.0 → gpui_sum_tree 0.2.2，fold_map 需要 find/find_exact）+ `input/{mod,state,element,movement}.rs`（**块级折叠：zed FoldMap 全量移植 + gutter 折叠符号 + indent guides**，2026-11-13，beads pi-flash-dv53，禁自研全量对齐 zed 无 LSP 路）：①映射层 = zed display_map/fold_map.rs 全量移植（FoldMap/FoldMapWriter/FoldSnapshot/Transform/Fold + SumTree transforms，折叠区间替换为 "⋯" 占位符的一等编辑变换），类型替身：MultiBufferSnapshot→Rope、Anchor→byte offset（shift_fold_ranges_for_edit 显式平移）、InlaySnapshot→恒等包装、MBTextSummary→TextSummary；fold/unfold/sync 与 zed 逐行同构。②crease 构建 = zed display_map.rs:2241/2290 移植（starts_indent 资格 + crease 起点=**行尾偏移**、终点=闭合括号缩进位 → 显示形态 `fn main() {⋯}`，闭合符跟占位符后）。③gutter 符号 = zed Disclosure/prepaint_crease_toggles 对齐：GutterDimensions（left=ch_width、right=**ch_width×4 符号带**、数字右对齐于符号带左侧）、chevron 用 zed assets svg **原文路径**（16 视箱 stroke 1.2，IconSize::Small=14px 渲染——**PF 有意放大到 20px**（zed 14px 视箱里 chevron 笔迹仅 ~48%≈7px，用户实测太小；PF 同步放大 20px≈9.7px，hover 药丸随 icon_px）；hover 命中 = prepaint 给每个可折叠/已折叠行符号带插 hitbox + paint 末尾 set_cursor_style(PointingHand)（zed Disclosure IconButton cursor_pointer 同语义，行号/正文光标不受影响）；折叠态显 ChevronRight ˃ + Color::Selected(text_accent)，展开态 ChevronDown ˅ + Muted）、折叠块首恒显/可折叠行 hover gutter 或光标行显、悬停行 secondary 药丸；点击命中带 = 符号带（width-right_padding..width）。④unfold_at = zed fold.rs:497 语义 `unfold_intersecting(行区间, inclusive=true)`——**crease 起点在行尾，行区间与折叠区间相切必须算相交**（inclusive=false 时点击箭头展开无效，踩过）。⑤indent guides = zed multi_buffer.rs:6182 indent_guides_in_range 走栈算法单 buffer 版 + indent_guides.rs fold 过滤（被折叠块完全包含的 guide 不画：fold 起点行 < guide 起点行 && fold 终点行 ≥ guide 终点行）+ element.rs column_pixels/paint_indent_guides（paint 顺序：背景后行号前；1px 竖线 theme border；y 按 wrap 显示行模型 to_display_point）。⑥渲染几何层全在 fold 空间：calculate_visible_range 返回每显示行 (缓冲行号, fold 行首, 行文本) 三元组、layout_cursor to_fold_point、move_vertical/select_vertical 显示行移动、shape_window fold 窗。⑦自动化观测面 editor_folds（ranges/hidden/geom）不变。**陷阱三则**：(a) gpui_sum_tree 0.2.2 的 SeekTarget blanket 是 `Dimensions<D1,D2,D3> for D1`（D1 须自 SeekTarget<D1>），且 find 传 `&Target`——方法 `&self` 接收时传 `&self` 成 `&&FoldPoint` 编不过，须**值接收（Copy）再传 &self**；(b) zed InlayOffset/InlayPoint 是双层 newtype（`.0.0`），PF 替身单层——移植 zed sync 段的 `.0.0` 要剥一层，并给 InlayPoint 补 row()/column()/Add/Sub（zed inlay_map.rs 原文）；(c) layout_lines 的 wrapped_lines 填完必须 `line_layout.set_wrapped_lines(...)`——rewire 时丢过这行，症状=行号/光标/选区正常但正文全空白（垫空 ShapedLine 照常 push）。pif-ui 实测：fold-sample.rs 折叠 [[11,236]] 行号 1→14 `˃ fn main() {⋯}`、再点展开 ranges 清空、guides 折叠块内隐藏未折叠块保留。
- **vendor 本地改动（升级必须重套）**：`elements/text.rs` + `platform/windows/direct_write.rs`（**截断排版 run 边界对齐**，2026-11-27，beads pi-flash-t2hb）：`TextLayout::layout` 的测量闭包会被 taffy 以不同可用宽度调多趟，而 `truncate_line` **原地改写** runs——runs 在闭包外只建一次时，「第一趟按窄宽截断、第二趟不再截断」的第二趟拿 122 字节短 run 去排 123 字节原文，DirectWrite 按 run.len 字节切片正切进尾部 '…'（120..123）→ `byte index 122 is not a char boundary` panic（真机事故：会话右键详情卡 line_clamp 标题，标题= pi preview 120 字节截断 + '…'，同签名六连崩；crash log `direct_write.rs:595`）。修两层：①根修 text.rs 每趟测量重建 runs（`runs_template.clone().unwrap_or_else(...)`，截断只污染本趟副本）；②兜底 direct_write.rs `layout_line` 两处 `&text[utf8_offset..start+run.len]` 切片过新私有 helper `floor_char_boundary`（min(len) + 回退最近字符边界）——同类错排降级为分段字体错，不再崩进程。**通用规则（同上 tree-sitter abort 条）：交给平台文本系统的 run 边界必须字符对齐，崩与不崩只差调用方运气；兜底把下限抬到「错排不崩」。**回归：`crates/app/tests/vendor_text_boundary.rs`（事故原件 123 字节 + run len 122/123/999 三变体，走 `TextSystem::platform_text_system()` 公开访问器直达切片点）。
- **vendor 本地改动（升级必须重套）**：`input/state.rs` `enter_submits`（**多行框 Enter=提交，不插换行**，2026-11-29）：多行 `enter()` 原文无条件 `replace_text_in_range_silent(None, "\n")`（单行才只 emit PressEnter）——会话改名卡是「多行显示（`.lines(3)` 长标题折行）但单行语义（标题不该含换行）」的框，Enter 误插 `\n` 落进台账，psp 行被撑成三行高（真机事故；laggy 下用户连按 Enter 还会多处落账）。补丁：`InputState` 增 `enter_submits: bool`（默认 false）+ `.enter_submits()` builder；置位后多行 `enter()` 跳过换行插入（Shift+Enter 同语义，换行路径全封），只走末尾 PressEnter emit——宿主 on_submit 链照走。app 侧开关 = `ui::TextInput::submit_on_enter()`（ensure_state 转接；普通多行框 composer 等不受影响）。兜底层：`pi_link::session_names::sanitize_name`（换行族拍平成空格）挂台账写侧 `set_at` + 读侧 `get_at`/`overlay_map` 双侧——历史脏名读出口自愈；改名卡 commit 路径（psp_actions）粘贴多行同样先净化。

- **vendor 本地改动（升级必须重套）**：`input/state.rs` `enter()` 非提交多行框 **Shift+Enter = 纯换行且不 emit PressEnter**（2026-12-02，038-4 InputPanel 误发送事故）：composer 发送链依赖裸 Enter 的「插 \n + emit PressEnter」→ 宿主剥 \n 发送（compose.rs 剥 \n 技巧）；而 9a6eb733 给 shift-enter 加了键位绑定→`Enter{secondary:true}`（意见框 shift_enter_newline 档靠 secondary 识别）后，shift-enter 落进同一路径——composer 宿主把 secondary emit 分发给 `on_submit_secondary`（090 Ctrl+Enter 插话链）→ **shift-enter 变成发送**（用户连发重复消息实锤）。修法：`enter_submits=false` 的多行分支在 code_editor/裸换行之前捕 `window.modifiers().shift` → 只插 \n 提前 return（不 emit）。各档语义矩阵：composer 裸 Enter=发送 ✓ / Shift+Enter=纯换行 ✓ / Ctrl+Enter（secondary-enter）=插话链 ✓；意见框（enter_submits+shift_enter_newline 档）Shift+Enter=换行不走提交 ✓；改名卡（enter_submits 无档）Shift+Enter=提交（单行语义不变，2026-11-29 事故背书）✓。**判据记忆点：enter() 末尾的 PressEnter emit 是提交/发送语义，非提交多行框的换行变体必须提前 return；shift 修饰判断用 `window.modifiers().shift`，别靠 secondary 字段（ctrl-enter 与 shift-enter 共用 secondary:true）**。

- **vendor 本地改动（升级必须重套）**：`input/state.rs` 三处鼠标点换算（index_for_mouse_position / fold_pos_for_mouse / utf16 命中）收口进链 `display_point_to_fold_point`（**行首 tab 段反算下溢崩进程**，2026-12-04，beads pi-flash-0q4q，真机崩 crash-1796337777）：旧路径是移植发明的行级表反算（显示列 −indent +seg_start → `TabExpansion::expanded_to_source` 过半落右），段起点 `exp - count + 1` 因结合序先算 `exp - count`，tab 段贴行首（鼠标落缩进左侧 −indent 打到 0）时 0-1 下溢；panic 在 Win32 window_procedure 不可 unwind 直接 abort。zed 无此面：点击 = point_for_position（显示列，缩进本就是 wrap 布局一部分，无减 indent 一步）→ to_point 固定 Bias::Left 落 tab 起点，tab 反算走 collapse_tabs（减法全带守卫）。修法 = 拆发明反算（expanded_to_source + 过半落右启发式删除；map/is_tab 渲染层保留），鼠标路径统一走 dqjd S1 移植的 `TabSnapshot::tab_point_to_fold_point`（`display_point_to_offset` 委托同一叶子）——**行内反算禁再写分支，一律链**。行为变更：点击 tab 空白右半不再落 tab 后（旧启发式），对齐 zed 落 tab 起点。测试缝 `pif_tab_point_to_fold_point`（`input/mod.rs` re-export + `Bias`），回归 `crates/app/tests/vendor_tab_map.rs`（zed 参考实现 expected_collapse 双 bias 逐位对拍 + 事故签名扫 + Left 钉值）。**判据记忆点：有 zed 原实现可对就移植原文，禁自造近似路径——本仓四起崩（wrap gap、scroll_to 裸减、then_some 急切、本次下溢）全是「发明改写」引来；修 bug 时补守卫只是止血，收口进链才是除根**。

## 流式热路径三件套（2026-11-06，116 t/s 真机卡死修复，pi-flash-yftj）

v0.4.3 + 快模型（116 t/s）真机：agent 流式时整 app 卡死、切插件面板冻结。
根因不是锁（Chat/SessionRuntime 全程无锁，事件泵就是主线程 task），是主线程
串行队列饱和。三件套（改 `session/runtime/**`、`editor/markdown`、`session/
mod.rs` 时不得回退）：

1. **泵批处理**（pump.rs）：首条事件到达后等 30ms，窗口内积压整批一次
   `WeakEntity::update` 按序喂 on_event。实测：2000 条 delta 洪水从 2000 次
   唤醒降到 13 次。事件顺序不变（BATCH_CAP 256 溢出留给下一轮）。
2. **notify 33ms 节流**（events.rs `notify_list`）：列内容类拍（pump/bash/
   外部观察/帧补账）统一最小间隔，间隔未到置 pending 由 trailing timer 补拍
   ——事件停了最后一拍也能落地。终端态（轮终/错误/进程死亡）不经此函数，
   照旧直拍。pager.sync 幂等且按当前 messages 全量对账，推迟安全。
3. **流式块解析/估算时间门**：markdown `stream_gate_blocks`（150ms，前缀增
   长才复用上一棵解析树——交替流式块退化为原行为只慢不错）+ `stream_est_
   throttled`（250ms，t/s 徽章本来就是这个粒度）。非流式路径与既有 LRU 不动。

**通用规则：流式增量路径的任何 O(已流式内容长度) 工作（拼接/重解析/全文估
算）必须过时间门，不得每帧现算**——帧成本随内容增长，快模型下 8.6ms/事件
间隔必被击穿。缓存只对不变内容有效，流式尾恒 miss，门是唯一挡板。

## 插件扇出禁隐式首装（不变量，2026-11-06）

广播 tick（inputpanel/session）、page-active、徽标、功能栏全是**隐式路径**：
就绪检查只认已装载实例（`Chat::plugin_loaded`），**绝不调 `plugin_ready`**。
否则流式期间每拍扇出 × 全体插件 = UI 线程 QuickJS/wasm 首装突发。首装只归
用户显式动作（开面板/页签、点面板元素、开弹窗）；晚装插件的首拍语义由装载
补拍兜住（`plugin_catchup_page_active`：page-active 在 onPanelOpen/render 之
前落地；inputpanel 靠装载伴随的 notify→tick 差分扇出）。`tick_session` 派发
后即记账——「notified==0 不记账重试」曾退化为每 notify 全量扇出风暴（实测
一次洪水会话 87 次派发 vs 修复后 2 次）。台架：`test/030-流式卡死/`。

## div 缺省非 row flex：子容器漏 .flex() 即纵向堆叠（2026-11-06）

gpui 的 `div()` **不带 `.flex()` 时不是横排 flex row**——子元素纵向堆叠（块状
排列），且**不报错不告警**，纯靠肉眼验收发现。典型事故：子代理面板行重排时
把带 `.flex()` 的旧行二容器改成 stats 容器，漏搬了 `.flex()` → 统计段竖排挤
爆 80px 卡、下方行被顶出可视区（验收④返工）。规则：**凡 children() 多元素
横排的容器，`.flex().items_center().gap(..)` 三件套必须显式齐**；review 时
见到「新增容器 + children(vec) + 无 .flex()」直接判错。

## 虚拟列表的槽位只认「列表侧结构」（2026-11-08，会话区「乱跳一下再归位」）

`list()` 的 render_item 闭包收到的下标是 **ListState 里的条目下标**，而列表
结构由宿主 splice 维护，**可能落后于数据**：`notify_list` 有 33ms 节流门，
新消息 push 进 `messages` 到 `splice` 之间隔着若干渲染帧——而 agent 运行期
等待行点阵 / 工具卡 spinner 的 `with_animation(.repeat())` 每帧都
`request_animation_frame()`，那几帧真的会被画出来（`elements/animation.rs`
的 request_layout 里请求新帧）。

事故形态：会话列表条目序 `[msgs | phase | spacer]`，旧渲染闭包按
`messages.len() + phase_row_visible()` **现算**垫片下标。数据一超前 1 条，
垫片槽位就被当成等待行渲染——一整屏内容区高的垫片塌成 30px，`layout_items`
的覆盖条件 `pt + below + spacer + pb < H` 成立 ⇒ 逻辑位被夺成贴底胶水 ⇒
整块内容被拽到屏底；≤33ms 后补账 sync 挂回垫片又钉回锚点顶。观感 =
「agent 一发消息，内容乱跳一下再归位」。

规则：**渲染闭包分配槽位/判断条目身份，只能读列表侧的记账快照**
（`chat_list::ChatList::listed()` + `chat_list::row_slot()`），并对超出记账
的消息下标做钳制；一个条目在结构未变前**高度不许变**（等待行的显隐也要等
sync，否则跟尾胶水期改末条高度 = 整屏推上/推下）。数据侧计数只能用于「数据
是否比列表新」的判断，不能用于下推条目下标。

## repeat() 动画不限帧 = 整窗满帧率重绘烧满一核（2026-11-09，输入卡顿根因，pi-flash 动画限帧）

`AnimationElement::request_layout`（`elements/animation.rs`）在动画未完时无条件
`window.request_animation_frame()`（= `on_next_frame(|_, cx| cx.notify(current_view))`）。
gpui 没有任何局部重绘——**每帧动画都是整窗重排+重绘**，repeat() 动画把窗口
帧率顶到渲染极限：debug 每帧 13-18ms ⇒ ~66fps ⇒ 烧满一核。实测：用户实例屏上
有 spinner 时单核 102%，无 spinner 隔离实例 2.3%；打字卡顿的真相是「每键一帧
都在和 66fps 的动画帧抢 15ms 的整窗渲染」，spinner 一停卡顿即消失。oneshot
动画（工具卡 chevron 150ms、ctx_tip 160ms）放完即停，无害；病源只有 repeat()：
`ui::working_dots`(1500ms)、`ui::spinner`(900ms)、`ui::spark_spinner`(1800ms/
24fps：8 针等分 ⇒ 仅 45° 对称，900ms 时视觉周期 112.5ms 看着飞快；2026-11-10
真机定档 2400「偏慢」→ **1800「不快不慢」**，中途试 1600/30fps 更顿已回退)、
nav_panel 计时行(1000ms)、user_row loader(900ms)。

规则：**repeat() 动画必须 `.with_fps(n)`**（vendored 补丁新增，旋转 spinner
24、离散点阵 15、纯文本计时 2）。实现：`min_frame_interval` 进 `Animation`；
节流续帧不链帧，改 spawn `Timer::after` 延迟再 notify；且全局
`AnimationFrameThrottle` 按窗口共享一个 pending 续帧——N 个 spinner 并存也只
有 1/interval 的帧率，不会叠加。外部帧（输入/流式事件）照常随时重绘并按
`state.start` 采样 delta，观感只有轻微步进。注意 timer 触发后 pending 在
handle.update 闭包内移除，窗口已关则该条目滞留（按句柄为键，量级可忽略）。

**限帧之后的「不流畅」是真机题，不是纯算术题**（2026-11-10，spinner 栈）：
24fps ⇒ 帧间隔 41.67ms。理论上 ① 对称图标（8 针等分 spark）一格（45°）要
非整数帧（1800ms 下 5.4 帧）会格间 5/6 交替、作匀步不匀；② 41.67ms 在 60Hz
上 = 2.5 个刷新周期 ⇒ judder。但按这套算出来的 1600ms/30fps（每格整 6 帧、
33.33ms）**真机更顿，已回退到 1800ms/24fps**。教训：整数化只在「帧间隔能
整除实际刷新率」时成立，而实际屏往往不是 60Hz（144Hz 下 41.67ms = 6 周期
正好整，33.33ms = 4.8 周期反而抖）；**改这类参数前先问清显示器刷新率，
并在真机上对比，别照公式硬套**。

**陷阱：`AnimationFrameThrottle` 必须用 `default_global` 取，禁 `global_mut`**
（2026-11-09 崩溃根因）：该全局没有任何启动期 `set_global`，而 `global_mut`
对未赋值全局直接 panic（「no state of type ... exists」）——首个 with_fps
动画元素首次布局即炸（spinner/working_dots 一上屏就崩，日志
`crash-*.log` 报 animation.rs:219）。panic 又穿 winit Win32 事件回调的
extern 边界 → abort 0xc0000409 STATUS_STACK_BUFFER_OVERRUN，表象是
「发消息就闪退」。修复：两处取用改 `default_global`（缺省自动落 default，
补丁自洽，`#[derive(Default)]` 本就在结构体上）。今后给该全局加字段也
无需初始化钩子。

## pulldown-cmark 单波浪线删除线：Tag 层单/双不可分，须 offset_iter 数 ~（2026-11-11，pi-flash-e210f7cf）

`ENABLE_STRIKETHROUGH` 下 pulldown-cmark 0.13 把同段内**配对的单 `~`** 也当
删除线（未开 ENABLE_SUBSCRIPT 时单 `~` 直接落 Strikethrough，见其
parse.rs:995-1007），且无开关、`Tag::Strikethrough` 不携带定界符长度——
CJK 文本「约 ~4.5%」「5~10 倍」一配对整句中划线（调研 AMD 会话实测）。
pi-web remark-gfm 是 `{singleTilde:false}`，PF 必须对齐。修法（两处，
**agent 消息有两条渲染路径，漏一处白修**）：

- **自研渲染器**（流式块/用户行/doc 预览，editor/markdown）：解析改走
  `into_offset_iter()`，**End 事件区间恰为闭合定界符**（`src[range]` 数
  `~` 即定界符长度；开闭长度必相等），单条则把配对的 Start/End 事件改写
  成字面 `Text("~")`，内容事件不动——实现在 `editor/markdown/cache.rs`
  的 `parse_events`。
- **gpui-component TextView**（agent **定稿**块换装求划选/复制，
  session/messages/textview.rs 的 AgentMarkdown）：它内部用 `markdown`
  crate（mdast），`ParseOptions::gfm()` 默认
  `gfm_strikethrough_single_tilde: true` → 单 `~` 成 Delete 节点。
  vendor 内直接改 `text/format/markdown.rs:parse`，展开 ParseOptions 把
  该字段置 false（vendor/** 永不格式化，本地补丁面自注释）。

教训：**「单例不配对」的测试是假绿**（一个 `~` 天然配不成对，怎么写都
过），回归用例必须给成对单 `~` 的真实句子；另 `$…$`（ENABLE_MATH）会先
吃掉 `$500B~$` 这类片段，写用例时别让两个扩展掺在一起断言。

## 定稿块 mermaid：TextView 不识围栏图，AgentMarkdown 拆段（2026-11-11，pi-flash-拆段）

「agent 消息两条渲染路径」的另一处坑：PF 的 mermaid 管线
（mermaid-rs-renderer → SVG）住在**自研渲染器**里，只覆盖流式块/用户行/
doc 预览；agent 定稿块换装 gpui-component TextView（划选/复制）后
```mermaid 只能落普通码块——pi-web 的 MermaidBlock 在 web 端处处出图，
PF 定稿块不出图即 parity 破坏。修法：`AgentMarkdown::render` 先走
`mermaid::split_mermaid_segments` 按**顶层（0 缩进）** ```mermaid/~~~mermaid
围栏拆段（字节切片重建原文零改写；口径对齐 parse/block.rs 的
`info.trim() == "mermaid"`；未闭合围栏延伸到文末；图渲染失败该段回退
TextView 码块），图段走 `diagram_element`（自带 LRU），文本段逐段
TextView、**id 必须逐段唯一**（`{id}#m{ix}`，use_keyed_state 按全局 id
存解析树，同 id 撞树）。缩进围栏不抽——留给 TextView 兑底，与旧行为
一致，别试图在拆段器里做完整嵌套解析。

## 定稿块 mermaid：TextView 不识围栏图，AgentMarkdown 拆段（2026-11-11，pi-flash-拆段）

「agent 消息两条渲染路径」的另一处坑：PF 的 mermaid 管线
（mermaid-rs-renderer → SVG）住在**自研渲染器**里，只覆盖流式块/用户行/
doc 预览；agent 定稿块换装 gpui-component TextView（划选/复制）后
```mermaid 只能落普通码块——pi-web 的 MermaidBlock 在 web 端处处出图，
PF 定稿块不出图即 parity 破坏。修法：`AgentMarkdown::render` 先走
`mermaid::split_mermaid_segments` 按**顶层（0 缩进）** mermaid 围栏拆段
（字节切片重建原文零改写；口径对齐 parse/block.rs 的
`info.trim() == "mermaid"`；未闭合围栏延伸到文末；图渲染失败该段回退
TextView 码块），图段走 `diagram_element`（自带 LRU），文本段逐段
TextView、**id 必须逐段唯一**（`{id}#m{ix}`，use_keyed_state 按全局 id
存解析树，同 id 撞树）。缩进围栏不抽——留给 TextView 兑底，与旧行为
一致，别试图在拆段器里做完整嵌套解析。

## mermaid 大图自然尺寸 + 缩放 + 主题配色（ks7w 四期，beads pi-flash-mfyz，2026-12-24）

对齐 Zed #62115/#67920：`render/mermaid.rs` 旧实现 `max_h(600)` 把大图压扁，
改为自然尺寸 × 缩放显示。四个关键点：

- **SVG 缩放靠改写根属性，不是改 gpui**：gpui 的 SVG 光栅化恒在
  `ScaleFactor(SMOOTH=2)`（img.rs），位图固定在「属性尺寸 ×2」，img 元素
  拉大就模糊。`svg_rescaled` 把根 `width`/`height` 属性改写成
  natural×zoom（viewBox 不动，只动第一个 `<svg…>` 标签、属性名前必须
  带空格防撞 `markerWidth`），usvg 按新属性尺寸出图 → 任何缩放档都
  清晰。自然尺寸优先读 viewBox（C4/gitgraph/mindmap/pie 走
  `width="100%"` 分支时唯一可靠来源），退路 width/height 属性。
- **缩放态/滚动句柄存线程局部表**：`diagram_element` 是纯渲染函数没有
  实体，仿 hscroll 的 `H_SCROLLS` 建 `VIEWS`（键 = 源码哈希，Cell<f32>
  zoom + ScrollHandle + ScrollbarState），超过 256 整表清空。滚动容器
  `overflow_x_scroll + track_scroll + restrict_scroll_to_axis(true)`：
  不 restrict 的话 gpui 会把纵向增量映射到 x 轴（div.rs
  `paint_scroll_listener`），页面竖滚被图劫持；restrict 后纵向滚轮
  穿透给外层列表，横向才被图吃掉（Zed 同款）。
- **两级缓存**：mermaid 布局（SVG 串 + 自然尺寸）按（源码 + 主题色指纹）
  缓存，位图按（再叠 `zoom.to_bits()`）缓存——缩放不重跑布局；驱逐条目
  照旧投 `asset_evict`（zoom 每档都是新键，不摘的话旧位图整场常驻）。
- **主题配色**：`theme_for_diagram` 把 PF 主题色板映射进 mermaid
  Theme（背景/主节点/线/簇/时序槽位），git/pie 多色保持预设；主题色
  指纹进缓存键，换主题重渲。

## mermaid 后台渲染管线 + 彩色节点 + Preview/Code 切换（ks7w 五期，2026-12-24）

用户对比 Zed 截图后报三点：①Zed 有 Preview/Code 切换+复制钮我们没有；
②Zed 节点彩色（蓝/红/橙）我们是单色淡粉；③Zed 开大文件 1-2s，我们
5-6s。三条全修在 `render/mermaid.rs` 全量重写：

- **后台管线**：布局+usvg 解析+resvg 栅格化全在后台线程
  （`cx.spawn` → `background_executor`），产物直接构造 `gpui::RenderImage`
  （`RenderImage::new(vec![Frame::new(buffer)])` 零解码，
  `ImageSource::Render` 不进 loading_assets，img() 直绘）；UI 线程只剩
  缓存查表与占位框。resvg 产出 premultiplied RGBA，gpui 按 BGRA 消费
  （img.rs SVG 路径同款 swap 0↔2）。注意 resvg 0.45.1 的 `render` 收
  `&mut PixmapMut`（0.45.0 是值传）。旧位图缓存驱逐改 `cx.drop_image`
  （放 UI 线程 handle.update 里）——RenderImage 不进 loading_assets，
  asset_evict 管不到它。
- **彩色节点（哨兵色方案）**：mermaid-rs-renderer 0.3.1 把
  flowchart/state 节点 fill/stroke 统一 fallback 到
  theme.primary_color/primary_border_color——把它们设成哨兵品红
  （#FE01FE/#FE02FE），SVG 产出后 `colorize_svg` 扫 fill/stroke 属性值
  （属性名前必须带空白防撞 markerWidth），近哨兵（品红相 300°±10°、
  高饱和高明度，含渲染器 adjust_color 派生变体——state 子图头/体是
  哨兵派生的，不能只匹配精确哨兵）fill 按文档序轮换六色板、同标签内
  随后的 stroke 配同索引描边（跨标签重置）。源码 style/classDef 指定的
  真实颜色不含哨兵，原样保留。
- **Preview/Code 切换 + 复制钮**：块头 [预览｜源码] tab_chip + 复制源码
  钮（复制走 `cx.write_to_clipboard`，`block_mouse_except_scroll` 防冒泡）；
  Code tab body 复用 `render_code_block_doc`（无头代码视图含复制钮）；
  渲染失败（`failed` 标记）回退源码视图不再重试。
- **缩放换档重栅格化期间旧位图兑底**：位图缓存键 = 源码+主题色指纹+
  `zoom.to_bits()`+DPI 桶；未命中时 `MermaidView.last` 旧位图按新尺寸
  继续显示（Zed fallback 语义），后台重栅格化完成再换装。
- **陷阱**：(a) gpui 0.2 自定义 RenderOnce 元素转 AnyElement 必须
  `#[derive(gpui::IntoElement)]`（包成 `Component<Self>` 才实现 Element），
  手写 `impl RenderOnce` 调 `.into_any_element()` 报 E0599；
  (b) `FluentBuilder` 在 `gpui::prelude::FluentBuilder`（`gpui::util` 模块
  是私有的，只能走 prelude re-export）；(c) `AsyncApp` 没有
  `background_executor`——先在 App 侧 clone 好 executor 再进 async 块；
  (d) window 句柄从 render 闭包取：`window.window_handle()` →
  `AnyWindowHandle::update(cx, |_, window, cx|..)`。

## mermaid 换 merman：布局对齐 Zed + 图体双向滚动（ks7w 六期，2026-12-25）

用户用 D:/github/dsh-go-command-docs 的 architecture.md（flowchart TB，
5 个 subgraph）对比 Zed 截图：①预览没滚动条（源码视图有）；②「不是
颜色问题，是排列问题，我们的绘制乱七八糟」——子图互压、节点飘出
框外、子图标题消失。

- **根因 = mermaid-rs-renderer 0.3.1 的子图布局能力不行**。探针
  （`probe_arch_svg -- --ignored`）把它出的 SVG 用 Chrome headless 截图
  复现：布局本身稀烂，不是上色问题；且渲染 6.5s。换 Zed 同款
  **merman 0.8.0-alpha.5**（Zed crates/mermaid_render 钉同版）：同一张
  图布局 0.28s，natural 1866×1581，与 Zed 同结构（5 子图各归其位）。
- **merman 依赖钉法**（三个坑）：(a) 要 **rustc 1.95**（本机默认 1.90，
  仓库根 `rust-toolchain.toml` 钉 1.95.0 minimal——进仓库自动切，
  不动全局默认链；其他项目不受影响）；(b) 子 crate **
  merman-core / merman-render 必须同钉 `=0.8.0-alpha.5`**——cargo 把
  `^0.8.0-alpha.5` 解析到 0.8.0 正式版，报 E0432 unresolved imports
  （`ClassComplexity`/`VendoredFontMetricsTextMeasurer`）+ E0599
  `TextMeasurementPolicy::parity`；(c) `features = ["layout-cytoscape",
  "svg"]`，`default-features = false`。旧渲染库 mermaid-rs-renderer 依赖
  2026-12-25 已移除（换库后源码零引用、不进 exe，只是白编译；此前暂留是
  防他人分支引用——查过各本地分支，引用都只在已被重写的 mermaid.rs 里，
  合回 main 即消失；仍带旧引用的分支 rebase 后自行改用 merman）。
- **渲染配方**（`render_svg`，Zed render.rs 同款）：
  `HeadlessRenderer::new().with_site_config(config).with_vendored_text_measurer()`
  + `SvgPipeline::resvg_safe().with_postprocessor(
  CssOverridePostprocessor::strip_existing_important())` →
  `render_svg_with_pipeline_sync`。resvg-safe 把 foreignObject 换成原生
  text、剥不支持 CSS、清非法属性；strip_important 让我们的主题 CSS
  赢。然后 `render/mermaid_post.rs` + `mermaid_post/{strip_foreignobject,
  accent,inject_css}.rs` 四道后处理（Zed postprocess 忠实移植，按 Zed
  原始边界拆 4 文件，单文件 ≤1000 行红线）：strip_foreignobject →
  element_fixup → accent 上色 → inject_css。
- **accent 上色替代哨兵色**：merman 没有哨兵 fallback 行为，哨兵方案
  整套删除（SENT_FILL/NODE_FILLS/colorize_svg）。Zed 做法：按节点出现
  顺序给 `<g class="node">` 打 `pf-accent-N` 类，节点标签按位置归
  节点（`NodeTracker` 中心±半高），`<style>` 注入 N 套 fill/stroke；
  fill 是 accent 底色与背景 15% 混的淡色。
- **陷阱：bg_subtle 是 8 位 RRGGBBAA**（`0x241c140a` = 黑 4% 透明），
  当实色 RGB 传给 merman 会变成深棕 `#241c14` → 子图黑底 + 标题被吞。
  merman 的 cluster/tertiary/activation 背景一律用 `bg_panel`。
- **陷阱：`serde_json::json!` 默认递归上限 128**，`merman_config` 58 对
  键值超限——切两个 `json!` 再 merge（模块级 `#![recursion_limit]`
  无效，只能 crate 根设）。quick-xml 0.41 没有
  `Error::UnexpectedToken`，UTF-8 错误用 `Error::Encoding(e.into())`。
- **预览滚动条**：图体容器改 `.max_h(px(720)).overflow_scroll().
  track_scroll(..)`（原 `overflow_x_scroll + restrict_scroll_to_axis`
  只横不纵，图高出视口无纵向滚动条），超高图在图内双向滚动。
- **委派教训**：Zed postprocess 2000+ 行机械移植，模型直接 write 会混进
  垃圾 token（试了 3 次都废），改 subagent 带详细规则一次过；长 heredoc
  在本 shell 会被截断，大段追加用 edit/write 整文件。

## group/group_hover 必须两元素分离（自引用永不显影，2026-11-22）

`.group(x)` 与 `.group_hover(x, …)` 挂**同一个 div** 上永远不生效：paint 期
`compute_style_internal`（div.rs:1798，查 GroupHitboxes 栈）先于本元素自身
`GroupHitboxes::push`（div.rs:1846），自引用查不到 hitbox，refinement 永不
refine——症状是 hover 事件层全部正常（tip 弹、可点击命中、hover 底生效），
纯视觉显影（opacity 0→1）不动。修法照 settings agents 行（agents/view.rs:
103 行容器 group / :133 icons div group_hover）：group 挂**祖先容器**。
046 任务列表行尾动作钮踩过（buglist 2026-11-22 条目）。

## psp 渲染热路径：每帧 O(会话×pins) 归一化风暴（2026-11-28，展开功能面板全局卡顿根因）

**症状**：功能面板展开期间，不论会话页还是 markdown 编辑器，打字/滚动每帧
+26-40ms（debug；真机 release 亦有明显卡顿）；收起面板立刻丝滑（2ms/帧）。
隔离实测（真机数据克隆进隔离实例）：展开空闲 28-31ms vs 收起 1.9ms；psp
列表最大化仍 31ms、文件树最大化 2ms → 成本全部在 psp 会话列表。

**根因**：vendored gpui 0.2.2 每次 Chat notify 全窗重建，dock 渲染进每一帧
——而 `psp_rows`（flat 分支）每帧现算 `pin_rank` 排序键：`sort_by_key` ×
`session_pins.iter().position(same_path)` = **O(会话×pins) 次 same_path**
（81 会话×13 pins = 534 次/帧）。grouped 分支同病：`visible` 过滤 +
`pinned_rows` 各一遍。instrumented 帧细分：`frame.psp.rows` 27.6ms，其中
`frame.psp.pinrank` 38.8-40.7ms；元素构建（loop）仅 1.1ms。

**机制（为什么 same_path 在 app 里 62-80µs/次，独立基准只有 1.74µs）**：
pin_rank 是每帧**第一个**触碰会话/pin 数据页 + 伴随 4 次 String 分配的代码
——首触页故障全记在它头上（单次最大 997µs）；同帧后面的调用页已热
（session_row_view 的 same_path 只要 ~10µs）。同帧对照铁证：收起态整帧
2ms，展开态同帧里只有 pinrank 这一段 39ms。教训：**热路径里「纯 CPU 的
小函数」也会被页故障放大 40×，量级判断必须以进程内实测为准，静态算术
（×1.74µs）会漏判 20 倍**。

**修法（键缓存，唯一写路维护）**：归一化结果存键、热路径只做 memcmp——
① `workspace::path_key(path)` = 单路径归一化；② `ProjectGroup.session_keys`
与 sessions 平行（只在 `rebuild_projects` 写）；③ `psp.pin_keys` 与
session_pins 平行（只在 `session_pin_toggle` 与启动装载写）；④ 其余三个
session_pins/sessions 变异点（session_clean / pool::open 删除 / 项目删除）
删完各自重建键表。`session_pinned()` 语义不变（自归一化 1 次后查键）。
修后：pinrank 40ms→**0.33ms**（120×），展开空闲 30ms→**3.5ms**，md 打字
34.4→1.75ms，composer 打字 29.5→1.94ms。

**不变量**：新增任何「每帧对会话/pin 路径做判等」的代码，一律取
`session_keys`/`pin_keys` 比较，禁现场 same_path；两键表只在上述写点维护，
新增 session_pins/sessions 变异点必须同步重建键表（zip/retain 平行删改
会静默错位，重算是唯一安全姿势）。

**仪器**：`PI_FLASH_PERF=1` 下 stderr 常备 `frame.dock.psp / frame.dock.files
/ frame.psp.rows / frame.psp.loop / frame.psp.pinrank / frame.psp.badge` 六探针（mod.rs 渲染
装配 + psp_view/psp_rows/徽标取数打点），psp 热路径回归先看这六个数。

**插件徽标/fn_bar 负缓存无界增长（2026-11-29 真机「越用越卡、重启才好」主因，
行×插件×秒 膨胀）**：psp 每行每帧取插件徽标（psp_view `row_badges` →
`plugin_badge`）与 fn_bar chrome 都走 1s TTL 负缓存（`plugins.row_cache` /
`fn_bar_cache`），但落账只 push 不清——TTL 到期即 miss、miss 即再 push，旧
条目永留：Vec 以**行×插件×秒**无界增长，每帧行查找 O(总量) 线性扫。真机挂
数小时后十万条级（隔离 A/B 台架：3 台架插件 3.5 分钟 row_cache 84→357 条
单调爬升、psp.badge 1.46→2.01ms；外推真机 4h×多插件 = 每帧几十万次 String
比较 + 数百 MB），症状四件套：空闲也卡（光标闪烁整窗重建每帧付扫描）、关
功能面板即愈（行不渲染则 plugin_badge 不调）、会话列表最大化最狠（可见行
最多）、重启归零（Vec 随启动清空）；隔离复刻无插件故不复现（2026-11-28
pin_keys 修复与此独立）。修法 = `entry::{row_cache_retain, fn_bar_cache_retain}`：
miss 落账前同键换位 + 全表过期清扫，badge/fn_bar 三处落账统一过函数；回归
`pf_plugin::entry::tests::repeated_miss_stays_bounded`（1000 轮 miss 缓存恒
1 条）。**不变量：任何「渲染帧取插件数据 + TTL 负缓存」的落账必须换位
（retain 同键）不堆叠，禁只 push。** 遥测：`snapshot app` 的
`plugin_cache_len.{row,fn_bar}` 直读缓存条数（状态读，窗口最小化也可取）；
坏版随时间线性涨、修复版恒 ≈ 可见行×插件——真机「变卡」投诉先查这个数。

## 行尾右对齐列（勾选框）：行框 border_1 占内容盒 = 同列错位 1px（2026-12-06）

症状：文件树「只看变更」列表右侧勾选框**整列不在一条竖线上**——带
`border_1`（编辑态换色的透明占位）的行，勾选框比不挂 border 的行左移 1px；
真机 1.5x 缩放截图实测 703 vs 701（图像 px），肉眼即"这一列歪了"。

成因：gpui 走 **border-box**（`w_full()` + `border_1` → 内容盒左右各内缩
1px），行内最后一个 flex 子件（`pr(12)` 贴右缘的勾选框列）因此整体左移。
行高/行距是定值（CHANGES_ROW_H=28 居中 20px 盒，实测 step 恒 42/42），
**纵向对齐本来没问题，歪的只有横向**。

规则（本仓约定）：**行内边框一律不进布局**——需要边框的态（行内改名/校验）
用 `div().absolute().inset(px(0.)).border_1().border_color(...)` 作 overlay 子件
画，行本身零 border；同一列表的头行/目录行/文件行因此天然同 x，不再靠
"大家都挂一条透明 border"凑齐（那种写法以后谁少挂一处就又歪）。
验收口径：截图上量勾选框左缘（含头行）必须同 x。

## 定宽 svg 图标被 flex 行压缩：长标签溢出 → 收缩全落在图标上（2026-12-09，设置左导航 plug 中英文大小不一）

症状：设置左导航「扩展」行 plug，中文 18、英文肉眼明显变小——同一 exe、
同一设置、同一进程内 `lang.set` 切语言，1.5x 实测墨迹 17×25 vs 12×20。
仅用户面板字体 JetBrains Mono·Medium（导航字号 `ui_size(13)`=17，等宽
10.2px/字符）时出现；默认面板字体（Segoe UI，标签窄）不复现——此前
反复调 plug 尺寸常量（16/18/20）在默认字体的中文截图里永远看不出差别。

成因：行内容宽 124（160 − 侧栏 p8×2 − 行 px10×2），"Extensions" 标签
≈102px，18 + gap 9 + 102 = 129 溢出 5px；标签是单词不可换行（min-content
= 自身宽），taffy 把负余量全分给 svg——`gpui::svg().size(px)` 只是 style
size，flex-shrink 缺省 1，图标 18→13 再被按 contain 画小。"Appearance"
行（15+9+102=126）同理被压 2px，只是不明显。

规则：**定宽 svg 与文字同排时图标必 `.flex_shrink_0()`**——`ui::icon()`
返回 AnyElement 不可再 Styled，外包 `div().flex_shrink_0()`；内联 svg
（`provider_icon`）直接挂。同排图标档位不一（plug 18 / 其余 15）时槽固定为
最大档的**方形**（LG 18）、字形居中——槽宽若跟着字形走，标签列就随图标
大小偏移（设置左导航曾歪 3px）。标签宁可吃进行右 padding（现 5px，仍在导航
列内），不许压图标。验收口径：同一实例 `lang.set` 切中/英各 `shot` 一张，
导航列 9 个图标墨迹逐个同 w×h（脚本范式 `tmp/measure_nav2.py` 的行带扫描）。
## gpui::list 清数据必须连 ListState 一起清；条目闭包禁 0 高度占位（2026-12-09，切项目开「未提交变更」内存 4G）

症状：几个项目间来回切、每次点开「未提交变更」tab，私有内存 0.3G → 2.4G
→ 4.2G → …，关 tab 不回落，5 轮 10G `memory allocation of 5240782848 bytes
failed`。句柄/线程数全程不变，只切项目不开 diff 不漏。

成因（三处叠加，缺一不发）：
1. **数据清了、列表没清**：`refresh_diff` 换根把 `diff_rows` 换成空表，但
   `diff_list_state` 里仍是旧项目的 46 万条（story-factory 119 个未跟踪
   txt）；
2. **splice 的 old 段取错源**：`rebuild_diff_rows` 用 `diff_rows.len()` 当
   old——清空后恒为 0，`splice(0..0, n)` 变**前插**，旧条目永久残留，切一
   个项目多一截；
3. **越界占位 0 高度**：`render_row` 对 `rows.get(ix)` 为 None 返回裸 `div()`
   （高 0）。`elements/list.rs` `layout_items` 前向循环的终止条件是
   `visible_height >= available_height + overdraw`，而 `rendered_height` 靠
   每项 `size.height` 累加——**进入 0 高度区后累计值不再增长，循环迭代到
   底**，几十万个未测量残留项每项 `render_item + layout_as_root`，
   request_layout 与 prepaint 各一遍。overdraw（diff 页 1000px）只决定多早
   进区，不是根因：新项目行数填不满视口时 0 overdraw 也一样。

驻留机制：每个 `AnyElement` 都分配在 `window.rs` 的全局 `ELEMENT_ARENA`
（`arena.rs` chunk 1MiB 整块 `alloc`），`Arena::clear()` 每帧只 reset 偏移、
**chunk 永不释放**——arena 容量 = 单帧同时存活元素数的历史峰值。取证形态
（`VirtualQueryEx`）：~960 个 1MiB 块，块内 2168 字节周期的元素记录，条数
≈ 46.7 万 = 残留行数；再切一轮块数翻倍（残留项被 prepaint 的宽度失效重置
成 Unmeasured，又全渲染一遍）。

规则：
- **虚拟列表的数据与 ListState 只能有一个写点**：换数据 = 一次 splice/
  reset 同时覆盖两边；splice 的 old 段取 `state.item_count()`（列表侧计数），
  不取任何数据侧长度——对不上就是残留（039 现为 `flatten_rows`）；
- 整体清空用 `state.reset(0)`（顺带清 `logical_scroll_top`）或
  `splice(0..item_count(), 0)`，别只清数据；
- **条目渲染闭包的兜底占位必须占真实行高**（`div().h(px(diff_line_h()))`），
  0 高度占位在 overdraw > 0 的列表里等于关掉虚拟化；
- 验收口径：`pif-ui snapshot git` 的 `diff.list_items == diff.rows`（039
  case #13）+ 切项目循环私有内存不台阶增长（`tmp/memtest/cycle.sh` 范式）。

## mix_rgb 的 wa 是首参权重：「混入 4%」要传 0.96（2026-12-19，md 预览色阶三连翻车）

`appearance/theme.rs` 的 `mix_rgb(a, b, wa)`：`wa` 是**首参 a 的权重**（`a*wa + b*(1-wa)`），不是「混入 b 的比例」。语义读反的症状依次是：底色几乎隐形（0.92 误当「92% 面板色」）、色阶方向颠倒、亮色主题下直接出 96% 纯黑块（md 预览 code/quote 底色全黑不可读，pf-9e2b6150 → 修复见 bg_step）。派生类 helper（如 `bg_step(t, step)`）内部必须写 `1.0 - step`；任何新调色代码用 mix 前先读函数头警告注释。

## DirectWrite 无合成加粗：家族缺 Bold 时 700 静默退 Regular（vendored patch，2026-12-19）

gpui Windows 文本栈 `platform/windows/direct_write.rs` 的 `GetMatchingFonts` 只做家族内字重就近匹配，`CreateFontFace()` 不带仿真——请求 700 而字体家族只有 Regular/Medium（CJK 楷体/手写体普遍如此，如霞鹜文楷）时，粗体**静默失效**，标题细一圈。浏览器内核（Chromium/Obsidian/WebView）会自动合成加粗，观感差异明显。已打 vendored patch：`get_font_id_from_font_collection` 里请求 ≥600 且命中 face 更轻时改用 `CreateFontFaceWithSimulations(DWRITE_FONT_SIMULATIONS_BOLD)`。

**后续坑（用户实测标题仍不粗，二修）**：光换 `FontInfo.font_face` 不够——① `DrawGlyphRun` 拿布局输出的 glyphrun face（DWrite 按家族常规 face 排）去 `font_id_by_identifier` 查表，再按表里 FontId 栅格化；② 表键 `FontIdentifier{postscript,weight,style}` 对 Regular 与合成粗体完全相同，谁后建谁顶掉谁 → 粗体被 Regular 覆盖。修法：`FontIdentifier` 加 `simulations` 位（合成粗体单独缓存）；`Layout_line` 把每个 FontRun 的 utf16 区间→FontId 存进 `RendererContext.run_ranges`，`DrawGlyphRun` 用 `desc.textPosition` 找回原始 FontId，若该 FontInfo 带合成粗体位且底层字体一致（排除 fallback 字形）就直接用它栅格化。升级 gpui 时此两处 patch 需重放（对照 `docs/agents/engineering.md` 补丁方式）。

**三修（终态）：DWrite 仿真粗体仍太弱，改自绘 alpha 膨化**。实测 DWrite `CreateFontFaceWithSimulations(BOLD)` 对霞鹜文楷轻便版墨量只 +16%，且字距被撑胖（Obsidian/Chromium 同字号 +60% 墨量、字距不变）。最终方案：请求 ≥600 且 `GetMatchingFonts` 返回的 face 带 `DWRITE_FONT_SIMULATIONS_BOLD` 时，用 `find_regular_face` 取家族 Regular 基础 face 排版（`identifier.simulations` 置 BOLD 位区分 FontId/缓存，旧 `run_ranges` 映射把布局的 Regular glyph run 指回它），`FontInfo.synthetic_bold=true`；`raster_bounds` 扩边，`rasterize_monochrome` 栅格后在 A8 alpha 上跑 `dilate_alpha`（16 方向双线性采样取 max，半径按 Skia `SkTextFormatParams.h` 描边插值：em≤9px 取 em/24、≥36px 取 em/32、中间线性，×0.55）。实测 PF h2 墨量 7675 vs Chromium 7790（-1.5%），字距与 Regular 一致。不要退回 DWrite 仿真分支。

## 编辑器字节区间必须钳字符边界：ropey 切片炸点与入口消毒清单（2026-12-19，crash-1797691024）

vendored gpui-component `input/state.rs` 的 `push_history` 用 `text.slice(range)` 取旧文——ropey 2.0 beta **只收字符边界索引**，区间落进多字节字符（全角括号/汉字）中间即 `byte index is not on a char boundary` panic，不可 unwind 直接崩进程（用户 md 标题行 `## 深度结论（手工填写）` 退格删 `）` 两连崩，wysiwyg 未启用也崩）。不对称根因：编辑本体 `RopeExt::replace` 内部先 `clip_offset(start,Left)..clip_offset(end,Right)` 消毒（静默裁剪），而 push_history 拿**未消毒的原始区间**去 slice（炸）；且替换后的光标 `new_offset = range.start + len` 用原始 start——坏区间会把光标写脏，下次退格再炸（自我延续）。

**修法（vendor 钉版 patch，升级复核点已标注）**：`InputState::clip_range_to_boundaries`（start=Left floor / end=Right ceil，与 RopeExt::replace 同口径；空选区落字符中间展开为整字区间 floor..ceil）+ 全入口消毒：
- `replace_text_in_range` / `replace_and_mark_text_in_range`：入口先归位 selected_range，再消毒计算出的 range（utf16 往返 / IME marked 也可能带脏）——下游 autoclose 平移 / sync_chain / push_history / new_offset / highlighter（tree-sitter InputEdit）/ 完成触发全用消毒后区间；
- 公开选区入口 `set_selected_range` / `set_selected_range_reversed` / `set_cursor_offset`→`move_to` / `select_to`：一律钳边界；
- IME 组合串 caret 落点（3090 区段）同钳。

**教训**：①字节区间跨函数传递时，「消费方各自消毒」不如「生产入口统一消毒」——replace 与 push_history 拿同一区间的不同口径就是本次事故；②vendor 里凡是 `text.slice/chars_at` 接 `selected_range`/IME/utf16 来源的偏移，默认它是脏的；③测试放 app 侧 `tests/vendor_input_backspace.rs`（vendor 无测试基建，workspace 排除），公开 API `set_selected_range` 造脏光标 + `replace` 走真实管线。

## SVG 预览位图显示尺寸：`RenderImage.scale_factor` 是 pub(crate)，走显式逻辑尺寸（2026-12-30，027，beads pi-flash-zyl2）

Zed HEAD 的 svg_renderer 栅格化 2× 像素后写 `image.scale_factor = 2`（`img` 的 `render_size = size / scale_factor`，2× 位图按 1× 逻辑尺寸显示，HiDPI 仍清晰）。vendored gpui 0.2.2 的 `RenderImage.scale_factor` 是 **`pub(crate)`**，app 侧 `RenderImage::new` 出来的永远是 1.0——不设盒尺寸直接 `img()`，位图像素尺寸就是逻辑尺寸，DPI 1.5 的屏上 svg 会放大 1.5 倍显示。

**配方（mermaid / 027 SVG 预览同款，不加 vendor patch）**：按 `window.scale_factor()` 出像素，`img(image).w(px(nw)).h(px(nh))` 显式钉**自然逻辑尺寸**，GPU 缩回逻辑尺寸；大图钳进视口用图片查看器的 `max_w_full().max_h(relative(1.0))`——Taffy 两轴独立 `maybe_clamp`，盒被钳后不保纵横比，靠 `img` 绘制期默认 `ObjectFit::Contain` 在盒内保比居中留白（不能指望布局盒本身）。

**配套**：`ImageSource::Render` 不进 loading_assets / asset_evict，换图与关 tab 两处都要 `cx.drop_image(old, None)`（`FileTab.svg` 的释放挂在 `discard_file_tab` 唯一的 `file_cache.remove` 点）。usvg 选项用 `markdown::render::mermaid::usvg_options`（`load_system_fonts` 只跑一次，两处共享）；resvg 产出 premultiplied RGBA，须 swap 0↔2 成 BGRA（img.rs SVG 解码路径同款），首像素断言见 `editor::svg::tests`。
