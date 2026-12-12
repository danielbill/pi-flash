//! 脚本任务产出行兜底：脚本源码静态摘取「写文件」候选路径（046）。
//!
//! 脚本目录不是 git 仓库时，git 快照对拍无从谈起；脚本输出又可以落任何
//! 目录（扫目录无意义）——唯一的纯观察手段 = **扫脚本文件本身**：摘源码
//! 里写文件模式串中的路径字面量，运行结束按「存在 + mtime 在运行窗口内」
//! 验证后才进产出行。
//!
//! 启发式边界（有意为之，注释即契约）：
//! - **漏报**：变量拼接/模板路径（`$outDir + name`、`f"out_{date}.csv"`、
//!   含 `{}`/`%`/`$(` 的字面量）摘不出真路径，一律跳过；
//! - **误报**：脚本里写死的日志/缓存路径确实被写过，会进产出行——
//!   「真写了但语义上不算产出」无法静态区分；
//! - 只扫脚本文件自身，脚本再调用的其他脚本不递归。
//!
//! 精度取舍 2026-12-12 二次拍板：脚本任务**统一**走静态摘取 + 窗口验证
//! ——git status 对拍同日已弃：输出可脱离脚本目录、脚本没有 cwd 概念，
//! cwd 子树对拍覆盖不了真实输出面。

/// 按扩展名分族的写文件标记（行级扫描，够用的启发式）。
fn write_markers(ext: &str) -> &'static [&'static str] {
    match ext {
        "py" => &[
            "write_text",
            "write_bytes",
            "to_csv",
            "to_excel",
            "to_json",
            "to_parquet",
            "to_pickle",
            "savefig",
            "savetxt",
            "open(",
        ],
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" => &[
            "writeFile",
            "writeFileSync",
            "appendFile",
            "createWriteStream",
        ],
        "ps1" | "psm1" => &[
            "Out-File",
            "Set-Content",
            "Add-Content",
            "Export-Csv",
            "Export-Clixml",
            "Export-Excel",
            "New-Item",
            "Copy-Item",
            "Move-Item",
            ">",
        ],
        "bat" | "cmd" | "sh" | "bash" => &[">"],
        _ => &[],
    }
}

/// 从脚本源码摘出「写文件」候选路径（出现顺序，去重，未解析的原始字面量）。
/// ext = 脚本扩展名（无标记族直接返回空，静默兜底不产出）。
pub(crate) fn scan_candidate_paths(ext: &str, source: &str) -> Vec<String> {
    let markers = write_markers(ext);
    if markers.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for raw in source.lines() {
        let line = raw.trim();
        if !markers.iter().any(|m| line.contains(m)) {
            continue;
        }
        // 引号字面量（各语言通用；py open( 行再验 w/a 模式）
        for lit in quoted_literals(line) {
            if !path_like(&lit) {
                continue;
            }
            if ext == "py" && line.contains("open(") && !py_write_mode(line) {
                continue;
            }
            if !out.contains(&lit) {
                out.push(lit);
            }
        }
        // 重定向裸词：`echo hi > out.txt` / `cmd /c x 2> nul`
        for tok in redirect_tokens(line) {
            if !out.contains(&tok) {
                out.push(tok);
            }
        }
    }
    out
}

/// 行内引号字面量提取（"…" / '…'，不处理转义——启发式，够了）。
fn quoted_literals(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for q in ['"', '\''] {
        let mut rest = line;
        while let Some(i) = rest.find(q) {
            let after = &rest[i + 1..];
            match after.find(q) {
                Some(j) => {
                    out.push(after[..j].to_string());
                    rest = &after[j + 1..];
                }
                None => break,
            }
        }
    }
    out
}

/// 字面量像不像「值得验证的路径」：排除模式串/URL/模式旗标/纯编码词。
fn path_like(lit: &str) -> bool {
    if lit.is_empty() {
        return false;
    }
    // 模板/变量拼接摘不出真路径（有意漏报）
    if lit.contains('{') || lit.contains('%') || lit.contains("$(") || lit.contains("${") {
        return false;
    }
    if lit.contains("://") {
        return false;
    }
    // 模式旗标 / 编码词 / 裸数字
    let l = lit.to_lowercase();
    if l.len() <= 6
        && matches!(
            l.as_str(),
            "w" | "a"
                | "r"
                | "wb"
                | "ab"
                | "w+"
                | "a+"
                | "r+"
                | "rb"
                | "utf8"
                | "utf-8"
                | "utf-16"
                | "ascii"
                | "gbk"
                | "cp936"
                | "utf8-sig"
                | "encoding"
                | "newline"
                | "index"
                | "true"
                | "false"
                | "nul"
        )
    {
        return false;
    }
    if lit.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    // 形似路径：带分隔符，或带 1-6 位扩展名尾巴
    lit.contains('/')
        || lit.contains('\\')
        || lit.rsplit('.').next().is_some_and(|e| {
            !e.is_empty() && e.len() <= 6 && e.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

/// py `open(` 行是否带写模式（w/a/加号变体，双引号单引号都认）。
fn py_write_mode(line: &str) -> bool {
    const MODES: [&str; 8] = [
        ",\"w", ",'w", "\"w\"", "'w'", "\"a\"", "'a'", "\"x\"", "'x'",
    ];
    MODES.iter().any(|m| line.contains(m))
}

/// 行内重定向目标裸词（`> file` / `>> file`；fd 重定向 `2>` 跳过——
/// stderr 倾倒不算产出；nul 等 DOS 设备词由 path_like 之外再挡一道）。
fn redirect_tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'>' {
            // `2>` / `&>`：fd 重定向，跳过
            let prev_digit = i > 0 && b[i - 1].is_ascii_digit();
            let append = i + 1 < b.len() && b[i + 1] == b'>';
            let start = if append { i + 2 } else { i + 1 };
            let mut j = start;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            let mut k = j;
            while k < b.len() && !matches!(b[k], b' ' | b'\t' | b'"' | b'\'') {
                k += 1;
            }
            if !prev_digit && k > j {
                let tok = line[j..k].to_string();
                const DEVICES: [&str; 10] = [
                    "nul",
                    "con",
                    "prn",
                    "aux",
                    "lpt1",
                    "com1",
                    "null",
                    "/dev/null",
                    "nul:",
                    "$null",
                ];
                if !DEVICES.contains(&tok.to_lowercase().as_str()) {
                    out.push(tok);
                }
            }
            i = if append { start } else { i + 1 };
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_extracts_write_sync_literals() {
        let src = "const fs = require('fs');\nfs.writeFileSync(\"reports/daily.csv\", data);\nfs.readFileSync(\"in.csv\");\n";
        assert_eq!(scan_candidate_paths("js", src), vec!["reports/daily.csv"]);
    }

    #[test]
    fn py_requires_write_mode_for_open() {
        let src = "with open(\"out/daily.csv\", \"w\") as f:\n    f.write(x)\nopen(\"in.csv\")\ndf.to_csv(\"out/t.csv\")\nwith open(f\"o_{d}.csv\", \"w\") as f:\n    pass\n";
        // open( 行带 "w" 才算；f-string 模板跳过；to_csv 字面量直取
        assert_eq!(
            scan_candidate_paths("py", src),
            vec!["out/daily.csv", "out/t.csv"]
        );
    }

    #[test]
    fn bat_redirect_tokens() {
        let src = "@echo off\r\necho hi > out.txt\r\necho x 2> err.txt\r\necho y > nul\r\n";
        assert_eq!(scan_candidate_paths("bat", src), vec!["out.txt"]);
    }

    #[test]
    fn ps1_captures_export_and_redirect() {
        let src = "Get-Process | Export-Csv \"C:\\out\\p.csv\"\necho z > C:\\out\\a.txt\n";
        assert_eq!(
            scan_candidate_paths("ps1", src),
            vec!["C:\\out\\p.csv", "C:\\out\\a.txt"]
        );
    }

    #[test]
    fn unknown_ext_is_silent() {
        assert!(scan_candidate_paths("txt", "anything > here").is_empty());
    }

    #[test]
    fn urls_and_templates_are_skipped() {
        let src = "fs.writeFileSync(\"http://x/a\", b);\nfs.writeFileSync(\"out_{d}.csv\", b);\nfs.writeFileSync(\"D:/real/ok.txt\", b);\n";
        assert_eq!(scan_candidate_paths("js", src), vec!["D:/real/ok.txt"]);
    }
}
