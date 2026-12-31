//! UI 组件规范令牌 —— `docs/UI设计/UI组件规范.md` §1–§5 的唯一代码落点。
//!
//! 规则：界面上的一切 高度/内边距/间距/图标/圆角 必须取自这里的常量；
//! 规范外的尺寸视为 bug。改值先改规范再改这里（下方单测锁定全部数值，
//! 意外改动会编译失败）。色板不在本文件——见 `crate::appearance::theme`。
//!
//! P2 起各控件逐模块改为引用这里的常量；在那之前整表允许暂未被消费。
#![allow(dead_code)]

/// §1 间距（px）：2px 半步进，≥12 走 4 的倍数；禁止 5/7/9/11 及 .5 步进。
pub mod space {
    pub const SP1: f32 = 2.;
    pub const SP2: f32 = 4.;
    pub const SP3: f32 = 6.;
    pub const SP4: f32 = 8.;
    pub const SP5: f32 = 10.;
    pub const SP6: f32 = 12.;
    pub const SP7: f32 = 16.;
    pub const SP8: f32 = 20.;
    pub const SP9: f32 = 24.;
    pub const SP10: f32 = 32.;
}

/// §3 图标六档（px）。菜单/列表行/按钮内默认 SM。
pub mod icon {
    pub const INDICATOR: f32 = 10.;
    pub const XS: f32 = 12.;
    pub const SM: f32 = 14.;
    pub const MD: f32 = 16.;
    pub const LG: f32 = 18.;
    /// 窄幅图形光学补偿档（2026-12-09 用户令）：lucide plug 墨迹仅
    /// ~10/24 宽，LG 档下仍比满幅邻项窄；导航行等 20 盒才等重，但
    /// 33 高行内偏高——设置导航 plug 实测定 LG，本档暂无在用用例
    pub const XL: f32 = 20.;
    /// 卡片「已启用/已安装」✓——语义特例，全局唯一尺寸无第二档；
    /// 下拉/菜单行选中勾不归它（归各通用档），不得挪用
    pub const CHECK_CARD: f32 = 24.;
}

/// §4 圆角（px）。同语义同值：5=行内小件（R_INLINE），8=菜单壳/列表行，
/// 10=弹窗，12=大卡。
pub mod radius {
    pub const XS: f32 = 3.;
    /// 行内小件档（规范 R_INLINE）：被塞进行里的小散件——行内小图标钮、
    /// 菜单行、键帽、状态项等（「能点的散件走 CTRL 6，行内容器走 5」）。
    pub const INLINE: f32 = 5.;
    pub const CTRL: f32 = 6.;
    pub const CARD: f32 = 8.;
    pub const MODAL: f32 = 10.;
    pub const SHEET: f32 = 12.;
}

/// §10.8 编辑器状态栏浮层（023 fileView，Obsidian 同款；§10.8 豁免表
/// 登记——用户定夺尺寸 2026-12-08 四改：高 40 / 宽随内容（两侧 padding
/// 20）/ 圆角 15 只在远离窗缘的外上角一个，贴窗缘（贴底 + 贴侧）的
/// 三个角全方）。
pub mod editor_statusbar {
    pub const H: f32 = 40.;
    pub const R: f32 = 15.;
    pub const PAD: f32 = 20.;
}

/// §5.1 文字按钮三档（高 / 水平 padding，px；字号 ui(11)/ui(12)/ui(12)）。
pub mod btn {
    pub const SM_H: f32 = 24.;
    pub const SM_PX: f32 = 8.;
    pub const MD_H: f32 = 28.;
    pub const MD_PX: f32 = 12.;
    pub const LG_H: f32 = 32.;
    pub const LG_PX: f32 = 14.;
}

/// §5.2 图标按钮三档（方形槽 px；无边框、圆角 INLINE、hover bg_hover）。
/// 内图标配对见规范表：IB_MD/LG → icon::MD/LG；IB_SM 行尾动作钮口径
/// （046 任务/子代理列表行，2026-11-22）内图标走 icon::MD，见
/// `ui/kit/button.rs::icon_btn`。
pub mod ib {
    pub const SM: f32 = 22.;
    pub const MD: f32 = 28.;
    pub const LG: f32 = 32.;
}

/// §5.3 开关两档（2026-10-09 定夺 28×16 为默认档；存量 32×18 收敛于此）。
pub mod switch {
    pub const MD_W: f32 = 28.;
    pub const MD_H: f32 = 16.;
    pub const MD_KNOB: f32 = 10.;
    pub const MD_ON_ML: f32 = 14.;
    pub const MD_OFF_ML: f32 = 2.;
    pub const SM_W: f32 = 24.;
    pub const SM_H: f32 = 14.;
    pub const SM_KNOB: f32 = 8.;
    pub const SM_ON_ML: f32 = 10.;
    pub const SM_OFF_ML: f32 = 2.;
    /// 部分选中（Mixed）：轨道用 accent 减淡铺底，knob 停在「开」位。
    /// 组头「全选组」与模型页整商开关同口径——只要有一项启用就算亮，
    /// 「全部 vs 部分」由轨道浓度 + 旁边的 {enabled}/{total} 计数区分。
    pub const MD_MIXED_ALPHA: f32 = 0.45;
}

/// §5.4 复选 / 单选（px）。勾色 = accent_contrast。
pub mod checkbox {
    pub const SIZE: f32 = 14.;
    pub const CHECK: f32 = 10.;
    pub const RADIO_DOT: f32 = 6.;
    /// XL 档 20px（038-3 终验收：16 仍不够，全选/行选统一此档）。
    pub const SIZE_XL: f32 = 20.;
    pub const CHECK_XL: f32 = 14.;
}

/// §5.5 输入框（px）：单行 30 / 多行 170；聚焦 accent 1px。
pub mod input {
    pub const H: f32 = 30.;
    pub const MULTI_H: f32 = 170.;
}

/// §5.6 菜单 / 弹层（px）。
pub mod menu {
    pub const MIN_W: f32 = 200.;
    pub const PAD: f32 = 4.;
    pub const ROW_PX: f32 = 10.;
    pub const ROW_PY: f32 = 7.;
    pub const ROW_GAP: f32 = 8.;
    pub const SEP_MY: f32 = 6.;
}

/// §5.7 弹窗（px）：宽度四档 + 标准内边距/圆角/标题行高；大卡 = 0.8×0.98。
pub mod dialog {
    pub const W_SM: f32 = 380.;
    pub const W_MD: f32 = 500.;
    pub const W_LG: f32 = 620.;
    pub const W_XL: f32 = 760.;
    pub const RADIUS: f32 = 10.;
    pub const PAD: f32 = 16.;
    pub const TITLE_H: f32 = 36.;
    /// §10.1 弹窗左导航 tab 行（sysprompt_nav / tool_row 同款）：py 7.5 / mb 1。
    pub const NAV_ROW_PY: f32 = 7.5;
    pub const NAV_ROW_MB: f32 = 1.;
}

/// §5.8 列表行高四档（px）。
pub mod row {
    pub const TREE: f32 = 24.;
    pub const STD: f32 = 30.;
    /// psp 主列表行高（2026-11-05 用户定夺 34）：命中区 34，选中/悬停色条
    /// 上下各内缩 1px = 32（相邻色条间留 2px 空隙，见 psp_row_views）。
    pub const MAIN: f32 = 34.;
    pub const PICKER: f32 = 40.;
    /// 046 任务列表行（2026-11-22 用户定夺 36）：行间另加 SP2=4 间距。
    pub const TASK: f32 = 36.;
}

/// §7 图标对齐线（px）：topbar 收放钮图标与 psp 列表行图标（项目 folder /
/// 会话 / 伪标签）共用的视觉左缘。单一来源——**只调 ICON_LINE 一个数**，
/// 两侧边距按下面的推导常量自动跟随；推导值由锁定测试看守。
pub mod align {
    /// 对齐线，距 dock/窗左缘（2026-10-13 定夺 12）。
    pub const ICON_LINE: f32 = 12.;
    /// 收放钮钮盒 30 / 图标 18，居中 → 图标内边 6。
    pub const TOGGLE_BTN: f32 = 30.;
    pub const TOGGLE_ICON: f32 = super::icon::LG;
    /// 收放钮贴左距离（推导 = ICON_LINE − 图标内边）。收起态右段的
    /// panes-toggle-r 不在此线（竖线镜像位，独立 4px）。
    pub const TOGGLE_ML: f32 = ICON_LINE - (TOGGLE_BTN - TOGGLE_ICON) / 2.;
    /// psp 列容器唯一水平留白（行/标题行的 pr 右线同值）。
    pub const LIST_PX: f32 = super::space::SP5;
    /// 列表行/标题行的 pl——对齐补偿，非留白（推导 = ICON_LINE − LIST_PX）。
    pub const ROW_PL: f32 = ICON_LINE - LIST_PX;
}

/// §5.9 滚动条（px）：容器统一 w10，thumb 6→悬停 10。
pub mod scrollbar {
    pub const W: f32 = 10.;
    pub const THUMB: f32 = 6.;
    pub const THUMB_ACTIVE: f32 = 10.;
}

/// §5.12 面板控制栏（020-1 整合面板）：上下子面板控制栏统一高、一律无
/// 下 border；分隔线感应厚度归 §5.13 divider::HIT（原 DIV_H 已并入）；
/// 钮盒高 30。
pub mod panel_ctrl {
    pub const BAR_H: f32 = 38.;
    pub const BTN_H: f32 = 30.;
    /// 右组纯 icon 钮盒宽（= 文件树操作栏 bar_btn 同款 26；psp 控制栏右组
    /// 存量裸 26 待清偿时改引本常量）。
    pub const BTN_W: f32 = 26.;
}

/// §5.13 分隔线（统一规范，2026-10-23 定夺）：常驻 1px 细线；hover 与拖拽
/// 同款 accent 粗线（宽度唯一落点 = [`HOVER`]）；感应厚度三处统一。高亮线
/// 一律 absolute 覆盖、不占
/// 布局 = hover 零推挤（border 占布局，换粗细会抖）。唯一实现
/// `ui::divider`（LineSpec + line），调用方禁止就地手画；hover 用显式状态
/// 位，不得用 gpui hover/group_hover 改粗细（refine 受 has_active_drag
/// 门控，会渲染成两种结果）。三处：content-col ⇆ panel-col 交界（竖，
/// 全高贴缘）、dock 上下分区（横，缩进 10 带内居中）、插件面板分区
/// （横，全宽）。
pub mod divider {
    /// 常驻视觉线
    pub const LINE: f32 = 1.;
    /// hover/拖拽高亮粗线
    pub const HOVER: f32 = 3.;
    /// 感应带厚度（三处统一；竖直分隔线的摆位另定：面板侧 3px 避让列表
    /// 滚动条，其余落在内容侧）
    pub const HIT: f32 = 12.;
    /// 列表行内缩分隔线 alpha（`theme::border_alpha` 入参；2026-11-23 用户
    /// 令：行隔线要比卡片边框细且淡——alpha 0x66 ≈ 40%，明显淡于满色边框）
    pub const ROW_ALPHA: u32 = 0x66;
}

/// §10.4 档位钮（settings 两/三档选择钮：发送模式、会话折叠档、放置功能
/// 面板、终端窗口）：宽 72 高 30、水平内边距 10；间距与圆角不另设档——gap =
/// [`space::SP4`]、r = [`radius::INLINE`]。长英文标签（"PowerShell" 等
/// 两字档装不下）取 [`seg::W_LG`]。
pub mod seg {
    pub const W: f32 = 72.;
    /// 长英文标签档（§10.4）：116×30，同高同内边距只换宽。
    pub const W_LG: f32 = 116.;
    pub const H: f32 = 30.;
    pub const PX: f32 = 10.;
}

/// §2 渲染特例固定字号（px）：markdown 内部 chrome 不经 ui_size（§2 禁止
/// 事项的"值入册"落点），改动 = 改规范再改这里。
pub mod fixed {
    /// 代码块语言标签条
    pub const MD_LANG_BAR: f32 = 11.;
    /// 任务列表勾选 ✓
    pub const MD_CHECK_GLYPH: f32 = 10.;
    /// 超限降级提示 ⚠ 行
    pub const MD_WARN: f32 = 12.;
    /// 超限降级正文（mono）
    pub const MD_OVERSIZE: f32 = 12.;
}

/// 面板轨 chrome 字号档（`docs/UI设计/字体大小设置.md` §1）：一律以
/// [`crate::appearance::UI_BASE`]（= 面板设置值）为变量做加减，生效值 =
/// 面板设置值 + 本档 − UI_BASE。**禁止写裸字号数字**，改动 = 先改规范文档再改这里。
pub mod font {
    use crate::appearance::UI_BASE;

    /// 会话功能栏文字（017/034：栏首【项目】名/钮文案/分隔 `|`/观察窗提示条/
    /// 【子代理】·【后台任务】弹层全部文字）= 面板字号 −1（项目名另加粗，
    /// 粗细不在字号档内）。字体**族** = 面板字体族，栏内与弹层都由栏根/
    /// 弹层显式 `.font_family(panel_font())` 钉住。
    pub const FN_BAR: f32 = UI_BASE - 1.;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 锁定规范数值：改任何一格必须先改 `docs/UI设计/UI组件规范.md` 再动这里。
    #[test]
    fn spec_values_are_locked() {
        // §1 间距
        assert_eq!(
            [
                space::SP1,
                space::SP2,
                space::SP3,
                space::SP4,
                space::SP5,
                space::SP6,
                space::SP7,
                space::SP8,
                space::SP9,
                space::SP10,
            ],
            [2., 4., 6., 8., 10., 12., 16., 20., 24., 32.]
        );
        // ≥12 必须是 4 的倍数（步进规则）
        for v in [space::SP6, space::SP7, space::SP8, space::SP9, space::SP10] {
            assert_eq!(v % 4., 0., "spacing ≥12 must be a multiple of 4: {v}");
        }
        // §3 图标
        assert_eq!(
            [
                icon::INDICATOR,
                icon::XS,
                icon::SM,
                icon::MD,
                icon::LG,
                icon::XL,
                icon::CHECK_CARD
            ],
            [10., 12., 14., 16., 18., 20., 24.]
        );
        // §4 圆角
        assert_eq!(
            [
                radius::XS,
                radius::INLINE,
                radius::CTRL,
                radius::CARD,
                radius::MODAL,
                radius::SHEET
            ],
            [3., 5., 6., 8., 10., 12.]
        );
        // §5.1 按钮 / §5.2 图标按钮槽
        assert_eq!(
            [
                btn::SM_H,
                btn::SM_PX,
                btn::MD_H,
                btn::MD_PX,
                btn::LG_H,
                btn::LG_PX
            ],
            [24., 8., 28., 12., 32., 14.]
        );
        assert_eq!([ib::SM, ib::MD, ib::LG], [22., 28., 32.]);
        // §10.4 档位钮
        assert_eq!([seg::W, seg::W_LG, seg::H, seg::PX], [72., 116., 30., 10.]);
        // §5.3 开关
        assert_eq!(
            [
                switch::MD_W,
                switch::MD_H,
                switch::MD_KNOB,
                switch::SM_W,
                switch::SM_H,
                switch::SM_KNOB,
            ],
            [28., 16., 10., 24., 14., 8.]
        );
        // §5.4 复选 / §5.5 输入框
        assert_eq!(
            [checkbox::SIZE, checkbox::CHECK, checkbox::RADIO_DOT],
            [14., 10., 6.]
        );
        assert_eq!([input::H, input::MULTI_H], [30., 170.]);
        // §5.6 菜单 / §5.7 弹窗
        assert_eq!(
            [
                menu::MIN_W,
                menu::PAD,
                menu::ROW_PX,
                menu::ROW_PY,
                menu::ROW_GAP,
                menu::SEP_MY,
            ],
            [200., 4., 10., 7., 8., 6.]
        );
        assert_eq!(
            [
                dialog::W_SM,
                dialog::W_MD,
                dialog::W_LG,
                dialog::W_XL,
                dialog::RADIUS,
                dialog::PAD,
                dialog::TITLE_H,
            ],
            [380., 500., 620., 760., 10., 16., 36.]
        );
        // §5.8 行高 / §5.9 滚动条
        assert_eq!(
            [row::TREE, row::STD, row::MAIN, row::PICKER, row::TASK],
            [24., 30., 34., 40., 36.]
        );
        assert_eq!(
            [scrollbar::W, scrollbar::THUMB, scrollbar::THUMB_ACTIVE],
            [10., 6., 10.]
        );
        // §5.12 面板控制栏（020-1） / §5.13 分隔线（统一规范）
        assert_eq!([panel_ctrl::BAR_H, panel_ctrl::BTN_H], [38., 30.]);
        assert_eq!([divider::LINE, divider::HOVER, divider::HIT], [1., 3., 12.]);
        // §7 图标对齐线（含推导值）
        assert_eq!(
            [
                align::ICON_LINE,
                align::TOGGLE_BTN,
                align::TOGGLE_ICON,
                align::TOGGLE_ML,
                align::LIST_PX,
                align::ROW_PL,
            ],
            [12., 30., 18., 6., 10., 2.]
        );
        // §10.8 编辑器状态栏浮层（023，Obsidian 同款用户定夺尺寸四改）
        assert_eq!(
            [
                editor_statusbar::H,
                editor_statusbar::R,
                editor_statusbar::PAD
            ],
            [40., 15., 20.]
        );
        // §2 渲染特例固定字号（markdown chrome）
        assert_eq!(
            [
                fixed::MD_LANG_BAR,
                fixed::MD_CHECK_GLYPH,
                fixed::MD_WARN,
                fixed::MD_OVERSIZE,
            ],
            [11., 10., 12., 12.]
        );
        // 面板轨 chrome 字号档（字体大小设置.md §1；fn bar 域）
        assert_eq!([font::FN_BAR], [11.]);
    }
}
