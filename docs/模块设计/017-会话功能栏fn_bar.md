fn_bar 位于会话标签下方
高度 38px ，使用面板字体

由【项目】名 + 4个功能按钮构成 ， 字体大小 = 面板字体大小 -1 

会话目录 | 打开终端 | 子代理 | 后台任务 

## 子代理 和 后台任务
在 095 事件总线和异步任务 语境中， 子代理和后台任务都属于主会话中的异步任务
此处后台任务是用户语境， 特指agent运行的长耗时任务，当前仅限脚本，以后根据情况或增加MCP调用之类的

2个菜单采用统一样式，无内容时，按钮为disable态，菜单不可打开
- 菜单统一对按钮居中对齐
- 展开时与fb_bar下沿有2px间距
- 菜单字体字号同fb_bar
- 450 x 500（max） ， 使用统一的列表组件（设置-模型-模型列表）， 内容超长出滚动条
- 使用控制面板的背景色
- 菜单内容
  - 每条记录两行内容
    - 第一行：子代理任务标题/后台任务标题
    - 第二行：状态  运行时长 【停止】按钮 ；停止按钮右侧对齐，仅子代理/任务运行时出现
  - 运行中任务置顶，结束任务按完成时间在下方排列
  - 子代理标题点击打开子代理会话窗口
  - 子代理菜单一行 = 一个代理：被打断后续跑，原行改状态并回到顶部，不冒新行（2026-12-10 用户定稿）
  - 后台任务标题点击，打开独立弹窗，600x500（max），展示命令内容，高度根据内容多少调整，最高500px，超过出滚动条
- 菜单元素尽可能保持简洁以提高性能

## 落点（2026-11-30 实现）

| 项 | 落点 |
|---|---|
| 栏体 | `session/fn_bar/mod.rs::session_fn_bar`：高 38、族 = 面板字体、字号 `font::FN_BAR`（= 面板字号 −1）、pl 23 / pr 8；整条 bounds 用 `PillBtns::tracker(&dlg.fn_bar_rect)` 捕获 |
| 按钮 | `fn_bar_btn(id, icon, label, on, enabled, handler)`：`enabled=false` → text_faint、无 hover、点不动（无内容 disable 态） |
| 面板壳/行 | `session/fn_bar/panel.rs`（两个菜单唯一共享实现）：宽 450（2026-11-30 用户定稿，初版 400 同日修订）、`VListHeight::Capped(500)`、行高 = 模型列表同一函数、`ui::vlist`（设置-模型-模型列表同款，自带滚动条）；卡片 `.font_family(panel_font())` + `ui_size(font::FN_BAR)` |
| 定位 | 顶缘 = fn bar 下沿 + 2px；水平 = 按钮锚点中点（无锚点右缘兜底 24）；越界 clamp 8 |
| 行 | 行高自持公式（2026-11-30 用户令「上下 padding 该处自定义」后不再折算模型列表）：标题行 = 面板设置字号原值（`ui_size(UI_BASE)`，不再取 fn bar 栏 -1 档）×1.25 + 副行 `ui_size(10)` ×1.25 + `ROW_LINE_GAP`（两行间距可调，默认 6）+ `ROW_PAD_Y` ×2（上下留白可调，默认 10）——调参数行高自动长。行间分隔线左右各 12 内缩（线从停止钮列上方过，钮仍在行线内）。**三列**（2026-11-30 用户定稿）：① 状态点列 15px，点水平居中、行内垂直居中（四桶色只落 `status_dot` 点，文字一律正常灰；运行中不加点、列仍占位，2026-11-30 用户定稿）；② 文本列 flex_1：标题（有动作才可点 + accent hover）/「状态 时长」（状态定宽 `STATUS_COL`=60，时长列随之对齐）；③ 停止钮列 40px 恒占位，`ui::kit::icon_btn` 垂直居中、仅运行中出现 |
| 排序 | 运行中置顶；结束行按完成时刻倒序（子代理 `settled_at_ms`，任务 `ledger::shape` 已按 `key_ms` 排） |
| 子代理一行 = 一个代理 | 排序前先 `merge_by_lineage`（`subagent_panel/mod.rs`）：同一子会话文件的多次运行（spawn → 被打断 → resume）并成一行，状态 / child_id / 开始时刻取最新一次未被拒的运行，标题取最早的非空 label；停止钮指向最新一次运行。合并后「开始于 / 时长」= 最新一次运行（不是累计，2026-12-10 取舍） |
| 子代理点击 | `open_subagent_session_window(child)`（观察窗） |
| 任务点击 | `Dialog::TaskCommand`（宽 600、高随内容、封顶 500 超出正文滚动；mono 正文，`scroll` 句柄随弹窗存活）。挂 session/mod.rs **会话域居中浮层槽**（chat-wrap，以 InputPanel 为居中基准，与 ask_card/插件弹窗同一份居中机制；挂全窗根会被左右侧栏挤偏——2026-11-30 用户截图定案） |
| 停止 | 扩展命令：`/pf-task-stop <taskId>`（pf-taskrunner `runner.stop`）、`/pf-subagent-stop <childId>`（pf-subagents `manager.interruptChild`）——与模型调 `bash_bg_task` stop / `subagent({ action: "interrupt" })` 同一份实现；`get_commands` 里没有该命令则不发 |
| 空态 | 按钮 disable（`*_toggle` 兜底：空行集不开面板）；面板内仍留一行空文案兜「开到一半清空」 |
