//! 轮内 bash 写文件推断（c24「改动文件」chips 的 bash 侧补充）。
//!
//! pi 自己只认 write/edit 的 path 参数（compaction/utils.js `addFileOp`），
//! bash 调用不在任何现成信号里；而 Agent 归档/落盘极爱走 bash（`>` 重定向、
//! cp/mv 搬运、tee、touch）。这里解析 args.command 的**字面**目标，宁漏勿错：
//! 带变量 `$x` / `${x}`、通配 `*` / `?`、`~`、命令替换 `$(...)` / 反引号、
//! 花括号展开 `{a,b}` 一律不认（解析不动，漏报可接受，误报会把无关文件
//! 挂到 chips 上）。heredoc 正文不当 shell 解析（用户报障 2026-12-21：
//! markdown 引用块行首 `>` 被当重定向）；但 **python** heredoc / `python -c`
//! 的 `open(路径, 'w')` 认（用户统计 2026-12-21：bash 写文件里 18% 是这种
//! 写法）；其他脚本内部的写操作不认。路径必须带真扩展名，裸名不认。
//!
//! 覆盖（按字面 token）：
//! - 重定向 `> f`、`>> f`、`&> f`、`1> f`、`2> f`、`N>> f`
//! - 管道落盘 `| tee f`、`| tee -a f`（tee 的全部非选项参数都是目标）
//! - 搬运 `cp` / `mv` / `install` 的**最后一个**参数（多源 → 目录时该目录
//!   不是文件，按字面保留，点击打开是目录自然失败，可接受）
//! - 建/就地改：`touch f...`、`sed -i`、`perl -i`、`gawk -i inplace`
//!   的文件参数（`mkdir` 不算：目录不是文件）
//!
//! 不在范围：`rm`（删除不是「改动文件」）、归档输出（`zip x.zip`、
//! `tar -cf x.tar`，不是编辑产物）、非 python 脚本内部写操作、`/dev/null`。
//! 路径必须带真扩展名，目录 / 裸名一律不认。

/// 从 bash 工具的 args 推断被写文件（原始 token，未解析相对路径）。
/// tool_name 须已是 bash 类工具；args = toolCall 的 arguments JSON 串；
/// cwd = 会话项目目录：命令里 `cd` 过的相对目录要拿它当底，相对写入目标
/// 才能拼成绝对路径（用户报障 2026-12-21：cd 进子目录再写，拼到会话根打不开）。
pub(crate) fn bash_written_paths(
    tool_name: &str,
    args: &str,
    cwd: Option<&std::path::Path>,
) -> Vec<String> {
    if !is_bash_tool_name(tool_name) {
        return Vec::new();
    }
    let v: serde_json::Value = match serde_json::from_str(args) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    match v.get("command").and_then(|x| x.as_str()) {
        Some(cmd) => written_from_command(cmd, cwd),
        None => Vec::new(),
    }
}

/// bash 类工具名（pi 内置 bash；扩展派生名形如 `xxx.bash`）。
pub(crate) fn is_bash_tool_name(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "bash" || n.starts_with("bash_") || n.ends_with(".bash")
}

/// 推断命令行里被写的文件路径（字面 token，去重保序）。
/// heredoc（`<<` / `<<-`）正文不当 shell 解析——那是 python/markdown，
/// 不是 shell；用户报障 2026-12-21：正文里 markdown 引用块的行首 `>`
/// 被当重定向，整句中文被当成目标文件挂到 chips 上。python heredoc 的
/// 正文另走 [`python_written_script`]（只认 `open(路径, 'w')`）。
/// 跨行引号串（`node -e "…"` / `python -c "…"` 多行写法）同理：串内不是
/// shell（用户报障 2026-12-21：JS 箭头函数 `=>x.text` 被当重定向）。
/// 命令内 `cd` 跟踪：之后（含后续行）的相对写入目标按 cd 后的目录拼
/// 绝对；没 cd 过的相对路径原样返回，由调用方按会话 cwd 拼。
pub(crate) fn written_from_command(cmd: &str, cwd: Option<&std::path::Path>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut ctx = Ctx {
        cur: None,
        cwd: cwd.map(std::path::Path::to_path_buf),
    };
    let lines: Vec<&str> = cmd.lines().collect();
    let mut li = 0;
    // (定界符, <<- 是否剥行首 tab, 是否 python 脚本)；正文行
    let mut heredoc: Option<(String, bool, bool)> = None;
    let mut body: Vec<&str> = Vec::new();
    while li < lines.len() {
        let line = lines[li];
        li += 1;
        if let Some((delim, strip_tabs, _)) = &heredoc {
            let l = if *strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if l.trim() == *delim {
                if let Some((_, _, true)) = &heredoc {
                    for p in python_written_script(&body.join("\n")) {
                        push_path(p, &ctx, &mut out, &mut seen);
                    }
                }
                body.clear();
                heredoc = None;
            } else {
                body.push(line);
            }
            continue;
        }
        // 行尾还有未闭合的引号：串跨行，收到闭合处为止都不是 shell
        if let Some((qs, q)) = open_quote_at(line) {
            let head = &line[..qs];
            let mut chunk = line[qs + 1..].to_string();
            let mut rest: Option<&str> = None;
            while li < lines.len() {
                let l = lines[li];
                li += 1;
                match close_pos(l, q) {
                    Some(pos) => {
                        chunk.push('\n');
                        chunk.push_str(&l[..pos]);
                        rest = Some(&l[pos + 1..]);
                        break;
                    }
                    None => {
                        chunk.push('\n');
                        chunk.push_str(l);
                    }
                }
            }
            let is_py = scan_shell_line(head, &mut heredoc, &mut ctx, &mut out, &mut seen);
            if is_py {
                for p in python_written_script(&chunk) {
                    push_path(p, &ctx, &mut out, &mut seen);
                }
            }
            if let Some(r) = rest.filter(|r| !r.trim().is_empty()) {
                scan_shell_line(r, &mut heredoc, &mut ctx, &mut out, &mut seen);
            }
            continue;
        }
        scan_shell_line(line, &mut heredoc, &mut ctx, &mut out, &mut seen);
    }
    // 未闭合的 heredoc（流式截断 / 定界符丢失）也把已收正文扫一遍
    if let Some((_, _, true)) = &heredoc {
        for p in python_written_script(&body.join("\n")) {
            push_path(p, &ctx, &mut out, &mut seen);
        }
    }
    out
}

/// 扫一行 shell（重定向 / 命令；遇 `<<` 开 heredoc，`cd` 更新 ctx）。返回
/// 该行是否出现 python 命令词（供跨行引号串判断串内是否 python 脚本）。
fn scan_shell_line(
    line: &str,
    heredoc: &mut Option<(String, bool, bool)>,
    ctx: &mut Ctx,
    out: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) -> bool {
    let toks = match tokenize(line) {
        Some(t) => t,
        // 引号不配对 / 反斜杠悬挂：整行放弃
        None => return false,
    };
    if toks.is_empty() {
        return false;
    }
    // 本行照常扫（重定向 / 命令都在 << 之前），之后跳到定界符行
    if let Some(h) = heredoc_start(&toks) {
        *heredoc = Some(h);
    }
    let is_py = toks.iter().any(|t| !t.quoted && is_python_word(&t.text));
    for seg in split_pipeline(&toks) {
        scan_segment(&seg, ctx, out, seen);
    }
    is_py
}

/// 写入目标的解析上下文：命令内 `cd` 过的当前目录（绝对）+ 会话 cwd。
struct Ctx {
    cur: Option<String>,
    cwd: Option<std::path::PathBuf>,
}

impl Ctx {
    /// 相对路径按 cur（没 cd 过则 cwd）拼成绝对；解析不动（没 cd 也没 cwd）
    /// 返回 None，调用方原样保留相对路径。
    fn resolve(&self, raw: &str) -> Option<String> {
        // git-bash/WSL 挂载式路径先转盘符（/d/x → D:\x）：这种形态在
        // Windows 上判非绝对，join 会保留盘符替换其余部分，产出
        // `D:\d\x`（2026-12-27 报障，os error 3）
        let raw = crate::services::workspace::msys_to_win(raw);
        if std::path::Path::new(&raw).is_absolute() {
            return Some(raw);
        }
        let base = self
            .cur
            .as_deref()
            .map(std::path::Path::new)
            .or(self.cwd.as_deref())?;
        Some(clean(&base.join(&raw)).to_string_lossy().to_string())
    }

    /// `cd 目标`：绝对目标直接用；相对目标接在当前目录（或 cwd）后面。
    /// `cd` / `cd -` / `~` / `$HOME` 这类解不出的：cur 清空（回退到会话 cwd）。
    fn cd(&mut self, target: &str) {
        let t = target.trim();
        if t.is_empty() || t == "-" || t.starts_with('~') || t.contains('$') {
            self.cur = None;
            return;
        }
        // 挂载式目标先转盘符（cd /d/x 在 Windows 上判非绝对，join 会
        // 拼成 D:\d\x，之后所有相对写入都落在错目录）
        let t = crate::services::workspace::msys_to_win(t);
        let p = std::path::Path::new(&t);
        self.cur = if p.is_absolute() {
            Some(clean(p).to_string_lossy().to_string())
        } else {
            self.cur
                .as_deref()
                .map(std::path::Path::new)
                .or(self.cwd.as_deref())
                .map(|base| clean(&base.join(p)).to_string_lossy().to_string())
        };
    }
}

/// 词法归一：去掉 `.`，弹掉 `..`（不看文件系统）。`Path::components`
/// 已把中间的 `.` 归掉，只留 `..` 要处理。
fn clean(p: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 行尾是否有未闭合的引号：是则返回 (引号起始字节, 引号符)。
/// 遵守单/双引号与反斜杠；单引号内无转义，双引号内 `\x` 跳两字节。
fn open_quote_at(line: &str) -> Option<(usize, char)> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'\'' => {
                let s = i;
                i += 1;
                while i < b.len() && b[i] != b'\'' {
                    i += 1;
                }
                if i >= b.len() {
                    return Some((s, '\''));
                }
                i += 1;
            }
            b'"' => {
                let s = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' && i + 1 < b.len() {
                        2
                    } else {
                        1
                    };
                }
                if i >= b.len() {
                    return Some((s, '"'));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// 跨行引号串的闭合引号在本行的字节位置（单引号：下一个 `'`；
/// 双引号：下一个未转义的 `"`）。没有返回 None。
fn close_pos(l: &str, q: char) -> Option<usize> {
    if q == '\'' {
        return l.find('\'');
    }
    let b = l.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// 词是否 python 命令名（python / python3.x / py，含路径前缀）。
fn is_python_word(s: &str) -> bool {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s);
    base.starts_with("python") || base == "py"
}

/// 本行是否开启 heredoc：未加引号的 `<<` / `<<-` token，后跟定界符
/// （允许 `<<-'EOF'` / `<<EOF` 紧贴写法）。`<<<` here-string 不算。
/// 第三项 = `<<` 之前的命令名（跳过 `-` 选项）是否 python 系
/// （python / python3.x / py）。
fn heredoc_start(toks: &[Token]) -> Option<(String, bool, bool)> {
    for (i, t) in toks.iter().enumerate() {
        if t.quoted || !matches!(t.text.as_str(), "<<" | "<<-") {
            continue;
        }
        let strip_tabs = t.text == "<<-";
        let delim = toks.get(i + 1)?.text.trim_start_matches('-').trim();
        if delim.is_empty() {
            return None;
        }
        let cmd = toks[..i]
            .iter()
            .rev()
            .find(|t| {
                !t.text.starts_with('-')
                    && !matches!(t.text.as_str(), "&&" | "||" | "|" | ";" | "&")
            })
            .map(|t| t.text.as_str())
            .unwrap_or("");
        return Some((delim.to_string(), strip_tabs, is_python_word(cmd)));
    }
    None
}

fn push_path(
    raw: String,
    ctx: &Ctx,
    out: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    let p = ctx.resolve(&raw).unwrap_or(raw);
    if seen.insert(p.clone()) {
        out.push(p);
    }
}

/// python 脚本（heredoc 正文 / `python -c` 串）里的 `open(路径, 模式)`：模式
/// 为写类字面量（`'w'` / `'a'` / `'x'` / 含 `+`，≤ 3 位）才算写；路径是
/// 字符串字面量（可带 r/b/u 前缀），或是同脚本里 `名字 = '字面量'` 简单
/// 赋值过的变量（取 open 之前最后一次赋值）。os.walk / join / 循环变量
/// 解析不动，不认。用户统计 2026-12-21：bash 写文件里 18% 是这种写法。
fn python_written_script(src: &str) -> Vec<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // 字符串字面量 / 注释整体跳过：正文里出现的 open(…) 不算
        match chars[i] {
            '\'' | '"' => {
                match scan_py_string(&chars, i) {
                    Some((_, end)) => i = end,
                    // 未闭合：后面全在串里
                    None => break,
                }
                continue;
            }
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            _ => {}
        }
        let boundary = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if i + 5 <= chars.len()
            && boundary
            && chars[i] == 'o'
            && chars[i + 1] == 'p'
            && chars[i + 2] == 'e'
            && chars[i + 3] == 'n'
            && chars[i + 4] == '('
        {
            if let Some((args, end)) = paren_args(&chars, i + 4) {
                if let Some(p) = open_write_path(&args, &chars[..i]) {
                    out.push(p);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// 从 `chars[open] == '('` 起扫到配对的 `)`，按顶层 `,` 切参数（尊重
/// 引号 / 三引号 / 转义 / 嵌套括号）。返回 (参数原文列表, `)` 之后下标)；
/// 未闭合返回 None。
fn paren_args(chars: &[char], open: usize) -> Option<(Vec<String>, usize)> {
    let mut depth = 0usize;
    let mut nest = 0usize;
    let mut args: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut i = open;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' | '"' => {
                let (lit, end) = scan_py_string(chars, i)?;
                cur.push_str(&lit);
                i = end;
            }
            '(' => {
                depth += 1;
                // 首个 `(` 是 open 自己的，不入参数
                if depth > 1 {
                    cur.push(c);
                }
                i += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    args.push(cur.trim().to_string());
                    return Some((args, i + 1));
                }
                cur.push(c);
                i += 1;
            }
            '[' | '{' => {
                nest += 1;
                cur.push(c);
                i += 1;
            }
            ']' | '}' => {
                nest = nest.saturating_sub(1);
                cur.push(c);
                i += 1;
            }
            ',' if depth == 1 && nest == 0 => {
                args.push(cur.trim().to_string());
                cur.clear();
                i += 1;
            }
            _ => {
                cur.push(c);
                i += 1;
            }
        }
    }
    None
}

/// 从 `chars[i]`（引号符）起扫一个 python 字符串到闭合，返回 (含引号的
/// 原文, 闭合之后下标)。识别三引号；引号内 `\\x` 一律视为转义（raw 串
/// 里反斜杠引号同样不闭合）。未闭合返回 None。
fn scan_py_string(chars: &[char], i: usize) -> Option<(String, usize)> {
    let q = chars[i];
    let triple = chars.get(i + 1) == Some(&q) && chars.get(i + 2) == Some(&q);
    let mut j = i + if triple { 3 } else { 1 };
    let mut s: String = std::iter::repeat(q)
        .take(if triple { 3 } else { 1 })
        .collect();
    while j < chars.len() {
        let c = chars[j];
        if c == '\\' && j + 1 < chars.len() {
            s.push(c);
            s.push(chars[j + 1]);
            j += 2;
            continue;
        }
        if c == q {
            if !triple {
                s.push(c);
                return Some((s, j + 1));
            }
            if chars.get(j + 1) == Some(&q) && chars.get(j + 2) == Some(&q) {
                s.push(q);
                s.push(q);
                s.push(q);
                return Some((s, j + 3));
            }
        }
        s.push(c);
        j += 1;
    }
    None
}

/// python 字符串字面量 → 内容。剥前缀（r/b/u/f）与单/双/三引号；
/// 不是纯字面量（f-string 展开语义、`'a' + x` 拼接）返回 None。
fn py_string_literal(s: &str) -> Option<String> {
    let s = s.trim();
    let mut body = s;
    let mut prefix = String::new();
    for c in s.chars() {
        if matches!(c, 'r' | 'R' | 'b' | 'B' | 'u' | 'U' | 'f' | 'F') {
            prefix.push(c);
            body = &body[c.len_utf8()..];
        } else {
            break;
        }
    }
    if prefix.to_ascii_lowercase().contains('f') {
        return None;
    }
    let q = body.chars().next()?;
    if q != '\'' && q != '"' {
        return None;
    }
    let chars: Vec<char> = body.chars().collect();
    let (raw, end) = scan_py_string(&chars, 0)?;
    if end != chars.len() {
        return None;
    }
    let trip = raw.starts_with(&q.to_string().repeat(3));
    let n = if trip { 3 } else { 1 };
    Some(raw[n..raw.len() - n].to_string())
}

/// `open(...)` 参数列表 → 写入的路径：须有写类模式字面量；首参为字符串
/// 字面量直接用，为标识符则回看 [`lookup_assign`]。
fn open_write_path(args: &[String], before: &[char]) -> Option<String> {
    let writes = args.iter().skip(1).any(|a| {
        py_string_literal(a).is_some_and(|m| {
            m.len() <= 3
                && m.chars().all(|c| "warxb+tU".contains(c))
                && m.chars().any(|c| "wax+".contains(c))
        })
    });
    if !writes {
        return None;
    }
    let first = args.first()?.trim();
    if let Some(p) = py_string_literal(first) {
        return Some(p);
    }
    let is_ident = !first.is_empty()
        && !first.starts_with(|c: char| c.is_ascii_digit())
        && first.chars().all(|c| c.is_alphanumeric() || c == '_');
    if is_ident {
        return lookup_assign(before, first);
    }
    None
}

/// 在 `before` 里找 `名字 = '字面量'`（`=` 两侧可空格；排除 `==` / `!=`
/// 等），取**最后一次**；字面量之后须是行尾 / `;` / `)` / `#`（排除
/// `'a' + x` 拼接、`'a'.strip()`）。
fn lookup_assign(before: &[char], name: &str) -> Option<String> {
    let name: Vec<char> = name.chars().collect();
    let mut best = None;
    let mut i = 0;
    while i + name.len() < before.len() {
        let boundary = i == 0 || !(before[i - 1].is_alphanumeric() || before[i - 1] == '_');
        if boundary && before[i..i + name.len()] == name[..] {
            let mut j = i + name.len();
            while j < before.len() && matches!(before[j], ' ' | '\t') {
                j += 1;
            }
            // `=` 紧跟名字或空格（`!=` / `<=` 等运算符不算赋值）
            let prev_ok = j > 0 && (j - 1 < i + name.len() || matches!(before[j - 1], ' ' | '\t'));
            if prev_ok && before.get(j) == Some(&'=') && before.get(j + 1) != Some(&'=') {
                let start = j + 1;
                let mut k = start;
                while k < before.len()
                    && matches!(before[k], ' ' | '\t' | 'r' | 'R' | 'b' | 'B' | 'u' | 'U')
                {
                    // 只跳过紧贴引号的前缀字母，别把标识符吃掉
                    if matches!(before[k], 'r' | 'R' | 'b' | 'B' | 'u' | 'U')
                        && !matches!(before.get(k + 1), Some('\'') | Some('"'))
                    {
                        break;
                    }
                    k += 1;
                }
                if matches!(before.get(k), Some('\'') | Some('"')) {
                    if let Some((_, end)) = scan_py_string(before, k) {
                        if matches!(
                            before.get(end),
                            None | Some('\n') | Some(';') | Some(')') | Some('#')
                        ) {
                            let lit: String = before[start..end].iter().collect();
                            best = py_string_literal(&lit);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    best
}

/// 一段简单命令（两个连接符之间的 token 序列）的扫描：先抓重定向目标，
/// 再按命令名抓参数位。
fn scan_segment(
    toks: &[Token],
    ctx: &mut Ctx,
    out: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    // 1) 重定向：`>` / `>>` / `&>` / `&>>` / `N>` / `N>>`（N 为单个数字）后紧跟的目标
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i].text.as_bytes();
        let is_redir = !toks[i].quoted
            && (matches!(t, b">" | b">>" | b"&>" | b"&>>")
                || (t.len() == 2 && t[0].is_ascii_digit() && t[1] == b'>')
                || (t.len() == 3 && t[0].is_ascii_digit() && t[1] == b'>' && t[2] == b'>'));
        if is_redir && i + 1 < toks.len() {
            if let Some(p) = literal_path(&toks[i + 1].text) {
                push_path(p, ctx, out, seen);
            }
        }
        i += 1;
    }
    // 2) 命令名 + 参数位
    let Some(first) = toks.first() else { return };
    if first.quoted {
        return;
    }
    let name = first.text.as_str();
    let cmd_word = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let args = &toks[1..];
    let non_opt = |t: &Token| !t.text.starts_with('-');
    if is_python_word(cmd_word) {
        // `python -c "脚本"`：-c 后的脚本串按 python 扫 open(…, 'w')
        if let Some(c) = args.iter().position(|t| t.text == "-c") {
            if let Some(script) = args.get(c + 1) {
                for p in python_written_script(&script.text) {
                    push_path(p, ctx, out, seen);
                }
            }
        }
        return;
    }
    match cmd_word {
        "cd" => {
            if let Some(t) = args.iter().find(|t| non_opt(t)) {
                ctx.cd(&t.text);
            } else {
                ctx.cur = None;
            }
        }
        "tee" => {
            for t in args.iter().filter(|t| non_opt(t)) {
                if let Some(p) = literal_path(&t.text) {
                    push_path(p, ctx, out, seen);
                }
            }
        }
        "cp" | "mv" | "install" => {
            // 最后一个非选项参数 = 目标；前面全是选项或源。
            // 源只要有一个不是字面路径（通配 / 变量），目标就不认——
            // 源不确定时目标可能是目录也可能是文件，宁漏勿错
            let plain: Vec<&Token> = args.iter().filter(|t| non_opt(t)).collect();
            if plain.len() >= 2 && plain.iter().all(|t| literal_path(&t.text).is_some()) {
                if let Some(p) = literal_path(&plain[plain.len() - 1].text) {
                    push_path(p, ctx, out, seen);
                }
            }
        }
        "touch" => {
            for t in args.iter().filter(|t| non_opt(t)) {
                if let Some(p) = literal_path(&t.text) {
                    push_path(p, ctx, out, seen);
                }
            }
        }
        "sed" | "perl" | "gawk" => {
            // 就地改：须有 -i 系选项；文件参数取最后一个非选项参数
            // （表达式位在前）
            let inplace = args.iter().any(|t| {
                t.text == "-i"
                    || (t.text.starts_with("-i") && t.text.len() > 2 && !t.text.starts_with("-in"))
            });
            if inplace {
                if let Some(last) = args.iter().rev().find(|t| non_opt(t)) {
                    if let Some(p) = literal_path(&last.text) {
                        push_path(p, ctx, out, seen);
                    }
                }
            }
        }
        _ => {}
    }
}

/// 候选 token 是否为可用的字面路径；是则返回路径文本。
/// 拒绝变量 / 通配 / `~` / 命令替换 / 花括号展开；必须带真扩展名。
pub(crate) fn literal_path(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.contains('$')
        || s.contains('*')
        || s.contains('?')
        || s.contains('`')
        || s.contains('{')
        || s.contains('}')
        || s.starts_with('~')
    {
        return None;
    }
    // 用户定稿 2026-12-21：文件必须有后缀名。只认末段真扩展名（`.xxx`，
    // xxx 为 1-8 位字母数字）——`/dev/null`、目录（`docs/notes`）、裸名、
    // 中文句子一律不认
    if !has_ext(s) {
        return None;
    }
    Some(s.to_string())
}

fn has_ext(s: &str) -> bool {
    let stem = s.rsplit(['/', '\\']).next().unwrap_or(s);
    match stem.rfind('.') {
        Some(i) if i > 0 => {
            let ext = &stem[i + 1..];
            !ext.is_empty() && ext.len() <= 8 && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        _ => false,
    }
}

/// 按管道 / `;` / `&&` / `||` 把一行切成简单命令段（连接符本身也是 token）。
fn split_pipeline(toks: &[Token]) -> Vec<Vec<Token>> {
    let mut segs = Vec::new();
    let mut cur: Vec<Token> = Vec::new();
    for t in toks {
        if !t.quoted && matches!(t.text.as_str(), "|" | ";" | "&&" | "||") {
            segs.push(std::mem::take(&mut cur));
        } else {
            cur.push(t.clone());
        }
    }
    segs.push(cur);
    segs.into_iter().filter(|s| !s.is_empty()).collect()
}

/// 一个 shell 词。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub text: String,
    /// 整体被引号包住（`"..."` / `'...'`）：不是重定向符、不是命令名
    pub quoted: bool,
}

/// 简化 shell 分词：遵守单/双引号与反斜杠；引号不配对返回 None。
/// `>>`、`&&`、`||`、`;`、`|`、`>`、`<` 作为独立 token；`2>`、`1>`、`2>>`
/// 融合成一个 token 由 scan_segment 按字节模式识别。
pub(crate) fn tokenize(line: &str) -> Option<Vec<Token>> {
    let mut toks: Vec<Token> = Vec::new();
    let mut cur = String::new();
    let mut cur_quoted = false;
    let mut has_cur = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    fn flush(cur: &mut String, cur_quoted: &mut bool, has_cur: &mut bool, toks: &mut Vec<Token>) {
        if *has_cur {
            toks.push(Token {
                text: std::mem::take(cur),
                quoted: *cur_quoted,
            });
            *cur_quoted = false;
            *has_cur = false;
        }
    }
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                cur_quoted = true;
                has_cur = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    cur.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return None; // 单引号未闭合
                }
                i += 1;
            }
            '"' => {
                cur_quoted = true;
                has_cur = true;
                i += 1;
                let mut closed = false;
                while i < chars.len() {
                    match chars[i] {
                        '"' => {
                            i += 1;
                            closed = true;
                            break;
                        }
                        '\\' if i + 1 < chars.len()
                            && matches!(chars[i + 1], '"' | '\\' | '$' | '`') =>
                        {
                            cur.push(chars[i + 1]);
                            i += 2;
                        }
                        _ => {
                            cur.push(chars[i]);
                            i += 1;
                        }
                    }
                }
                if !closed {
                    return None; // 双引号未闭合
                }
            }
            '\\' => {
                if i + 1 >= chars.len() {
                    return None; // 行尾反斜杠悬挂
                }
                // 非引号词里反斜杠只在后跟空白/引号/操作符时当转义；
                // 否则按字面保留（Windows 路径 `D:\tmp\x.md` 不能被吃掉）
                let next = chars[i + 1];
                if matches!(
                    next,
                    ' ' | '\t' | '\'' | '"' | '\\' | '|' | ';' | '>' | '<' | '&' | '$' | '`'
                ) {
                    has_cur = true;
                    cur.push(next);
                    i += 2;
                } else {
                    has_cur = true;
                    cur.push('\\');
                    i += 1;
                }
            }
            ' ' | '\t' => {
                flush(&mut cur, &mut cur_quoted, &mut has_cur, &mut toks);
                i += 1;
            }
            '|' | ';' | '>' | '&' | '<' => {
                flush(&mut cur, &mut cur_quoted, &mut has_cur, &mut toks);
                push_operator(&chars, &mut i, &mut toks);
            }
            _ => {
                has_cur = true;
                cur.push(c);
                i += 1;
            }
        }
    }
    flush(&mut cur, &mut cur_quoted, &mut has_cur, &mut toks);
    Some(toks)
}

/// 从 i 处读一个操作符 token（`>>` `>` `&&` `||` `|` `;` `<` `<<` `2>` `&>`）。
fn push_operator(chars: &[char], i: &mut usize, toks: &mut Vec<Token>) {
    let c = chars[*i];
    let next = chars.get(*i + 1).copied();
    let two = |a: char, b: char| c == a && next == Some(b);
    if two('<', '<') && chars.get(*i + 2) == Some(&'<') {
        // `<<<` here-string：不是 heredoc
        toks.push(Token {
            text: "<<<".into(),
            quoted: false,
        });
        *i += 3;
    } else if two('<', '<') && chars.get(*i + 2) == Some(&'-') {
        toks.push(Token {
            text: "<<-".into(),
            quoted: false,
        });
        *i += 3;
    } else if two('>', '>') {
        toks.push(Token {
            text: ">>".into(),
            quoted: false,
        });
        *i += 2;
    } else if two('&', '&') {
        toks.push(Token {
            text: "&&".into(),
            quoted: false,
        });
        *i += 2;
    } else if two('|', '|') {
        toks.push(Token {
            text: "||".into(),
            quoted: false,
        });
        *i += 2;
    } else if two('&', '>') {
        if chars.get(*i + 2) == Some(&'>') {
            toks.push(Token {
                text: "&>>".into(),
                quoted: false,
            });
            *i += 3;
        } else {
            toks.push(Token {
                text: "&>".into(),
                quoted: false,
            });
            *i += 2;
        }
    } else if two('<', '<') {
        toks.push(Token {
            text: "<<".into(),
            quoted: false,
        });
        *i += 2;
    } else {
        toks.push(Token {
            text: c.to_string(),
            quoted: false,
        });
        *i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(cmd: &str) -> Vec<String> {
        written_from_command(cmd, None)
    }

    /// clean() 在 Windows 出 `\`，期望按 `/` 写再归一
    fn exp(s: &str) -> String {
        s.replace('/', "\\")
    }
    fn exps(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| exp(s)).collect()
    }

    /// 带 cwd 的版本（验证 cd 跟踪）
    fn paths_in(cmd: &str, cwd: &str) -> Vec<String> {
        written_from_command(cmd, Some(std::path::Path::new(cwd)))
    }

    #[test]
    fn cd_tracked_for_relative_writes() {
        // 用户报障 2026-12-21：cd 进子目录再写相对路径，拼到会话根打不开
        let cwd = "D:/my_obsidian/gitee_vault/mynotes/20观宏知微";
        // 同行 cd && 写
        assert_eq!(
            paths_in("cd data && echo x > \"OpenRouter 用量.html\"", cwd),
            exps(&["D:/my_obsidian/gitee_vault/mynotes/20观宏知微/data/OpenRouter 用量.html"])
        );
        // 绝对 cd + python heredoc 内相对路径
        assert_eq!(
            paths_in(
                "cd \"D:/novels/主神系统\" && python << 'PYEOF'\nio.open('资料/x.md','w').write('')\nPYEOF",
                cwd
            ),
            exps(&["D:/novels/主神系统/资料/x.md"])
        );
        // cd 持续到后续行；.. 归一
        assert_eq!(
            paths_in("cd D:/a/b\ncd ../c\ntouch z.md\necho > w.md", cwd),
            exps(&["D:/a/c/z.md", "D:/a/c/w.md"])
        );
        // cd 之前的相对写入按会话 cwd 拼，之后的按 cd 目录拼
        assert_eq!(
            paths_in("echo > before.md\ncd sub\necho > after.md", cwd),
            exps(&[
                "D:/my_obsidian/gitee_vault/mynotes/20观宏知微/before.md",
                "D:/my_obsidian/gitee_vault/mynotes/20观宏知微/sub/after.md",
            ])
        );
        // cd ~ / cd 不带参 / cd $HOME：解不出，回退到 cwd
        assert_eq!(
            paths_in("cd D:/a\ncd ~\necho > h.md\ncd\necho > n.md", cwd),
            exps(&[
                "D:/my_obsidian/gitee_vault/mynotes/20观宏知微/h.md",
                "D:/my_obsidian/gitee_vault/mynotes/20观宏知微/n.md",
            ])
        );
        // 没 cwd 也没 cd：相对路径原样
        assert_eq!(paths("echo > x.md"), vec!["x.md"]);
        // 没 cwd 但 cd 到绝对目录：仍能拼
        assert_eq!(paths("cd D:/a && echo > x.md"), exps(&["D:/a/x.md"]));
    }

    /// 2026-12-27 报障：git-bash/WSL 挂载式路径（/d/x）在 Windows 上判非
    /// 绝对，join 会保留盘符替换其余部分产出 `D:\d\x`。cd 目标与写入
    /// 目标都要先转盘符。
    #[test]
    fn unix_mount_paths_converted() {
        if !cfg!(windows) {
            return;
        }
        let cwd = "D:/ai_workspace/pi-flash";
        // 挂载式 cd 目标 + 相对写入：落在转出的目录里
        assert_eq!(
            paths_in(
                "cd /d/ai_workspace/pi-flash/tmp && echo x > home_wait.png",
                cwd
            ),
            exps(&["D:/ai_workspace/pi-flash/tmp/home_wait.png"])
        );
        // 挂载式写入目标：绝对直传不 join
        assert_eq!(
            paths_in("echo x > /d/proj/tmp/a.png", cwd),
            exps(&["D:/proj/tmp/a.png"])
        );
        // WSL 形态
        assert_eq!(
            paths_in("touch /mnt/d/proj/b.md", cwd),
            exps(&["D:/proj/b.md"])
        );
        // 非挂载形态（多字母首段）不转，维持有根无盘符语义
        assert_eq!(paths_in("touch /tmp/c.md", cwd), exps(&["D:/tmp/c.md"]));
    }

    #[test]
    fn redirect_targets() {
        assert_eq!(paths("echo hi > out.txt"), vec!["out.txt"]);
        assert_eq!(paths("echo hi >> log/a.log"), vec!["log/a.log"]);
        assert_eq!(paths("cmd &> all.log"), vec!["all.log"]);
        assert_eq!(paths("cmd 2> err.log"), vec!["err.log"]);
        assert_eq!(paths("cmd 2>> err.log"), vec!["err.log"]);
    }

    #[test]
    fn tee_and_copy() {
        assert_eq!(paths("ls | tee listing.txt"), vec!["listing.txt"]);
        assert_eq!(paths("ls | tee -a listing.txt"), vec!["listing.txt"]);
        assert_eq!(paths("cp a.md docs/b.md"), vec!["docs/b.md"]);
        assert_eq!(paths("mv old.md new.md"), vec!["new.md"]);
        // 目录目标（无分隔符无扩展名）：不认，用户要的是文件
        assert!(paths("cp -r src docs").is_empty());
    }

    #[test]
    fn create_and_inplace() {
        assert_eq!(paths("touch x.md y.md"), vec!["x.md", "y.md"]);
        // 目录没后缀：不认
        assert!(paths("mkdir -p docs/notes").is_empty());
        assert!(paths("cp a.md docs/").is_empty());
        assert_eq!(paths("sed -i 's/a/b/' f.md"), vec!["f.md"]);
        assert_eq!(paths("sed -i.bak 's/a/b/' f.md"), vec!["f.md"]);
        // 无 -i：不是写
        assert!(paths("sed 's/a/b/' f.md").is_empty());
    }

    #[test]
    fn multiple_segments_and_dedup() {
        assert_eq!(
            paths("echo a > x.md; cp x.md y.md && touch z.md"),
            vec!["x.md", "y.md", "z.md"]
        );
        assert_eq!(paths("echo a > x.md && cat x.md >> x.md"), vec!["x.md"]);
    }

    #[test]
    fn rejects_expansions_and_variables() {
        assert!(paths("echo a > $HOME/x.md").is_empty());
        assert!(paths("echo a > ~/x.md").is_empty());
        assert!(paths("cp a.md $(pwd)/b.md").is_empty());
        assert!(paths("echo a > {x,y}.md").is_empty());
        assert!(paths("cp src/*.md docs").is_empty());
    }

    #[test]
    fn ignores_reads_and_non_writes() {
        assert!(paths("cat a.md").is_empty());
        assert!(paths("ls docs").is_empty());
        assert!(paths("rm -f x.md").is_empty());
        assert!(paths("git commit -m 'feat: add a.md'").is_empty());
        assert!(paths("grep -n foo bar.md").is_empty());
        // 比较符 / 标准输入重定向不是写
        assert!(paths("sort < in.md").is_empty());
    }

    #[test]
    fn quoted_redirect_is_literal() {
        assert!(paths("git commit -m 'wrote > fake.md'").is_empty());
        assert!(paths("\"echo \"").is_empty());
    }

    #[test]
    fn heredoc_body_not_parsed() {
        // heredoc 起始行与正文：正文是 python，不是 shell 语法
        let cmd = "cd \"D:/my_obsidian/novels\" && python << 'PYEOF'\nimport io\np='资料/x.md'\nt=io.open(p,e)\nPYEOF";
        assert!(paths(cmd).is_empty());
    }

    #[test]
    fn heredoc_markdown_blockquote_not_redirect() {
        // 用户报障 2026-12-21 原始形态：python heredoc 里的 markdown 正文，
        // 行首 `>` 是引用块不是重定向，`[核心蜕变/结果]。` 里的 `/` 也不是路径；
        // 但 io.open('设定/故事核.md','w') 是真写，要抓到（且只抓到它）
        let cmd = r#"cd "D:/novels" && python << 'PYEOF'
ren = {'设定/故事线.md':'设定/故事主线.md'}
io.open('设定/故事核.md','w').write('''# 故事核

> 状态：drafting（骨架已按一句话模板预填，待用户拍板后 done）
> 模板：[主角身份]，因[核心契机/困境]，最终实现[核心蜕变/结果]。

| 四段：①基础定位 | ②待定项 |
''')
PYEOF"#;
        assert_eq!(paths(cmd), exps(&["D:/novels/设定/故事核.md"]));
    }

    #[test]
    fn python_heredoc_open_variable_assignment() {
        // 用户报障 2026-12-21（天使帝国归档）：路径在变量里，同脚本简单赋值
        let cmd = r#"cd "D:/novels" && python << 'PYEOF'
import io
p='资料/天使帝国/各代故事背景.md'
t=io.open(p,encoding='utf-8').read()
o='## 五、对本书的可借结构（速查）'
n='## 五、对本书的可借结构（速查）\n\n'
assert o in t; t=t.replace(o,n,1)
io.open(p,'w',encoding='utf-8').write(t)
print('ok')
PYEOF"#;
        assert_eq!(
            paths(cmd),
            exps(&["D:/novels/资料/天使帝国/各代故事背景.md"])
        );
    }

    #[test]
    fn python_heredoc_read_only_not_written() {
        // 只读 open / 没写模式 / 模式是变量：不认
        let cmd = r#"python3 << 'EOF'
import io
t=io.open('a.md',encoding='utf-8').read()
u=open('b.md')
m='r'
v=open('c.md',m)
open('d.md','rb')
EOF"#;
        assert!(paths(cmd).is_empty());
    }

    #[test]
    fn python_heredoc_variants() {
        // with / r 前缀 Windows 路径 / a x w+ 模式 / 多行字符串里不误判
        let cmd = r#"python << 'EOF'
with open(r"D:\tmp\x.md", "w") as f:
    f.write('''open('假.md','w')''')
open('a.md','a').write('x')
open('b.md','x')
open('c.md','w+',encoding='utf-8')
EOF"#;
        assert_eq!(paths(cmd), vec!["D:\\tmp\\x.md", "a.md", "b.md", "c.md"]);
        // python3.11 / py / 绝对路径都算 python；os.walk join 出来的不认
        let cmd2 = r#"/usr/bin/python3.11 << 'EOF'
import os
for r,_,fs in os.walk('.'):
    for x in fs:
        fp=os.path.join(r,x)
        io.open(fp,'w').write('')
EOF"#;
        assert!(paths(cmd2).is_empty());
    }

    #[test]
    fn multiline_quoted_script_not_shell() {
        // 用户报障 2026-12-21（会话 01a26ed0 row 2038）：node -e "…" 多行 JS，
        // 箭头函数 .map(x=>x.text) 的 > 被当重定向，chips 挂出 x.text
        let cmd = "cd D:/x && node -e \"\nconst a=(m.content||[]).filter(x=>x.type==='text').map(x=>x.text).join('');\nconsole.log(a > b);\n\"";
        assert!(paths(cmd).is_empty());
        // python -c 多行：串内按 python 扫；闭合后同行剩余照常当 shell
        let cmd2 =
            "python -c \"\nimport io\nio.open('a.md','w').write('x')\n\" && echo done > log.txt\n";
        assert_eq!(paths(cmd2), vec!["a.md", "log.txt"]);
        let cmd3 = "node -e \"console.log(1\n> 2)\" > out.md";
        assert_eq!(paths(cmd3), vec!["out.md"]);
        // 单引号跨行同理；未闭合（流式截断）也吞到尾不误判
        assert!(paths("node -e 'x=>x.text\n.y'").is_empty());
        assert!(paths("node -e \"x=>x.text\n.y").is_empty());
    }

    #[test]
    fn python_dash_c_and_non_python_heredoc() {
        // python -c "脚本"：脚本体按 python 扫
        assert_eq!(
            paths("python3 -c \"import io; io.open('a.md','w').write('x')\""),
            vec!["a.md"]
        );
        // cat / node heredoc 正文不当 python
        assert_eq!(
            paths("cat << 'EOF' > out.md\nio.open('x.md','w')\nEOF"),
            vec!["out.md"]
        );
        assert!(paths("node << 'EOF'\nfs.open('y.md','w')\nEOF").is_empty());
        // 赋值是 == / != / 拼接 / .strip() 的不当路径
        assert!(paths("python << 'EOF'\np == 'a.md'\nopen(p,'w')\nEOF").is_empty());
        assert!(paths("python << 'EOF'\np != 'a.md'\nopen(p,'w')\nEOF").is_empty());
        assert!(paths("python << 'EOF'\np = 'a' + x\nopen(p,'w')\nEOF").is_empty());
        // 同名多次赋值取最后一次
        assert_eq!(
            paths("python << 'EOF'\np = 'old.md'\np = 'new.md'\nopen(p,'w')\nEOF"),
            vec!["new.md"]
        );
    }

    #[test]
    fn heredoc_end_resumes_scanning() {
        // 定界符之后的写入照常抓；heredoc 起始行自身的重定向也抓
        let cmd = "cat << 'EOF' > out.md\nbody > fake.md\nEOF\necho x > after.md";
        assert_eq!(paths(cmd), vec!["out.md", "after.md"]);
        // 管道形式：cat << EOF | tee file.md
        let cmd2 = "cat << 'EOF' | tee piped.md\n> not a redirect\nEOF";
        assert_eq!(paths(cmd2), vec!["piped.md"]);
    }

    #[test]
    fn heredoc_variants() {
        // <<- 剥 tab 定界；<<EOF 紧贴；<<< here-string 不算 heredoc
        assert_eq!(
            paths("cat <<- 'EOF' > a.md\n\t> x\n\tEOF\necho > b.md"),
            vec!["a.md", "b.md"]
        );
        assert_eq!(
            paths("cat <<EOF > c.md\n> x\nEOF\necho > d.md"),
            vec!["c.md", "d.md"]
        );
        assert_eq!(paths("cat <<< \"text\" > e.md"), vec!["e.md"]);
        // 引号里的 << 不是 heredoc：后续行照常扫
        assert_eq!(
            paths("echo \"a << b\" > f.md\necho > g.md"),
            vec!["f.md", "g.md"]
        );
    }

    #[test]
    fn multiline_cd_then_literal_write() {
        // 用户报障场景：cd 进目录后用相对路径写文件
        assert_eq!(paths("cd docs && echo hi > notes/a.md"), vec!["notes/a.md"]);
    }

    #[test]
    fn bash_tool_args_entry() {
        let args = serde_json::json!({ "command": "echo a > out.md" }).to_string();
        assert_eq!(bash_written_paths("bash", &args, None), vec!["out.md"]);
        // 非 bash 工具：不解析
        assert!(bash_written_paths("write", &args, None).is_empty());
        // 无 command：空
        assert!(bash_written_paths("bash", "{}", None).is_empty());
        // 坏 JSON：空
        assert!(bash_written_paths("bash", "not json", None).is_empty());
    }

    #[test]
    fn dev_null_and_no_ext_rejected() {
        // 用户报障 2026-12-21：2>/dev/null 截 basename 成「null」挂上 chips
        assert!(paths("cmd 2>/dev/null").is_empty());
        assert!(paths("cmd > /dev/null 2>&1").is_empty());
        assert!(paths("cmd 2>NUL").is_empty());
        // 同一行里黑洞与真文件并存：只留真文件
        assert_eq!(paths("cmd > out.md 2>/dev/null"), vec!["out.md"]);
        // 没后缀的一律不认
        assert!(paths("cp a.md docs").is_empty());
        assert!(paths("echo x > Makefile").is_empty());
    }

    #[test]
    fn unclosed_quote_drops_line() {
        assert!(paths("echo 'unclosed > x.md").is_empty());
    }

    #[test]
    fn backslash_path_and_windows_drive() {
        assert_eq!(paths("echo a > D:\\tmp\\x.md"), vec!["D:\\tmp\\x.md"]);
        assert_eq!(paths("cp a.md D:/p/b.md"), vec!["D:/p/b.md"]);
    }
}
