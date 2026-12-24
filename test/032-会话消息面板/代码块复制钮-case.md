# 032-会话消息面板：代码块复制钮 + 底色对齐 Markdown Preview

> bead pi-flash-lamn（二期①）｜ 2026-12-24 ｜ 模块：032 会话消息面板 + vendor gpui-component `text/{style,node}.rs` + `editor/markdown/code_block.rs`

## 背景

用户需求（2026-12-24）：会话界面的 Markdown 渲染沿用 pi-web 的代码，现在要一点点
向 Editor Markdown Preview 靠齐。本轮两项：①代码块加复制按钮；②代码块背景色
对齐 Preview。

改前现状：会话代码块 = vendor gpui-component `CodeBlock`（光板：只有语法高亮 +
1px 边框），没有复制钮；底色是 pi-web 口径 `mix(t.bg, t.bg_panel, 0.92)`。Preview
文档代码块（`render_code_block_doc`）= Obsidian 阅读视图形制：右上角复制图标钮
（常显、hover 变色、点击只写剪贴板无反馈）+ 底色 `md_code_bg(t)`（浅色
`bg_hover` / 深色 `bg_panel`）。

## 修法

- **为什么不拆围栏自渲染**：会话侧把 ``` 围栏抽出来走自研渲染器，会丢掉
  TextView 的划选；列表项 / 引用块里的围栏也不是顶层围栏，拆不出来。所以必须
  改 vendor `CodeBlock::render`。
- **钩子而非写死**：`TextViewStyle.code_block_chrome`（vendor `text/style.rs`）
  = `Option<Arc<dyn Fn(CodeBlockChrome) -> AnyElement + Send + Sync>>`，入参
  `{ code, lang, key }`（code = 当前全文，key = 节点指针，逐块唯一）。vendor 只做
  一件事：把返回的元素作为代码块 relative 外壳的**最后一个**子元素
  （`text/node.rs`，约 15 行）。PF 的形制（tokens / 图标 / 主题色）全留 app 侧。
- **一份配方两处用**：复制钮抽成 `markdown::code_copy_button`，Preview 的
  `render_code_block_doc` 与会话的 `text_view_style` 都调它——以后改这里，
  两边同步变，这才是「对齐」的落点。
- **底色**：`text_view_style` 的 `code_block.bg` 从 `mix_rgb(t.bg, t.bg_panel, 0.92)`
  改为 `crate::appearance::theme::md_code_bg(t)`。边框 / 圆角 7 / 等宽字体本轮
  不动（用户未提）。
- **复制钮必须挡住划选起手**（`.block_mouse_except_scroll()`）：TextView 的起选
  监听注册在子树 paint **之后**，gpui 冒泡相位逆注册序派发 → 点复制钮时
  TextView **先于**钮收到 mouse-down，钮里的 `stop_propagation` 挡不住。只能
  靠遮挡：钮的 hitbox 是 `BlockMouseExceptScroll`，身后 TextView 的 hitbox 在
  钮面 `is_hovered()==false`，起选守卫拒绝；滚轮照旧放行给外层消息列表。
  同表格横向滚动条细条的配方。
- 复制内容去尾换行（mdast code 节点 value 带尾 `\n`），与 Preview 口径一致。

## 已知差异（本轮未处理）

- 会话代码体**自动折行**（Preview 是 nowrap + 横向滚动）。首行长到填满时，
  右上角约 22px 会被复制钮底色盖住——Preview 同款行为；Preview 因 nowrap 首行
  多数不满所以不明显。
- 语言标签、行号、字体槽位（会话 = `MONO_FAMILY`，Preview = editor 字体槽）
  仍是两套，属 lamn 后续项。

## 自动化回归

### `cargo test -p app --bin pi-flash code_copy_tests`

`session/messages/textview.rs` 的 `mod code_copy_tests`，走**真实链路**
（`AgentMarkdown` → `text_view_style` → vendor `CodeBlock::render` →
`markdown::code_copy_button`），gpui 测试窗口里对真实 TextView 模拟鼠标：

| 用例 | 钉死的语义 |
|---|---|
| `copy_button_top_right_and_shields_textview` | 钮几何：右缘 = 块右缘 − SP4、顶 = 块顶 + SP3、边长 = SM + 2·SP2，行为 `BlockMouseExceptScroll`；钮面处排在其后（身上）的 hitbox（代码体 Inline / TextView 自身）都不在 hover 链 |
| `click_copies_code_without_starting_selection` | 点钮并顺势拖到代码体：剪贴板 = 代码全文（去尾换行）；`take_last_selected_text` 为 None（没起选） |
| `code_body_still_selectable` | 第二行（钮下方）照常可划选，选到的是该行代码的子串——钮没误挡正文 |

## 人工验收（待用户授权 / 用户自验）

1. 会话里任意含代码块的 agent 消息：代码块右上角有复制图标钮，底色与打开
   同一文件的 Markdown Preview 里的代码块底色一致（浅色 / 深色主题各看一眼）。
2. 鼠标悬停复制钮：图标由 muted 变正文色（与 Preview 一致）。
3. 点复制钮 → 粘贴到别处 = 该代码块全文（不带末尾空行）。
4. 点复制钮**不出现**划选高亮；在复制钮上滚轮，消息列表照常滚动。
5. 代码块正文仍可划选、Ctrl+C 复制。
6. 流式输出中的代码块：复制钮随块出现，复制到的是当前已输出的全文。
