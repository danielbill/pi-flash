//! 子代理工具卡渲染（委派/回收卡）。

use super::*;

use pf_context::domain::tasks::TaskStatus;

// args 投影缓存（profile + 任务名）：卡片每帧只需要两个短字段，而 args
// 里含整段 prompt——每帧整串 `serde_json::from_str` 是巨轮会话的重绘
// 大头。key = (源文哈希, 长度)，命中后还要全等校验防碰撞（同
// `tool_card::tool_preview` 的 PREVIEW_CACHE 范式）。
thread_local! {
    static ARGS_FIELDS_CACHE: std::cell::RefCell<
        std::collections::VecDeque<((u64, usize), (String, (String, String)))>,
    > = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}
/// 条数上限：卡片数量级远小于工具预览，128 条足够覆盖一屏。
const ARGS_FIELDS_CACHE_CAP: usize = 128;
/// 字节预算（存 args 原文用于全等校验）：子代理 args 以 prompt 为主，
/// 2MB 能装上千条普通任务。
const ARGS_FIELDS_CACHE_BUDGET_BYTES: usize = 2 * 1024 * 1024;

/// 卡片需要的两个 args 字段：`profile`（缺省 = 未点名 = 「继承」；`resume`
/// 显示「续聊」——续聊沿用原子代理的 profile，args 里没有）与任务名（`label`
/// 优先，退回 `prompt` / resume 的 `message` 前 25 字）。带线程局部 LRU。
fn subagent_args_fields(args: &str) -> (String, String) {
    let inherit = tr("subagent.no_profile").to_string();
    // 流式生成中（args 未到/半截 JSON）用「委派中……」占位——「继承」只留
    // 给 args 收齐后确实没点名 profile 的场景（语义：继承委派者）。
    let dispatching = tr("subagent.dispatching").to_string();
    if args.is_empty() {
        return (dispatching.clone(), String::new());
    }
    let key = (crate::editor::markdown::hash_str(args), args.len());
    ARGS_FIELDS_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache.iter().rposition(|(k, _)| *k == key) {
            if cache[pos].1.0.as_str() == args {
                let entry = cache.remove(pos).expect("pos 来自刚才的迭代");
                let out = entry.1.1.clone();
                cache.push_back(entry); // 刷新到队尾（LRU）
                return out;
            }
        }
        let out = subagent_args_fields_uncached(args, &inherit, &dispatching);
        cache.push_back((key, (args.to_string(), out.clone())));
        while cache.len() > ARGS_FIELDS_CACHE_CAP
            || cache.iter().map(|(k, _)| k.1).sum::<usize>() > ARGS_FIELDS_CACHE_BUDGET_BYTES
        {
            if cache.pop_front().is_none() {
                break;
            }
        }
        out
    })
}

fn subagent_args_fields_uncached(args: &str, inherit: &str, dispatching: &str) -> (String, String) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(args) else {
        return (dispatching.to_string(), String::new());
    };
    let resume = v.get("action").and_then(|x| x.as_str()) == Some("resume");
    let profile = v
        .get("profile")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(if resume {
            tr("subagent.resumed")
        } else {
            inherit
        })
        .to_string();
    let task = v
        .get("label")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            v.get(if resume { "message" } else { "prompt" })
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .chars()
                .take(25)
                .collect()
        });
    (profile, task)
}

/// stop_reason 的人话兜底（tooltip 用）：空结果时用户至少能看懂「为什么红」。
fn stop_reason_tip(sr: &str) -> &'static str {
    match sr {
        "max_turns" | "max_looped" => tr("subagent.max_turns"),
        "aborted" => tr("subagent.aborted"),
        "completed" => tr("subagent.done"),
        _ => "",
    }
}

/// 044-0：subagent 专属卡——向 zcode 渲染对齐的**紧凑行**（验收⑤定稿）：
/// `[状态标记] 🤖子代理 <name(profile)> <时长> <任务名(25字截断)> <完成提示>`
/// 状态标记同会话列表（运行 spark_spinner(accent) / 完成 NOTICE 青蓝点 /
/// 异常 danger 红点）；完成提示 faint（任务完成），异常态提示链接 = 正常
/// 链接样式（accent+下划线+手指，2026-11-08 用户定夺）+ hover tooltip（错误
/// 详情）；派发失败行整行 disabled（opacity 0.5 + 无 hover/手指/点击——
/// 没有子会话可开，详情看链接）。
/// 数据源（扩展 pf-subagents 的 details，snake_case）：`child_id` / `status`
/// `stop_reason` / `session_file` / `error_code` / `duration_ms`，续跑另有
/// 继承来的 `label` / `profile`（优先于 args 推导）；args 取
/// `profile` / `label` / `prompt`。整行点击 = 打开子会话（只读观察窗）。
#[allow(clippy::too_many_arguments)]
pub(super) fn render_subagent_card(
    msg_ix: usize,
    content_index: usize,
    args: &str,
    result: &str,
    is_error: bool,
    details: Option<&serde_json::Value>,
    // 时长已从规格行删除（2026-11-07 简化），形参保留对齐派发签名
    _duration_s: Option<i64>,
    // 行不区分「参数是否流式部分到达」（args 只取 name/task），保留形参
    // 以对齐派发签名
    _args_partial: bool,
    result_arrived: bool,
    _msg_ts: Option<i64>,
    weak: &gpui::WeakEntity<Chat>,
    // 旧版展开态残留槽位：紧凑行无正文，保留形参对齐签名
    _collapsed: &HashMap<(usize, usize), bool>,
    t: &theme::Theme,
) -> gpui::Div {
    // 借引用读 details 的四个字段：原实现 `details.cloned()` 每帧深拷贝整份
    // JSON，只为随后 `.get(..)`——纯浪费。
    let stop_reason = details
        .and_then(|d| d.get("stop_reason"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let session_file = details
        .and_then(|d| d.get("session_file"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let error_code = details
        .and_then(|d| d.get("error_code"))
        .and_then(|v| v.as_str());

    // args 解析结果走缓存：整串（含 prompt）每帧解析是重绘大头。
    let (profile, task) = subagent_args_fields(args);
    // 续跑继承来的身份（044-5 §3）：ack / 流式帧的 details 带 label / profile
    // （resume 的 args 里没有）——卡片显示代理自己的名字与 profile，没有才
    // 留「续聊」/ message 前缀。spawn 的 details 与 args 同值，覆盖无副作用。
    let inherited = |key: &str| {
        details
            .and_then(|d| d.get(key))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
    };
    let profile = inherited("profile").map(str::to_string).unwrap_or(profile);
    let task = inherited("label").map(str::to_string).unwrap_or(task);

    // 完成提示分类（验收⑤注 2/3）：
    //   派发失败 = 子代理根本没跑起来——PF 容量闸（CAPACITY_REACHED）、
    //              provider 侧拒绝/并发（START_REJECTED 归一）、深度/资料
    //              校验（DEPTH_LIMIT / PROFILE_INVALID / PROVIDER_UNKNOWN /
    //              BACKEND_UNSUPPORTED / DUPLICATE_CHILD）
    //   执行异常 = 跑起来后的失败——轮次用尽（max_looped/MAX_TURNS）、
    //              意外中断（aborted）、provider 服务侧异常（PROVIDER_ERROR）
    //              及其他一切非派发分码。**result 已到但 stopReason ≠
    //              completed 一律算异常**（2026-11-07 修正：live abort 的
    //              settle 不带 error_code，此前落「运行中」分支转圈到永远）
    //   任务完成 = result 到且 stopReason==completed 且无错
    //   运行中   = 其余（`.....`）
    const DISPATCH_CODES: [&str; 7] = [
        "CAPACITY_REACHED",
        "START_REJECTED",
        "DEPTH_LIMIT",
        "PROVIDER_UNKNOWN",
        "BACKEND_UNSUPPORTED",
        "PROFILE_INVALID",
        "DUPLICATE_CHILD",
    ];
    let errored = is_error || error_code.is_some();
    let dispatch_failed = error_code.is_some_and(|c| DISPATCH_CODES.contains(&c));
    let done = result_arrived && stop_reason == "completed" && !errored;
    let failed = !done && (errored || result_arrived);

    // 状态标记（验收⑤注 4：同会话列表 psp_row_slot 统一样式，15px 转圈）
    //
    // 颜色遵守四桶定规（2026-11-30）：完成青 / 错误红 / 叫停与意外中止黄 /
    // 取消灰——派发失败（CAPACITY_REACHED 等）根本没跑起来 = 取消桶，
    // aborted / max_turns = 叫停桶。统一走 `registry::status_color`，
    // 不与双菜单、046 结果点各写一套。
    let status = if done {
        TaskStatus::Completed
    } else if dispatch_failed {
        TaskStatus::Cancelled
    } else if matches!(stop_reason, "aborted" | "max_turns") {
        TaskStatus::Stopped
    } else if failed {
        TaskStatus::Failed
    } else {
        TaskStatus::Running
    };
    let mark_el: gpui::AnyElement = if status.is_running() {
        crate::ui::spark_spinner(15., t.accent)
    } else {
        crate::ui::kit::status_dot(crate::tasks::registry::status_color(status, t))
    };

    // tooltip 详情：result 全文（多行错误详情，350×100-300 滚动浮层）→
    // 分码兜底
    let err_detail: SharedString = {
        let body = result.trim();
        if !body.is_empty() {
            body.to_string()
        } else if let Some(code) = error_code {
            code.to_string()
        } else {
            // 前台子代理轮次用尽时 result 为空、error_code 也没有，只剩
            // stop_reason——没有这层兜底就是一个空浮层（用户报障）。
            stop_reason_tip(stop_reason).to_string()
        }
    }
    .into();

    // 完成提示段（faint=text_dim；异常态 faint+下划线+详情浮层）
    let hint: gpui::AnyElement = if done {
        div()
            .flex_shrink_0()
            .text_color(rgb(t.text_faint))
            .child(tr("subagent.card.done"))
            .into_any_element()
    } else if failed {
        let (label, tip) = if dispatch_failed {
            (tr("subagent.card.dispatch_error"), err_detail)
        } else {
            (tr("subagent.card.run_error"), err_detail)
        };
        // 提示链接「正常样式」（2026-11-08 用户定夺）：accent+下划线+手指
        // （settings/about.rs 链接口径）——它是行里唯一要点的东西（错误
        // 详情浮层），不随派发失败行整体 disabled 减淡。
        div()
            .id(SharedString::from(format!(
                "sa-hint-{msg_ix}-{content_index}"
            )))
            .flex_shrink_0()
            .text_color(rgb(t.accent))
            .underline()
            .cursor_pointer()
            .hover(|s| s.opacity(0.75))
            .with_tip_detail(tip)
            .child(label)
            .into_any_element()
    } else {
        // 运行中不再占位（2026-11-07 用户定夺：删掉 `.....`），只留 spinner
        div().into_any_element()
    };

    // 派发失败行整行 disabled（2026-11-08 用户定夺；口径 = UI 组件规范
    // 「opacity 0.5 + 去 hover 响应」）：子代理根本没跑起来、无子会话可开——
    // 行不可点、hover 不高亮不出手指，错误详情由提示链接独自承担。提示
    // 链接不参与减淡（是要点的东西）。减淡只落在内容子件上，不能整行
    // opacity（会把 hint 一起压暗）。
    let dim = if dispatch_failed { 0.5 } else { 1.0 };
    let mut row = div()
        .id(SharedString::from(format!("sa-{msg_ix}-{content_index}")))
        .flex()
        .items_center()
        .gap(px(7.))
        .px(px(10.))
        .py(px(5.))
        .min_w_0()
        .rounded(px(crate::ui::tokens::radius::CTRL))
        .text_size(crate::appearance::sess_size(-2.));
    if !dispatch_failed {
        row = row.hover(|s| s.bg(gpui::rgba(theme::rgba_a(t.accent, 0.06))));
    }
    row = row
        .child(
            // 标记槽定宽：spinner(15px) 与状态点(7px) 同槽居中，状态切换
            // 不再让后面的文字列错位（2026-11-07 用户：最后一行对齐失败）
            div()
                .w(px(15.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(dim)
                .child(mark_el),
        )
        // subagent 统一 bot icon（044-0 验收③）：图标档位 ICON_MD = 16，
        // 颜色随主题 accent（2026-11-07 用户定夺：不许自造尺寸/颜色）
        .child(
            div()
                .opacity(dim)
                .child(crate::ui::icon("bot", 16., t.accent)),
        )
        .child(
            // 子代理名称栏（注 5）：150px 定宽，左对齐，超长截断；名字加粗
            div()
                .w(px(150.))
                .flex_shrink_0()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::sess_size(-3.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .opacity(dim)
                .child(SharedString::from(profile)),
        )
        .child(
            // 任务描述栏（注 5）：300px 定宽，左对齐，超长截断
            div()
                .w(px(300.))
                .flex_shrink_0()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(rgb(t.text_dim))
                .opacity(dim)
                .child(SharedString::from(task)),
        );
    // 完成提示紧跟任务描述栏左对齐（不贴右）；颜色走 text_faint，
    // 与任务描述的 text_dim 拉开一级（2026-11-07 用户：两行颜色不该一样）
    row = row.child(hint);
    // 整行点击 = 打开子会话（044-0 验收④，只读观察窗）。details 里没有
    // session_file 时（background 派发尚未落 completion）用 child_id 在主
    // 会话消息里反查，避免「点不动」。派发失败行不挂点击也不出手指
    // （2026-11-08 用户定夺）：没有子会话可开，disabled 视觉要彻底。
    // 直达 open_subagent_session_window：卡片本身就是「这是子会话」的
    // 意图凭证，不过 open_session 的防呆闸（2026-11-10 挤占主会话 tab）。
    let child_id = details
        .and_then(|d| d.get("child_id"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if (session_file.is_some() || child_id.is_some()) && !dispatch_failed {
        let weak_open = weak.clone();
        row = row
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = weak_open.update(cx, |c, cx| {
                    let sf = session_file.clone().or_else(|| {
                        let cid = child_id.as_deref()?;
                        c.session_file_for_child(cx, cid)
                    });
                    if let Some(sf) = sf {
                        c.open_subagent_session_window(sf, cx);
                    }
                });
            });
    }
    div().flex().flex_col().px(px(2.)).py(px(2.)).child(row)
}

#[cfg(test)]
mod args_fields_tests {
    use super::*;

    #[test]
    fn label_and_profile_come_from_args() {
        let (p, t) = subagent_args_fields(
            r#"{"profile":"本地探索者","label":"查日志","prompt":"很长的任务描述"}"#,
        );
        assert_eq!(p, "本地探索者");
        assert_eq!(t, "查日志");
    }

    #[test]
    fn prompt_is_the_task_fallback_and_is_truncated() {
        let long = "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十";
        let args = format!(r#"{{"prompt":"{long}"}}"#);
        let (p, t) = subagent_args_fields(&args);
        assert_eq!(p, tr("subagent.no_profile"), "未点名 profile = 继承");
        assert_eq!(t.chars().count(), 25);
        assert!(long.starts_with(&t));
    }

    #[test]
    fn resume_card_shows_resumed_and_the_message() {
        let args = r#"{"action":"resume","sessionFile":"/s/old.jsonl","message":"继续查日志里剩余的报错"}"#;
        let (p, t) = subagent_args_fields(args);
        assert_eq!(p, tr("subagent.resumed"));
        assert_eq!(t, "继续查日志里剩余的报错");
    }

    #[test]
    fn partial_args_fall_back_without_panicking() {
        // 半截 JSON / 未到达 = 流式生成中 →「委派中……」占位，不再是「继承」
        let (p, t) = subagent_args_fields(r#"{"profile":"expl"#);
        assert_eq!(p, tr("subagent.dispatching"));
        assert!(t.is_empty());
        assert_eq!(
            subagent_args_fields(""),
            (tr("subagent.dispatching").to_string(), String::new())
        );
    }

    #[test]
    fn repeated_renders_hit_the_cache() {
        let args = r#"{"profile":"reviewer","label":"审代码","prompt":"x"}"#;
        let first = subagent_args_fields(args);
        let second = subagent_args_fields(args);
        assert_eq!(first, second);
        // 同键不同文（碰撞防护）：结果必须按原文重新算
        let other = r#"{"profile":"reviewer","label":"审代码 ","prompt":"x"}"#;
        assert_eq!(subagent_args_fields(other).1, "审代码 ");
    }

    #[test]
    fn cache_holds_one_entry_per_args() {
        // 回归锁：同一条 args 入缓存只占一条。曾连写两行 push_back，条目数与
        // 字节预算都双倍记账（128 条上限实际只装 64 条）
        let args = r#"{"profile":"oner","label":"单条目","prompt":"y"}"#;
        let _ = subagent_args_fields(args);
        let key = (crate::editor::markdown::hash_str(args), args.len());
        ARGS_FIELDS_CACHE.with(|cell| {
            let cache = cell.borrow();
            assert_eq!(cache.iter().filter(|(k, _)| *k == key).count(), 1);
        });
    }
}
