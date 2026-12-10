//! fn bar 锚定列表面板（子代理 / 后台任务共用一套设计）。
//!
//! 2026-11-29 用户定夺：子代理列表与任务列表「内容保持一致，遵循一样的
//! 设计」。两个按钮都住在 fn bar，弹层锚定/面板壳/行版式只能有一份：
//! 本模块提供面板壳与通用行，领域模块只负责把各自账本映射成 [`PanelRow`]。
//!
//! 2026-11-30 用户定规（两条菜单统一样式）：
//! - 宽 600（2026-12 用户令，原 2026-11-30 定稿 450）、最高 500（超出滚动），列表 = 统一组件 [`crate::ui::vlist`]
//!   （设置-模型-模型列表同款）；
//! - 与 fn bar 下沿 2px、水平对按钮居中；
//! - 行版式沿用模型列表观感（副行 10、行距 1.25、行间分隔线），但行高
//!   2026-11-30 起自持：标题 = 面板设置字号原值（[`crate::appearance::
//!   UI_BASE`] 轨零点，不再取 fn bar 栏的 -1 档）、两行间距 =
//!   [`ROW_LINE_GAP`]（可调，默认 6）、上下留白 = [`ROW_PAD_Y`]（可调，
//!   默认 10）——调参数行高自动长，不再折算模型列表公式；
//! - 行三列（2026-11-30 用户定稿，2026-12 用户令修订）：左状态列
//!   [`DOT_COL`] 40 / 中文本列（标题 + 「状态 运行时长」正常灰）/ 右
//!   空白列 [`STOP_COL`] 20（原 50px stop 列收窄 30 回收给文本列），两
//!   列独立成列在行分隔线外；状态列 lucide 圈形三 icon 同色（青
//!   circle-check 成功 / 红 circle-x 失败 / 黄 circle-slash 异常），
//!   icon 也上色、色不上文字；
//! - 行副行（2026-12 用户令）：运行时长左对齐、状态右对齐；运行中
//!   不再显「运行中」文字，右缘原位换 stop 钮；
//! - 无内容时按钮 disable（开合判定在各自 `*_toggle`），菜单打不开。
//!
//! 纪律：面板只渲染领域状态里的缓存行，不自己读盘；刷新点在各自 mod.rs
//! （打开 / 事件 / 切会话 / 120ms 泵修订号比对）。

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, Window, div, px, rgb};

use crate::appearance::theme::Theme;
use crate::ui::kit::{SingleLine, icon_btn_lg};
use crate::ui::tokens::{font, radius, space};
use crate::ui::vlist::{VListHeight, vlist};
use pf_context::domain::tasks::TaskStatus;

/// 统一状态色由 [`crate::tasks::registry::status_color`] 提供（四桶语义：
/// 成功青 / 错误红 / 叫停与意外中止黄 / 取消灰）。色只落在行首状态 icon
/// （2026-12 用户令：7px 色点换 lucide 圈形三 icon），**不上文字**
/// （2026-11-30 用户令：颜色是画点的）。
pub(crate) use crate::tasks::registry::status_color;

/// 面板宽（2026-12 用户令：600，原 2026-11-30 定稿 450）
pub(crate) const PANEL_W: f32 = 600.;
/// 列表最高 500（超出滚动）
pub(crate) const MAX_H: f32 = 500.;
/// 与 fn bar 下沿的间距（用户定稿 2px）
pub(crate) const BAR_GAP: f32 = 2.;
/// 行首状态列宽（2026-12 用户令：左侧状态栏独立成列在行分隔线外——
/// 线不从列下过；初令 50，同日复令改 40。原 2026-11-30 定稿 15 装
/// 7px 色点，2026-12 换 lucide 圈 icon 中途短扬 20）。内容水平居中，
/// 垂直居中由行 items_center 给
pub(crate) const DOT_COL: f32 = 40.;
/// 行尾空白列宽（2026-12 用户令：原 50px stop 列收窄 30 → 20px 空白列，
/// 回收 30px 给文本列；行分隔线仍止于此列左缘）。stop 钮已挪副行状态位
/// （见 [`row`] 副行注释），本列只保右留白。
pub(crate) const STOP_COL: f32 = 20.;

/// 行高 = 标题行（面板设置字号原值 ×1.25）+ 副行（10 ×1.25）+ 两行间距
/// ([`ROW_LINE_GAP`]) + 上下留白 ×2（[`ROW_PAD_Y`]）。2026-11-30 用户令
/// 「上下 padding 该处自定义」后行高改自持公式，不再折算模型列表
/// （模型列表行高仍由 settings 自持，互不影响）。
pub(crate) fn row_h() -> f32 {
    (f32::from(crate::appearance::ui_size(crate::appearance::UI_BASE))
        + f32::from(crate::appearance::ui_size(10.)))
        * 1.25
        + ROW_LINE_GAP
        + ROW_PAD_Y * 2.
}

/// 行内标题行与状态行的上下间距（2026-11-30 用户新增可调参数，默认 6；
/// 改前为 0——只有 1.25 行距的自然空隙）。调大此值行高随之增长。
pub(crate) const ROW_LINE_GAP: f32 = 8.;

/// 行上下留白（2026-11-30 用户新增可调参数，默认 10；此前无自持留白，
/// 行高折算模型列表公式的内建 12 总留白）。调大此值行高随之增长。
pub(crate) const ROW_PAD_Y: f32 = 10.;

/// 状态列 icon 名（2026-12 用户令：色点换三色圈 icon，色仍走
/// [`status_color`] 四桶）：成功青 circle-check / 失败红 circle-x /
/// 其余异常桶（停/杀/失联/取消）黄 circle-slash（取消灰）。运行中不画
/// （同点规则，见 [`row`]）。
fn status_icon_name(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Completed => "circle-check",
        TaskStatus::Failed => "circle-x",
        _ => "circle-slash",
    }
}

/// 两个面板共用的行数据；领域适配器只填字段，不碰版式。
pub(crate) struct PanelRow {
    pub(crate) title: String,
    pub(crate) status: TaskStatus,
    /// 第二行状态文案（`agent_task.status.*` 的译文）
    pub(crate) status_text: String,
    /// 运行时长（空 = 不显示：子代理快照重建后没有起点）
    pub(crate) duration: String,
    pub(crate) action: PanelAction,
    /// 停止目标；`None` = 该行不出停止钮（非运行中 / 无 id / 扩展没装）
    pub(crate) stop: Option<StopTarget>,
}

/// 标题点击动作（`None` = 只读标题，无 hover/指针）。
#[derive(Clone, Debug)]
pub(crate) enum PanelAction {
    None,
    /// 打开子代理观察窗（子会话）：按 child_id 反查文件（ack 未到的兜底）
    OpenSubagent(String),
    /// 打开子代理观察窗（子会话）：行自带的子会话文件
    OpenSubagentFile(std::path::PathBuf),
    /// 后台任务：命令全文弹窗（宽 600、高随内容封顶 500，`Dialog::TaskCommand`）
    TaskCommand {
        task_id: String,
        command: String,
    },
}

/// 停止钮落到哪个扩展命令（PF 侧没有工具调用通道，扩展命令是唯一公共
/// 入口——与模型调 `bash_bg_task` stop / `subagent({ action: "interrupt" })` 是同一份实现）。
#[derive(Clone, Debug)]
pub(crate) enum StopTarget {
    /// 子代理 child_id → `/pf-subagent-stop`
    Subagent(String),
    /// 后台任务 taskId → `/pf-task-stop`
    Task(String),
}

/// 关闭动作落到哪个状态槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelKind {
    Tasks,
    Subagents,
}

impl PanelKind {
    fn close(self, chat: &mut crate::Chat) {
        match self {
            PanelKind::Tasks => chat.agent_tasks.open = false,
            PanelKind::Subagents => chat.subagent_list.open = false,
        }
    }

    /// 列表 id（vlist 的滚动位按 id 存，两个菜单各一份）
    fn list_id(self) -> &'static str {
        match self {
            PanelKind::Tasks => "fn-bar-task-list",
            PanelKind::Subagents => "fn-bar-subagent-list",
        }
    }
}

/// 覆盖层入口。调用方先判 `open`，这里只负责画。
///
/// - `bar`：fn bar 的 bounds（canvas 捕获）——菜单顶缘 = 栏下沿 + 2px；
/// - `anchor`：按钮锚点——水平对按钮居中（无锚点 = 视口右侧兜底）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn overlay(
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &Window,
    kind: PanelKind,
    empty: &str,
    anchor: Option<crate::PillAnchor>,
    bar: Option<gpui::Bounds<gpui::Pixels>>,
    rows: &[PanelRow],
    // 顶部统计栏（2026-12-06 用户令，任务面板专属）：Some 时卡片变
    // flex_col = 统计栏 + 裸列表（vlist 壳关闭、卡片自画边框，避免接缝双线）
    stats: Option<AnyElement>,
) -> AnyElement {
    let t = crate::appearance::theme::theme();
    let vp = window.viewport_size();
    let panel_w = px(PANEL_W);
    let left = match anchor {
        Some(a) => a.center_x - panel_w / 2.,
        None => vp.width - panel_w - px(24.),
    };
    let left = left.min(vp.width - panel_w - px(8.)).max(px(8.));
    let top = bar
        .map(|b| b.origin.y + b.size.height + px(BAR_GAP))
        .or_else(|| anchor.map(|a| a.bottom + px(BAR_GAP)))
        .unwrap_or(px(64.));

    let layer = crate::ui::menu::menu_layer(None, weak, move |c, _cx| {
        kind.close(c);
    });

    let body = if rows.is_empty() {
        empty_row(empty)
    } else {
        let rows: Vec<PanelRow> = rows.iter().map(clone_row).collect();
        let weak_rows = weak.clone();
        vlist(
            kind.list_id(),
            rows.len(),
            row_h(),
            VListHeight::Capped(MAX_H),
            stats.is_none(), // 统计栏在场时卡片自画壳，列表裸装（否则接缝双线）
            true,
            "",
            None,
            move |ix, _window, _cx| row(&rows[ix], ix, &weak_rows, t),
        )
    };
    let has_stats = stats.is_some();
    let body = match stats {
        Some(stats) => div()
            .flex()
            .flex_col()
            .child(stats)
            .child(body)
            .into_any_element(),
        None => body,
    };

    // 卡片壳：vlist 自带描边/圆角/滚动条，外层只给绝对定位 + 投影 + 底色
    //（再画一层边框就成了双线）。字体族与字号钉面板字体/栏字号（同 fn bar），
    // 否则继承会话页根的会话字体（霞鹭文楷）——与按钮不一致（2026-11-30）。
    let card = crate::ui::overlay::stop_click(
        div()
            .absolute()
            .left(left)
            .top(top)
            .w(panel_w)
            // 与 vlist 壳同圆角（列表壳只画边框不画底色，圆角对齐才不夹缝）
            .rounded(px(radius::CTRL))
            // 统计栏在场：卡片自画壳（vlist 壳已关，见 body 装配处）
            .when(has_stats, |d| d.border_1().border_color(rgb(t.border)))
            // 背景用功能面板底色 t.nav（2026-12-07 用户令，原 t.bg）；
            // 两面板同壳同底
            .bg(rgb(t.nav))
            .font_family(crate::appearance::panel_font().family.clone())
            .text_size(crate::appearance::ui_size(font::FN_BAR))
            .shadow_lg()
            .overflow_hidden()
            .child(body),
    );
    layer.child(card).into_any_element()
}

fn clone_row(r: &PanelRow) -> PanelRow {
    PanelRow {
        title: r.title.clone(),
        status: r.status,
        status_text: r.status_text.clone(),
        duration: r.duration.clone(),
        action: r.action.clone(),
        stop: r.stop.clone(),
    }
}

/// 空态（按钮已 disable 正常打不开；这里只兜「开到一半清空」的竞态）。
fn empty_row(text: &str) -> AnyElement {
    let t = crate::appearance::theme::theme();
    div()
        .px(px(space::SP6))
        .py(px(space::SP5))
        .text_size(crate::appearance::ui_size(font::FN_BAR))
        .text_color(rgb(t.text_dim))
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}

/// 行 = 三列（2026-11-30 用户定稿）：状态点列 40 / 文本列 flex_1 /
/// 空白列 20（原 stop 钮列收窄回收，见模块头），行 items_center 全部
/// 垂直居中；行高 = 自持公式（[`row_h`]：标题行 + 副行 + 两行间距 +
/// 上下留白）。
/// 标题单行整形：取首行 + 按**显示宽度预算**截断（超长补 …）。
///
/// 为什么不只靠 `.single_line()`：`docs/agents/gpui.md` 记的同一面板前车之鉴
/// ——gpui 的省略要拿到确定的实测宽度，长命令在 flex 列里并不总能拿到，
/// 结果要么换行撑破固定行高、要么整个只剩「…」。这里先把文本钳到「一行装得下」
/// 的字符预算（ASCII 计 1、CJK 计 2，同 markdown 表格的显示宽度口径），
/// 布局层再叠 `.w_full().single_line()` 做残留兵。
fn row_title(raw: &str) -> String {
    let first = raw.lines().next().unwrap_or("").trim();
    let budget = title_units();
    let mut used = 0usize;
    let mut out = String::new();
    for c in first.chars() {
        let w = if (c as u32) > 0x2e80 { 2 } else { 1 };
        if used + w > budget {
            out.push('…');
            return out;
        }
        used += w;
        out.push(c);
    }
    out
}

/// 标题列能装下的显示宽度单位数：面板宽 − 行左右留白 − 状态列 − 尾列 − 两个间距，
/// 再除「平均字宽 ≈ 0.6 字号」（比例字体的经验值；守住不越界即可）。
fn title_units() -> usize {
    let col = PANEL_W - space::SP6 * 2. - DOT_COL - STOP_COL - space::SP4 * 2.;
    let em = f32::from(crate::appearance::ui_size(crate::appearance::UI_BASE));
    (col / (em * 0.6)).floor().max(8.) as usize
}

fn row(
    r: &PanelRow,
    ix: usize,
    weak: &gpui::WeakEntity<crate::Chat>,
    t: &'static Theme,
) -> AnyElement {
    // 标题字号 = 面板设置字号原值（UI_BASE 轨零点；2026-11-30 用户令：
    // title 行 = 面板字体字号，不再取 fn bar 栏的 -1 档）
    let fs = crate::appearance::ui_size(crate::appearance::UI_BASE);
    // 副行字号与模型列表 id 行同款（10）
    let meta_fs = crate::appearance::ui_size(10.);
    let color = status_color(r.status, t);

    // 标题：只有带动作的行才可点（任务 → 命令弹窗；子代理 → 观察窗）
    let clickable = !matches!(r.action, PanelAction::None);
    let action = r.action.clone();
    let weak_click = weak.clone();
    let title = div()
        .id(SharedString::from(format!("fn-bar-panel-title-{ix}")))
        .text_size(fs)
        .line_height(gpui::relative(1.25))
        // 标题色随状态：仅运行中亮色，其余状态与副行状态/时长同灰
        // text_dim（2026-12-04 用户令）
        .text_color(rgb(if r.status == TaskStatus::Running {
            t.text
        } else {
            t.text_dim
        }))
        // 单行省略（2026-12-06 用户令）：命令可能很长，换行会把行高撑炸、画进
        // 相邻行。坑见 docs/agents/gpui.md：flex_col 里的省略文本必须 w_full，
        // 否则子 div 被测成 0 宽、只渲染「…」
        .w_full()
        .single_line()
        .when(clickable, move |d| {
            d.cursor_pointer()
                .hover(|s| s.text_color(rgb(t.accent)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let action = action.clone();
                    let _ = weak_click.update(cx, |c, cx| match action {
                        PanelAction::None => {}
                        PanelAction::OpenSubagent(child_id) => {
                            if let Some(path) = c.session_file_for_child(cx, &child_id) {
                                c.subagent_list.open = false;
                                c.open_subagent_session_window(path, cx);
                            }
                        }
                        PanelAction::OpenSubagentFile(path) => {
                            c.subagent_list.open = false;
                            c.open_subagent_session_window(path, cx);
                        }
                        PanelAction::TaskCommand { task_id, command } => {
                            c.agent_tasks.open = false;
                            c.dlg.dialog = Some(crate::Dialog::TaskCommand {
                                task_id,
                                command,
                                scroll: gpui::ScrollHandle::new(),
                            });
                            cx.notify();
                        }
                    });
                })
        })
        // 标题单行（2026-12-06 用户令）：先用字符预算整形，再用 w_full+single_line
        // 兜住布局（双保险：gpui 的省略依赖实测宽度，长命令靠它不总是可靠）
        .child(SharedString::from(row_title(&r.title)));

    // 副行：运行时长左对齐 + 状态右对齐（2026-12 用户令，与 2026-11-30
    // 「状态定宽 [`STATUS_COL`]、时长随列」互换），文字一律正常灰（色已
    // 前置到点列）；时长可能为空（子代理快照重建无起点）。运行中
    // （2026-12 用户令）：右缘不再显示「运行中」文字，原位换 stop 钮
    // （与原 stop 列同一扩展命令实现）；钮盒 22 高于副行行高，由行上下
    // 留白兜住、行无裁切。完成/运行中不显状态文字（2026-12-06 用户令：
    // 只解释异常态），运行中无停止目标时右缘留空
    let running = r.status == TaskStatus::Running;
    let mut meta = div().relative().flex().items_center().w_full();
    if !r.duration.is_empty() {
        meta = meta.child(
            div()
                .text_size(meta_fs)
                .line_height(gpui::relative(1.25))
                // 副行用 placeholder 灰（2026-12-06 用户令，原 text_dim）
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(r.duration.clone())),
        );
    }
    let stop_in_meta = running && r.stop.is_some();
    if !stop_in_meta && !running && r.status != TaskStatus::Completed {
        meta = meta.child(
            // ml_auto 推到行尾 = 右对齐。只显异常态（2026-12-06 用户令：
            // 完成/运行中不用解释，两面板同规）；运行中右缘留给 stop 钮
            div()
                .ml_auto()
                .text_size(meta_fs)
                .line_height(gpui::relative(1.25))
                // 副行用 placeholder 灰（2026-12-06 用户令，原 text_dim）
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(r.status_text.clone())),
        );
    } else if stop_in_meta {
        let stop = r.stop.clone().unwrap();
        meta = meta.child(
            // 绝对定位贴副行右缘（= 原状态文字右对齐位）；top/bottom 0
            // + items_center 钮盒对副行居中，纵向溢出吃行留白
            div()
                .absolute()
                .top(px(0.))
                .bottom(px(0.))
                .right(px(0.))
                .flex()
                .items_center()
                .child(icon_btn_lg(
                    SharedString::from(format!("fn-bar-panel-stop-{ix}")),
                    weak,
                    "stop",
                    "task.stop",
                    false,
                    crate::ui::tokens::icon::LG,
                    move |c, cx| match &stop {
                        StopTarget::Task(task_id) => c.agent_task_stop(task_id, cx),
                        StopTarget::Subagent(child_id) => c.subagent_stop(child_id, cx),
                    },
                )),
        );
    }

    let mut row_el = div()
        .id(SharedString::from(format!("fn-bar-panel-row-{ix}")))
        // uniform_list 的行是 fit-content：不写 w_full 分隔线只有内容宽
        .w_full()
        .h(px(row_h()))
        // 左 12 内容留白；右 12 = 滚动条让位
        .pl(px(space::SP6))
        .pr(px(space::SP6))
        .relative()
        .flex()
        .items_center()
        .gap(px(space::SP4))
        // 行分隔线 = 只走中段文本列（2026-12 用户令：左状态列 / 右操作列
        // 独立成列在线外；原 2026-11-30「线从停止钮列上方过、钮在线内」
        // 作废）。内缩 = 行外距 SP6 + 列宽，由常量推导不裸写
        .when(ix > 0, |d| {
            d.child(crate::ui::kit::list_row_divider(
                space::SP6 + DOT_COL,
                space::SP6 + STOP_COL,
            ))
        })
        // 列一：状态 icon（列内水平居中，行 items_center 垂直居中）；
        // 运行中不画（2026-11-30 用户令），列仍占位保对齐。2026-12 用户令：
        // 色点换 lucide 圈形三 icon，尺寸 MD 16（原 XS 12 太小）
        .child(div().w(px(DOT_COL)).flex().justify_center().when(
            r.status != TaskStatus::Running,
            |d| {
                d.child(crate::ui::icon(
                    status_icon_name(r.status),
                    crate::ui::tokens::icon::MD,
                    color,
                ))
            },
        ))
        // 列二：标题 + 副行（两行间距 = ROW_LINE_GAP，可调）
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(ROW_LINE_GAP))
                .child(title)
                .child(meta),
        );
    // 列三：空白列（2026-12 用户令：原 50px stop 列收窄 30 回收给文本
    // 列，stop 钮挪副行状态位；留 20px 空白保右缘留白与分隔线止位）
    row_el = row_el.child(div().w(px(STOP_COL)).flex_none());
    row_el.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_fits_one_line() {
        // 短标题原样
        assert_eq!(row_title("cargo check -p app"), "cargo check -p app");
        // 首行有效，不带换行
        assert_eq!(row_title("  git status\n第二行"), "git status");
        // 超预算截断补 …（CJK 计 2，单位数减半）
        let long = "字".repeat(200);
        let out = row_title(&long);
        assert!(out.ends_with('…'));
        let units: usize = out
            .chars()
            .map(|c| if (c as u32) > 0x2e80 { 2 } else { 1 })
            .sum();
        assert!(units <= title_units(), "{units} > {}", title_units());
        // ASCII 长命令同样封顶
        let cmd = "cd /d/ai_workspace && grep -rn foobar . | head -20 ".repeat(10);
        let out = row_title(&cmd);
        assert!(out.chars().count() <= title_units() + 1);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn menu_geometry_matches_the_spec() {
        assert_eq!(PANEL_W, 600.);
        assert_eq!(MAX_H, 500.);
        assert_eq!(BAR_GAP, 2.);
        assert_eq!(DOT_COL, 40.);
        assert_eq!(STOP_COL, 20.);
        assert_eq!(ROW_LINE_GAP, 8.);
        assert_eq!(ROW_PAD_Y, 10.);
    }

    /// 行高自持公式锁定：标题行（面板设置字号原值）+ 副行 10 + 两行间距
    /// + 上下留白，调 [`ROW_LINE_GAP`] / [`ROW_PAD_Y`] 行高自动长。
    #[test]
    fn row_height_follows_the_knobs() {
        let expected = (f32::from(crate::appearance::ui_size(crate::appearance::UI_BASE))
            + f32::from(crate::appearance::ui_size(10.)))
            * 1.25
            + ROW_LINE_GAP
            + ROW_PAD_Y * 2.;
        assert_eq!(row_h(), expected);
    }

    /// re-export 必须真的指向四桶唯一实现（叫停与取消分家）。
    #[test]
    fn status_colors_come_from_the_registry() {
        let t = crate::appearance::theme::theme();
        assert_eq!(status_color(TaskStatus::Running, t), t.accent);
        assert_eq!(status_color(TaskStatus::Failed, t), t.danger);
        assert_eq!(
            status_color(TaskStatus::Killed, t),
            crate::appearance::theme::WARN
        );
        assert_eq!(
            status_color(TaskStatus::Stopped, t),
            crate::appearance::theme::WARN
        );
        assert_eq!(status_color(TaskStatus::Cancelled, t), t.text_dim);
    }

    /// 状态列 icon 映射（2026-12 用户令）：成功 check / 失败 x / 异常桶
    /// slash，运行中不出 icon 但映射仍归 slash（色 accent，绘制层拦）。
    #[test]
    fn status_icon_mapping() {
        assert_eq!(status_icon_name(TaskStatus::Completed), "circle-check");
        assert_eq!(status_icon_name(TaskStatus::Failed), "circle-x");
        assert_eq!(status_icon_name(TaskStatus::Killed), "circle-slash");
        assert_eq!(status_icon_name(TaskStatus::Stopped), "circle-slash");
        assert_eq!(status_icon_name(TaskStatus::Lost), "circle-slash");
        assert_eq!(status_icon_name(TaskStatus::Cancelled), "circle-slash");
        assert_eq!(status_icon_name(TaskStatus::Running), "circle-slash");
    }
}
