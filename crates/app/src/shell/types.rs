//! 应用壳的界面状态类型簇（P3 自 main.rs 拆出）：弹窗/面板/内容区枚举、
//! psp 分组与悬浮卡、composer 菜单与 @ 索引状态、pill 弹层三件套、
//! 内容区 tab（PanelTab/FileTab）。全量 pub(crate)：crate 内自由可达。

use crate::*;

/// 一个项目的文件树内存态（对齐 Zed `expanded_dir_ids` 的 per-worktree
/// 结构）：展开集合 + Pin 视图开关。切项目不丢、可落盘恢复（010/021）。
#[derive(Clone, Default)]
pub(crate) struct TreeMemory {
    pub(crate) expanded: std::collections::HashSet<PathBuf>,
    /// 该项目是否停在 Pin 收藏夹视图
    pub(crate) pin: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Dialog {
    /// 042：新增 Provider 清单弹窗（两组：自定义 / API KEY；订阅组缓行）
    ProviderPicker {
        input: gpui::Entity<TextInput>,
        scroll: gpui::ScrollHandle,
    },
    /// 004 projectManager 打开项目菜单：搜索框 + 打开文件夹 + 最近 30 天
    /// 项目列表（列表数据在 `project_hits`，扫描完异步回填）。`fresh` =
    /// 新会话页来源：选项目落**全新草稿**（new_session_in，不恢复
    /// last_open）；psp 来源保持切项目恢复上次会话的既定行为。`scroll`
    /// 挂列表自绘滚动条（须跨帧复用，vlist.rs「血案」注释）。
    ProjectPicker {
        input: gpui::Entity<TextInput>,
        fresh: bool,
        /// 046 任务表单来源：选中项目回填任务表单（不切工作区）
        task_form: bool,
        scroll: gpui::ScrollHandle,
    },
    /// 090-5 技能安装目标菜单：搜索框 + 【全局】（默认选中）+ 最近 30 天
    /// 项目列表 + 底部确认栏（宽 600 高 500，用户定稿）。命中数据复用
    /// `psp.project_hits`；选中行真值 = `psp.project_sel`（0 = 全局，1.. =
    /// 过滤后项目行），与渲染/键盘/行点击同一口径。
    SkillInstallPicker {
        slug: String,
        input: gpui::Entity<TextInput>,
        scroll: gpui::ScrollHandle,
    },
    /// composer 缩略图点击大图预览：直接持渲染源（Arc 指针拷贝，无索引
    /// 失效问题）
    ImagePreview { image: std::sync::Arc<gpui::Image> },
    /// topbar ⋯ 菜单：系统提示词 / 工具定义（窗体 = 设置弹窗那套大卡片，
    /// 见 top_panels / ui::overlay::big_card）
    SessionInfo { kind: TopPanel },
    /// 023 fileView：关闭带未保存修改的文件 tab 前确认。单关持一个 path；
    /// 标签右键批量关闭（tab 菜单移植 zed「N unsaved」）收拢整批待裁决
    /// 文件，弹窗三键对整批生效。持 path 不持 ix——弹窗存活期间的增删
    /// 不会让索引漂移。
    FileDirty { paths: Vec<PathBuf> },
    /// 095-1-T3【任务】弹层点标题：后台任务命令全文（宽 600、高随内容封顶 500）。
    /// `scroll` 是命令正文的滚动位（跨帧复用，见 `ui/vlist.rs` 的句柄纪律）。
    TaskCommand {
        task_id: String,
        command: String,
        scroll: gpui::ScrollHandle,
    },
}

/// ⋯ 菜单的两个面：系统提示词原文 / 已加载工具的声明。各自画在设置弹窗
/// 同款窗体里（`Dialog::SessionInfo`），数据来自 transcript 重放。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TopPanel {
    System,
    Tools,
}

/// 左列面板（statusbar tab 互斥切换）。020-1 曾有三态 sessions/files/git，
/// 简化后 sessions/files 渲染已无差别（文件树并入整合面板）——2026-10
/// 重整：收敛为 `Default`（整合面板），`Git` 保留（automation 可达的
/// 独立视图），`Plugin(ix)` 为插件面板。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DockPanel {
    /// 整合面板：会话列表(上) + 文件树(下)
    Default,
    /// git 独立视图（022；UI 入口已隐藏，automation panel.dock 可达）
    Git,
    /// 插件面板（ix = pf_plugin::PluginUi.plugins 下标；不跨重启持久化）
    Plugin(usize),
    /// 系统消息面板（015）：消息聚合视图，2 号位 tab（「项目」右侧、
    /// 插件之前）；渠道订阅者（0.9.6 = 定时任务日志 sche_task_log）
    SystemMsg,
}

impl DockPanel {
    /// 持久化串。Plugin 态不落盘（重启回落默认整合面板）。
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            DockPanel::Default => "sessions", // 旧键名，读回兼容
            DockPanel::Git => "git",
            DockPanel::SystemMsg => "sysmsg",
            DockPanel::Plugin(_) => "sessions",
        }
    }

    /// automation `panel.dock` 入参 → 态（旧值 sessions/files 兼容映射）。
    pub(crate) fn from_dock_arg(panel: &str, plugin_ix: usize) -> Option<Self> {
        // 未知值 = None（调用方按错处理）。旧名不再合法，也不留兼容分支。
        match panel {
            "sessions" | "files" | "default" => Some(DockPanel::Default),
            "git" => Some(DockPanel::Git),
            "plugin" => Some(DockPanel::Plugin(plugin_ix)),
            "sysmsg" => Some(DockPanel::SystemMsg),
            _ => None,
        }
    }
}

/// 专注模式三态（F11 循环：正常 → 宽幅 → 专注 → 正常）。
/// - Normal：现状窗口（面板收放随 panes_hidden）
/// - Wide：侧栏收起（复用 panes_hidden，原值暂记不落盘）
/// - Focus：真全屏（gpui `toggle_fullscreen` 剥边框铺满显示器）+ 只渲染
///   内容视图（对话页 = 消息流+composer；编辑器页 = 编辑区+底部状态栏），
///   标题栏/窗口钮/dock/控制条/所有 Tabs/Fn Bar/路径栏/导航条全部隐藏
/// 循环态**不持久化**：每次启动从 Normal 开始。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum FocusLevel {
    #[default]
    Normal,
    Wide,
    Focus,
}

/// 内容区视图状态机 (v54): chat 默认；terminal / markdown 预览以 topbar tab 打开。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentView {
    Chat,
    Term,
    /// 文件查看 tab（PanelTab::File；主体渲染算法由 editor/kind.rs 的
    /// FileTypeHandler 按后缀决定：md 双态、图片查看器、代码/文本编辑器、
    /// 未注册走默认文本）
    File,
    /// 040-1 Pi 原生扩展市场 tab（PanelTab::PiNativeMarket；pi.dev 目录页移植）
    PiNativeMarket,
    /// 090-4 PF 插件市场 tab（PanelTab::PfMarket；内置索引 + 台账）
    PfMarket,
    /// 090-5 SkillHub 技能市场 tab（PanelTab::SkillMarket；v2 原型移植）
    SkillMarket,
    /// 046 任务管理页（PanelTab::Tasks；psp 控制栏「任务」钮打开；
    /// 页头横向【任务】【日志】双 tab，2026-11-15 拍板改内容区页签载体）
    Tasks,
    /// 083 项目搜索 tab（PanelTab::Search；搜索面板 + 结果列表）
    Search,
    /// 未提交变更 diff 页（PanelTab::GitDiff；Zed Uncommitted Changes 同位：
    /// 单例整页 unified diff，文件头可折叠/勾选暂存，工具条 Stage/Commit）。
    /// 入口唯一 = 点击「只看变更」文件条目（用户定案）
    GitDiff,
    /// 会话查询 tab（PanelTab::SessionSearch；同版式，只查询）
    SessionSearch,
    /// 090 插件预览页签（契约 v2.4 `panels[].dock = "tab"`）：单例、
    /// 整页声明式树，与 Market 同位同姿态。归属 = 标签携带的
    /// pkg+page（`PanelTab::Plugin`），内容渲染统一走插件树解释器。
    Plugin,
}

/// psp 列表方式（⋯ 菜单）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListMode {
    Grouped,
    Flat,
    /// 030-1/2026-12-13 用户定夺：标记会话列表——只显示收藏（mark）的
    /// 会话，按收藏序（后收藏的在前）；列表切换入口改为下拉菜单后的第三项
    Marked,
}

/// psp 排序方式（手动=初始序 / 时间=最近活动；⋯ 菜单已撤，切换走列表直切钮。
/// 项目行拖拽排序见 `psp_drag`；会话行拖拽未做）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortMode {
    Time,
    Manual,
}

/// One project group of the psp (sessions sorted mtime desc at build).
#[derive(Debug, Clone)]
pub(crate) struct ProjectGroup {
    pub name: String,
    pub path: PathBuf,
    pub sessions: Vec<SessionInfo>,
    /// 与 sessions 平行的归一化路径键（`workspace::path_key`）：psp 热路径
    /// （pin 排序/置顶判定/悬停命中）用它做键比较，每帧零归一化。仅在
    /// `rebuild_projects` 写入，消费方只读。
    pub session_keys: Vec<String>,
    /// PF 项目注册表最近打开时刻（ms；0 = 未注册）。仅作 newest() 排序
    /// 兑底：零会话的注册项目按打开时刻参与活动排序，不再垫底（004）。
    pub opened_ms: i64,
}

/// 004 打开项目菜单的一行：项目名（目录名）+ 路径 + 最近打开时刻
/// （注册表 last_opened_ms，纯会话扫描的项目取会话 mtime；弹窗按它降序）。
#[derive(Debug, Clone)]
pub(crate) struct ProjectEntry {
    pub name: String,
    pub path: PathBuf,
    pub opened_ms: i64,
}

/// 伪标签（draft 首条消息乐观上侧栏）：pi 还没落盘、没有真实 SessionInfo
/// 时的占位行。FileBound 落地时摘除换真身；prompt 被拒 / 进程死 / 轮末无
/// 文件时撤除。Chat 侧 Vec 保插入序（侧栏按挂标签先后排）。
#[derive(Debug, Clone)]
pub(crate) struct PendingTab {
    /// 所属 runtime 的池 key（draft-N）——点击据此 switch_to
    pub key: String,
    /// 首条消息首行（真标签落地后的 preview 与它一致，视觉无缝衔接）
    pub preview: String,
    /// 归属项目（draft 的 cwd）：渲染时插进匹配的项目组
    pub cwd: String,
}

#[derive(Debug, Clone)]
pub(crate) struct AttachedImage {
    pub(crate) data_b64: String,
    pub(crate) mime: String,
    /// 缩略图渲染源（附加时预构建）：img() 按 Image id 缓存解码，避免
    /// 逐帧重哈希/重解码大图
    pub(crate) thumb: Option<std::sync::Arc<gpui::Image>>,
}

/// 090 排队卡拖拽进行中（psp 项目行拖拽同款三件套）：`at` = 最近一次
/// drag_move 时刻——gpui 对「窗口外松手」不派发任何事件，看门狗按
/// staleness 兜底清态（queue_cards.rs）。
#[derive(Debug, Clone)]
pub(crate) struct QueueDragState {
    pub(crate) at: std::time::Instant,
}

/// 统一输入菜单（031-2）的子菜单类目：既是 tab，也是触发前缀
/// （`/` 技能、`$` 命令、`@` 项目文件、`&` 会话）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MenuKind {
    Skill,
    Command,
    File,
    Session,
}

impl MenuKind {
    pub(crate) const ALL: [MenuKind; 4] = [
        MenuKind::Skill,
        MenuKind::Command,
        MenuKind::File,
        MenuKind::Session,
    ];

    /// 触发前缀字符（tab 切换时据此改写输入里的触发符）。
    pub(crate) fn prefix(self) -> char {
        match self {
            MenuKind::Skill => '/',
            MenuKind::Command => '$',
            MenuKind::File => '@',
            MenuKind::Session => '&',
        }
    }

    /// i18n 键（tab 文案）。
    pub(crate) fn label_key(self) -> &'static str {
        match self {
            MenuKind::Skill => "menu.tab_skill",
            MenuKind::Command => "menu.tab_command",
            MenuKind::File => "menu.tab_file",
            MenuKind::Session => "menu.tab_session",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MenuItem {
    pub(crate) kind: MenuKind,
    /// 插入载荷：技能/命令 = 命令名；文件 = 相对路径；会话 = 会话文件全路径
    pub(crate) insert: String,
    /// 显示名：技能 = 剥 `skill:` 前缀；命令 = 命令名；文件 = 相对路径
    /// （视图拆目录前缀）；会话 = 会话标题
    pub(crate) label: String,
    pub(crate) desc: String,
    /// 文件条目的目录形态（决定插入文本 `@dir/` 不闭合 + 图标）
    pub(crate) is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PillMenu {
    Thinking,
    Tools,
}

/// inputpanel 弹窗的统一定位锚点（用户定稿）：弹窗与触发按钮**水平居中**；
/// 纵向按按钮所在半屏定向——按钮在视口**上半** → 菜单向下弹（顶缘距按钮
/// 底缘 5px），**下半** → 向上弹（底缘距按钮顶缘 5px，composer 常态）。
/// 不遮按钮。坐标来自按钮 paint 期的 canvas 捕获；摆放算法唯一落点 =
/// `session/picker_shell::pill_anchor_edges`。
#[derive(Debug, Clone, Copy)]
pub(crate) struct PillAnchor {
    pub center_x: gpui::Pixels,
    pub top: gpui::Pixels,
    /// 按钮底缘（向下弹时的贴靠边；2026-11-07 半屏定向加入）
    pub bottom: gpui::Pixels,
}

/// 按钮与容器的 bounds 槽位：canvas 在 paint 期每帧覆盖写入，弹窗
/// 打开时读取。Rc<RefCell> 是为了绕开 paint 闭包拿不到实体借用的限制。
#[derive(Clone, Default)]
pub(crate) struct PillBtns {
    pub tools: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub thinking: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub ext: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// MCP 按钮（043：扩展按钮右边的勾选菜单入口）
    pub mcp: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// 模型按钮（042：模型菜单锚定）
    pub model: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// 034 状态带 [...] 管理钮（菜单复用 pill 统一定位管线，tracker 每帧抓 bounds）
    pub status_mgr: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// chat-wrap 容器（044-0：面板挂 wrap 内，窗口坐标 → wrap 坐标换算
    /// 需要 wrap 原点；function_panel dock 容器 bounds 同款捕获）
    pub chat_wrap: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    // ---- 设置·子代理页六触发钮（2026-11-07 弹层对齐 inputpanel；技能钮
    // 2026-11-08 加）：独立槽位——composer 钮在模态后面照样每帧 paint
    // tracker，与设置页共用槽位会互相覆盖（谁后 paint 谁赢），独占才稳定
    pub ag_model: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub ag_thinking: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub ag_tier: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub ag_ext: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub ag_mcp: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub ag_skills: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    // （046 任务页触发钮走 `TaskPage::anchors`（TaskAnchors，页级 Rc 槽），
    // 不占 PillBtns 槽——页签随页存活，与 composer/设置页互不覆盖）
}

impl PillBtns {
    /// 从槽位取锚点；未就绪则退回点击坐标（首帧竞态兜底）。
    pub(crate) fn anchor(
        slot: &std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
        at: gpui::Point<gpui::Pixels>,
    ) -> PillAnchor {
        slot.borrow()
            .map(|b| PillAnchor {
                center_x: b.center().x,
                top: b.origin.y,
                bottom: b.origin.y + b.size.height,
            })
            .unwrap_or(PillAnchor {
                center_x: at.x,
                top: at.y,
                bottom: at.y,
            })
    }

    /// 抓按钮 bounds 的隐形覆盖层：absolute inset_0 的 canvas，prepaint 期
    /// 把整颗按钮的 bounds 写进槽位（弹窗统一定位的测量端）。
    pub(crate) fn tracker(
        slot: &std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    ) -> gpui::AnyElement {
        let capture = slot.clone();
        gpui::canvas(
            move |b, _, _| *capture.borrow_mut() = Some(b),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

/// One content-area tab: a terminal session, a file viewer, or a market page.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PanelTab {
    Term(usize),
    File(PathBuf),
    /// 040-1 Pi 原生扩展市场（pi.dev Package Catalog 移植；菜单-三横按钮打开）
    PiNativeMarket,
    /// 090-4 PF 插件市场（内置索引 + 台账；菜单-三横按钮打开）
    PfMarket,
    /// 090-5 SkillHub 技能市场（api.skillhub.cn；菜单-三横按钮打开）
    SkillMarket,
    /// 046 任务管理页（psp 控制栏「任务」钮打开；内容区页签载体）
    Tasks,
    /// 083 项目搜索（单例 tab；Ctrl+L / 文件树「搜索文件」打开，Zed ProjectSearchView 同位）
    Search,
    /// 未提交变更 diff 页（单例 tab；点「只看变更」文件条目打开）
    GitDiff,
    /// 会话查询（单例 tab；Ctrl+K 打开，与 083 同版式但**只查询**）
    SessionSearch,
    /// 090 插件预览页签（契约 v2.4 dock="tab"）：pkg = 顶层包目录名
    /// （重装/重载后 ix 漂移安全的稳定身份，渲染时经 `plugin_ix_by_pkg`
    /// 现查），page = `panels[].id`。瞬态页不进存档；声明式树模式
    /// （认领会话线模式随 W5 会话槽交付）。
    Plugin {
        pkg: String,
        page: String,
    },
    /// 子代理观察窗 tab（044-0 验收）：普通自由 tab 姿态——追加末尾、
    /// 标题 = 任务名（主会话反查）、× 可关；key = 池 key（会话文件路径串），
    /// runtime 驻留会话池（observer 不 spawn）。瞬态不进存档；observer
    /// 不受空闲退役管辖（回收条件要求 agent.session.is_some()，观察窗
    /// 永不 spawn 恒不满足）——驻留期 = tab 打开期，关 tab 走
    /// close_observer_tab 纯 drop 释放；tab 激活重建走
    /// open_subagent_session_window。
    Observer {
        key: String,
    },
    /// 046-T 定时任务会话页签：自由区一枚**可交互**会话 tab——内容区
    /// 复用 Chat 视图（active_key 指向任务 runtime），composer 不隐藏，
    /// 用户可插话/停止/结算后继续聊。永不降级只读；关闭 = 仅摘牌不杀
    /// 进程（任务后台照跑）。key = 池 key（会话文件路径串，FileBound 后
    /// draft-N → path 迁移，tab 键随 rekey 走）。瞬态不进存档；runtime
    /// 退役窗随 tab 开合协商（retire.rs：tab 开 = 通用窗，关 = 任务窗）。
    Task {
        key: String,
    },
}

/// tab 稳定键（2026-10-14 标签拖拽换位引入）：拖拽发起时记 key，drop 时
/// 按 key 重查下标再 move——拖拽中途列表变化（异步关 tab 等）不会把落
/// 位算到漂移后的错误下标上（zed 用 item id 同语义）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TabKey {
    Term(usize),
    File(PathBuf),
    PiNativeMarket,
    PfMarket,
    SkillMarket,
    Tasks,
    Search,
    SessionSearch,
    Plugin { pkg: String, page: String },
    Observer { key: String },
    Task { key: String },
    GitDiff,
}

impl PanelTab {
    pub(crate) fn key(&self) -> TabKey {
        match self {
            PanelTab::Term(id) => TabKey::Term(*id),
            PanelTab::File(p) => TabKey::File(p.clone()),
            PanelTab::PiNativeMarket => TabKey::PiNativeMarket,
            PanelTab::PfMarket => TabKey::PfMarket,
            PanelTab::SkillMarket => TabKey::SkillMarket,
            PanelTab::Tasks => TabKey::Tasks,
            PanelTab::Search => TabKey::Search,
            PanelTab::GitDiff => TabKey::GitDiff,
            PanelTab::SessionSearch => TabKey::SessionSearch,
            PanelTab::Plugin { pkg, page } => TabKey::Plugin {
                pkg: pkg.clone(),
                page: page.clone(),
            },
            PanelTab::Observer { key } => TabKey::Observer { key: key.clone() },
            PanelTab::Task { key } => TabKey::Task { key: key.clone() },
        }
    }
}

/// topbar 标签右键菜单的目标 tab（zed tab_bar 菜单移植）：置顶会话 tab
/// 恒存不可关（菜单无 Close、Close Left 恒灰）；自由 tab 按下标定位
/// （菜单存续期 panel_tabs 冻结——浮层 occlude 全窗，无人能动它）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabMenuTarget {
    Session,
    Panel(usize),
}

impl PanelTab {
    /// 该 tab 对应的内容区视图（切换/关闭回退共用）。
    /// 观察窗 tab 复用 Chat 视图：内容区渲染的是 active_key 那枚 runtime，
    /// 激活它 = 切池指针（switch_to），固定段主会话 tab 同时退出高亮。
    pub(crate) fn view(&self) -> ContentView {
        match self {
            PanelTab::Observer { .. } | PanelTab::Task { .. } => ContentView::Chat,
            PanelTab::Term(_) => ContentView::Term,
            PanelTab::File(_) => ContentView::File,
            PanelTab::PiNativeMarket => ContentView::PiNativeMarket,
            PanelTab::PfMarket => ContentView::PfMarket,
            PanelTab::SkillMarket => ContentView::SkillMarket,
            PanelTab::Tasks => ContentView::Tasks,
            PanelTab::Search => ContentView::Search,
            PanelTab::GitDiff => ContentView::GitDiff,
            PanelTab::SessionSearch => ContentView::SessionSearch,
            PanelTab::Plugin { .. } => ContentView::Plugin,
        }
    }

    /// 该 tab 是否「拥有」某个内容视图（激活高亮/关闭回退/视图归属的唯一
    /// 判据）。绝大多数 tab 就是 `view() == to` 的同义反复。
    pub(crate) fn owns_view(&self, to: ContentView) -> bool {
        match self {
            PanelTab::Observer { .. } | PanelTab::Task { .. } => to == ContentView::Chat,
            PanelTab::Term(_) => to == ContentView::Term,
            PanelTab::File(_) => to == ContentView::File,
            PanelTab::PiNativeMarket => to == ContentView::PiNativeMarket,
            PanelTab::PfMarket => to == ContentView::PfMarket,
            PanelTab::SkillMarket => to == ContentView::SkillMarket,
            PanelTab::Tasks => to == ContentView::Tasks,
            PanelTab::Search => to == ContentView::Search,
            PanelTab::GitDiff => to == ContentView::GitDiff,
            PanelTab::SessionSearch => to == ContentView::SessionSearch,
            PanelTab::Plugin { .. } => to == ContentView::Plugin,
        }
    }
}

/// 外部改动冲突类型（023）：文件在磁盘上被改/删，而本缓冲区有未保存修改。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileConflict {
    /// 磁盘内容已变；banner 提供重新加载
    Changed,
    /// 文件已从磁盘消失（zed DiskState::Deleted 同构，2026-10-11 改版）：
    /// 缓冲保留可继续编辑、tab 标题删除线、不弹横幅；手动保存即重建
    /// （含父目录），自动保存对它保持沉默（防误重建）
    Deleted,
}
// 023 文件编辑展示页：编辑器型文件（代码/文本/md 源码态，由 editor/kind.rs
// 注册表决定）都进 CodeEditor（Zed parity——Zed 里不分文件大小、一律可
// 编辑）。曾按 50K 行上限加过「超限转只读虚拟化列表」的特殊分支，已删除：
// 特殊路径既不是 Zed 行为，也让大文件不可编辑。图片走 ImageKind 查看器
// （无编辑器）；html/htm 直接开源码 tab（2026-10-12 二改拍板），「在浏览
// 器中打开」保留为右键菜单首位文件动作。
/// 文件 tab 缓冲区状态（023 文件编辑展示页）。
///
/// `content` 是磁盘真值缓存（打开/保存/重载时更新）；`editor` 懒创建——
/// `InputState::new` 要 `&mut Window`，而 `open_file_tab` 的调用链没有，
/// 推迟到渲染帧（content.rs file_view）里补。
pub(crate) struct FileTab {
    pub(crate) content: String,
    pub(crate) editor: Option<gpui::Entity<gpui_component::input::InputState>>,
    /// 编辑器值 != content（订阅 InputEvent::Change 时比较，set_value 也发
    /// Change 事件，盲标会假脏）
    pub(crate) dirty: bool,
    /// md 默认渲染预览；eye 切源码编辑（拍板 2026-10-07）
    pub(crate) md_source: bool,
    pub(crate) conflict: Option<FileConflict>,
    /// 外部改动检测基准 (mtime, len)；打开/保存/确认时刷新
    pub(crate) disk_sig: Option<(std::time::SystemTime, u64)>,
    /// 磁盘内容已换新（自动重载路径），待渲染帧灌进 editor
    pub(crate) reload_pending: bool,
    /// 最后一次用户编辑时刻（自动保存静默期判定）
    pub(crate) last_edit: Option<std::time::Instant>,
    /// 非文本 tab（zed：ImageItem / InvalidItemView 都是「非 Buffer 视图」
    /// 同构）：无文本缓冲无编辑器——保存/自动保存/外部改动检测按此位全跳
    /// 过。binary=true 且 image=Some → 图片查看 tab（zed ImageView）；
    /// image=None → 「无法打开」灰屏（zed InvalidItemView）
    pub(crate) binary: bool,
    /// 图片 tab 的渲染格式（open_file_tab 认领时 magic 嗅探所得；灰屏为
    /// None）。渲染帧 view.rs 按它分流 render_image_surface/unsupported_body
    pub(crate) image: Option<gpui::ImageFormat>,
    /// 图片数据（zed ImageItem.image 同构：每文件一次性 Arc<gpui::Image>，
    /// open 认领时构建）。渲染帧直接克隆此 Arc——旧实现在渲染帧里
    /// fs::read + 4MB 内容 hash，gif 播帧期间每帧重读重散列，是打开
    /// 慢的首因（铁律：渲染热路径禁同步重活）
    pub(crate) image_data: Option<std::sync::Arc<gpui::Image>>,
    /// 图片元信息（zed ImageItem.image_metadata 同构，editor::image_meta）；
    /// header 打开期同步可得，colors 后台解码后回填
    pub(crate) image_meta: Option<crate::editor::image_meta::ImageMeta>,
    /// 磁盘文件编码（zed Buffer.encoding 同语义，file_content::decode_text
    /// 所得）：保存按它编码回盘，BOM 往返保持
    pub(crate) encoding: &'static encoding_rs::Encoding,
    pub(crate) has_bom: bool,
    /// 编辑器状态栏统计快照（023）：Change 订阅整扫重算（editor/stats.rs）；
    /// 建编辑器帧同步算一次初值（set_value 的 Change 可能不经订阅）
    pub(crate) stats: crate::editor::stats::FileTextStats,
    /// 状态栏选中态统计（023 二期）：Some = 有选区时的选中区间三件
    /// （优先于 stats 展示，无选区/文本变更回 None）；observe(ed) 里
    /// offset 变化才重算（editor/stats.rs::compute_range）
    pub(crate) sel_stats: Option<crate::editor::stats::FileTextStats>,
    /// 上次算过统计的选区 byte offsets：offset 未变的 observe 回调 O(1)
    /// 跳过，避免拖选每帧重扫；文本变更（Change）回 None 失效
    pub(crate) sel_cache: Option<(usize, usize)>,
    /// 内容版本号（026 表格视图缓存键）：编辑器内容变更 / 磁盘重载 / 全项目
    /// 替换时 +1；表格视图渲染帧对比 `TableView.parsed_rev` 决定是否重解析
    pub(crate) rev: u64,
    /// 026 表格视图状态（csv/tsv/psv/ssv：解析结果 + 排序态 + Table 实体）
    pub(crate) table: Option<crate::editor::table::TableView>,
    /// 027 SVG 预览状态（svg：栅格化键 + 位图/错误；按 `rev` + DPI 重栅格化）
    pub(crate) svg: Option<crate::editor::svg::SvgView>,
}

impl FileTab {
    pub(crate) fn from_disk(content: String) -> Self {
        Self {
            content,
            editor: None,
            dirty: false,
            // 024 用户拍板（2026-10-10 二改）：md 默认打开 = 源码态（WYSIWYG
            // 感官完整：折叠/样式/容器 reveal/原子跳词），eye 切回 preview
            // 渲染页（两者均完好）。
            md_source: true,
            conflict: None,
            disk_sig: None,
            reload_pending: false,
            last_edit: None,
            binary: false,
            image: None,
            image_data: None,
            image_meta: None,
            // 打开/重载路径由 decode_text 覆写；UTF_8 是磁盘缺省（zed 同）
            encoding: encoding_rs::UTF_8,
            has_bom: false,
            stats: Default::default(),
            sel_stats: None,
            sel_cache: None,
            rev: 0,
            table: None,
            svg: None,
        }
    }
}
