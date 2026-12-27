//! 写文件工具与 diff 三视图（032）：write/edit 工具识别与路径提取、
//! turn_written_files 聚合、split_files_view / diff_cell / patch_text_view。
//! 自 cards.rs 拆出（090 重构）。

use super::*;

use gpui::{FontWeight, SharedString, TextAlign, div, prelude::*, px, relative, rgb, rgba};
use pi_link::protocol::Block;

use super::tool_card::{ARGS_CACHE_BUDGET_BYTES, READ_PATH_CACHE};
use crate::appearance::theme;
use crate::i18n::tr;

/// pi-web isWriteToolName（tool-names.ts）。
fn is_write_tool_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "write" || n.starts_with("write_") || n.ends_with(".write") || n.ends_with("_write")
}

fn is_file_writing_tool(name: &str) -> bool {
    is_write_tool_name(name)
        || crate::session::diff::is_edit_tool_name(name)
        || crate::session::diff::is_apply_patch_tool_name(name)
}

fn read_tool_path(args: &str) -> Option<String> {
    // 带线程局部 LRU（同 tool_preview 的理由）：turn_written_files 每帧
    // 扫整轮文件写入工具，write/edit 的 args 内嵌整个文件内容
    const CAP: usize = 256;
    let key = (crate::editor::markdown::hash_str(args), args.len());
    READ_PATH_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache.iter().rposition(|(k, _)| *k == key) {
            let entry = cache.remove(pos).expect("pos 来自刚才的迭代");
            if entry.1.0.as_str() == args {
                let out = entry.1.1.clone();
                cache.push_back(entry);
                return out;
            }
        }
        let v: serde_json::Value = serde_json::from_str(args).ok()?;
        let out = v
            .get("file_path")
            .or_else(|| v.get("path"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        cache.push_back((key, (args.to_string(), out.clone())));
        while cache.len() > CAP
            || cache.iter().map(|(k, _)| k.1).sum::<usize>() > ARGS_CACHE_BUDGET_BYTES
        {
            if cache.pop_front().is_none() {
                break;
            }
        }
        out
    })
}

/// 探针（automation snapshot）：两个 args 缓存合计（条数，源文字节）
pub(crate) fn tool_args_cache_probe() -> (usize, usize) {
    let preview = PREVIEW_CACHE.with(|cell| {
        let cache = cell.borrow();
        (cache.len(), cache.iter().map(|(k, _)| k.1).sum::<usize>())
    });
    let read_path = READ_PATH_CACHE.with(|cell| {
        let cache = cell.borrow();
        (cache.len(), cache.iter().map(|(k, _)| k.1).sum::<usize>())
    });
    (preview.0 + read_path.0, preview.1 + read_path.1)
}

/// pi-web readApplyPatchPaths parity：appliedFiles > preview > 输入解析，
/// 剔除 delete，failures 无 applied 时写零文件。
fn apply_patch_written_paths(args: &str, details: Option<&serde_json::Value>) -> Vec<String> {
    let delete_paths: Vec<String> = args
        .lines()
        .filter_map(|l| l.strip_prefix("*** Delete File: "))
        .map(|p| p.trim().to_string())
        .collect();
    let has_failures = details
        .and_then(|d| d.get("result"))
        .and_then(|r| r.get("failures"))
        .and_then(|f| f.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if let Some(applied) = details
        .and_then(|d| d.get("result"))
        .and_then(|r| r.get("appliedFiles"))
        .and_then(|a| a.as_array())
    {
        let applied: Vec<String> = applied
            .iter()
            .filter_map(|x| x.as_str())
            .filter(|p| !p.is_empty() && !delete_paths.contains(&p.to_string()))
            .map(str::to_string)
            .collect();
        return applied;
    }
    if has_failures {
        return Vec::new();
    }
    let mut paths = Vec::new();
    if let Some(d) = details {
        if let Some(files) = crate::session::diff::apply_patch_preview_to_files(d) {
            for f in files {
                if let Some(p) = f.new_path {
                    paths.push(p);
                }
            }
        }
    }
    if paths.is_empty() {
        if let Some(files) = crate::session::diff::parse_apply_patch_input(args) {
            for f in files {
                if let Some(p) = f.new_path {
                    paths.push(p);
                }
            }
        }
    }
    paths
}

/// pi-web extractTurnWrittenFiles parity：本轮实际写过的文件（工具调用
/// 为准，去重保序，相对路径按 cwd 解析）。cwd = 本会话项目目录，渲染层
/// 传 [`SessionRuntime.cwd`](crate::session::runtime::SessionRuntime::cwd)
/// ——**不能**用 `std::env::current_dir()`：GUI 进程 cwd 是启动目录（安装
/// 包快捷方式 = 安装目录），模型给的相对路径会被接到安装目录去，chips
/// 点开「读取失败 D:\softwares\...\文章/7 前沿论文\x.md」（2026-11-15 用户
/// 报障，beads pi-flash-8db3）。
pub(super) fn turn_written_files(turn: &[&Msg], cwd: Option<&std::path::Path>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let push =
        |raw: String, seen: &mut std::collections::HashSet<String>, out: &mut Vec<String>| {
            // 挂载式路径先转盘符（/d/x → D:\x）：这种形态在 Windows 上判
            // 非绝对，join 会保留盘符替换其余部分，产出 `D:\d\x`（2026-12-27
            // 报障：chips 点开「读取失败 D:\d\...」os error 3）
            let raw = crate::services::workspace::msys_to_win(&raw);
            let path = std::path::Path::new(&raw);
            let resolved = if path.is_absolute() {
                raw
            } else {
                match cwd {
                    Some(c) => c.join(&raw).to_string_lossy().to_string(),
                    None => return,
                }
            };
            // 分隔符标准化（Windows `/`→`\`）：模型/插件传参常带正斜杠，
            // join 后混写（`...\文章/7 前沿论文\x.md`）——chips 存储与
            // 去重统一吃归一形态（open_file_tab 入口同样归一，两处永不
            // 各说各话）
            let resolved = crate::services::workspace::normalize_seps(&resolved);
            if seen.insert(resolved.clone()) {
                out.push(resolved);
            }
        };
    for m in turn {
        for b in &m.blocks {
            let Block::ToolCall {
                name,
                args,
                is_error,
                result_arrived,
                details,
                ..
            } = b
            else {
                continue;
            };
            if *is_error || !*result_arrived {
                continue;
            }
            // bash：命令行字面推断（bash_written.rs），与 write/edit 同一 push
            // （去重 + cwd 解析 + 分隔符归一）；非 bash 落到下面的文件写入工具判定
            if is_bash_tool_name(name) {
                for p in bash_written_paths(name, args, cwd) {
                    push(p, &mut seen, &mut out);
                }
                continue;
            }
            if !is_file_writing_tool(name) {
                continue;
            }
            if crate::session::diff::is_apply_patch_tool_name(name) {
                for p in apply_patch_written_paths(args, details.as_ref()) {
                    push(p, &mut seen, &mut out);
                }
            } else if let Some(p) = read_tool_path(args) {
                push(p, &mut seen, &mut out);
            }
        }
    }
    out
}

/// pi-web SplitFilesView：双栏 split diff，maxHeight 560 滚动；多文件时
/// 显示文件头（pi-web sticky 头在 gpui 无对应，退化为普通行）。
pub(crate) fn split_files_view(
    files: &[crate::session::diff::DiffFile],
    t: &theme::Theme,
) -> gpui::AnyElement {
    use crate::session::diff::Row;
    let show_headers = files.len() > 1;
    let mut wrap = div()
        .id(SharedString::from(SharedString::from(format!(
            "sd-{}",
            files.len()
        ))))
        .max_h(px(560.))
        .overflow_y_scroll()
        .min_w_0()
        .font_family(crate::editor::markdown::MONO_FAMILY)
        .text_size(crate::appearance::sess_size(-2.))
        .line_height(relative(1.55));
    for (fix, file) in files.iter().enumerate() {
        let mut fcol = div().min_w_0();
        if fix > 0 {
            fcol = fcol.border_t_1().border_color(rgb(t.border));
        }
        if show_headers {
            let header = |title: Option<&String>, left: bool| {
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(5.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgb(t.text_dim))
                    .when(left, |d| d.border_r_1().border_color(rgb(t.border)))
                    .child(SharedString::from(
                        title
                            .map(|s| s.clone())
                            .unwrap_or_else(|| tr("messages.before").to_string()),
                    ))
                    .into_any_element()
            };
            // 右栏标题：newPath 缺省显示「之后」
            let right_title = match &file.new_path {
                Some(p) => Some(p.clone()),
                None => None,
            };
            fcol = fcol.child(
                div()
                    .flex()
                    .min_w_0()
                    .bg(rgb(t.bg_panel))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .child(header(file.old_path.as_ref(), true))
                    .child(header(right_title.as_ref(), false)),
            );
        }
        for row in &file.rows {
            match row {
                Row::Hunk(_) => {}
                Row::Line { left, right } => {
                    fcol = fcol
                        .child(diff_cell(left, true, t))
                        .child(diff_cell(right, false, t));
                }
            }
        }
        wrap = wrap.child(fcol);
    }
    wrap.into_any_element()
}

/// pi-web SplitDiffCellView：行号槽 42px + 标记列 18px + 文本。
fn diff_cell(
    cell: &crate::session::diff::Cell,
    left_side: bool,
    t: &theme::Theme,
) -> gpui::AnyElement {
    use crate::session::diff::CellKind;
    let bg = match cell.kind {
        CellKind::Added => gpui::rgba(theme::rgba_a(0x22c55e, 0.12)),
        CellKind::Removed => gpui::rgba(theme::rgba_a(0xf87171, 0.13)),
        CellKind::Empty => rgba(t.bg_subtle),
        CellKind::Context => gpui::rgba(0),
    };
    let marker = match cell.kind {
        CellKind::Added => "+",
        CellKind::Removed => "-",
        _ => " ",
    };
    let marker_color = match cell.kind {
        CellKind::Added => 0x22c55e,
        CellKind::Removed => 0xf87171,
        _ => t.text_dim,
    };
    let line_no = cell.line_no.map(|n| n.to_string()).unwrap_or_default();
    div()
        .flex()
        .min_w_0()
        .bg(bg)
        .when(left_side, |d| d.border_r_1().border_color(rgb(t.border)))
        .child(
            div()
                .w(px(42.))
                .px(px(6.))
                .flex_shrink_0()
                .text_align(TextAlign::Right)
                .text_color(rgb(t.text_dim))
                .bg(rgb(t.bg_panel))
                .border_r_1()
                .border_color(rgb(t.border))
                .child(SharedString::from(line_no)),
        )
        .child(
            div()
                .w(px(18.))
                .px(px(5.))
                .flex_shrink_0()
                .text_color(rgb(marker_color))
                .when(
                    matches!(cell.kind, CellKind::Added | CellKind::Removed),
                    |d| d.font_weight(FontWeight::BOLD),
                )
                .child(SharedString::from(marker)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pr(px(10.))
                .text_color(rgb(if matches!(cell.kind, CellKind::Empty) {
                    t.text_dim
                } else {
                    t.text
                }))
                .child(SharedString::from(if cell.text.is_empty() {
                    "\u{a0}".to_string()
                } else {
                    cell.text.clone()
                })),
        )
        .into_any_element()
}

/// pi-web PatchTextView：单栏回退（unified 解析失败时），maxHeight 520。
pub(crate) fn patch_text_view(text: &str, t: &theme::Theme) -> gpui::AnyElement {
    div()
        .id("ptext")
        .max_h(px(520.))
        .overflow_y_scroll()
        .min_w_0()
        .font_family(crate::editor::markdown::MONO_FAMILY)
        .text_size(crate::appearance::sess_size(-2.))
        .line_height(relative(1.55))
        .children(text.lines().enumerate().map(|(i, line)| {
            let kind = if line.starts_with("@@") {
                0
            } else if line.starts_with('+') && !line.starts_with("+++") {
                1
            } else if line.starts_with('-') && !line.starts_with("---") {
                2
            } else {
                3
            };
            let (bg, color, bar) = match kind {
                0 => (
                    gpui::rgba(theme::rgba_a(0x60a5fa, 0.12)),
                    t.accent,
                    t.accent,
                ),
                1 => (
                    gpui::rgba(theme::rgba_a(0x22c55e, 0.12)),
                    0x22c55e,
                    0x22c55e,
                ),
                2 => (
                    gpui::rgba(theme::rgba_a(0xf87171, 0.13)),
                    0xf87171,
                    0xf87171,
                ),
                _ => (gpui::rgba(0), t.text, 0),
            };
            div()
                .flex()
                .min_w_0()
                .bg(bg)
                .when(kind != 3, |d| d.border_l_3().border_color(rgb(bar)))
                .when(kind == 3, |d| d.border_l_3().border_color(gpui::rgba(0)))
                .child(
                    div()
                        .w(px(48.))
                        .px(px(8.))
                        .flex_shrink_0()
                        .text_align(TextAlign::Right)
                        .text_color(rgb(t.text_dim))
                        .bg(rgb(t.bg_panel))
                        .border_r_1()
                        .border_color(rgb(t.border))
                        .child(SharedString::from((i + 1).to_string())),
                )
                .child(div().px(px(10.)).min_w_0().text_color(rgb(color)).child(
                    SharedString::from(if line.is_empty() {
                        "\u{a0}".to_string()
                    } else {
                        line.to_string()
                    }),
                ))
        }))
        .into_any_element()
}

#[cfg(test)]
mod written_files_tests {
    use super::*;

    fn write_call(name: &str, path_arg: &str) -> Msg {
        Msg {
            stall_notice: None,
            role: Role::Assistant,
            blocks: vec![Block::ToolCall {
                content_index: 0,
                id: "t1".into(),
                name: name.into(),
                args: serde_json::json!({ "file_path": path_arg }).to_string(),
                result: "ok".into(),
                is_error: false,
                images: Vec::new(),
                duration_s: None,
                details: None,
                args_partial: false,
                result_arrived: true,
            }],
            usage: None,
            entry_id: None,
            ts: None,
            end_ts: None,
            stop_reason: None,
            error_message: None,
            custom_type: None,
            custom_display: true,
            details: None,
            model: None,
            bash: None,
        }
    }

    /// pi-flash-8db3：相对路径必须接到**会话项目 cwd**（渲染层传入），
    /// 且 join 后分隔符归一（正斜杠入参不产生 `a\b/c` 混写）。
    #[test]
    fn relative_join_uses_session_cwd_and_normalizes() {
        let (cwd, expected) = if cfg!(windows) {
            (
                std::path::PathBuf::from(r"D:\proj"),
                r"D:\proj\文章\7 前沿论文\x.md".to_string(),
            )
        } else {
            (
                std::path::PathBuf::from("/home/u/proj"),
                "/home/u/proj/文章/7 前沿论文/x.md".to_string(),
            )
        };
        let m = write_call("write", "文章/7 前沿论文/x.md");
        assert_eq!(turn_written_files(&[&m], Some(&cwd)), vec![expected]);
    }

    /// 2026-12-27 报障：git-bash/WSL 挂载式路径（/d/x）不能当相对路径
    /// join —— Windows 上会产出 `D:\d\x`，chips 点开「读取失败」。
    #[test]
    fn unix_mount_paths_converted_not_joined() {
        if !cfg!(windows) {
            return;
        }
        let cwd = std::path::PathBuf::from(r"D:\ai_workspace\pi-flash");
        // MSYS/git-bash 形态：绝对直传，转盘符不 join
        let m1 = write_call("write", "/d/ai_workspace/pi-flash/tmp/home_wait.png");
        assert_eq!(
            turn_written_files(&[&m1], Some(&cwd)),
            vec![r"D:\ai_workspace\pi-flash\tmp\home_wait.png"]
        );
        // WSL 形态同理
        let m2 = write_call("write", "/mnt/d/proj/a.md");
        assert_eq!(
            turn_written_files(&[&m2], Some(&cwd)),
            vec![r"D:\proj\a.md"]
        );
        // 非挂载形态维持原语义（有根无盘符按相对 join）
        let m3 = write_call("write", "/tmp/x.png");
        assert_eq!(
            turn_written_files(&[&m3], Some(&cwd)),
            vec![r"D:\tmp\x.png"]
        );
    }

    /// 绝对路径正斜杠形态（模型常发 `D:/x/y.md`）同样归一。
    #[test]
    fn absolute_forward_slash_form_normalized() {
        let (raw, expected) = if cfg!(windows) {
            ("D:/proj/a b.md", r"D:\proj\a b.md".to_string())
        } else {
            ("/home/u/proj/a b.md", "/home/u/proj/a b.md".to_string())
        };
        let cwd = std::path::PathBuf::from(if cfg!(windows) {
            r"D:\proj"
        } else {
            "/home/u/proj"
        });
        let m = write_call("edit", raw);
        assert_eq!(turn_written_files(&[&m], Some(&cwd)), vec![expected]);
    }

    /// 无项目态（cwd 缺席）：相对路径无从解析 → 不产出假绝对路径。
    #[test]
    fn no_cwd_skips_relative_paths() {
        let m = write_call("write", "a/b.md");
        assert!(turn_written_files(&[&m], None).is_empty());
    }

    /// 去重按归一形态：同文件的反斜杠/正斜杠两种写法只留一条
    /// （POSIX 上 `\` 是合法文件名，两写法本就是不同文件，不适用）。
    #[test]
    fn dedup_treats_separator_variants_as_one_file() {
        if !cfg!(windows) {
            return;
        }
        let cwd = std::path::PathBuf::from(r"D:\proj");
        let m1 = write_call("write", r"D:\proj\a.md");
        let m2 = write_call("write", "D:/proj/a.md");
        assert_eq!(
            turn_written_files(&[&m1, &m2], Some(&cwd)),
            vec![r"D:\proj\a.md".to_string()]
        );
    }
}
