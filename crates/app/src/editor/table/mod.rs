//! 026 表格视图（CSV/TSV/PSV/SSV）：对应 Zed `tabular_data_preview` 的
//! PF 实现——数据层逐字对齐（手写分隔符解析器 + 排序/双坐标引擎），渲染层
//! 换 vendored `gpui-component::table::Table` 底座（delegate 接线见 delegate.rs）。
//!
//! 三件套：
//! - [`parse`]：`parse_delimited` 全文解析 → [`parse::TableData`]（纯函数）
//! - [`engine`]：`TableEngine` 显示/数据双坐标映射 + 列排序
//! - [`delegate`]：`TableDelegate` 渲染（行号钉左列 / 表头排序 / 右键复制）
//!
//! 状态机（本文件）：`FileTab.table` 持 [`TableView`]，内容版本号 `FileTab.rev`
//! 变动（源码态编辑 / 磁盘重载 / 全项目替换）→ 渲染帧发现 `parsed_rev != rev`
//! → 后台线程解析 → [`Chat::deliver_table_parse`] 回填 delegate 并 `refresh`。
//! 解析/渲染在 UI 线程外，渲染热路径零同步重活（铁律）。

mod delegate;
mod engine;
mod parse;

pub(crate) use delegate::CsvDelegate;
pub(crate) use parse::{TableData, delimiter_for_ext, parse_delimited};

use std::path::Path;
use std::sync::Arc;

use gpui::{Context, Entity, SharedString, WeakEntity, Window, div, rgb};
use gpui_component::table::{Table, TableEvent};

use crate::Chat;
use crate::appearance::theme::theme as T;
use gpui::prelude::*;

/// 表格视图状态（挂在 `FileTab.table`；一套文件一份，切 tab 保留排序/列宽/滚动位）。
#[derive(Default)]
pub(crate) struct TableView {
    /// 已解析数据对应的 `FileTab.rev`
    pub(crate) parsed_rev: Option<u64>,
    /// 在飞解析对应的 `FileTab.rev`（防同版本重复发起）
    pub(crate) parse_in_flight: Option<u64>,
    /// 最近一次解析结果（建 `Table` 实体时灌入 delegate）
    pub(crate) data: Arc<TableData>,
    /// gpui-component 表格实体（懒创建于首帧渲染）
    pub(crate) table: Option<Entity<Table<CsvDelegate>>>,
}

/// 后台解析的文本输入：未脏走磁盘缓存字符串；源码态脏缓冲走编辑器 Rope
/// 克隆（O(log n)，物化挪到后台线程做）。027 SVG 预览栅格化输入同款，共用。
pub(crate) enum TextInput {
    Rope(gpui_component::input::Rope),
    Owned(String),
}

impl TextInput {
    pub(crate) fn into_string(self) -> String {
        match self {
            TextInput::Rope(rope) => rope.to_string(),
            TextInput::Owned(s) => s,
        }
    }
}

/// 路径后缀 → 分隔符（未识别兜底逗号，同 Zed `parse_in_background` 口径）。
fn delimiter_for_path(path: &Path) -> char {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(delimiter_for_ext)
        .unwrap_or(',')
}

/// 表格视图主体渲染入口（`CsvKind::render_body` 预览态调用，FileKind 分发）。
pub(crate) fn render_table_body(
    chat: &mut Chat,
    weak: &WeakEntity<Chat>,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    let t = T();
    // 1) 状态槽 + 是否需要（重新）解析
    let Some((rev, dirty, need_parse)) = chat.ws.file_cache.get_mut(path).map(|ft| {
        let tv = ft.table.get_or_insert_with(TableView::default);
        let rev = ft.rev;
        let need = tv.parsed_rev != Some(rev) && tv.parse_in_flight != Some(rev);
        if need {
            tv.parse_in_flight = Some(rev);
        }
        (rev, ft.dirty, need)
    }) else {
        return div().into_any_element();
    };
    // 2) 解析输入：脏缓冲取编辑器 Rope 克隆（后台物化），否则磁盘缓存串一次克隆
    if need_parse {
        let input = match chat.ws.file_cache.get(path) {
            Some(ft) if dirty => match ft.editor.as_ref() {
                Some(ed) => TextInput::Rope(ed.read(cx).text().clone()),
                None => TextInput::Owned(ft.content.clone()),
            },
            Some(ft) => TextInput::Owned(ft.content.clone()),
            None => return div().into_any_element(),
        };
        let delimiter = delimiter_for_path(path);
        let weak_parse = weak.clone();
        let parse_path = path.to_path_buf();
        cx.spawn(async move |_this, cx| {
            let data = cx
                .background_executor()
                .spawn(async move { parse_delimited(&input.into_string(), delimiter) })
                .await;
            weak_parse
                .update(cx, |chat, cx| {
                    chat.deliver_table_parse(&parse_path, rev, data, cx);
                })
                .ok();
        })
        .detach();
    }
    // 3) 表格实体懒创建（需要 window，渲染帧是唯一持 window + Chat 可变的点）
    let existing = chat
        .ws
        .file_cache
        .get(path)
        .and_then(|ft| ft.table.as_ref())
        .and_then(|tv| tv.table.clone());
    let table = match existing {
        Some(entity) => entity,
        None => {
            let data = chat
                .ws
                .file_cache
                .get(path)
                .and_then(|ft| ft.table.as_ref())
                .map(|tv| tv.data.clone())
                .unwrap_or_default();
            let delegate = CsvDelegate::new(data);
            let entity = cx.new(|tcx| {
                Table::new(delegate, window, tcx)
                    // 关闭斑马纹：Table 开 stripe 会用「填充假行」把条纹铺满
                    // 视口（小文件整屏竖条），Zed 表格也是纯底色无条纹
                    .stripe(false)
                    .border(false)
                    .col_movable(false)
                    .col_selectable(false)
                    .sortable(true)
                    .scrollbar_visible(true, true)
            });
            // 列宽拖拽结果回写 delegate（重解析重建列时沿用）
            cx.subscribe(&entity, |_this, entity, ev: &TableEvent, cx| {
                if let TableEvent::ColumnWidthsChanged(widths) = ev {
                    entity.update(cx, |tbl, _| {
                        tbl.delegate_mut().col_widths = widths.clone();
                    });
                }
            })
            .detach();
            if let Some(tv) = chat
                .ws
                .file_cache
                .get_mut(path)
                .and_then(|ft| ft.table.as_mut())
            {
                tv.table = Some(entity.clone());
            }
            entity
        }
    };
    div()
        .id("csv-table-view")
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(rgb(t.bg))
        .child(table)
        .into_any_element()
}

impl Chat {
    /// 后台解析完成回填。过期解析（解析期间内容版本又变了 / tab 已关）丢弃，
    /// 下一渲染帧会按新版本重新发起。
    pub(crate) fn deliver_table_parse(
        &mut self,
        path: &Path,
        rev: u64,
        data: TableData,
        cx: &mut Context<Self>,
    ) {
        let Some(ft) = self.ws.file_cache.get_mut(path) else {
            return;
        };
        let Some(tv) = ft.table.as_mut() else {
            return;
        };
        if tv.parse_in_flight == Some(rev) {
            tv.parse_in_flight = None;
        }
        if ft.rev != rev {
            cx.notify();
            return;
        }
        tv.parsed_rev = Some(rev);
        let data = Arc::new(data);
        tv.data = data.clone();
        if let Some(tbl) = tv.table.clone() {
            tbl.update(cx, |tbl, tcx| {
                tbl.delegate_mut().set_data(data);
                tbl.refresh(tcx);
            });
        }
        cx.notify();
    }

    /// 表格视图自动化快照/断言面：揭示当前解析结果的（列数/行数/排序态）。
    /// 供 pif-ui 测试读（不参与渲染）。
    pub(crate) fn table_snapshot(&self, path: &Path, cx: &gpui::App) -> Option<serde_json::Value> {
        let ft = self.ws.file_cache.get(path)?;
        let tv = ft.table.as_ref()?;
        let ncols = tv.data.ncols;
        let nrows = tv.data.rows.len();
        let (sort_ix, sort_dir, visible) = match tv.table.as_ref() {
            Some(tbl) => {
                let tbl = tbl.read(cx);
                let eng = tbl.delegate().engine();
                let (ix, dir) = match eng.applied_sorting {
                    Some(s) => (
                        serde_json::Value::from(s.col_idx),
                        serde_json::Value::from(match s.direction {
                            engine::SortDirection::Asc => "asc",
                            engine::SortDirection::Desc => "desc",
                        }),
                    ),
                    None => (serde_json::Value::Null, serde_json::Value::Null),
                };
                (ix, dir, eng.visible_row_count())
            }
            None => (serde_json::Value::Null, serde_json::Value::Null, nrows),
        };
        let headers: Vec<SharedString> = tv.data.headers.clone();
        // 第一个显示行的单元格（排序/过滤后所见），断言排序生效用
        let first_row: Vec<String> = match tv.table.as_ref() {
            Some(tbl) => {
                let tbl = tbl.read(cx);
                let engine = tbl.delegate().engine();
                engine
                    .get_data_row(0)
                    .and_then(|r| engine.contents.rows.get(r))
                    .map(|r| r.iter().map(|c| c.to_string()).collect())
                    .unwrap_or_default()
            }
            None => tv
                .data
                .rows
                .first()
                .map(|r| r.iter().map(|c| c.to_string()).collect())
                .unwrap_or_default(),
        };
        Some(serde_json::json!({
            "cols": ncols,
            "rows": nrows,
            "visible_rows": visible,
            "headers": headers.iter().map(|h| h.to_string()).collect::<Vec<_>>(),
            "first_row": first_row,
            "sort_col": sort_ix,
            "sort_dir": sort_dir,
            "parsed": tv.parsed_rev.is_some(),
        }))
    }
}
