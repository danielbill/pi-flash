//! render_assistant_turn：整轮装配（工作详情组折叠/展开、最终回答、
//! hover 操作栏、written files chips）。

use super::*;

/// 一轮 agent 回复（用户消息 → 下一用户消息之间的全部 assistant 消息）。
/// pi-web ChatWindow 轮分组 parity（v56-1）：思考+工具调用全部收进
/// 「工作详情」组——有最终回答时默认折叠、流式中/无最终回答时展开；
/// 最终回答 = 末条 assistant 的尾部 text/image 连续段
/// （splitFinalAssistantBlocks parity），其前置块同样入组；每条 assistant
/// 消息自带模型名标签；usage 只取最终消息（omitUsage parity）。hover
/// 操作栏（复制整轮/用时/时间）为自定义豁免项。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_assistant_turn(
    turn: &[&Msg],
    // 轮内各消息的全局索引（thinking/copy key 用）
    turn_ixs: &[usize],
    // 本会话项目目录（轮末 written files chips 相对路径解析基准；
    // SessionRuntime.cwd，pi-flash-8db3——进程 cwd 是安装目录，禁用）
    turn_cwd: Option<&std::path::Path>,
    start_ix: usize,
    weak: &gpui::WeakEntity<Chat>,
    collapsed: &HashMap<(usize, usize), bool>,
    t: &theme::Theme,
    model_label: &str,
    // Some(est_tokens)：此轮正在流式（最后一个 assistant 消息）
    stream_info: Option<u64>,
    // Some(tps)：流式速度（pi-web 300ms tick 估算，四档配色）
    stream_tps: Option<f32>,
    meta: MsgMeta,
    // 操作栏悬停显影（Chat.bar_hover，pi-web hovered state parity）
    bar_revealed: bool,
    // 复制反馈（032 恢复）：runtime.copy_flash 点亮中 → 栏换 ✓ 已复制
    copied: bool,
    // 「新分支」目标（None = 锚点还没回来，按钮不出；观察窗恒 None）
    fork: Option<ForkAnchor>,
    // 只读观察窗（044-0）：消息操作栏随输入面板一并隐藏
    read_only: bool,
) -> gpui::AnyElement {
    // pi-web onMouseEnter/Leave parity：悬停整轮（无遮挡后代，见 bar_hover_wired）
    let mut col = bar_hover_wired(
        div()
            .id(SharedString::from(format!("turn-{start_ix}")))
            .w_full()
            .mb(px(16.))
            .flex()
            .flex_col(),
        weak,
        start_ix,
    );
    let is_working = stream_info.is_some();

    // pi-web findFinalAssistantIndex：有 answer 连续段的末条 assistant，
    // 兜底取末条 assistant
    let final_pos = turn
        .iter()
        .rposition(|m| m.role == Role::Assistant && msg_has_answer(m))
        .or_else(|| turn.iter().rposition(|m| m.role == Role::Assistant));
    let Some(final_pos) = final_pos else {
        return col.into_any_element();
    };
    let final_msg = turn[final_pos];
    let final_gix = turn_ixs[final_pos];
    let answer_start = split_answer_start(&final_msg.blocks);
    let answer_len = final_msg.blocks.len() - answer_start;
    // 031-1：abort 类错误（工具执行中被打断，见 Msg::is_abort_error）按
    // 内部中断口径显示——黄点已由 live 路径置位，这里不再画红框
    let final_error =
        final_msg.stop_reason.as_deref() == Some("error") && !final_msg.is_abort_error();
    let final_truncated = final_msg.stop_reason.as_deref() == Some("length");
    let has_final_answer = answer_len > 0 || final_error || final_truncated;

    // 复制整轮文本（hover 操作栏，自定义保留）。**按需构建**：巨轮（数百条
    // assistant）的全量拼接随轮内文本线性涨，若每帧都拼，打字/流式期间每帧
    // 都是 MB 级 memcpy。操作栏只在 hover/复制反馈/分支在飞时可见，隐藏帧
    // 传空串（栏 opacity 0，copy pill 也被 isEmpty 门掉，语义不变）。
    let forking = fork.as_ref().is_some_and(|f| f.forking);
    let turn_text = if bar_revealed || copied || forking {
        let mut s = String::new();
        for m in turn {
            for b in &m.blocks {
                if let Block::Text { text, .. } = b {
                    if !text.trim().is_empty() {
                        if !s.is_empty() {
                            s.push_str("\n\n");
                        }
                        s.push_str(text);
                    }
                }
            }
        }
        s
    } else {
        String::new()
    };

    // ---- 运行中：pi-web `isLiveTail` 平铺渲染（不分组、不折叠）----
    // pi-web ChatWindow：`isLiveTail = (sessionBusy || isStreaming) &&
    // endIdx === messages.length && userIdx === lastAnchorIdx` 时，把这一轮直接
    // 平铺——每条 assistant 一个模型名行、thinking/toolCall/text 就地展开，流式
    // 那条的模型名行带 ↓token 估算 + t/s 徽章。usage 行 / 复制栏（pi-web
    // MessageView `!isStreaming` 才渲染）与「工作详情」折叠行、最终回答分区一律
    // 等到**轮末整形**（下面的 !is_working 分支）才出现。
    // 旧实现轮中就套上折叠组：思考/工具被折起来（streaming 时看不见思考框），
    // 内容高度忽大忽小，还把翻页钉顶搅乱。
    let est = stream_info.filter(|_| is_working);
    let tps = stream_tps.filter(|_| is_working);
    if is_working {
        return col
            .child(live_turn_body(
                turn,
                turn_ixs,
                weak,
                collapsed,
                t,
                model_label,
                est,
                tps,
            ))
            .into_any_element();
    }

    // ---- 「工作详情」组：全部 assistant 消息的 thinking/toolCall/text，最终
    // 消息只贡献 answer 连续段之前的前置块（pi-web processViews parity）。
    // 用户定夺 2026-12-21：结构不动，只把组内大段发言（≥ SPEECH_MIN_CHARS）
    // 在组后额外贴一份常显（speech_section）----
    // 折叠判定前置：**折叠帧一个块元素都不建**。此前组体无条件全量构建、
    // 只是最后不挂上树——巨轮（数百条 assistant）每帧照付几百次
    // render_block（内含 serde/markdown 实打实的解析工作），收起状态照样
    // 卡（688 条消息会话实测）。展开帧（用户点开）才付全款。
    let key = (start_ix, usize::MAX);
    let default_open = is_working || !has_final_answer;
    let open = collapsed.get(&key).copied().unwrap_or(default_open);

    // 组内块判定：pi-web parity，全部可显示块入组（含 text）
    let in_group = |b: &Block| block_displayable(b);
    // 条目/工具计数零成本扫描（标签文案用，不建元素）
    let (n_views, n_tools) =
        count_group_items(turn, turn_ixs, final_pos, answer_start, |b| in_group(b));

    if n_views > 0 {
        let label = crate::i18n::tf(
            "nav.work_details",
            &[("m", n_views.to_string()), ("t", n_tools.to_string())],
        );
        let weak_fold = weak.clone();
        let fold_row = div()
            .id(SharedString::from(format!("work-fold-{start_ix}")))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .ml(px(-8.))
            // 工作详情行 = 会话字号（字体大小设置.md §2）
            .text_size(crate::appearance::sess_size(0.))
            .text_color(rgb(t.text_muted))
            .cursor_pointer()
            .rounded(px(6.))
            .hover(|s| s.bg(rgb(t.bg_hover)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = weak_fold.update(cx, |c, cx| {
                    let rt = c.rt();
                    rt.update(cx, |r, _| {
                        let next = !r.collapsed.get(&key).copied().unwrap_or(false);
                        r.collapsed.insert(key, next);
                    });
                    cx.notify();
                });
            })
            .child(icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                12.,
                t.text_dim,
            ))
            .child(SharedString::from(label));
        col = col.child(fold_row);
        if open {
            // 块容器 gap 8（pi-web AssistantMessageView：label 下方 flexDirection
            // column + gap 8）；label 自带 mb 4 → label→首块 12px，与 pi-web 一致
            let mut group_body = div().mt(px(8.)).flex().flex_col();
            for (i, (m, &gix)) in turn.iter().zip(turn_ixs).enumerate().take(final_pos + 1) {
                if m.role != Role::Assistant {
                    continue;
                }
                let end = if i == final_pos {
                    answer_start
                } else {
                    m.blocks.len()
                };
                let disp: Vec<&Block> = m.blocks[..end].iter().filter(|b| in_group(b)).collect();
                if disp.is_empty() {
                    continue;
                }
                let mut item = div().mb(px(16.)).flex().flex_col().gap(px(8.));
                // 每条 assistant 消息自带模型名标签（pi-web AssistantMessageView）
                item = item.child(model_label_div(
                    m.model.as_deref().unwrap_or(model_label),
                    None,
                    None,
                    t,
                ));
                // pi-web thinkingDurationFromFile：该消息的生成时长挂到 thinking 块
                let msg_think_dur = m.end_ts.zip(m.ts).map(|(e, s)| (e - s).max(0) / 1000);
                for b in disp {
                    let streaming = is_working && i == turn.len() - 1;
                    item = item.child(render_block(
                        b,
                        gix,
                        weak,
                        collapsed,
                        t,
                        streaming,
                        msg_think_dur,
                        m.ts,
                    ));
                }
                group_body = group_body.child(item);
            }
            col = col.child(group_body);
        }
    }

    // 大段发言贴出：组内 text（含最终消息回答段之前的前置块）按消息聚合
    // 计字，只取字数最长的一段与最终回答合成同一段文本（用户定稿
    // 2026-12-21：模型名只出一次，发言段在前、回答在后，空行回行即可；
    // 短自语不贴，组本身结构不动）
    let speeches = speech_blocks(turn, turn_ixs, final_pos, answer_start, weak, collapsed, t);

    // ---- 轮末整形：最终回答分区（pi-web finalAnswerMessage）----
    // 走到这里必然 !is_working（运行中已在上面平铺返回），所以模型名行不带
    // ↓token/t-s 徽章——pi-web 的徽章只属于 isStreaming 的那条消息。
    if !speeches.is_empty() || answer_len > 0 || final_error || final_truncated {
        col = col.child(model_label_div(
            final_msg.model.as_deref().unwrap_or(model_label),
            None,
            None,
            t,
        ));
    }
    if !speeches.is_empty() || answer_len > 0 {
        // pi-web 最终回答块容器 gap 8；发言段在前、最终回答在后
        let mut answer = div().w_full().flex().flex_col().gap(px(8.));
        for s in speeches {
            answer = answer.child(s);
        }
        for b in &final_msg.blocks[answer_start..] {
            answer = answer.child(render_block(
                b,
                final_gix,
                weak,
                collapsed,
                t,
                false,
                None,
                final_msg.ts,
            ));
        }
        col = col.child(answer);
    }
    // c26/c27（pi-web providerError / truncated parity）：错误红框、截断黄框。
    // 瞬时类（429/5xx/过载/上游断流，pi 本来就自动重试）降档黄字警告——
    // 用户定调：限速不是错误是提示（2026-12-20）；不可重试类保持红档。
    if final_error {
        let raw = final_msg
            .error_message
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or("Unknown provider error");
        if final_msg.is_transient_error() {
            col = col.child(alert_box(
                format!(
                    "{}：{}",
                    tr("messages.transient_error"),
                    final_msg.friendly_error_message()
                ),
                0xca8a04,
                0xeab308,
                t,
            ));
        } else {
            col = col.child(alert_box(format!("Error: {raw}"), 0xef4444, 0xef4444, t));
        }
    }
    // 流看门狗黄字（2026-12-16 用户令：abort 类错误渲染天然静音（人工
    // ESC 是正常操作），看门狗 abort 的轮由 runtime settled 时打 stall_notice
    // 标——持久黄字框，切走再回仍在（toast 3s 即逝的补救）；配色抄截断
    // 黄框（truncated parity，用户定稿：内部中断非外部错误，不用红档）
    if let Some(notice) = final_msg.stall_notice.as_deref().filter(|s| !s.is_empty()) {
        col = col.child(alert_box(notice.to_string(), 0xca8a04, 0xeab308, t));
    }
    if final_truncated {
        col = col.child(alert_box(
            tr("messages.truncated").to_string(),
            0xca8a04,
            0xeab308,
            t,
        ));
    }
    // c24: 轮内写文件 chips（pi-web TurnWrittenFiles parity，见 written_files_chips）
    let written = turn_written_files(turn, turn_cwd);
    if let Some(chips) = written_files_card(start_ix, weak, &written, t) {
        col = col.child(chips);
    }
    // pi-web 尾随兜底（ChatWindow `for renderIdx = finalAssistantIdx + 1;
    // renderIdx < endIdx; rendered.push(renderMessage(renderIdx))` parity）:
    // 最终回答定位条之后的消息逐条平铺。最终回答之后仍可能有工具步与
    // 终局错误消息——provider 402（余额耗尽）的错误 assistant 内容为空、
    // stopReason=error，pi-web 靠逐条 MessageView 的 providerError 红框
    // 露出；缺了这段，「答案之后」的一切整体不可见，表现为会话静默终止、
    // 界面永远停在最后一次文本回答（2026-12-13 现场复现）。
    for (m, &gix) in turn[final_pos + 1..].iter().zip(&turn_ixs[final_pos + 1..]) {
        if m.role != Role::Assistant {
            continue;
        }
        let m_err = m.stop_reason.as_deref() == Some("error") && !m.is_abort_error();
        let m_truncated = m.stop_reason.as_deref() == Some("length");
        let disp: Vec<&Block> = m.blocks.iter().filter(|b| block_displayable(b)).collect();
        if disp.is_empty() && !m_err && !m_truncated {
            continue;
        }
        let mut item = div().mb(px(16.)).flex().flex_col().gap(px(8.));
        item = item.child(model_label_div(
            m.model.as_deref().unwrap_or(model_label),
            None,
            None,
            t,
        ));
        let msg_think_dur = m.end_ts.zip(m.ts).map(|(e, s)| (e - s).max(0) / 1000);
        for b in disp {
            item = item.child(render_block(
                b,
                gix,
                weak,
                collapsed,
                t,
                false,
                msg_think_dur,
                m.ts,
            ));
        }
        if m_err {
            let raw = m
                .error_message
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown provider error");
            if m.is_transient_error() {
                item = item.child(alert_box(
                    format!(
                        "{}：{}",
                        tr("messages.transient_error"),
                        m.friendly_error_message()
                    ),
                    0xca8a04,
                    0xeab308,
                    t,
                ));
            } else {
                item = item.child(alert_box(format!("Error: {raw}"), 0xef4444, 0xef4444, t));
            }
        }
        if m_truncated {
            item = item.child(alert_box(
                tr("messages.truncated").to_string(),
                0xca8a04,
                0xeab308,
                t,
            ));
        }
        col = col.child(item);
    }
    if read_only {
        // 观察窗：无复制/新分支/用时栏（变异操作随输入面板一并隐藏）
        return col.into_any_element();
    }
    col = col.child(actions_bar::assistant_action_bar(
        start_ix,
        weak,
        &turn_text,
        turn.last().and_then(|m| m.end_ts),
        meta.turn_user_ts,
        is_working,
        bar_revealed,
        copied,
        fork,
        t,
    ));
    col.into_any_element()
}

/// c24: 轮内写文件陈列卡（pi-web TurnWrittenFiles parity：由成功的
/// write/edit/apply_patch/bash 工具调用推导，绝不扫描回复文本）。
/// 用户定稿 2026-12-21：代码块样式（整框圆角 + 头栏，抄 markdown 代码块）
/// 包住 chips，与聊天里 ```code``` 同一视觉语言。
fn written_files_card(
    start_ix: usize,
    weak: &gpui::WeakEntity<Chat>,
    written: &[String],
    t: &theme::Theme,
) -> Option<gpui::AnyElement> {
    let chips = written_files_chips(start_ix, weak, written, t)?;
    let body_bg = crate::appearance::theme::mix_rgb(t.bg, t.bg_panel, 0.92);
    // 头栏：抄 markdown 代码块语言栏（左标题 + 右计数）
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
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(tr("messages.written_files"))),
        )
        .child(
            div()
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(written.len().to_string())),
        );
    let card = div()
        .w_full()
        .mt(px(10.))
        .border_1()
        .border_color(rgb(t.border))
        .rounded(px(7.))
        .overflow_hidden()
        .bg(rgb(body_bg))
        .shadow_xs()
        .child(header)
        .child(div().px(px(8.)).py(px(8.)).child(chips));
    Some(card.into_any_element())
}

/// c24: 轮内写文件 chips 横铺（由 written_files_card 套代码块框）。
fn written_files_chips(
    start_ix: usize,
    weak: &gpui::WeakEntity<Chat>,
    written: &[String],
    t: &theme::Theme,
) -> Option<gpui::AnyElement> {
    if written.is_empty() {
        return None;
    }
    let mut chips = div().flex().flex_wrap().gap(px(6.));
    for path in written {
        let p = path.clone();
        let weak_open = weak.clone();
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        chips = chips.child(
            div()
                .id(SharedString::from(format!("wf-{start_ix}-{name}")))
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(6.))
                .bg(rgba(t.bg_subtle))
                .border_1()
                .border_color(rgb(t.border))
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::sess_size(-2.))
                .text_color(rgb(t.text))
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(t.text)))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let p = p.clone();
                    let _ = weak_open.update(cx, |c, cx| {
                        c.open_file_tab(std::path::PathBuf::from(&p), cx)
                    });
                })
                .child(icon("file", 12., t.text_dim))
                .child(SharedString::from(name)),
        );
    }
    Some(chips.into_any_element())
}

/// 「工作详情」条目/工具计数零成本扫描（标签文案用，不建元素）。
/// group_block = 组内块判定（与组体同口径）。
fn count_group_items(
    turn: &[&Msg],
    turn_ixs: &[usize],
    final_pos: usize,
    answer_start: usize,
    group_block: impl Fn(&Block) -> bool,
) -> (usize, usize) {
    let (mut n_views, mut n_tools) = (0usize, 0usize);
    for (i, (m, _)) in turn.iter().zip(turn_ixs).enumerate().take(final_pos + 1) {
        if m.role != Role::Assistant {
            continue;
        }
        let end = if i == final_pos {
            answer_start
        } else {
            m.blocks.len()
        };
        if !m.blocks[..end].iter().any(|b| group_block(b)) {
            continue;
        }
        n_views += 1;
        n_tools += m.blocks[..end]
            .iter()
            .filter(|b| matches!(b, Block::ToolCall { .. }))
            .count();
    }
    (n_views, n_tools)
}

/// 大段发言的最短字数（用户定夺 2026-12-21）：拼接后短于 30 字的中间发言
/// = 过程自语（如“等通知即可，不再轮询。”），不在组外贴出。
const SPEECH_MIN_CHARS: usize = 30;

/// 大段发言贴出段：组范围（含最终消息回答段之前的前置块）内的全部
/// 非空 text，按消息聚合计字；用户定稿 2026-12-21：**只贴字数最长的一段**
/// （下结论的段模型会把来龙去脉讲全天然长，「现在改 X」类流水账天然短；
/// 全贴会把汇总区变成工作日志），不足 [`SPEECH_MIN_CHARS`] 的段不参选。
/// 返回该段的纯 text 块（不带模型名行——与最终回答共用一个模型名，见
/// render_assistant_turn 轮末整形）；组本身结构不动。
#[allow(clippy::too_many_arguments)]
fn speech_blocks(
    turn: &[&Msg],
    turn_ixs: &[usize],
    final_pos: usize,
    answer_start: usize,
    weak: &gpui::WeakEntity<Chat>,
    collapsed: &HashMap<(usize, usize), bool>,
    t: &theme::Theme,
) -> Vec<gpui::AnyElement> {
    // 该消息组范围内的可显示 text 块（final_pos 条截到 answer_start）
    let texts_of = |i: usize| -> Vec<&Block> {
        let m = turn[i];
        let end = if i == final_pos {
            answer_start
        } else {
            m.blocks.len()
        };
        m.blocks[..end]
            .iter()
            .filter(|b| matches!(b, Block::Text { .. }) && block_displayable(b))
            .collect()
    };
    // 选字数最长的一条（并列取先出现的）
    let mut best: Option<(usize, usize)> = None;
    for (i, m) in turn.iter().enumerate().take(final_pos + 1) {
        if m.role != Role::Assistant {
            continue;
        }
        let texts = texts_of(i);
        let speech_chars: usize = texts
            .iter()
            .map(|b| match b {
                Block::Text { text, .. } => text.trim().chars().count(),
                _ => 0,
            })
            .sum();
        if speech_chars < SPEECH_MIN_CHARS {
            continue;
        }
        if best.is_none_or(|(c, _)| speech_chars > c) {
            best = Some((speech_chars, i));
        }
    }
    let Some((_, i)) = best else {
        return Vec::new();
    };
    let m = turn[i];
    let gix = turn_ixs[i];
    // 发言段与最终回答同容器 gap 8 回行，不再单独 mb 16 / 模型名行
    texts_of(i)
        .into_iter()
        .map(|b| render_block(b, gix, weak, collapsed, t, false, None, m.ts).into_any_element())
        .collect()
}
