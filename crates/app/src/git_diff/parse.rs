//! unified diff → 单列模型（039 未提交变更页）。
//!
//! 与 032 `session/diff::parse_unified_patch`（split 双栏并排对齐、丢弃
//! @@ 带）刻意不同：Zed diff 页是**单列顺序流**——删行、增行各占一行、
//! @@ 带保留作导航锚。`git diff --no-color --no-ext-diff HEAD -- .` 的
//! 输出直接进 [`parse_unified`]；untracked 文件没有 patch 表达，由调用方
//! 用 [`synth_untracked`] 合成「全 + 行」。

use super::{UDiffFile, ULine, URow};
use crate::session::diff::CellKind;
use std::path::Path;

/// Parse a unified diff body into per-file single-column rows.
/// Binary entries（`Binary files a/x and b/y differ`）记 `binary` 并留空
/// 行（渲染层显示占位说明）；空 patch 返回空表。
pub(crate) fn parse_unified(text: &str) -> Vec<UDiffFile> {
    let mut files: Vec<UDiffFile> = Vec::new();
    let mut pending_old: Option<String> = None;
    // index of current file (Option avoids borrow tangles)
    let mut current: Option<usize> = None;
    let mut old_no: u64 = 0;
    let mut new_no: u64 = 0;
    // @@ 计数：任一为正即 hunk 体内部，此时 "--- "/"+++ " 是内容行
    let mut hunk_old_left = 0u64;
    let mut hunk_new_left = 0u64;
    // diff --git 已预建档壳（二进制条目无 ---/+++ 头）：+++ 只补 path
    let mut pending_shell = false;

    macro_rules! cur {
        () => {
            if current.is_none() {
                current = Some(files.len());
                files.push(UDiffFile {
                    path: String::new(),
                    old_path: None,
                    rows: Vec::new(),
                    add: 0,
                    del: 0,
                    binary: false,
                    staged: false,
                    deleted: false,
                });
            }
        };
    }

    for line in text.lines() {
        let inside_hunk = hunk_old_left > 0 || hunk_new_left > 0;

        if !inside_hunk {
            // `diff --git a/X b/Y`：预建档壳。二进制条目没有 ---/+++ 头，
            // 全靠这行建 path；普通条目后续被 ---/+++ 覆盖（old_path
            // 语义不变：仅删除文件为 Some）
            if let Some(rest) = line.strip_prefix("diff --git ") {
                if let Some(sp) = rest.rfind(" b/") {
                    pending_old = Some(clean_path(&rest[..sp]));
                    pending_shell = true;
                    current = Some(files.len());
                    files.push(UDiffFile {
                        path: clean_path(&rest[sp + 1..]),
                        old_path: None,
                        rows: Vec::new(),
                        add: 0,
                        del: 0,
                        binary: false,
                        staged: false,
                        deleted: false,
                    });
                }
                continue;
            }
            if let Some(p) = line.strip_prefix("--- ") {
                pending_old = Some(clean_path(p));
                continue;
            }
            if let Some(p) = line.strip_prefix("+++ ") {
                // 新文件：+++ 为 /dev/null 不可能（git 恒写 b/…）；删除文件
                // 的路径取 --- 侧
                let is_null = p == "/dev/null";
                let path = if is_null {
                    pending_old.clone().unwrap_or_default()
                } else {
                    clean_path(p)
                };
                // old_path 语义：仅删除文件（+++ /dev/null）为 Some
                let old_path = if is_null {
                    pending_old.take()
                } else {
                    let _ = pending_old.take();
                    None
                };
                if pending_shell {
                    // diff --git 已预建档壳：只补 path/old_path，不重 push
                    pending_shell = false;
                    if let Some(ix) = current {
                        files[ix].path = path;
                        files[ix].old_path = old_path;
                    }
                } else {
                    current = Some(files.len());
                    files.push(UDiffFile {
                        path,
                        old_path,
                        rows: Vec::new(),
                        add: 0,
                        del: 0,
                        binary: false,
                        staged: false,
                        deleted: false,
                    });
                }
                continue;
            }
            if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
                cur!();
                files[current.unwrap()].binary = true;
                continue;
            }
        }

        if let Some(h) = hunk_header(line) {
            cur!();
            old_no = h.0;
            new_no = h.2;
            hunk_old_left = h.1.unwrap_or(1);
            hunk_new_left = h.3.unwrap_or(1);
            files[current.unwrap()]
                .rows
                .push(URow::Hunk(line.to_string()));
            continue;
        }

        let Some(ix) = current else { continue };

        if line.starts_with("\\ ") {
            // "\ No newline at end of file"：标记行，不占行号（032 同口径）
            continue;
        }

        let mut chars = line.chars();
        let prefix = chars.next();
        let content: &str = chars.as_str();

        match prefix {
            Some(' ') => {
                files[ix].rows.push(URow::Line(ULine {
                    old_no: Some(old_no),
                    new_no: Some(new_no),
                    kind: CellKind::Context,
                    text: content.to_string(),
                }));
                old_no += 1;
                new_no += 1;
                hunk_old_left = hunk_old_left.saturating_sub(1);
                hunk_new_left = hunk_new_left.saturating_sub(1);
            }
            Some('-') => {
                files[ix].del += 1;
                files[ix].rows.push(URow::Line(ULine {
                    old_no: Some(old_no),
                    new_no: None,
                    kind: CellKind::Removed,
                    text: content.to_string(),
                }));
                old_no += 1;
                hunk_old_left = hunk_old_left.saturating_sub(1);
            }
            Some('+') => {
                files[ix].add += 1;
                files[ix].rows.push(URow::Line(ULine {
                    old_no: None,
                    new_no: Some(new_no),
                    kind: CellKind::Added,
                    text: content.to_string(),
                }));
                new_no += 1;
                hunk_new_left = hunk_new_left.saturating_sub(1);
            }
            _ => {}
        }
    }

    files.retain(|f| f.binary || !f.rows.is_empty());
    files
}

/// untracked 文件没有 patch 表达：整文件合成「全 + 行」（Zed 对 untracked
/// 同语义）。读取失败（权限/编码）→ 空行表，只留文件头。返回 (文件, 行数)。
pub(crate) fn synth_untracked(
    rel: &str,
    _root: &std::path::Path,
    content: Option<&str>,
) -> UDiffFile {
    let mut f = UDiffFile {
        path: rel.to_string(),
        old_path: None,
        rows: Vec::new(),
        add: 0,
        del: 0,
        binary: false,
        staged: false,
        deleted: false,
    };
    let Some(content) = content else {
        return f;
    };
    // 二进制嗅探：前 8KB 含 NUL 视为二进制（git 同策略的简化版）
    let head = &content.as_bytes()[..content.len().min(8192)];
    if head.contains(&0) {
        f.binary = true;
        return f;
    }
    for (i, line) in content.lines().enumerate() {
        f.add += 1;
        f.rows.push(URow::Line(ULine {
            old_no: None,
            new_no: Some(i as u64 + 1),
            kind: CellKind::Added,
            text: line.to_string(),
        }));
    }
    f
}

/// patch 路径重定基：`git diff` 输出恒为**仓库根相对**（从子目录跑也
/// 一样），而本页所有 path 的语义是**树根相对**（stage/unstage 直接当
/// `git -C 树根` 的 cwd 相对路径传）。树根是仓库子目录时（例：仓库
/// `mynotes`、树根 `mynotes/20观宏知微`）不重定基就会多一层前缀，勾选
/// 即 `fatal: pathspec ... did not match any files`（2026-12 实测）。
/// `cwd_prefix` = 树根相对仓库根的前缀（[`git::git_cwd_prefix`]，None =
/// 树根即仓库根，无需动）。前缀外的条目丢弃——`git diff -- .` 本不该产生。
pub(crate) fn rebase_to_cwd(files: &mut Vec<UDiffFile>, cwd_prefix: Option<&Path>) {
    let Some(prefix) = cwd_prefix else {
        return;
    };
    let prefix = format!(
        "{}/",
        prefix
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
    );
    files.retain_mut(|f| match f.path.strip_prefix(&prefix) {
        Some(rest) => {
            f.path = rest.to_string();
            if let Some(op) = &mut f.old_path {
                if let Some(rest) = op.strip_prefix(&prefix) {
                    *op = rest.to_string();
                }
            }
            true
        }
        None => false,
    });
}

/// `--- a/foo.rs` / `+++ b/foo.rs` → `foo.rs`；`/dev/null` 原样保留；
/// git 对特殊字符路径会整段加引号（C-quote），一期剥引号 + 反转义
/// `\"`/`\\` 两种常见形态。
fn clean_path(p: &str) -> String {
    // 同 032：tab 后可能跟元信息（时间戳），取第一段
    let p = p.split('\t').next().unwrap_or("").trim().to_string();
    let p = match p.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        Some(q) => q.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => p,
    };
    if p == "/dev/null" {
        return p;
    }
    p.strip_prefix("b/")
        .or_else(|| p.strip_prefix("a/"))
        .unwrap_or(&p)
        .to_string()
}

/// `@@ -a[,b] +c[,d] @@` → (a, b, c, d)（032 `hunk_header` 同构副本——
/// 那边私有，不跨模块扩散可见性）
fn hunk_header(line: &str) -> Option<(u64, Option<u64>, u64, Option<u64>)> {
    let rest = line.strip_prefix("@@ -")?;
    let sp = rest.find(" +")?;
    let (old_part, new_part) = rest.split_at(sp);
    let new_part = &new_part[2..];
    let new_part = new_part.split(" @@").next()?;
    let mut old_it = old_part.split(',');
    let mut new_it = new_part.split(',');
    let a = old_it.next()?.parse().ok()?;
    let b = old_it.next().and_then(|x| x.parse().ok());
    let c = new_it.next()?.parse().ok()?;
    let d = new_it.next().and_then(|x| x.parse().ok());
    Some((a, b, c, d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::diff::CellKind;

    const SAMPLE: &str = "\
diff --git a/README.md b/README.md
index 1234567..89abcde 100644
--- a/README.md
+++ b/README.md
@@ -2,3 +2,4 @@ ctx header
 line3
-old line
+new line
+new line2
 line4
@@ -10,1 +11,1 @@
-x
+y
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index abc..def 100644
--- a/gone.txt
+++ /dev/null
@@ -1,1 +0,0 @@
-bye
diff --git a/logo.png b/logo.png
index abc..def 100644
Binary files a/logo.png and b/logo.png differ
";

    #[test]
    fn parses_single_column_flow() {
        let files = parse_unified(SAMPLE);
        assert_eq!(files.len(), 3);

        let r = &files[0];
        assert_eq!(r.path, "README.md");
        assert_eq!(r.add, 3);
        assert_eq!(r.del, 2);
        // 首行是 @@ 带
        assert!(matches!(&r.rows[0], URow::Hunk(t) if t.starts_with("@@ -2,3 +2,4 @@")));
        // 顺序流：context → removed → added ×2 → context，行号各自推进
        let seq: Vec<(Option<u64>, Option<u64>, CellKind)> = r.rows[1..]
            .iter()
            .map(|row| match row {
                URow::Line(l) => (l.old_no, l.new_no, l.kind),
                URow::Hunk(_) => (None, None, CellKind::Empty),
            })
            .collect();
        assert_eq!(
            seq,
            vec![
                (Some(2), Some(2), CellKind::Context),
                (Some(3), None, CellKind::Removed),
                (None, Some(3), CellKind::Added),
                (None, Some(4), CellKind::Added),
                (Some(4), Some(5), CellKind::Context),
                (None, None, CellKind::Empty), // 第二个 @@ 带
                (Some(10), None, CellKind::Removed),
                (None, Some(11), CellKind::Added),
            ]
        );

        // 删除文件：路径取 --- 侧，全为删行
        let g = &files[1];
        assert_eq!(g.path, "gone.txt");
        assert_eq!(g.del, 1);
        assert_eq!(g.add, 0);

        // 二进制：留壳无行
        assert!(files[2].binary);
        assert!(files[2].rows.is_empty());
    }

    #[test]
    fn no_head_fallback_empty() {
        assert!(parse_unified("").is_empty());
    }

    #[test]
    fn synth_untracked_numbers_from_one() {
        let f = synth_untracked("new.rs", std::path::Path::new("/r"), Some("a\nb\n"));
        assert_eq!(f.add, 2);
        assert_eq!(f.del, 0);
        assert!(matches!(
            &f.rows[0],
            URow::Line(ULine {
                new_no: Some(1),
                kind: CellKind::Added,
                ..
            })
        ));
        let bin = synth_untracked("x.bin", std::path::Path::new("/r"), Some("a\0b"));
        assert!(bin.binary);
    }

    #[test]
    fn quoted_and_timestamp_paths() {
        assert_eq!(clean_path("b/有 空格.rs\t2026-01-01"), "有 空格.rs");
        assert_eq!(clean_path("\"b/quote\\\"d.rs\""), "quote\"d.rs");
        assert_eq!(clean_path("/dev/null"), "/dev/null");
    }

    /// 树根＝仓库子目录（仓库 mynotes、树根 mynotes/20观宏知微）：patch 里的
    /// 仓库根相对路径必须削成树根相对，否则 stage 会多一层前缀；前缀外的
    /// 条目丢弃。树根＝仓库根（prefix None）原样不动。
    #[test]
    fn rebase_patch_paths_to_subdir_root() {
        let patch = "\
diff --git a/20观宏知微/文章/1 每日博文/x.md b/20观宏知微/文章/1 每日博文/x.md\n--- a/20观宏知微/文章/1 每日博文/x.md\n+++ b/20观宏知微/文章/1 每日博文/x.md\n@@ -1 +1,2 @@\n a\n+b\ndiff --git a/elsewhere/y.md b/elsewhere/y.md\n--- a/elsewhere/y.md\n+++ b/elsewhere/y.md\n@@ -1 +1 @@\n-a\n+b\n";
        let mut files = parse_unified(patch);
        assert_eq!(files.len(), 2);
        rebase_to_cwd(&mut files, Some(Path::new("20观宏知微")));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "文章/1 每日博文/x.md");

        let mut files = parse_unified(patch);
        rebase_to_cwd(&mut files, None);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "20观宏知微/文章/1 每日博文/x.md");
    }
}
