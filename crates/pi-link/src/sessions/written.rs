//! 会话 JSONL 内「写文件工具调用」路径摘取（046 任务产出行后处理）。
//!
//! 定时任务（agent 类）结算时摘出该次运行改动的文件清单写进运行台账，
//! 日志行下增产出行供用户直接点开。摘取口径与会话内轮末 chips
//! （app 侧 turn_written_files，pi-web TurnWrittenFiles parity）对齐：
//! **以成功的 write/edit 族工具调用为准，绝不扫回复文本**。
//!
//! - 叶链读取：复用 [`super::read::read_leaf_messages`]——重试/分支后只有
//!   叶链上的调用是最终生效的；
//! - 结果过滤：toolCall 必须有对应 toolResult 且 `isError == false`（调用
//!   报错=没写进去；无结果=轮被截断，不假设已落盘）；
//! - 相对路径按会话头 `cwd`（type=session 首行）解析；cwd 缺失时只保留
//!   绝对路径（与 app 侧轮末 chips 同口径）。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// 叶链消息读取上限（任务会话 = 单指令单轮，远小于此）。
const MAX_MESSAGES: usize = 10_000;

/// 一次摘取结果：会话 cwd + 有序去重后的文件路径（相对路径已按 cwd join；
/// 分隔符归一在 app 侧做，这里保持工具参数原形）。
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SessionWritten {
    /// 会话头 cwd（缺失 = 老格式/损坏文件）。
    pub cwd: Option<String>,
    /// 写文件工具涉及的路径，出现顺序去重。
    pub files: Vec<String>,
}

/// 从会话 JSONL 摘出「写文件工具调用」涉及的文件路径。
/// 文件缺失/损坏返回空结果，不报错（结算路径容错：没摘到就不增产出行）。
pub fn session_written_files(path: &Path) -> SessionWritten {
    let mut out = SessionWritten::default();
    let Ok(file) = std::fs::File::open(path) else {
        return out;
    };
    // 会话头 = 首行（type=session，带 cwd）；读丢/缺 cwd 按 None 走
    let mut reader = std::io::BufReader::new(file);
    let mut first = String::new();
    use std::io::BufRead as _;
    if matches!(reader.read_line(&mut first), Ok(n) if n > 0) {
        if let Ok(v) = crate::json::parse_value(first.trim_end()) {
            if v["type"].as_str() == Some("session") {
                out.cwd = v["cwd"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
            }
        }
    }
    let cwd = out.cwd.as_deref().map(PathBuf::from);

    let msgs = super::read::read_leaf_messages(path, MAX_MESSAGES);
    // toolCallId → 是否报错（toolResult 条目回报；同 id 重复以后到为准）
    let mut errored: HashMap<String, bool> = HashMap::new();
    for m in &msgs {
        let msg = &m["message"];
        if msg["role"].as_str() == Some("toolResult") {
            if let Some(id) = msg["toolCallId"].as_str() {
                errored.insert(id.to_string(), msg["isError"].as_bool().unwrap_or(true));
            }
        }
    }
    let mut seen = HashSet::new();
    for m in &msgs {
        let Some(blocks) = m["message"]["content"].as_array() else {
            continue;
        };
        for b in blocks {
            // 持久化形制 type=toolCall；wire 兼容 toolcall（blocks.rs 同宽容）
            if !matches!(b["type"].as_str(), Some("toolCall") | Some("toolcall")) {
                continue;
            }
            if !is_file_writing_tool(b["name"].as_str().unwrap_or("")) {
                continue;
            }
            let id = b["id"].as_str().unwrap_or("");
            match errored.get(id) {
                Some(false) => {}
                // 报错 / 无结果（轮截断）都不算落盘
                _ => continue,
            }
            let Some(raw) = tool_path(&b["arguments"]) else {
                continue;
            };
            let p = Path::new(&raw);
            let resolved = if p.is_absolute() {
                raw
            } else {
                match &cwd {
                    Some(c) => {
                        // 逐组件 join：`Path::join("sub/c.txt")` 在 Windows 上
                        // 只接一层、内嵌分隔符保持原样 → `D:\proj\sub/c.txt`
                        // 混血。按 components 展开接成纯净路径。
                        let mut r = c.clone();
                        for comp in p.components() {
                            r.push(comp);
                        }
                        r.to_string_lossy().to_string()
                    }
                    // cwd 缺失 + 相对路径无处解析（app 侧轮末 chips 同口径）
                    None => continue,
                }
            };
            if seen.insert(resolved.clone()) {
                out.files.push(resolved);
            }
        }
    }
    out
}

/// 工具参数里的目标路径：`path` 优先，兼容 `file_path`（pi-web 同款）。
fn tool_path(args: &Value) -> Option<String> {
    if !args.is_object() {
        return None;
    }
    args["path"]
        .as_str()
        .or_else(|| args["file_path"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 写文件族工具名（app 侧 session/diff 三判定器的镜像：write / edit /
/// apply_patch 三族；任务会话走 pi 内核工具，实际只会命中 write/edit）。
fn is_file_writing_tool(name: &str) -> bool {
    let n = name.to_lowercase();
    // write 族（diff_view.rs is_write_tool_name）
    n == "write"
        || n.starts_with("write_")
        || n.ends_with(".write")
        || n.ends_with("_write")
        // edit 族（diff/applypatch.rs is_edit_tool_name）
        || n == "edit"
        || n.starts_with("edit_")
        || n.ends_with(".edit")
        || n.ends_with("_edit")
        || n.contains("str_replace")
        || n.contains("replace_editor")
        // apply_patch 族（diff/applypatch.rs is_apply_patch_tool_name）
        || n == "apply_patch"
        || n.starts_with("apply_patch_")
        || n.ends_with(".apply_patch")
        || n.ends_with("_apply_patch")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 线性会话 JSONL：session 头 + 写/错/写 三调用 + 各自 toolResult。
    fn write_session(dir: &Path, cwd: &str) -> PathBuf {
        let p = dir.join("s.jsonl");
        let mut s = String::new();
        let line = |v: Value| format!("{}\n", serde_json::to_string(&v).unwrap());
        s.push_str(&line(json!({
            "type": "session", "id": "s0", "cwd": cwd, "version": "0.x",
            "timestamp": "2026-12-07T00:00:00Z"
        })));
        let msg = |id: &str, parent: &str, msg: Value| {
            json!({"type": "message", "id": id, "parentId": parent,
                   "timestamp": "2026-12-07T00:00:01Z", "message": msg})
        };
        s.push_str(&line(msg("m1", "", json!({"role": "assistant", "content": [
            {"type": "toolCall", "id": "c1", "name": "write", "arguments": {"path": "a.txt", "content": "x"}},
        ]}))));
        s.push_str(&line(msg(
            "m2",
            "m1",
            json!({"role": "toolResult", "toolCallId": "c1",
            "toolName": "write", "isError": false, "content": "ok", "timestamp": ""}),
        )));
        s.push_str(&line(msg("m3", "m2", json!({"role": "assistant", "content": [
            {"type": "toolCall", "id": "c2", "name": "edit", "arguments": {"path": "b.txt", "edits": []}},
        ]}))));
        s.push_str(&line(msg(
            "m4",
            "m3",
            json!({"role": "toolResult", "toolCallId": "c2",
            "toolName": "edit", "isError": true, "content": "boom", "timestamp": ""}),
        )));
        s.push_str(&line(msg("m5", "m4", json!({"role": "assistant", "content": [
            {"type": "toolCall", "id": "c3", "name": "write", "arguments": {"path": "sub/c.txt", "content": "y"}},
        ]}))));
        s.push_str(&line(msg(
            "m6",
            "m5",
            json!({"role": "toolResult", "toolCallId": "c3",
            "toolName": "write", "isError": false, "content": "ok", "timestamp": ""}),
        )));
        // 噪声：read 调用不该进清单
        s.push_str(&line(msg(
            "m7",
            "m6",
            json!({"role": "assistant", "content": [
                {"type": "toolCall", "id": "c4", "name": "read", "arguments": {"path": "d.txt"}},
            ]}),
        )));
        s.push_str(&line(msg(
            "m8",
            "m7",
            json!({"role": "toolResult", "toolCallId": "c4",
            "toolName": "read", "isError": false, "content": "ok", "timestamp": ""}),
        )));
        std::fs::write(&p, s).unwrap();
        p
    }

    #[test]
    fn extracts_successful_writes_only() {
        let tmp = std::env::temp_dir().join(format!("pfl-written-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let p = write_session(&tmp, "D:\\proj");
        let w = session_written_files(&p);
        assert_eq!(w.cwd.as_deref(), Some("D:\\proj"));
        // 报错的 edit 不算；read 不算；相对路径按 cwd join
        assert_eq!(w.files, vec!["D:\\proj\\a.txt", "D:\\proj\\sub\\c.txt"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn missing_file_is_empty_not_panic() {
        let w = session_written_files(Path::new("Z:\\no\\such\\file.jsonl"));
        assert_eq!(w, SessionWritten::default());
    }

    #[test]
    fn no_result_call_is_skipped() {
        let tmp = std::env::temp_dir().join(format!("pfl-written2-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let p = tmp.join("t.jsonl");
        let line = |v: Value| format!("{}\n", serde_json::to_string(&v).unwrap());
        let mut s = String::new();
        s.push_str(&line(
            json!({"type": "session", "id": "s", "cwd": "C:\\w", "version": "0"}),
        ));
        // write 调用无 toolResult（轮截断）→ 不算
        s.push_str(&line(json!({"type": "message", "id": "m1", "parentId": "",
            "timestamp": "t", "message": {"role": "assistant", "content": [
            {"type": "toolCall", "id": "c1", "name": "write", "arguments": {"path": "x.txt", "content": "?"}}]}})));
        std::fs::write(&p, s).unwrap();
        let w = session_written_files(&p);
        assert!(w.files.is_empty(), "无结果的调用不该进清单: {:?}", w.files);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
