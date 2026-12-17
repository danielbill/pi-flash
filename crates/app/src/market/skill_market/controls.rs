//! SkillHub 技能市场——工具栏（搜索 + 排序 + 来源 + SEARCH + 重试）与页码条。
//! 结构照 pi.dev `.action-bar`（040-1 已复刻）；文案中文优先走 i18n。

use gpui::prelude::*;
use gpui::{AnyElement, IntoElement, MouseButton, SharedString, Styled};

use super::super::pi_native_market::design::{self as d, Metrics, px18, sp};
use super::{Chat, SORTS, SOURCES, SkillSort, SkillSource};
use crate::i18n::tr;

/// 工具栏入参快照（列表项闭包要 `'static`，状态先拷成独立值）。
#[derive(Clone)]
pub(crate) struct BarModel {
    pub(crate) input: Option<gpui::Entity<crate::ui::TextInput>>,
    pub(crate) sort_guard: Option<gpui::Entity<crate::ui::DropdownState>>,
    pub(crate) source_guard: Option<gpui::Entity<crate::ui::DropdownState>>,
    pub(crate) sort: SkillSort,
    pub(crate) source: SkillSource,
    pub(crate) sort_open: bool,
    pub(crate) source_open: bool,
}

impl BarModel {
    pub(crate) fn of(st: &super::SkillState) -> Self {
        Self {
            input: st.input.clone(),
            sort_guard: st.sort_guard.clone(),
            source_guard: st.source_guard.clone(),
            sort: st.sort,
            source: st.source,
            sort_open: st.sort_open,
            source_open: st.source_open,
        }
    }
}

/// 工具栏：搜索框（1fr）+ 两个下拉（12/13rem）+ 按钮。
pub(super) fn action_bar(st: BarModel, weak: &gpui::WeakEntity<Chat>, m: &Metrics) -> AnyElement {
    let input: AnyElement = match st.input.as_ref() {
        Some(ix) => gpui::div()
            .flex()
            .items_center()
            .h(gpui::px(sp::CONTROL_H))
            .border_1()
            .border_color(d::line())
            .bg(d::panel_soft())
            .pl(gpui::px(sp::BAR_FIELD_PL))
            .pr(gpui::px(sp::CONTROL_PAD_X))
            .child(gpui::div().flex_1().min_w_0().child(ix.clone()))
            .into_any_element(),
        None => gpui::div()
            .h(gpui::px(sp::CONTROL_H))
            .border_1()
            .border_color(d::line())
            .into_any_element(),
    };

    let field = gpui::div()
        .min_w_0()
        .w_full()
        .flex()
        .flex_col()
        .child(input);

    let sort_col =
        gpui::div()
            .w(gpui::px(sp::SEL_W_SORT))
            .flex_col()
            .child(if st.sort_guard.is_none() {
                select_box(SkillSort::label(st.sort))
            } else {
                crate::ui::dropdown(
                    "skill-sort-dd",
                    st.sort_guard.as_ref().expect("guard ensured on open"),
                    st.sort_open,
                    {
                        let weak = weak.clone();
                        move |_, cx| {
                            let _ = weak.update(cx, |c, cx| {
                                c.aux.market.skill.sort_open = !c.aux.market.skill.sort_open;
                                c.aux.market.skill.source_open = false;
                                cx.notify();
                            });
                        }
                    },
                    {
                        let weak = weak.clone();
                        move |_, cx| {
                            let _ = weak.update(cx, |c, cx| {
                                c.aux.market.skill.sort_open = false;
                                cx.notify();
                            });
                        }
                    },
                    select_box(SkillSort::label(st.sort)),
                    {
                        let weak = weak.clone();
                        let cur = st.sort;
                        move || {
                            let mut menu = menu_shell();
                            for s in SORTS {
                                let w = weak.clone();
                                menu = menu.child(dropdown_row(
                                    format!("skill-sort-{s:?}"),
                                    s.label(),
                                    s == cur,
                                    move |cx| {
                                        let _ = w.update(cx, |c, cx| c.skill_set_sort(s, cx));
                                    },
                                ));
                            }
                            menu.into_any_element()
                        }
                    },
                )
            });

    let source_col =
        gpui::div()
            .w(gpui::px(sp::SEL_W_SOURCE))
            .flex_col()
            .child(if st.source_guard.is_none() {
                select_box(SkillSource::label(st.source))
            } else {
                crate::ui::dropdown(
                    "skill-source-dd",
                    st.source_guard.as_ref().expect("guard ensured on open"),
                    st.source_open,
                    {
                        let weak = weak.clone();
                        move |_, cx| {
                            let _ = weak.update(cx, |c, cx| {
                                c.aux.market.skill.source_open = !c.aux.market.skill.source_open;
                                c.aux.market.skill.sort_open = false;
                                cx.notify();
                            });
                        }
                    },
                    {
                        let weak = weak.clone();
                        move |_, cx| {
                            let _ = weak.update(cx, |c, cx| {
                                c.aux.market.skill.source_open = false;
                                cx.notify();
                            });
                        }
                    },
                    select_box(SkillSource::label(st.source)),
                    {
                        let weak = weak.clone();
                        let cur = st.source;
                        move || {
                            let mut menu = menu_shell();
                            for s in SOURCES {
                                let w = weak.clone();
                                menu = menu.child(dropdown_row(
                                    format!("skill-source-{s:?}"),
                                    s.label(),
                                    s == cur,
                                    move |cx| {
                                        let _ = w.update(cx, |c, cx| c.skill_set_source(s, cx));
                                    },
                                ));
                            }
                            menu.into_any_element()
                        }
                    },
                )
            });

    // 按钮组：SEARCH（提交）/ 重试（清空重拉，兼错误态的恢复路径）
    let buttons = gpui::div()
        .flex()
        .items_end()
        .gap(gpui::px(sp::BAR_BTN_GAP))
        .child(bracket_button("skill-search", "SEARCH", {
            let weak = weak.clone();
            move |cx| {
                let _ = weak.update(cx, |c, cx| {
                    let v = c.aux.market.skill.filter.clone();
                    c.skill_search_with(v, cx);
                });
            }
        }))
        .child(bracket_button("skill-retry", tr("market.skill.retry"), {
            let weak = weak.clone();
            move |cx| {
                let _ = weak.update(cx, |c, cx| c.skill_retry(cx));
            }
        }));

    let bar = if m.stacked_bar {
        gpui::div()
            .w_full()
            .flex()
            .flex_col()
            .gap(gpui::px(sp::BAR_GAP))
            .child(field)
            .child(sort_col)
            .child(source_col)
            .child(buttons)
    } else {
        gpui::div()
            .w_full()
            .flex()
            .items_end()
            .gap(gpui::px(sp::BAR_GAP))
            .child(gpui::div().flex_1().min_w_0().child(field))
            .child(sort_col)
            .child(source_col)
            .child(buttons)
    };
    bar.into_any_element()
}

/// 下拉触发块（040-1 `.select-control` 复刻：44 高 / mono / 右侧箭头）。
fn select_box(text: &str) -> AnyElement {
    gpui::div()
        .relative()
        .w_full()
        .h(gpui::px(sp::CONTROL_H))
        .flex()
        .items_center()
        .pl(gpui::px(sp::CONTROL_PAD_X))
        .pr(gpui::px(sp::CONTROL_PAD_X + sp::CARET + sp::CARET_GAP))
        .border_1()
        .border_color(d::line())
        .bg(d::panel_soft())
        .cursor_pointer()
        .text_size(gpui::px(px18::FORM_FS))
        .font_family(d::MONO)
        .text_color(d::text())
        .child(SharedString::from(text.to_string()))
        .child(
            gpui::div()
                .absolute()
                .right(gpui::px(sp::CARET_INSET))
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(crate::ui::icon("caret-down", sp::CARET, 0xd5d8db)),
        )
        .into_any_element()
}

/// 下拉弹层外壳（深色面板 + 1px 描边）。
fn menu_shell() -> gpui::Div {
    gpui::div()
        .min_w(gpui::px(sp::MENU_MIN_W))
        .flex()
        .flex_col()
        .py(gpui::px(sp::MENU_PAD_Y))
        .border_1()
        .border_color(d::line())
        .bg(d::panel())
}

/// `[ 标签 ]` 按钮（040-1 复刻）。
fn bracket_button(
    id: &'static str,
    text: &str,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    gpui::div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(gpui::px(sp::CONTROL_H))
        .px(gpui::px(sp::BTN_PAD_X))
        .border_1()
        .border_color(d::line())
        .bg(d::control_bg())
        .cursor_pointer()
        .text_size(gpui::px(px18::BTN_FS))
        .font_family(d::MONO)
        .text_color(gpui::rgba(crate::appearance::theme::rgba_a(0xd5d8db, 0.8)))
        .hover(|s| {
            s.border_color(d::accent_alpha(0.42))
                .bg(d::control_bg_hover())
                .text_color(d::text())
        })
        .on_mouse_down(MouseButton::Left, move |_, _, cx| on_click(cx))
        .child(
            gpui::div()
                .pr(gpui::px(sp::BRACKET_PAD))
                .text_color(gpui::rgb(d::ACCENT))
                .child(SharedString::from("[")),
        )
        .child(SharedString::from(text.to_string()))
        .child(
            gpui::div()
                .pl(gpui::px(sp::BRACKET_PAD))
                .text_color(gpui::rgb(d::ACCENT))
                .child(SharedString::from("]")),
        )
        .into_any_element()
}

/// 下拉的一行。
fn dropdown_row(
    id: String,
    text: &str,
    selected: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let mut row = gpui::div()
        .id(SharedString::from(id))
        .w_full()
        .px(gpui::px(sp::CONTROL_PAD_X))
        .py(gpui::px(sp::ROW_PAD_Y))
        .flex()
        .items_center()
        .cursor_pointer()
        .text_size(gpui::px(px18::META_FS))
        .font_family(d::MONO)
        .text_color(d::text())
        .hover(|s| s.bg(d::control_bg_hover()))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| on_click(cx))
        .child(SharedString::from(text.to_string()));
    if selected {
        row = row.bg(d::control_bg_hover());
    }
    row.into_any_element()
}

use crate::market::shell::{PageBtn, page_window};

/// 页码条（040-1 `.pagination` 复刻；文案中文）。
pub(super) fn pager(
    weak: &gpui::WeakEntity<Chat>,
    page: usize,
    total_pages: usize,
    m: &Metrics,
) -> AnyElement {
    let _ = m;
    let mut pages = gpui::div()
        .flex()
        .items_center()
        .gap(gpui::px(sp::PAGER_BTN_GAP))
        .flex_wrap();
    for b in page_window(page, total_pages) {
        match b {
            PageBtn::Gap => {
                pages = pages.child(
                    gpui::div()
                        .min_w(gpui::px(sp::PAGER_CELL))
                        .h(gpui::px(sp::PAGER_CELL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(d::muted())
                        .font_family(d::MONO)
                        .text_size(gpui::px(px18::PAGER_FS))
                        .child(SharedString::from("…")),
                )
            }
            PageBtn::Num(p) => {
                let w = weak.clone();
                let active = p == page;
                let mut cell = gpui::div()
                    .id(SharedString::from(format!("skill-page-{p}")))
                    .min_w(gpui::px(sp::PAGER_CELL))
                    .h(gpui::px(sp::PAGER_CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(gpui::px(sp::PAGER_PAD_X))
                    .border_1()
                    .font_family(d::MONO)
                    .text_size(gpui::px(px18::PAGER_FS))
                    .text_color(d::muted_strong())
                    .child(SharedString::from(p.to_string()));
                cell = if active {
                    cell.border_color(d::accent_alpha(0.42))
                        .bg(d::control_bg_hover())
                        .text_color(d::text())
                } else {
                    cell.border_color(d::line())
                        .cursor_pointer()
                        .hover(|s| {
                            s.border_color(d::accent_alpha(0.42))
                                .bg(d::control_bg_hover())
                                .text_color(d::text())
                        })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            let _ = w.update(cx, |c, cx| c.skill_goto(p, cx));
                        })
                };
                pages = pages.child(cell);
            }
        }
    }

    let prev = nav_button("skill-prev", tr("market.skill.prev"), page > 1, {
        let weak = weak.clone();
        move |cx| {
            let _ = weak.update(cx, |c, cx| {
                let p = c.aux.market.skill.page;
                c.skill_goto(p.saturating_sub(1).max(1), cx);
            });
        }
    });
    let next = nav_button("skill-next", tr("market.skill.next"), page < total_pages, {
        let weak = weak.clone();
        move |cx| {
            let _ = weak.update(cx, |c, cx| {
                let p = c.aux.market.skill.page + 1;
                c.skill_goto(p, cx);
            });
        }
    });

    gpui::div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(gpui::px(sp::PAGER_GAP))
        .pt(gpui::px(sp::PAGER_PT))
        .border_t_1()
        .border_color(d::line())
        .child(prev)
        .child(pages)
        .child(next)
        .into_any_element()
}

/// ← / → 大格（040-1 复刻）。
fn nav_button(
    id: &'static str,
    text: &str,
    enabled: bool,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let base = gpui::div()
        .id(id)
        .min_w(gpui::px(sp::PAGER_CELL_MIN_W))
        .h(gpui::px(sp::PAGER_CELL))
        .flex()
        .items_center()
        .justify_center()
        .px(gpui::px(sp::PAGER_PAD_X))
        .border_1()
        .border_color(d::line())
        .font_family(d::MONO)
        .text_size(gpui::px(px18::PAGER_FS))
        .child(SharedString::from(text.to_string()));
    if enabled {
        base.text_color(d::muted_strong())
            .cursor_pointer()
            .hover(|s| {
                s.border_color(d::accent_alpha(0.42))
                    .bg(d::control_bg_hover())
                    .text_color(d::text())
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| on_click(cx))
            .into_any_element()
    } else {
        base.text_color(gpui::rgba(crate::appearance::theme::rgba_a(0xc5c2c9, 0.36)))
            .into_any_element()
    }
}
