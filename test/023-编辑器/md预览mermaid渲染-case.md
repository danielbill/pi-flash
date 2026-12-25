# 023-编辑器：Editor Markdown Preview mermaid 大图滚动 / 缩放 / 主题配色（ks7w 四期）

> bead pi-flash-mfyz ｜ 模块：023 编辑器（render/mermaid.rs）｜ 口径对齐 Zed
> PR #62115「Mermaid zoom」+ #67920「Render all Mermaid diagram families
> with the editor theme」

## 一、背景与 Zed 调研结论

用户报障：超大的 Mermaid 图渲染出来很小（旧实现 `max_w_full().max_h(600px)`
压扁 + `justify_center` 缩排），不像 Zed 的渲染：自然尺寸 + 滚动条辅助查看，
且带主题配色。

Zed 的实现（`crates/markdown/src/mermaid.rs`，渲染器自研 `merman`）：

- **自然尺寸显示**：diagram body = `overflow_x_scroll` 容器 + img 按
  natural×zoom 显示，无高度上限；`restrict_scroll_to_axis = true` 让纵向
  滚轮穿透给外层列表（横向才被图吃掉）；横向滚动条常显（真溢出才画 thumb）。
- **缩放**：Ctrl/Cmd+滚轮，0.1/档（离散滚轮一 notch 一档、触控板
  20px 一档），下限 = 容器宽适配（≤1.0），上限 2.0，距 1.0 ±0.05 吸附；
  缩放态按源码偏移存实体，跨帧保留；300ms 防抖后按显示尺寸重栅格化
  （raster = 显示尺寸，清晰）；右上角浮层「Zoom NNN% + 复位钮」。
- **主题**：`build_mermaid_theme` 把编辑器 ThemeColors 映射进 mermaid 主题
  （背景/主色/线/簇/时序/git 分支色/强调色）。

## 二、PF 实现（render/mermaid.rs 重写渲染段）

- **渲染器不变**：`mermaid-rs-renderer 0.3.1`（merman 未引入，升级另议）。
- **两级缓存**：`SVG_CACHE`（mermaid 布局产物 SVG 串 + 自然尺寸，键 =
  源码 + 主题色指纹；缩放不重跑布局）+ `RASTER_CACHE`（键再叠
  `zoom.to_bits()`；驱逐条目照旧投 `asset_evict`）。
- **缩放栅格化**：SVG 根 `width`/`height` 属性改写成 natural×zoom（viewBox
  不动），usvg 按属性尺寸出图、gpui 2× SMOOTH 光栅化 → 任何缩放档清晰。
  自然尺寸优先读 viewBox（`width="100%"` 分支可靠来源），退路 width/height
  属性（容 px 后缀），兜底 800×600。
- **滚动**：`Stateful div`（id=源码哈希）`overflow_x_scroll` +
  `track_scroll` + `restrict_scroll_to_axis(true)`；横向滚动条复用
  hscroll 配方（`h_scrollbar_guarded`，真溢出才挡鼠标）。
- **缩放**：`on_zoom_wheel`（Ctrl/Cmd 才介入，普通滚轮零拦截）；
  缩放态存线程局部 `VIEWS`（键 = 源码哈希，同 HScroll 模式）；缩放后右上
  角 `zoom_chip`（rotate-ccw 图标 + 「NN%」，点击复位 1.0，
  `block_mouse_except_scroll` 不破坏划选/退出预览）。
- **主题映射** `theme_for_diagram`：bg=bg、节点哨兵色→色板（见五期）、
  线=mix(border,text 22%)、次/三级=bg_panel/bg_hover、簇=bg_subtle、
  时序 actor/note/activation 对应槽位、字体=当前 md 字体槽位；git/pie
  多色保持预设。

## 二点五、五期：后台渲染 + 彩色节点 + Preview/Code 切换

对比 Zed 截图后用户报三点，全修在 mermaid.rs 全量重写：

1. **大文件开图 5-6s → 后台化**：布局+usvg 解析+resvg 栅格化全搬后台
   线程（`cx.spawn` → `background_executor`），产物直接构造
   `gpui::RenderImage`（零解码，`ImageSource::Render` 不进 loading_assets）；
   UI 线程只剩缓存查表与占位框。resvg 0.45.1 `render` 收 `&mut PixmapMut`
   （0.45.0 是值传）。旧位图驱逐改 `cx.drop_image`（RenderImage 不进
   loading_assets，asset_evict 管不到）。
2. **节点彩色（哨兵色方案）**：mermaid-rs-renderer 0.3.1 把 flowchart/
   state 节点 fill/stroke 统一 fallback 到 theme.primary_color/
   primary_border_color——设成哨兵品红（#FE01FE/#FE02FE），SVG 产出后
   `colorize_svg` 扫 fill/stroke 属性值，近哨兵（品红相 300°±10°、含
   adjust_color 派生变体——state 子图头/体是哨兵派生的）fill 按文档序
   轮换六色板、同标签内随后 stroke 配同索引描边（跨标签重置）；源码
   style/classDef 真实颜色原样保留。
3. **Preview/Code 切换 + 复制钮**（对齐 Zed）：块头 [预览｜源码]
   tab_chip + 复制源码钮；Code tab body 复用 render_code_block_doc；
   渲染失败回退源码视图不再重试。
4. **缩放换档重栅格化期间旧位图兑底**：缓存键 = 源码+主题色指纹+
   zoom.to_bits()+DPI 桶；未命中时 MermaidView.last 旧位图按新尺寸继续
   显示（Zed fallback），后台完成再换装。

## 二点七五、六期：换 merman（布局对齐 Zed）+ 图体双向滚动

用户用真实大图（architecture.md，flowchart TB 5 subgraph）对比 Zed：
①预览没滚动条；②「不是颜色问题，是排列问题」——子图互压、节点飘出
框外、标题消失。

1. **根因 = mermaid-rs-renderer 子图布局能力不行**。探针把它出的
   SVG 用 Chrome headless 截图确认布局本身稀烂（且渲染 6.5s）。换 Zed
   同款 merman 0.8.0-alpha.5：同图 0.28s，与 Zed 同结构。
2. **merman 钉法**：要 rustc 1.95（`rustup toolchain install 1.95.0
   --profile minimal`，用 `cargo +1.95.0`）；子 crate merman-core/
   merman-render 必须同钉 `=0.8.0-alpha.5`（否则 cargo 解析到 0.8.0
   正式版，API 不匹配）。
3. **渲染配方**（Zed render.rs 同款）：HeadlessRenderer + resvg_safe
   管线 + strip_existing_important → PF 后处理四道（strip_foreignobject
   → element_fixup → accent 上色 → inject_css，`mermaid_post/`，Zed
   postprocess 忠实移植拆 4 文件）。
4. **accent 上色替代哨兵色**：按节点出现顺序打 `pf-accent-N` 类 + 注入
   CSS；哨兵方案整套删除。
5. **陷阱**：bg_subtle 是 8 位 RRGGBBAA，当实色传给 merman 会变深棕 →
   子图黑底；cluster/tertiary/activation 背景一律用 bg_panel。
   `json!` 58 对键值超递归上限 128，切两个 merge。
6. **预览滚动条**：图体 `.max_h(720).overflow_scroll()` 双向滚动（原
   `overflow_x_scroll + restrict_scroll_to_axis` 只横不纵）。

## 三、验收清单

0. **（六期）**多 subgraph 大图（如 architecture.md）：子图各归其位、
   节点全在框内、子图标题可见、子图淡底——与 Zed 同结构；首开 ≤1s。
   图高 > 720px 时图内出纵向滚动条（横向滚动条照旧）。
1. 大图（如 40+ 节点 flowchart）：按自然尺寸显示、文字清晰不缩瘪；
   宽出容器出横向滚动条，可拖拽/滚轮横移。
2. 图区域内纵向滚轮滚动页面（不被图劫持）；Ctrl+滚轮放大/缩小，
   右上角显示百分比，点击复位回 100%。
3. 缩到适配容器宽为下限（整宽可见，不再缩小）；上限 200%；
   回到 100% ±0.05 吸附。
4. 浅色/深色主题切换：图背景、连线/簇/时序槽位随主题变化；节点彩色
   （六色板轮换，明暗同板）；主题切换后重新渲染（缓存键含主题色指纹）。
5. 流式期间仍只显源码；渲染失败仍回退源码视图。
6. 会话消息里的 mermaid（textview AgentMarkdown 路径）同享新行为。
7. 首开大图：占位框「正在渲染…」→ 后台完成即现；期间 UI 不卡
   （打字/滚动可交互）；缩放换档期间旧位图兑底不闪空白。
8. 块头 [预览｜源码] 可切换；源码态有复制钮；图态右上复制钮复制源码。

## 四、自动化回归

`cargo +1.95.0 test -p app --bin pi-flash editor::markdown::render::mermaid`
（merman 要 rustc 1.95）：

- `pipeline_renders_small_flowchart` / `render_svg_applies_accents_and_theme`
  （pf-accent-N 类 + CSS 注入 + 无 foreignObject，端到端）/ 
  `render_svg_invalid_syntax_is_none`；`probe_arch_svg`（#[ignore] 探针，
  真实大图出 SVG 落 tmp/，Chrome 看布局）
- ~~`pipeline_colorizes_nodes` / `colorize_*` 三例~~（六期哨兵方案已删）
- `natural_size_prefers_viewbox` / `natural_size_falls_back_to_width_height`
- `rescale_zoom_one_is_identity` / `rescale_rewrites_root_width_height_only`
  （viewBox / markerWidth / body 不被误改）
- `view_zoom_state_roundtrip` / `fit_zoom_clamps`
- `split_mermaid_segments` 全家族（定稿拆段不受影响）
