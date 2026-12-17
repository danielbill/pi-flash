//! SkillHub 技能市场——页面渲染（090-5）：变高虚拟列表的分段装配，
//! 与 040-1 同款（最近更新 / 头+工具栏 / 卡行×N / 页码条 + 滚动条）。

use gpui::prelude::*;
use gpui::{AnyElement, IntoElement, Styled};

use super::super::pi_native_market::design::{self as d, Metrics};
use super::Chat;
use super::card::{
    empty_line, error_banner, index_head, pager_block, recent_block, row_shell, row_slice,
};
use super::controls::{BarModel, action_bar, pager};
use crate::i18n::tr;

/// 页面主体（content.rs `ContentView::SkillMarket` 分支）。
pub(crate) fn page(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    window: &mut gpui::Window,
) -> AnyElement {
    let vw = f32::from(window.viewport_size().width);
    let content_w = vw
        - if chat.layout.panes_hidden {
            0.
        } else {
            chat.layout.slp_w
        };
    let m = Metrics::new(content_w);
    let st = &chat.aux.market.skill;

    // 可见条目（过滤+排序唯一口径）；闭包要 'static，整表 own 一份
    let visible: Vec<pi_link::market::skillhub::Entry> =
        st.visible().into_iter().cloned().collect();
    let cols = if m.narrow { 1 } else { 2 };
    let rows = visible.len().div_ceil(cols).max(1);
    // 分段：0 = 最近更新；1 = 头+工具栏；2..2+rows = 卡行；末项 = 页码条
    let items = 2 + rows + 1;
    if st.list.item_count() != items {
        st.list.reset(items);
    }

    let recent_src = st.recent.clone();
    let loading = st.loading;
    let error = st.error.clone();
    let empty_text: &'static str = if loading {
        tr("market.skill.loading")
    } else if st.error.is_some() {
        tr("market.skill.retry_hint")
    } else {
        tr("market.skill.empty")
    };
    let bar = BarModel::of(st);
    let shown = visible.len();
    // 来源过滤是客户端过滤：total/pager 对过滤集无意义 → 按本页真实值
    let source_only = st.source != super::SkillSource::All;
    let client_sort = st.sort.server_key().is_none();
    let (total, page_ix, total_pages) =
        if source_only || client_sort || !st.filter.trim().is_empty() {
            (shown, 1, 1)
        } else {
            (st.total, st.page, st.total_pages())
        };
    let filtered = !st.filter.trim().is_empty() || source_only;
    let pending = st.pending.clone();
    let installed_set = st.installed.clone();
    // 验签快照（sec 表在后台补齐后统一落地）
    let sec_snapshot = st.sec.clone();
    let weak_c = weak.clone();
    let m_c = m;
    let list = gpui::list(st.list.clone(), move |ix, _w, _cx| {
        if ix == 0 {
            return recent_block(&recent_src, &weak_c, loading, &m_c);
        }
        if ix == 1 {
            let banner = error.as_ref().map(|e| error_banner(e));
            return index_head(
                action_bar(bar.clone(), &weak_c, &m_c),
                banner,
                shown,
                total,
                page_ix,
                filtered,
                &m_c,
            );
        }
        if ix == 1 + rows + 1 {
            return pager_block(pager(&weak_c, page_ix, total_pages, &m_c), &m_c);
        }
        let r = ix - 2;
        let mut row = row_shell(&m_c);
        if visible.is_empty() {
            row = row.child(empty_line(empty_text, loading));
        } else {
            let start = r * cols;
            for e in visible.iter().skip(start).take(cols) {
                let busy = pending.as_deref() == Some(e.slug.as_str());
                let installed = installed_set.contains(&e.slug);
                let signed = sec_snapshot.get(&e.slug).copied();
                row = row.child(super::package::skill_card(
                    e, &weak_c, &m_c, busy, installed, signed,
                ));
            }
            if visible.len().saturating_sub(start) < cols {
                row = row.child(gpui::div().flex_1());
            }
        }
        row_slice(row, &m_c)
    })
    .flex_1()
    .min_h_0();

    let mut root = gpui::div()
        .id("skill-market")
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .bg(gpui::rgb(d::BG_DEEP))
        .child(list);

    // 竖向滚动条（变高 ListState：与 040-1 / 083 同挂法）
    if st.list.max_offset_for_scrollbar().height > gpui::px(0.) {
        let handle = crate::ui::list_handle::ListStateHandle(st.list.clone());
        root = root.child(
            gpui::div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(gpui::px(2.))
                .w(gpui::px(8.))
                .child(gpui_component::scroll::Scrollbar::vertical(&st.sb, &handle)),
        );
    }
    root.into_any_element()
}
