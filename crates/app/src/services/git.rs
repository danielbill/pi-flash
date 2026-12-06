//! git status/diff helpers (pi-web lib/git-changes.ts parity).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl GitStatus {
    pub fn badge(&self) -> &'static str {
        match self {
            GitStatus::Modified => "M",
            GitStatus::Added => "A",
            GitStatus::Deleted => "D",
            GitStatus::Renamed => "R",
            GitStatus::Untracked => "U",
            GitStatus::Conflict => "C",
        }
    }

    pub fn color(&self) -> u32 {
        match self {
            GitStatus::Modified => 0xd6a84b,
            GitStatus::Added | GitStatus::Untracked => 0x4ade80,
            GitStatus::Deleted | GitStatus::Conflict => 0xf87171,
            GitStatus::Renamed => 0x60a5fa,
        }
    }

    /// 状态图标（Zed git_ui `GitStatusIcon` 同形：SquarePlus/
    /// SquareMinus/SquareDot/TriangleAlert；色由 [`Self::color`] 出）
    pub fn status_icon(&self) -> &'static str {
        match self {
            GitStatus::Deleted => "icon-gst-deleted",
            GitStatus::Modified => "icon-gst-modified",
            GitStatus::Conflict => "icon-gst-conflict",
            // Added/Untracked/Renamed 同落 plus 方框（Zed else 分支同款）
            _ => "icon-gst-added",
        }
    }
}

#[derive(Debug, Clone)]
pub struct GitFile {
    pub path: PathBuf,
    pub status: GitStatus,
    /// index (X) column non-blank — the change is staged
    pub staged: bool,
}

/// `git` 是 console 程序：GUI 宿主裸 spawn 会给它分配控制台，Windows
/// Terminal 立刻弹一个窗口（tag 名=git）。一律 CREATE_NO_WINDOW 静默跑。
#[cfg(windows)]
fn hide_console(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut std::process::Command) {}

/// 裸 `git` 命令基座（无参数）：统一 CREATE_NO_WINDOW（GUI 宿主裸 spawn
/// 会弹 Windows Terminal 窗口）+ `GIT_TERMINAL_PROMPT=0`（GUI 无 tty，
/// 凭据缺失时宁可立刻失败也不许挂起等输入）。域内其他自建 git 命令
/// （file_index / pi_extension_updates）一律从这里起步。
pub(crate) fn git_command() -> std::process::Command {
    let mut cmd = std::process::Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    hide_console(&mut cmd);
    cmd
}

/// 带 CREATE_NO_WINDOW 的 `git -C <cwd> <args>`。
pub(crate) fn git_cmd(cwd: &Path, args: &[&str]) -> std::process::Command {
    let mut cmd = git_command();
    cmd.arg("-C").arg(cwd).args(args);
    cmd
}

fn run_git(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = git_cmd(cwd, args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// `git status --porcelain=v1 -z --untracked-files=all -- .` parsed to files.
///
/// cwd 可能是仓库的子目录：无 pathspec 时 git 扫整个仓库，`-uall` 还会
/// 递归展开全部未跟踪目录（家目录遗留仓库 + Windows junction 实测
/// 270 万条 / 414MB / 99.9s）；`-- .` 把扫描钉在 cwd 内。
/// 是否处于 git 工作树内（`rev-parse --is-inside-work-tree`）。无仓库时
/// 文件树 Git 面板入口 disable（2026-12-30）；refresh_git 先探它，无仓库
/// 连 status/numstat 都不跑，省两个子进程。
pub fn git_has_repo(cwd: &Path) -> bool {
    run_git(cwd, &["rev-parse", "--is-inside-work-tree"]).is_some_and(|s| s.trim() == "true")
}

pub fn git_status_files(cwd: &Path) -> Vec<GitFile> {
    let Some(out) = run_git(
        cwd,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--",
            ".",
        ],
    ) else {
        return Vec::new();
    };
    // porcelain 输出仓库根相对路径；重定基到 cwd，与文件树 read_dir 生成
    // 的路径同形态，flatten 的 git_map 才能命中。
    let repo_root = run_git(cwd, &["rev-parse", "--show-toplevel"])
        .map(|s| PathBuf::from(s.trim()))
        .unwrap_or_else(|| cwd.to_path_buf());
    // 常规前缀不中时的兜底：env 侧路径与 git 回报路径形态分叉（CI runner
    // TEMP=RUNNER~1 8.3 短名 vs git 报长名 runneradmin；大小写/斜杠同理）
    // 会让 strip_prefix 组件比对失败、丢失重定基。两边 canonicalize 成同一
    // 真身再比；命中后 join 回原 cwd 形态，与文件树 read_dir 同形态的前提
    // 不变。常规路径零开销（首个 strip_prefix 已中）。
    let rel_cwd = match cwd.strip_prefix(&repo_root) {
        Ok(rel) => Some(rel.to_path_buf()),
        Err(_) => match (
            std::fs::canonicalize(cwd),
            std::fs::canonicalize(&repo_root),
        ) {
            (Ok(c), Ok(r)) => c.strip_prefix(r).ok().map(PathBuf::from),
            _ => None,
        },
    };
    let mut files = Vec::new();
    // -z: 记录 NUL 分隔；rename/copy 是两条记录——新路径带 "XY " 前缀，
    // 旧路径是紧跟的无前缀记录（没有 TAB 可切）。
    let mut records = out.split('\0');
    while let Some(rec) = records.next() {
        if rec.len() < 4 {
            continue;
        }
        let xy = &rec[..2];
        let rest = &rec[3..];
        let x = xy.as_bytes()[0];
        let y = xy.as_bytes()[1];
        let staged = !matches!(x, b' ' | b'?');
        let (status, file_path) = match xy {
            "??" => (GitStatus::Untracked, rest),
            _ => {
                let st = if x == b'D' || y == b'D' {
                    GitStatus::Deleted
                } else if x == b'A' {
                    GitStatus::Added
                } else if x == b'R' || y == b'R' {
                    GitStatus::Renamed
                } else if x == b'U' || y == b'U' || (x == b'A' && y == b'A') {
                    GitStatus::Conflict
                } else {
                    GitStatus::Modified
                };
                (st, rest)
            }
        };
        let full = match rel_cwd
            .as_ref()
            .and_then(|prefix| Path::new(file_path).strip_prefix(prefix).ok())
        {
            Some(sub) => cwd.join(sub),
            None => repo_root.join(file_path),
        };
        files.push(GitFile {
            path: full,
            status,
            staged,
        });
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            records.next(); // 旧路径记录不是独立条目
        }
    }
    files
}

/// cwd 相对仓库根的前缀（`Some("20观宏知微")` 这类）。git 的 `diff` /
/// `status` 输出**恒为仓库根相对**（从子目录跑也一样），重定基到 cwd 全靠
/// 这个前缀；cwd 本身就是仓库根时返回 `None`（无需重定基）。兜底同
/// [`git_status_files`]：常规前缀不中时 canonicalize 两边再比（8.3 短名/
/// 大小写/斜杠形态分叉）。
pub fn git_cwd_prefix(cwd: &Path) -> Option<PathBuf> {
    let repo_root = run_git(cwd, &["rev-parse", "--show-toplevel"])
        .map(|s| PathBuf::from(s.trim()))
        .unwrap_or_else(|| cwd.to_path_buf());
    let rel = match cwd.strip_prefix(&repo_root) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => match (
            std::fs::canonicalize(cwd),
            std::fs::canonicalize(&repo_root),
        ) {
            (Ok(c), Ok(r)) => c.strip_prefix(r).ok().map(PathBuf::from)?,
            _ => return None,
        },
    };
    (!rel.as_os_str().is_empty()).then_some(rel)
}

/// Total (+, -) line counts of tracked changes (numstat HEAD summary,
/// scoped to cwd — 子目录项目不计项目外的改动).
pub fn git_numstat(cwd: &Path) -> (u64, u64) {
    let Some(out) = run_git(
        cwd,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--numstat",
            "HEAD",
            "--",
            ".",
        ],
    ) else {
        return (0, 0);
    };
    let (mut add, mut del) = (0u64, 0u64);
    for line in out.lines() {
        let mut it = line.split('\t');
        let (Some(a), Some(d)) = (it.next(), it.next()) else {
            continue;
        };
        if let Ok(n) = a.parse::<u64>() {
            add += n;
        }
        if let Ok(n) = d.parse::<u64>() {
            del += n;
        }
    }
    (add, del)
}

/// 未提交变更页（039）：全量 unified patch 文本。`git diff HEAD`（工作区
/// + 暂存区 vs HEAD，Zed Uncommitted 同口径）；仓库一笔提交都没有时
/// HEAD 不存在，回退 `--cached` + 纯 diff 两段拼接（新库首提交前也能看）。
/// `--no-ext-diff --no-color` 同 git_numstat：禁外部 diff 驱动/剥 ANSI，
/// 保输出机器可读。
pub fn git_diff_patch(cwd: &Path) -> Result<String, String> {
    if let Some(text) = run_git(
        cwd,
        &["diff", "--no-color", "--no-ext-diff", "HEAD", "--", "."],
    ) {
        return Ok(text);
    }
    let cached = run_git(
        cwd,
        &["diff", "--cached", "--no-color", "--no-ext-diff", "--", "."],
    )
    .ok_or_else(|| "git diff failed".to_string())?;
    let plain =
        run_git(cwd, &["diff", "--no-color", "--no-ext-diff", "--", "."]).unwrap_or_default();
    Ok(format!("{cached}{plain}"))
}

fn run_git_checked(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_cmd(cwd, args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Stage one change (`git add -- <path>`; also removes deletions from the
/// index).
pub fn git_stage(cwd: &Path, path: &Path) -> Result<(), String> {
    run_git_checked(cwd, &["add", "--", &path.to_string_lossy()]).map(|_| ())
}

/// Stage every change incl. untracked (`git add -A`; v54 Stage All).
pub fn git_stage_all(cwd: &Path) -> Result<(), String> {
    run_git_checked(cwd, &["add", "-A"]).map(|_| ())
}

/// Stage a picked batch of files with ONE `git add`（「手写提交」勾选集）。
/// 逐文件 stage 会开 N 个子进程，勾选多时卡 UI 线程；单次传全路径。
pub fn git_stage_many(cwd: &Path, paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let owned: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    let mut args: Vec<&str> = vec!["add", "--"];
    args.extend(owned.iter().map(String::as_str));
    run_git_checked(cwd, &args).map(|_| ())
}

/// Unstage all changes (`git reset -q`；mixed reset 不动工作区)。手写提交
/// 前置：只提交本次勾选集，防止仓库里陈旧的暂存内容被顺手带进提交
///（038-4 事故：用户只勾 AGENTS.md，120 个旧暂存文件被一并提交）。
pub fn git_reset_all(cwd: &Path) -> Result<(), String> {
    run_git_checked(cwd, &["reset", "-q"]).map(|_| ())
}

/// Unstage one change (`git reset -q HEAD -- <path>`; a repo without a
/// first commit reports an error, which the panel surfaces verbatim).
pub fn git_unstage(cwd: &Path, path: &Path) -> Result<(), String> {
    run_git_checked(cwd, &["reset", "-q", "HEAD", "--", &path.to_string_lossy()]).map(|_| ())
}

/// Unstage a set of paths in one `git reset` invocation（目录三态勾选/批量
/// 取消勾选用；单文件走 [`git_unstage`]）。
pub fn git_unstage_many(cwd: &Path, paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let owned: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    let mut args: Vec<&str> = vec!["reset", "-q", "HEAD", "--"];
    args.extend(owned.iter().map(|s| s.as_str()));
    run_git_checked(cwd, &args).map(|_| ())
}

/// Commit the staged changes with a validated message.
pub fn git_commit(cwd: &Path, message: &str) -> Result<(), String> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err("commit message is empty".into());
    }
    run_git_checked(cwd, &["commit", "-m", msg]).map(|_| ())
}

/// Push the current branch; returns remote output on success.
pub fn git_push(cwd: &Path) -> Result<String, String> {
    // stderr carries the progress/ref output even on success
    let out = git_cmd(cwd, &["push", "--verbose"])
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(text)
    } else {
        Err(text)
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;
    use std::collections::HashMap;

    /// temp git 仓库，Drop 清理；tag+pid 后缀防测试间碰撞。
    struct TempRepo {
        root: PathBuf,
    }

    impl TempRepo {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("pif-git-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self::git(&root, &["init"]);
            Self { root }
        }

        fn git(repo: &Path, args: &[&str]) {
            // 复用 git_cmd（CREATE_NO_WINDOW）：裸 spawn 控制台程序在并发
            // 测试下会撞 conhost 分配竞态（0xC0000142 STATUS_DLL_INIT_FAILED）
            let out = super::git_cmd(repo, args)
                .output()
                .expect("git 必须在 PATH 里");
            assert!(
                out.status.success(),
                "git {args:?} in {repo:?}: code={:?}, stdout={:?}, stderr={:?}",
                out.status.code(),
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }

        fn commit_all(&self, msg: &str) {
            Self::git(&self.root, &["add", "-A"]);
            Self::git(
                &self.root,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-m",
                    msg,
                ],
            );
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn non_git_dir_returns_empty() {
        let dir = std::env::temp_dir().join(format!("pif-git-nogit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(git_status_files(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 项目是大仓库子目录时：不扫 sibling，路径重定基成 cwd 形态。
    #[test]
    fn status_scopes_to_subdir_and_rebases_paths_onto_cwd() {
        let t = TempRepo::new("scope");
        let sub = t.root.join("sub");
        let sibling = t.root.join("sibling");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(sub.join("tracked.txt"), "a\n").unwrap();
        std::fs::write(sibling.join("noise.txt"), "n\n").unwrap();
        t.commit_all("init");

        // sub 内一改一增；sibling 塞 300 个未跟踪文件，混进结果即失败
        std::fs::write(sub.join("tracked.txt"), "b\n").unwrap();
        std::fs::write(sub.join("new.txt"), "x\n").unwrap();
        for i in 0..300 {
            std::fs::write(sibling.join(format!("n{i}.txt")), "y\n").unwrap();
        }

        let files = git_status_files(&sub);
        assert!(!files.is_empty());
        for f in &files {
            assert!(
                f.path.starts_with(&sub),
                "path outside cwd: {}",
                f.path.display()
            );
        }
        // 与 read_dir 同形态（flatten 的 git_map 命中的前提）
        let map: HashMap<PathBuf, GitStatus> =
            files.iter().map(|f| (f.path.clone(), f.status)).collect();
        assert_eq!(
            map.get(&sub.join("tracked.txt")),
            Some(&GitStatus::Modified)
        );
        assert_eq!(map.get(&sub.join("new.txt")), Some(&GitStatus::Untracked));
    }

    /// 真实消费方回归：子目录仓库里徽标要能落到树行上。
    #[test]
    fn flatten_badge_hits_real_tree_path_in_subdir_repo() {
        let t = TempRepo::new("badge");
        let sub = t.root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("mod.txt"), "a\n").unwrap();
        t.commit_all("init");
        std::fs::write(sub.join("mod.txt"), "b\n").unwrap();

        let files = git_status_files(&sub);
        let mut expanded = std::collections::HashSet::new();
        expanded.insert(sub.clone());
        let rows = crate::services::file_tree::flatten(&sub, &expanded, &files);
        let row = rows
            .iter()
            .find(|r| r.path == sub.join("mod.txt"))
            .expect("modified file row missing");
        assert_eq!(row.git, Some(GitStatus::Modified));
    }

    /// -z 下 rename 是 `R  new\0old\0` 两条记录：只留新路径一条 Renamed。
    #[test]
    fn rename_in_z_mode_consumes_old_path_record() {
        let t = TempRepo::new("rename");
        let sub = t.root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("old.txt"), "r\n").unwrap();
        t.commit_all("init");
        TempRepo::git(&t.root, &["mv", "sub/old.txt", "sub/renamed.txt"]);

        let files = git_status_files(&sub);
        let renamed: Vec<&GitFile> = files
            .iter()
            .filter(|f| f.status == GitStatus::Renamed)
            .collect();
        assert_eq!(renamed.len(), 1, "all: {files:?}");
        assert_eq!(renamed[0].path, sub.join("renamed.txt"));
        assert!(
            files.iter().all(|f| f.path != sub.join("old.txt")),
            "old path leaked as separate entry: {files:?}"
        );
    }

    #[test]
    fn numstat_scopes_to_cwd() {
        let t = TempRepo::new("numstat");
        let sub = t.root.join("sub");
        let sibling = t.root.join("sibling");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(sub.join("a.txt"), "one\n").unwrap();
        std::fs::write(sibling.join("b.txt"), "x\n").unwrap();
        t.commit_all("init");
        std::fs::write(sub.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(sibling.join("b.txt"), "x\ny\nz\nw\n").unwrap();
        assert_eq!(git_numstat(&sub), (2, 0));
    }
}
