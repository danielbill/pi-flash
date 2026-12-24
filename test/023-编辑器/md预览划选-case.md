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

## 三、验收清单

1. 预览中跨段落拖选（向上、向下都行），Ctrl+C 得到按文档序拼接的文本。
2. 列表 4 项：选中最后一项后往上拖，能一路选到第一项；复制为四行。
3. 表格：跨格拖选可选；复制同行单元格以空格连接、行与行换行。
4. 划选后右键 → 弹出「复制」菜单，点击写入剪贴板；点选区外清选。
5. 无选区时右键不弹空菜单。
6. 代码块 / mermaid / 富段保持现状（代码块有复制钮）。

## 四、自动化回归

- `cargo test -p app --bin pi-flash selection_scope_tests`（3 例）：
  - `scope_selection_spans_blocks_both_directions`：两个 scoped TextView
    上下跨块双向拖选 + 右键不破选区 + 点选区外清选；
  - `doc_list_items_select_across_items_upward`：doc 预览列表末项往上拖选全四项；
  - `doc_table_cells_selectable_and_copy_row_major`：真实 doc 表格四格拖选，
    复制 == `h1 h2\nc1 c2` / 反向 / 单格 `c1`。
- `cargo test -p app --bin pi-flash editor::markdown::`（一期 133 + 二期）；
- `bash scripts/check_arch.sh --static`。
