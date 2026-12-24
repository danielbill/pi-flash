use std::sync::Arc;

use gpui::{px, rems, AnyElement, App, HighlightStyle, Pixels, Rems, SharedString, StyleRefinement};

use super::node::TextMark;

use crate::highlighter::HighlightTheme;

/// pi-flash patch (2026-12-21): 入参 of the host's code-block chrome hook
/// ([`TextViewStyle::code_block_chrome`]) — everything the host needs to
/// render a code block's chrome (e.g. a copy button at the top-right corner).
#[derive(Clone)]
pub struct CodeBlockChrome {
    /// Full code of the block (the copy target; grows while streaming).
    pub code: SharedString,
    /// Fence language; empty string when the fence carries no info string.
    pub lang: SharedString,
    /// Per-block key (the node's address): the host uses it to seed element ids.
    pub key: usize,
}

/// TextViewStyle used to customize the style for [`TextView`].
#[derive(Clone)]
pub struct TextViewStyle {
    /// Gap of each paragraphs, default is 1 rem.
    pub paragraph_gap: Rems,
    /// Base font size for headings, default is 14px.
    pub heading_base_font_size: Pixels,
    /// Function to calculate heading font size based on heading level (1-6).
    ///
    /// The first parameter is the heading level (1-6), the second parameter is the base font size.
    /// The second parameter is the base font size.
    pub heading_font_size: Option<Arc<dyn Fn(u8, Pixels) -> Pixels + Send + Sync + 'static>>,
    /// Highlight theme for code blocks. Default: [`HighlightTheme::default_light()`]
    pub highlight_theme: Arc<HighlightTheme>,
    /// The style refinement for code blocks.
    pub code_block: StyleRefinement,
    pub is_dark: bool,
    /// pi-flash patch (2026-12-21): host hook for code-block chrome (copy
    /// button etc.). `CodeBlock::render` appends the returned element as the
    /// **last** child of the block's `relative` container, so the host positions
    /// it itself (`absolute`). Being painted last puts its hitboxes in front of
    /// everything painted earlier, the code body included.
    ///
    /// The hook is expected to block non-scroll mouse interactions for what is
    /// behind it (`block_mouse_except_scroll`), and here is why `stop_propagation`
    /// in a mouse-down listener is not enough: `TextViewElement` registers its
    /// selection-start listener *after* the subtree is painted, and the bubble
    /// phase dispatches listeners in reverse registration order — so TextView
    /// sees the mouse-down *before* the button does. The selection guard checks
    /// TextView's own hitbox `is_hovered`, which is exactly what the blocking
    /// hitbox turns off.
    ///
    /// Not part of `PartialEq`: a changed hook never triggers a re-parse.
    /// `None` keeps the upstream behaviour (no chrome).
    pub code_block_chrome: Option<Arc<dyn Fn(CodeBlockChrome) -> AnyElement + Send + Sync + 'static>>,
    /// pi-flash patch (2026-12-30, pi-flash-ks7w): host hook for inline
    /// emphasis base styling. When set, the upstream hardcoded mapping
    /// (bold→BOLD / italic→italic / strike→1px) is replaced by the returned
    /// [`HighlightStyle`] for every mark run. Vendor-owned post-processing
    /// still runs on top afterwards: code-span path detection + real-link
    /// color/underline, and the code-span background fallback only applies
    /// when the hook left **no** background (so the host can supply its own).
    /// The host is expected to return the default style for link marks —
    /// link color/underline are owned by the link block regardless.
    ///
    /// Not part of `PartialEq`: a changed hook never triggers a re-parse.
    /// `None` keeps the upstream mapping.
    pub mark_highlight: Option<Arc<dyn Fn(&TextMark, &App) -> HighlightStyle + Send + Sync + 'static>>,
    /// pi-flash patch (2026-12-30, pi-flash-ks7w): heading bottom margin
    /// override. Upstream hardcodes `.mb(rems(0.3))` on headings; hosts that
    /// drive block spacing from their own margin model (e.g. virtualized
    /// one-block-per-item lists) pass `Some(rems(0.))` so the fixed +4.8px
    /// drift doesn't accumulate inside each heading item. `None` keeps the
    /// upstream 0.3rem.
    pub heading_margin_bottom: Option<Rems>,
}

impl PartialEq for TextViewStyle {
    fn eq(&self, other: &Self) -> bool {
        self.paragraph_gap == other.paragraph_gap
            && self.heading_base_font_size == other.heading_base_font_size
            && self.highlight_theme == other.highlight_theme
    }
}

impl Default for TextViewStyle {
    fn default() -> Self {
        Self {
            paragraph_gap: rems(1.),
            heading_base_font_size: px(14.),
            heading_font_size: None,
            highlight_theme: HighlightTheme::default_light().clone(),
            code_block: StyleRefinement::default(),
            is_dark: false,
            code_block_chrome: None,
            mark_highlight: None,
            heading_margin_bottom: None,
        }
    }
}

impl TextViewStyle {
    /// Set paragraph gap, default is 1 rem.
    pub fn paragraph_gap(mut self, gap: Rems) -> Self {
        self.paragraph_gap = gap;
        self
    }

    pub fn heading_font_size<F>(mut self, f: F) -> Self
    where
        F: Fn(u8, Pixels) -> Pixels + Send + Sync + 'static,
    {
        self.heading_font_size = Some(Arc::new(f));
        self
    }

    /// Set style for code blocks.
    pub fn code_block(mut self, style: StyleRefinement) -> Self {
        self.code_block = style;
        self
    }

    /// pi-flash patch (2026-12-21): Set the code-block chrome hook, see
    /// [`TextViewStyle::code_block_chrome`].
    pub fn code_block_chrome(
        mut self,
        f: impl Fn(CodeBlockChrome) -> AnyElement + Send + Sync + 'static,
    ) -> Self {
        self.code_block_chrome = Some(Arc::new(f));
        self
    }

    /// pi-flash patch (2026-12-30, pi-flash-ks7w): Set the inline-emphasis
    /// styling hook, see [`TextViewStyle::mark_highlight`].
    pub fn mark_highlight(
        mut self,
        f: impl Fn(&TextMark, &App) -> HighlightStyle + Send + Sync + 'static,
    ) -> Self {
        self.mark_highlight = Some(Arc::new(f));
        self
    }

    /// pi-flash patch (2026-12-30, pi-flash-ks7w): Override the heading
    /// bottom margin, see [`TextViewStyle::heading_margin_bottom`].
    pub fn heading_margin_bottom(mut self, margin: Rems) -> Self {
        self.heading_margin_bottom = Some(margin);
        self
    }
}
