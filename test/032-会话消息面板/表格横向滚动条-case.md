# 032-会话消息面板：Markdown 表格横向滚动条

> bead pi-flash-ml0d ｜ 2026-12-21 ｜ 模块：032 会话消息面板 + vendor gpui-component `text/node.rs` + 自研 `editor/markdown/`

## 背景（真机现象）

用户报障（2026-12-21）：子代理完成文案里的表格，中间 URL 列（超长不可断
token）过宽，右侧「状态/可信度」列被挤出消息框裁掉；「照理来讲可以有横向
滑动轴，为什么没渲染出来」。

读码定性：表格的外框只有 `overflow_x_scroll()` + `restrict_scroll_to_axis(true)`。
gpui 核心不画滚动条——`overflow_x_scroll` 只做两件事：裁掉出框内容 +
监听横向滚轮。滚动条是独立元素，要挂它必须先 `.track_scroll(&句柄)` 把
句柄交出来，而表格没交，滚动位存在 gpui 私有的元素状态里，外面够不着。

更深一层：此前横滚**根本不能滚**。gpui 的滚动范围只看滚动容器的**直接
子元素布局盒**（`div.rs` prepaint `content_size` = 子元素 bounds 并集），
表格行 `w_full` 只占表框宽，格子撑出行盒的部分只是被裁掉，`scroll_max`
恒为 0。两个渲染器同病：聊天 TextView（vendor `render_table`）与自研
`blocks.rs::render_table`（用户气泡、计划模式弹窗、文件预览）。

## 修法（表格与代码块同配方）

- **句柄对** `ScrollHandle` + `ScrollbarState`：
  - TextView 侧经 `window.use_keyed_state(("table-scroll", 节点指针), ..)`
    存进 gpui 元素状态——表滚出视口不再渲染即回收，不泄漏。
  - 自研侧新建 `editor/markdown/hscroll.rs`：TLS 表按内容哈希键控（表格
    哈希文本/样式/链接，代码块原 `CodeScroll` 并入），>256 整表清空。
- **行抬到 Σ列地板**（行 `.min_w(px(Σ 地板))`）：行宽 = max(表框宽, Σ地板)，
  表框才量得出可滚宽度；行内格子按 flex_shrink 让位到恰好填满行宽，末列
  不再被顶出行盒。
- **表框** `.track_scroll(&handle)`；外套 `relative` 壳挂 absolute 细条
  （**与表框同宽**、bottom 2、h 8、套表框圆角）放 `Scrollbar::horizontal`。
  Scrollbar 自带 Absolute+100% 布局直接挂容器测不出 thumb，必须套显式细条。
  不溢出零痕迹。细条不能照抄代码块的左右内缩 3：Scrollbar 判溢出拿**细条宽**
  比内容宽，表格没有内边距，一内缩放得下的表就被判成溢出、画出满宽 thumb
  （首轮真机截图才看出来的）。
- **overlay 细条而非预留槽**：预留槽要 layout 后才知道溢不溢出，必带
  「首帧矮一截再跳」；细条落在末行下内边距 + 行盒半行距里，不盖字。
- **细条只在真溢出时 `.block_mouse_except_scroll()`**（溢出与否读上一帧
  layout 写进句柄的 `max_offset`）：TextView 起选是裸监听且注册在子树 paint
  之后，拖 thumb 会连带起文字选区；挡住身后 hitbox 的 `is_hovered`（起选
  守卫拒绝），滚轮照旧放行给表框/外层列表。放得下的表末行贴底处照常可划选。
- PF 主题 `ScrollbarShow::Always` → 溢出即常显。

## 自动化回归

### vendor 侧（`cargo test -p app --test vendor_table_scrollbar`）

vendor 测试目标因 workspace 排除跑不了，用例放 app 侧、在 gpui 测试窗口里
对**真实 TextView** 模拟鼠标按下/拖动/松开。注意 gpui 测试窗口的鼠标坐标恒为
原点（`TestWindow::mouse_position` 不跟踪模拟事件），事件派发时的 `is_hovered`
按原点算，模拟 mouse-down 走不到「细条挡住起选」那条分支（真机才会）——遮挡
关系改用 hit-test 链断言（`chain_at`）：

| 用例 | 钉死的语义 |
|---|---|
| `thumb_drag_scrolls_table_without_starting_selection` | **回归本体**：thumb 坐标处有 `BlockMouseExceptScroll` 细条 hitbox 且在 hover 链里，排在它前面（身后）盖住该点的 hitbox 全部不在 hover 链（起选守卫会拒绝）；拖 thumb 后在同一屏幕位置划选，选到的文字不同（表真横滚了） |
| `fitting_table_strip_does_not_block_selection` | 不溢出的表：同一坐标没有挡鼠标的 hitbox，文本区照常 hovered（末行贴底处可划选）；拖细条前后同位置划选结果全等（没滚） |

### 自研侧（`cargo test -p app --bin pi-flash table_scroll`）

`editor/markdown/blocks.rs` 的 `mod table_scroll_tests`：

| 用例 | 钉死的语义 |
|---|---|
| `wide_table_wheel_and_thumb_share_the_handle` | 宽表 `max_offset > 0`（行抬到 Σ地板，表框量得出可滚宽度）；滚轮横滚后 offset 变负且被钳在范围内；滚到底回 0；拖 thumb 后 offset 变负——滚轮与滑块共用同一句柄 |
| `narrow_table_has_no_live_scrollbar` | 窄表 `max_offset == 0`，拖细条 offset 仍 0 |

### 真机验收（pif-ui 隔离实例）

`bash test/032-会话消息面板/表格横向滚动条-run.sh`（夹具 = 宽表 + 窄表）：
轮询到细条出现再截图；`ui.hit_probe` 断言宽表表框与细条 hitbox
（BlockMouseExceptScroll）存在、窄表没有细条；`input.mouse` 按下 thumb 向右
拖 600px（到底）后截图人工看：表内容左移、末列露出、窄表底部无轨道。用户自己的开发实例占着 `target/debug/pi-flash.exe`
时先编到别的目录（脚本头注释有命令）。普通滚轮仍滚消息列表（代码路径
未动：`restrict_scroll_to_axis(true)` 让竖向滚轮穿透给外层列表）。
