//! 块级渲染件（v54）：表格（token 度量限宽）、图片（本地图片 LRU 缓存）、
//! 段落（行内富段拆盒）与 [`render_block`] 分发器（MdBlock → 元素）。
//! 自 mod.rs 拆出（090 重构）。

use super::*;

thread_local! {
    static MD_TABLE_CTX: std::cell::RefCell<MdTableCtx> = Default::default();
}

#[derive(Default)]
struct MdTableCtx {
    next_ix: usize,
}

/// 进入表格渲染作用域：`base_ix` 为首表序数（全文渲染传 0；doc 虚拟化
/// 列表传块文档序号）——用于生成同父下唯一的滚动容器 id。渲染结束必须
/// `md_table_scope_clear`。
pub(crate) fn md_table_scope(base_ix: usize) {
    MD_TABLE_CTX.with(|c| {
        c.borrow_mut().next_ix = base_ix;
    });
}

pub(crate) fn md_table_scope_clear() {
    // 无状态可清，保留与调用方成对的接口形状
}

/// 取当前表槽位序数（同父下唯一 id 用）。
fn md_table_slot() -> usize {
    MD_TABLE_CTX.with(|c| {
        let mut c = c.borrow_mut();
        let ix = c.next_ix;
        c.next_ix += 1;
        ix
    })
}

/// 表格：外框圆角 7px、th bg_panel 650 字重、行分隔线、偶数行斑马纹
/// （pi-web .markdown-table-wrap）。
/// 单元格显示宽度权重：ASCII 记 1、CJK/全角记 2（HTML 表 auto layout 的
/// 近似度量）。
fn cell_weight(runs: &[Run]) -> usize {
    runs.iter()
        .map(|r| {
            r.text
                .chars()
                .map(|c| if (c as u32) > 0x2e80 { 2 } else { 1 })
                .sum::<usize>()
        })
        .sum()
}

/// 最长**不可断行 token** 的显示宽度（>0x2E80 计 2）：换行只落在空白/
/// CJK 字符边界，ASCII 连续段（002068、59.71）是单一 token，其像素宽
/// 就是该列的 min-content（HTML auto layout 语义）
fn token_units(runs: &[Run]) -> usize {
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    let (mut best, mut cur) = (0usize, 0usize);
    for c in text.chars() {
        if c.is_whitespace() || (c as u32) > 0x2e80 {
            best = best.max(cur);
            cur = 0;
        } else {
            cur += 1;
        }
    }
    best.max(cur)
}

/// 表格滚动句柄键：表头 + 各行全部 run 的文本/样式/链接流式哈希（不拼大
/// 串；同内容表共享句柄，代码块同款取舍，见 hscroll.rs）。
fn table_hash(head: &[Vec<Run>], rows: &[Vec<Vec<Run>>]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    let cell = |runs: &[Run], h: &mut DefaultHasher| {
        for r in runs {
            h.write(r.text.as_bytes());
            std::mem::discriminant(&r.style).hash(&mut *h);
            r.url.hash(&mut *h);
            h.write_u8(1);
        }
        h.write_u8(2);
    };
    for c in head {
        cell(c, &mut h);
    }
    h.write_u8(3);
    for row in rows {
        for c in row {
            cell(c, &mut h);
        }
        h.write_u8(3);
    }
    h.finish()
}

fn render_table(head: &[Vec<Run>], rows: &[Vec<Vec<Run>>], t: &Theme) -> gpui::AnyElement {
    // 列宽 = 列内最长单元格的显示宽度（钳制 [6,44]），归一化后全表共用
    // 同一组相对宽度——跨行对齐成网格，长单元格换行（pi-web HTML 表
    // auto layout 的近似；flex_1 按内容分配导致每行列位漂移，已废）
    // pi-flash patch: 列数以**表头**为准（GFM 行缺格补空、多格丢弃）。列宽
    // /地板只由满格行贡献——短行不参与：pi 的 subagent 完成文案把
    // `Structured result: {...}` 紧贴表格末行（无空行），GFM 会吞成一条单
    // 格行，其 ~200 字符 JSON 是不可断 token，会把第 1 列地板抬到 > 表宽，
    // 横向滚动兜底后其后各列被整体顶出视口（2 列表的第 2 列直接不显示）。
    // 短行照常渲染，只是不污染列宽。
    let n_cols = head.len().max(1);
    const MIN_W: usize = 6;
    const MAX_W: usize = 44;
    let mut weights = vec![MIN_W; n_cols];
    for (ci, cell) in head.iter().enumerate() {
        weights[ci] = weights[ci].max(cell_weight(cell).clamp(MIN_W, MAX_W));
    }
    for row in rows.iter().filter(|r| r.len() == n_cols) {
        for (ci, cell) in row.iter().enumerate() {
            weights[ci] = weights[ci].max(cell_weight(cell).clamp(MIN_W, MAX_W));
        }
    }
    let total: f32 = weights.iter().sum::<usize>() as f32;
    let fracs: Vec<f32> = weights.iter().map(|w| *w as f32 / total).collect();

    // pi-flash patch: 每列像素地板——最长不可断 token × 0.7em（ASCII 实测
    // advance 0.5~0.63em，0.7 取保守上限；CJK 一字 1em < 2×0.7em 亦安全）
    // + px(10)×2 内边距 + 2 圆整。纯比例分配在大列（锁到 44）撑大分母时
    // 会把窄列压到内容宽以下折行（"002068" 断成 00206/8），与 TextView
    // 表格同坑同修；此处无 window 不做实测，按字号估算（表头 BASE/正文 13）
    let mut token_w = vec![0usize; n_cols];
    for (ci, cell) in head.iter().enumerate() {
        token_w[ci] = token_w[ci].max(token_units(cell));
    }
    for row in rows.iter().filter(|r| r.len() == n_cols) {
        for (ci, cell) in row.iter().enumerate() {
            token_w[ci] = token_w[ci].max(token_units(cell));
        }
    }
    let min_ws: Vec<f32> = token_w
        .iter()
        .map(|&u| u as f32 * BASE * 0.7 + 22.)
        .collect();

    // pi-flash patch（pi-web 模式）：格子 min_w(地板) 只抬不压，表框不做
    // 任何折减/测宽——Σmin 超过表框时行抬到 Σmin（见 row_min_w），溢出由
    // 表框 overflow_x_scroll 接住（pi-web .markdown-table-wrap
    // overflow-x: auto 同款匌底），横向滚动消化，格子永不破格。竖滚穿透
    // 外层列表（restrict_scroll_to_axis），shift+wheel/触控板横滚。
    let table_ix = md_table_slot();
    // 行地板 = Σ列地板。gpui 的滚动范围只看**直接子元素**的布局盒（div.rs
    // prepaint content_size = 子元素 bounds 并集）：行默认只占表框宽，格子
    // 撑出行盒的部分是「裁掉」而非「可滚」——滚动条滚不动。行自己先抬到
    // Σ地板，表框才量得出内容宽；行内格子再按 flex_shrink 让位到恰好填满
    // 行宽（Σ地板 ≤ 行宽恒成立，末列不再被顶出行盒）。
    let row_min_w = min_ws.iter().sum::<f32>();

    // 地板只抬不压：其余列按 flex_shrink 让位，各自地板仍受保护；
    // 格内超长仍受 relative(frac) 约束换行
    let cell_div = |frac: f32, min_w: f32| {
        div()
            .w(relative(frac))
            .min_w(px(min_w))
            .px(px(10.))
            .py(px(6.))
    };

    // pi-flash patch（pi-web 模式）：底色/分隔线/斑马纹全部落在单元格层
    // （非行层）——溢出滚动区（超出首行/斑马行盒的部分）同样带色带线。
    // 表头 bg_panel + 底线：
    let head_cells: Vec<gpui::AnyElement> = head
        .iter()
        .enumerate()
        .map(|(ci, cell)| {
            let head_color = crate::appearance::theme::mix_rgb(t.text, t.text_muted, 0.88);
            let mut cell_el = cell_div(fracs[ci], min_ws[ci])
                .bg(rgb(t.bg_panel))
                .border_b_1()
                .border_color(rgb(t.border))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(head_color));
            // ks7w 二期：doc 预览表头单元格换 vendor TextView 划选（spec.size
            // + SEMIBOLD，与 sized_text(cell, t, BASE, ...) 同尺寸）；含公式/
            // 空单元格回退自研
            if doc_mode() {
                if let Some(el) = super::doc::DocSelectableText::table_cell(
                    cell,
                    active_md_spec().size,
                    1.5,
                    FontWeight::SEMIBOLD,
                    head_color,
                ) {
                    cell_el = cell_el.child(el);
                } else {
                    cell_el = cell_el.child(sized_text(
                        cell,
                        t,
                        BASE,
                        1.5,
                        head_color,
                        FontWeight::SEMIBOLD,
                    ));
                }
            } else {
                cell_el = cell_el.child(sized_text(
                    cell,
                    t,
                    BASE,
                    1.5,
                    head_color,
                    FontWeight::SEMIBOLD,
                ));
            }
            cell_el.into_any_element()
        })
        .collect();
    let head_row = div().flex().min_w(px(row_min_w)).children(head_cells);

    let body_rows: Vec<gpui::AnyElement> = rows
        .iter()
        .enumerate()
        .map(|(ri, row)| {
            let zebra = ri % 2 == 1;
            let is_last_row = ri == rows.len() - 1;
            let mut line = div().flex().min_w(px(row_min_w));
            // pi-flash patch: 按表头列数铺满（GFM 短行补空格）——网格与
            // 列线跨行对齐，短行不再只占部分宽度
            for ci in 0..n_cols {
                let mut cell_el = cell_div(fracs[ci], min_ws[ci]);
                if zebra {
                    cell_el = cell_el.bg(rgba(t.bg_subtle));
                }
                if !is_last_row {
                    cell_el = cell_el.border_b_1().border_color(rgb(t.border));
                }
                if let Some(cell) = row.get(ci) {
                    // ks7w 二期：doc 预览正文单元格换 vendor TextView 划选
                    //（spec.size-1 + NORMAL，与 sized_text(cell, t, 13., ...)
                    // 同尺寸）；含公式/空单元格回退自研
                    let selectable = if doc_mode() {
                        super::doc::DocSelectableText::table_cell(
                            cell,
                            active_md_spec().size - 1.,
                            1.5,
                            FontWeight::NORMAL,
                            t.text,
                        )
                        .map(|el| el.into_any_element())
                    } else {
                        None
                    };
                    cell_el = cell_el.child(selectable.unwrap_or_else(|| {
                        sized_text(cell, t, 13., 1.5, t.text, FontWeight::NORMAL)
                    }));
                }
                line = line.child(cell_el);
            }
            line.into_any_element()
        })
        .collect();

    // pi-flash patch（pi-web 模式）：表框 = w_full + overflow_x_scroll +
    // 轴限滚（唯一 id 由 TLS 序数保证，同父下多表不撞），替代原
    // overflow_hidden（矩形裁剪）+折减匌底。
    //
    // pi-flash patch（2026-12-21）：横向滚动条。光有 overflow_x_scroll 只
    // 裁不画条——gpui 核心不画滚动条，滚动位存在元素私有状态里外面够不
    // 着；必须 track_scroll 交出句柄，再在 relative 外壳里挂一条 absolute
    // 细条（Scrollbar 自带布局在 0.2.2 下测不出 thumb，见 hscroll.rs）。
    // 句柄按表内容哈希键控（代码块同款 TLS 表）。细条落末行下内边距 +
    // 半行距里（bottom 2），不盖字；PF 主题 ScrollbarShow::Always → 溢出
    // 即常显（thumb 长度 = 可见占比，一眼看出还有几列被切）。细条只在真
    // 溢出时挡鼠标（block_mouse_except_scroll，滚轮照旧放行）。
    let scroll = h_scroll(table_hash(head, rows));
    div()
        .relative()
        .w_full()
        .mt(px(8.))
        .mb(px(8.))
        .child(
            div()
                .id(("md-table", table_ix))
                .w_full()
                .overflow_x_scroll()
                .restrict_scroll_to_axis(true)
                .track_scroll(&scroll.handle)
                .border_1()
                .border_color(rgb(t.border))
                .rounded(px(7.))
                .child(head_row)
                .children(body_rows),
        )
        .child(h_scrollbar_guarded(
            &scroll,
            px(2.),
            px(7.),
            ("md-table-bar", table_ix),
        ))
        .into_any_element()
}

/// 行内 code 盒（pi-web .markdown-inline-code）：mono（槽位字号 -1.12 =
/// 0.92em 的绝对差换算）+ bg-subtle + 圆角 5 + padding 1px 5px + 70% 边框
/// 描边；颜色恒 --text（引用块内不继承）。
/// gpui 行内 highlight 换不了字体家族，拆盒才能落 mono。

/// 行内富段：含 Code/Math 的段落拆 flex-wrap 段（文本段内部自然换行，
/// code = 等宽盒、公式 = 图片）；纯文本段落保持单一 StyledText。
fn paragraph_element(runs: &[Run], t: &Theme, color: u32) -> AnyElement {
    let rich = runs
        .iter()
        .any(|r| matches!(r.style, Style::Code | Style::Math | Style::DisplayMath));
    if !rich {
        // pi-flash-ks7w：doc 预览纯文本段交给 vendor TextView 划选（会话同
        // 链路，见 doc.rs DocSelectableText）；空段回退自研。行距 = 同款 1.5
        if doc_mode() {
            if let Some(el) = super::doc::DocSelectableText::paragraph(runs, color) {
                return el.into_any_element();
            }
        }
        // 行距 = --line-height-normal 1.5（asar 提取；原 1.7 是臆造值，
        // 用户实测与 Obsidian 行距差一档，整页发松）
        return sized_text(runs, t, BASE, 1.5, color, FontWeight::NORMAL);
    }
    let flush = |row: gpui::Div, tr: &mut Vec<Run>, t: &Theme, color: u32| -> gpui::Div {
        if !tr.is_empty() {
            let taken = std::mem::take(tr);
            // ks7w 三期：doc 预览富段的文本碎片也交给 vendor TextView，
            // 与 code 盒同 scope 连成可划选/可拷贝的整段。
            if doc_mode() {
                if let Some(el) = super::doc::DocSelectableText::rich_chunk(&taken, color) {
                    return row.child(el);
                }
            }
            return row.child(div().max_w_full().child(sized_text(
                &taken,
                t,
                BASE,
                1.5,
                color,
                FontWeight::NORMAL,
            )));
        }
        row
    };
    let mut row = div().w_full().flex().flex_wrap().items_end();
    let mut text_run: Vec<Run> = Vec::new();
    for r in runs {
        match r.style {
            Style::Code => {
                row = flush(row, &mut text_run, t, color);
                // ks7w 三期：doc 预览的 code 盒文本层换 plain TextView（外观
                // 不变），可与周围文本一起划选、拷贝
                if doc_mode() {
                    if let Some(el) = super::doc::DocSelectableText::inline_code(&r.text, t) {
                        row = row.child(el);
                        continue;
                    }
                }
                row = row.child(inline_code_box(&r.text, t));
            }
            Style::Math => {
                row = flush(row, &mut text_run, t, color);
                row = row.child(crate::editor::markdown::render::math::inline_element(
                    &r.text, t,
                ));
            }
            Style::DisplayMath => {
                row = flush(row, &mut text_run, t, color);
                // 块级公式：flex_wrap 下 w_full 独占一行
                row = row.child(div().w_full().child(
                    crate::editor::markdown::render::math::block_element(&r.text, t),
                ));
            }
            _ => text_run.push(r.clone()),
        }
    }
    row = flush(row, &mut text_run, t, color);
    row.into_any_element()
}

pub(crate) fn render_block(
    b: &MdBlock,
    depth: usize,
    t: &Theme,
    streaming: bool,
    color: u32,
) -> AnyElement {
    match b {
        MdBlock::Heading { level, runs } => {
            let doc = doc_mode();
            let spec = active_md_spec();
            // 文档模式 = Obsidian 默认主题标题阶梯（doc_size_for_level，asar
            // 提取）；聊天区维持 pi-web 标题规则（h1 1.16em …）
            let size = if doc {
                doc_size_for_level(*level, spec.size)
            } else {
                size_for_level(*level)
            };
            // pi-web 标题规则：h1/h2/h4-h6 = var(--text)（引用块内也是），
            // h3 = color-mix(text 88%, muted)；文档模式 = Obsidian（--h*-color
            // 默认继承正文全色，只靠字号/字重分层）
            let color = if !doc && *level == 3 {
                crate::appearance::theme::mix_rgb(t.text, t.text_muted, 0.88)
            } else {
                t.text
            };
            let text_size = if doc { size } else { spec.size + (size - BASE) };
            // 标题行高（Obsidian h1/h2 1.2、h3 1.3、h4 1.4、h5/h6 1.5，
            // asar 提取；原 1.35 偏松显矮）；Obsidian 标题无底部分隔线，
            // 去掉原 Zed/GitHub 形制的 h1/h2 border-b
            let head_lh = match level {
                1 | 2 => 1.2,
                3 => 1.3,
                4 => 1.4,
                _ => 1.5,
            };
            // 字重对齐 Obsidian（--h1-weight 700 / h2-h6 600，asar 提取）。
            // 注意容器 font_weight 传不进 runs（gpui 限制，见 base_style 注
            // 释），runs_element 必须显式同传——此前 runs 固定 SEMIBOLD，
            // h1 实际渲染 600 偏细
            let head_weight = if doc && *level == 1 {
                FontWeight::BOLD
            } else {
                FontWeight::SEMIBOLD
            };
            // pi-flash-ks7w：doc 标题（无公式 run）交给 vendor TextView 划选。
            // 行内 code 可喂（vendor code span 底色高亮 = 自研「标题内 code
            // 兑底」同规）；Math/DisplayMath 留自研路径。h6 字重 vendor 硬
            // 编码 MEDIUM(500) vs Obsidian 600——微漂移接受（h6 军见）
            if doc
                && !runs
                    .iter()
                    .any(|r| matches!(r.style, Style::Math | Style::DisplayMath))
            {
                if let Some(el) = super::doc::DocSelectableText::heading(
                    *level,
                    runs,
                    size,
                    head_lh,
                    head_weight,
                    color,
                ) {
                    return el.into_any_element();
                }
            }
            div()
                .w_full()
                .font_weight(head_weight)
                .text_size(px(text_size))
                .line_height(relative(head_lh))
                .child(runs_element(runs, t, size, head_lh, color, head_weight))
                .into_any_element()
        }
        MdBlock::Paragraph { runs } => paragraph_element(runs, t, color),
        MdBlock::Code { code, lang, .. } => {
            if doc_mode() {
                render_code_block_doc(lang, code, t)
            } else {
                render_code_block(lang, code, t, streaming).into_any_element()
            }
        }
        MdBlock::Quote { blocks } => {
            if doc_mode() {
                // 文档模式 = Obsidian 引用块：左侧 3px accent 竖线 + 文字全色。
                // 底色 = --blockquote-background-color = 主题 crust 50% 叠 base
                // （md_quote_bg，LATTE 实测 #e5e8ee；用户拍板保留 Obsidian 淡底）
                div()
                    .w_full()
                    .border_l_3()
                    .border_color(rgb(t.accent))
                    .bg(rgb(crate::appearance::theme::md_quote_bg(t)))
                    .pl(px(14.))
                    .py(px(2.))
                    .child(render_blocks(blocks, depth + 1, t, streaming, t.text))
                    .into_any_element()
            } else {
                // 聊天气泡维持 pi-web blockquote：左灰线 + bg-subtle + muted
                //（pi-web blockquote color: var(--text-muted)——经 color 参数
                // 落进内部段落的 StyledText）
                div()
                    .w_full()
                    .border_l_3()
                    .border_color(rgb(crate::appearance::theme::mix_rgb(
                        t.border,
                        t.text_muted,
                        0.75,
                    )))
                    .rounded_r(px(6.))
                    .bg(rgba(t.bg_subtle))
                    .px(px(11.))
                    .py(px(6.))
                    .child(render_blocks(blocks, depth + 1, t, streaming, t.text_muted))
                    .into_any_element()
            }
        }
        MdBlock::ListItem {
            depth: d,
            marker,
            runs,
            task,
        } => {
            let task = *task;
            // 悬挂缩进（pi-web ul{padding-left:22px} + li{padding-left:2px}
            // + list-style-position:outside）：marker 落在文字左侧的固定
            // 槽里，文字统一从槽宽起排，嵌套每层 +22px。
            // marker 右对齐（Obsidian/浏览器 outside marker 同款，用户拍
            // 板）：句点列钉死 = 列准，多位数字向左延展；em 制槽宽下槽内
            // 余量随字号等比放大，延展始终落在槽内——既不撞正文（v0.5.2
            // 定宽 24 + 左对齐，文件字体 26 时 "10." 句点叠进首字）也不越
            // 出内容缘
            // items_start（非 center）：pi-web outside marker 与内容第一行
            // 对齐——多行 item 时圆点/勾选框必须钉在首行，垂直居中会漂到
            // 整条 item 中间；行盒 = 1.5×字号（--line-height-normal），文本
            // marker（"1."）行盒同高
            // 自然落首行
            let spec = active_md_spec();
            let doc = doc_mode();
            // 槽宽 em 相对（GitHub ol{padding-left:2em} / Obsidian 同制）：
            // 24px 是 1.7em@14 的历史设计稿基准值，floor 保小字号不缩。em 制后
            // 圆点/勾选框/编号共用同一槽宽，两类列表正文列恒一致
            let slot_w = (spec.size * 1.7).max(24.);
            // 文档态 = Obsidian 列表 marker 是专用列、内容居中（用户拍板
            // + 截图实测：编号 ink 中心 = 圆点中心 = 文字列左缘 - 0.85em
            // ≈ 槽宽 1.7em 的一半）：槽 justify_center、pr 0。目测所有
            // 编号（1. 2. 3.）与圆点在同一竖轴上居中“成列”，不是右对齐
            // （右对齐时编号和圆点因字形宽窄不同中心错开，用户红框）
            // 聊天态维持 pi-web：右对齐 + 0.5em 间隙
            let slot_pr = if doc { 0. } else { (spec.size * 0.5).max(6.) };
            let marker_color = if doc {
                // Obsidian 像素实测（用户截图）：marker/圆点 = rgb(108,111,133)
                // = Catppuccin subtext0；AnuPpuccin 把 --text-faint 重定义为
                // subtext0（theme.css 3309），不是 asar 默认的 overlay0。
                // LATTE.text_dim 正好是 subtext0；原来用 text_faint（overlay0
                // 0x9ca0b0）渲染出一片浅灰（用户对比截图）
                t.text_dim
            } else {
                t.text_faint
            };
            let slot = div()
                .w(px(slot_w))
                .flex_shrink_0()
                .flex()
                .items_start()
                .when(doc, |b| b.justify_center())
                .when(!doc, |b| b.justify_end())
                .pr(px(slot_pr))
                // 字体大小设置.md「list mark = 设置值」；绝对差换算下
                // 不随外层标题字号复利放大
                .text_size(px(spec.size))
                .line_height(relative(1.5))
                // marker 样式 = Obsidian 默认 app.css：ol/ul li::marker 只设
                // color: var(--list-marker-color)，无字重规则 = 正常粗细；
                // accent 渗色/SEMIBOLD 均为臆造，用户拍板去之
                .text_color(rgb(marker_color));
            let marker_el: AnyElement = match task {
                // c12: 任务项 marker = 14px 复选框（选中 = accent 10% 淡底 +
                // 55% 边框 + accent 对勾，pi-web :checked 规则）；top:0.35em
                // 钉在首行（pi-web input 绝对定位 top 0.35em parity）
                Some(checked) => slot
                    .child(
                        div()
                            .mt(px(5.))
                            .w(px(14.))
                            .h(px(14.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(if checked {
                                crate::appearance::theme::mix_rgb(t.accent, t.border, 0.55)
                            } else {
                                t.border
                            }))
                            .bg(rgb(if checked {
                                crate::appearance::theme::mix_rgb(t.accent, t.bg, 0.10)
                            } else {
                                t.bg
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(checked, |b| {
                                b.child(
                                    div()
                                        .text_size(px(crate::ui::tokens::fixed::MD_CHECK_GLYPH))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(t.accent))
                                        .child(SharedString::from(tr("action.confirm_mark"))),
                                )
                            }),
                    )
                    .into_any_element(),
                // 无序列表：画 0.45em 实心圆（Chrome list-style disc 尺寸），
                // 首行行盒内垂直居中——"•" 字形在 14px 下只有 ~4px 且偏细；
                // 直径封顶 6px：会话 14px 档即 6px（用户拍板的观感锚点），
                // 预览字号更大（文件字体+1）不再带着圆点等比放大（Obsidian
                // 圆点同为定值不随字号），预览/会话观感一致
                None if marker == "•" => {
                    let dot = ((0.45 * spec.size).round()).min(6.);
                    let first_line = 1.5 * spec.size;
                    slot.child(
                        div()
                            .mt(px(((first_line - dot) / 2.).max(0.)))
                            .size(px(dot))
                            .rounded(px(dot / 2.))
                            // 圆点色同上（--list-bullet-border: none，无 accent）
                            .bg(rgb(marker_color)),
                    )
                    .into_any_element()
                }
                None => slot
                    .child(SharedString::from(marker.clone()))
                    .into_any_element(),
            };
            // 文档态缩进：对照用户 Obsidian 截图量得（标题 ink 左缘→列表
            // 文字 ink 左缘 = 1.8em）：顶层文字列 = 1.8em（不是 2.25em），
            // 嵌套每层再叠 2.25em（--list-indent）；槽叠进缩进带 = pl = 总
            // 缩进 - 槽宽，槽右缘钉在文字列。聊天态维持 pi-web 22px/层
            // （顶层贴边，气泡内空间小，不跟 Obsidian）
            let li_pl = if doc_mode() {
                let indent_total = spec.size * 1.8 + *d as f32 * spec.size * 2.25;
                (indent_total - slot_w).max(0.)
            } else {
                *d as f32 * 22.
            };
            div()
                .flex()
                .pl(px(li_pl))
                .child(marker_el)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(paragraph_element(runs, t, t.text)),
                )
                .into_any_element()
        }
        MdBlock::Table { head, rows } => render_table(head, rows, t).into_any_element(),
        MdBlock::Image {
            url,
            alt,
            width,
            seq,
        } => render_image(url, *width, alt, *seq, t),
        MdBlock::Math { latex } => crate::editor::markdown::render::math::block_element(latex, t),
        MdBlock::Mermaid { source } => {
            // pi-web MermaidBlock parity：流式期间只显源码；失败回退源码块
            if !streaming {
                if let Some(el) =
                    crate::editor::markdown::render::mermaid::diagram_element(source, t.dark)
                {
                    return el;
                }
            }
            render_code_block("mermaid", source, t, true).into_any_element()
        }
        MdBlock::Rule => rule_line(t),
    }
}

/// pi-web hr：渐变淡出线（linear-gradient 90deg transparent-border-
/// transparent）。gpui 渐变仅两停靠点，用底线 + 两端 18% 遮罩复现。
/// markdown `---` 分隔线与轮末文件卡片的隔线共用（2026-12-24 用户令：
/// 文件卡片不再用代码块框装，改用同款分隔线）。
pub(crate) fn rule_line(t: &Theme) -> gpui::AnyElement {
    let base: gpui::Hsla = rgb(t.border).into();
    let bg: gpui::Hsla = rgb(t.bg).into();
    let bg_a0 = gpui::Hsla { a: 0., ..bg };
    div()
        .w_full()
        .h(px(1.))
        .relative()
        .child(div().size_full().bg(base))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(relative(0.18))
                .h_full()
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(bg, 0.),
                    gpui::linear_color_stop(bg_a0, 1.),
                )),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .w(relative(0.18))
                .h_full()
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(bg_a0, 0.),
                    gpui::linear_color_stop(bg, 1.),
                )),
        )
        .into_any_element()
}

mod image;

pub(crate) use image::local_img_probe;
use image::render_image;

#[cfg(test)]
mod table_scroll_tests {
    //! 宽表横向滚动条的回归锁（pi-flash-ml0d，2026-12-21）。
    //!
    //! 现象：表框 `overflow_x_scroll` 只裁不画条——gpui 核心不画滚动条，
    //! 宽表末列被切、鼠标用户没条可拖。修法 = 表框 `track_scroll` 交句柄 +
    //! relative 外壳里挂 absolute 细条 `Scrollbar::horizontal`。本测锁三件事：
    //! ① 横向滚轮写进句柄（= 句柄真挂在表框上，Scrollbar 才会随动）；
    //! ② 拖 thumb 写句柄（表框随动）；③ 窄表不溢出时细条零痕迹——Scrollbar
    //! 不注册按下监听，拖不出偏移。
    use super::*;
    use crate::editor::markdown::MdBlock;
    use gpui::{
        Context, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        ParentElement, Render, ScrollDelta, ScrollWheelEvent, Styled, TestAppContext,
        VisualTestContext, Window, div, point, px,
    };
    use std::time::Duration;

    /// 容器窄到列地板之和必超它
    const WIDTH: f32 = 260.;
    const WIDE_A: &str = "WispSnow-angel2-web-remake-design-remake-gdd-reference-class-stats-reference-generated-04-units-progression-balance";
    const WIDE_B: &str = "WispSnow-angel2-web-remake-design-remake-gdd-systems-promotion-05-ai-and-difficulty-reverse-gdd-original-gdd";

    struct Probe {
        src: String,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(WIDTH)).child(crate::editor::markdown::render(
                &self.src,
                crate::appearance::theme::theme(),
                false,
            ))
        }
    }

    fn table(a: &str, b: &str) -> String {
        format!("| # | url | ok |\n|---|---|---|\n| S1 | {a} | y |\n| S2 | {b} | y |\n")
    }

    /// 测试平台窗口不会自动重绘，每次状态变化后显式重画。
    fn paint(window: &mut VisualTestContext) {
        window.update(|window, cx| window.draw(cx).clear());
        window.run_until_parked();
    }

    /// 开窗并画两帧。主题滚动条模式钉成 Always（与 appearance/mod.rs 一致），
    /// 不受系统设置影响。
    fn open<'a>(cx: &'a mut TestAppContext, src: &str) -> &'a mut VisualTestContext {
        cx.update(|cx| {
            gpui_component::init(cx);
            gpui_component::Theme::global_mut(cx).scrollbar_show =
                gpui_component::scroll::ScrollbarShow::Always;
        });
        let src = src.to_string();
        let (_, window) = cx.add_window_view(move |_, _| Probe { src });
        paint(window);
        paint(window);
        window
    }

    /// 这张表在 TLS 句柄表里的那一条（键 = 表内容哈希，与 render_table 同源）
    fn scroll_of(src: &str) -> std::rc::Rc<crate::editor::markdown::hscroll::HScroll> {
        let blocks = cached_blocks(src, false);
        let Some(MdBlock::Table { head, rows }) = blocks.first() else {
            panic!("首块应是表格");
        };
        h_scroll(table_hash(head, rows))
    }

    fn pt(p: (f32, f32)) -> gpui::Point<gpui::Pixels> {
        point(px(p.0), px(p.1))
    }

    fn mouse_down(window: &mut VisualTestContext, p: (f32, f32)) {
        window.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: pt(p),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
    }

    fn mouse_move(window: &mut VisualTestContext, p: (f32, f32)) {
        window.simulate_event(MouseMoveEvent {
            position: pt(p),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        });
    }

    fn mouse_up(window: &mut VisualTestContext, p: (f32, f32)) {
        window.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: pt(p),
            modifiers: Modifiers::default(),
            click_count: 1,
        });
    }

    fn wheel_x(window: &mut VisualTestContext, p: (f32, f32), dx: f32) {
        window.simulate_mouse_move(pt(p), None, Modifiers::none());
        window.simulate_event(ScrollWheelEvent {
            position: pt(p),
            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
            ..Default::default()
        });
    }

    /// 悬停 thumb、按下、向右拖 `dx`。Scrollbar 拖拽有 8ms 限速，拖前真睡一下。
    fn drag_thumb(window: &mut VisualTestContext, thumb: (f32, f32), dx: f32) {
        window.simulate_mouse_move(pt(thumb), None, Modifiers::none());
        paint(window);
        std::thread::sleep(Duration::from_millis(12));
        mouse_down(window, thumb);
        paint(window);
        mouse_move(window, (thumb.0 + dx, thumb.1));
        mouse_up(window, (thumb.0 + dx, thumb.1));
    }

    #[gpui::test]
    fn wide_table_wheel_and_thumb_share_the_handle(cx: &mut TestAppContext) {
        let src = table(WIDE_A, WIDE_B);
        let window = open(cx, &src);
        let scroll = scroll_of(&src);
        let b = scroll.handle.bounds();
        assert!(b.size.width > px(0.), "表框应已布局");
        let max = scroll.handle.max_offset().width;
        assert!(max > px(0.), "宽表必须横向溢出");

        // ① 横向滚轮 → 句柄（没 track_scroll 的话这里仍是 0）
        let body = (f32::from(b.left()) + 20., f32::from(b.top()) + 20.);
        wheel_x(window, body, -60.);
        paint(window);
        let after_wheel = scroll.handle.offset().x;
        assert!(
            after_wheel < px(-30.) && after_wheel >= -max,
            "横向滚轮应写进句柄: {after_wheel:?} / max {max:?}"
        );

        // ② 拖 thumb：先滚回左端，再从 thumb 起点向右拖
        wheel_x(window, body, f32::from(max) + 10.);
        paint(window);
        assert_eq!(scroll.handle.offset().x, px(0.), "滚回左端");
        let thumb = (f32::from(b.left()) + 30., f32::from(b.bottom()) - 6.);
        drag_thumb(window, thumb, 80.);
        let after_drag = scroll.handle.offset().x;
        assert!(
            after_drag < px(-30.) && after_drag >= -max,
            "拖 thumb 应写句柄: {after_drag:?} / max {max:?}"
        );
    }

    #[gpui::test]
    fn narrow_table_has_no_live_scrollbar(cx: &mut TestAppContext) {
        let src = table("short-a", "short-b");
        let window = open(cx, &src);
        let scroll = scroll_of(&src);
        let b = scroll.handle.bounds();
        assert_eq!(scroll.handle.max_offset().width, px(0.), "窄表不溢出");
        let thumb = (f32::from(b.left()) + 30., f32::from(b.bottom()) - 6.);
        drag_thumb(window, thumb, 80.);
        assert_eq!(
            scroll.handle.offset().x,
            px(0.),
            "不溢出 → 细条零痕迹，拖不动"
        );
    }
}
