//! 表格数据引擎——移植 zed `tabular_data_preview/src/table_data_engine.rs` +
//! `sorting_by_column.rs` 的数据部分（过滤栈留待二期，本文件先落排序与
//! 显示/数据双坐标映射）：
//!
//! - `DataRow`：解析后原始行下标（源数据坐标）
//! - 显示行下标：排序后渲染到屏幕的行（显示坐标）
//! - `order[display] = data_row`；未排序恒等映射
//!
//! 排序口径与 Zed 一致：按列单元格显示值做**字符串字典序**比较
//! （无数字感知，`sort_data_rows` 原样），稳定排序（同值保原序）。

use std::sync::Arc;

use gpui::SharedString;

use super::parse::TableData;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum SortDirection {
    Asc,
    Desc,
}

/// 当前生效的排序（列 = 数据列下标，不含行号列）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppliedSorting {
    pub col_idx: usize,
    pub direction: SortDirection,
}

/// 按列排序数据行（Zed `sort_data_rows` 原样：字符串字典序 + Asc/Desc）。
pub(crate) fn sort_data_rows(
    rows: &[Vec<SharedString>],
    mut data_row_ids: Vec<usize>,
    sorting: AppliedSorting,
) -> Vec<usize> {
    data_row_ids.sort_by(|&a, &b| {
        let val_a = rows
            .get(a)
            .and_then(|r| r.get(sorting.col_idx))
            .map(|s| s.as_str())
            .unwrap_or("");
        let val_b = rows
            .get(b)
            .and_then(|r| r.get(sorting.col_idx))
            .map(|s| s.as_str())
            .unwrap_or("");
        let cmp = val_a.cmp(val_b);
        match sorting.direction {
            SortDirection::Asc => cmp,
            SortDirection::Desc => cmp.reverse(),
        }
    });
    data_row_ids
}

/// 显示/数据坐标映射 + 排序态（Zed `TableDataEngine` 的排序/映射子集）。
#[derive(Clone, Default)]
pub(crate) struct TableEngine {
    pub contents: Arc<TableData>,
    pub applied_sorting: Option<AppliedSorting>,
    /// 显示行 → 数据行（排序后；`order[display] = data_row`）
    order: Vec<usize>,
}

impl TableEngine {
    pub(crate) fn new(contents: Arc<TableData>) -> Self {
        let mut engine = Self {
            contents,
            applied_sorting: None,
            order: Vec::new(),
        };
        engine.compute();
        engine
    }

    /// 可见行数（= 数据行数；二期过滤后为过滤存活行数，与 Zed `visible_row_count` 同义）
    pub(crate) fn visible_row_count(&self) -> usize {
        self.order.len()
    }

    /// 显示行 → 数据行（Zed `get_data_row` 同义）
    pub(crate) fn get_data_row(&self, display_row: usize) -> Option<usize> {
        self.order.get(display_row).copied()
    }

    /// 重算映射（排序变更 / 数据替换后调用）
    pub(crate) fn compute(&mut self) {
        let data_rows: Vec<usize> = (0..self.contents.rows.len()).collect();
        self.order = match self.applied_sorting {
            Some(sorting) => sort_data_rows(&self.contents.rows, data_rows, sorting),
            None => data_rows,
        };
    }

    pub(crate) fn set_sorting(&mut self, sorting: Option<AppliedSorting>) {
        self.applied_sorting = sorting;
        self.compute();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(rows: &[&[&str]]) -> Arc<TableData> {
        let ncols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
        Arc::new(TableData {
            headers: (0..ncols)
                .map(|i| SharedString::from(format!("c{i}")))
                .collect(),
            rows: rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|s| SharedString::from(s.to_string()))
                        .collect()
                })
                .collect(),
            ncols,
            row_lines: (0..rows.len()).map(|i| (i + 2, i + 2)).collect(),
        })
    }

    #[test]
    fn identity_without_sorting() {
        let e = TableEngine::new(data(&[&["b", "2"], &["a", "1"]]));
        assert_eq!(e.visible_row_count(), 2);
        assert_eq!(e.get_data_row(0), Some(0));
        assert_eq!(e.get_data_row(1), Some(1));
        assert_eq!(e.get_data_row(2), None);
    }

    #[test]
    fn sort_asc_desc_string_cmp() {
        let mut e = TableEngine::new(data(&[&["b", "2"], &["c", "3"], &["a", "1"]]));
        e.set_sorting(Some(AppliedSorting {
            col_idx: 0,
            direction: SortDirection::Asc,
        }));
        let asc: Vec<_> = (0..e.visible_row_count())
            .map(|i| e.get_data_row(i).unwrap())
            .collect();
        assert_eq!(asc, vec![2, 0, 1]);
        e.set_sorting(Some(AppliedSorting {
            col_idx: 0,
            direction: SortDirection::Desc,
        }));
        let desc: Vec<_> = (0..e.visible_row_count())
            .map(|i| e.get_data_row(i).unwrap())
            .collect();
        assert_eq!(desc, vec![1, 0, 2]);
        // 取消排序还原原始顺序
        e.set_sorting(None);
        assert_eq!(e.get_data_row(0), Some(0));
    }

    #[test]
    fn sort_is_string_based_and_stable() {
        // Zed 同口径：字符串字典序（"10" < "9"），同值保持原序
        let mut e = TableEngine::new(data(&[&["9", "a"], &["10", "b"], &["9", "c"]]));
        e.set_sorting(Some(AppliedSorting {
            col_idx: 0,
            direction: SortDirection::Asc,
        }));
        let order: Vec<_> = (0..e.visible_row_count())
            .map(|i| e.get_data_row(i).unwrap())
            .collect();
        assert_eq!(order, vec![1, 0, 2]);
    }
}
