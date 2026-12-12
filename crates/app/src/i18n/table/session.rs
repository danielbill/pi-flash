//! 会话域（列表 / 新建 / 分支 / 项目切换 / 会话查询 / psp 面板）。
//! 列格式 / 空译回落 / audit 解析口径等约定见同目录 mod.rs。

/// (key, zh-CN, zh-TW, en)
#[rustfmt::skip]
pub(super) const TABLE: &[(&str, &str, &str, &str)] = &[
    ("session.new", "新会话", "新會話", "New session"),
    // 加载页（2026-11-07：文件已绑定、权威内容未到第一份；2026-12-10：打开
    // 窗口直出——pi 进程未答回 get_state，3s 硬闸到点仍未就绪时状态条留痕
    // session.open_slow）
    ("session.loading", "会话载入中…", "會話載入中…", "Loading session…"),
    ("session.open_slow", "进程启动缓慢，已先显示离线内容", "處理程序啟動緩慢，已先顯示離線內容", "Process slow to start; showing offline content"),
    // 012 新会话页（newSession）
    ("new_session.greeting", "Hi，打算让我做点什么？", "Hi，打算讓我做點什麼？", "Hi, what shall we work on?"),
    ("session.open_project", "打开项目", "開啟專案", "Open project"),
    ("session.project_switch_hint", "切换后仅显示该项目的会话，并恢复上次打开的会话", "切換後僅顯示該項目的會話，並恢復上次打開的會話", "Show only this project's sessions and restore the last open one"),
    ("session.full_history", "完整历史", "完整歷史", "Full history"),
    ("branch.title", "分支", "分支", "Branches"),
    ("branch.main", "主分支", "主分支", "main"),
    ("session.no_branches", "暂无分支", "暫無分支", "No branches"),
    ("branch.node_hint", "点击节点：从该用户消息处创建分支新会话", "點擊節點：從該用戶消息處創建分支新會話", "Click a node to fork a new session from that user message"),
    ("session.fork", "新分支", "新分支", "Fork"),
    ("session.copied", "已复制", "已複製", "Copied"),
    ("session.creating", "创建中…", "建立中…", "Creating…"),
    ("session.no_active_session", "无活动会话", "無活動會話", "No active session"),
    ("session.generate_title", "生成标题", "生成標題", "Generate title"),
    // dialogs
    // 004 打开项目菜单（projectManager）
    ("project.search_placeholder", "搜索项目…", "搜尋項目…", "Search projects…"),
    ("project.idle_30d", "最近 30 天没有打开过的项目", "最近 30 天沒有開啟過的項目", "No projects opened in the last 30 days"),
    ("project.no_match", "没有匹配的项目", "沒有符合的項目", "No matching projects"),
    // 082 v2 混排：pi 扩展 + PF 插件更新共用一张卡（PF 行恒排末尾，见
    // new_session::plugin_update_notice）
    ("new_session.extension_updates", "扩展更新", "擴展更新", "Extension updates"),
    // session list / relative time templates
    ("session.messages", "{} 条消息", "{} 條消息", "{} messages"),
    // 会话功能栏（session::session_fn_bar，原 topbar ⋯ 菜单三入口）
    ("session.open_terminal", "打开终端", "開啟終端機", "Open terminal"),
    ("session.open_dir", "会话目录", "會話目錄", "Sessions folder"),
    ("session.system_prompt", "系统提示词", "系統提示詞", "System prompt"),
    ("session.tab_custom_msgs", "系统消息", "系統訊息", "System messages"),
    ("session.custom_msgs_empty", "暂无系统消息", "暫無系統訊息", "No system messages"),
    // （"session.custom_msgs_hidden" 徽标词条 2026-12-12 用户裁决移除：徽标冗余）
    ("session.session_tools", "会话工具集", "會話工具集", "Session tools"),
    ("messages.no_output", "（无输出）", "（無輸出）", "(no output)"),
    ("messages.tool_interrupted", "pi 进程中断，工具调用未返回", "pi 程式中斷，工具呼叫未返回", "pi process died before the tool returned"),
    ("branch.detour_note", "*此对话曾短暂探索另一分支后返回，摘要如下：*", "", ""),
    ("messages.before", "之前", "", ""),
    ("messages.extended_hidden", "扩展消息（不显示）", "", ""),
    ("messages.generating_args", "正在生成参数...", "", ""),
    ("messages.plan_generating", "正在生成计划… {chars} 字", "正在生成計劃… {chars} 字", "Generating plan… {chars} chars"),
    ("status.stream_stalled_stop", "响应流 25 秒无进展，已自动停止，请重新发送", "回應流 25 秒無進展，已自動停止，請重新發送", "Model stream stalled (25s without progress) — stopped, please resend"),
    ("status.stream_stalled_resend", "响应流 25 秒无进展，已自动停止并重发一次", "回應流 25 秒無進展，已自動停止並重發一次", "Model stream stalled (25s without progress) — stopped and resent once"),
    ("messages.too_large", "消息内容过大，已按纯文本显示", "", ""),
    ("messages.truncated", "回复因达到模型输出长度上限而被截断。发送一条后续消息以继续。", "", ""),
    ("psp.confirm_delete", "确认删除", "", ""),
    ("psp.delete_project", "删除所有会话移除项目", "删除所有会话移除项目", "delete all sessions and remove project"),
    ("psp.list_mode", "列表方式", "", ""),
    ("psp.maximize_session_list", "最大最小化会话列表", "最大最小化會話列表", "Maximize session list"),
    ("psp.messages_count", "{n} 条消息", "", ""),
    ("psp.new_session", "新建会话", "新建會話", "New session"),
    ("psp.new_session_in_project", "在此项目新建会话", "在此專案新建會話", "New session in project"),
    ("psp.no_sessions", "无会话", "", ""),
    ("psp.open_in_file_browser", "在文件浏览器中打开", "", ""),
    ("psp.open_project", "打开项目", "開啟專案", "Open project"),
    ("psp.open_session_dir", "在资源管理器中打开会话目录", "在檔案總管中開啟會話目錄", "Open sessions folder in Explorer"),
    ("psp.pin", "置顶", "置頂", "Pin"),
    ("psp.pinned_group", "置顶", "置頂", "Pinned"),
    ("psp.project_deleted", "项目已删除（{n} 个会话）", "", ""),
    ("psp.project_groups", "项目分组列表", "", ""),
    ("psp.recent_sessions", "最近会话列表", "", ""),
    ("psp.search_sessions", "搜索会话", "搜尋會話", "Search sessions"),
    ("psp.session_label", "会话", "會話", "Sessions"),
    ("psp.sessions_count", "{n} 个会话", "{n} 個會話", "{n} sessions"),
    ("session.autoclean_done", "已自动清理 {n} 个超期会话（移入回收站）", "已自動清理 {n} 個超期會話（移入資源回收筒）", "Auto-cleaned {n} stale session(s) (moved to recycle bin)"),
    ("psp.sort", "排序", "排序", "Sort"),
    ("psp.sort_by_time", "按更新时间排序", "", ""),
    ("psp.sort_manual", "手动排序", "", ""),
    ("psp.sort_mode", "排序方式", "", ""),
    ("psp.split_tip", "拖拽调整上下比例（双击复位 50%）", "拖曳調整上下比例（雙擊復位 50%）", "Drag to resize (double-click to reset)"),
    ("psp.switch_to_flat", "切换为最近会话列表", "切換為最近會話列表", "Switch to recent sessions"),
    ("psp.switch_to_grouped", "切换为项目分组列表", "切換為專案分組列表", "Switch to project groups"),
    ("psp.unpin", "取消置顶", "取消置頂", "Unpin"),
    // 095-1 会话行后台任务标记（monitor-play 悬停提示）
    ("psp.bg_tasks", "后台任务运行中", "後台任務執行中", "Background tasks running"),
    ("psp.subagents", "子代理运行中", "子代理執行中", "Subagents running"),
    ("psp.auto_tasks", "自动任务运行中", "自動任務執行中", "Auto tasks running"),
    ("session_search.tab", "会话查询", "會話查詢", "Session Search"),
    ("session_search.title", "搜索会话", "搜尋會話", "Search Sessions"),
    ("session_search.no_match_hint", "换个关键词，或确认会话已落盘", "換個關鍵詞，或確認會話已落盤", "Try another keyword, or make sure the session is saved"),
    ("session_search.hint", "输入关键词，搜索全部会话内容（跨项目）", "輸入關鍵詞，搜尋全部會話內容（跨專案）", "Type a keyword to search all sessions (every project)"),
    ("session_search.no_match", "没有匹配结果", "沒有符合結果", "No matching results"),
    ("session_search.placeholder", "搜索会话内容…", "搜尋會話內容…", "Search session content…"),
    ("session_search.searching", "搜索中…", "搜尋中…", "Searching…"),
    ("session.separator", "|", "|", "|"),
    ("session.shortcut_a", "A", "A", "A"),
    ("session.slash_prefix", "/", "/", "/"),
];
