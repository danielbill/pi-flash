//! 搜索交互：开关 / 导航 / 跳转段。

use gpui::Context;

use super::*;

use super::SearchToggle;

impl Chat {
    // -------------------------------------------------------------------
    // 开关 / 导航 / 跳转
    // -------------------------------------------------------------------

    /// 自动化入口：设置查询词并立即开搜（UI 测试 `search.query`）。
    pub(crate) fn set_search_query(&mut self, text: String, cx: &mut Context<Self>) {
        self.ensure_search_inputs(cx);
        self.ws.search.query_text = text.clone();
        if let Some(q) = self.ws.search.query.clone() {
            q.update(cx, |s, cx| s.set_value(text, cx));
        }
        self.open_project_search(cx);
    }

    /// 自动化入口：按名字切开关（UI 测试 `search.toggle`）。
    pub(crate) fn search_toggle_by_name(&mut self, which: &str, cx: &mut Context<Self>) {
        let w = match which {
            "case_sensitive" => SearchToggle::CaseSensitive,
            "whole_word" => SearchToggle::WholeWord,
            "regex" => SearchToggle::Regex,
            "include_ignored" => SearchToggle::IncludeIgnored,
            "filters" => SearchToggle::Filters,
            "replace" => SearchToggle::Replace,
            _ => return,
        };
        self.search_toggle(w, cx);
    }

    /// 三个匹配开关（大小写 / 整词 / 正则）+ 过滤/替换行开关。切匹配项立刻
    /// 重搜（Zed 同）。
    pub(crate) fn search_toggle(&mut self, which: SearchToggle, cx: &mut Context<Self>) {
        let ui = &mut self.ws.search;
        match which {
            SearchToggle::CaseSensitive => ui.opts.case_sensitive = !ui.opts.case_sensitive,
            SearchToggle::WholeWord => ui.opts.whole_word = !ui.opts.whole_word,
            SearchToggle::Regex => ui.opts.regex = !ui.opts.regex,
            SearchToggle::IncludeIgnored => ui.opts.include_ignored = !ui.opts.include_ignored,
            SearchToggle::Filters => {
                ui.show_filters = !ui.show_filters;
                let show = ui.show_filters;
                if !show {
                    // 关过滤器 = 清空 include/exclude 并重搜：输入框隐藏后还留着
                    // 条件会让结果莫名变少
                    if let Some(inc) = ui.include.clone() {
                        inc.update(cx, |s, cx| s.set_value(String::new(), cx));
                    }
                    if let Some(exc) = ui.exclude.clone() {
                        exc.update(cx, |s, cx| s.set_value(String::new(), cx));
                    }
                    self.search_start(cx);
                } else {
                    cx.notify();
                }
                return;
            }
            SearchToggle::Replace => {
                ui.show_replace = !ui.show_replace;
                cx.notify();
                return;
            }
        }
        self.search_start(cx);
    }

    /// 命中**出现**位置表（按出现序号升序）：`(序号, 块, 行号, 行内第几个)`。
    /// 一行多次出现 = 多条（Zed 把每个出现当独立搜索结果，导航单位相同）。
    fn search_occurrence_positions(&self) -> Vec<(usize, usize, u32, usize)> {
        let mut out = Vec::new();
        for (block_ix, block) in self.ws.search.blocks.iter().enumerate() {
            for segment in &block.segments {
                for line in segment {
                    // 上下文行 = 空区间；命中行 = 出现数条（一行两处 = 两条）
                    let occ = line_occurrences(line);
                    for k in 0..occ.len() {
                        out.push((occ.start + k, block_ix, line.line, k));
                    }
                }
            }
        }
        out.sort_unstable_by_key(|p| p.0);
        out
    }

    /// prev/next 命中（Zed SelectNextMatch/SelectPreviousMatch，默认环绕）。
    /// 单位 = **出现**（一行两次命中要走两步，计数条也两步变一次）。
    pub(crate) fn search_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let positions = self.search_occurrence_positions();
        if positions.is_empty() {
            return;
        }
        let pos = self
            .ws
            .search
            .active
            .and_then(|a| positions.iter().position(|p| p.0 == a));
        let next = match (pos, forward) {
            (None, true) => 0,
            (None, false) => positions.len() - 1,
            (Some(i), true) => (i + 1) % positions.len(),
            (Some(i), false) => (i + positions.len() - 1) % positions.len(),
        };
        let (ordinal, block_ix, _, _) = positions[next];
        self.ws.search.active = Some(ordinal);
        self.scroll_to_block(block_ix);
        self.sync_search_file(block_ix, cx);
        cx.notify();
    }

    /// 结果块对应文件在**文件树**里的定位（Zed project panel 跟随活跃
    /// 命中：光标所在 excerpt 的文件就是面板选中项）。跨项目根文件顺带
    /// 换根（sync_tree_to_file 自带）。
    fn sync_search_file(&mut self, block_ix: usize, cx: &mut Context<Self>) {
        let Some(rel) = self.ws.search.blocks.get(block_ix).map(|b| b.rel.clone()) else {
            return;
        };
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        self.sync_tree_to_file(&root.join(rel), cx);
    }

    /// 结果段被点击/获焦：`active` = 光标最近（含内）的**出现**（Zed
    /// `update_match_index` 的 cursor→match 同义）。计数条因此随点击变。
    ///
    /// 读到的是输入件**当前**光标——点击链：TextInput 自己的鼠标监听先落
    /// 光标（子→父冒泡），本函数在事件末读到的就是点中的位置。
    pub(crate) fn search_segment_cursor(&mut self, key: &EditKey, cx: &mut Context<Self>) {
        let Some(ed) = self.ws.search.edits.get(key).map(|se| se.ed.clone()) else {
            return;
        };
        let cursor = ed.read(cx).selected_range().start;
        let (rel, first_line) = (key.0.clone(), key.1);
        let Some(block_ix) = self.ws.search.blocks.iter().position(|b| b.rel == rel) else {
            return;
        };
        let Some(seg) = self.ws.search.blocks[block_ix]
            .segments
            .iter()
            .find(|seg| seg.first().map(|l| l.line) == Some(first_line))
        else {
            return;
        };
        // 段字节偏移 → (行, 行内列)
        let (mut off, mut found) = (0usize, None);
        for l in seg {
            let end = off + l.text.len() + 1;
            if cursor < end {
                found = Some((
                    l.ordinal,
                    &l.spans,
                    cursor.saturating_sub(off).min(l.text.len()),
                ));
                break;
            }
            off = end;
        }
        let Some((base, spans, col)) = found else {
            return;
        };
        let Some(base) = base else {
            return;
        };
        let k = nearest_span(spans, col);
        let ordinal = base + k;
        if self.ws.search.active != Some(ordinal) {
            self.ws.search.active = Some(ordinal);
            cx.notify();
        }
        // 文件树定位：点哪一条，左侧就选中哪个文件（用户 2026-12-12）
        self.sync_search_file(block_ix, cx);
    }

    /// 把某个结果块滚进视口（块内偏移 0 = 文件头可见，Zed 结果编辑器
    /// 选中命中时的最小滚动同义）。
    fn scroll_to_block(&mut self, block_ix: usize) {
        let list = self.ws.search.list.clone();
        list.scroll_to(gpui::ListOffset {
            item_ix: block_ix,
            offset_in_item: px(0.),
        });
    }

    /// 打开一个结果块对应的文件：`line` 为 0 表示「文件名命中，开到首行」。
    pub(crate) fn search_open_block(
        &mut self,
        block_ix: usize,
        line: u32,
        ordinal: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(block) = self.ws.search.blocks.get(block_ix) else {
            return;
        };
        let rel = block.rel.clone();
        if let Some(o) = ordinal {
            self.ws.search.active = Some(o);
        }
        // 结果相对路径按**树根**解析（与 search_start 同根；2026-12-02
        // 树根解绑漏网修复，见 search/actions.rs）
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        let abs = root.join(&rel);
        // 行跳转请求：文件 tab 渲染帧消费（view.rs 灌进编辑器光标）
        self.ws.pending_jump = Some((abs.clone(), line.max(1)));
        self.open_file_tab(abs, cx);
        cx.notify();
    }

    /// alt-enter（083-B，对齐 Zed `project_search::OpenExcerpts`：结果编辑器
    /// 里 alt-enter = 跳转到活跃命中对应的文件行）。PF 无光标选区事件，跳转
    /// 目标 = 当前活跃命中（Zed = 光标位置，偏差记录在案）。
    pub(crate) fn search_open_excerpt(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.ws.search.active else {
            return;
        };
        for (block_ix, block) in self.ws.search.blocks.iter().enumerate() {
            for seg in &block.segments {
                for line in seg {
                    if line_occurrences(line).contains(&active) {
                        self.search_open_block(block_ix, line.line, Some(active), cx);
                        return;
                    }
                }
            }
        }
    }
}

/// 一行内命中的**出现**序号区间（半开）。行内第 k 个出现 = `ordinal + k`；
/// 编辑漂移可能把 span 删光却留着 ordinal（不校验语义），这时仍占一个序号
/// ——否则键盘会凭空跳过一个序号。上下文行 = 空区间。
pub(crate) fn line_occurrences(line: &ResultLine) -> std::ops::Range<usize> {
    match line.ordinal {
        Some(o) => o..o + line.spans.len().max(1),
        None => 0..0,
    }
}

/// 行内最靠近 `col` 的命中下标（含列优先，其次左右距离）——Zed
/// `match_index_for_position` 同语义：光标在哪段文字上就算哪个命中，不是在
/// 行首/行尾硬取第一个。
pub(crate) fn nearest_span(spans: &[std::ops::Range<usize>], col: usize) -> usize {
    let mut best = (usize::MAX, 0usize);
    for (ix, s) in spans.iter().enumerate() {
        let dist = if s.contains(&col) {
            0
        } else if col < s.start {
            s.start - col
        } else {
            col - s.end
        };
        if dist < best.0 {
            best = (dist, ix);
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ordinal: Option<usize>, spans: Vec<std::ops::Range<usize>>) -> ResultLine {
        ResultLine {
            line: 1,
            text: "x".to_string(),
            hit: ordinal.is_some(),
            ordinal,
            spans,
        }
    }

    #[test]
    fn line_occurrences_counts_spans_not_lines() {
        // 一行两处命中 = 占两个序号（Zed 101 vs PF 旧口径 86 的差就是这么来的）
        assert_eq!(line_occurrences(&line(Some(5), vec![1..3, 7..9])), 5..7);
        assert_eq!(line_occurrences(&line(Some(0), vec![0..2])), 0..1);
        // 上下文行不占序号
        assert_eq!(line_occurrences(&line(None, vec![])), 0..0);
        // 编辑删光 span 但留着 ordinal：仍占一个
        assert_eq!(line_occurrences(&line(Some(3), vec![])), 3..4);
    }

    #[test]
    fn nearest_span_prefers_containing_then_distance() {
        let spans = vec![2..4, 10..12, 20..22];
        assert_eq!(nearest_span(&spans, 3), 0, "光标在命中内 → 该命中");
        assert_eq!(nearest_span(&spans, 11), 1);
        assert_eq!(nearest_span(&spans, 0), 0, "前方取最近的");
        assert_eq!(nearest_span(&spans, 15), 1, "两命中之间取更近的");
        assert_eq!(nearest_span(&spans, 99), 2);
        assert_eq!(nearest_span(&[], 5), 0, "无 span（漂移删空）兜底第 0 个");
    }
}
