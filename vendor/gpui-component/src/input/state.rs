//! A text input field that allows the user to enter text.
//!
//! Based on the `Input` example from the `gpui` crate.
//! https://github.com/zed-industries/zed/blob/main/crates/gpui/examples/input.rs
use anyhow::Result;
use gpui::{
    actions, div, point, prelude::FluentBuilder as _, px, Action, App, AppContext, Bounds,
    ClipboardItem, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    Hsla, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    ScrollWheelEvent, SharedString, Styled as _, Subscription, Task, TextRun, UTF16Selection,
    Window,
};
use ropey::{Rope, RopeSlice};
use serde::Deserialize;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use sum_tree::Bias;
use unicode_segmentation::*;

use super::{
    assist::{is_standalone_url, AutoclosedPair, ENTIRE_LINE_META},
    blink_cursor::BlinkCursor,
    change::Change,
    decorations::{DecorationProvider, Decorations},
    element::TextElement,
    fold_map::{
        FoldBufferExt, FoldMap, FoldPoint, FoldSnapshot, InlaySnapshot,
        Point as FoldSpacePoint,
    },
    line_layout::LineLayout,
    mask_pattern::MaskPattern,
    mode::{InputMode, TabSize},
    number_input,
    tab_map::TabSnapshot,
    wrap_map::{WrapMap, WrapPoint},
};
use std::num::NonZeroU32;
use crate::input::{
    element::RIGHT_MARGIN,
    popovers::{ContextMenu, DiagnosticPopover, HoverPopover, MouseContextMenu},
    search::{self, SearchPanel},
    HoverDefinition, Lsp, Position,
};
use crate::input::{RopeExt as _, Selection};
use crate::{
    highlighter::{DiagnosticSet, SyntaxHighlighter},
    history::History, scroll::ScrollbarState, Root,
};
#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = input, no_json)]
pub struct Enter {
    /// Is confirm with secondary.
    pub secondary: bool,
}

actions!(
    input,
    [
        Backspace,
        Delete,
        DeleteToBeginningOfLine,
        DeleteToEndOfLine,
        DeleteToPreviousWordStart,
        DeleteToNextWordEnd,
        Indent,
        Outdent,
        IndentInline,
        OutdentInline,
        MoveUp,
        MoveDown,
        MoveLeft,
        MoveRight,
        MoveHome,
        MoveEnd,
        MovePageUp,
        MovePageDown,
        SelectUp,
        SelectDown,
        SelectLeft,
        SelectRight,
        SelectAll,
        SelectToStartOfLine,
        SelectToEndOfLine,
        SelectToStart,
        SelectToEnd,
        SelectToPreviousWordStart,
        SelectToNextWordEnd,
        ShowCharacterPalette,
        Copy,
        Cut,
        Paste,
        Undo,
        Redo,
        MoveToStartOfLine,
        MoveToEndOfLine,
        MoveToStart,
        MoveToEnd,
        MoveToPreviousWord,
        MoveToNextWord,
        Escape,
        ToggleCodeActions,
        Search,
        SearchReplace,
        GoToDefinition,
    ]
);

#[derive(Clone)]
pub enum InputEvent {
    Change,
    PressEnter { secondary: bool },
    Focus,
    Blur,
}

pub(super) const CONTEXT: &str = "Input";

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("delete", Delete, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-backspace", DeleteToBeginningOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-delete", DeleteToEndOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-backspace", DeleteToPreviousWordStart, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-backspace", DeleteToPreviousWordStart, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-delete", DeleteToNextWordEnd, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-delete", DeleteToNextWordEnd, Some(CONTEXT)),
        KeyBinding::new("enter", Enter { secondary: false }, Some(CONTEXT)),
        KeyBinding::new("secondary-enter", Enter { secondary: true }, Some(CONTEXT)),
        // pi-flash patch：Shift+Enter 也派 Enter{secondary}（意见框换行档
        // 靠 secondary 识别；composer 等非 enter_submits 框走裸换行不变）
        KeyBinding::new("shift-enter", Enter { secondary: true }, Some(CONTEXT)),
        KeyBinding::new("escape", Escape, Some(CONTEXT)),
        KeyBinding::new("up", MoveUp, Some(CONTEXT)),
        KeyBinding::new("down", MoveDown, Some(CONTEXT)),
        KeyBinding::new("left", MoveLeft, Some(CONTEXT)),
        KeyBinding::new("right", MoveRight, Some(CONTEXT)),
        KeyBinding::new("pageup", MovePageUp, Some(CONTEXT)),
        KeyBinding::new("pagedown", MovePageDown, Some(CONTEXT)),
        KeyBinding::new("tab", IndentInline, Some(CONTEXT)),
        KeyBinding::new("shift-tab", OutdentInline, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-]", Indent, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-]", Indent, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-[", Outdent, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-[", Outdent, Some(CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("shift-up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("home", MoveHome, Some(CONTEXT)),
        KeyBinding::new("end", MoveEnd, Some(CONTEXT)),
        KeyBinding::new("shift-home", SelectToStartOfLine, Some(CONTEXT)),
        KeyBinding::new("shift-end", SelectToEndOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-shift-a", SelectToStartOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-shift-e", SelectToEndOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("shift-cmd-left", SelectToStartOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("shift-cmd-right", SelectToEndOfLine, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-shift-left", SelectToPreviousWordStart, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-left", SelectToPreviousWordStart, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-shift-right", SelectToNextWordEnd, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-right", SelectToNextWordEnd, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-a", SelectAll, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-c", Copy, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-x", Cut, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-x", Cut, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-v", Paste, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-a", MoveHome, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-left", MoveHome, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-e", MoveEnd, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-right", MoveEnd, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-z", Undo, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-z", Redo, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-up", MoveToStart, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-down", MoveToEnd, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-left", MoveToPreviousWord, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-right", MoveToNextWord, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-left", MoveToPreviousWord, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-right", MoveToNextWord, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-up", SelectToStart, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-down", SelectToEnd, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-z", Undo, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-y", Redo, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-.", ToggleCodeActions, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-.", ToggleCodeActions, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-f", Search, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-f", Search, Some(CONTEXT)),
        // zed 同款：Ctrl+H 出搜索+替换（替换行展开）
        KeyBinding::new("ctrl-h", SearchReplace, Some(CONTEXT)),
    ]);

    search::init(cx);
    number_input::init(cx);
}

#[derive(Clone)]
pub(super) struct LastLayout {
    /// The visible range (no wrap) of lines in the viewport, the value is row (0-based) index.
    ///
    /// pi-flash patch（折叠）：**显示行**空间（buffer 行 − 之前隐藏行数；
    /// 无折叠时与 buffer 行恒等）。
    pub(super) visible_range: Range<usize>,
    /// The first visible line top position in scroll viewport.
    pub(super) visible_top: Pixels,
    /// The range of byte offset of the visible lines.
    pub(super) visible_range_offset: Range<usize>,
    /// The last layout lines (Only have visible lines).
    pub(super) lines: Rc<Vec<LineLayout>>,
    /// pi-flash patch（dqjd S2）：与 lines 平行的**显示行数据表**（wrap
    /// 链行 / deco doc 行统一形状）——行号栏缓冲行、段区间、展开映射、
    /// shape 输入。几何换算（光标/命中/选区/滚动/IME）全部经
    /// [`InputState::offset_to_display_point`] / [`InputState::display_
    /// point_to_offset`] 收口，本表供渲染与行内定位。
    pub(super) rows: Rc<Vec<DisplayRowData>>,
    /// pi-flash patch（移植）：fold 空间布局开关（链源 = fold 折叠；deco
    /// 态 = false 走 024 旁路）。
    pub(super) fold_mode: bool,
    /// The line_height of text layout, this will change will InputElement painted.
    pub(super) line_height: Pixels,
    /// The wrap width of text layout, this will change will InputElement painted.
    pub(super) wrap_width: Option<Pixels>,
    /// PF-024: 本帧装饰结果（折叠文本 + 样式 + 折叠集）。光标/方向键/点击
    /// 反算共用同一套 doc↔vis 换算（provider 结果存这里，paint 后保留供
    /// 鼠标命中使用）。
    pub(super) decorations: Option<Rc<Decorations>>,
    /// The line number area width of text layout, if not line number, this will be 0px.
    pub(super) line_number_width: Pixels,
    /// pi-flash patch（移植）：zed GutterDimensions——行号左 padding
    /// （ch_width）与右侧折叠符号带宽（ch_width*4）；非行号态 = 0。
    pub(super) gutter_left_padding: Pixels,
    pub(super) gutter_right_padding: Pixels,
    /// The cursor position (top, left) in pixels.
    pub(super) cursor_bounds: Option<Bounds<Pixels>>,
}

/// 显示行数据（dqjd S2）：链显示行（wrap 行）与 deco doc 行的统一形状。
#[derive(Clone)]
pub(super) struct DisplayRowData {
    /// 显示行号（wrap 行；deco 态 = doc 行）。
    pub(super) wrap_row: u32,
    /// 结构行号（tab 行 = fold 行；deco 态 = doc 行）。
    pub(super) tab_row: u32,
    /// 行号栏缓冲行号（续行 = 所属缓冲行）。
    pub(super) buffer_row: u32,
    /// 是否缓冲行首段（行号显示位）。
    pub(super) is_row_start: bool,
    /// 结构行首在 fold 空间的字节（deco 态 = 0）。
    pub(super) row_start_fold: usize,
    /// shape 输入文本（indent + 段）。
    pub(super) text: SharedString,
    /// shape 输入 runs（显示字节空间）。
    pub(super) runs: Vec<TextRun>,
}

impl LastLayout {
    /// Get the line layout for the given display row (0-based, wrap 行).
    pub(crate) fn line(&self, row: usize) -> Option<&LineLayout> {
        let ix = row.checked_sub(self.visible_range.start)?;
        self.lines.get(ix)
    }
}

/// InputState to keep editing state of the [`super::TextInput`].
pub struct InputState {
    pub(super) focus_handle: FocusHandle,
    pub(super) mode: InputMode,
    /// PF-024: Markdown 所见即所得装饰 provider（None = 原路径：doc 文本 +
    /// tree-sitter；非 md 文件/源码态恒为 None，零开销）。
    pub(super) decorations: Option<Rc<dyn DecorationProvider>>,
    /// pi-flash patch（083 结果内编辑，升级必须重套）：行号开关改为
    /// InputState 字段（原长在 CodeEditor mode 变体里，AutoGrow 模式开不了
    /// 行号）——搜索结果段编辑器 = AutoGrow + 行号（Zed multibuffer
    /// gutter 同义）。语义不变，code_editor 默认仍开。
    pub line_number: bool,
    /// pi-flash patch（083）：行号内容 provider——搜索结果段显示**源文件
    /// 行号**（buffer_row 是段内 0 基顺序号）；None = 内建 `row+1`。
    pub line_number_provider: Option<Rc<dyn Fn(u32) -> SharedString>>,
    /// pi-flash patch（083）：行号位数覆盖（None = 按文本行数自算）——
    /// 整个结果集取最宽行号同宽（Zed `widest_line_number()`），段内自算
    /// 会让各段列宽跳动。
    pub line_number_digits: Option<usize>,
    pub(super) text: Rope,
    /// pi-flash patch（移植）：WrapMap 链层（input/wrap_map.rs = zed
    /// wrap_map.rs 移植，同步版）——tab 空间 → 显示行（软换行 SumTree
    /// transforms）；编辑/宽度/字体变化由 sync/set_* 前进。
    pub(super) wrap_map: WrapMap,
    pub(super) history: History<Change>,
    pub(super) blink_cursor: Entity<BlinkCursor>,
    pub(super) loading: bool,
    /// Range in UTF-8 length for the selected text.
    ///
    /// - "Hello 世界💝" = 16
    /// - "💝" = 4
    pub(super) selected_range: Selection,
    pub(super) search_panel: Option<Entity<SearchPanel>>,
    pub(super) searchable: bool,
    /// Range for save the selected word, use to keep word range when drag move.
    pub(super) selected_word_range: Option<Selection>,
    pub(super) selection_reversed: bool,
    /// pi-flash patch（对齐 zed）：autoclose 追踪——自动补入括号对的
    /// overtype（越过）/backspace 成对删除辅助用；随编辑平移（对内编辑平
    /// 移闭合符）、光标移出即失效（见 input/assist.rs）。
    pub(super) autoclosed_pair: Option<AutoclosedPair>,
    /// pi-flash patch（移植）：块级折叠映射（input/fold_map.rs = zed
    /// fold_map.rs 移植；无 LSP 缩进折叠 starts_indent）。仅 code_editor
    /// 且非 md wysiwyg 装饰态启用。
    pub(super) fold_map: FoldMap,
    pub(super) fold_snapshot: FoldSnapshot,
    /// pi-flash patch（移植）：TabMap 链层（input/tab_map.rs = zed
    /// tab_map.rs 移植）——fold 快照上的懒 tab 展开换算；编辑/折叠同步后
    /// 由 [`Self::sync_tab_snapshot`] 前进。
    pub(super) tab_snapshot: TabSnapshot,
    /// pi-flash patch（对齐 zed）：gutter hover 行（缓冲行号）——折叠箭头
    /// hover 显示用；None = 鼠标不在 gutter。
    pub(super) gutter_hover_row: Option<usize>,
    /// k34j（stock markdown 章节折叠）：fence 感知章节表缓存，键 = fold
    /// 快照版本（编辑后失效重扫，每帧 phase 一刷新）。仅 stock md
    /// （无装饰 + language=markdown）使用；wysiwyg 态走 provider 声明表。
    pub(super) md_sections: Option<(usize, std::rc::Rc<Vec<super::fold_map::MdSectionFold>>)>,
    /// The marked range is the temporary insert text on IME typing.
    pub(super) ime_marked_range: Option<Selection>,
    pub(super) last_layout: Option<LastLayout>,
    pub(super) last_cursor: Option<usize>,
    /// The input container bounds
    pub(super) input_bounds: Bounds<Pixels>,
    /// The text bounds
    pub(super) last_bounds: Option<Bounds<Pixels>>,
    pub(super) last_selected_range: Option<Selection>,
    pub(super) selecting: bool,
    pub(super) disabled: bool,
    pub(super) masked: bool,
    pub(super) clean_on_escape: bool,
    /// pi-flash patch：宿主声明「Enter = 提交」的多行框（会话改名卡）——
    /// enter() 不插换行，只 emit PressEnter（wrapper on_submit 链照走）
    pub(super) enter_submits: bool,
    /// pi-flash patch：意见框档——Shift+Enter 插裸换行且不走提交链
    pub(super) shift_enter_newline: bool,
    pub(super) soft_wrap: bool,
    /// v57: 宿主在编辑器外渲染命令/技能 chip（ZCode 原子节点 parity）。
    /// 编辑器文本为空时按退格 = 删除整个 chip（经 on_chip_backspace 回调）
    pub chip_active: bool,
    pub on_chip_backspace: Option<std::rc::Rc<dyn Fn(&mut gpui::App)>>,
    /// PF-025（Markdown 插图）：剪贴板图片粘贴钩子——paste 检测到
    /// `ClipboardEntry::Image` 时优先回调；返回 Some(插入串) = 已消费，
    /// None/无图/无钩子回落原文本粘贴。宿主按文件类型自行决定是否挂载
    /// （如仅 markdown 编辑器）。钩子是纯函数，不得重入实体。
    pub on_image_paste: Option<ImagePasteHook>,
    pub(super) pattern: Option<regex::Regex>,
    pub(super) validate: Option<Box<dyn Fn(&str, &mut Context<Self>) -> bool + 'static>>,
    pub(crate) scroll_handle: ScrollHandle,
    /// The deferred scroll offset to apply on next layout.
    pub(crate) deferred_scroll_offset: Option<Point<Pixels>>,
    pub(super) scroll_state: ScrollbarState,
    /// The size of the scrollable content.
    pub(crate) scroll_size: gpui::Size<Pixels>,

    /// The mask pattern for formatting the input text
    pub(crate) mask_pattern: MaskPattern,
    pub(super) placeholder: SharedString,
    /// pi-flash 追加：光标色覆盖（None = 读主题 `caret`）
    pub(super) caret_color: Option<Hsla>,
    /// pi-flash 追加：占位符色覆盖（None = 读主题 `muted_foreground`）
    pub(super) placeholder_color: Option<Hsla>,
    /// pi-flash 追加：正文文字色覆盖（None = 主题 `foreground`）
    pub(super) text_color: Option<Hsla>,

    /// Popover
    diagnostic_popover: Option<Entity<DiagnosticPopover>>,
    /// Completion/CodeAction context menu
    #[allow(dead_code)]
    pub(super) context_menu: Option<ContextMenu>,
    /// pi-flash：内置右键菜单摘除后仅保留实例（见 context_menu.rs
    /// handle_right_click_menu 的 allow 注释）
    #[allow(dead_code)]
    pub(super) mouse_context_menu: Entity<MouseContextMenu>,
    /// A flag to indicate if we are currently inserting a completion item.
    pub(super) completion_inserting: bool,
    pub(super) hover_popover: Option<Entity<HoverPopover>>,
    /// The LSP definitions locations for "Go to Definition" feature.
    pub(super) hover_definition: HoverDefinition,

    pub lsp: Lsp,

    /// A flag to indicate if we have a pending update to the text.
    ///
    /// If true, will call some update (for example LSP, Syntax Highlight) before render.
    _pending_update: bool,
    /// 大代码文件的全量语法 parse 转后台线程（Zed reparse 模式）：在飞标记 +
    /// 纪元。纪元在语言切换/全文 reset 时递增，作废过期的后台成果。
    bg_parse_in_flight: bool,
    bg_parse_epoch: u64,
    /// A flag to indicate if we should ignore the next completion event.
    pub(super) silent_replace_text: bool,

    /// To remember the horizontal column (x-coordinate) of the cursor position for keep column for move up/down.
    ///
    /// The first element is the x-coordinate (Pixels), preferred to use this.
    /// The second element is the column (usize), fallback to use this.
    pub(super) preferred_column: Option<(Pixels, usize)>,
    _subscriptions: Vec<Subscription>,

    pub(super) _context_menu_task: Task<Result<()>>,
}

impl EventEmitter<InputEvent> for InputState {}

/// PF-025（Markdown 插图）：图片粘贴钩子签名——输入剪贴板图片，返回
/// 要插入编辑器的 markdown 串；None = 不支持/落盘失败，回落文本粘贴。
/// 纯函数（不碰 cx/entity，避免在 paste 持有 &mut self 期间重入崩溃）。
pub type ImagePasteHook = std::rc::Rc<dyn Fn(&gpui::Image) -> Option<String>>;

impl InputState {
    /// Create a Input state with default [`InputMode::SingleLine`] mode.
    ///
    /// See also: [`Self::multi_line`], [`Self::auto_grow`] to set other mode.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let blink_cursor = cx.new(|_| BlinkCursor::new());
        let history = History::new().group_interval(std::time::Duration::from_secs(1));

        let _subscriptions = vec![
            // Observe the blink cursor to repaint the view when it changes.
            cx.observe(&blink_cursor, |_, _, cx| cx.notify()),
            // Blink the cursor when the window is active, pause when it's not.
            cx.observe_window_activation(window, |input, window, cx| {
                if window.is_window_active() {
                    let focus_handle = input.focus_handle.clone();
                    if focus_handle.is_focused(window) {
                        input.blink_cursor.update(cx, |blink_cursor, cx| {
                            blink_cursor.start(cx);
                        });
                    }
                }
            }),
            cx.on_focus(&focus_handle, window, Self::on_focus),
            cx.on_blur(&focus_handle, window, Self::on_blur),
        ];

        let text_style = window.text_style();
        let mouse_context_menu = MouseContextMenu::new(cx.entity(), window, cx);

        Self {
            focus_handle: focus_handle.clone(),
            text: "".into(),
            wrap_map: WrapMap::new(
                TabSnapshot::new(
                    FoldMap::new(InlaySnapshot {
                        buffer: Rope::from(""),
                        version: 0,
                    })
                    .1,
                    NonZeroU32::new(2).unwrap(),
                ),
                text_style.font(),
                text_style.font_size.to_pixels(window.rem_size()),
                None,
                cx,
            ),
            blink_cursor,
            history,
            selected_range: Selection::default(),
            search_panel: None,
            searchable: false,
            selected_word_range: None,
            selection_reversed: false,
            autoclosed_pair: None,
            fold_map: FoldMap::new(InlaySnapshot {
                buffer: Rope::from(""),
                version: 0,
            })
            .0,
            fold_snapshot: FoldMap::new(InlaySnapshot {
                buffer: Rope::from(""),
                version: 0,
            })
            .1,
            tab_snapshot: TabSnapshot::new(
                FoldMap::new(InlaySnapshot {
                    buffer: Rope::from(""),
                    version: 0,
                })
                .1,
                NonZeroU32::new(2).unwrap(),
            ),
            gutter_hover_row: None,
            md_sections: None,
            ime_marked_range: None,
            input_bounds: Bounds::default(),
            selecting: false,
            disabled: false,
            masked: false,
            clean_on_escape: false,
            enter_submits: false,
            shift_enter_newline: false,
            soft_wrap: true,
            chip_active: false,
            on_chip_backspace: None,
            on_image_paste: None,
            loading: false,
            pattern: None,
            validate: None,
            mode: InputMode::SingleLine,
            decorations: None,
            line_number: false,
            line_number_provider: None,
            line_number_digits: None,
            last_layout: None,
            last_bounds: None,
            last_selected_range: None,
            last_cursor: None,
            scroll_handle: ScrollHandle::new(),
            scroll_state: ScrollbarState::default(),
            scroll_size: gpui::size(px(0.), px(0.)),
            deferred_scroll_offset: None,
            preferred_column: None,
            placeholder: SharedString::default(),
            caret_color: None,
            placeholder_color: None,
            text_color: None,
            mask_pattern: MaskPattern::default(),
            lsp: Lsp::default(),
            diagnostic_popover: None,
            context_menu: None,
            mouse_context_menu,
            completion_inserting: false,
            hover_popover: None,
            hover_definition: HoverDefinition::default(),
            silent_replace_text: false,
            _subscriptions,
            _context_menu_task: Task::ready(Ok(())),
            _pending_update: false,
            bg_parse_in_flight: false,
            bg_parse_epoch: 0,
        }
    }

    /// Set Input to use [`InputMode::MultiLine`] mode.
    ///
    /// Default rows is 2.
    pub fn multi_line(mut self) -> Self {
        self.mode = InputMode::MultiLine {
            rows: 2,
            tab: TabSize::default(),
        };
        self
    }

    /// Set Input to use [`InputMode::AutoGrow`] mode with min, max rows limit.
    pub fn auto_grow(mut self, min_rows: usize, max_rows: usize) -> Self {
        self.mode = InputMode::AutoGrow {
            rows: min_rows,
            min_rows: min_rows,
            max_rows: max_rows,
        };
        self
    }

    /// pi-flash patch（046 任务页指令定高）：运行时改 AutoGrow 行数边界。
    /// min == max 即「定高地板」——request_layout 的 min_size 恒为
    /// rows×line_height，不再随内容增长；配合外层 definite 高度
    /// （height: 100% 生效）即得固定高 textarea，内容超出走组件内滚动
    /// （可视区/滚动数学走元素 bounds，见 element prepaint visible_rows，
    /// 与 rows 无关）。同一实体在会话区 / 任务页间切换时由宿主回设边界。
    pub fn set_auto_grow(&mut self, min_rows: usize, max_rows: usize) {
        if let InputMode::AutoGrow {
            rows,
            min_rows: min,
            max_rows: max,
        } = &mut self.mode
        {
            *min = min_rows;
            *max = max_rows;
            *rows = (*rows).clamp(min_rows, max_rows);
        }
    }

    /// Set Input to use [`InputMode::CodeEditor`] mode.
    ///
    /// Default options:
    ///
    /// - line_number: true
    /// - tab_size: 4（zed 对齐，见下方 mode 构造注释）
    /// - hard_tabs: false
    /// - height: full
    ///
    /// If `highlighter` is None, will use the default highlighter.
    ///
    /// Code Editor aim for help used to simple code editing or display, not a full-featured code editor.
    ///
    /// ## Features
    ///
    /// - Syntax Highlighting
    /// - Auto Indent
    /// - Line Number
    /// - Large Text support, up to 50K lines.
    pub fn code_editor(mut self, language: impl Into<SharedString>) -> Self {
        let language: SharedString = language.into();
        self.mode = InputMode::CodeEditor {
            rows: 2,
            // pi-flash patch（对齐 zed）：tab_size 默认 4（zed
            // settings/default.json:1658 全局默认，bash/sh 等多数语言无
            // 覆盖）——组件库旧默认 2 会让 4 空格缩进文件的 indent guide
            // 深度逐级翻倍（每级出两条 guide，用户实测 vs zed 4 条/2 条）。
            // Tab 键插入宽与 tab 字符渲染宽同步随此值。
            tab: TabSize { tab_size: 4, hard_tabs: false },
            language,
            highlighter: Rc::new(RefCell::new(None)),
            line_number: false,
            diagnostics: DiagnosticSet::new(&Rope::new()),
        };
        self.line_number = true;
        self.searchable = true;
        self
    }

    /// Set this input is searchable, default is false (Default true for Code Editor).
    pub fn searchable(mut self, searchable: bool) -> Self {
        debug_assert!(self.mode.is_multi_line());
        self.searchable = searchable;
        self
    }

    /// Set placeholder
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// pi-flash 追加：光标色（盖过主题 `caret`）。None = 跟随主题。
    pub fn caret_color(mut self, color: Option<Hsla>) -> Self {
        self.caret_color = color;
        self
    }

    /// pi-flash 追加：运行时改光标色。
    pub fn set_caret_color(&mut self, color: Option<Hsla>, cx: &mut Context<Self>) {
        if self.caret_color != color {
            self.caret_color = color;
            cx.notify();
        }
    }

    /// pi-flash 追加：占位符色（盖过主题 `muted_foreground`）。None = 跟随主题。
    pub fn placeholder_color(mut self, color: Option<Hsla>) -> Self {
        self.placeholder_color = color;
        self
    }

    /// pi-flash 追加：运行时改占位符色。
    /// pi-flash 追加：正文文字色覆盖（None = 主题 `foreground`）。
    pub fn set_text_color(&mut self, color: Option<Hsla>, cx: &mut Context<Self>) {
        if self.text_color != color {
            self.text_color = color;
            cx.notify();
        }
    }

    pub fn set_placeholder_color(&mut self, color: Option<Hsla>, cx: &mut Context<Self>) {
        if self.placeholder_color != color {
            self.placeholder_color = color;
            cx.notify();
        }
    }

    /// Set enable/disable line number（pi-flash patch（083）：不再限
    /// CodeEditor 模式——AutoGrow 也支持，搜索结果段编辑器用）。
    pub fn line_number(mut self, line_number: bool) -> Self {
        self.line_number = line_number;
        self
    }

    /// Set line number（pi-flash patch（083）：同上改为字段）。
    pub fn set_line_number(&mut self, line_number: bool, _: &mut Window, cx: &mut Context<Self>) {
        if self.line_number != line_number {
            self.line_number = line_number;
            cx.notify();
        }
    }

    /// Set the tab size for the input.
    ///
    /// Only for [`InputMode::MultiLine`] and [`InputMode::CodeEditor`] mode.
    pub fn tab_size(mut self, tab: TabSize) -> Self {
        debug_assert!(self.mode.is_multi_line() || self.mode.is_code_editor());
        match &mut self.mode {
            InputMode::MultiLine { tab: t, .. } => *t = tab,
            InputMode::CodeEditor { tab: t, .. } => *t = tab,
            _ => {}
        }
        self
    }

    /// Set the number of rows for the multi-line Textarea.
    ///
    /// This is only used when `multi_line` is set to true.
    ///
    /// default: 2
    pub fn rows(mut self, rows: usize) -> Self {
        match &mut self.mode {
            InputMode::MultiLine { rows: r, .. } => *r = rows,
            InputMode::AutoGrow {
                max_rows: max_r,
                rows: r,
                ..
            } => {
                *r = rows;
                *max_r = rows;
            }
            _ => {}
        }
        self
    }

    /// Set highlighter language for for [`InputMode::CodeEditor`] mode.
    pub fn set_highlighter(
        &mut self,
        new_language: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        match &mut self.mode {
            InputMode::CodeEditor {
                language,
                highlighter,
                ..
            } => {
                *language = new_language.into();
                *highlighter.borrow_mut() = None;
            }
            _ => {}
        }
        // 语言变了：在飞的后台 parse 即便完成也要作废（树是旧语言的）
        self.bg_parse_epoch += 1;
        self.bg_parse_in_flight = false;
        cx.notify();
    }

    fn reset_highlighter(&mut self, cx: &mut Context<Self>) {
        match &mut self.mode {
            InputMode::CodeEditor { highlighter, .. } => {
                *highlighter.borrow_mut() = None;
            }
            _ => {}
        }
        cx.notify();
    }

    /// 全文 parse 转后台线程的文本长度阈值（约几千行源码）。之下的文件保持
    /// 同步 parse（数 ms，与增量路径同级）；之上的走 background_spawn，主
    /// 线程不再冻结（Zed：sync_parse_timeout 1ms 超时转后台的同款思路）。
    const BG_PARSE_MIN_TEXT_LEN: usize = 256 * 1024;

    /// update_highlighter 的统一入口：满足「代码语言 + 语法树缺失 + 全文超
    /// 阈值」时把全量 parse 挪到后台线程，其余原样走同步增量路径。
    ///
    /// 背景：`SyntaxHighlighter::new` 的 Query 编译 + 首次全文 parse 对大
    /// 代码文件是数百 ms 的主线程冻结（text 语言早已早退，此处管 .rs/.ts
    /// 等真实代码文件的首开与 set_value reset 后的树重建）。
    pub(super) fn update_highlighter(
        &mut self,
        selected_range: &Range<usize>,
        new_text: &str,
        old_text: Option<&Rope>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.highlight_bg_parse(cx) {
            return;
        }
        self.mode
            .update_highlighter(selected_range, &self.text, old_text, new_text, force, cx);
    }

    /// 大代码文件的全文 parse 转后台。返回 true 表示已接管（调用方跳过同
    /// 步 update_highlighter）。
    fn highlight_bg_parse(&mut self, cx: &mut Context<Self>) -> bool {
        let (language, highlighter) = match &self.mode {
            InputMode::CodeEditor {
                language,
                highlighter,
                ..
            } => (language.clone(), highlighter.clone()),
            _ => return false,
        };
        // 纯文本不建树（同 update_highlighter 的早退）；树已在 → 走增量
        if language.as_ref() == "text"
            || highlighter
                .borrow()
                .as_ref()
                .is_some_and(|hl| hl.is_parsed())
        {
            return false;
        }
        if self.text.len() < Self::BG_PARSE_MIN_TEXT_LEN {
            return false;
        }
        // 在飞：等完成回调对比文本后决定换入还是重发，不打断也不重复 spawn
        if self.bg_parse_in_flight {
            return true;
        }

        let epoch = self.bg_parse_epoch;
        self.bg_parse_in_flight = true;
        let parse_text = self.text.clone();
        let check_text = parse_text.clone();
        cx.spawn(async move |this, cx| {
            // Query 编译 + 全文 parse 都在后台线程：LanguageRegistry 是
            // LazyLock+Mutex（非 gpui Global），tree-sitter 各类型 Send，
            // 成品 SyntaxHighlighter 整体搬回主线程换入。
            let parsed = cx
                .background_spawn(async move {
                    let mut hl = SyntaxHighlighter::new(&language);
                    hl.update(None, &parse_text);
                    hl
                })
                .await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |st, cx| {
                    st.bg_parse_in_flight = false;
                    // 期间语言切了或文本又动了 → 成果作废；树仍缺则标记
                    // pending，渲染帧用最新文本重发（持续编辑下逐轮收敛）
                    let fresh = st.bg_parse_epoch == epoch && st.text.eq(&check_text);
                    if !fresh {
                        if matches!(&st.mode, InputMode::CodeEditor { highlighter, .. }
                            if highlighter.borrow().as_ref().is_none_or(|hl| !hl.is_parsed()))
                        {
                            st._pending_update = true;
                            cx.notify();
                        }
                        return;
                    }
                    if let InputMode::CodeEditor { highlighter, .. } = &st.mode {
                        *highlighter.borrow_mut() = Some(parsed);
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        true
    }

    #[inline]
    pub fn diagnostics(&self) -> Option<&DiagnosticSet> {
        self.mode.diagnostics()
    }

    #[inline]
    pub fn diagnostics_mut(&mut self) -> Option<&mut DiagnosticSet> {
        self.mode.diagnostics_mut()
    }

    /// Set placeholder
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Find which line and sub-line the given offset belongs to, along with the position within that sub-line.
    ///
    /// Returns:
    ///
    /// - The index of the line (zero-based) containing the offset.
    /// - The index of the sub-line (zero-based) within the line containing the offset.
    /// - The position of the offset.
    #[allow(unused)]
    // ================= 显示换算收口（dqjd S2，zed DisplayMap 对应物） =================
    //
    // 所有消费点（光标/命中/选区/滚动/IME/移动）的唯一换算入口：
    // buffer offset ↔ 显示点（显示行, 行内显示字节列）。
    // deco 态（024 md，S3 前旁路）= doc 行 + vis 列（行数不变，doc_to_vis）；
    // 其余走 wrap 链（fold → tab → wrap）。

    /// buffer offset → 显示点。
    pub(super) fn offset_to_display_point(
        &self,
        layout: &LastLayout,
        offset: usize,
        bias: Bias,
    ) -> (u32, usize) {
        // dqjd S3：deco 态折叠已进链（空占位符 Transform），统一走 wrap 链
        // ——024 的 doc_to_vis 旁路换算删除。
        let _ = layout;
        let offset = offset.min(self.text.len());
        let wrap = self.wrap_map.snapshot();
        let p = self.text.offset_to_point(offset);
        let wp = wrap.make_wrap_point(FoldSpacePoint::new(p.row as u32, p.column as u32), bias);
        (wp.row(), wp.column() as usize)
    }

    /// 显示点 → fold 点。tab 反算 = zed collapse_tabs 移植（dqjd S1，
    /// 带 bias 守卫）；点击消费用 `Bias::Left`——tab 空白内恒落 tab 起点
    /// （zed DisplayPoint::to_point 同款）。行级表反算（−indent +seg_start
    /// → expanded_to_source 过半落右）是移植发明，行首 tab 段 0-1 下溢崩
    /// 进程（pi-flash-0q4q，真机崩 crash-1796337777），已删——三处鼠标
    /// 点换算（index_for_mouse_position/fold_pos_for_mouse/utf16 命中）
    /// 与光标移动统一走本链。
    pub(super) fn display_point_to_fold_point(
        &self,
        layout: &LastLayout,
        row: u32,
        col: usize,
        bias: Bias,
    ) -> FoldPoint {
        // dqjd S3：统一 wrap 链（deco 折叠已进链）
        let _ = layout;
        let wrap = self.wrap_map.snapshot();
        // 列钳到本显示行长（越列越行会被 find 落进后续变换）
        let col = col.min(wrap.line_len(row) as usize);
        let tp = wrap.to_tab_point(WrapPoint::new(row, col as u32));
        let (fp, _, _) = wrap.tab_snapshot.tab_point_to_fold_point(tp, bias);
        fp
    }

    /// 显示点 → buffer offset。
    pub(super) fn display_point_to_offset(
        &self,
        layout: &LastLayout,
        row: u32,
        col: usize,
        bias: Bias,
    ) -> usize {
        let fp = self.display_point_to_fold_point(layout, row, col, bias);
        let wrap = self.wrap_map.snapshot();
        let fold_off = fp.to_offset(&wrap.tab_snapshot.fold_snapshot);
        wrap.tab_snapshot
            .fold_snapshot
            .fold_offset_to_buffer(fold_off)
    }

    pub(super) fn line_and_position_for_offset(
        &self,
        offset: usize,
    ) -> (usize, usize, Option<Point<Pixels>>) {
        let Some(last_layout) = &self.last_layout else {
            return (0, 0, None);
        };
        let line_height = last_layout.line_height;

        // pi-flash patch（dqjd S2）：经显示换算收口——offset → 显示点 →
        // 行内 x（显示行等高，y 闭式解）
        let (disp_row, disp_col) = self.offset_to_display_point(last_layout, offset, Bias::Right);
        let ix = (disp_row as usize).saturating_sub(last_layout.visible_range.start);
        if let Some(line) = last_layout.lines.get(ix) {
            if let Some(pos) = line.position_for_index(disp_col, line_height) {
                let y = last_layout.visible_top + disp_row as f32 * line_height;
                let adjusted_pos = point(pos.x + last_layout.line_number_width, y + pos.y);
                return (ix, 0, Some(adjusted_pos));
            }
        }
        (0, 0, None)
    }

    /// Set the text of the input field.
    ///
    /// And the selection_range will be reset to 0..0.
    ///
    /// 多行走专用 reset 路径：全文灌入（打开文件/自动重载）不需要经过
    /// 「utf16 全文 range 统计 → replace_text_in_range → InputEdit」的编辑
    /// 管线——那条路对大文件是 O(全文) 的双程字符迭代（4.6MB ≈ 24ms×2，
    /// 见 050 滚动优化 §二）。单行保留原路径：mask/validate 是单行特性，
    /// 且单行不会有大文本。
    pub fn set_value(
        &mut self,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode.is_single_line() {
            self.history.ignore = true;
            // pi-flash patch（051）：`set_value` 是**宿主程序化赋值**入口，
            // 不得被 disabled 拦下。单行分支走 `replace_text` →
            // `replace_text_in_range`，那里首行 `if self.disabled { return }`
            // 会把整句丢掉——只读字段因此永远显示旧值（内置模型详情「点哪个
            // 都显示上一次那个模型」的根因）。disabled 该挡的是用户输入
            // （按键/IME/replace_text_in_range 自身那几条路径），不是这里。
            let was_disabled = std::mem::replace(&mut self.disabled, false);
            self.replace_text(value, window, cx);
            self.disabled = was_disabled;
            self.history.ignore = false;
            // Ensure cursor to end when set text（v57: 菜单接受后光标应停在
            // 插入命令之后）
            self.selected_range = (self.text.len()..self.text.len()).into();
            // Move scroll to top
            self.scroll_handle.set_offset(point(px(0.), px(0.)));
            cx.notify();
            return;
        }

        // pi-flash patch（051）：多行同样不能整句丢弃（同单行理由——
        // 程序化赋值必须落，用户输入由 replace_text_in_range 自己的守卫拦）。
        // 临时解禁整个赋值体，末尾恢复。
        let lifted_disabled = std::mem::replace(&mut self.disabled, false);

        self.history.ignore = true;
        self.pause_blink_cursor(cx);

        let text = Rope::from(value.into().as_ref());
        if let Some(diagnostics) = self.mode.diagnostics_mut() {
            diagnostics.reset(&text)
        }
        let new_len = text.len();
        self.text = text;
        // pi-flash patch（移植）：整文替换，折叠映射整体重建（zed 换
        // buffer 同款）
        {
            let (map, snapshot) = FoldMap::new(InlaySnapshot {
                buffer: self.text.clone(),
                version: 0,
            });
            self.fold_map = map;
            self.fold_snapshot = snapshot;
            let tab_size = self
                .mode
                .tab_size()
                .map_or(2u32, |t| (t.tab_size as u32).max(1));
            self.tab_snapshot =
                TabSnapshot::new(self.fold_snapshot.clone(), NonZeroU32::new(tab_size).unwrap());
        }
        self.wrap_map.reset(self.tab_snapshot.clone(), cx);
        // 高亮器置 None，语法树重建延迟到渲染帧的 update_highlighter
        // （text 语言不会建；代码语言沿用原先的全量 parse 行为）。
        self.reset_highlighter(cx);
        // Ensure cursor to end when set text（v57: 多行同样到末尾——菜单
        // 接受后光标应停在插入命令之后）
        self.selected_range = (new_len..new_len).into();
        self.ime_marked_range = None;
        self.update_preferred_column();
        self.lsp.reset();
        self._pending_update = true;
        self.mode
            .update_auto_grow(self.wrap_map.snapshot().max_point().row() as usize + 1);
        self.update_search(cx);
        // Move scroll to top
        self.scroll_handle.set_offset(point(px(0.), px(0.)));
        self.history.ignore = false;
        self.disabled = lifted_disabled;

        cx.emit(InputEvent::Change);
        cx.notify();
    }

    /// 外部改动重载（023 watcher 自动重载 / 冲突横幅「重新加载」）：整文
    /// 换新，但**保留视图位置与光标**。
    ///
    /// Zed 的外部 reload 保留 anchor：缓冲区文本是 diff 就地改的，光标/
    /// 选区/滚动自然跟随改动之外的区域。gpui-component 没有 diff 管线，
    /// 这里用「字节偏移 + 滚动像素」近似，越界部分由 clip_offset /
    /// update_scroll_offset 钳制。
    ///
    /// 不能用 set_value 充数：它的「光标到末尾 + 滚动归零」是给程序化赋值
    /// （菜单/草稿/切换）用的语义——拿它灌外部改动，磁盘每存一次就跳一次
    /// 屏，阅读位置全丢。
    pub fn reload_value(
        &mut self,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cursor = self.cursor();
        let scroll = self.scroll_handle.offset();
        self.set_value(value, window, cx);
        // 光标锚点：字符边界钳制（外部新文本可能在锚点处被改）
        let cursor = self.text.clip_offset(cursor, Bias::Left);
        self.set_cursor_offset(cursor, cx);
        // set_cursor_offset → scroll_to 会挪滚动位：还原到重载前的视图位置，
        // 再让 update_scroll_offset 把它钳进新的滚动范围内
        self.scroll_handle.set_offset(scroll);
        self.update_scroll_offset(None, cx);
    }

    /// Insert text at the current cursor position.
    ///
    /// And the cursor will be moved to the end of inserted text.
    pub fn insert(
        &mut self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        let range_utf16 = self.range_to_utf16(&(self.cursor()..self.cursor()));
        self.replace_text_in_range_silent(Some(range_utf16), &text, window, cx);
        self.selected_range = (self.selected_range.end..self.selected_range.end).into();
    }

    /// Replace text at the current cursor position.
    ///
    /// And the cursor will be moved to the end of replaced text.
    pub fn replace(
        &mut self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        self.replace_text_in_range_silent(None, &text, window, cx);
        self.selected_range = (self.selected_range.end..self.selected_range.end).into();
    }

    fn replace_text(
        &mut self,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        let range = 0..self.text.chars().map(|c| c.len_utf16()).sum();
        self.replace_text_in_range_silent(Some(range), &text, window, cx);
        self.reset_highlighter(cx);
    }

    /// Set with disabled mode.
    ///
    /// See also: [`Self::set_disabled`], [`Self::is_disabled`].
    #[allow(unused)]
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Set with password masked state.
    ///
    /// Only for [`InputMode::SingleLine`] mode.
    pub fn masked(mut self, masked: bool) -> Self {
        debug_assert!(self.mode.is_single_line());
        self.masked = masked;
        self
    }

    /// Set the password masked state of the input field.
    ///
    /// Only for [`InputMode::SingleLine`] mode.
    pub fn set_masked(&mut self, masked: bool, _: &mut Window, cx: &mut Context<Self>) {
        debug_assert!(self.mode.is_single_line());
        self.masked = masked;
        cx.notify();
    }

    /// Set true to clear the input by pressing Escape key.
    pub fn clean_on_escape(mut self) -> Self {
        self.clean_on_escape = true;
        self
    }

    /// pi-flash patch：多行框声明「Enter = 提交」——enter() 不再插入换行，
    /// 仅 emit `InputEvent::PressEnter`（宿主 on_submit 链）。用于「多行
    /// 显示（长标题折行）但单行语义（标题不该含换行）」的输入框，如会话
    /// 改名卡；普通多行框（composer 等）不受影响。
    pub fn enter_submits(mut self) -> Self {
        self.enter_submits = true;
        self
    }

    /// pi-flash patch：意见框档——Shift+Enter 插裸换行且不走提交链，
    /// 裸 Enter 照旧提交（PressEnter emit）。默认 false（改名卡等
    /// 保持 Shift+Enter 同提交语义）
    pub fn shift_enter_newline(mut self) -> Self {
        self.shift_enter_newline = true;
        self
    }

    /// Set the soft wrap mode for multi-line input, default is true.
    pub fn soft_wrap(mut self, wrap: bool) -> Self {
        debug_assert!(self.mode.is_multi_line());
        self.soft_wrap = wrap;
        self
    }

    /// Update the soft wrap mode for multi-line input, default is true.
    pub fn set_soft_wrap(&mut self, wrap: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.set_soft_wrap_cx(wrap, cx);
    }

    /// PF 2026-10-14：无 window 变体（window 参数在上游签名里本就被忽略）——
    /// app 的渲染帧同步点（sync_live_decorations）手里只有 `Context<Self>`。
    pub fn set_soft_wrap_cx(&mut self, wrap: bool, cx: &mut Context<Self>) {
        debug_assert!(self.mode.is_multi_line());
        self.soft_wrap = wrap;
        if wrap {
            let wrap_width = self
                .last_layout
                .as_ref()
                .and_then(|b| b.wrap_width)
                .unwrap_or(self.input_bounds.size.width);

            self.wrap_map.set_wrap_width(Some(wrap_width), cx);

            // Reset scroll to left 0
            let mut offset = self.scroll_handle.offset();
            offset.x = px(0.);
            self.scroll_handle.set_offset(offset);
        } else {
            self.wrap_map.set_wrap_width(None, cx);
        }
        cx.notify();
    }

    /// PF-024: 挂/摘 Markdown 所见即所得装饰 provider。挂上后每帧 prepaint
    /// 调 `decorate` 拿折叠文本与样式；摘掉（None）立即回到原路径。无需
    /// window：下一帧 prepaint 自然读到（切换方自行 `cx.notify()` 重绘）。
    pub fn set_decorations(&mut self, decorations: Option<Rc<dyn DecorationProvider>>) {
        self.decorations = decorations;
    }

    /// PF-024: 是否挂着装饰 provider（app 渲染帧幂等同步用）。
    pub fn has_decorations(&self) -> bool {
        self.decorations.is_some()
    }

    /// pi-flash patch（083）：行号开关读取（字段化后全模式可用）。
    pub fn show_line_number(&self) -> bool {
        self.line_number
    }

    /// Set the regular expression pattern of the input field.
    ///
    /// Only for [`InputMode::SingleLine`] mode.
    pub fn pattern(mut self, pattern: regex::Regex) -> Self {
        debug_assert!(self.mode.is_single_line());
        self.pattern = Some(pattern);
        self
    }

    /// Set the regular expression pattern of the input field with reference.
    ///
    /// Only for [`InputMode::SingleLine`] mode.
    pub fn set_pattern(
        &mut self,
        pattern: regex::Regex,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        debug_assert!(self.mode.is_single_line());
        self.pattern = Some(pattern);
    }

    /// Set the validation function of the input field.
    ///
    /// Only for [`InputMode::SingleLine`] mode.
    pub fn validate(mut self, f: impl Fn(&str, &mut Context<Self>) -> bool + 'static) -> Self {
        debug_assert!(self.mode.is_single_line());
        self.validate = Some(Box::new(f));
        self
    }

    /// Set true to show indicator at the input right.
    ///
    /// Only for [`InputMode::SingleLine`] mode.
    pub fn set_loading(&mut self, loading: bool, _: &mut Window, cx: &mut Context<Self>) {
        debug_assert!(self.mode.is_single_line());
        self.loading = loading;
        cx.notify();
    }

    /// Set the default value of the input field.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        let text: SharedString = value.into();
        self.text = Rope::from(text.as_str());
        if let Some(diagnostics) = self.mode.diagnostics_mut() {
            diagnostics.reset(&self.text)
        }
        self._pending_update = true;
        self
    }

    /// Return the value of the input field.
    pub fn value(&self) -> SharedString {
        SharedString::new(self.text.to_string())
    }

    /// Return the value without mask.
    pub fn unmask_value(&self) -> SharedString {
        self.mask_pattern.unmask(&self.text.to_string()).into()
    }

    /// Return the text [`Rope`] of the input field.
    pub fn text(&self) -> &Rope {
        &self.text
    }

    /// Return the (0-based) [`Position`] of the cursor.
    pub fn cursor_position(&self) -> Position {
        let offset = self.cursor();
        self.text.offset_to_position(offset)
    }

    /// Set (0-based) [`Position`] of the cursor.
    ///
    /// This will move the cursor to the specified line and column, and update the selection range.
    pub fn set_cursor_position(
        &mut self,
        position: impl Into<Position>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position: Position = position.into();
        let offset = self.text.position_to_offset(&position);

        self.move_to(offset, cx);
        self.update_preferred_column();
        self.focus(window, cx);
    }

    /// Set the cursor to a byte offset (UTF-8), no focus steal, no window
    /// needed（031 @ 补全：菜单确认后光标落在插入 token 之后——Enter 路径
    /// 没有 &mut Window，set_cursor_position 用不了）。
    pub fn set_cursor_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.move_to(offset, cx);
        self.update_preferred_column();
    }

    /// Focus the input field.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        self.blink_cursor.update(cx, |cursor, cx| {
            cursor.start(cx);
        });
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor()), cx);
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor()), cx);
    }

    // pi-flash patch（对齐 zed）：Shift+↑/↓ 按**显示行**逐行延伸并保持列。
    // 上游按逻辑行首尾跳（start_of_line/end_of_line）——软换行下一次跳过
    // 整个段落，且每次都落行尾/下一行第 2 字符、从不保列。换算与光标
    // 上下移动共用一套，见 movement.rs `select_vertical`。
    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_vertical(-1, cx);
    }

    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_vertical(1, cx);
    }

    /// PF 023：公开读当前选区（byte offsets）。字段是 pub(super)，app 侧
    /// （编辑器状态栏选中态实时统计）只能走本 getter；纯只读无副作用，
    /// 升级复核点（vendor 重新时需重贴）。
    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.start..self.selected_range.end
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = (0..self.text.len()).into();
        cx.notify();
    }

    /// Select an arbitrary byte range of the current text (PF project panel
    /// inline rename: files select the stem, directories the whole name —
    /// Zed project_panel rename_impl parity).
    pub fn set_selected_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        // pi-flash patch（crash-1797691024）：公开入口统一钳到字符边界——
        // 字符中间的脏光标是后续退格 push_history 切片 panic 的直接燃料。
        let range = self.clip_range_to_boundaries(range);
        let start = range.start;
        // pi-flash patch：光标移出自动补入括号对即失效追踪（同 move_to）
        self.autoclose_invalidate_outside(start);
        self.selected_range = range.into();
        self.selection_reversed = false;
        cx.notify();
    }

    /// Select a byte range with the caret anchored at the range **start**
    /// (reversed selection): `cursor()` 返回 start、滚动保起点可见——
    /// 全选态要露出名称头部的改名框用（PF select_all_on_focus：光标落
    /// 最前而非最后，2026-10-13）。
    pub fn set_selected_range_reversed(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        // pi-flash patch（crash-1797691024）：同 set_selected_range 钳边界。
        let range = self.clip_range_to_boundaries(range);
        let start = range.start;
        // pi-flash patch：光标移出自动补入括号对即失效追踪（同 move_to）
        self.autoclose_invalidate_outside(start);
        self.selected_range = range.into();
        self.selection_reversed = true;
        cx.notify();
    }

    pub(super) fn select_to_start(
        &mut self,
        _: &SelectToStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_to(0, cx);
    }

    pub(super) fn select_to_end(
        &mut self,
        _: &SelectToEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.text.len();
        self.select_to(end, cx);
    }

    pub(super) fn select_to_start_of_line(
        &mut self,
        _: &SelectToStartOfLine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.start_of_line();
        self.select_to(offset, cx);
    }

    pub(super) fn select_to_end_of_line(
        &mut self,
        _: &SelectToEndOfLine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.end_of_line();
        self.select_to(offset, cx);
    }

    pub(super) fn select_to_previous_word(
        &mut self,
        _: &SelectToPreviousWordStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.previous_start_of_word();
        self.select_to(offset, cx);
    }

    pub(super) fn select_to_next_word(
        &mut self,
        _: &SelectToNextWordEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.next_end_of_word();
        self.select_to(offset, cx);
    }

    /// Return the start offset of the previous word.
    pub(super) fn previous_start_of_word(&mut self) -> usize {
        let offset = self.selected_range.start;
        let offset = self.offset_from_utf16(self.offset_to_utf16(offset));
        // FIXME: Avoid to_string
        let left_part = self.text.slice(0..offset).to_string();

        UnicodeSegmentation::split_word_bound_indices(left_part.as_str())
            .filter(|(_, s)| !s.trim_start().is_empty())
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    /// Return the next end offset of the next word.
    pub(super) fn next_end_of_word(&mut self) -> usize {
        let offset = self.cursor();
        let offset = self.offset_from_utf16(self.offset_to_utf16(offset));
        let right_part = self.text.slice(offset..self.text.len()).to_string();

        UnicodeSegmentation::split_word_bound_indices(right_part.as_str())
            .find(|(_, s)| !s.trim_start().is_empty())
            .map(|(i, s)| offset + i + s.len())
            .unwrap_or(self.text.len())
    }

    /// Get start of line byte offset of cursor.
    ///
    /// pi-flash patch（dqjd S2，对齐 zed stop_at_soft_wraps）：显示行首
    /// （软换行段首；无软换行 = buffer 行首）。无布局兜底 buffer 行首。
    pub(super) fn start_of_line(&self) -> usize {
        if self.mode.is_single_line() {
            return 0;
        }
        let Some(last_layout) = &self.last_layout else {
            let row = self.text.offset_to_point(self.cursor()).row;
            return self.text.line_start_offset(row);
        };
        let (row, _) = self.offset_to_display_point(last_layout, self.cursor(), Bias::Left);
        self.display_point_to_offset(last_layout, row, 0, Bias::Left)
    }

    /// Get end of line byte offset of cursor.
    ///
    /// pi-flash patch（dqjd S2，对齐 zed）：显示行尾（软换行段尾）。
    pub(super) fn end_of_line(&self) -> usize {
        if self.mode.is_single_line() {
            return self.text.len();
        }
        let Some(last_layout) = &self.last_layout else {
            let row = self.text.offset_to_point(self.cursor()).row;
            return self.text.line_end_offset(row);
        };
        let (row, _) = self.offset_to_display_point(last_layout, self.cursor(), Bias::Right);
        let len = self.wrap_map.snapshot().line_len(row) as usize;
        self.display_point_to_offset(last_layout, row, len, Bias::Right)
    }

    /// Get start line of selection start or end (The min value).
    ///
    /// This is means is always get the first line of selection.
    fn start_of_line_of_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if self.mode.is_single_line() {
            return 0;
        }

        let mut offset =
            self.previous_boundary(self.selected_range.start.min(self.selected_range.end));
        if self.text.char_at(offset) == Some('\r') {
            offset += 1;
        }

        let line = self
            .text_for_range(self.range_to_utf16(&(0..offset + 1)), &mut None, window, cx)
            .unwrap_or_default()
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        line
    }

    /// Get indent string of next line.
    ///
    /// To get current and next line indent, to return more depth one.
    pub(super) fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        // v57: chip 模式（宿主在编辑器外渲染命令/技能原子 chip）下，编辑器
        // 文本为空时退格 = 删除整个 chip。回调 defer：动作处理期间本实体
        // 处于租用中，宿主同步 set_value 会双重租约 panic
        if self.chip_active && self.text.len() == 0 && self.ime_marked_range.is_none() {
            if let Some(cb) = self.on_chip_backspace.clone() {
                cx.defer(move |cx| cb(cx));
            }
            return;
        }
        if self.selected_range.is_empty() {
            // pi-flash patch（对齐 zed）：光标紧贴自动补入括号对 → 成对删除
            // （zed 仅对 autoclosed region 生效；普通括号退格删单字符）
            if self.backspace_delete_pair(window, cx) {
                self.pause_blink_cursor(cx);
                return;
            }
            // pi-flash patch（对齐 zed）：行首缩进区内退格 → 退到上一制表位
            if self.backspace_outdent_stop(window, cx) {
                self.pause_blink_cursor(cx);
                return;
            }
            self.select_to(self.previous_boundary(self.cursor()), cx)
        }
        self.replace_text_in_range(None, "", window, cx);
        self.pause_blink_cursor(cx);
    }

    pub(super) fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor()), cx)
        }
        self.replace_text_in_range(None, "", window, cx);
        self.pause_blink_cursor(cx);
    }

    pub(super) fn delete_to_beginning_of_line(
        &mut self,
        _: &DeleteToBeginningOfLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut offset = self.start_of_line();
        if offset == self.cursor() {
            offset = offset.saturating_sub(1);
        }
        self.replace_text_in_range_silent(
            Some(self.range_to_utf16(&(offset..self.cursor()))),
            "",
            window,
            cx,
        );

        self.pause_blink_cursor(cx);
    }

    pub(super) fn delete_to_end_of_line(
        &mut self,
        _: &DeleteToEndOfLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut offset = self.end_of_line();
        if offset == self.cursor() {
            offset = (offset + 1).clamp(0, self.text.len());
        }
        self.replace_text_in_range_silent(
            Some(self.range_to_utf16(&(self.cursor()..offset))),
            "",
            window,
            cx,
        );
        self.pause_blink_cursor(cx);
    }

    pub(super) fn delete_previous_word(
        &mut self,
        _: &DeleteToPreviousWordStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.previous_start_of_word();
        self.replace_text_in_range_silent(
            Some(self.range_to_utf16(&(offset..self.cursor()))),
            "",
            window,
            cx,
        );
        self.pause_blink_cursor(cx);
    }

    pub(super) fn delete_next_word(
        &mut self,
        _: &DeleteToNextWordEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.next_end_of_word();
        self.replace_text_in_range_silent(
            Some(self.range_to_utf16(&(self.cursor()..offset))),
            "",
            window,
            cx,
        );
        self.pause_blink_cursor(cx);
    }

    pub(super) fn enter(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_action_for_context_menu(Box::new(action.clone()), window, cx) {
            return;
        }

        if self.mode.is_multi_line() {
            // pi-flash patch（对齐 zed）：code_editor 换行走输入辅助
            // （input/assist.rs：列表续行族——`- ` 后换行自动续、`1.` 递增、
            // `- [ ] ` 任务续行、空列表项 Enter 退列表；默认缩进改 zed 语义：
            // 当前行缩进截到光标列，贴缩进末尾时清残留空白）；
            // 非 code_editor（composer 等）维持裸换行，行为不变
            if self.enter_submits {
                // pi-flash patch：意见框档——Shift+Enter 插裸换行并提前
                // 返回（不 emit PressEnter，不触发宿主 on_submit 链）；
                // 裸 Enter 照旧不插换行、走末尾提交
                if self.shift_enter_newline && (action.secondary || window.modifiers().shift) {
                    self.replace_text_in_range_silent(None, "\n", window, cx);
                    self.pause_blink_cursor(cx);
                    return;
                }
                // pi-flash patch：宿主声明 Enter = 提交的多行框（会话改名
                // 卡）：不插换行，只走末尾的 PressEnter emit（wrapper
                // on_submit 链）；Shift+Enter 同语义（换行路径全封）
            } else if window.modifiers().shift {
                // pi-flash patch（038-4 回归修复）：非提交多行框 Shift+Enter
                // = 纯换行且提前返回，不 emit PressEnter——composer 的发送
                // 链靠裸 Enter 的 emit（宿主剥 \n 发送），shift-enter 落进
                // emit 会命中宿主 on_submit_secondary（Ctrl+Enter 语义）
                // 误发送（InputPanel 事故：9a6eb733 给 shift-enter 加绑定后）
                self.replace_text_in_range_silent(None, "\n", window, cx);
                self.pause_blink_cursor(cx);
                return;
            } else if self.mode.is_code_editor() {
                self.enter_newline_assist(window, cx);
            } else {
                self.replace_text_in_range_silent(None, "\n", window, cx);
            }
            self.pause_blink_cursor(cx);
        } else {
            // Single line input, just emit the event (e.g.: In a modal dialog to confirm).
            cx.propagate();
        }

        cx.emit(InputEvent::PressEnter {
            secondary: action.secondary,
        });
    }

    pub(super) fn indent_inline(
        &mut self,
        _: &IndentInline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.indent(false, window, cx);
    }

    pub(super) fn indent_block(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        self.indent(true, window, cx);
    }

    pub(super) fn outdent_inline(
        &mut self,
        _: &OutdentInline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.outdent(false, window, cx);
    }

    pub(super) fn outdent_block(
        &mut self,
        _: &Outdent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.outdent(true, window, cx);
    }

    pub(super) fn indent(&mut self, block: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_size) = self.mode.tab_size() else {
            cx.propagate();
            return;
        };

        let tab_indent = tab_size.to_string();
        let selected_range = self.selected_range;
        let mut added_len = 0;
        let is_selected = !self.selected_range.is_empty();

        if is_selected || block {
            let start_offset = self.start_of_line_of_selection(window, cx);
            let mut offset = start_offset;

            let selected_text = self
                .text_for_range(
                    self.range_to_utf16(&(offset..selected_range.end)),
                    &mut None,
                    window,
                    cx,
                )
                .unwrap_or("".into());

            for line in selected_text.split('\n') {
                self.replace_text_in_range_silent(
                    Some(self.range_to_utf16(&(offset..offset))),
                    &tab_indent,
                    window,
                    cx,
                );
                added_len += tab_indent.len();
                // +1 for "\n", the `\r` is included in the `line`.
                offset += line.len() + tab_indent.len() + 1;
            }

            if is_selected {
                self.selected_range = (start_offset..selected_range.end + added_len).into();
            } else {
                self.selected_range =
                    (selected_range.start + added_len..selected_range.end + added_len).into();
            }
        } else {
            // Selected none
            let offset = self.selected_range.start;
            self.replace_text_in_range_silent(
                Some(self.range_to_utf16(&(offset..offset))),
                &tab_indent,
                window,
                cx,
            );
            added_len = tab_indent.len();

            self.selected_range =
                (selected_range.start + added_len..selected_range.end + added_len).into();
        }
    }

    pub(super) fn outdent(&mut self, block: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_size) = self.mode.tab_size() else {
            cx.propagate();
            return;
        };

        let tab_indent = tab_size.to_string();
        let selected_range = self.selected_range;
        let mut removed_len = 0;
        let is_selected = !self.selected_range.is_empty();

        if is_selected || block {
            let start_offset = self.start_of_line_of_selection(window, cx);
            let mut offset = start_offset;

            let selected_text = self
                .text_for_range(
                    self.range_to_utf16(&(offset..selected_range.end)),
                    &mut None,
                    window,
                    cx,
                )
                .unwrap_or("".into());

            for line in selected_text.split('\n') {
                if line.starts_with(tab_indent.as_ref()) {
                    self.replace_text_in_range_silent(
                        Some(self.range_to_utf16(&(offset..offset + tab_indent.len()))),
                        "",
                        window,
                        cx,
                    );
                    removed_len += tab_indent.len();

                    // +1 for "\n"
                    offset += line.len().saturating_sub(tab_indent.len()) + 1;
                } else {
                    offset += line.len() + 1;
                }
            }

            if is_selected {
                self.selected_range =
                    (start_offset..selected_range.end.saturating_sub(removed_len)).into();
            } else {
                self.selected_range = (selected_range.start.saturating_sub(removed_len)
                    ..selected_range.end.saturating_sub(removed_len))
                    .into();
            }
        } else {
            // Selected none
            let start_offset = self.selected_range.start;
            let offset = self.start_of_line_of_selection(window, cx);
            let offset = self.offset_from_utf16(self.offset_to_utf16(offset));
            // FIXME: To improve performance
            if self
                .text
                .slice(offset..self.text.len())
                .to_string()
                .starts_with(tab_indent.as_ref())
            {
                self.replace_text_in_range_silent(
                    Some(self.range_to_utf16(&(offset..offset + tab_indent.len()))),
                    "",
                    window,
                    cx,
                );
                removed_len = tab_indent.len();
                let new_offset = start_offset.saturating_sub(removed_len);
                self.selected_range = (new_offset..new_offset).into();
            }
        }
    }

    pub(super) fn clean(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text("", window, cx);
        self.selected_range = (0..0).into();
        self.scroll_to(0, cx);
    }

    pub(super) fn escape(&mut self, action: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_action_for_context_menu(Box::new(action.clone()), window, cx) {
            return;
        }

        if self.ime_marked_range.is_some() {
            self.unmark_text(window, cx);
        }

        if self.clean_on_escape {
            return self.clean(window, cx);
        }

        cx.propagate();
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // If there have IME marked range and is empty (Means pressed Esc to abort IME typing)
        // Clear the marked range.
        if let Some(ime_marked_range) = &self.ime_marked_range {
            if ime_marked_range.len() == 0 {
                self.ime_marked_range = None;
            }
        }

        self.selecting = true;
        let offset = self.index_for_mouse_position(event.position);

        // pi-flash patch（移植）：点击折叠占位符 `⋯` → 展开该块（zed
        // fold_placeholder on_click unfold 同语义）——点击位置落在某显示行
        // 的占位符字节区间内即触发
        if event.button == MouseButton::Left && self.fold_snapshot.has_folds() {
            if let Some((disp_row, local_col)) = self.fold_pos_for_mouse(event.position) {
                let hit = self
                    .fold_snapshot
                    .placeholder_ranges_in_row(disp_row as u32)
                    .iter()
                    .any(|r| r.contains(&local_col));
                if hit {
                    self.selecting = false;
                    let buf_row = self
                        .fold_snapshot
                        .row_to_buffer_row(disp_row as u32);
                    self.fold_map_unfold_at(buf_row, cx);
                    cx.notify();
                    return;
                }
            }
        }

        // pi-flash patch（对齐 zed）：gutter 折叠箭头点击 → toggle fold
        // （Disclosure toggle_callback 语义；命中带 = 折叠符号带 right_padding）。
        // k34j：md deco 态——可折叠判定走声明表（dec.section_folds，缩进
        // 启发式对顶格 md 标题不触发）；展开 → 按声明区间+占位文本折叠
        // （fold_map_fold_range），折叠态由快照持有、下帧对账自然收敛。
        if event.button == MouseButton::Left {
            if let Some(row) = self.gutter_arrow_hit(event.position) {
                let folded = self.fold_snapshot.is_line_folded(row as u32)
                    || self.fold_starts_at_row(row as u32);
                let dec_sections = self
                    .last_layout
                    .as_ref()
                    .and_then(|l| l.decorations.as_ref())
                    .map(|d| &d.section_decl);
                let declared = dec_sections
                    .and_then(|sections| sections.iter().find(|s| s.row == row as u32))
                    .map(|s| (s.range.clone(), s.collapsed_text.clone()));
                // k34j：stock markdown 走章节表（md_foldable_row；缓存由
                // phase 一每帧刷新，此处只读）；非 md 维持缩进启发式
                let foldable = folded
                    || declared.is_some()
                    || (dec_sections.is_none()
                        && if self.md_stock_editor() {
                            self.md_foldable_row(row as u32)
                        } else {
                            self.text.starts_indent(row as u32)
                        });
                if foldable {
                    self.selecting = false;
                    if folded {
                        self.fold_map_unfold_at(row as u32, cx);
                    } else if let Some((range, text)) = declared {
                        self.fold_map_fold_range(range, text, cx);
                    } else {
                        self.fold_map_fold_at(row as u32, cx);
                    }
                    cx.notify();
                    return;
                }
            }
        }

        if self.handle_click_hover_definition(event, offset, window, cx) {
            return;
        }

        // Double click to select word
        if event.button == MouseButton::Left && event.click_count == 2 {
            self.select_word(offset, window, cx);
            return;
        }

        // Show Mouse context menu
        if event.button == MouseButton::Right {
            // pi-flash：右键菜单由宿主实现（编辑器容器监听 RightButton 弹
            // app 自有菜单，与文件树同款）；内置 MouseContext（英文
            // PopupMenu）摘除，只保留「无选区时移动光标」语义
            if !self.selected_range.contains(offset) {
                self.move_to(offset, cx);
            }
            return;
        }

        if event.modifiers.shift {
            self.select_to(offset, cx);
        } else {
            self.move_to(offset, cx)
        }
    }

    pub(super) fn on_mouse_up(
        &mut self,
        _: &MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.selecting = false;
        self.selected_word_range = None;
    }

    pub(super) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // pi-flash patch（对齐 zed）：gutter hover 行跟踪（折叠箭头 hover
        // 显隐；zed gutter_hovered 同语义，整条 gutter 命中）
        let hover_row = if self.mode.is_code_editor() && self.last_bounds.is_some() {
            let in_gutter = self
                .last_bounds
                .as_ref()
                .zip(self.last_layout.as_ref())
                .is_some_and(|(bounds, layout)| {
                    let inner_x = event.position.x - bounds.origin.x;
                    inner_x >= px(0.) && inner_x < layout.line_number_width
                });
            if in_gutter {
                self.buffer_row_at_mouse_y(event.position)
            } else {
                None
            }
        } else {
            None
        };
        if self.gutter_hover_row != hover_row {
            self.gutter_hover_row = hover_row;
            cx.notify();
        }

        // Show diagnostic popover on mouse move
        let offset = self.index_for_mouse_position(event.position);
        self.handle_mouse_move(offset, event, window, cx);

        if self.mode.is_code_editor() {
            if let Some(diagnostic) = self
                .mode
                .diagnostics()
                .and_then(|set| set.for_offset(offset))
            {
                if let Some(diagnostic_popover) = self.diagnostic_popover.as_ref() {
                    if diagnostic_popover.read(cx).diagnostic.range == diagnostic.range {
                        diagnostic_popover.update(cx, |this, cx| {
                            this.show(cx);
                        });

                        return;
                    }
                }

                self.diagnostic_popover = Some(DiagnosticPopover::new(diagnostic, cx.entity(), cx));
                cx.notify();
            } else {
                if let Some(diagnostic_popover) = self.diagnostic_popover.as_mut() {
                    diagnostic_popover.update(cx, |this, cx| {
                        this.check_to_hide(event.position, cx);
                    })
                }
            }
        }
    }

    pub(super) fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = self
            .last_layout
            .as_ref()
            .map(|layout| layout.line_height)
            .unwrap_or(window.line_height());
        let delta = event.delta.pixel_delta(line_height);
        self.update_scroll_offset(Some(self.scroll_handle.offset() + delta), cx);
        self.diagnostic_popover = None;
    }

    fn update_scroll_offset(&mut self, offset: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let mut offset = offset.unwrap_or(self.scroll_handle.offset());

        let safe_y_range =
            (-self.scroll_size.height + self.input_bounds.size.height).min(px(0.0))..px(0.);
        let safe_x_range =
            (-self.scroll_size.width + self.input_bounds.size.width).min(px(0.0))..px(0.);

        offset.y = if self.mode.is_single_line() {
            px(0.)
        } else {
            offset.y.clamp(safe_y_range.start, safe_y_range.end)
        };
        offset.x = offset.x.clamp(safe_x_range.start, safe_x_range.end);
        self.scroll_handle.set_offset(offset);
        cx.notify();
    }

    pub(crate) fn scroll_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(last_layout) = self.last_layout.as_ref() else {
            return;
        };
        let Some(bounds) = self.last_bounds.as_ref() else {
            return;
        };

        let mut scroll_offset = self.scroll_handle.offset();
        let line_height = last_layout.line_height;


        // pi-flash patch（dqjd S2）：显示换算收口——显示行恒等高，y 闭式解
        let (disp_row, disp_col) = self.offset_to_display_point(last_layout, offset, Bias::Right);
        let row_offset_y = disp_row as f32 * line_height;

        // zed scroll/autoscroll.rs `autoscroll_horizontally`：水平调整只在
        // 目标行确属当前可见行时才索引 layouts（head.row() >= start_row &&
        // head.row() < start_row + layouts.len()），守卫不过直接跳过。
        // 此处同谓词 = checked_sub + get。裸减法必崩的场景：SearchPanel
        // replace_all 在 replace_text_in_range_silent 后调 scroll_to(0)，
        // last_layout 仍是上一帧的（visible_range 停在旧滚动位），目标行 0
        // 在其上方 → usize 下溢 → panic unwind 出 FFI 边界 → abort
        // （2026-11-20 md 替换全部即崩，crash-*.log 全同栈）。
        if let Some(line) = disp_row
            .checked_sub(last_layout.visible_range.start as u32)
            .and_then(|vis_ix| last_layout.lines.get(vis_ix as usize))
        {
            // Check to scroll horizontally（列 = 显示字节列，shape 同坐标系）
            if let Some(pos) = line.position_for_index(disp_col, line_height) {
                let bounds_width = bounds.size.width - last_layout.line_number_width;
                let col_offset_x = pos.x;
                if col_offset_x - RIGHT_MARGIN < -scroll_offset.x {
                    // If the position is out of the visible area, scroll to make it visible
                    scroll_offset.x = -col_offset_x + RIGHT_MARGIN;
                } else if col_offset_x + RIGHT_MARGIN > -scroll_offset.x + bounds_width {
                    scroll_offset.x = -(col_offset_x - bounds_width + RIGHT_MARGIN);
                }
            }
        }

        // Check if row_offset_y is out of the viewport
        // If row offset is not in the viewport, scroll to make it visible
        //
        // PF 鬼畜振荡修复（2026-10-15，composer 多行光标移动）：edge 固定
        // 3 行、视口 H < 2×edge（composer 3~5 行高必中）时上下「安全区」
        // 重叠为空——两支的解互落对方触发区（0→-edge→H-2·edge→-edge…），
        // move_to 每次光标移动都重算一次 → 滚动位逐键翻转、auto_grow 容器
        // 3↔4 行交替（快速连按即鬼畜）。边距钳到半视口保证安全区非空；
        // 解再钳进内容滚动范围——内容放得下时不裁顶（此前光标贴底行会把
        // 首行推出视口外且停在那里）。
        let edge_height = (3 * line_height).min(bounds.size.height / 2.0);
        // 显示行总数（wrap 链 max_row + 1；deco 态 = doc 行数，行数一致）
        let total_display_rows = self.wrap_map.snapshot().max_point().row() as usize + 1;
        let max_scroll_up = f32::from(
            total_display_rows as f32 * line_height - bounds.size.height,
        )
        .max(0.0);
        if row_offset_y - edge_height < -scroll_offset.y {
            // Scroll up
            scroll_offset.y = (-row_offset_y + edge_height).clamp(px(-max_scroll_up), px(0.));
        } else if row_offset_y + edge_height > -scroll_offset.y + bounds.size.height {
            // Scroll down
            scroll_offset.y =
                (-(row_offset_y - bounds.size.height + edge_height)).clamp(px(-max_scroll_up), px(0.));
        }

        scroll_offset.x = scroll_offset.x.min(px(0.));
        // 光标已可见时不重写滚动位：滚轮走 update_scroll_offset，钳的是含
        // 垫底（scroll_size 多出半视口空底）的范围，可以把末行停进视口中部；
        // 此处若无条件把 offset 重钳进纯内容范围并落 deferred，点击这个可见
        // 行就会把停好的位拽回内容底——该行瞬移到屏幕底部（2026-10-16）。
        // 内容钳制只属于上面两支的「解」，不作用于用户停好的滚动位。
        if scroll_offset != self.scroll_handle.offset() {
            self.deferred_scroll_offset = Some(scroll_offset);
            cx.notify();
        }
    }

    pub(super) fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            let selected_text = self.text.slice(self.selected_range).to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(selected_text));
            return;
        }

        // pi-flash patch（对齐 zed）：code_editor 空选区 = 整行复制（含行
        // 尾换行；剪贴板带 entire-line 标记）；composer 等输入维持吞键
        if !self.mode.is_code_editor() {
            return;
        }
        cx.write_to_clipboard(self.whole_line_clipboard_item());
    }

    pub(super) fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            let selected_text = self.text.slice(self.selected_range).to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(selected_text));

            self.replace_text_in_range_silent(None, "", window, cx);
            return;
        }

        // pi-flash patch（对齐 zed）：code_editor 空选区 = 整行剪切（整行
        // 复制同款语义，删除当前行含行尾换行；末行删到行尾）
        if !self.mode.is_code_editor() {
            return;
        }
        let item = self.whole_line_clipboard_item();
        let range = self.whole_line_range();
        cx.write_to_clipboard(item);
        if !range.is_empty() {
            self.replace_text_in_range_silent(
                Some(self.range_to_utf16(&(range.start..range.end))),
                "",
                window,
                cx,
            );
        }
    }

    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        // PF-025：宿主挂了图片粘贴钩子且剪贴板含图时优先走图片路径；
        // 钩子返回 None（格式不支持/落盘失败）回落文本粘贴。插入由本方法
        // 用 self 完成（钩子是纯函数，不可重入实体）。
        if let Some(hook) = self.on_image_paste.clone() {
            let image = cx.read_from_clipboard().and_then(|item| {
                item.entries().iter().find_map(|e| match e {
                    gpui::ClipboardEntry::Image(img) => Some(img.clone()),
                    _ => None,
                })
            });
            if let Some(md_text) = image.as_ref().and_then(|img| hook(img)) {
                self.replace_text_in_range_silent(None, &md_text, window, cx);
                return;
            }
        }
        if let Some(clipboard) = cx.read_from_clipboard() {
            let mut new_text = clipboard.text().unwrap_or_default();
            // v57: Windows 剪贴板 CRLF 归一为 LF（bare CR 进塑形管线 fail-fast）
            if new_text.contains('\r') {
                new_text = new_text.replace("\r\n", "\n").replace('\r', "\n");
            }
            if !self.mode.is_multi_line() {
                new_text = new_text.replace('\n', "");
            }

            // pi-flash patch（对齐 zed edit_for_markdown_paste）：markdown
            // 选区上粘贴独立 URL → [选区](url)；选区本身是 URL 或空选区
            // 走普通路径（zed 同款）
            if self.lang_name_is("markdown")
                && !self.selected_range.is_empty()
                && is_standalone_url(&new_text)
            {
                let old_text = self
                    .text
                    .slice(self.selected_range.start..self.selected_range.end)
                    .to_string();
                if !is_standalone_url(&old_text) {
                    new_text = format!("[{}]({})", old_text, new_text);
                }
            }

            // pi-flash patch（对齐 zed auto_indent_on_paste）：代码语言多行
            // 粘贴按上下文重缩进（markdown 关——zed markdown config 同款；
            // Block 模式近似见 assist.rs reindent_for_paste）
            if self.lang_assist().is_some_and(|l| l.auto_indent_on_paste) && new_text.contains('\n')
            {
                new_text = self.reindent_for_paste(&new_text);
            }

            // pi-flash patch（对齐 zed）：整行复制 + 空选区 → 插到当前行上
            // 方（zed clipboard.rs entire_line 分支），光标落回原列。外部
            // 复制内容无标记，走普通路径不受影响
            if self.mode.is_code_editor()
                && self.selected_range.is_empty()
                && !new_text.is_empty()
                && clipboard.metadata().map(String::as_str) == Some(ENTIRE_LINE_META)
            {
                let cursor = self.cursor();
                let row = self.text.offset_to_point(cursor).row;
                let line_start = self.text.line_start_offset(row);
                let col = cursor - line_start;
                self.replace_text_in_range_silent(
                    Some(self.range_to_utf16(&(line_start..line_start))),
                    &new_text,
                    window,
                    cx,
                );
                let cur = (line_start + col).min(self.text.len());
                self.selected_range = (cur..cur).into();
                self.update_preferred_column();
                cx.notify();
                return;
            }

            self.replace_text_in_range_silent(None, &new_text, window, cx);
            self.scroll_to(self.cursor(), cx);
        }
    }

    /// pi-flash patch（真实崩溃 crash-1797691024，2026-12-15）：字节区间钳到
    /// 字符边界。来源多样的区间（utf16 往返、IME marked、携带的脏光标）
    /// 可能落进多字节字符中间——ropey 切片只收边界索引，裸 slice 即 panic。
    /// start=Left（floor）/ end=Right（ceil）与 `RopeExt::replace` 内部裁剪
    /// 同口径，保证 push_history 的 old_text 与实删区间恒相等；空选区落在
    /// 字符中间时展开为该字符区间（floor..ceil），退格即整字删除。
    /// 升级复核点（vendor 重新时需重贴）。
    fn clip_range_to_boundaries(&self, range: Range<usize>) -> Range<usize> {
        let len = self.text.len();
        let start = range.start.min(len);
        let end = range.end.max(start).min(len);
        self.text.clip_offset(start, Bias::Left)..self.text.clip_offset(end, Bias::Right)
    }

    fn push_history(&mut self, text: &Rope, range: &Range<usize>, new_text: &str) {
        if self.history.ignore {
            return;
        }

        let old_text = text.slice(range.clone()).to_string();

        let new_range = range.start..range.start + new_text.len();

        self.history
            .push(Change::new(range.clone(), &old_text, new_range, new_text));
    }

    pub(super) fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.history.ignore = true;
        if let Some(changes) = self.history.undo() {
            for change in changes {
                let range_utf16 = self.range_to_utf16(&change.new_range.into());
                self.replace_text_in_range_silent(Some(range_utf16), &change.old_text, window, cx);
            }
        }
        self.history.ignore = false;
    }

    pub(super) fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.history.ignore = true;
        if let Some(changes) = self.history.redo() {
            for change in changes {
                let range_utf16 = self.range_to_utf16(&change.old_range.into());
                self.replace_text_in_range_silent(Some(range_utf16), &change.new_text, window, cx);
            }
        }
        self.history.ignore = false;
    }

    /// v57: 是否存在纵向溢出——仅此时渲染滚动条（无溢出时滚动条是噪音）。
    /// AutoGrow 行数随内容增长、max_rows 封顶：`rows` 即可视行数，行数
    /// 超出即溢出。CodeEditor/MultiLine 的 `rows` 会被 `update_auto_grow`
    /// 覆写成内容行数（其 early-return 只排除 SingleLine），不能当可视
    /// 行数用——按内容实高（折行行数×行高）对视口实高（last_bounds）
    /// 实测比较；否则文件编辑器恒判无溢出、滚动条永不出现（v60 修）。
    pub fn has_vertical_overflow(&self) -> bool {
        if !self.mode.is_multi_line() {
            return false;
        }
        // pi-flash patch（dqjd S2）：行数 = wrap 链显示行数
        let display_rows = self.wrap_map.snapshot().max_point().row() as usize + 1;
        // pi-flash patch（046 定高）：min==max 定高模式下 rows 是地板不是可视
        // 行数（高度由外层容器钉死），rows 比较会提前/永远误判——落回下方
        // bounds 实测口径（与非 auto-grow 分支同式）
        if self.mode.is_auto_grow() && self.mode.min_rows() != self.mode.max_rows() {
            return display_rows > self.mode.rows();
        }
        let (Some(bounds), Some(layout)) =
            (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return false;
        };
        layout.line_height * display_rows as f32 > bounds.size.height
    }

    /// Get byte offset of the cursor.
    ///
    /// The offset is the UTF-8 offset.
    pub fn cursor(&self) -> usize {
        if let Some(ime_marked_range) = &self.ime_marked_range {
            return ime_marked_range.end;
        }

        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub(crate) fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        // If the text is empty, always return 0
        if self.text.len() == 0 {
            return 0;
        }

        let (Some(bounds), Some(last_layout)) =
            (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };

        let line_height = last_layout.line_height;
        let line_number_width = last_layout.line_number_width;

        // TIP: About the IBeam cursor
        //
        // If cursor style is IBeam, the mouse mouse position is in the middle of the cursor (This is special in OS)

        // The position is relative to the bounds of the text input
        //
        // bounds.origin:
        //
        // - included the input padding.
        // - included the scroll offset.
        let inner_position = position - bounds.origin - point(line_number_width, px(0.));

        // pi-flash patch（dqjd S2）：显示行等高闭式定位（zed point_for_
        // position 同语义——display 行等高，y 直商行高），行内列经显示行
        // 数据表反算 buffer offset（tab 段内过半落 tab 后，同旧 half-split）。
        let rel_y = inner_position.y - last_layout.visible_top;
        if rel_y < px(0.) {
            return 0;
        }
        let ix = ((rel_y / line_height).floor() as usize)
            .min(last_layout.rows.len().saturating_sub(1));
        if last_layout.rows.get(ix).is_none() {
            return self.text.len();
        }
        let Some(line_layout) = last_layout.lines.get(ix) else {
            return self.text.len();
        };
        let pos = inner_position - point(px(0.), last_layout.visible_top + ix as f32 * line_height);
        let d = line_layout.closest_index_for_x(pos.x);

        // zed point_for_position → DisplayPoint::to_point 同构：显示列直接
        // 进链（wrap→tab→fold；tab 反算 = zed collapse_tabs，Bias::Left 落
        // tab 起点）。行级表反算（−indent +seg_start → expanded_to_source
        // 过半落右）是移植发明，行首 tab 段 0-1 下溢崩进程（pi-flash-0q4q
        // 真机 crash-1796337777），已删——点击/移动与光标统一走链。
        let abs_row = (last_layout.visible_range.start + ix) as u32;
        self.display_point_to_offset(last_layout, abs_row, d, Bias::Left)
            .min(self.text.len())
    }

    /// pi-flash patch（移植）：鼠标位置 → (显示行, 行内字节列)——折叠
    /// 占位符命中判定用。
    pub(super) fn fold_pos_for_mouse(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let last_layout = self.last_layout.as_ref()?;
        let bounds = self.last_bounds.as_ref()?;
        let line_height = last_layout.line_height;
        let inner_position = position - bounds.origin - point(last_layout.line_number_width, px(0.));
        // pi-flash patch（dqjd S2）：等高闭式定位；占位符判定按**结构行**
        // （tab 行——软换行续行也归所属 fold 行）
        let rel_y = inner_position.y - last_layout.visible_top;
        if rel_y < px(0.) {
            return None;
        }
        let ix = ((rel_y / line_height).floor() as usize)
            .min(last_layout.rows.len().saturating_sub(1));
        last_layout.rows.get(ix)?;
        let line_layout = last_layout.lines.get(ix)?;
        let pos = inner_position - point(px(0.), last_layout.visible_top + ix as f32 * line_height);
        let d = line_layout.closest_index_for_x(pos.x);
        // 同 index_for_mouse_position：链换算（Bias::Left），返回 fold 结构
        // 行 + 行内字节（折叠占位符命中判定消费）
        let abs_row = (last_layout.visible_range.start + ix) as u32;
        let fp = self.display_point_to_fold_point(last_layout, abs_row, d, Bias::Left);
        Some((fp.row() as usize, fp.column() as usize))
    }

    /// pi-flash patch（折叠）：鼠标位置的显示行 → 缓冲行（gutter 判定用）。
    fn buffer_row_at_mouse_y(&self, position: Point<Pixels>) -> Option<usize> {
        let last_layout = self.last_layout.as_ref()?;
        let bounds = self.last_bounds.as_ref()?;
        let inner_y = position.y - bounds.origin.y;
        let rel = ((inner_y - last_layout.visible_top) / last_layout.line_height).floor();
        if rel < 0. {
            return None;
        }
        last_layout
            .rows
            .get(rel as usize)
            .map(|r| r.buffer_row as usize)
    }

    /// pi-flash patch（移植）：gutter 折叠符号命中区 = 右侧折叠符号带
    /// （zed prepaint_crease_toggles：width - right_padding .. width）
    /// → 缓冲行。仅 code_editor。
    pub(super) fn gutter_arrow_hit(&self, position: Point<Pixels>) -> Option<usize> {
        if !self.mode.is_code_editor() {
            return None;
        }
        let last_layout = self.last_layout.as_ref()?;
        let bounds = self.last_bounds.as_ref()?;
        let inner_x = position.x - bounds.origin.x;
        if inner_x < px(0.) || inner_x >= last_layout.line_number_width {
            return None;
        }
        if inner_x < last_layout.line_number_width - last_layout.gutter_right_padding {
            return None;
        }
        self.buffer_row_at_mouse_y(position)
    }

    /// Select the text from the current cursor position to the given offset.
    ///
    /// The offset is the UTF-8 offset.
    ///
    /// Ensure the offset use self.next_boundary or self.previous_boundary to get the correct offset.
    pub(crate) fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        // pi-flash patch（crash-1797691024）：选区头钳回字符边界（鼠标/
        // 换算来源的中间偏移不让落进选区）。
        let offset = self
            .text
            .clip_offset(offset.clamp(0, self.text.len()), Bias::Left);
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };

        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = (self.selected_range.end..self.selected_range.start).into();
        }

        // Ensure keep word selected range
        if let Some(word_range) = self.selected_word_range.as_ref() {
            if self.selected_range.start > word_range.start {
                self.selected_range.start = word_range.start;
            }
            if self.selected_range.end < word_range.end {
                self.selected_range.end = word_range.end;
            }
        }
        // pi-flash patch：目标列（preferred_column）跟随**选区头**，上游仅
        // 空选区时重算。Shift+↑/↓ 现按 preferred_column 保列（movement.rs
        // select_vertical），而 Shift+←/→、词选、行首尾选、鼠标拖选 /
        // shift+点击都经本函数移动选区头——不重算则目标列停在起选处，
        // 接着 Shift+↑/↓ 选区头会横跳回锚点列。纵向路径在 select_to 之后
        // 自行恢复原目标列（select_vertical，保持粘性不漂）。
        self.update_preferred_column();
        cx.notify()
    }

    /// Select the word at the given offset.
    ///
    /// The offset is the UTF-8 offset.
    ///
    /// FIXME: When click on a non-word character, the word is not selected.
    fn select_word(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        #[inline(always)]
        fn is_word(c: char) -> bool {
            c.is_alphanumeric() || matches!(c, '_')
        }

        let mut start = offset;
        let mut end = start;
        let prev_text = self
            .text_for_range(self.range_to_utf16(&(0..start)), &mut None, window, cx)
            .unwrap_or_default();
        let next_text = self
            .text_for_range(
                self.range_to_utf16(&(end..self.text.len())),
                &mut None,
                window,
                cx,
            )
            .unwrap_or_default();

        let prev_chars = prev_text.chars().rev();
        let next_chars = next_text.chars();

        let pre_chars_count = prev_chars.clone().count();
        for (ix, c) in prev_chars.enumerate() {
            if !is_word(c) {
                break;
            }

            if ix < pre_chars_count {
                start = start.saturating_sub(c.len_utf8());
            }
        }

        for (_, c) in next_chars.enumerate() {
            if !is_word(c) {
                break;
            }

            end += c.len_utf8();
        }

        if start == end {
            return;
        }

        self.selected_range = (start..end).into();
        self.selected_word_range = Some(self.selected_range);
        cx.notify()
    }

    /// Unselects the currently selected text.
    pub fn unselect(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let offset = self.cursor();
        self.selected_range = (offset..offset).into();
        cx.notify()
    }

    #[inline]
    pub(super) fn offset_from_utf16(&self, offset: usize) -> usize {
        self.text.offset_utf16_to_offset(offset)
    }

    #[inline]
    pub(super) fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text.offset_to_offset_utf16(offset)
    }

    #[inline]
    pub(super) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    #[inline]
    pub(super) fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    pub(super) fn previous_boundary(&self, offset: usize) -> usize {
        let mut offset = self.text.clip_offset(offset.saturating_sub(1), Bias::Left);
        if let Some(ch) = self.text.char_at(offset) {
            if ch == '\r' {
                offset -= 1;
            }
        }

        offset
    }

    pub(super) fn next_boundary(&self, offset: usize) -> usize {
        let mut offset = self.text.clip_offset(offset + 1, Bias::Right);
        if let Some(ch) = self.text.char_at(offset) {
            if ch == '\r' {
                offset += 1;
            }
        }

        offset
    }

    /// Returns the true to let InputElement to render cursor, when Input is focused and current BlinkCursor is visible.
    pub(crate) fn show_cursor(&self, window: &Window, cx: &App) -> bool {
        (self.focus_handle.is_focused(window) || self.is_context_menu_open(cx))
            && self.blink_cursor.read(cx).visible()
            && window.is_window_active()
    }

    fn on_focus(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.blink_cursor.update(cx, |cursor, cx| {
            cursor.start(cx);
        });
        cx.emit(InputEvent::Focus);
    }

    fn on_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_context_menu_open(cx) {
            return;
        }

        self.hover_popover = None;
        self.diagnostic_popover = None;
        self.context_menu = None;
        self.unselect(window, cx);
        self.blink_cursor.update(cx, |cursor, cx| {
            cursor.stop(cx);
        });
        Root::update(window, cx, |root, _, _| {
            root.focused_input = None;
        });
        cx.emit(InputEvent::Blur);
        cx.notify();
    }

    pub(super) fn pause_blink_cursor(&mut self, cx: &mut Context<Self>) {
        self.blink_cursor.update(cx, |cursor, cx| {
            cursor.pause(cx);
        });
    }

    pub(super) fn on_key_down(&mut self, _: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.pause_blink_cursor(cx);
    }

    pub(super) fn on_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text.len() == 0 {
            return;
        }

        if self.last_layout.is_none() {
            return;
        }

        if !self.focus_handle.is_focused(window) {
            return;
        }

        if !self.selecting {
            return;
        }

        let offset = self.index_for_mouse_position(event.position);
        self.select_to(offset, cx);
    }

    fn is_valid_input(&self, new_text: &str, cx: &mut Context<Self>) -> bool {
        if new_text.is_empty() {
            return true;
        }

        if let Some(validate) = &self.validate {
            if !validate(new_text, cx) {
                return false;
            }
        }

        if !self.mask_pattern.is_valid(new_text) {
            return false;
        }

        let Some(pattern) = &self.pattern else {
            return true;
        };

        pattern.is_match(new_text)
    }

    /// Set the mask pattern for formatting the input text.
    ///
    /// The pattern can contain:
    /// - 9: Any digit or dot
    /// - A: Any letter
    /// - *: Any character
    /// - Other characters will be treated as literal mask characters
    ///
    /// Example: "(999)999-999" for phone numbers
    pub fn mask_pattern(mut self, pattern: impl Into<MaskPattern>) -> Self {
        self.mask_pattern = pattern.into();
        if let Some(placeholder) = self.mask_pattern.placeholder() {
            self.placeholder = placeholder.into();
        }
        self
    }

    pub fn set_mask_pattern(
        &mut self,
        pattern: impl Into<MaskPattern>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mask_pattern = pattern.into();
        if let Some(placeholder) = self.mask_pattern.placeholder() {
            self.placeholder = placeholder.into();
        }
        cx.notify();
    }

    pub(super) fn set_input_bounds(&mut self, new_bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let wrap_width_changed = self.input_bounds.size.width != new_bounds.size.width;
        self.input_bounds = new_bounds;

        // Update wrap width if changed（dqjd S2：wrap 链层）.
        if let Some(last_layout) = self.last_layout.as_ref() {
            if wrap_width_changed {
                let wrap_width = if !self.soft_wrap {
                    // None to disable wrapping (will use Pixels::MAX)
                    None
                } else {
                    last_layout.wrap_width
                };

                self.wrap_map.set_wrap_width(wrap_width, cx);
                self.mode
                    .update_auto_grow(self.wrap_map.snapshot().max_point().row() as usize + 1);
                cx.notify();
            }
        }
    }

    pub(super) fn selected_text(&self) -> RopeSlice<'_> {
        let range_utf16 = self.range_to_utf16(&self.selected_range.into());
        let range = self.range_from_utf16(&range_utf16);
        self.text.slice(range)
    }

    pub(crate) fn range_to_bounds(&self, range: &Range<usize>) -> Option<Bounds<Pixels>> {
        let Some(last_layout) = self.last_layout.as_ref() else {
            return None;
        };

        let Some(last_bounds) = self.last_bounds else {
            return None;
        };

        let (_, _, start_pos) = self.line_and_position_for_offset(range.start);
        let (_, _, end_pos) = self.line_and_position_for_offset(range.end);

        let Some(start_pos) = start_pos else {
            return None;
        };
        let Some(end_pos) = end_pos else {
            return None;
        };

        Some(Bounds::from_corners(
            last_bounds.origin + start_pos,
            last_bounds.origin + end_pos + point(px(0.), last_layout.line_height),
        ))
    }

    /// Replace text by [`lsp_types::Range`].
    ///
    /// See also: [`EntityInputHandler::replace_text_in_range`]
    #[allow(unused)]
    pub(crate) fn replace_text_in_lsp_range(
        &mut self,
        lsp_range: &lsp_types::Range,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.text.position_to_offset(&lsp_range.start);
        let end = self.text.position_to_offset(&lsp_range.end);
        self.replace_text_in_range_silent(
            Some(self.range_to_utf16(&(start..end))),
            new_text,
            window,
            cx,
        );
    }

    /// Replace text in range in silent.
    ///
    /// This will not trigger any UI interaction, such as auto-completion.
    pub(crate) fn replace_text_in_range_silent(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.silent_replace_text = true;
        self.replace_text_in_range(range_utf16, new_text, window, cx);
        self.silent_replace_text = false;
    }
}

impl EntityInputHandler for InputState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        adjusted_range.replace(self.range_to_utf16(&range));
        Some(self.text.slice(range).to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range.into()),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.ime_marked_range
            .map(|range| self.range_to_utf16(&range.into()))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.ime_marked_range = None;
    }

    /// Replace text in range.
    ///
    /// - If the new text is invalid, it will not be replaced.
    /// - If `range_utf16` is not provided, the current selected range will be used.
    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }

        // pi-flash patch（对齐 zed）：纯键入路径（无显式范围、无 IME 组合
        // 串）的单字符输入先过输入辅助（input/assist.rs：auto-surround，
        // P1b 扩展 autoclose/overtype）；backspace/paste/indent 等动作路径
        // 带显式范围或多字符文本，不进辅助。
        if range_utf16.is_none()
            && self.ime_marked_range.is_none()
            && new_text.chars().count() == 1
            && self.try_type_assist(new_text.chars().next().unwrap(), window, cx)
        {
            return;
        }

        self.pause_blink_cursor(cx);

        // pi-flash patch（crash-1797691024）：脏光标先归位字符边界——下游
        // try_type_assist 与本体管线都直接吃 selected_range，多字节字符中间
        // 的裸偏移进 ropey 切片即 panic（退格删全角括号两连崩）。
        self.selected_range = self
            .clip_range_to_boundaries(self.selected_range.into())
            .into();

        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.ime_marked_range.map(|range| {
                let range = self.range_to_utf16(&(range.start..range.end));
                self.range_from_utf16(&range)
            }))
            .unwrap_or(self.selected_range.into());
        // pi-flash patch（crash-1797691024）：区间同口径消毒——utf16 往返/
        // IME marked 也可能带进字符中间偏移；此后 replace/autoclose 平移/
        // sync_chain/push_history/new_offset/highlighter 全用消毒后区间，
        // 脏偏移不再进任何 ropey 切片或 tree-sitter InputEdit。
        let range = self.clip_range_to_boundaries(range);

        let old_text = self.text.clone();
        self.text.replace(range.clone(), new_text);
        // 编辑平移闭合符（含贴闭合符插入），触及括号本体或范围外编辑即失效
        self.autoclosed_pair = match self.autoclosed_pair {
            Some(pair) => {
                let (s, e) = (range.start, range.end);
                let delta = new_text.len() as isize - (e - s) as isize;
                let shift = |v: usize| (v as isize + delta).max(0) as usize;
                if e <= pair.open {
                    Some(AutoclosedPair {
                        open: shift(pair.open),
                        close: shift(pair.close),
                        ..pair
                    })
                } else if s > pair.open && e <= pair.close {
                    Some(AutoclosedPair {
                        close: shift(pair.close),
                        ..pair
                    })
                } else {
                    None
                }
            }
            None => None,
        };

        // pi-flash patch（dqjd S2）：折叠/tab/wrap 三层链随编辑同步
        // （fold anchor 平移 + transforms 重建 → tab 点映射 → wrap rewrap）
        self.sync_chain_after_edit(range.clone(), new_text.len(), cx);

        let mut new_offset = (range.start + new_text.len()).min(self.text.len());

        if self.mode.is_single_line() {
            let pending_text = self.text.to_string();
            // Check if the new text is valid
            if !self.is_valid_input(&pending_text, cx) {
                self.text = old_text;
                return;
            }

            if !self.mask_pattern.is_none() {
                let mask_text = self.mask_pattern.mask(&pending_text);
                self.text = Rope::from(mask_text.as_str());
                let new_text_len =
                    (new_text.len() + mask_text.len()).saturating_sub(pending_text.len());
                new_offset = (range.start + new_text_len).min(mask_text.len());
            }
        }

        self.push_history(&old_text, &range, &new_text);
        if let Some(diagnostics) = self.mode.diagnostics_mut() {
            diagnostics.reset(&self.text)
        }
        self.update_highlighter(&range, new_text, Some(&old_text), true, cx);
        self.lsp.update(&self.text, window, cx);
        self.selected_range = (new_offset..new_offset).into();
        self.ime_marked_range.take();
        self.update_preferred_column();
        self.update_search(cx);
        self.mode
            .update_auto_grow(self.wrap_map.snapshot().max_point().row() as usize + 1);
        if !self.silent_replace_text {
            self.handle_completion_trigger(&range, &new_text, window, cx);
        }
        cx.emit(InputEvent::Change);
        cx.notify();    }

    /// Mark text is the IME temporary insert on typing.
    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        self.lsp.reset();

        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.ime_marked_range.map(|range| {
                let range = self.range_to_utf16(&(range.start..range.end));
                self.range_from_utf16(&range)
            }))
            .unwrap_or(self.selected_range.into());
        // pi-flash patch（crash-1797691024）：区间消毒（同 replace_text_in_range）
        // ——IME marked / utf16 往返的字符中间偏移不进管线。
        let range = self.clip_range_to_boundaries(range);

        let old_text = self.text.clone();
        self.text.replace(range.clone(), new_text);

        if self.mode.is_single_line() {
            let pending_text = self.text.to_string();
            if !self.is_valid_input(&pending_text, cx) {
                self.text = old_text;
                return;
            }
        }

        self.push_history(&old_text, &range, new_text);
        if let Some(diagnostics) = self.mode.diagnostics_mut() {
            diagnostics.reset(&self.text)
        }
        // pi-flash patch（dqjd S2）：IME 组合串同样走三层链同步（原路径漏
        // fold 同步，折叠态下组合输入会让 fold 映射漂移）
        self.sync_chain_after_edit(range.clone(), new_text.len(), cx);
        self.update_highlighter(&range, new_text, Some(&old_text), true, cx);
        self.lsp.update(&self.text, window, cx);
        if new_text.is_empty() {
            // Cancel selection, when cancel IME input.
            self.selected_range = (range.start..range.start).into();
            self.ime_marked_range = None;
        } else {
            self.ime_marked_range = Some((range.start..range.start + new_text.len()).into());
            // PF 修复（2026-10-20）：new_selected_range_utf16 是【新文本内】
            // 的选区（组合串 caret，utf16），转绝对偏移的基准是 range.start；
            // 原式尾端错加 range.end（旧替换区间末尾）——组合串替换已标记
            // 文本（M>0，中文 IME 每次打拼音都发生）时选区末端被多加 M 字节，
            // 越过插入文本、落进后续多字节汉字中间；该脏区间随后经兜底路径
            // 直通 tree-sitter InputEdit → 解析回调 mid-char 切片 → 不可
            // unwind 的 panic → 进程 abort。
            self.selected_range = new_selected_range_utf16
                .as_ref()
                .map(|range_utf16| self.range_from_utf16(range_utf16))
                .map(|new_range| {
                    let start = new_range.start + range.start;
                    let end = (new_range.end + range.start)
                        .min(self.text.len())
                        .max(start);
                    // pi-flash patch（crash-1797691024）：组合串 caret 落点
                    // 也钳回字符边界（utf16 往返可能落进多字节字符）。
                    self.clip_range_to_boundaries(start..end)
                })
                .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len())
                .into();
        }
        self.mode
            .update_auto_grow(self.wrap_map.snapshot().max_point().row() as usize + 1);
        cx.emit(InputEvent::Change);
        cx.notify();    }

    /// Used to position IME candidates.
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let line_height = last_layout.line_height;
        let line_number_width = last_layout.line_number_width;
        let range = self.range_from_utf16(&range_utf16);

        // pi-flash patch（dqjd S2）：显示换算收口——两端点 → 显示点 → 行内
        // x（同显示行才成窗；跨行取起点行）
        let (start_row, start_col) =
            self.offset_to_display_point(last_layout, range.start, Bias::Left);
        let (end_row, end_col) = self.offset_to_display_point(last_layout, range.end, Bias::Right);
        let row = start_row.min(end_row);
        let ix = (row as usize).saturating_sub(last_layout.visible_range.start);
        let line = last_layout.lines.get(ix)?;
        let y = last_layout.visible_top + row as f32 * line_height;
        let start_origin = line
            .position_for_index(start_col, line_height)
            .unwrap_or_default();
        let mut end_origin = line
            .position_for_index(end_col, line_height)
            .unwrap_or_default();
        // Ensure at same line.
        end_origin.y = start_origin.y;

        let line_number_origin = point(line_number_width, px(0.));
        Some(Bounds::from_corners(
            bounds.origin + line_number_origin + start_origin + point(px(0.), y),
            // + line_height for show IME panel under the cursor line.
            bounds.origin
                + line_number_origin
                + point(end_origin.x, y + end_origin.y + line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let last_layout = self.last_layout.as_ref()?;
        let line_height = last_layout.line_height;
        let line_point = self.last_bounds?.localize(&point)?;

        // pi-flash patch（dqjd S2）：等高闭式定位 + 行内反算
        let rel_y = line_point.y - last_layout.visible_top;
        if rel_y < px(0.) {
            return None;
        }
        let ix = ((rel_y / line_height).floor() as usize)
            .min(last_layout.rows.len().saturating_sub(1));
        last_layout.rows.get(ix)?;
        let line_layout = last_layout.lines.get(ix)?;
        let rel = gpui::point(px(0.), last_layout.visible_top + ix as f32 * line_height);
        let pos = line_point - rel;
        let d = line_layout.index_for_position(pos, line_height)?;
        // 同 index_for_mouse_position：链换算（Bias::Left）
        let abs_row = (last_layout.visible_range.start + ix) as u32;
        let offset = self.display_point_to_offset(last_layout, abs_row, d, Bias::Left);
        Some(self.offset_to_utf16(offset.min(self.text.len())))
    }
}

impl Focusable for InputState {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for InputState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._pending_update {
            self.update_highlighter(&(0..0), "", None, false, cx);
            self.lsp.update(&self.text, window, cx);
            self._pending_update = false;
        }

        div()
            .id("input-state")
            .flex_1()
            .when(self.mode.is_multi_line(), |this| this.h_full())
            .flex_grow()
            .overflow_x_hidden()
            .child(
                TextElement::new(cx.entity().clone())
                    .placeholder(self.placeholder.clone())
                    .caret_color(self.caret_color)
                    .placeholder_color(self.placeholder_color)
                    .text_color(self.text_color),
            )
            .children(self.diagnostic_popover.clone())
            .children(self.context_menu.as_ref().map(|menu| menu.render()))
            .children(self.hover_popover.clone())
    }
}
