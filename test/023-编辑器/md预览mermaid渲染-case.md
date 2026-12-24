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
- **主题映射** `theme_for_diagram`：bg=bg、主节点=bg 混 8% accent、
  节点边框=border 混 45% accent、线=mix(border,text 22%)、次/三级=
  bg_panel/bg_hover、簇=bg_subtle、时序 actor/note/activation 对应槽位、
  字体=当前 md 字体槽位；git/pie 多色保持预设。

## 三、验收清单

1. 大图（如 40+ 节点 flowchart）：按自然尺寸显示、文字清晰不缩瘪；
   宽出容器出横向滚动条，可拖拽/滚轮横移。
2. 图区域内纵向滚轮滚动页面（不被图劫持）；Ctrl+滚轮放大/缩小，
   右上角显示百分比，点击复位回 100%。
3. 缩到适配容器宽为下限（整宽可见，不再缩小）；上限 200%；
   回到 100% ±0.05 吸附。
4. 浅色/深色主题切换：图背景、节点色、连线色随主题变化；
   主题切换后重新渲染（缓存键含主题色指纹）。
5. 流式期间仍只显源码；渲染失败仍回退源码块。
6. 会话消息里的 mermaid（textview AgentMarkdown 路径）同享新行为。

## 四、自动化回归

`cargo test -p app --bin pi-flash editor::markdown::render::mermaid`：

- `flowchart_renders_svg` / `cache_hits_same_pointer` /
  `dark_theme_renders` / `invalid_syntax_returns_none`（旧行为锁）
- `natural_size_prefers_viewbox` / `natural_size_falls_back_to_width_height`
- `rescale_zoom_one_is_identity` / `rescale_rewrites_root_width_height_only`
  （viewBox / markerWidth / body 不被误改）
- `view_zoom_state_roundtrip` / `fit_zoom_clamps`
- `split_mermaid_segments` 全家族（定稿拆段不受影响）
