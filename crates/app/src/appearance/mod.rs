//! Appearance (006 界面设置 / 007 多语言): zed-style theme registry +
//! icon theme + font slots, backed by `app_settings.json`
//! (services::workspace::AppSettings).
//!
//! Layering: `theme.rs` keeps the ACTIVE theme global (`theme()` /
//! `set_by_name`, unchanged API for ~all render sites); this module owns
//! the catalog (id / display name / light-dark family) and the switch
//! path, which also re-maps tokens into gpui-component's theme global —
//! without that remap the widget-library surfaces (inputs, modals) keep
//! the previous theme's colors after a switch.

pub mod theme;

use gpui::App;

use crate::i18n::tr;
use crate::services::workspace::{self, AppSettings, FontSpec};
use theme::Theme;

/// One catalog entry of the theme registry.
#[derive(Debug, Clone, Copy)]
pub struct ThemeEntry {
    pub id: &'static str,
    pub name: &'static str,
}

/// The built-in catalog (006): pi-web 浅色雾青/蔷薇 + zed One Light/One Dark、
/// nord dark。调色板源数据在 `assets/themes/`（含 LICENSE）。
///
/// id 清单的唯一来源是 [`theme::ALL`]（顺序即此处顺序，新增调色板自动进
/// 注册表）；本函数只挂显示名，未收录的 id 兜底显示 id 本身。
static REGISTRY: std::sync::OnceLock<Vec<ThemeEntry>> = std::sync::OnceLock::new();

pub fn registry() -> &'static [ThemeEntry] {
    REGISTRY.get_or_init(|| {
        theme::ALL
            .iter()
            .map(|(id, _)| ThemeEntry {
                id,
                name: theme_display_name(id),
            })
            .collect()
    })
}

fn theme_display_name(id: &'static str) -> &'static str {
    match id {
        "mist" => tr("theme.mist"),
        "rose" => tr("theme.rose"),
        "latte" => tr("theme.latte"),
        "kitchen" => tr("theme.kitchen"),
        "one-light" => "One Light",
        "nord-dark" => "Nord Dark",
        "one-dark" => "One Dark",
        "pine" => tr("theme.pine"),
        "night-owl" => "Night Owl",
        "noctis" => "Noctis",
        "monokai-pro" => "Monokai Pro",
        _ => id,
    }
}

/// Map the active app theme into gpui-component's global theme (extracted
/// from main(); MUST run on every theme switch).
pub fn sync_gpui_tokens(cx: &mut App) {
    gpui_component::theme::init(cx);
    let t: &Theme = theme::theme();
    let tc = gpui_component::theme::Theme::global_mut(cx);
    tc.radius = px(5.);
    // composer 多行滚动条常显（默认 Scrolling=滚动进行中才闪现，用户视为
    // "没有滚动条"）
    tc.scrollbar_show = gpui_component::scroll::ScrollbarShow::Always;
    let c = &mut tc.colors;
    c.background = gpui::rgb(t.bg_panel).into();
    c.foreground = gpui::rgb(t.text).into();
    c.border = gpui::rgb(t.border).into();
    c.input = gpui::rgb(t.border).into();
    c.ring = gpui::rgb(t.accent).into();
    c.caret = gpui::rgb(t.text).into();
    c.accent = gpui::rgb(t.accent).into();
    c.accent_foreground = gpui::rgb(t.accent_contrast).into();
    // 链接色（TextView 可点路径/真链接读此 token；组件默认值近白，浅色
    // 主题下不可见）。对齐旧渲染器 Style::Link 用色 = t.accent（pi-web a）
    c.link = gpui::rgb(t.accent).into();
    c.muted = gpui::rgb(t.bg_hover).into();
    // 占位符用设计规范的 placeholder 专属色 text_faint（040：过深的
    // text_dim 与正文难区分；composer 自绘占位同色，两处一致）
    c.muted_foreground = gpui::rgb(t.text_faint).into();
    c.secondary = gpui::rgb(t.bg_selected).into();
    // secondary 家族 + popover：组件库的 secondary/ghost 按钮（编辑器搜索替换
    // 条的 prev/next/close/Replace 全是）与 tooltip/通知/补全菜单都读这两个。
    // 此前没映射，停在 theme::init() 按**系统外观**加载的默认配置上——浅色
    // 主题遇到系统深色时，Ctrl+F 搜索条背景就是默认盘的 #0a0a0a（纯黑）、
    // ghost 图标是白字。按应用主题 token 映射，hover/active 向 text 微混加深。
    c.secondary_foreground = gpui::rgb(t.text).into();
    c.secondary_hover = gpui::rgb(theme::mix_rgb(t.text, t.bg_selected, 0.06)).into();
    c.secondary_active = gpui::rgb(theme::mix_rgb(t.text, t.bg_selected, 0.12)).into();
    // popover 相对 bg_panel 混入 4% text 做抬升（浅色加深、深色提亮），
    // 搜索条浮在编辑器底色 t.bg 上能显出层次，tooltip/菜单同款。
    // 注意 mix_rgb(a,b,wa) 的 wa 是 a 的权重（color-mix(in srgb, a wa, b)），
    // 主色放第二参、微混色放第一参
    c.popover = gpui::rgb(theme::mix_rgb(t.text, t.bg_panel, 0.04)).into();
    c.popover_foreground = gpui::rgb(t.text).into();
    c.danger = gpui::rgb(t.danger).into();
    c.danger_hover = gpui::rgb(t.danger_hover).into();
    c.danger_foreground = gpui::rgb(0xffffff).into();
    // 026 表格视图 tokens（gpui-component Table 读 table_*）：组件默认盘是
    // 浅色主题的 #fafafa/#f5f5f5，深色主题下变浅色表头——逐项按应用主题映射：
    // 容器底 = 编辑器底；表头 = 面板底 + text_dim 字；偶行 = 底色微混 text；
    // active（选中行/列）与边框用 accent 薄纱/主题边框。
    c.table = gpui::rgb(t.bg).into();
    c.table_head = gpui::rgb(t.bg_panel).into();
    c.table_head_foreground = gpui::rgb(t.text_dim).into();
    c.table_even = gpui::rgb(theme::mix_rgb(t.text, t.bg, 0.03)).into();
    c.table_hover = gpui::rgb(t.bg_hover).into();
    let mut table_active: gpui::Hsla = gpui::rgb(t.accent).into();
    table_active.a = 0.16;
    c.table_active = table_active;
    c.table_active_border = gpui::rgb(t.accent).into();
    c.table_row_border = gpui::rgb(t.border).into();
    // 滚动条（ZED Regular 视觉）：**只有 thumb、无 track**——gpui-component
    // 默认 track 色是半透明灰白条（#fafafa80），即截图里"两条滚动条"的第
    // 一条；透明化后只剩 thumb。thumb 用 text 薄纱（贴合各主题，hover 加深）。
    c.scrollbar = gpui::transparent_black().into();
    c.scrollbar_thumb = gpui::rgba((t.text << 8) | 0x33).into();
    c.scrollbar_thumb_hover = gpui::rgba((t.text << 8) | 0x61).into();
    let mut sel: gpui::Hsla = gpui::rgb(t.accent).into();
    sel.a = 0.28;
    c.selection = sel;
    // mode 与应用主题一致（此前恒为系统外观 Dark：组件内部 is_dark 分支
    // 与默认配置选择都会走错；Theme::change 按系统外观初始化后无人纠正）
    let mode = if t.dark {
        gpui_component::theme::ThemeMode::Dark
    } else {
        gpui_component::theme::ThemeMode::Light
    };
    tc.mode = mode;
    // 023 CodeEditor 面色：highlight_theme 是编辑器 gutter/当前行/背景的
    // 专用 token（Theme 默认停在暗色盘——浅色主题下出现黑 gutter/黑条即此）。
    // 语法配色取组件内置明/暗盘，编辑器面色覆写为应用主题 token。
    let mut hl_style = (if t.dark {
        gpui_component::highlighter::HighlightTheme::default_dark()
    } else {
        gpui_component::highlighter::HighlightTheme::default_light()
    })
    .style
    .clone();
    // 语法色换 PF 两盘（issue#4 续，用户定夺：组件内置金/蓝盘一个比一个
    // 难看）——色值与 markdown/highlight.rs 的 syntect 两盘同源同值，chat
    // 代码块 / CodeEditor / md 预览从此同一个色语言（pi-web 同思路）。
    hl_style.syntax = crate::editor::markdown::highlight::component_syntax_colors(t.dark);
    hl_style.editor_background = Some(gpui::rgb(t.bg).into());
    hl_style.editor_foreground = Some(gpui::rgb(t.text).into());
    hl_style.editor_line_number = Some(gpui::rgb(t.text_faint).into());
    hl_style.editor_active_line_number = Some(gpui::rgb(t.text).into());
    let mut active_line: gpui::Hsla = gpui::rgb(t.text).into();
    active_line.a = 0.05;
    hl_style.editor_active_line = Some(active_line);
    tc.highlight_theme = std::sync::Arc::new(gpui_component::highlighter::HighlightTheme {
        name: "pi-flash".into(),
        appearance: mode,
        style: hl_style,
    });
}

use gpui::px;

/// Switch the active theme by registry id: active-global update + token
/// remap happens via the caller (needs `&mut App`) — this part persists
/// the choice into app_settings.json and reports unknown ids.
pub fn persist_theme(id: &str) -> bool {
    if !theme::set_by_name(id) {
        return false;
    }
    let mut s = workspace::app_settings();
    s.theme = Some(id.to_string());
    workspace::save_app_settings(&s);
    true
}

/// 字号统一钳制（2026-10-15 用户定夺 10–30）：三槽位读取口共用，防历史
/// 存档/手改存档离谱值；上下限一次放宽到位，以后加档位不再动钳制。
pub const FONT_SIZE_MIN: f32 = 10.0;
pub const FONT_SIZE_MAX: f32 = 30.0;

fn clamped(mut spec: FontSpec) -> FontSpec {
    spec.size = spec.size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    spec
}

/// The session (chat) font: app setting or the default.
/// 族直连聊天区容器；字号是会话区所有文字的基准（`sess_size`）。
pub fn session_font() -> FontSpec {
    clamped(app_settings().session_font.unwrap_or(FontSpec {
        family: default_font_family(),
        size: 15.,
    }))
}

pub fn panel_font() -> FontSpec {
    clamped(app_settings().panel_font.unwrap_or(FontSpec {
        family: default_font_family(),
        size: 15.,
    }))
}

/// 文件字体（docs/UI设计/字体大小设置.md §3）：文件视图里能打开的文件
/// （markdown/txt/json/py…）源码或预览的字号基准。存储键沿用历史的
/// `markdown_font`，避免冲掉用户已存的设置。
pub fn file_font() -> FontSpec {
    clamped(app_settings().markdown_font.unwrap_or(FontSpec {
        family: default_font_family(),
        size: 15.,
    }))
}

/// Persist one font slot.
pub fn save_font(slot: FontSlot, spec: FontSpec) {
    let mut s = app_settings();
    match slot {
        FontSlot::Session => s.session_font = Some(spec),
        FontSlot::Panel => s.panel_font = Some(spec),
        FontSlot::File => s.markdown_font = Some(spec),
    }
    workspace::save_app_settings(&s);
    sync_ui_scale();
}

/// 面板字号：界面 chrome 文字的基准。全界面文字经 `ui_size()` 取
/// 「面板设置值 + (base - [`UI_BASE`])」——base 是面板设计稿基准值，偏移量
/// 在任何设置档下不变（绝对像素差模型，字体大小设置.md §1）。默认设置值
/// 15（= 设置页档位「小」，默认档可选），设置里改字号，整窗界面
/// 文字（含设置页自身）立刻变化（所见即所得）。
static PANEL_PX: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(15.0f32.to_bits());

/// Startup + save_font 后重算缓存的面板字号（钳制见 FONT_SIZE_MIN/MAX：
/// 2026-10-10 定夺放宽到 20，2026-10-15 起三槽统一 10–30）。
pub fn sync_ui_scale() {
    let v = panel_font().size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    std::sync::atomic::AtomicU32::store(
        &PANEL_PX,
        v.to_bits(),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// 面板轨设计稿基准 px：[`ui_size`] 的零点（等价于「设置值-0」）。
/// 字号一律以本常量为变量做加减（`UI_BASE - 1.` 这类），禁止在各处写裸
/// 字号数字；改基准 = 改这里 + `字体大小设置.md`。
pub const UI_BASE: f32 = 12.;

/// 界面 chrome 文字字号（生效值 = 面板设置值 + (base - [`UI_BASE`])，
/// 「设置值-1」这类文档规格即 `ui_size(UI_BASE - 1.)`）。
pub fn ui_size(base: f32) -> gpui::Pixels {
    let panel = f32::from_bits(PANEL_PX.load(std::sync::atomic::Ordering::Relaxed));
    gpui::px(panel + (base - UI_BASE))
}

/// 会话区元素字号 = 会话设置值 + delta（字体大小设置.md §2 的
/// 「设置值-2 / 设置值-1 / 设置值+2」；delta 单位 px，正文传 0）。
pub fn sess_size(delta: f32) -> gpui::Pixels {
    gpui::px(session_font().size + delta)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontSlot {
    Session,
    Panel,
    File,
}

fn app_settings() -> AppSettings {
    workspace::app_settings()
}

pub fn default_font_family() -> String {
    // system UI font; gpui resolves it per-platform
    "Segoe UI".to_string()
}

// ---------------------------------------------------------------------------
// system font catalog (字体下拉：zed parity，全量系统字体按字母序)
// ---------------------------------------------------------------------------

static FONT_CATALOG: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Enumerate + sort the system font families once at startup (main.rs,
/// after the bundled fonts are registered).
pub fn init_font_catalog(cx: &App) {
    let mut names = cx.text_system().all_font_names();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let _ = FONT_CATALOG.set(names);
}

/// The sorted system font families (empty until init_font_catalog ran).
pub fn font_catalog() -> &'static [String] {
    FONT_CATALOG.get().map(|v| v.as_slice()).unwrap_or(&[])
}
