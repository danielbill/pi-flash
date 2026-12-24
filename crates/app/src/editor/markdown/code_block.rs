//! 代码块渲染（v54）：文档/气泡两版代码块（syntect 高亮、行号、复制钮）+
//! 行内 code 盒。横向滚动句柄表与滑块细条在 hscroll.rs（与表格共用）。
//! 自 mod.rs 拆出（090 重构）；AST 类型与文本件仍在 mod.rs。

use super::*;

fn push_color(
    highlights: &mut Vec<(std::ops::Range<usize>, HighlightStyle)>,
    start: usize,
    end: usize,
    c: [u8; 3],
) {
    let color = rgb(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32);
    highlights.push((
        start..end,
        HighlightStyle {
            color: Some(color.into()),
            ..Default::default()
        },
    ));
}

/// 代码块：外框圆角 7px + 头部（语言名 / 复制）+ 行号 + 高亮体（字号 =
/// 槽位字号 -1，字体大小设置.md「代码块内容」；pi-web 行高 1.62）。
/// 文档模式代码块（Zed/GitHub 预览形制）：无语言标签/行号 chrome，
/// 圆角框 + 语法高亮 + 横向滚动 + 右上角复制钮（[`code_copy_button`]，
/// Obsidian 阅读视图同款）。
pub(crate) fn render_code_block_doc(lang: &str, code: &str, t: &Theme) -> gpui::AnyElement {
    let code = code.trim_end_matches('\n');
    // Obsidian 代码块底色 = --code-background = --background-secondary-alt
    //（AnuPpuccin = --ctp-crust，LATTE 实测 #dce0e8 = t.bg_hover）；
    // 不做自造色阶（bg_step 降明度配不出 crust 的蓝紫调，用户对比驳回）
    let body_bg = crate::appearance::theme::md_code_bg(t);
    let mut text = String::new();
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for (seg, c) in cached_highlight_segments(code, lang, &t.syntax).iter() {
        if seg.is_empty() {
            continue;
        }
        let start = text.len();
        text.push_str(seg);
        push_color(&mut highlights, start, text.len(), *c);
    }
    let spec = active_md_spec();
    let base = TextStyle {
        color: rgb(t.text).into(),
        // 代码块字体 = editor 字体槽（用户拍板）：MONO_FAMILY 是 pi-web
        // 遗留等宽字，与主界面/editor 字体脱节且难看；字号仍取 file 槽
        // spec.size - 1
        font_family: spec.family.clone().into(),
        font_size: px(spec.size - 1.).into(),
        line_height: relative(1.6),
        ..Default::default()
    };
    let hash = hash_str(&format!("doc\0{lang}\0{code}"));
    let scroll = h_scroll(hash);
    let copy_btn = code_copy_button(
        SharedString::from(format!("md-code-copy-{hash:016x}")),
        code,
        t,
    );
    div()
        .relative()
        .w_full()
        .rounded(px(6.))
        .bg(rgb(body_bg))
        .overflow_hidden()
        .child(
            div()
                .id(SharedString::from(format!("md-code-doc-{hash:016x}")))
                // Zed markdown 代码块同构：滚动容器必须 display:flex——gpui
                // block 子元素被拉伸到容器宽，永远无横向溢出可滚；flex_none
                // 内层让 nowrap 文本按自然宽度溢出成可滚内容
                .flex()
                .w_full()
                .px(px(14.))
                .py(px(12.))
                .text_size(px(spec.size - 1.))
                .line_height(relative(1.6))
                .whitespace_nowrap()
                .overflow_x_scroll()
                // 锁轴：纵向滚轮穿透给外层页面滚动，横向滚轮只滚本块
                .restrict_scroll_to_axis(true)
                .track_scroll(&scroll.handle)
                .child(
                    div()
                        .flex_none()
                        .child(StyledText::new(text).with_default_highlights(&base, highlights)),
                ),
        )
        // 复制钮也画在滚动容器之后：gpui 命中测试取最后绘制者，先画的
        // absolute 钮会被后画的滚动容器吞掉点击
        .child(copy_btn)
        // 横向滑块：细条配方见 hscroll::h_scrollbar（内容不超宽时自隐藏）
        .child(h_scrollbar(&scroll, px(3.)))
        .into_any_element()
}

/// 代码块右上角复制图标钮（Obsidian 阅读视图 chrome：hover 变色、常显、
/// 点击只写剪贴板无反馈）。文档预览（[`render_code_block_doc`]）与会话
/// 消息 TextView 代码块（session/messages/textview.rs 经 vendor
/// `code_block_chrome` 钩子挂载）**共用这一份配方**——两处代码块向 Preview
/// 对齐的落点，改这里两边同步变。
///
/// 挂载方必须把它放在代码块容器的**最后**（最后绘制者 hit-test 在最前，
/// 先画的 absolute 钮会被后画的滚动容器吞掉点击）。`block_mouse_except_scroll`
/// 让身后 hitbox 在钮面不 hovered——会话侧 TextView 的划选起手守卫靠的
/// 就是它（起选监听注册在子树之后，冒泡相位先于本钮收到 mouse-down，
/// `stop_propagation` 拦不住，只能遮挡）；预览侧则是「点击退出预览」容器。
/// 滚轮照旧放行给外层列表。
pub(crate) fn code_copy_button(
    id: impl Into<gpui::ElementId>,
    code: &str,
    t: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let copy_code = code.to_string();
    div()
        .absolute()
        .top(px(crate::ui::tokens::space::SP3))
        .right(px(crate::ui::tokens::space::SP4))
        .id(id)
        .cursor_pointer()
        .rounded(px(crate::ui::tokens::radius::INLINE))
        .p(px(crate::ui::tokens::space::SP2))
        .bg(rgba(crate::appearance::theme::rgba_a(t.bg, 0.8)))
        .block_mouse_except_scroll()
        .child(crate::ui::icon_hover_hc(
            "copy",
            crate::ui::tokens::icon::SM,
            t.text_muted,
            Some(t.text),
        ))
        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
            // 阻断冒泡：预览容器把任何 mouse_down 当「退出预览回源码态」，
            // 复制是页内动作不应连带退出（链接点击同理但不经这里）
            cx.stop_propagation();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_code.clone()));
        })
}

pub(crate) fn render_code_block(lang: &str, code: &str, t: &Theme, streaming: bool) -> gpui::Div {
    let code = code.trim_end_matches('\n');
    let body_bg = crate::appearance::theme::mix_rgb(t.bg, t.bg_panel, 0.92);

    // header
    let copy_code = code.to_string();
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .px(px(10.))
        .py(px(5.))
        .bg(rgb(t.bg_panel))
        .border_b_1()
        .border_color(rgb(t.border))
        .text_size(px(crate::ui::tokens::fixed::MD_LANG_BAR))
        .child(
            div()
                .font_family(MONO_FAMILY)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(if lang.is_empty() {
                    "text".to_string()
                } else {
                    lang.to_string()
                })),
        )
        .child(
            div()
                .id("md-copy")
                .cursor_pointer()
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(t.border))
                .px(px(7.))
                .py(px(2.))
                .text_color(rgb(t.text_muted))
                .hover(|s| s.text_color(rgb(t.text)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_code.clone()));
                })
                .child(SharedString::from(crate::i18n::tr("action.copy"))),
        );

    // 代码体：行号 gutter 前缀 + 逐行高亮段
    let lines: Vec<&str> = if code.is_empty() {
        vec![""]
    } else {
        code.split('\n').collect()
    };
    // c15: 流式期间纯文本（pi-web 渲染裸 <pre>，不做 Prism 高亮）
    let mut text = String::new();
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    if streaming {
        // 纯文本，无行号无高亮
        text.push_str(code);
    } else {
        let n_digits = lines.len().to_string().len();
        let dim = rgb(t.text_dim);
        // LRU 命中返回 Rc 借用，不再每帧 clone 全部高亮段
        let segs = cached_highlight_segments(code, lang, &t.syntax);
        let mut seg_ix = 0usize;
        for (i, _) in lines.iter().enumerate() {
            // 行号 gutter
            let start = text.len();
            text.push_str(&format!("{:>w$}  ", i + 1, w = n_digits));
            highlights.push((
                start..text.len(),
                HighlightStyle {
                    color: Some(dim.into()),
                    ..Default::default()
                },
            ));
            // 该行的高亮段
            while seg_ix < segs.len() {
                let (seg, c) = &segs[seg_ix];
                match seg.find('\n') {
                    Some(pos) => {
                        let (head, _) = seg.split_at(pos);
                        if !head.is_empty() {
                            let start = text.len();
                            text.push_str(head);
                            push_color(&mut highlights, start, text.len(), *c);
                        }
                        seg_ix += 1;
                        break; // 该行结束
                    }
                    None => {
                        if !seg.is_empty() {
                            let start = text.len();
                            text.push_str(seg);
                            push_color(&mut highlights, start, text.len(), *c);
                        }
                        seg_ix += 1;
                    }
                }
            }
            if i + 1 < lines.len() {
                text.push('\n');
            }
        }
    }

    let spec = active_md_spec();
    let base = TextStyle {
        color: rgb(t.text).into(),
        font_family: MONO_FAMILY.into(),
        font_size: px(spec.size - 1.).into(),
        line_height: relative(1.62),
        ..Default::default()
    };
    let hash = hash_str(&format!("chat\0{lang}\0{code}"));
    let scroll = h_scroll(hash);

    div()
        .w_full()
        .border_1()
        .border_color(rgb(t.border))
        .rounded(px(7.))
        .overflow_hidden()
        .bg(rgb(body_bg))
        // pi-web box-shadow: 0 1px 0 border 42%（块底一条更深的细线）
        .shadow(vec![gpui::BoxShadow {
            color: gpui::rgba(crate::appearance::theme::border_alpha(t, 0x6b)).into(),
            offset: gpui::point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
        }])
        .child(header)
        .child(
            div()
                .relative()
                .w_full()
                .child(
                    div()
                        .id(SharedString::from(format!("md-code-body-{hash:016x}")))
                        // Zed 同构：flex 滚动容器 + flex_none 内层（见
                        // render_code_block_doc 注释），块级横向滚动才有
                        // 溢出内容可滚
                        .flex()
                        .w_full()
                        .px(px(13.))
                        .py(px(11.))
                        // 字号挂容器（见 sized_text 注释）：代码块 = 槽位字号 -1
                        .text_size(px(spec.size - 1.))
                        .line_height(relative(1.62))
                        // c15：长行不再裁剪——nowrap + 横向滚动（pi-web <pre> 语义）
                        .whitespace_nowrap()
                        .overflow_x_scroll()
                        // 锁轴：纵向滚轮穿透给外层页面滚动，横向滚轮只滚本块
                        .restrict_scroll_to_axis(true)
                        .track_scroll(&scroll.handle)
                        .child(div().flex_none().child(
                            StyledText::new(text).with_default_highlights(&base, highlights),
                        )),
                )
                // 横向滑块：细条配方见 hscroll::h_scrollbar
                .child(h_scrollbar(&scroll, px(3.))),
        )
}

pub(crate) fn inline_code_box(text: &str, t: &Theme) -> AnyElement {
    let spec = active_md_spec();
    let style = TextStyle {
        color: rgb(t.text).into(),
        font_family: MONO_FAMILY.into(),
        font_size: px(spec.size - 1.12).into(),
        line_height: relative(1.5),
        ..Default::default()
    };
    let box_div = div()
        .max_w_full()
        .rounded(px(5.))
        .bg(rgba(t.bg_subtle))
        .border_1()
        .border_color(gpui::rgba((t.border << 8) | 0xb3))
        .px(px(5.))
        .py(px(1.))
        // 字号挂容器（见 sized_text 注释）：行内 code = 槽位 -1.12（0.92em）
        .text_size(px(spec.size - 1.12))
        .line_height(relative(1.5));
    // 路径形 code 可点开文件标签页（pi-web 消息链接的行内 code 变体）；
    // 非路径 code 盒零改动。**必须 on_click（mouse-up）而非 on_mouse_down**：
    // 按下即触发会让「划选/复制路径文本」的手势在 mouse-down 就误开文件
    // tab——pf_test 会话里目录路径被划选即报「拒绝访问 os error 5」的元凶
    // （2026-11-04，gpui.md「拖拽起手先行误触发」陷阱的又一实例）。
    // id 用文本哈希（runs_element 的 md-link 同款）：on_click 要 stateful
    // 元素；流式增长中 id 未稳点击可能失效，定稿即恢复。
    if let Some(path) = as_file_path(text) {
        let target = md_target();
        let accent = t.accent;
        let mut hasher = DefaultHasher::new();
        hasher.write(text.as_bytes());
        let styled = StyledText::new(text.to_string()).with_default_highlights(&style, Vec::new());
        return box_div
            .id(gpui::ElementId::named_usize(
                "md-code-path",
                hasher.finish() as usize,
            ))
            .cursor_pointer()
            .hover(move |s| s.text_color(rgb(accent)))
            .on_click(move |ev, _, cx| {
                // genuine click（down→up 位移 ≤ 阈值）才开：划选/拖拽不触发
                let gpui::ClickEvent::Mouse(m) = ev else {
                    return;
                };
                if !super::doc::click_within_drag(m.down.position, m.up.position) {
                    return;
                }
                // 点击归 code 自己消费（开文件 tab），不冒泡给 md 预览容器
                // 的「点击进编辑」
                cx.stop_propagation();
                open_path_with(target.clone(), path.clone(), cx);
            })
            .child(styled)
            .into_any_element();
    }
    box_div
        .child(StyledText::new(text.to_string()).with_default_highlights(&style, Vec::new()))
        .into_any_element()
}
