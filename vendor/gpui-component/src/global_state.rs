use gpui::{App, Entity, EntityId, Global, SharedString, WeakEntity};

use crate::text::TextViewState;

pub(crate) fn init(cx: &mut App) {
    cx.set_global(GlobalState::new());
}

impl Global for GlobalState {}

pub(crate) struct GlobalState {
    pub(crate) text_view_state_stack: Vec<Entity<TextViewState>>,
    /// pi-flash patch (ks7w 二期): 划选作用域成员表。挂同一 `selection_scope`
    /// 的 selectable TextView（doc 预览的段落/标题/列表/表格单元格）登记在
    /// 这里，共享一份选区：起选清全体、拖动同步 head、Ctrl+C 合并文本。
    /// 弱引用——块滚出虚拟列表后 Entity 释放，条目在下一次登记/取用时清掉。
    pub(crate) scope_members: Vec<(SharedString, WeakEntity<TextViewState>)>,
    /// 当前进行中的跨视图拖动（mouse-down → mouse-up）。仅记录起选者
    /// （driver）与窗口坐标锚/头，供 driver 的 move/up 监听与其他成员
    /// 判定「本 scope 正在拖」。
    pub(crate) scope_selection: Option<ScopeSelection>,
}

/// One in-flight drag over the scoped TextViews of a document.
pub(crate) struct ScopeSelection {
    pub(crate) scope: SharedString,
    /// The TextViewState that started the drag: only it registers the
    /// move/up listeners (one driver instead of N listeners per frame).
    pub(crate) driver: EntityId,
    pub(crate) dragging: bool,
}

impl GlobalState {
    pub(crate) fn new() -> Self {
        Self {
            text_view_state_stack: Vec::new(),
            scope_members: Vec::new(),
            scope_selection: None,
        }
    }

    pub(crate) fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub(crate) fn global_mut(cx: &mut App) -> &mut Self {
        cx.global_mut::<Self>()
    }

    pub(crate) fn text_view_state(&self) -> Option<&Entity<TextViewState>> {
        self.text_view_state_stack.last()
    }
}
