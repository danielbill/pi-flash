//! vendor gpui-component TextView 划选二期的回归（pi-flash-qr4z，2026-12-05）。
//! vendor 测试目标因 workspace 排除跑不了，按惯例放 app 侧（同
//! vendor_highlight_diff.rs）。这里测的是 **真实代码**：选区判定是 vendor
//! 里公开的纯函数（`text::selection`）；窗口用例在 gpui 测试窗口里对真实
//! TextView 模拟鼠标按下/拖动/松开，走真实排版与事件派发。
//!
//! 修复的用户报障：「agent 输出有时无法精准划选」。根因是上游把划选建模成
//! 归一化矩形逐字符命中，`single_line = (bottom - top) <= line_height` 让
//! 跨两行、且按下与松开纵向位置相近的拖动退化成矩形列选区——首行右段与
//! 末行左段丢失。现改为方向性线性判定（锚点行取右侧、末行取左侧、中间整行）。

use std::time::Duration;

use gpui::{
    Context, Entity, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div,
    point, px,
};
use gpui_component::text::{
    LineRule, TextChange, TextView, TextViewStyle, char_selected, classify_text_change, cooldown,
    line_rule, order_points, parse_probe, take_last_selected_text,
};

const WIDTH: f32 = 240.;
const LINE_HEIGHT: f32 = 20.;

/// 一屏文本：markdown 或纯文本（思考块 / 工具卡正文走纯文本模式）。
struct Probe {
    text: gpui::SharedString,
    plain: bool,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.text.clone();
        let view = if self.plain {
            TextView::plain("probe", text, window, cx)
                .selectable()
                .into_any_element()
        } else {
            TextView::markdown("probe", text, window, cx)
                .selectable()
                .into_any_element()
        };
        div()
            .w(px(WIDTH))
            .text_size(px(14.))
            .line_height(px(LINE_HEIGHT))
            .child(view)
    }
}

/// 把窗口根视图画一帧。测试平台的窗口不会在 notify 后自动重绘，每次状态
/// 变化后都要显式重画：按下后重画才注册 move/up 监听，松开后重画才结算各
/// 文本块的选区。TextView 的 paint 依赖「处在某个视图里」（`current_view`），
/// 所以探针必须真的当窗口根视图，不能用 `VisualTestContext::draw` 裸画元素。
fn paint(window: &mut VisualTestContext) {
    window.update(|window, cx| window.draw(cx).clear());
    window.run_until_parked();
}

/// 当前划选文本（Ctrl+C / 右键「复制」读的就是它）。先重画一帧：后台重解析
/// 换了内容树，各文本块的选区要到下一次绘制才按保留的坐标重新结算。
fn take(window: &mut VisualTestContext) -> Option<String> {
    paint(window);
    window.update(|_, cx| take_last_selected_text(cx))
}

fn set_text(window: &mut VisualTestContext, view: &Entity<Probe>, text: &str) {
    window.update(|_, cx| {
        view.update(cx, |probe, _| probe.text = text.to_string().into());
    });
    paint(window);
}

/// 模拟一次左键拖选，返回宿主能取到的划选文本。
fn drag(window: &mut VisualTestContext, from: (f32, f32), to: (f32, f32)) -> Option<String> {
    let from = point(px(from.0), px(from.1));
    let to = point(px(to.0), px(to.1));
    paint(window);
    window.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: from,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    paint(window);
    window.simulate_event(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    window.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: to,
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    take(window)
}

/// 整行划选：从行首拖到行尾，y 取该行中线。
fn drag_line(window: &mut VisualTestContext, line: usize) -> Option<String> {
    let y = line as f32 * LINE_HEIGHT + LINE_HEIGHT / 2.;
    drag(window, (1., y), (WIDTH - 1., y))
}

/// 开一个以探针为根视图的窗口。
fn open<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
    plain: bool,
) -> (Entity<Probe>, &'a mut VisualTestContext) {
    cx.update(|cx| gpui_component::init(cx));
    let text = text.to_string();
    cx.add_window_view(move |_, _| Probe {
        text: text.into(),
        plain,
    })
}

/// 测试时钟前进 ms 毫秒。`advance_clock` 自己会把到期的任务跑完（含后台
/// 解析结果的回灌），所以不能在持有 App 借用的 `update` 闭包里调。
fn advance(window: &mut VisualTestContext, ms: u64) {
    window
        .background_executor
        .advance_clock(Duration::from_millis(ms));
}

// ---- 纯函数：方向性线性判定 ----

#[test]
fn line_rule_first_middle_last_lines() {
    let (from, to) = (point(px(120.), px(10.)), point(px(40.), px(70.)));
    let lh = px(20.);
    // 锚点行：从锚点 x 起；中间行整行；末行到终点 x 止
    assert_eq!(line_rule(px(0.), lh, from, to), LineRule::From(px(120.)));
    assert_eq!(line_rule(px(20.), lh, from, to), LineRule::Whole);
    assert_eq!(line_rule(px(40.), lh, from, to), LineRule::Whole);
    assert_eq!(line_rule(px(60.), lh, from, to), LineRule::To(px(40.)));
    // 范围之外的行
    assert_eq!(line_rule(px(-20.), lh, from, to), LineRule::Outside);
    assert_eq!(line_rule(px(80.), lh, from, to), LineRule::Outside);
}

/// 回归本体：跨两行且纵向跨度 ≤ 一个行高，两行仍必须分别按「首行 / 末行」
/// 判定，而不是被当成单行按 x 区间过滤。
#[test]
fn two_lines_within_one_line_height_stay_directional() {
    let lh = px(20.);
    // 按下、松开都在各自行的中线：跨度恰好 = 行高（上游 single_line 的 `<=`）
    let from = point(px(120.), px(10.));
    let to = point(px(120.), px(30.));
    let first = line_rule(px(0.), lh, from, to);
    let last = line_rule(px(20.), lh, from, to);
    assert_eq!(first, LineRule::From(px(120.)));
    assert_eq!(last, LineRule::To(px(120.)));

    let w = px(10.);
    // 首行：锚点左侧的字符不选，右侧的选
    assert!(!char_selected(first, point(px(60.), px(0.)), w, false));
    assert!(char_selected(first, point(px(150.), px(0.)), w, false));
    // 末行：终点左侧的选，右侧的不选
    assert!(char_selected(last, point(px(60.), px(20.)), w, false));
    assert!(!char_selected(last, point(px(150.), px(20.)), w, false));
}

#[test]
fn same_line_is_between_the_two_x() {
    let from = point(px(100.), px(10.));
    let to = point(px(40.), px(12.));
    assert_eq!(
        line_rule(px(0.), px(20.), from, to),
        LineRule::Between(px(40.), px(100.))
    );
    // 向左拖（终点在锚点左侧）与向右拖等价
    assert_eq!(
        line_rule(px(0.), px(20.), to, from),
        LineRule::Between(px(40.), px(100.))
    );
}

/// 锚点落在两段之间的空隙（段间距）里：上面一行不选，从下面一行起选。
#[test]
fn anchor_in_a_paragraph_gap_starts_on_the_line_below() {
    let lh = px(20.);
    let from = point(px(50.), px(24.)); // 第 0 行占 0..20，空隙 20..28
    let to = point(px(60.), px(80.));
    assert_eq!(line_rule(px(0.), lh, from, to), LineRule::Outside);
    assert_eq!(line_rule(px(28.), lh, from, to), LineRule::Whole);
}

/// 锚点在本文本块上方 / 终点在其下方（跨块的拖选）：本块的行全部落入范围。
#[test]
fn endpoints_outside_the_block_select_to_its_edge() {
    let lh = px(20.);
    let above = point(px(120.), px(-100.));
    let below = point(px(120.), px(500.));
    assert_eq!(
        line_rule(px(0.), lh, above, point(px(40.), px(50.))),
        LineRule::Whole
    );
    assert_eq!(line_rule(px(60.), lh, above, below), LineRule::Whole);
    // 锚点在本块首行、终点在块下方：首行照常从锚点 x 起选
    assert_eq!(
        line_rule(px(0.), lh, point(px(40.), px(10.)), below),
        LineRule::From(px(40.))
    );
    // 整个块在终点之下：不选
    assert_eq!(line_rule(px(600.), lh, above, below), LineRule::Outside);
}

/// 换行符：首行的行尾换行入选（复制出来才断行），末行的不入；光标永远落
/// 不到换行之后，所以锚点在行尾文字右侧时换行照样入选。
#[test]
fn newline_joins_on_the_first_line_only() {
    let end = point(px(60.), px(0.));
    assert!(char_selected(LineRule::From(px(20.)), end, px(0.), true));
    assert!(char_selected(LineRule::From(px(500.)), end, px(0.), true));
    assert!(!char_selected(LineRule::To(px(30.)), end, px(0.), true));
    assert!(char_selected(LineRule::To(px(500.)), end, px(0.), true));
    // 同一行内：终点在行尾文字左 → 不选；两端都在文字右侧 → 选的是段落分隔
    assert!(!char_selected(
        LineRule::Between(px(10.), px(30.)),
        end,
        px(0.),
        true
    ));
    assert!(char_selected(
        LineRule::Between(px(100.), px(500.)),
        end,
        px(0.),
        true
    ));
}

#[test]
fn characters_are_in_when_their_center_is_inside_the_interval() {
    // 字符盒 [100, 110)，中心 105
    let pos = point(px(100.), px(0.));
    assert!(char_selected(LineRule::From(px(105.)), pos, px(10.), false));
    assert!(!char_selected(
        LineRule::From(px(105.01)),
        pos,
        px(10.),
        false
    ));
    assert!(char_selected(LineRule::To(px(105.)), pos, px(10.), false));
    assert!(!char_selected(
        LineRule::To(px(104.99)),
        pos,
        px(10.),
        false
    ));
}

#[test]
fn text_change_classification() {
    use TextChange::{Append, Replace, Unchanged};
    assert_eq!(classify_text_change("abc", "abc"), Unchanged);
    assert_eq!(classify_text_change("abc", "abcdef"), Append);
    // 同前缀但不是追加（会话切换 / 分支跳转到同位）
    assert_eq!(classify_text_change("abc", "abd"), Replace);
    assert_eq!(classify_text_change("abcdef", "abc"), Replace);
    assert_eq!(classify_text_change("", "abc"), Append);
}

/// 冷却时长随解析代价伸展：贵的解析把后台占用封顶在约 1/4 单核。
#[test]
fn cooldown_stretches_with_parse_cost() {
    let base = Duration::from_millis(150);
    assert_eq!(cooldown(base, Duration::from_millis(10)), base);
    assert_eq!(cooldown(base, Duration::from_millis(37)), base);
    assert_eq!(
        cooldown(base, Duration::from_millis(120)),
        Duration::from_millis(480)
    );
}

#[test]
fn points_are_ordered_top_to_bottom() {
    let (a, b) = (point(px(90.), px(30.)), point(px(10.), px(10.)));
    assert_eq!(order_points(a, b), (b, a));
    assert_eq!(order_points(b, a), (b, a));
    let (c, d) = (point(px(90.), px(10.)), point(px(10.), px(10.)));
    assert_eq!(order_points(c, d), (d, c));
    assert_eq!(order_points(a, a), (a, a));
}

// ---- 真实窗口：鼠标拖选 ----

/// 回归锁：跨两行拖选的结果只取决于两端的 x，与按下/松开的纵向位置无关。
/// 修复前，「同高度拖动」的纵向跨度恰为一个行高，被上游判成单行，两行各
/// 只留下 x 区间内的字符（矩形列选区）；「错高拖动」才是正常的线性选区。
#[gpui::test]
fn two_line_drag_is_linear_whatever_the_vertical_extent(cx: &mut TestAppContext) {
    let text = "0000 1111 2222 3333 4444 5555 6666 7777 8888 9999";
    let (_view, window) = open(cx, text, false);

    // 同高度：两行中线之间竖直拖动
    let same_height = drag(window, (120., 10.), (120., 30.)).unwrap_or_default();
    // 错高：行 1 顶端 → 行 2 底端，纵向跨度大于一个行高
    let staggered = drag(window, (120., 1.), (120., 39.)).unwrap_or_default();
    assert_eq!(
        same_height, staggered,
        "纵向跨度不该改变选中的内容（同高度={same_height:?}，错高={staggered:?}）"
    );

    // 行 1 从中线到行尾 + 行 2 从行首到中线：标签连续递增，且是两行的大半
    let labels: Vec<u32> = same_height
        .split_whitespace()
        .map(|w| w.parse().unwrap())
        .collect();
    assert!(
        labels.len() >= 4,
        "应选中两行的大半，实际只有 {labels:?}（{same_height:?}）"
    );
    // 标签 = 序号 × 1111（等宽，便于按位置推算）
    assert!(
        labels.windows(2).all(|w| w[1] == w[0] + 1111),
        "选中的必须是阅读顺序上连续的一段：{labels:?}"
    );
    assert!(
        labels[0] / 1111 >= 2,
        "行 1 中线左侧的词不该入选：{labels:?}"
    );
    assert!(
        !same_height.contains('\n'),
        "软换行处复制出来应是空格：{same_height:?}"
    );
}

/// 纯文本模式（思考块、工具卡参数/结果体）同样可划选，多字节字符按字符
/// 边界切割不 panic。
#[gpui::test]
fn plain_text_is_selectable_and_cuts_cjk_on_char_boundary(cx: &mut TestAppContext) {
    let text = "你好世界你好世界";
    let (_view, window) = open(cx, text, true);
    let selected = drag(window, (1., 10.), (45., 10.)).unwrap_or_default();
    assert!(
        text.starts_with(&selected),
        "选中的必须是原文前缀：{selected:?}"
    );
    let n = selected.chars().count();
    // 字宽随测试字体而变（全宽 14px 时 3 个，回退字体 5 个），只钉「按字符
    // 边界切、是原文前缀、没选到行尾」
    assert!(
        (2..=5).contains(&n),
        "x∈[1,45] 应覆盖 3~5 个中文字符，实际 {n} 个：{selected:?}"
    );

    // 跨硬换行：整行 + 换行 + 下一整行
    let (_view, window) = open(cx, "第一行\n第二行", true);
    let selected = drag(window, (1., 10.), (WIDTH - 1., 30.)).unwrap_or_default();
    assert_eq!(selected, "第一行\n第二行");
}

// ---- 真实窗口：流式更新管线 ----

/// 流式追加：后台重解析落地后新文本可选；已有选区在追加增长下保留；
/// 同位换内容当帧同步重解析，旧选区作废。
#[gpui::test]
fn selection_survives_streamed_append_and_clears_on_replace(cx: &mut TestAppContext) {
    let first = "AAAA AAAA";
    let (view, window) = open(cx, first, false);
    assert_eq!(drag_line(window, 0).unwrap_or_default(), first);

    // 追加一个新段落（流式增长：新内容只出现在下方）
    set_text(window, &view, &format!("{first}\n\nBBBB BBBB"));
    // 后台解析还没落地：新段落尚不可选
    assert_eq!(drag_line(window, 1), None, "追加内容不该在重解析前出现");
    window.run_until_parked();
    // 第二段在首段（20）+ 段间距（8）= 28 起
    let second = drag(window, (1., 38.), (WIDTH - 1., 38.)).unwrap_or_default();
    assert_eq!(
        second, "BBBB BBBB",
        "追加的段落在一次后台重解析后必须可见可选"
    );

    // 流式增长前做的选区不能丢
    assert_eq!(drag_line(window, 0).unwrap_or_default(), first);
    set_text(window, &view, &format!("{first}\n\nBBBB BBBB\n\nCCCC CCCC"));
    window.run_until_parked();
    assert_eq!(
        take(window).as_deref(),
        Some(first),
        "追加增长只会在下方加行，已有选区必须保留"
    );

    // 同位换内容：当帧就是新文本，选区作废
    set_text(window, &view, "REPLACED TEXT");
    assert_eq!(take(window), None, "换内容后旧选区必须作废");
    assert_eq!(drag_line(window, 0).unwrap_or_default(), "REPLACED TEXT");
}

/// 节流时序：首个变更立即重解析，冷却期内的变更等冷却定时器到期才解析。
#[gpui::test]
fn streamed_reparse_is_throttled(cx: &mut TestAppContext) {
    let (view, window) = open(cx, "AAA", true);
    assert_eq!(drag_line(window, 0).unwrap_or_default(), "AAA");

    // 首个追加：立即解析
    set_text(window, &view, "AAA\nBBB");
    window.run_until_parked();
    assert_eq!(drag_line(window, 1).unwrap_or_default(), "BBB");

    // 冷却期内的追加：先不解析
    set_text(window, &view, "AAA\nBBB\nCCC");
    window.run_until_parked();
    assert_eq!(drag_line(window, 2), None, "冷却期内不该重解析");

    // 冷却到期：补上最新文本
    advance(window, 150);
    assert_eq!(drag_line(window, 2).unwrap_or_default(), "CCC");
}

/// 冷却期里「先追加、后换内容」：UI 线程已同步解析新内容，排队的追加更新
/// 不得再触发一次多余的解析，陈旧结果也不得回写。
#[gpui::test]
fn synced_replace_wins_over_a_queued_append(cx: &mut TestAppContext) {
    let (view, window) = open(cx, "AAA", true);
    // 制造冷却期
    set_text(window, &view, "AAA\nBBB");
    window.run_until_parked();

    // 追加（入队，后台任务尚未运行）……
    set_text(window, &view, "AAA\nBBB\nQQQ");
    // ……随即换内容（UI 线程同步解析）
    set_text(window, &view, "WWW");
    assert_eq!(drag_line(window, 0).unwrap_or_default(), "WWW");

    // 后台任务此刻才吸收两条更新：先 Text 后 Synced，最终不该有解析在飞
    window.run_until_parked();
    advance(window, 150);
    window.run_until_parked();
    advance(window, 150);
    window.run_until_parked();
    assert_eq!(
        drag_line(window, 0).unwrap_or_default(),
        "WWW",
        "陈旧的追加结果不得覆盖已同步解析的内容"
    );
}

// ---- 参考数字：一次解析的代价 ----

/// 只打印、不断言绝对值（机器相关）。流式追加由后台任务按
/// `STREAM_PARSE_INTERVAL`（150ms）节流重解析，这里的单次耗时就是它在冷却
/// 窗口内最多占用一次的 CPU。查看本机数字：
/// `cargo test -p app --test vendor_text_selection parse_cost -- --nocapture`
#[test]
fn parse_cost_reference_numbers() {
    use gpui_component::highlighter::HighlightTheme;
    let style = TextViewStyle::default();
    let theme = HighlightTheme::default_light();
    let para = "这是一段用于测量的中文段落，mixed with English words and `inline code`，以及 **加粗** 文本。数字 12345 与符号 ~ 都有。\n\n";
    let mut code = String::from("```rust\n");
    for i in 0..60 {
        code.push_str(&format!(
            "    let value_{i} = compute_{i}(a, b, c)?; // 注释\n"
        ));
    }
    code.push_str("```\n");

    for kb in [2usize, 8, 32] {
        let mut text = String::new();
        while text.len() < kb * 1024 {
            text.push_str(para);
        }
        let plain = parse_probe(&text, &style, &theme);
        text.push_str(&code);
        let with_code = parse_probe(&text, &style, &theme);
        eprintln!(
            "[probe] ~{kb}KB 正文: {:?}；+60 行 rust 码块: {:?}（{} 字节）",
            plain.elapsed, with_code.elapsed, with_code.bytes
        );
    }
}
