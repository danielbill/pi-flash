# 023 编辑器状态栏浮层 editor_statusbar（Obsidian 同款，bead pi-flash-abkl）

## 需求（m00001 原文）

1、高 40px，长 500px；2、位置一侧靠边，始终与控制面板相对（后者在左
编辑器状态栏就靠右）；3、内容：x 行 y 字 z 字符——y 按小说文稿字数
统计算法。

二改（m00301）：圆角 20px 只在远离窗缘的外上角一个，贴窗缘的三个角
全方（对齐 Obsidian 截图）。

三改（m00331）：① 数字千分号（111 行 3,034 个字 5,574 个字符）；
② 三件两空格相连，字/字符加量词「个」（中文时，键内自带）；
③ 宽随内容伸缩（去 500 定宽），两侧 padding 20px；④ 字体族与字号
全随面板字体槽位（panel_font，不套 ui_size）。四改（m00390）：唯一圆弧角缩小到 15px。

二期（2026-12-08）：选中态实时统计——拖选/键盘选中时状态栏切到选中
区间两件（y 个字 z 个字符，同口径同键；行数在选中态有歧义——选区
不含尾换行时跨行也只算 1 行，用户定夺去掉只留后两组），无选区回
全文三件，宽随内容自动缩短。实现：
vendor 补 `InputState::selected_range()` pub getter（升级复核点），
app 侧 observe(ed) 驱动（InputEvent 无选区事件）；offset 未变 O(1)
跳过（sel_cache），选中区间扫描 O(选中长度)（stats::compute_range，
ropey slice chars 零物化，量级 ~1ms/百万字符）；统计变化才 Chat 级
notify。文本变更（Change）清 sel_stats/sel_cache。

## 实现

- `editor/stats.rs`：FileTextStats{lines,words,chars} + compute 整文一遍扫
  （ropey chars 零物化）。行数与 gutter 同源（`\n` 计数 + 1，空文本 1 行）；
  「字」= CJK 逐字计 + ASCII 字母/数字连续串计 1，标点/空白不计；「字符」=
  非 \n\r 全 Unicode 字符。
- `editor/statusbar.rs`：absolute 浮层挂 file_view body 的 relative 包裹层，
  贴底 + 与控制面板相对一侧（`chat.layout.panel_right` 单一真源），宽随
  内容（两侧 padding 20）、圆角 15 只在远离窗缘的外上角一个、贴窗缘
  三角全方（tokens::editor_statusbar H 40 / R 20 / PAD 20，规范 §10.8）；
  字体族与字号全随面板字体槽位。
- 统计流：建编辑器帧算初值 → InputEvent::Change 订阅整扫重算 → stats 变化
  才 cx.notify()（与 dirty 翻转同通道）。binary tab（图片/灰屏）不挂浮层。
- 五改（2026-12-24）：md 渲染预览态（eye 切出的只读视图）不挂状态栏——
  预览无编辑缓冲语义，行/字/字符统计对它无意义；判定在 view.rs（kind
  supports_view_mode && !md_source），源码态/普通文本/代码照旧。

## 单元测试（cargo test -p app editor::stats editor::view）

| 用例 | 断言 |
|---|---|
| empty_is_one_line | 空文本 1 行 0 字 0 字符 |
| trailing_newline_counts | "abc\n" → 2 行 1 字 3 字符（尾空行编行号） |
| novel_word_counting | "雪落在长津湖，temperature 42度。" → 1 行 9 字 23 字符 |
| cjk_ascii_adjacent | "雪temperature雪"→3 字；"42度"→2 字；"temperature42"→1 字（粘连串=1） |
| newline_breaks_words | "abc\ndef\n" → 3 行 2 字 6 字符 |
| crlf_is_one_break | "a\r\nb" → 2 行 2 字符；孤立 \r 不折行 |

## 人工验收（pif-ui 或手测）

1. 打开大 md/txt：右下出现高 40 浮卡（宽随内容），贴底贴右缘，唯一圆弧角在外上角 15px；
2. 「控制面板在左」时状态栏靠右；面板换到右侧（设置切边）后状态栏贴左缘，
   左下角方——始终与面板相对；
3. 编辑正文：三件数字逐键刷新；行数与左侧 gutter 总行数一致（含尾空行）；
4. 字数口径：粘贴「雪落在长津湖，temperature 42度。」→ 9 字 23 字符；
5. 图片 tab / 无法打开灰屏：无状态栏；md eye 切预览态：状态栏仍在；
6. 切语言 zh-TW/en：{n} 行/字/字符 ↔ {n} 行/{n} 字/{n} 字元 ↔ lines/words/
   characters。
