//! Themes translated 1:1 from pi-web app/globals.css `[data-theme=...]` blocks.
//!
//! v54 三层色阶: chrome (topbar/statusbar) / nav (psp dock) / bg (content),
//! plus the psp aux colors (text_soft = title-dim, text_faint = placeholder
//! gray, danger family for destructive actions).
//!
//! 主题一致性规则（校准基准 = mist 的相对亮度关系，所有主题必须维持）：
//! - border 与 bg 有明显对比（浅色系 border 深于 bg；深色系 border 亮于 bg）
//! - tool_bg / bg_subtle 只比 bg 深或亮 ~3%（工具卡、代码块底）
//! - bg_hover < bg_selected 亮度递进（同向）
//! - text 阶梯单调：text > text_muted > text_dim > text_soft > text_faint
//!   （相对背景的对比度递减）
//! - accent_hover 与 accent 同向加深/提亮

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// 深色主题标记（语法高亮主题、覆盖层阴影等按明暗分支）
    pub dark: bool,
    pub bg: u32,
    pub bg_panel: u32,
    pub bg_hover: u32,
    pub bg_selected: u32,
    pub border: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_dim: u32,
    /// psp title / git head project label (#8a9d95 in mist)
    pub text_soft: u32,
    /// placeholder / non-action info (#a3b0aa in mist)
    pub text_faint: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_contrast: u32,
    pub user_bg: u32,
    pub assistant_bg: u32,
    pub tool_bg: u32,
    /// --bg-subtle (has alpha; stored as RGBA)
    pub bg_subtle: u32,
    /// topbar 两段 + statusbar (chrome layer)
    pub chrome: u32,
    /// psp dock (nav layer)
    pub nav: u32,
    /// destructive text (删除/红字菜单)
    pub danger: u32,
    /// destructive hover bg base (RGB part; paint at ~12% alpha)
    pub danger_hover: u32,
    /// 配套代码高亮色（对齐 Zed：1 主题 = 界面色 + 语法色，换主题一起换）
    pub syntax: Syntax,
}

/// 代码高亮语法色板（15 槽：11 个代码槽 + 4 个 markdown 结构槽，粒度
/// 对齐 Zed syntax keys / syntect scope）。随主题成对切换；三家自研浅色
/// 主题（雾青/秋叶/蔷薇）已配专属盘。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Syntax {
    /// 代码默认前景（≈ Zed `primary`）
    pub plain: u32,
    pub comment: u32,
    pub keyword: u32,
    pub string: u32,
    /// 数字 / 常量 / 布尔
    pub number: u32,
    /// 类型 / 类 / 结构 / 枚举
    pub ty: u32,
    pub function: u32,
    pub variable: u32,
    /// 成员 / 属性 / HTML attribute
    pub property: u32,
    pub operator: u32,
    pub punct: u32,
    /// md 标题文字 + `##` 记号（Zed `title` capture；编辑器 md 视图的标题色）
    pub title: u32,
    /// md 粗体（Zed `emphasis.strong`）
    pub strong: u32,
    /// md 斜体（Zed `emphasis`）
    pub italic: u32,
    /// md 列表符 - * 1.（Zed `punctuation.list_marker`）
    pub marker: u32,
}

/// Unread green dot (--unread; works on light and dark surfaces).
pub const UNREAD: u32 = 0x2fa356;

/// 通知点三色（2026-10-10 定夺）：完成通知青蓝 / 内部中断黄 / 外部错误红
/// （红 = `t.danger`，不设常量）。绿色只表达正确性（终端就绪点等），
/// 不作通知点——青蓝语义是「跑完了回来看」，不承载对错判断。
pub const NOTICE: u32 = 0x3aa6d0;
pub const WARN: u32 = 0xfacc15;
/// 后台会话阻塞请求等待应答（#问题卡不弹：agent 其实挂着，转圈是骗人的）
pub const ATTENTION: u32 = 0xfb923c;

/// Linear RGB channel mix: `wa` = weight of a (0..1). pi-web 的
/// `color-mix(in srgb, a X%, b)` 等价物（代码块底、strong/marker 混色等）。
pub fn mix_rgb(a: u32, b: u32, wa: f32) -> u32 {
    // ⚠️ wa 是**首参 a** 的权重：mix_rgb(a, b, 0.96) = 96% a + 4% b。
    // 「想混入 4% 的 b」要传 0.96 不是 0.04——已三次踩坑（灰蓝底/隐形底/
    // 黑块），使用前先读这行。
    let wa = wa.clamp(0., 1.);
    let mix_ch = |sa: u32, sb: u32| -> u32 {
        let v = (sa as f32 * wa + sb as f32 * (1. - wa)).round();
        v.clamp(0., 255.) as u32
    };
    (mix_ch((a >> 16) & 0xff, (b >> 16) & 0xff) << 16)
        | (mix_ch((a >> 8) & 0xff, (b >> 8) & 0xff) << 8)
        | mix_ch(a & 0xff, b & 0xff)
}

/// border at alpha `a` (0x00..0xff)：替代散落各处的 mist border alpha 硬编码。
pub fn border_alpha(t: &Theme, a: u32) -> u32 {
    (t.border << 8) | (a & 0xff)
}

/// 0xRRGGBB + alpha → gpui::rgba 的 0xRRGGBBAA 布局（alpha 在低字节）。
pub fn rgba_a(rgb24: u32, alpha: f32) -> u32 {
    let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u32;
    ((rgb24 & 0xffffff) << 8) | a
}

/// Obsidian 代码块底 = `--code-background` = `--background-secondary-alt`；
/// AnuPpuccin/Catppuccin 下就是 `--ctp-crust`（LATTE.bg_hover = #dce0e8
/// = crust，用户 Obsidian 截图逐像素采样实测）。浅色主题 bg_hover 恰是
/// 同族深一档的 crust 位；深色主题 bg_hover 是 hover 偏亮（方向反），
/// 改用 bg_panel（比 base 更低一档，同 Obsidian 深色 crust 方向）。
pub fn md_code_bg(t: &Theme) -> u32 {
    if t.dark { t.bg_panel } else { t.bg_hover }
}

/// Obsidian 引用块底 = `--blockquote-background-color`：AnuPpuccin 定义为
/// `rgba(var(--ctp-crust), 0.5)`——crust 以 50% 叠在页面底（base）上。
/// 浏览器按 alpha=128/255 整数混色并截断：
/// #dce0e8@0.5 over #eff1f5 = rgb(229,232,238) = #e5e8ee（用户截图实测）。
/// 不能用 bg_step 自造色阶：crust 相对 base 蓝通道抬得更快（B-R 6→12），
/// 降明度+渗 accent 永远配不出这个蓝紫调（用户“取不到人家配色”根因）。
pub fn md_quote_bg(t: &Theme) -> u32 {
    let crust = md_code_bg(t);
    let mix = |a: u32, b: u32| -> u32 { (a * 128 + b * 127) / 255 };
    let bg = t.bg;
    (mix((crust >> 16) & 0xff, (bg >> 16) & 0xff) << 16)
        | (mix((crust >> 8) & 0xff, (bg >> 8) & 0xff) << 8)
        | mix(crust & 0xff, bg & 0xff)
}

/// token 分析块 7 大类的固定类别色（系统提示词面板比例长条 + 信息块色点）。
/// 中饱和中亮度：mist/default 浅底与 dark 深底下都可读；与主题 accent 无关
/// （类别色要跨主题稳定，同一类永远同一颜色）。
pub fn bucket_color(b: pi_link::transcript::SystemBucket) -> u32 {
    use pi_link::transcript::SystemBucket::*;
    match b {
        // 蓝：全局提示词（最大头）
        GlobalPrompt => 0x4c7ed9,
        // 青：系统工具
        SystemTools => 0x38a3c4,
        // 紫：技能
        Skills => 0x8e6bc7,
        // 橙：插件
        Plugins => 0xd08b3c,
        // 玫红：MCP
        Mcp => 0xc75b63,
        // 绿：项目提示词
        ProjectPrompt => 0x3d9e6e,
        // 灰：其他
        Other => 0x8a9099,
    }
}

/// 「消息」类别色（composer 用量弹层的分类行专用）：消息 token 不属于系统
/// 提示词 7 大桶（由官方上下文总量反推），但要与桶色同板展示；品红与 7 桶
/// 色相均不相邻。固定值，跨主题不变（同 bucket_color 口径）。
pub const CTX_MESSAGES_COLOR: u32 = 0xc75bc7;

/// danger_hover at alpha `a`（删除确认行 wash 等）。
pub fn danger_alpha(t: &Theme, a: u32) -> u32 {
    (t.danger_hover << 8) | (a & 0xff)
}

/// danger at ~12% alpha (menu hover / confirm row wash).
pub fn danger_wash(t: &Theme) -> u32 {
    (t.danger_hover << 8) | 0x1f
}

/// 窗口控制关闭钮 hover 红（2026-12-04 用户令对齐 ZCode）：**中性红，不走
/// 各主题染色 danger_hover**——该钮语义是 Windows caption 关闭惯例，色值
/// 直译 ZCode styles.css 的 `--color-destructive`（dark = Tailwind red-500
/// 0xef4444 / light = red-600 0xdc2626）。仅 caption 关闭钮用；主题内其它
/// 危险色仍走 danger_hover/danger_alpha/danger_wash。
pub fn wc_danger_hover(t: &Theme) -> u32 {
    if t.dark { 0xef4444 } else { 0xdc2626 }
}

// ---- 代码高亮语法色板（Theme.syntax）--------------------------------
// 7 套有官方出处的主题逐套取官方 token 色（11 槽从完整 token 集收敛）。
// 来源：
// - one-dark / one-light：Zed assets/themes/one/one.json syntax 段
//   （PF 界面色即出自此文件，代码色与界面色同源）
// - latte：Catppuccin 官方 zed 仓库 themes/catppuccin-mauve.json（Latte）
// - nord：Zed nord 扩展 themes/nord.json（Nord Dark）
// - night-owl：官方 sdras/night-owl-vscode-theme tokenColors
// - noctis：官方 liviuschera/noctis themes/noctis.json tokenColors
// - monokai-pro：官方 monokai-pro/zed themes/monokai-pro-ce.json

/// One Dark 语法色（Zed one.json：keyword 紫/string 绿/function 蓝/
/// type 青/number 金/property 红/operator 青，注释冷灰）。
pub const ONE_DARK_SYNTAX: Syntax = Syntax {
    // Atom One Dark 原版（ODP 同源复刻）：fg #ABB2BF、comment #5C6370、keyword #C678DD、
    // string #98C379、number #D19A66、type 金 #E5C07B、function #61AFEF、variable/property 红 #E06C75、
    // operator 青 #56B6C2、punct 随正文
    plain: 0xabb2bf,
    comment: 0x5c6370,
    keyword: 0xc678dd,
    string: 0x98c379,
    number: 0xd19a66,
    ty: 0xe5c07b,
    function: 0x61afef,
    variable: 0xe06c75,
    property: 0xe06c75,
    operator: 0x56b6c2,
    punct: 0xabb2bf,
    // md（Atom base.less）：heading/list = 红、bold = 橙、italic = 紫
    title: 0xe06c75,
    strong: 0xd19a66,
    italic: 0xc678dd,
    marker: 0xe06c75,
};

/// One Light 语法色（Zed one.json：keyword 紫/string 绿/function 蓝/
/// type 青/number 橙金/property 红/operator 青）。
pub const ONE_LIGHT_SYNTAX: Syntax = Syntax {
    // Atom One Light 原版（akamud VS Code 移植同源）：fg #383A42、comment #A0A1A7、keyword 紫 #A626A4、
    // string #50A14F、number #986801、type 金 #C18401、function #4078F2、variable/property 红 #E45649、
    // operator 随正文、punct 随正文
    plain: 0x383a42,
    comment: 0xa0a1a7,
    keyword: 0xa626a4,
    string: 0x50a14f,
    number: 0x986801,
    ty: 0xc18401,
    function: 0x4078f2,
    variable: 0xe45649,
    property: 0xe45649,
    operator: 0x383a42,
    punct: 0x383a42,
    // md（Atom base.less）：heading/list = 红、bold = 橙、italic = 紫
    title: 0xe45649,
    strong: 0x986801,
    italic: 0xa626a4,
    marker: 0xe45649,
};

/// Catppuccin Latte 语法色（官方 zed 仓库：keyword mauve/string green/
/// function blue/type yellow/number peach/operator sky/property lavender）。
pub const LATTE_SYNTAX: Syntax = Syntax {
    plain: 0x4c4f69,    // text
    comment: 0x7c7f93,  // overlay2
    keyword: 0x5f5fab,  // 主题自选雾紫 accent（用户 Obsidian 同源，不用官方 mauve）
    string: 0x40a02b,   // green
    number: 0xfe640b,   // peach
    ty: 0xdf8e1d,       // yellow
    function: 0x1e66f5, // blue
    variable: 0x4c4f69, // text
    property: 0x7287fd, // lavender
    operator: 0x04a5e5, // sky
    punct: 0x7c7f93,    // overlay2
    // md：紫系当纲（雾紫标题/淡紫粗体/mauve 斜体/淡紫列表符），
    // 对齐主题薰衣草身份，不再用 Catppuccin 红系
    title: 0x5f5fab,
    strong: 0x7287fd,
    italic: 0x8839ef,
    marker: 0x7287fd,
};

/// Nord Dark 语法色（Zed nord 扩展：keyword nord9/string nord14/
/// function nord8/type nord7/number nord15/punct nord6）。
pub const NORD_SYNTAX: Syntax = Syntax {
    plain: 0xd8dee9,    // nord4
    comment: 0x4c566a,  // nord3
    keyword: 0x81a1c1,  // nord9
    string: 0xa3be8c,   // nord14
    number: 0xb48ead,   // nord15
    ty: 0x8fbcbb,       // nord7
    function: 0x88c0d0, // nord8
    variable: 0xd8dee9, // nord4
    property: 0x88c0d0, // nord8
    operator: 0x81a1c1, // nord9
    punct: 0xeceff4,    // nord6
    // md：官方 json 无 title/strong/italic，按 Nord 语义取：title nord8 青、
    // strong nord13 金、italic nord7 紫、marker nord9 蓝（官方 marker #ECEFF4
    // 近正文过灰，换成 nord9 保层次）
    title: 0x88c0d0,  // nord8
    strong: 0xebcb8b, // nord13
    italic: 0xb48ead, // nord7
    marker: 0x81a1c1, // nord9
};

/// Night Owl 语法色（官方 tokenColors：keyword 紫/string 杏/
/// function 蓝/type 黄/variable 黄绿/number 橙/operator 青，标点随注释灰）。
pub const NIGHT_OWL_SYNTAX: Syntax = Syntax {
    plain: 0xd6deeb,
    comment: 0x637777,
    keyword: 0xc792ea,
    string: 0xecc48d,
    number: 0xf78c6c,
    ty: 0xffcb8b,
    function: 0x82aaff,
    variable: 0xc5e478,
    property: 0x80cbc4,
    operator: 0x7fdbca,
    punct: 0x637777,
    // md：title/marker #82b1ff、strong #c5e478、italic #c792ea（官方
    // markup.heading/bold/italic 与 beginning.punctuation.definition.list）
    title: 0x82b1ff,
    strong: 0xc5e478,
    italic: 0xc792ea,
    marker: 0x82b1ff,
};

/// Noctis 语法色（官方 tokenColors：keyword 玫红/string 荧绿/
/// function 青蓝/type 青/number 紫/variable 杏金/property 橙红）。
pub const NOCTIS_SYNTAX: Syntax = Syntax {
    plain: 0xb2cacd,
    comment: 0x5b858b,
    keyword: 0xdf769b,
    string: 0x49e9a6,
    number: 0x7060eb,
    ty: 0x49d6e9,
    function: 0x16a3b6,
    variable: 0xe4b781,
    property: 0xd67e5c,
    operator: 0xb2cacd,
    punct: 0xb2cacd,
    // md：官方无 fg（继承正文，单一），按主题身份色当纲（同 Night Owl/Nord 配方）：
    // title/marker = 亮青 #49d6e9（UI accent #009999 同族提亮）、strong #e4b781 金、
    // italic #df769b 粉——与 One Dark 的红/橙系拉开，避免撞色
    title: 0x49d6e9,
    strong: 0xe4b781,
    italic: 0xdf769b,
    marker: 0x49d6e9,
};

/// Monokai Pro 语法色（官方 monokai-pro/zed：keyword 红/string 黄/
/// function 绿/type 青/number 紫/operator 红，标点 base6 灰）。
pub const MONOKAI_PRO_SYNTAX: Syntax = Syntax {
    plain: 0xfcfcfa,
    comment: 0x727072,
    keyword: 0xff6188,
    string: 0xffd866,
    number: 0xab9df2,
    ty: 0x78dce8,
    function: 0xa9dc76,
    variable: 0xfcfcfa,
    property: 0xfcfcfa,
    operator: 0xff6188,
    punct: 0x939293,
    // md：title #ffd866 金、marker #ff6188 粉；strong/italic 官方无 fg（继承
    // 正文，单一），按 Monokai 自家色系补：strong #ab9df2 紫、italic #78dce8 青
    title: 0xffd866,
    strong: 0xab9df2,
    italic: 0x78dce8,
    marker: 0xff6188,
};

/// 自研浅色主题（mist/rose/kitchen）过渡期兜底盘 = One Light 官方值
/// （三家现已配专属盘，此盘仅作后续新主题的临时默认，待用户选定后替换）
/// （彩色足够，替换掉原先近乎无色的 InspiredGitHub）。
/// 【待用户定夺】最终默认浅色盘选定后整体替换此处。
/// 临时兜底（自研主题共用），值暂随 One Light 原版；等用户选定专属默认浅色盘后替换
#[allow(dead_code)]
pub const DEFAULT_LIGHT_SYNTAX: Syntax = Syntax {
    plain: 0x383a42,
    comment: 0xa0a1a7,
    keyword: 0xa626a4,
    string: 0x50a14f,
    number: 0x986801,
    ty: 0xc18401,
    function: 0x4078f2,
    variable: 0xe45649,
    property: 0xe45649,
    operator: 0x383a42,
    punct: 0x383a42,
    title: 0xe45649,
    strong: 0x986801,
    italic: 0xa626a4,
    marker: 0xe45649,
};

/// 雾青语法色（松绿当纲 + 雾蓝青辅助的冷调，一点琥珀提暖）。
pub const MIST_SYNTAX: Syntax = Syntax {
    plain: 0x202e2b,    // text
    comment: 0x8a9d95,  // text_soft 雾灰绿
    keyword: 0x1e6559,  // accent 松绿
    string: 0x3f7d5c,   // 苔绿
    number: 0xa85f1e,   // 琥珀（冷调中一点暖）
    ty: 0x2b7a8c,       // 雾青
    function: 0x3673a5, // 雾蓝
    variable: 0x202e2b, // text
    property: 0x4a8a7c, // 浅松绿
    operator: 0x2b7a8c, // 雾青
    punct: 0x6b7f77,    // 雾灰绿
    // md：title/marker 松绿、strong 雾蓝、italic 雾青
    title: 0x1e6559,
    strong: 0x3673a5,
    italic: 0x2b7a8c,
    marker: 0x1e6559,
};

/// 秋叶语法色（手稿批注风：墨棕正文 + 校对红当纲 + 秋叶暖色辅助）。
pub const KITCHEN_SYNTAX: Syntax = Syntax {
    plain: 0x241c14,    // --ink 墨黑棕
    comment: 0x7a6a57,  // --mute 淡墨
    keyword: 0xb8402d,  // --red 校对红（红笔批注）
    string: 0x4a6741,   // 秋叶深绿（手写绿墨）
    number: 0x8c5e2a,   // 赭石
    ty: 0xa8683a,       // 落叶赭黄
    function: 0x2f5d73, // 钢笔靛青
    variable: 0x241c14, // 墨
    property: 0x9c3425, // 深朱红
    operator: 0x2f5d73, // 靛青
    punct: 0x5f5142,    // 暖灰棕
    // md：title/marker 校对红、strong 赭黄、italic 靛青
    title: 0xb8402d,
    strong: 0xa8683a,
    italic: 0x2f5d73,
    marker: 0xb8402d,
};

/// 蔷薇语法色（玫瑰红紫当纲 + 紫藤/蜜棕/蓝灰辅助的暖粉调）。
pub const ROSE_SYNTAX: Syntax = Syntax {
    plain: 0x34282e,    // text
    comment: 0x9a8490,  // text_soft 暖灰粉
    keyword: 0x914360,  // accent 玫瑰红紫
    string: 0x7d5ba6,   // 紫藤
    number: 0xb85c46,   // 砖红
    ty: 0xa56a3c,       // 蜜棕
    function: 0x52688e, // 蓝灰（冷补）
    variable: 0x34282e, // text
    property: 0x76324d, // accent_hover 酒红
    operator: 0x52688e, // 蓝灰
    punct: 0x8a7580,    // 暖灰粉
    // md：title/marker 玫瑰、strong 酒红、italic 紫藤
    title: 0x914360,
    strong: 0x76324d,
    italic: 0x7d5ba6,
    marker: 0x914360,
};

/// `[data-theme="mist"]` — the default pi-web look.
pub const MIST: Theme = Theme {
    dark: false,
    bg: 0xf4f8f7,
    bg_panel: 0xe9f0ee,
    bg_hover: 0xe0eae7,
    bg_selected: 0xd7e4df,
    border: 0xafc4ba,
    text: 0x202e2b,
    text_muted: 0x455f56,
    text_dim: 0x52685f,
    text_soft: 0x8a9d95,
    text_faint: 0xa3b0aa,
    accent: 0x1e6559,
    accent_hover: 0x174f46,
    accent_contrast: 0xffffff,
    user_bg: 0xe0efeb,
    assistant_bg: 0xf4f8f7,
    tool_bg: 0xecf3f0,
    bg_subtle: 0x1841320a, // rgba(24,65,50,0.04)
    chrome: 0xdfe9e5,
    nav: 0xeef4f1,
    danger: 0xc25460,
    danger_hover: 0xd8626a,
    syntax: MIST_SYNTAX,
};

/// MiMo-V2.6-Pro 014「Kitchen Notebook」——奶油纸凸版食谱夹：纸底/栏线/
/// 校对红直接取 014 页面的 CSS 变量（--paper/--rule/--red/--mute），
/// 中间阶按 mist 的语义梯度插值（校准基准见文件头）。
pub const KITCHEN: Theme = Theme {
    dark: false,
    bg: 0xfbf5e9,       // --paper 奶油纸底
    bg_panel: 0xf4ead8, // --paper2 次级纸面
    bg_hover: 0xf0e4cc,
    bg_selected: 0xe8dab9,
    border: 0xd8cbb4, // --rule 栏线
    text: 0x241c14,   // --ink 墨黑棕
    text_muted: 0x4f4232,
    text_dim: 0x6b5c48,
    text_soft: 0x7a6a57, // --mute
    text_faint: 0x9b8d78,
    accent: 0xb8402d, // --red 校对红（014 唯一强调色）
    accent_hover: 0x9c3425,
    accent_contrast: 0xffffff,
    user_bg: 0xf4ead8,
    assistant_bg: 0xfbf5e9,
    tool_bg: 0xf2e7d3,
    bg_subtle: 0x241c140a, // rgba(36,28,20,0.04)
    chrome: 0xf0e5d0,
    nav: 0xfdf8ef,
    danger: 0xa5342a,
    danger_hover: 0xc85a44,
    syntax: KITCHEN_SYNTAX,
};

/// Catppuccin Latte（紫罗兰，移植自 Obsidian 主题 AnuPpuccin 的浅色底子）。
/// 中性灰阶原样取 Catppuccin Latte 官方色板——灰白底带 220° 蓝紫相（不是
/// 纯灰），12 档灰阶均匀，正文对底 7.06:1（WCAG AAA）。强调色取用户
/// Obsidian 自选 accent #5F5FAB（雾紫罗兰，链接对底 5.00:1、白字压底 5.66:1）。
/// 语义校准：user_bg = base 掺 10% accent；accent_hover 浅色系惯例加深
/// （hsl L52→42）；nav 取 base/mantle 之间（比 bg 略深 ~2%，对齐 mist 口径）。
pub const LATTE: Theme = Theme {
    dark: false,
    bg: 0xeff1f5,          // base
    bg_panel: 0xe6e9ef,    // mantle
    bg_hover: 0xdce0e8,    // crust
    bg_selected: 0xccd0da, // surface0
    border: 0xbcc0cc,      // surface1
    text: 0x4c4f69,        // text（subtext 系原色）
    text_muted: 0x5c5f77,  // subtext1
    text_dim: 0x6c6f85,    // subtext0
    text_soft: 0x8c8fa1,   // overlay1（跳过 overlay2，拉开与 dim 的档距）
    text_faint: 0x9ca0b0,  // overlay0
    accent: 0x5f5fab,      // 用户 Obsidian 自选 accent（雾紫罗兰）
    accent_hover: 0x4a4a8c,
    accent_contrast: 0xffffff,
    user_bg: 0xe1e2ee, // base + 10% accent（用户消息块淡紫）
    assistant_bg: 0xeff1f5,
    tool_bg: 0xe6e9ef, // mantle（bg 深 ~3%）
    bg_subtle: 0x0000000a,
    chrome: 0xdce0e8,       // crust（topbar/statusbar 比 panel 深）
    nav: 0xe9ecf2,          // base↔mantle 插值
    danger: 0xd20f39,       // Latte red
    danger_hover: 0xe64553, // Latte maroon（同向提亮）
    syntax: LATTE_SYNTAX,
};

/// `[data-theme="rose"]`
pub const ROSE: Theme = Theme {
    dark: false,
    bg: 0xfcf7f8,
    bg_panel: 0xf3edef,
    bg_hover: 0xeee3e7,
    bg_selected: 0xe8dce1,
    border: 0xcdb5bf,
    text: 0x34282e,
    text_muted: 0x65505a,
    text_dim: 0x705b65,
    text_soft: 0x9a8490,
    text_faint: 0xb0a0aa,
    accent: 0x914360,
    accent_hover: 0x76324d,
    accent_contrast: 0xffffff,
    user_bg: 0xf3e4eb,
    assistant_bg: 0xfcf7f8,
    tool_bg: 0xf7eef2,
    bg_subtle: 0x0000000a,
    chrome: 0xecdfe5,
    nav: 0xf8f0f3,
    danger: 0xb5485c,
    danger_hover: 0xc95d6f,
    syntax: ROSE_SYNTAX,
};

pub const ALL: &[(&str, Theme)] = &[
    ("kitchen", KITCHEN),
    ("mist", MIST),
    ("rose", ROSE),
    ("latte", LATTE),
    ("one-light", ONE_LIGHT),
    ("monokai-pro", MONOKAI_PRO),
    ("noctis", NOCTIS),
    ("night-owl", NIGHT_OWL),
    ("nord-dark", NORD_DARK),
    ("one-dark", ONE_DARK),
];

/// ZED "One Dark" — ported from `zed/crates/theme/src/fallback_themes.rs`
/// `zed_default_dark()` (the compile-time fallback family), HSLA -> RGB8.
/// One Light / nord port from the shipped JSONs in `assets/themes/`
/// (see gen_themes.py); translucent zed colors bake over the surface color.
/// 语义校准：border 提亮到 bg 之上（pi-web 分隔线语义）、text 阶梯拉开。
pub const ONE_DARK: Theme = Theme {
    dark: true,
    bg: 0x22252b,          // background hsla(215,12%,15%)
    bg_panel: 0x282c33,    // editor/toolbar hsla(220,12%,18%)
    bg_hover: 0x343843,    // element_hover 提亮收敛（原 3c404c 过亮）
    bg_selected: 0x3b3f4a, // element_selected hsla(224,11.3%,26.1%)
    border: 0x353a45,      // 亮于 bg（原 1b1d23 更暗 → 分隔线不可见）
    text: 0xd7dadf,        // text hsla(221,11%,86%)
    text_muted: 0x9ea4af,  // 相对 bg 对比 ~65%（原 6d737e 与 text 差距过大）
    text_dim: 0x828996,
    text_soft: 0x767d8a,
    text_faint: 0x6b7280,
    accent: 0x6189eb,       // text_accent blue hsla(222.6,77.5%,65.1%)
    accent_hover: 0x7ba0f0, // 深色系 hover 提亮
    accent_contrast: 0xffffff,
    user_bg: 0x2f333d,      // element_background hsla(223,13%,21%)
    assistant_bg: 0x262931, // elevated_surface hsla(225,12%,17%)
    tool_bg: 0x2a2e36,      // bg +~3% 亮（工具卡/代码块底）
    bg_subtle: 0xffffff14,
    chrome: 0x23262c,
    nav: 0x2b2f36,
    danger: 0xdf5561,
    danger_hover: 0xe0666f,
    syntax: ONE_DARK_SYNTAX,
};

/// ZED 'One Light' — ported from zed assets/themes/one/one.json.
/// 语义校准：tool_bg 回到 bg+3% 深（原 = bg_selected 过深）。
pub const ONE_LIGHT: Theme = Theme {
    dark: false,
    bg: 0xfafafa,
    bg_panel: 0xf0f0f1,
    bg_hover: 0xdfdfe0,
    bg_selected: 0xd8d8da,
    border: 0xcfcfd1,
    text: 0x242529,
    text_muted: 0x58585a,
    text_dim: 0x7e8086,
    text_soft: 0x8e9096,
    text_faint: 0xa8aab0,
    accent: 0x5c78e2,
    accent_hover: 0x4a63c4, // 浅色系 hover 加深（原 c4daf6 反向变浅）
    accent_contrast: 0xffffff,
    user_bg: 0xf0f0f1,
    assistant_bg: 0xfafafa,
    tool_bg: 0xf0f0f1,
    bg_subtle: 0x0000000a,
    chrome: 0xe9e9eb,
    nav: 0xf4f4f5,
    danger: 0xc2545c,
    danger_hover: 0xd86570,
    syntax: ONE_LIGHT_SYNTAX,
};

/// ZED 'Nord Dark' — ported from Zed nord extension nord.json.
/// 语义校准：bg_selected 降饱和（原 6c99a6 过艳）、text 阶梯拉开。
pub const NORD_DARK: Theme = Theme {
    dark: true,
    bg: 0x2e3440,
    bg_panel: 0x333a48,
    bg_hover: 0x3f4a5c,
    bg_selected: 0x4d5a72,
    border: 0x3f4859,
    text: 0xeceff4,
    text_muted: 0xbac5d5,
    text_dim: 0x9ba7bb,
    text_soft: 0x8b95a6,
    text_faint: 0x7e8aa0,
    accent: 0x88c0d0,
    accent_hover: 0xa3d4e2, // 深色系 hover 提亮
    accent_contrast: 0x2e3440,
    user_bg: 0x3b4252,
    assistant_bg: 0x2e3440,
    tool_bg: 0x353d4d,
    bg_subtle: 0xffffff14,
    chrome: 0x2a313d,
    nav: 0x343c4a,
    danger: 0xd06a75,
    danger_hover: 0xd97b85,
    syntax: NORD_SYNTAX,
};

/// Pine Forest Green (Dark) — ported from VS Code 扩展 felix-tjernberg.
/// pine-forest-green（MIT，源 JSON 归档 assets/themes/pine-forest-green/）。
/// 【2025-11 隐藏】从 `ALL` 摘除（用户换用 noctis），常量保留可随时回归。
/// 单色系墨绿：底色 08190a 近黑松林绿，正文/灰阶全是白色/绿色半透明层
/// 按底色合成的实色（ffffffa1→a4aaa4 等）；唯一强调色 = 松针绿，原版
/// 2ecc40 微调降亮度/饱和到 29a83c（近黑底上防刺眼，用户实测反馈）。
/// 语义校准：原主题 frameless 无实体描边 → border 取 focusBorder 合成色
/// 124718；danger 系单色主题里没有 → 新增珊瑚红（语义必需）；accent_hover
/// 按深色系惯例提亮。
#[allow(dead_code)] // 隐藏保留：从 ALL 摘除但常量随时可回归注册表
pub const PINE_FOREST: Theme = Theme {
    dark: true,
    bg: 0x08190a,           // editor.background 墨绿近黑
    bg_panel: 0x0b1f0d,     // 校准: bg 微亮（原主题全平面）
    bg_hover: 0x0b280e,     // list.hoverBackground #0e38137a 合成
    bg_selected: 0x165c1e,  // list.activeSelection #2ecc4060 合成（标志绿块）
    border: 0x124718,       // focusBorder #2ecc4042 合成（描边校准）
    text: 0xa4aaa4,         // editor.foreground #ffffffa1 合成
    text_muted: 0x929a93,   // sideBar.foreground #ffffff90 合成
    text_dim: 0x878888,     // foreground #bebebeb3 合成
    text_soft: 0x5c675d,    // statusBar.foreground #ffffff58 合成
    text_faint: 0x465247,   // 校准: ~25% 白合成
    accent: 0x29a83c,       // 松针绿（原 2ecc40，微调防刺眼）
    accent_hover: 0x3ec251, // 同步微调后的 hover 提亮
    accent_contrast: 0x08190a,
    user_bg: 0x103d15, // 校准: 20% 松针绿合成（用户消息块）
    assistant_bg: 0x08190a,
    tool_bg: 0x0a1e0c, // 校准: bg +~3% 亮
    bg_subtle: 0xffffff14,
    chrome: 0x061308, // 校准: 比 bg 略深（原主题 status/title = bg）
    nav: 0x0c220f,
    danger: 0xcf6a5f, // 校准新增: 单色主题无红，语义必需
    danger_hover: 0xe08378,
    syntax: ONE_DARK_SYNTAX, // 隐藏主题随手配（重启用时再单独调）
};

/// Night Owl (Dark) — ported from VS Code 扩展 sdras/night-owl-vscode-theme
/// （MIT，源 JSON 归档 assets/themes/night-owl/）。深夜蓝 `#011627` 底 +
/// 前景 `#d6deeb`，强调色取标志蓝 #82AAFF（常量/函数/terminal blue），
/// accent_contrast 按深色系惯例压底色（蓝底上深字 7.98:1，白字仅 2.3:1）。
/// 语义校准：原主题工作台近乎全平面（sideBar/titleBar/statusBar = bg）→
/// panel/nav/tool_bg 按 mist 梯度校准；bg_hover 取 input.background
/// #0b253a，bg_selected 取 list.activeSelectionBackground #234d708c 按 bg
/// 合成 #14344f；border 取 contrastBorder #122d42（原 focusBorder 同值）；
/// text 阶梯全取原色（sideBar/lineNumber/git-ignored 前景三档）；user_bg
/// 取 editor.selectionBackground #1d3b53 原值（蓝系浮层，亮度恰好压过
/// bg_selected 一档；首版用紫按钮 #7e57c25a 按 bg 合成 #2d2d5e，实测
/// 饱和紫块与整屏深蓝不搭，已废）；danger 用 errorForeground
/// #EF5350 原值（对比度与 one-dark danger 相当，无需再软化）。
pub const NIGHT_OWL: Theme = Theme {
    dark: true,
    bg: 0x011627,           // editor.background 深夜蓝
    bg_panel: 0x021d33,     // 校准: bg 微亮（原工作台全平面）
    bg_hover: 0x0b253a,     // input.background
    bg_selected: 0x14344f,  // list.activeSelectionBackground #234d708c 合成
    border: 0x122d42,       // contrastBorder / focusBorder
    text: 0xd6deeb,         // editor.foreground
    text_muted: 0x89a4bb,   // sideBar.foreground
    text_dim: 0x5f7e97,     // statusBar/activityBar.foreground
    text_soft: 0x4b6479,    // editorLineNumber.foreground
    text_faint: 0x395a75,   // gitDecoration.ignoredResourceForeground
    accent: 0x82aaff,       // 标志蓝（constant/function/terminal blue）
    accent_hover: 0x9dbaff, // 深色系 hover 提亮
    accent_contrast: 0x011627,
    user_bg: 0x1d3b53, // editor.selectionBackground 原值
    assistant_bg: 0x011627,
    tool_bg: 0x031f36, // 校准: bg +~3% 亮（工具卡/代码块底）
    bg_subtle: 0xffffff14,
    chrome: 0x010e1a, // titleBar.inactiveBackground（比 bg 略深）
    nav: 0x02203a,    // 校准: panel 微亮
    danger: 0xef5350, // errorForeground 原值
    danger_hover: 0xf26b65,
    syntax: NIGHT_OWL_SYNTAX,
};

/// Noctis (Dark) — ported from VS Code 扩展 liviuschera/noctis 主变体
/// （MIT，源 JSON 归档 assets/themes/noctis/）。冷青黑 `#052529` 底 +
/// teal 强调 `#009999`（button），前景 `#b2cacd`（名不译，如 Night Owl）。
/// 语义直取：bg_hover = list.hoverBackground #0b515b、bg_selected =
/// list.activeSelectionBackground #0e6671（递进达标）、border =
/// focusBorder #073940（原主题未设 contrastBorder）、tool_bg =
/// statusBarItem.hoverBackground #062e32；text 阶梯全取原值（soft/faint
/// 对调：原作 git-ignored #5b858b 亮于 lineNumber #4e6b6e，PF 阶梯要求
/// soft>faint，故 soft=comment、faint=lineNumber；首版把 #5b858b 压暗成
/// 0x3a5054 当 faint，对 bg_hover 近似同色致三点钮隐形，已废）；accent_contrast 按深色系惯例压底色
/// （teal 上深字 4.62:1，主题原白字 #ebfdff 仅 3.49:1）；user_bg 取
/// editor.lineHighlightBackground #083d44 原值（teal 浮层；首版用暖杏
/// wordHighlight 合成 #32423b，实测似橄榄绿泥与冷青整屏不搭，已废）。
pub const NOCTIS: Theme = Theme {
    dark: true,
    bg: 0x052529,           // editor.background 冷青黑
    bg_panel: 0x041d20,     // sideBar/titleBar/statusBar.background（比 bg 深一档）
    bg_hover: 0x0b515b,     // list.hoverBackground
    bg_selected: 0x0e6671,  // list.activeSelectionBackground
    border: 0x073940,       // focusBorder / editorWidget.background
    text: 0xb2cacd,         // editor.foreground
    text_muted: 0xa5b5b5,   // sideBar.foreground
    text_dim: 0x87a7ab,     // input.placeholderForeground
    text_soft: 0x5b858b,    // comment 原值（与 faint 对调，见文档注释）
    text_faint: 0x4e6b6e,   // editorLineNumber.foreground 原值
    accent: 0x009999,       // button.background #099
    accent_hover: 0x00cccc, // button.hoverBackground #0cc
    accent_contrast: 0x052529,
    user_bg: 0x083d44, // editor.lineHighlightBackground（teal 浮层，原值）
    assistant_bg: 0x052529,
    tool_bg: 0x062e32, // statusBarItem.hoverBackground / tabsBackground
    bg_subtle: 0xffffff14,
    chrome: 0x020c0e, // statusBarItem.prominentBackground（比 panel 深）
    nav: 0x052b31,    // 校准: bg 微亮（左 dock 与内容区区分）
    danger: 0xe34e1c, // errorForeground 原值
    danger_hover: 0xf0663a,
    syntax: NOCTIS_SYNTAX,
};

/// Monokai Pro (Dark) — ported from monokai.pro 官方扩展公开色板；仅取
/// 色值（社区移植交叉核对：alacritty wiki / subtheme-dev yaml / helix
/// monokai_pro.toml，见 assets/themes/monokai-pro/PALETTE.md），不复制
/// 任何专有文件；名不译。base 阶梯 #19181a/#221f22/#2d2a2e/#403e41/
/// #5b595c/#727072/#939293 + 主色 #ff6188/#fc9867/#ffd866/#a9dc76/
/// #78dce8/#ab9df2，fg #fcfcfa。语义映射：panel=base1、chrome=base0、
/// hover=#363537、tool=当前行 #3a383c、selected/border=base3（递进预验
/// 达标）；text 阶梯 fg/activityBar/base6/comment/base4 全取原值；accent
/// 取标志黄 #ffd866（黄上深字 10.3:1）；user_bg 取 selection #423f46
/// 原值（tontinton/maki；首版用主红 #ff6188 @20% 合成 #573540，实测
/// 泥感枣红与 base 灰阶不搭，已废）；danger=主红 4.94:1。
pub const MONOKAI_PRO: Theme = Theme {
    dark: true,
    bg: 0x2d2a2e,           // base2 editor.background
    bg_panel: 0x221f22,     // base1 sideBar/tab bar
    bg_hover: 0x363537,     // list hover（官方 button.secondaryBackground 系）
    bg_selected: 0x403e41,  // base3 list.activeSelection
    border: 0x403e41,       // base3（原主题工作台近平面，取最近亮档）
    text: 0xfcfcfa,         // foreground
    text_muted: 0xbab6c0,   // activityBar/sideBar foreground
    text_dim: 0x939293,     // base6
    text_soft: 0x727072,    // base5 comment
    text_faint: 0x5b595c,   // base4
    accent: 0xffd866,       // 标志黄（monokai.pro 站点级标识色）
    accent_hover: 0xffe28c, // 深色系 hover 提亮
    accent_contrast: 0x2d2a2e,
    user_bg: 0x423f46, // selection 原值（tontinton/maki monokai_pro.toml）
    assistant_bg: 0x2d2a2e,
    tool_bg: 0x3a383c, // 当前行/浮层面
    bg_subtle: 0xffffff14,
    chrome: 0x19181a, // base0 titleBar 最深档
    nav: 0x323035,    // 校准: bg 微亮（左 dock 与内容区区分）
    danger: 0xff6188, // 主红
    danger_hover: 0xff7ba0,
    syntax: MONOKAI_PRO_SYNTAX,
};

/// Active theme index; the UI re-reads it every render so a switch repaints
/// everything. `PI_FLASH_THEME=<name>` overrides the persisted choice for dev.
static THEME_IX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Apply a theme by name; false when the name is unknown —— 未知名一律
/// 回退到注册表第一个主题（持久化配置里被删除/拼错的主题名不留半悬状态）。
pub fn set_by_name(name: &str) -> bool {
    if let Some(ix) = ALL.iter().position(|(n, _)| *n == name) {
        THEME_IX.store(ix, std::sync::atomic::Ordering::Relaxed);
        true
    } else {
        THEME_IX.store(0, std::sync::atomic::Ordering::Relaxed);
        false
    }
}

pub fn theme_name() -> &'static str {
    ALL[THEME_IX.load(std::sync::atomic::Ordering::Relaxed)].0
}

pub fn theme() -> &'static Theme {
    &ALL[THEME_IX.load(std::sync::atomic::Ordering::Relaxed)].1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gpui::rgba 是 0xRRGGBBAA（alpha 低字节）——v56 曾写反成 AARRGGBB
    /// 导致通道错位（工具卡藏青/参数区纯黄，用户实测发现）。
    #[test]
    fn rgba_a_layout_is_rrggbbaa() {
        assert_eq!(rgba_a(0x22c55e, 0.25), 0x22c55e40);
        assert_eq!(rgba_a(0xf87171, 0.45), 0xf8717173);
        assert_eq!(rgba_a(0x3b82f6, 0.2), 0x3b82f633);
        // bg_subtle 是全仓库唯一 8 位 RRGGBBAA 主题色，必须走 rgba() 不能
        // 走 rgb()（rgb 跳首字节，0xffffff14 会读成 #ffff14 纯黄）
        // 深色主题 bg_subtle=0xffffff14 → 白 8% alpha（而非 rgb() 误读的 #ffff14）
        let subtle = gpui::rgba(0xffffff14);
        assert!((subtle.r - 1.0).abs() < 1e-3);
        assert!((subtle.g - 1.0).abs() < 1e-3);
        assert!((subtle.b - 1.0).abs() < 1e-3);
        assert!((subtle.a - 0.0784).abs() < 1e-3);
    }

    #[test]
    fn md_block_bg_matches_obsidian_anuppuccin_latte() {
        // 用户 Obsidian 截图逐像素采样：代码块 #dce0e8、引用块 #e5e8ee
        assert_eq!(md_code_bg(&LATTE), 0xdce0e8);
        assert_eq!(md_quote_bg(&LATTE), 0xe5e8ee);
    }

    #[test]
    fn switch_roundtrip_and_reject() {
        assert!(set_by_name("rose"));
        assert_eq!(theme_name(), "rose");
        assert_eq!(theme().bg, ROSE.bg);
        assert!(set_by_name("mist"));
        assert_eq!(theme_name(), "mist");
        // 未知/已删除主题名 → 回退到注册表第一个（不留半悬状态）
        assert!(!set_by_name("nope"));
        assert_eq!(theme_name(), ALL[0].0);
        assert_eq!(theme().bg, ALL[0].1.bg);
        assert!(set_by_name("mist"));
        assert_eq!(theme_name(), "mist");
        // all built-in themes have complete palettes (v54 layers incl.)
        for (name, t) in ALL {
            assert!(t.accent != 0, "{name} missing accent");
            assert!(t.border != 0, "{name} missing border");
            assert!(t.chrome != 0, "{name} missing chrome");
            assert!(t.nav != 0, "{name} missing nav");
            assert!(t.danger != 0, "{name} missing danger");
        }
    }

    /// 代码语法色板完整性：所有主题 15 槽全部非零（Theme.syntax 对齐
    /// Zed 后随主题成对切换，漏槽会在渲染时变色全黑/全白）。
    #[test]
    fn syntax_palettes_complete_for_all_themes() {
        for (name, t) in ALL {
            let s = t.syntax;
            let slots = [
                ("plain", s.plain),
                ("comment", s.comment),
                ("keyword", s.keyword),
                ("string", s.string),
                ("number", s.number),
                ("ty", s.ty),
                ("function", s.function),
                ("variable", s.variable),
                ("property", s.property),
                ("operator", s.operator),
                ("punct", s.punct),
                ("title", s.title),
                ("strong", s.strong),
                ("italic", s.italic),
                ("marker", s.marker),
            ];
            for (slot, v) in slots {
                assert!(v != 0, "{name}: syntax.{slot} missing");
            }
            // md 结构槽必须与正文异色（缺槽/继承正文的主题按自家色系补齐，
            // 否则 md 文档层次单一）
            for (slot, v) in [
                ("title", s.title),
                ("strong", s.strong),
                ("italic", s.italic),
                ("marker", s.marker),
            ] {
                assert!(v != s.plain, "{name}: syntax.{slot} must differ from plain");
            }
        }
    }

    /// 主题一致性不变量（所有主题相对 bg 的方向必须一致）：
    /// 浅色系 border/tool_bg/hover/selected 深于 bg；深色系亮于 bg；
    /// text 阶梯对比度相对 bg 单调递减。
    #[test]
    fn semantic_ladder_holds_for_all_themes() {
        fn lum(c: u32) -> f32 {
            let ch = |s: u32| -> f32 {
                let v = (s & 0xff) as f32 / 255.;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c >> 16) + 0.7152 * ch(c >> 8) + 0.0722 * ch(c)
        }
        for (name, t) in ALL {
            let dark = t.dark;
            let deeper = |x: u32| {
                if dark {
                    lum(x) > lum(t.bg)
                } else {
                    lum(x) < lum(t.bg)
                }
            };
            assert!(deeper(t.border), "{name}: border must contrast against bg");
            assert!(deeper(t.tool_bg), "{name}: tool_bg off-baseline vs bg");
            assert!(deeper(t.bg_hover), "{name}: bg_hover off-baseline vs bg");
            assert!(
                deeper(t.bg_selected),
                "{name}: bg_selected off-baseline vs bg"
            );
            // hover → selected 亮度递进（选中更显）
            let dh = (lum(t.bg) - lum(t.bg_hover)).abs();
            let ds = (lum(t.bg) - lum(t.bg_selected)).abs();
            assert!(
                ds > dh,
                "{name}: selected must differ from bg more than hover"
            );
            // text 阶梯：对比度单调递减
            let base = lum(t.bg);
            let dist = |c: u32| (lum(c) - base).abs();
            let (lt, lm, ld, lsoft, lfaint) = (
                dist(t.text),
                dist(t.text_muted),
                dist(t.text_dim),
                dist(t.text_soft),
                dist(t.text_faint),
            );
            assert!(lt > lm, "{name}: text vs muted");
            assert!(lm > ld, "{name}: muted vs dim");
            assert!(ld >= lsoft, "{name}: dim vs soft");
            assert!(lsoft > lfaint, "{name}: soft vs faint");
        }
    }
}
