//! CSV 表格的 gpui-component `TableDelegate` 实现：列（行号钉左列 + 数据列）、
//! 表头/单元格渲染、表头点击排序、右键复制单元格、空态展示。
//!
//! 渲染底座 = vendored `gpui_component::table::Table`（虚拟化 uniform_list +
//! 水平虚拟列表 + 拖拽列宽 + 钉左列 + 内置滚动条）；数据层 = [`TableEngine`]
//! 的显示/数据双坐标映射（排序后按显示行查数据行），与 Zed 同构。

use std::sync::Arc;

use gpui::{
    App, ClipboardItem, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, SharedString, Styled as _, Window, div, px,
};
use gpui_component::ActiveTheme as _;
use gpui_component::table::{Column, ColumnSort, Table, TableDelegate};

use crate::ui::tokens::space;

use super::engine::{AppliedSorting, SortDirection, TableEngine};
use super::parse::TableData;

/// 数据列默认列宽（Zed `sync_column_widths` 同口径 150px）
const DEFAULT_COL_WIDTH: f32 = 150.;
/// 行号列 key
const ROW_NUMBER_COL_KEY: &str = "__row_number__";

/// 行号列宽：最长行号标签（`start` 或 `start-end`）位数 × 9 + padding 20，
/// 下限 60（Zed `calculate_line_number_width` 同口径）。
fn row_number_col_width(data: &TableData) -> Pixels {
    let max_label_len = data
        .row_lines
        .iter()
        .map(|(start, end)| {
            if end > start {
                start.to_string().len() + 1 + end.to_string().len()
            } else {
                start.to_string().len()
            }
        })
        .max()
        .unwrap_or(1);
    px((max_label_len as f32 * 9.0 + 20.0).max(60.0))
}

fn default_col_widths(data: &TableData) -> Vec<Pixels> {
    let mut widths = vec![px(DEFAULT_COL_WIDTH); data.ncols + 1];
    if let Some(first) = widths.first_mut() {
        *first = row_number_col_width(data);
    }
    widths
}

pub(crate) struct CsvDelegate {
    engine: TableEngine,
    /// 列元数据（`TableDelegate::column` 返回其引用；`Table` 在 prepare/refresh 时读取）
    columns: Vec<Column>,
    /// 列宽（`Table` 拖拽结束事件回写；数据重解析重建列时沿用）
    pub(crate) col_widths: Vec<Pixels>,
}

impl CsvDelegate {
    pub(crate) fn new(data: Arc<TableData>) -> Self {
        let mut delegate = Self {
            engine: TableEngine::default(),
            columns: Vec::new(),
            col_widths: Vec::new(),
        };
        delegate.set_data(data);
        delegate
    }

    pub(crate) fn engine(&self) -> &TableEngine {
        &self.engine
    }

    /// 换数据（解析完成/重解析）：列数不变时保留列宽与排序态；列数变了
    /// 重排默认列宽（排序列越界则丢弃排序）。
    pub(crate) fn set_data(&mut self, data: Arc<TableData>) {
        let ncols = data.ncols;
        let sort = self.engine.applied_sorting.filter(|s| s.col_idx < ncols);
        if self.col_widths.len() != ncols + 1 {
            self.col_widths = default_col_widths(&data);
        } else {
            self.col_widths[0] = row_number_col_width(&data);
        }
        let mut engine = TableEngine::new(data);
        engine.set_sorting(sort);
        self.engine = engine;
        self.rebuild_columns();
    }

    /// 设列排序（表头点击 `perform_sort` 与自动化 op `file.table_sort` 同
    /// 一路径）：`col_ix` 为表格列下标（0 = 行号列，不可排）。
    pub(crate) fn apply_sort(&mut self, col_ix: usize, sort: ColumnSort) {
        if col_ix == 0 || col_ix >= self.columns.len() {
            return;
        }
        let data_col = col_ix - 1;
        let new_sort = match sort {
            ColumnSort::Ascending => Some(AppliedSorting {
                col_idx: data_col,
                direction: SortDirection::Asc,
            }),
            ColumnSort::Descending => Some(AppliedSorting {
                col_idx: data_col,
                direction: SortDirection::Desc,
            }),
            ColumnSort::Default => None,
        };
        self.engine.set_sorting(new_sort);
        self.rebuild_columns();
    }

    /// 按当前引擎数据与排序态重建列元数据。
    fn rebuild_columns(&mut self) {
        let data = &self.engine.contents;
        let mut cols = Vec::with_capacity(data.ncols + 1);
        // 行号列：钉左（横向滚动不动）、不可拖宽/拖移，不参与排序与列选择
        cols.push(
            Column::new(ROW_NUMBER_COL_KEY, "")
                .width(self.col_widths.first().copied().unwrap_or(px(60.)))
                .p_0()
                .fixed_left()
                .resizable(false)
                .movable(false)
                .selectable(false),
        );
        for i in 0..data.ncols {
            let name = data.headers.get(i).cloned().unwrap_or_default();
            // p_0：列内边距由 delegate 自绘（这样数据格能贴列右缘画竖向
            // 分隔线，与表头 resize 线对齐；表头/单元格左右缩进仍在 delegate 里）
            let mut col = Column::new(SharedString::from(format!("col:{i}")), name)
                .p_0()
                .width(
                    self.col_widths
                        .get(i + 1)
                        .copied()
                        .unwrap_or(px(DEFAULT_COL_WIDTH)),
                );
            col = match self.engine.applied_sorting {
                Some(s) if s.col_idx == i => match s.direction {
                    SortDirection::Asc => col.ascending(),
                    SortDirection::Desc => col.descending(),
                },
                // 其余数据列可排序（默认排序图标态）；行号列没挂 sort 不可点
                _ => col.sortable(),
            };
            cols.push(col);
        }
        self.columns = cols;
    }
}

impl TableDelegate for CsvDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.engine.visible_row_count()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> &Column {
        &self.columns[col_ix]
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _window: &mut Window,
        _cx: &mut Context<Table<Self>>,
    ) {
        self.apply_sort(col_ix, sort);
    }

    fn render_th(
        &self,
        col_ix: usize,
        _window: &mut Window,
        _cx: &mut Context<Table<Self>>,
    ) -> impl IntoElement {
        let name = self
            .columns
            .get(col_ix)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        div()
            // 不要 size_full：表头格是 h_flex(justify_between)[render_th, 排序图标]，
            // 撑满宽度会把排序图标挤成 0 宽（箭头看不见）——flex_1 + min_w_0 让
            // 列名占剩余宽、图标贴右。
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .pl(px(space::SP5))
            .pr(px(space::SP3))
            .child(div().min_w_0().truncate().child(name))
    }

    fn render_td(
        &self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<Table<Self>>,
    ) -> impl IntoElement {
        let Some(data_row) = self.engine.get_data_row(row_ix) else {
            return div().into_any_element();
        };
        let contents = &self.engine.contents;
        if col_ix == 0 {
            // 行号列：源文行号区间（跨行单元格显示 start-end），右对齐弱化色
            let (start, end) = contents.row_lines.get(data_row).copied().unwrap_or((0, 0));
            let label = if end > start {
                format!("{start}-{end}")
            } else {
                start.to_string()
            };
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_end()
                .pr(px(space::SP5))
                .text_color(cx.theme().muted_foreground)
                .child(label)
                .into_any_element();
        }
        let Some(cell) = contents.rows.get(data_row).and_then(|r| r.get(col_ix - 1)) else {
            return div().into_any_element();
        };
        // 展示单行：单元格里引内换行压成空格（uniform_list 行高固定，Zed 默认
        // 也不开多行渲染）；复制仍用原文
        let raw = cell.clone();
        let display: SharedString = if raw.contains('\n') || raw.contains('\r') {
            SharedString::from(raw.replace('\n', " ").replace('\r', " "))
        } else {
            raw.clone()
        };
        let copy_text = raw.to_string();
        div()
            .size_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .pl(px(space::SP5))
            .pr(px(space::SP5))
            // 数据栏竖向分隔线（用户 2026-12-15 提出）：贴列右缘画 1px，
            // 与表头列分隔（resize 手柄线）对齐、每列都画（含末列）
            .border_r_1()
            .border_color(cx.theme().table_row_border)
            .child(div().min_w_0().truncate().child(display))
            // 右键单元格 = 复制内容进剪贴板（Zed table_cell 同款）；拦下冒泡，
            // 不让 Table 行级右键菜单弹出来
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
            })
            .into_any_element()
    }

    fn render_empty(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Table<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(gpui::rgb(crate::appearance::theme::theme().text_faint))
            .child(crate::i18n::tr("table.empty"))
    }
}
