//! 结果内直接编辑（083-B）——对齐 Zed「结果面板 = 真编辑器」。
//!
//! Zed 机制（已核实，`crates/search/src/project_search.rs`）：
//! - 结果编辑器 `Editor::for_multibuffer`（:1555-1560）绑定 MultiBuffer（共享源
//!   `Entity<Buffer>`），打字经 `MultiBuffer::edit`（multi_buffer.rs:1500-1620）
//!   **直接落源 Buffer**，无任何「结果→源文件」搬运步骤；
//! - 匹配高亮 = `multi_buffer::Anchor` 随编辑自动漂移（:2452-2468
//!   `highlight_matches`），**编辑不触发匹配重算**——results_editor 的
//!   `Edited` 事件只处理 selection→match_index（:1567-1574）；
//! - 只有 query 输入框变化才重搜（重建 ranges）。
//!
//! PF 底座没有 MultiBuffer/Anchor（见 results.rs 头注释），对齐的是**数据流
//! 语义**，逐条映射：
//!
//! | Zed | PF |
//! |---|---|
//! | 摘录段 = MultiBuffer excerpt（真编辑器） | 摘录段 = 多行 InputState（`auto_grow`+折行+行号 gutter） |
//! | 打字直落源 Buffer | 编辑 = 段级 diff → 行级 patch 写盘（`replace.rs` 同轮子；PF 磁盘即真值） |
//! | Anchor 漂移，高亮不重算 | 字节区间漂移（`drift_lines`，外扩语义），**不重扫、不校验** |
//! | 同 buffer 后续 excerpt 行号位移 | 同文件后续段行号平移 Δline（`drift_lines` 返回行差） |
//! | 计数不变 | 计数不变（`block.count`/`matches` 不动） |
//!
//! 已知偏差（记录在案，083 文档同步）：Zed 活跃命中 = 光标最近的命中，PF 无
//! SelectionChanged 事件 → 段获焦时取段内首个命中；写盘防抖 vs Zed 脏 buffer
//! 手动 Ctrl+S（PF 磁盘即真值）。

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, Focusable, HighlightStyle, WeakEntity};
use gpui_component::input::{DecorationProvider, Decorations, InputEvent, InputState, Rope};

use super::super::{Chat, EditKey, FilePatches, ResultLine, SegEdit, SegPatch};
use crate::appearance::theme::theme;
use crate::editor::markdown::wysiwyg::style::partition;

/// 写盘防抖（与搜索联动防抖同值：InputState notify = 全窗重建，写回必须防抖）
const FLUSH_DEBOUNCE_MS: u64 = 250;

// -------------------------------------------------------------------
// 段输入件：懒建 + 逐帧同步（渲染侧入口）
// -------------------------------------------------------------------

/// 取/建一个段的输入件（结果渲染 item 闭包内调用：`InputState::new` 要
/// `&mut Window`）。返回 `None` = 无 Chat 句柄（gpui 渲染测试静态回退路径）。
pub(crate) fn ensure_segment_input(
    weak: &WeakEntity<Chat>,
    key: EditKey,
    lines: &[ResultLine],
    window: &mut gpui::Window,
    cx: &mut App,
) -> Option<gpui::Entity<InputState>> {
    weak.upgrade()?.update(cx, |chat, cx| {
        let ui = &mut chat.ws.search;
        if let Some(se) = ui.edits.get(&key) {
            return Some(se.ed.clone());
        }
        let text = segment_text(lines);
        // Zed results_editor（project_search.rs:1556-1559）：可编辑、
        // set_searchable(false)（结果面板不嵌 buffer search bar）；
        // auto_grow(1, MAX) = 按折行后行数长高（高 max 会截断内容——
        // 定高模式不行），soft_wrap = Zed 结果编辑器的折行行为。
        let ed = cx.new(|scx| {
            InputState::new(window, scx)
                .auto_grow(1, usize::MAX)
                .soft_wrap(true)
                .line_number(true)
                .searchable(false)
        });
        // 初值（set_value 也发 Change；镜像先登记再订阅 → 无回声）
        ed.update(cx, |st, scx| {
            st.set_value(text.clone(), window, scx);
        });
        // 每键/焦点订阅（editor/view.rs 同款）。**必须 `.detach()`**：
        // `cx.subscribe` 返回的 `Subscription` 在 Drop 时就地退订，
        // `let _ = cx.subscribe(..)` = 订阅注册完当帧即失效——段内打字不发
        // Change、失焦不落盘、获焦不定 active（083-B 发布版实测：结果内改了
        // 内容全部不落盘就是这个）。detach 把句柄交出去，订阅活到实体释放。
        let sub_key = key.clone();
        cx.subscribe(&ed, move |chat, ed, ev: &InputEvent, cx| match ev {
            InputEvent::Change => on_segment_change(chat, &ed, cx),
            // 获焦 = 光标落到段内（键盘 Tab / 点击）——按光标定 active
            InputEvent::Focus => chat.search_segment_cursor(&sub_key, cx),
            // 失焦 = 立即落盘（减少待写窗口；重搜/替换/关面板另有 flush 钩子）
            InputEvent::Blur => flush_now(chat, cx),
            _ => {}
        })
        .detach();
        ui.edits.insert(
            key,
            SegEdit {
                ed: ed.clone(),
                text,
            },
        );
        Some(ed)
    })
}

/// 渲染帧逐段同步：行号位数（结果集最宽行号同宽 = Zed `widest_line_number()`）、
/// 行号内容 provider（源文件行号——段内 `buffer_row` 是 0 基顺序号）、命中
/// 高亮 provider（段字节区间 → 装饰）。字段交换不 notify，无帧循环。
pub(crate) fn sync_segment_frame(
    ed: &gpui::Entity<InputState>,
    segment: &[ResultLine],
    digits: usize,
    active: Option<usize>,
    cx: &mut App,
) {
    let first = segment.first().map(|l| l.line).unwrap_or(1);
    // 段级字节区间（行内 span → 段坐标；行偏移 = 各行 len + 1 个 \n）
    let mut offsets = Vec::with_capacity(segment.len() + 1);
    let mut off = 0usize;
    for l in segment {
        offsets.push(off);
        off += l.text.len() + 1; // 行尾 \n（与 segment_text 拼接一致）
    }
    let mut spans: Vec<(Range<usize>, bool)> = Vec::new();
    for (i, l) in segment.iter().enumerate() {
        for (k, s) in l.spans.iter().enumerate() {
            let a = offsets[i] + s.start;
            let b = offsets[i] + s.end;
            if a < b {
                // 活跃标在**具体出现**上：行内第 k 个出现 = ordinal + k
                let act = l.ordinal.is_some_and(|o| active == Some(o + k));
                spans.push((a..b, act));
            }
        }
    }
    let deco = Rc::new(SegDeco { spans }) as Rc<dyn DecorationProvider>;
    ed.update(cx, |st, _| {
        st.line_number_digits = Some(digits);
        st.line_number_provider = Some(Rc::new(move |row: u32| format!("{}", first + row).into()));
        st.set_decorations(Some(deco.clone()));
    });
}

// -------------------------------------------------------------------
// 编辑回流：diff → 漂移 → 补丁队列 → 防抖写盘
// -------------------------------------------------------------------

/// 段输入件 Change：段级 diff → 命中区间漂移（不重算）→ 块模型更新（单块深
/// 拷贝）→ 补丁入队 → 防抖写盘。
fn on_segment_change(chat: &mut Chat, ed: &gpui::Entity<InputState>, cx: &mut gpui::Context<Chat>) {
    // 按 entity_id 反查 key（段小，表小；重搜换代即清）
    let key = chat
        .ws
        .search
        .edits
        .iter()
        .find(|(_, se)| se.ed.entity_id() == ed.entity_id())
        .map(|(k, _)| k.clone());
    let Some(key) = key else { return };
    let new_text = ed.read(cx).text().clone().to_string();
    let (rel, first_line) = (key.0.clone(), key.1);
    let tree_root = chat.ws.tree_root.clone();

    let Some(block_ix) = chat.ws.search.blocks.iter().position(|b| b.rel == rel) else {
        return;
    };
    let Some(seg_ix) = chat.ws.search.blocks[block_ix]
        .segments
        .iter()
        .position(|seg| seg.first().map(|l| l.line) == Some(first_line))
    else {
        return;
    };

    let (new_seg, line_delta, patch) = {
        let ui = &mut chat.ws.search;
        let Some(se) = ui.edits.get_mut(&key) else {
            return;
        };
        if new_text == se.text {
            return; // set_value 回声（防御；正常链路镜像先登记）
        }
        let old_text = std::mem::replace(&mut se.text, new_text.clone());
        // 漂移：旧段文本 = 镜像（= 上次同步后的 join），新文本 = 实体当前值
        let seg = &ui.blocks[block_ix].segments[seg_ix];
        let (lines, delta) = drift_lines(seg, &old_text, &new_text);
        let old_count = old_text.split('\n').count();
        let patch = SegPatch {
            first_line,
            old_last_line: first_line
                .saturating_add(old_count as u32)
                .saturating_sub(1),
            new_lines: new_text.split('\n').map(str::to_string).collect(),
        };
        (lines, delta, patch)
    };

    let ui = &mut chat.ws.search;
    // 单块深拷贝更新（Vec<Arc<ResultBlock>>：只有被编辑的块付克隆成本）
    let arc = ui.blocks[block_ix].clone();
    let mut b = (*arc).clone();
    // 同文件后续段行号平移 Δline（Zed：同 buffer 的后续 excerpt 行号随编辑
    // 位移；文本/span 不动——锚点漂移语义）
    if line_delta != 0 {
        for seg in b.segments.iter_mut().skip(seg_ix + 1) {
            for l in seg.iter_mut() {
                l.line = l.line.saturating_add_signed(line_delta as i32);
            }
        }
    }
    b.segments[seg_ix] = new_seg;
    ui.blocks[block_ix] = Arc::new(b);

    // 后续段的编辑键随行号平移重挂（键 = rel + 段首行号）
    let stale: Vec<EditKey> = ui
        .edits
        .keys()
        .filter(|(r, fl)| *r == rel && *fl > first_line)
        .cloned()
        .collect();
    for k in stale {
        if let Some(se) = ui.edits.remove(&k) {
            ui.edits.insert(
                (rel.clone(), k.1.saturating_add_signed(line_delta as i32)),
                se,
            );
        }
    }

    // 补丁入队（行号 = **排队时刻的磁盘行号**；base_sig = 排队时刻磁盘基准，
    // flush 校验防外部改动竞态；flush 按段首升序套用，原始行号互斥区间）
    let fp = ui.patch_queue.entry(rel.clone()).or_insert_with(|| {
        let base_sig = tree_root
            .as_ref()
            .and_then(|root| crate::services::workspace::file_sig(&root.join(&rel)));
        FilePatches {
            patches: Vec::new(),
            base_sig,
        }
    });
    fp.patches.push(patch);
    ui.flush_task = Some(cx.spawn(async move |weak, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(FLUSH_DEBOUNCE_MS))
            .await;
        let _ = weak.update(cx, |chat, cx| flush_now(chat, cx));
    }));
    cx.notify();
}

/// 一段编辑的行级差异 → 新段行 + 同文件行位移量。
///
/// 字节级公共前缀/后缀 diff（`P`/`Q_old`/`Q_new`/`delta`），把旧行区间与
/// 命中 span 当作锚点区间漂移（**外扩语义**，对齐 Zed anchor：区间外不动、
/// 区间后平移 `delta`、相交则端点收敛到编辑区边界；插入点落在边界 → 包含）。
/// 不重扫、不校验（Zed 高亮随编辑漂移，不验证是否仍匹配）。
///
/// 行模型重建：新文本按 `\n` 切行；每行继承「漂移后区间覆盖其行首的旧行」的
/// `hit`/`ordinal`（每旧行只让第一个新行继承，防 ordinal 重复）；无覆盖 =
/// 上下文行。`line_delta` = 新行数 − 旧行数。
pub(crate) fn drift_lines(seg: &[ResultLine], old: &str, new: &str) -> (Vec<ResultLine>, i64) {
    let (p, q_old, q_new, delta) = byte_diff(old, new);

    // 旧行 → 漂移后区间；命中 span（段坐标）→ 漂移后区间
    let mut old_ranges = Vec::with_capacity(seg.len());
    let mut off = 0usize;
    for l in seg {
        old_ranges.push(drift_span(off..off + l.text.len(), p, q_old, q_new, delta));
        off += l.text.len() + 1;
    }
    let mut seg_spans: Vec<(Range<usize>, Option<usize>)> = Vec::new();
    {
        let mut off = 0usize;
        for l in seg {
            for s in &l.spans {
                let r = drift_span(off + s.start..off + s.end, p, q_old, q_new, delta);
                if r.start < r.end {
                    seg_spans.push((r, l.ordinal));
                }
            }
            off += l.text.len() + 1;
        }
    }

    // 新文本切行（字节偏移；空文本 = 1 行）
    let new_lines: Vec<&str> = new.split('\n').collect();
    let mut new_offsets = Vec::with_capacity(new_lines.len());
    let mut off = 0usize;
    for l in &new_lines {
        new_offsets.push(off);
        off += l.len() + 1;
    }

    let first_no = seg.first().map(|l| l.line).unwrap_or(1);
    let mut used = vec![false; seg.len()]; // 每旧行只让第一个新行继承
    let mut out = Vec::with_capacity(new_lines.len());
    for (i, text) in new_lines.iter().enumerate() {
        let lstart = new_offsets[i];
        let lend = lstart + text.len();
        // 命中 span ∩ 行（行内坐标；漂移后的空 span 已滤）
        let spans: Vec<Range<usize>> = seg_spans
            .iter()
            .filter_map(|(r, _)| {
                let a = r.start.max(lstart).min(lend);
                let b = r.end.max(lstart).min(lend);
                (a < b).then(|| (a - lstart)..(b - lstart))
            })
            .collect();
        // hit/ordinal 继承：第一个「漂移后区间覆盖行首」的旧行
        let (mut hit, mut ordinal) = (false, None);
        for (j, r) in old_ranges.iter().enumerate() {
            if used[j] {
                continue;
            }
            if r.start <= lstart && lstart < r.end {
                hit = seg[j].hit;
                ordinal = seg[j].ordinal;
                used[j] = true;
                break;
            }
        }
        out.push(ResultLine {
            line: first_no + i as u32,
            text: (*text).to_string(),
            spans,
            hit,
            ordinal,
        });
    }
    (out, new_lines.len() as i64 - seg.len() as i64)
}

/// 字节级公共前缀/后缀 diff：`(P, Q_old, Q_new, delta)`。
pub(crate) fn byte_diff(old: &str, new: &str) -> (usize, usize, usize, i64) {
    let o = old.as_bytes();
    let n = new.as_bytes();
    let min = o.len().min(n.len());
    let mut p = 0usize;
    while p < min && o[p] == n[p] {
        p += 1;
    }
    let mut s = 0usize;
    while s < min - p && o[o.len() - 1 - s] == n[n.len() - 1 - s] {
        s += 1;
    }
    let q_old = o.len() - s;
    let q_new = n.len() - s;
    (p, q_old, q_new, new.len() as i64 - old.len() as i64)
}

/// 锚点区间漂移（外扩语义）：全在前不动；全在后平移 `delta`；相交则端点
/// 收敛到编辑区边界（start→P、end→Q_new），插入点落在边界 → 外扩包含。
pub(crate) fn drift_span(
    r: Range<usize>,
    p: usize,
    q_old: usize,
    q_new: usize,
    delta: i64,
) -> Range<usize> {
    let start = if r.start <= p {
        r.start
    } else if r.start >= q_old {
        (r.start as i64 + delta).max(0) as usize
    } else {
        p
    };
    let end = if r.end <= p {
        r.end
    } else if r.end >= q_old {
        (r.end as i64 + delta).max(0) as usize
    } else {
        q_new
    };
    start.min(end)..start.max(end)
}

/// 段文本（行按 \n 拼接；InputState 无尾换行——与实体文本同构，diff 基准一致）。
fn segment_text(lines: &[ResultLine]) -> String {
    let mut s = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            s.push('\n');
        }
        s.push_str(&l.text);
    }
    s
}

// -------------------------------------------------------------------
// 防抖写盘（replace.rs 同轮子：读盘→套补丁→写回→file_cache/tab 同步）
// -------------------------------------------------------------------

/// 立即落盘全部待写补丁（防抖到期 / 失焦 / 重搜 / 替换 / 关面板前调用）。
///
/// 每文件：脏文件与冲突文件**跳过**（对齐 replace.rs：不抢编辑器未落盘的
/// 内容）；base_sig 校验防排队期间外部改动；按段首行号升序套用（原始行号
/// 互斥区间）；decode/encode/写盘/file_cache 同步全复用 replace.rs 的口径。
pub(crate) fn flush_now(chat: &mut Chat, cx: &mut gpui::Context<Chat>) {
    let Some(root) = chat.ws.tree_root.clone() else {
        return;
    };
    if chat.ws.search.patch_queue.is_empty() {
        return;
    }
    let queue = std::mem::take(&mut chat.ws.search.patch_queue);
    let mut skipped_dirty = 0usize;
    let mut skipped_stale = 0usize;
    let mut rels: Vec<&String> = queue.keys().collect();
    rels.sort();
    for rel in rels {
        let fp = &queue[rel];
        let abs = root.join(rel);
        // 脏/冲突跳过（file_cache 是编辑器 tab 的真值）
        if chat
            .ws
            .file_cache
            .get(&abs)
            .is_some_and(|f| f.dirty || f.conflict.is_some())
        {
            skipped_dirty += fp.patches.len();
            continue;
        }
        // 外部改动竞态守卫：磁盘 sig 与排队时刻基准比对
        let sig_now = crate::services::workspace::file_sig(&abs);
        if fp.base_sig != sig_now {
            skipped_stale += fp.patches.len();
            continue;
        }
        let Ok(bytes) = std::fs::read(&abs) else {
            skipped_stale += fp.patches.len();
            continue;
        };
        let Ok(decoded) = crate::editor::file_content::decode_text(bytes) else {
            skipped_stale += fp.patches.len();
            continue;
        };
        let mut lines: Vec<String> = decoded
            .text
            .split_inclusive('\n')
            .map(str::to_string)
            .collect();
        if !apply_patches(&mut lines, &fp.patches) {
            skipped_stale += fp.patches.len();
            continue;
        }
        let out: String = lines.concat();
        let encoded = crate::editor::file_content::encode_text(
            out.clone(),
            decoded.encoding,
            decoded.has_bom,
        );
        if std::fs::write(&abs, encoded).is_err() {
            skipped_stale += fp.patches.len();
            continue;
        }
        // 已开 tab 同步（内容 + 磁盘基准），避免 watcher 把它判成外部改动；
        // 编辑器值由渲染帧经 reload_pending 灌入（set_value 要 &mut Window）
        if let Some(ft) = chat.ws.file_cache.get_mut(&abs) {
            ft.content = out;
            ft.rev = ft.rev.wrapping_add(1);
            ft.conflict = None;
            ft.dirty = false;
            // 磁盘基准必须**写后重取**（`sig_now` 是写前签名：拿它当新基准，
            // watcher 下一条事件就看成外部改动 → 冲突横幅/重载，下次编辑会被
            // 「脏/冲突跳过」拦下。replace.rs = 写后重取，同口径）
            ft.disk_sig = crate::services::workspace::file_sig(&abs);
            if ft.editor.is_some() {
                ft.reload_pending = true;
            }
        }
    }
    // 两种跳过（脏缓冲 + 排队期间外部改动/写盘失败）合并报数：文案本来就
    // 涵盖两种原因；旧版只报脏缓冲，外部改动那批是**静默丢弃**（编译警告
    // 也在提示 `skipped_stale` 没被用）
    let skipped = skipped_dirty + skipped_stale;
    if skipped > 0 {
        let msg = crate::i18n::tf("search.edit_skipped", &[("n", skipped.to_string())]);
        chat.ws.search.notice = Some((msg, true));
    }
    cx.notify();
}

/// 把一个文件的补丁（**排队时刻行号**、互斥区间）套到行列表上。
/// 返回 false = 行号越界/重叠（磁盘被外部改动），调用方按陈旧丢弃。
///
/// 行尾换行处理：补丁**末行**继承原段末行的行尾（CRLF 保留、「末尾无换行」
/// 的文件保留无换行——对齐 replace_in_text 的 CRLF 口径）。
pub(crate) fn apply_patches(lines: &mut Vec<String>, patches: &[SegPatch]) -> bool {
    let mut sorted: Vec<&SegPatch> = patches.iter().collect();
    sorted.sort_by_key(|p| (p.first_line, p.old_last_line));
    // 互斥校验（段天然互斥；防御性拒绝重叠）
    for w in sorted.windows(2) {
        if w[1].first_line <= w[0].old_last_line {
            return false;
        }
    }
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut cursor = 0usize; // 0-based 已消费行数
    for p in sorted {
        let s = p.first_line.saturating_sub(1) as usize;
        // old_last_line = 1 基含尾 → 0 基含尾 = -1，消费 [s..=e]
        let e = p.old_last_line.saturating_sub(1) as usize;
        if s < cursor || e >= lines.len() {
            return false;
        }
        out.extend(lines[cursor..s].iter().cloned());
        // 行尾归一：用户在 InputState 里敲的都是 \n，落盘按文件约定归一，
        // 防混合行尾。原段末行带 CRLF → 新行全用 CRLF；否则新行用 \n；
        // 末行再原样继承原段末行的尾部（可能无尾换行）
        let orig = &lines[e];
        let (sep, tail) = if orig.ends_with("\r\n") {
            ("\r\n", "\r\n")
        } else if orig.ends_with('\n') {
            ("\n", "\n")
        } else {
            ("\n", "")
        };
        for (i, nl) in p.new_lines.iter().enumerate() {
            out.push(if i + 1 == p.new_lines.len() {
                format!("{nl}{tail}")
            } else {
                format!("{nl}{sep}")
            });
        }
        cursor = e + 1;
    }
    out.extend(lines[cursor..].iter().cloned());
    *lines = out;
    true
}

// -------------------------------------------------------------------
// 焦点 / 导航
// -------------------------------------------------------------------

impl Chat {
    /// 换根前的结果内待写补丁落盘（switch_tree_root ①a：flush_now 按当前
    /// tree_root 解析相对路径，必须在换根前调）。
    pub(crate) fn search_flush_pending(&mut self, cx: &mut gpui::Context<Self>) {
        flush_now(self, cx);
    }
}

/// 段输入件是否持焦（focus 白名单用：漏了打不进字）。
pub(crate) fn search_segment_focused(chat: &Chat, window: &gpui::Window, cx: &App) -> bool {
    chat.ws
        .search
        .edits
        .values()
        .any(|se| se.ed.read(cx).focus_handle(cx).is_focused(window))
}

/// Esc（段输入件 propagate）→ 聚焦查询框（Zed ToggleFocus 的
/// 结果→查询方向；查询框 Esc 保留 PF 关面板语义，见 results.rs 头注释）。
pub(crate) fn focus_query_from_results(chat: &mut Chat, cx: &mut Context<Chat>) {
    // 焦点当帧交查询框（TextInput::focus_soon，open_project_search 同款）
    if let Some(q) = chat.ws.search.query.clone() {
        q.update(cx, |input, cx| input.focus_soon(cx));
    }
    cx.notify();
}

// -------------------------------------------------------------------
// 高亮装饰（每帧纯函数）
// -------------------------------------------------------------------

/// 段装饰：命中 span 底色（命中 = `bg_selected`；活跃命中 = accent 混色——
/// Zed `search.active_match_background` 的等价物；PF 2026-10-21 定案的活跃
/// 命中左缘竖条在 InputState 里画不了，改为活跃 span 底色，偏差记录在案）。
struct SegDeco {
    /// (段字节区间, 是否活跃)
    spans: Vec<(Range<usize>, bool)>,
}

impl DecorationProvider for SegDeco {
    fn decorate(
        &self,
        text: &Rope,
        _visible_lines: Range<usize>,
        _selection: Range<usize>,
        _folded_sections: &[gpui_component::input::SectionFold],
    ) -> Option<Decorations> {
        if self.spans.is_empty() {
            return None;
        }
        let total = text.len();
        if total == 0 {
            return None;
        }
        let t = theme();
        // 全覆盖分区（wysiwyg partition：按序、全覆盖、间隙填默认样式）；
        // 漂移端点理论上落在编辑边界=字符边界，防御非边界端点（丢弃越界
        // 端点 = 不给那一刀上色，不影响其他 run 对齐）
        let mut overlaps = Vec::new();
        for (r, act) in &self.spans {
            let (a, b) = (r.start.min(total), r.end.min(total));
            if a < b && is_char_boundary(text, a) && is_char_boundary(text, b) {
                let bg = if *act {
                    blend(accent_rgb(&t), t.bg_selected, 0.32)
                } else {
                    t.bg_selected
                };
                overlaps.push((
                    a..b,
                    HighlightStyle {
                        background_color: Some(gpui::rgb(bg).into()),
                        ..Default::default()
                    },
                ));
            }
        }
        if overlaps.is_empty() {
            return None;
        }
        let styles = partition(overlaps, total);
        Some(Decorations::new(
            text.clone(),
            styles,
            vec![],
            vec![],
            vec![],
            vec![],
        ))
    }
}

/// UTF-8 字符边界校验（ropey Rope 无 is_char_boundary；漂移端点理论上落在
/// 编辑边界=字符边界，防御非边界端点污染 shaping——非边界端点不上色）。
fn is_char_boundary(text: &Rope, at: usize) -> bool {
    if at == 0 || at >= text.len() {
        return true;
    }
    let mut c = 0usize;
    for chunk in text.chunks() {
        let n = chunk.len();
        if c + n > at {
            return chunk.is_char_boundary(at - c);
        }
        c += n;
    }
    true
}

/// accent 主色（`t.accent` 是 `u32` RGB 字面量）。
fn accent_rgb(t: &crate::appearance::theme::Theme) -> [f32; 3] {
    let v = t.accent;
    [
        (v >> 16) as f32,
        ((v >> 8) & 0xff) as f32,
        (v & 0xff) as f32,
    ]
}

/// 前景混背景（alpha = 前景权重）。
fn blend(fg: [f32; 3], bg: u32, alpha: f32) -> u32 {
    let (br, bgc, bb) = (
        (bg >> 16) as f32,
        ((bg >> 8) & 0xff) as f32,
        (bg & 0xff) as f32,
    );
    let mix = |f: f32, b: f32| ((f * alpha + b * (1. - alpha)).round() as u32).clamp(0, 255);
    (mix(fg[0], br) << 16) | (mix(fg[1], bgc) << 8) | mix(fg[2], bb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(line: u32, text: &str, spans: Vec<Range<usize>>, ordinal: Option<usize>) -> ResultLine {
        ResultLine {
            line,
            text: text.to_string(),
            spans,
            hit: ordinal.is_some(),
            ordinal,
        }
    }

    // ---- byte_diff ----

    #[test]
    fn byte_diff_insert_middle() {
        // "abcdef" → "abcXYdef"：P=3 S=3 Q_old=3 Q_new=5 delta=+2
        let (p, q_old, q_new, delta) = byte_diff("abcdef", "abcXYdef");
        assert_eq!((p, q_old, q_new, delta), (3, 3, 5, 2));
    }

    #[test]
    fn byte_diff_delete() {
        // "abcdef" → "abef"：P=2 S=2 Q_old=4 Q_new=2 delta=-2
        let (p, q_old, q_new, delta) = byte_diff("abcdef", "abef");
        assert_eq!((p, q_old, q_new, delta), (2, 4, 2, -2));
    }

    // ---- drift_span（外扩语义，对齐 Zed anchor）----

    #[test]
    fn drift_span_outside_before_stays() {
        assert_eq!(drift_span(0..2, 3, 4, 6, 2), 0..2);
    }

    #[test]
    fn drift_span_after_shifts() {
        assert_eq!(drift_span(5..7, 3, 4, 6, 2), 7..9);
        assert_eq!(drift_span(5..7, 3, 4, 2, -2), 3..5);
    }

    #[test]
    fn drift_span_insert_inside_grows() {
        // old="abcdef" span[2,5) "cde"，insert "XY"@3 → new="abcXYdef"
        // span 覆盖插入 → [2,7) "cXYde"
        assert_eq!(drift_span(2..5, 3, 3, 5, 2), 2..7);
    }

    #[test]
    fn drift_span_delete_inside_shrinks() {
        // old="abcdef" span[2,5)，delete "cd"[2,4) → new="abef"，span [2,3) "e"
        assert_eq!(drift_span(2..5, 2, 4, 2, -2), 2..3);
    }

    #[test]
    fn drift_span_fully_deleted_collapses() {
        // span[2,4) "cd" 被 delete → 空（丢弃）
        assert_eq!(drift_span(2..4, 2, 4, 2, -2), 2..2);
    }

    #[test]
    fn drift_span_insert_at_boundaries_includes() {
        // 插入点落在 span 起点 → 外扩包含（Bias 外扩）
        // old="abcdef" span[2,5)，insert "X"@2 → new="abXcdef"：P=2 S=4 Q_old=2 Q_new=3
        assert_eq!(drift_span(2..5, 2, 2, 3, 1), 2..6);
    }

    // ---- drift_lines ----

    #[test]
    fn drift_lines_text_edit_keeps_hits() {
        // 一行内改文字（命中词不动）：行数不变、span 平移
        let seg = vec![line(10, "fn foo() {}", vec![3..6], Some(0))];
        let (out, delta) = drift_lines(&seg, "fn foo() {}", "fn bar() {}");
        assert_eq!(delta, 0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "fn bar() {}");
        assert_eq!(out[0].spans, vec![3..6]); // "foo"→"bar" 同宽，span 不动
        assert_eq!(out[0].ordinal, Some(0));
        assert_eq!(out[0].line, 10);
    }

    #[test]
    fn drift_lines_insert_line_shits_ordinal_once() {
        // 命中行拆成两行：新第一行继承 hit/ordinal，新增行 = 上下文
        let seg = vec![
            line(5, "alpha", vec![0..5], Some(3)),
            line(6, "beta", vec![], None),
        ];
        let (out, delta) = drift_lines(&seg, "alpha\nbeta", "alpha\nXY\nbeta");
        assert_eq!(delta, 1);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].text, "alpha");
        assert_eq!(out[0].ordinal, Some(3));
        assert_eq!(out[1].text, "XY");
        assert_eq!(out[1].ordinal, None); // 新行不继承 ordinal（防重复）
        assert!(!out[1].hit);
        assert_eq!(out[2].text, "beta");
        assert_eq!(out[2].line, 7); // 行号顺延
    }

    #[test]
    fn drift_lines_delete_hit_text_drops_span() {
        // 命中词被删：span 收缩为空 → 高亮丢弃，ordinal 保留（不校验——Zed 语义）
        let seg = vec![line(2, "keep TARGET drop", vec![5..11], Some(1))];
        let (out, delta) = drift_lines(&seg, "keep TARGET drop", "keep  drop");
        assert_eq!(delta, 0);
        assert_eq!(out[0].text, "keep  drop");
        assert!(out[0].spans.is_empty());
        assert_eq!(out[0].ordinal, Some(1));
        assert!(out[0].hit);
    }

    // ---- apply_patches ----

    fn patch(first: u32, last: u32, lines: &[&str]) -> SegPatch {
        SegPatch {
            first_line: first,
            old_last_line: last,
            new_lines: lines.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn apply_patches_replaces_range() {
        let mut lines: Vec<String> = "l1\nl2\nl3\nl4\n"
            .split_inclusive('\n')
            .map(str::to_string)
            .collect();
        assert!(apply_patches(&mut lines, &[patch(2, 3, &["X1", "X2"])]));
        assert_eq!(lines.join(""), "l1\nX1\nX2\nl4\n");
    }

    #[test]
    fn apply_patches_last_line_inherits_crlf() {
        let mut lines: Vec<String> = vec!["a\r\n".to_string(), "b\r\n".to_string()];
        assert!(apply_patches(&mut lines, &[patch(2, 2, &["B"])]));
        assert_eq!(lines.join(""), "a\r\nB\r\n");
    }

    #[test]
    fn apply_patches_multiline_inherits_crlf_convention() {
        let mut lines: Vec<String> = vec!["a\r\n".to_string(), "b\r\n".to_string()];
        assert!(apply_patches(&mut lines, &[patch(2, 2, &["B1", "B2"])]));
        assert_eq!(lines.join(""), "a\r\nB1\r\nB2\r\n");
    }

    #[test]
    fn apply_patches_no_trailing_newline_multi_row() {
        // 无尾换行的段拆多行：中间行补分隔符，末行仍无尾换行
        let mut lines: Vec<String> = vec!["a\n".to_string(), "tail".to_string()];
        assert!(apply_patches(&mut lines, &[patch(2, 2, &["T1", "T2"])]));
        assert_eq!(lines.join(""), "a\nT1\nT2");
    }

    #[test]
    fn apply_patches_no_trailing_newline_kept() {
        let mut lines: Vec<String> = vec!["a\n".to_string(), "tail".to_string()];
        assert!(apply_patches(&mut lines, &[patch(2, 2, &["T"])]));
        assert_eq!(lines.join(""), "a\nT");
    }

    #[test]
    fn apply_patches_rejects_overlap_and_out_of_range() {
        let mut lines: Vec<String> = vec!["a\n".to_string(), "b\n".to_string()];
        assert!(!apply_patches(
            &mut lines,
            &[patch(1, 2, &["x"]), patch(2, 2, &["y"])]
        ));
        assert!(!apply_patches(&mut lines, &[patch(5, 6, &["x"])]));
    }

    // ---- segment_text ----

    #[test]
    fn segment_text_joins_without_trailing_newline() {
        let seg = vec![line(1, "a", vec![], None), line(2, "b", vec![], None)];
        assert_eq!(segment_text(&seg), "a\nb");
    }
}
