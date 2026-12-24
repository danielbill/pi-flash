use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::Poll,
    time::{Duration, Instant},
};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, AnyElement, App, AppContext, Bounds, ClipboardItem, Context, Element, ElementId, Entity,
    EntityId, FocusHandle, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    BackgroundExecutor, InteractiveElement, IntoElement, KeyBinding, LayoutId, MouseDownEvent,
    MouseMoveEvent, MouseButton, MouseUpEvent, ParentElement, Pixels, Point, RenderOnce,
    SharedString, Styled, Window,
};
use smol::stream::StreamExt;

use crate::highlighter::HighlightTheme;
use crate::{
    global_state::{GlobalState, ScopeSelection},
    input::{self},
    text::{
        node::{self, NodeContext, Paragraph},
        TextViewStyle,
    },
};
use crate::{v_flex, ActiveTheme};

use super::selection::{classify_text_change, cooldown, order_points, TextChange};
use super::TextViewParseStat;

const CONTEXT: &'static str = "TextView";

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys(vec![
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-c", input::Copy, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-c", input::Copy, Some(CONTEXT)),
    ]);
}

#[derive(IntoElement, Clone)]
struct TextViewElement {
    state: Entity<TextViewState>,
}

impl RenderOnce for TextViewElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.state.update(cx, |state, cx| {
            div().map(|this| match &state.parsed {
                Some(ParsedResult {
                    content: Ok(content),
                    ..
                }) => this.child(content.root_node.render(
                    None,
                    true,
                    true,
                    &content.node_cx,
                    window,
                    cx,
                )),
                Some(ParsedResult {
                    content: Err(err),
                    ..
                }) => this.child(
                    v_flex()
                        .gap_1()
                        .child("Failed to parse content")
                        .child(err.to_string()),
                ),
                None => this,
            })
        })
    }
}

/// A text view that can render Markdown, HTML or plain text.
///
/// ## Goals
///
/// - Provide a rich text rendering component for such as Markdown or HTML,
/// used to display rich text in GPUI application (e.g., Help messages, Release notes)
/// - Support Markdown GFM and HTML (Simple HTML like Safari Reader Mode) for showing most common used markups.
/// - Support Heading, Paragraph, Bold, Italic, StrikeThrough, Code, Link, Image, Blockquote, List, Table, HorizontalRule, CodeBlock ...
/// - Keep up with a text that grows while it is displayed (pi-flash patch):
/// appended text is re-parsed on a background task, throttled to
/// [`STREAM_PARSE_INTERVAL`], so a streamed message stays selectable.
///
/// ## Not Goals
///
/// - Customization of the complex style (some simple styles will be supported)
/// - As a Markdown editor or viewer (If you want to like this, you must fork your version).
/// - As a HTML viewer, we not support CSS, we only support basic HTML tags for used to as a content reader.
///
/// See also [`MarkdownElement`], [`HtmlElement`]
#[derive(Clone)]
pub struct TextView {
    id: ElementId,
    type_: TextViewType,
    text: SharedString,
    style: TextViewStyle,
    highlight_theme: Arc<HighlightTheme>,
    state: Entity<TextViewState>,
    selectable: bool,
    /// pi-flash patch (ks7w 二期): shared selection scope id; `None` keeps the
    /// original single-view selection.
    selection_scope: Option<SharedString>,
    /// pi-flash patch (2026-12-30): how this member joins the previous member
    /// on the same visual row when copy text is merged (`true` → " ", the
    /// table-cell format; `false` → "", inline paragraph fragments).
    selection_join_space: bool,
}

pub(crate) struct ParsedContent {
    pub(crate) root_node: node::Node,
    pub(crate) node_cx: node::NodeContext,
}

/// The type of the text view.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextViewType {
    /// Markdown view
    Markdown,
    /// HTML view
    Html,
    /// Plain text, shown verbatim with its line breaks
    Plain,
}

/// Update from the UI thread to the background re-parse task.
enum Update {
    /// Streaming growth, to be re-parsed by the background task (throttled).
    Text { text: SharedString, gen: u64 },
    /// Replaced content the UI thread parsed itself and already shows. The
    /// task adopts it as current without parsing again.
    Synced {
        text: SharedString,
        gen: u64,
        style: TextViewStyle,
    },
    Style(Box<TextViewStyle>),
}

/// One finished parse, tagged with the text generation it was made from.
struct ParsedResult {
    gen: u64,
    content: Result<ParsedContent, SharedString>,
}

/// How often streamed text may be re-parsed while deltas keep arriving.
/// Matches the cadence the host's previous streaming renderer used (150ms).
const STREAM_PARSE_INTERVAL: Duration = Duration::from_millis(150);

/// Background re-parse task.
///
/// Throttled rather than debounced: a debounce waits for the updates to pause,
/// which a stream of deltas never does, so the view would stall until the
/// message ended. A throttle parses at most once per cooldown and always
/// catches the latest text within one cooldown of its last change. The cooldown
/// stretches with the cost of the parse ([`cooldown`]), so a long message
/// refreshes a little slower instead of hogging a core.
struct UpdateFuture {
    type_: TextViewType,
    highlight_theme: Arc<HighlightTheme>,
    current_style: TextViewStyle,
    current_text: SharedString,
    gen: u64,
    /// A change arrived since the last parse.
    dirty: bool,
    /// A cooldown timer is running and nothing is parsed until it fires.
    cooling: bool,
    /// The running cooldown timer, on the background executor's clock (unlike
    /// `smol::Timer`, it follows the test clock, so the throttle can be tested).
    timer: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    /// How long to wait after the last parse (see [`cooldown`]).
    next_cooldown: Duration,
    executor: BackgroundExecutor,
    rx: smol::channel::Receiver<Update>,
    tx_result: smol::channel::Sender<ParsedResult>,
    interval: Duration,
}

impl UpdateFuture {
    fn new(
        type_: TextViewType,
        style: TextViewStyle,
        text: SharedString,
        highlight_theme: Arc<HighlightTheme>,
        rx: smol::channel::Receiver<Update>,
        tx_result: smol::channel::Sender<ParsedResult>,
        interval: Duration,
        executor: BackgroundExecutor,
    ) -> Self {
        Self {
            type_,
            highlight_theme,
            current_style: style,
            current_text: text,
            gen: 0,
            dirty: false,
            cooling: false,
            timer: None,
            next_cooldown: interval,
            executor,
            rx,
            tx_result,
            interval,
        }
    }

    fn absorb(&mut self, update: Update) {
        match update {
            // Already parsed and on screen: nothing left to do, whatever was
            // pending is superseded.
            Update::Synced { text, gen, style } => {
                self.gen = gen;
                self.current_text = text;
                self.current_style = style;
                self.dirty = false;
            }
            Update::Text { text, gen } => {
                if gen < self.gen {
                    return;
                }
                self.gen = gen;
                if self.current_text != text {
                    self.current_text = text;
                    self.dirty = true;
                }
            }
            Update::Style(style) => {
                if self.current_style != *style {
                    self.current_style = *style;
                    self.dirty = true;
                }
            }
        }
    }

    fn parse_now(&mut self) {
        self.dirty = false;
        let start = Instant::now();
        let content = parse_content(
            self.type_,
            &self.current_text,
            self.current_style.clone(),
            &self.highlight_theme,
        );
        let elapsed = start.elapsed();
        super::report_parse(TextViewParseStat {
            synchronous: false,
            bytes: self.current_text.len(),
            elapsed,
        });
        self.next_cooldown = cooldown(self.interval, elapsed);
        _ = self.tx_result.try_send(ParsedResult {
            gen: self.gen,
            content,
        });
    }
}

impl Future for UpdateFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        loop {
            loop {
                match self.rx.poll_next(cx) {
                    Poll::Ready(Some(update)) => self.absorb(update),
                    Poll::Ready(None) => return Poll::Ready(()),
                    Poll::Pending => break,
                }
            }

            if !self.cooling {
                if !self.dirty {
                    // Idle: only an update can wake the task.
                    return Poll::Pending;
                }
                self.parse_now();
                self.cooling = true;
                self.timer = Some(Box::pin(self.executor.timer(self.next_cooldown)));
            }

            // The rx is drained: the only way forward is the cooldown timer.
            match self.timer.as_mut().map(|timer| timer.as_mut().poll(cx)) {
                Some(Poll::Ready(())) => {
                    self.cooling = false;
                    self.timer = None;
                    continue;
                }
                Some(Poll::Pending) | None => return Poll::Pending,
            }
        }
    }
}

pub(crate) struct TextViewState {
    parent_entity: Option<EntityId>,
    tx: Option<smol::channel::Sender<Update>>,
    /// What is on screen, with the text generation it was parsed from.
    parsed: Option<ParsedResult>,
    /// Source text of the displayed content.
    parsed_text: SharedString,
    /// Latest text the view was asked to show.
    current_text: SharedString,
    /// Bumped on every text change; a result of an older generation is stale.
    generation: u64,
    /// The style the background task was last told about.
    last_style: Option<TextViewStyle>,
    focus_handle: Option<FocusHandle>,

    /// The bounds of the text view
    bounds: Bounds<Pixels>,
    /// Line height of the last layout. The selection is kept in pixels, so a
    /// font or size change makes it stale.
    line_height: Pixels,
    /// The local (in TextView) position of the selection: (anchor, head).
    selection_positions: (Option<Point<Pixels>>, Option<Point<Pixels>>),
    /// Is current in selection.
    is_selecting: bool,
    is_selectable: bool,
    /// pi-flash patch (ks7w 二期): selection scope id of this view.
    selection_scope: Option<SharedString>,
    /// pi-flash patch (2026-12-30): same-row merge separator policy, copied
    /// from the TextView at paint time (see [`TextView::selection_join_space`]).
    selection_join_space: bool,
}

impl TextViewState {
    fn new(cx: &mut Context<TextViewState>) -> Self {
        let focus_handle = cx.focus_handle();
        Self {
            parent_entity: None,
            tx: None,
            parsed: None,
            parsed_text: SharedString::default(),
            current_text: SharedString::default(),
            generation: 0,
            last_style: None,
            focus_handle: Some(focus_handle),
            bounds: Bounds::default(),
            line_height: Pixels::default(),
            selection_positions: (None, None),
            is_selecting: false,
            is_selectable: false,
            selection_scope: None,
            selection_join_space: false,
        }
    }
}

impl TextViewState {
    /// Save bounds and drop the selection when the text reflows: a width
    /// change re-wraps every line, and so does a font or size change. Height
    /// alone does not — streaming growth only appends lines below what is
    /// already selected, and a selection made mid-stream must survive it.
    fn update_bounds(&mut self, bounds: Bounds<Pixels>, line_height: Pixels) {
        if self.bounds.size.width != bounds.size.width || self.line_height != line_height {
            self.clear_selection();
        }
        self.bounds = bounds;
        self.line_height = line_height;
    }

    fn clear_selection(&mut self) {
        self.selection_positions = (None, None);
        self.is_selecting = false;
    }

    fn start_selection(&mut self, pos: Point<Pixels>) {
        let pos = pos - self.bounds.origin;
        self.selection_positions = (Some(pos), Some(pos));
        self.is_selecting = true;
    }

    fn update_selection(&mut self, pos: Point<Pixels>) {
        let pos = pos - self.bounds.origin;
        if let (Some(start), Some(_)) = self.selection_positions {
            self.selection_positions = (Some(start), Some(pos))
        }
    }

    fn end_selection(&mut self) {
        self.is_selecting = false;
    }

    pub(crate) fn has_selection(&self) -> bool {
        if let (Some(start), Some(end)) = self.selection_positions {
            start != end
        } else {
            false
        }
    }

    pub(crate) fn is_selectable(&self) -> bool {
        self.is_selectable
    }

    /// Anchor and head of the selection in window coordinates, the point on
    /// the earlier line first. `None` without a selection.
    pub(crate) fn selection_range(&self) -> Option<(Point<Pixels>, Point<Pixels>)> {
        if !self.has_selection() {
            return None;
        }
        let anchor = self.selection_positions.0? + self.bounds.origin;
        let head = self.selection_positions.1? + self.bounds.origin;
        Some(order_points(anchor, head))
    }

    fn selection_text(&self) -> Option<String> {
        let content = self.parsed.as_ref()?.content.as_ref().ok()?;
        Some(content.root_node.selected_text())
    }

    fn tx(&self) -> &smol::channel::Sender<Update> {
        self.tx
            .as_ref()
            .expect("the re-parse channel is created on the first layout")
    }

    /// Parse on the calling thread and show the result in this very frame.
    fn parse_now(
        &mut self,
        type_: TextViewType,
        text: &SharedString,
        style: &TextViewStyle,
        highlight_theme: &Arc<HighlightTheme>,
    ) {
        self.generation += 1;
        self.current_text = text.clone();
        let start = Instant::now();
        let content = parse_content(type_, text, style.clone(), highlight_theme);
        super::report_parse(TextViewParseStat {
            synchronous: true,
            bytes: text.len(),
            elapsed: start.elapsed(),
        });
        self.parsed = Some(ParsedResult {
            gen: self.generation,
            content,
        });
        self.parsed_text = text.clone();
    }

    /// Bring what the view shows in step with `text`. Called on every layout;
    /// returns the channel the background re-parse task listens on.
    ///
    /// How a change is handled depends on how the new text relates to the old:
    /// appended text (streaming) is re-parsed by the background task, throttled;
    /// replaced text is parsed right here so that this very frame shows the new
    /// content — never a stale prefix of it under a reused id (session switch,
    /// branch jump, regeneration at the same position).
    fn sync_text(
        &mut self,
        type_: TextViewType,
        text: &SharedString,
        style: &TextViewStyle,
        highlight_theme: &Arc<HighlightTheme>,
        cx: &mut Context<Self>,
    ) -> smol::channel::Sender<Update> {
        if self.tx.is_none() {
            // First layout: parse in place so the first frame already has content.
            let (tx, rx) = smol::channel::unbounded::<Update>();
            let (tx_result, rx_result) = smol::channel::unbounded::<ParsedResult>();
            self.parse_now(type_, text, style, highlight_theme);
            self.last_style = Some(style.clone());

            let this = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                while let Ok(parsed) = rx_result.recv().await {
                    let Some(state) = this.upgrade() else {
                        // state released, stopping processing
                        break;
                    };
                    _ = state.update(cx, |state, cx| state.apply_parsed(parsed, cx));
                }
            })
            .detach();

            cx.background_spawn(UpdateFuture::new(
                type_,
                style.clone(),
                text.clone(),
                highlight_theme.clone(),
                rx,
                tx_result,
                STREAM_PARSE_INTERVAL,
                cx.background_executor().clone(),
            ))
            .detach();

            self.tx = Some(tx.clone());
            return tx;
        }

        match classify_text_change(&self.current_text, text) {
            TextChange::Unchanged => {}
            TextChange::Append => {
                self.generation += 1;
                self.current_text = text.clone();
                let _ = self.tx().try_send(Update::Text {
                    text: text.clone(),
                    gen: self.generation,
                });
            }
            TextChange::Replace => {
                self.parse_now(type_, text, style, highlight_theme);
                self.clear_selection();
                let _ = self.tx().try_send(Update::Synced {
                    text: text.clone(),
                    gen: self.generation,
                    style: style.clone(),
                });
                self.last_style = Some(style.clone());
            }
        }

        if self.last_style.as_ref() != Some(style) {
            self.last_style = Some(style.clone());
            let _ = self.tx().try_send(Update::Style(Box::new(style.clone())));
        }
        self.tx().clone()
    }

    /// A background parse landed. A result older than the latest requested
    /// text is stale and dropped — a newer one is already on its way, or the
    /// UI thread parsed the newer text itself.
    fn apply_parsed(&mut self, parsed: ParsedResult, cx: &mut Context<Self>) {
        if parsed.gen < self.generation {
            return;
        }
        // Appended text only adds lines below: what is selected keeps its
        // place, so the selection stays. Replaced text re-lays out everything.
        let grown = self.current_text.starts_with(self.parsed_text.as_ref());
        self.parsed_text = self.current_text.clone();
        self.parsed = Some(parsed);
        if !grown {
            self.clear_selection();
        }

        if let Some(parent_entity) = self.parent_entity {
            let app = &mut **cx;
            app.notify(parent_entity);
        }
    }
}

#[derive(IntoElement, Clone)]
pub enum Text {
    String(SharedString),
    TextView(Box<TextView>),
}

impl From<SharedString> for Text {
    fn from(s: SharedString) -> Self {
        Self::String(s)
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self::String(SharedString::from(s.to_string()))
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Self::String(s.into())
    }
}

impl From<TextView> for Text {
    fn from(e: TextView) -> Self {
        Self::TextView(Box::new(e))
    }
}

impl Text {
    /// Set the style for [`TextView`].
    ///
    /// Do nothing if this is `String`.
    pub fn style(self, style: TextViewStyle) -> Self {
        match self {
            Self::String(s) => Self::String(s),
            Self::TextView(e) => Self::TextView(Box::new(e.style(style))),
        }
    }
}

impl RenderOnce for Text {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match self {
            Self::String(s) => s.into_any_element(),
            Self::TextView(e) => e.into_any_element(),
        }
    }
}

impl TextView {
    fn new(
        type_: TextViewType,
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let id: ElementId = id.into();
        let highlight_theme = cx.theme().highlight_theme.clone();
        let state =
            window.use_keyed_state(SharedString::from(format!("{}/state", id)), cx, |_, cx| {
                TextViewState::new(cx)
            });
        Self {
            id,
            type_,
            text: text.into(),
            style: TextViewStyle::default(),
            highlight_theme,
            state,
            selectable: false,
            selection_scope: None,
            selection_join_space: false,
        }
    }

    /// Create a new markdown text view.
    pub fn markdown(
        id: impl Into<ElementId>,
        markdown: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new(TextViewType::Markdown, id, markdown, window, cx)
    }

    /// Create a new html text view.
    pub fn html(
        id: impl Into<ElementId>,
        html: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new(TextViewType::Html, id, html, window, cx)
    }

    /// Create a text view that shows plain text verbatim: line breaks kept, no
    /// markup interpreted. Gives raw text (reasoning traces, tool output) the
    /// same selection as rendered markdown.
    pub fn plain(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new(TextViewType::Plain, id, text, window, cx)
    }

    /// Set the source text of the text view.
    ///
    /// Applied at the next layout: appended text is re-parsed in the
    /// background, replaced text at once.
    pub fn text(mut self, raw: impl Into<SharedString>) -> Self {
        self.text = raw.into();
        self
    }

    /// Set [`TextViewStyle`].
    pub fn style(mut self, style: TextViewStyle) -> Self {
        self.style = style;
        self
    }

    /// Set the text view to be selectable, default is false.
    pub fn selectable(mut self) -> Self {
        self.selectable = true;
        self
    }

    /// pi-flash patch (ks7w 二期): 划选作用域。同一 scope 下的 selectable
    /// TextView 共享一套选区：任一成员起选会清掉其他成员的旧选区，拖动时
    /// 全体成员的 head 同步更新。选区几何仍是窗口坐标的线性区间（见
    /// selection.rs），所以跨成员拖动会自然选中中间整行；Ctrl+C 由
    /// [`take_last_selected_text`] 按文档顺序合并各成员文本。
    pub fn selection_scope(mut self, scope: impl Into<SharedString>) -> Self {
        self.selection_scope = Some(scope.into());
        self
    }

    /// pi-flash patch (2026-12-30): 同 scope 成员同处一视觉行时的拷贝拼接
    /// 符。默认 `false`（直接拼接，适合富段行内碎片）；表格单元格设
    /// `true`（以空格分隔，vendor 表拷贝格式）。
    pub fn selection_join_space(mut self, join_space: bool) -> Self {
        self.selection_join_space = join_space;
        self
    }

    fn on_action_copy(state: &Entity<TextViewState>, cx: &mut App) {
        // no-selection guard: selection_text() returns Some("") otherwise,
        // which would clobber the clipboard with an empty string
        if !state.read(cx).has_selection() {
            return;
        }
        let Some(selected_text) = state.read(cx).selection_text() else {
            return;
        };

        cx.write_to_clipboard(ClipboardItem::new_string(selected_text.trim().to_string()));
    }
}


/// The TextView that most recently started a mouse selection (pi-flash patch:
/// host apps bind a global Ctrl+C fallback — the TextView itself never takes
/// focus, so its own key-context binding can't fire).
struct LastSelectionOwner(Option<Entity<TextViewState>>);

impl gpui::Global for LastSelectionOwner {}

/// pi-flash patch (ks7w 二期): alive members of `scope` (dead weaks pruned).
fn scope_members(cx: &mut App, scope: &SharedString) -> Vec<Entity<TextViewState>> {
    let gs = GlobalState::global_mut(cx);
    gs.scope_members.retain(|(_, w)| w.upgrade().is_some());
    gs.scope_members
        .iter()
        .filter(|(s, _)| s == scope)
        .filter_map(|(_, w)| w.upgrade())
        .collect()
}

/// Register a scoped TextView (once) and drop dead members.
fn register_scope_member(cx: &mut App, scope: &SharedString, state: &Entity<TextViewState>) {
    let id = state.entity_id();
    let gs = GlobalState::global_mut(cx);
    gs.scope_members.retain(|(_, w)| w.upgrade().is_some());
    if !gs.scope_members.iter().any(|(s, w)| {
        s == scope && w.upgrade().is_some_and(|e| e.entity_id() == id)
    }) {
        gs.scope_members.push((scope.clone(), state.downgrade()));
    }
}

/// Start a new drag: every member's local selection collapses to `pos`
/// (window coordinates) as both anchor and head.
fn scope_begin_selection(cx: &mut App, scope: &SharedString, pos: Point<Pixels>) {
    for m in scope_members(cx, scope) {
        m.update(cx, |state, _| {
            state.clear_selection();
            state.start_selection(pos);
        });
    }
}

fn scope_update_selection(cx: &mut App, scope: &SharedString, pos: Point<Pixels>) {
    for m in scope_members(cx, scope) {
        m.update(cx, |state, _| state.update_selection(pos));
    }
}

fn scope_end_selection(cx: &mut App, scope: &SharedString) {
    for m in scope_members(cx, scope) {
        m.update(cx, |state, _| state.end_selection());
    }
}

/// Selected text of every scoped TextView, in document order. Members are
/// grouped into visual rows by vertical overlap (top-aligned table cells and
/// bottom-aligned inline fragments both qualify), rows sorted top→bottom,
/// members within a row sorted left→right. Same-row members join with " "
/// only when either side opted in via `selection_join_space` (table cells),
/// otherwise they concatenate directly (inline paragraph fragments whose
/// surrounding spaces are already in the text). Rows join with "\n".
fn scope_selected_text(cx: &App) -> Option<String> {
    let gs = cx.try_global::<GlobalState>()?;
    let mut parts: Vec<(f32, f32, f32, bool, String)> = Vec::new();
    for (_, weak) in gs.scope_members.iter() {
        let Some(state) = weak.upgrade() else {
            continue;
        };
        let state = state.read(cx);
        if !state.has_selection() {
            continue;
        }
        let Some(text) = state.selection_text() else {
            continue;
        };
        // Root 节点会在子节点换行基础上再补一个 '\n'（单 TextView 拷贝靠
        // 尾部 trim 消化）；跨成员拼接前先削掉各自尾部的换行，行距由
        // 下面的合并逻辑统一给。
        let text = text.trim_matches('\n');
        if text.trim().is_empty() {
            continue;
        }
        parts.push((
            f32::from(state.bounds.origin.y),
            f32::from(state.bounds.origin.x),
            f32::from(state.bounds.size.height),
            state.selection_join_space,
            text.to_string(),
        ));
    }
    if parts.is_empty() {
        return None;
    }
    parts.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    // 按纵向重叠分行：组首成员区间与候选区间交集 ≥ 较短高度一半即同行。
    // 表头/正文行顶对齐（高矮不一行），富段 flex 段底对齐（top 略差），
    // 两种都能归进同一行；相邻行不重叠。
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row_top: f32 = 0.;
    let mut row_h: f32 = 0.;
    for i in 0..parts.len() {
        let (y, _, h, _, _) = parts[i];
        let same_row = rows.last().is_some_and(|_| {
            let overlap = (row_top + row_h).min(y + h) - row_top.max(y);
            (y - row_top).abs() < 1.0 || overlap >= row_h.min(h) * 0.5
        });
        if same_row {
            rows.last_mut().unwrap().push(i);
        } else {
            rows.push(vec![i]);
            row_top = y;
            row_h = h;
        }
    }
    let mut out = String::new();
    for row in rows {
        let mut members = row;
        members.sort_by(|&a, &b| {
            parts[a]
                .1
                .partial_cmp(&parts[b].1)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut prev_join_space = false;
        for (k, &i) in members.iter().enumerate() {
            let (_, _, _, join_space, text) = &parts[i];
            if k > 0 && (prev_join_space || *join_space) && !out.is_empty() {
                out.push(' ');
            }
            out.push_str(text);
            prev_join_space = *join_space;
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    let text = out.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Return the text of the most recent TextView mouse selection, if any.
///
/// `None` when no selection was ever started, or when the owning view has
/// cleared it (outside click / resize / content re-parse) — the check is
/// live, so stale owners are safe.
pub fn take_last_selected_text(cx: &App) -> Option<String> {
    // pi-flash patch (ks7w 二期): 跨 TextView 的作用域选区优先（结合各成员
    // 文本按文档序拼回），无则回落到单视图 owner。
    if let Some(text) = scope_selected_text(cx) {
        return Some(text);
    }
    let owner = cx
        .try_global::<LastSelectionOwner>()
        .and_then(|g| g.0.clone())?;
    let state = owner.read(cx);
    if !state.has_selection() {
        return None;
    }
    let text = state.selection_text()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

impl IntoElement for TextView {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextView {
    type RequestLayoutState = AnyElement;
    // pi-flash patch: prepaint 插自身 hitbox 传给 paint，供起选监听判遮挡
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Text changes are classified in sync_text: replaced content is parsed
        // in place and shows in this very frame, streamed growth goes to the
        // background re-parse task.
        let _ = self.state.update(cx, |state, cx| {
            state.sync_text(self.type_, &self.text, &self.style, &self.highlight_theme, cx)
        });

        let focus_handle = self
            .state
            .read(cx)
            .focus_handle
            .as_ref()
            .expect("focus_handle should init by TextViewState::new");

        let mut el = div()
            .key_context(CONTEXT)
            .track_focus(focus_handle)
            .on_action({
                let state = self.state.clone();
                move |_: &input::Copy, _, cx| {
                    Self::on_action_copy(&state, cx);
                }
            })
            .child(TextViewElement {
                state: self.state.clone(),
            })
            .into_any_element();
        let layout_id = el.request_layout(window, cx);
        (layout_id, el)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // pi-flash patch: Normal 行为 hitbox（不遮挡他人），插入先于子树 →
        // 子元素与本 TextView 同帧后绘元素（宿主悬浮胶囊等 BlockMouse 层）
        // 都在它之后，hit_test 遇 BlockMouse break 时本 hitbox 会被正确截掉
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        request_layout.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint_state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let entity_id = window.current_view();
        let is_selectable = self.selectable;
        let line_height = window.line_height();

        self.state.update(cx, |state, _| {
            state.parent_entity = Some(entity_id);
            state.update_bounds(bounds, line_height);
            state.is_selectable = is_selectable;
            state.selection_scope = self.selection_scope.clone();
            state.selection_join_space = self.selection_join_space;
        });

        GlobalState::global_mut(cx)
            .text_view_state_stack
            .push(self.state.clone());
        request_layout.paint(window, cx);
        GlobalState::global_mut(cx).text_view_state_stack.pop();

        if self.selectable {
            let is_selecting = self.state.read(cx).is_selecting;
            let has_selection = self.state.read(cx).has_selection();

            // pi-flash patch: 起选须尊重 hitbox 遮挡。裸监听收到全窗所有
            // mouse-down，bounds.contains 只答「点在文本区内」不答「文本区
            // 在点击点是否可见」——宿主悬浮胶囊（BlockMouse，后绘）叠在本
            // TextView 上时，胶囊上划选会穿透选中身后的隐藏文本。用
            // prepaint 插的自身 hitbox 判 is_hovered：hit_test 从后往前走，
            // 遇 BlockMouse break，被遮挡者进不了 ids → is_hovered false。
            let hitbox = prepaint_state.clone();
            if let Some(scope) = self.selection_scope.clone() {
                // pi-flash patch (ks7w 二期): 作用域划选（跨 TextView 共一条
                // 选区）。成员登记进全局表；拖动期间只有 driver（起选者）
                // 注册 move/up 监听，其余成员仅参与状态同步。
                register_scope_member(cx, &scope, &self.state);
                let my_id = self.state.entity_id();
                window.on_mouse_event({
                    let scope = scope.clone();
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if !phase.bubble() || event.button != MouseButton::Left {
                            return;
                        }
                        if bounds.contains(&event.position) && hitbox.is_hovered(window) {
                            // 起选：全体成员 anchor = 点击点（各自换算本地
                            // 坐标），旧选区一并清掉；driver = 自己。
                            scope_begin_selection(cx, &scope, event.position);
                            GlobalState::global_mut(cx).scope_selection = Some(ScopeSelection {
                                scope: scope.clone(),
                                driver: my_id,
                                dragging: true,
                            });
                            // 单视图 owner 让位：避免陈旧选区串到 Ctrl+C 兑底
                            cx.set_global(LastSelectionOwner(None));
                            cx.notify(entity_id);
                        } else {
                            // 点不中任何成员 → 清本 scope 全体选区（幂等）
                            let members = scope_members(cx, &scope);
                            let any_hit = members
                                .iter()
                                .any(|m| m.read(cx).bounds.contains(&event.position));
                            if !any_hit {
                                let had = members.iter().any(|m| m.read(cx).has_selection());
                                for m in members {
                                    m.update(cx, |state, _| state.clear_selection());
                                }
                                if GlobalState::global(cx)
                                    .scope_selection
                                    .as_ref()
                                    .is_some_and(|s| s.scope == scope)
                                {
                                    GlobalState::global_mut(cx).scope_selection = None;
                                }
                                if had {
                                    cx.notify(entity_id);
                                }
                            }
                        }
                    }
                });

                let dragging_here = GlobalState::global(cx)
                    .scope_selection
                    .as_ref()
                    .is_some_and(|s| s.scope == scope && s.dragging && s.driver == my_id);
                if dragging_here {
                    window.on_mouse_event({
                        let scope = scope.clone();
                        move |event: &MouseMoveEvent, _, _, cx| {
                            let dragging = GlobalState::global(cx)
                                .scope_selection
                                .as_ref()
                                .is_some_and(|s| s.scope == scope && s.dragging);
                            if !dragging {
                                return;
                            }
                            scope_update_selection(cx, &scope, event.position);
                            cx.notify(entity_id);
                        }
                    });

                    window.on_mouse_event({
                        let scope = scope.clone();
                        move |_: &MouseUpEvent, _, _, cx| {
                            scope_end_selection(cx, &scope);
                            GlobalState::global_mut(cx).scope_selection = None;
                            cx.notify(entity_id);
                        }
                    });
                }
            } else {
                let state = self.state.clone();
                window.on_mouse_event({
                    let state = state.clone();
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if !bounds.contains(&event.position) || !phase.bubble() {
                            return;
                        }
                        // pi-flash patch: 仅左键起选区——右键留给宿主上下文
                        // 菜单，且不得重置已有划选（浏览器同语义）
                        if event.button != MouseButton::Left {
                            return;
                        }
                        if !hitbox.is_hovered(window) {
                            return;
                        }

                        state.update(cx, |state, _| {
                            state.start_selection(event.position);
                        });
                        cx.set_global(LastSelectionOwner(Some(state.clone())));
                        cx.notify(entity_id);
                    }
                });

                if is_selecting {
                    // move to update end position.
                    window.on_mouse_event({
                        let state = state.clone();
                        move |event: &MouseMoveEvent, _, _, cx| {
                            state.update(cx, |state, _| {
                                state.update_selection(event.position);
                            });
                            cx.notify(entity_id);
                        }
                    });

                    // up to end selection
                    window.on_mouse_event({
                        let state = state.clone();
                        move |_: &MouseUpEvent, _, _, cx| {
                            state.update(cx, |state, _| {
                                state.end_selection();
                            });
                            cx.notify(entity_id);
                        }
                    });
                }

                if has_selection {
                    // down outside to clear selection
                    window.on_mouse_event({
                        let state = state.clone();
                        move |event: &MouseDownEvent, _, _, cx| {
                            if bounds.contains(&event.position) {
                                return;
                            }
                            // pi-flash patch: 仅左键清除选区——右键开上下文菜单
                            // 不清划选（浏览器同语义）
                            if event.button != MouseButton::Left {
                                return;
                            }

                            state.update(cx, |state, _| {
                                state.clear_selection();
                            });
                            cx.notify(entity_id);
                        }
                    });
                }
            }
        }
    }
}

pub(crate) fn parse_content(
    type_: TextViewType,
    text: &str,
    style: TextViewStyle,
    highlight_theme: &HighlightTheme,
) -> Result<ParsedContent, SharedString> {
    let mut node_cx = NodeContext {
        style: style.clone(),
        ..NodeContext::default()
    };

    let res = match type_ {
        TextViewType::Markdown => {
            super::format::markdown::parse(text, &style, &mut node_cx, highlight_theme)
        }
        TextViewType::Html => super::format::html::parse(text, &mut node_cx),
        // One paragraph holding the text as is: no markup, line breaks kept.
        TextViewType::Plain => Ok(node::Node::Root {
            children: vec![node::Node::Paragraph(Paragraph::new(text.to_string()))],
        }),
    };
    res.map(move |root_node| ParsedContent { root_node, node_cx })
}
