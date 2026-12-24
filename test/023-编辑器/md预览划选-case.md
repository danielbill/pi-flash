# 023-编辑器：Editor Markdown Preview 划选 / 复制（ks7w 一、二期）

> bead pi-flash-ks7w（一期）+ pi-flash-m70v（二期）｜ 模块：023 编辑器 + vendor gpui-component `text/`

## 一、一期：预览纯文本块换 vendor TextView

用户报障：Editor 的 Markdown Preview 渲染后不可划选/拷贝，会话渲染可以。

- doc 预览的纯文本块（段落/标题/列表文本/引用内递归）换 vendor
  `TextView::markdown().selectable()`，复用会话划选链路（选区几何、
  chat 根 Ctrl+C 兜底、链接 handler）。
- `runs_to_md` 把样式 run 序列化回 md（强调定界符、code span 定界、
  尖括号 URL、ASCII 标点转义、`\n` 硬换行），vendor 加
  `mark_highlight` / `heading_margin_bottom` 两钩子对齐自研映射。
- 公式 / mermaid / 代码块 / 表格保留自研（代码块本就有复制钮）。

## 二、二期：选区作用域跨块 / 表格可选 + 右键复制

用户报障：列表选中末项再往上拖选不到上一项；预览表格单元格选不了；
选中后右键没菜单复制。

- **vendor `selection_scope`**：同 scope 的 selectable TextView 共享一条
  窗口坐标线性选区（`GlobalState.scope_members` + `scope_selection`）。
  左键按下命中的成员成为 driver，全体成员同步 anchor/head；只有 driver
  注册 move/up；点所有成员之外清全 scope 选区。选区几何零改动——每个
  成员仍走 `selection.rs` 的 `line_rule`/`char_selected`，跨块 From/To/Whole
  自然成立。
- **复制合并**：`take_last_selected_text` 先走 `scope_selected_text`，成员
  按 `bounds.origin (y,x)` 排序合并：同行（<1px）空格连接（表格单元格），
  否则换行；无 scope 选区回落单视图 owner。
- **app 接线**：`DOC_SELECTION_SCOPE = "md-doc-preview"`，所有
  `DocSelectableText` + 表格单元格（`table_cell`）挂同一 scope；
  `md_sel_next` id 改 `块序号 * 1024 + 块内计数`（表格一块多格不再撞下一块 id）。
- **右键复制**：`render_preview_body` 容器 `on_mouse_down(Right)`，仅在
  有选区时置 `dlg.msg_menu`，复用消息区 `msg_menu_layer` 单项「复制」。
  TextView scope mouse-down 只看左键，右键不破坏既有选区。
- 非目标（已知边界）：富段（含行内 code/公式的自研 flex_wrap 段落）、
  代码块、mermaid 仍非 TextView 不可选；拖拽无自动滚动。

## 三、三期：表格公式列 + 行内富段可选

用户报障：① 表格内直接点选不了，从表外向上拖又选不中最后一列（备注）；
② 表格上方那段（含粗体 + 行内 code）整段不可选，向上拖到 Title 了也选不上。

- **根因**：① 备注列 `$0/$0` 被解析成行内公式（Style::Math），
  `DocSelectableText::table_cell` 遇公式返回 None 回退自研 `sized_text`（不可选）；
  ② 含行内 code 的段落走自研 `flex_wrap` 富段分支，整段没有任何 TextView。
- **修法**：
  - 表格单元格不再拒公式：runs_to_md 把 Math/DisplayMath 按普通文本序列化
    （`$0/$0` 显示/拷贝为 `0/0`），备注列回到同 scope TextView；
  - 富段文本碎片换 `DocSelectableText::rich_chunk`（`max_w_full` 不独占行、
    `join_space=false`）；行内 code 盒换 `DocSelectableText::inline_code`
    （外观沿用自研圆角/描边/padding/mono + 路径可点，文本层换 `TextView::plain`），
    与周围碎片同挂 `md-doc-preview` scope；公式仍保留自研图片渲染；
  - 碎片独立解析 markdown 时行首/行尾空格会被 CommonMark 剥掉（导致复制
    少空格）：`encode_edge_spaces` 把每行首尾空格编成 `&#32;`，vendor
    markdown crate 解码回普通空格；
  - vendor `TextViewState.selection_join_space` + `TextView::selection_join_space(bool)`：
    同视觉行成员合并时，表格格 true（补空格）、富段碎片 false（直接拼接）；
    `scope_selected_text` 改为按纵向重叠分行（兼容表格顶对齐、富段底对齐），
    行内按 x 排序，行间换行。

## 四、验收清单

1. 预览中跨段落拖选（向上、向下都行），Ctrl+C 得到按文档序拼接的文本。
2. 列表 4 项：选中最后一项后往上拖，能一路选到第一项；复制为四行。
3. 表格：跨格拖选可选；复制同行单元格以空格连接、行与行换行。
4. 划选后右键 → 弹出「复制」菜单，点击写入剪贴板；点选区外清选。
5. 无选区时右键不弹空菜单。
6. 表格备注列含 `$0/$0` 可选可拷（拷贝文本为 `0/0`）；直接在表格内按下拖选可选。
7. 表格上方含粗体 + 行内 code 的段落可选；从表格下方一路往上拖到标题，
   富段复制文本无丢词、无多余空格，行内 code 两侧空格保留。
8. 代码块 / mermaid 仍保留自研（代码块有复制钮）。

## 五、自动化回归

- `cargo test -p app --bin pi-flash selection_scope_tests`（4 例）：
  - `scope_selection_spans_blocks_both_directions`：两个 scoped TextView
    上下跨块双向拖选 + 右键不破选区 + 点选区外清选；
  - `doc_list_items_select_across_items_upward`：doc 预览列表末项往上拖选全四项；
  - `doc_table_cells_selectable_and_copy_row_major`：真实 doc 表格四格拖选，
    复制 == `h1 h2\nc1 c2` / 反向 / 单格 `c1`；
  - `doc_rich_paragraph_and_math_cell_selectable_across_table`：三期报障回归，
    表格含 `$0/$0` 备注列直接起选并拷到 `0/0`；从表下段落向上拖到标题，
    富段碎片与 code 盒无缝拼接、跨表选区完整。
- `cargo test -p app --bin pi-flash editor::markdown::`；
- `bash scripts/check_arch.sh --static`。
