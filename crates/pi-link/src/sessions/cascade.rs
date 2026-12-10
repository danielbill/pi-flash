//! 主会话删除的级联目标收集（052 的手动删除侧配套）。
//!
//! 为什么要收集而不是落台账：子代理委派事实的持久化已随 pi-flash-9eck
//! 移除（per-message descriptor append 曾把父会话撑到 209MB），父会话里
//! 子会话文件的引用只剩**散落在 transcript 行内**的三种形状——
//! 1. `subagent` 派发调用块的 `details.session_file`（直调 toolResult）；
//! 2. `subagent-settled` custom entry 的 `data.session_file`（后台结算）；
//! 3. `subagent-completion` custom message 的 `details.session_file`
//!    （重开补写的孤儿终态；顺带正文 resume 提示里也有，走字段抽取无妨）。
//!
//! 1/3 在 app 内存消息里可见，2 只活在原始 jsonl（custom entry 不进
//! get_messages 快照）——所以统一按**原始文件行级扫**，谁也不漏。
//!
//! 安全口径：收集值必须归一后落在 sessions root 下且是 `.jsonl`，否则
//! 丢弃——transcript 内容半数来自模型/工具输出，字段名被注入任意路径
//! 时绝不跟删。

use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::info::{canonical_session_path_in, sessions_root};
use crate::paths::{agent_task_ledger_path, agent_task_output_dir};

/// 生产入口：限定在默认 sessions root 下（见 [`collect_in_root`]）。
pub fn collect_subagent_session_files(main: &Path) -> Vec<PathBuf> {
    match sessions_root() {
        Some(root) => collect_in_root(&root, main),
        None => Vec::new(),
    }
}

/// 从主会话 transcript 收集其子代理子会话文件（去重、归一、root 限定）。
///
/// 只做读与判定，不删除——回收站搬运与台账摘除归调用方（主线程不 IO
/// 纪律的例外点：手动删除本来就是用户点过确认的单次操作，逐行 substring
/// 预筛后仅引用行需要 parse，几 MB 会话也在 10ms 量级）。root 参数化是
/// 为测试注入临时根（生产走 [`collect_subagent_session_files`]）。
pub(super) fn collect_in_root(root: &Path, main: &Path) -> Vec<PathBuf> {
    let main_canon = canonical_session_path_in(root, main);
    let Ok(f) = std::fs::File::open(&main_canon) else {
        return Vec::new();
    };
    let mut hits = BTreeSet::new();
    for line in BufReader::new(f).lines() {
        let Ok(line) = line else { continue };
        // 预筛：绝大多数行不含该字段名，一次 substring 就否决
        if !line.contains("\"session_file\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let mut raw = Vec::new();
        walk_session_files(&v, &mut raw);
        for s in raw {
            let p = PathBuf::from(s);
            // 归一（组目录/大小写 on-disk 形态）后再做 root/jsonl 限定
            let p = canonical_session_path_in(root, &p);
            if p == main_canon {
                continue;
            }
            if p.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            if !p.starts_with(root) {
                continue;
            }
            hits.insert(p);
        }
    }
    hits.into_iter().collect()
}

/// 会话旁的脚本任务产物（095-1）：台账 `…/<主名>.tasks.jsonl` + 输出目录
/// `…/<主名>.tasks/`，只返回磁盘上存在的。子代理子会话同样可能跑脚本任务
/// （产物落在子会话旁），所以级联删除要对主会话和每个子会话都调本函数。
/// 扩展侧 append-only 从不删，这里是唯一的清理入口。
pub fn session_artifact_files(session: &Path) -> Vec<PathBuf> {
    [
        agent_task_ledger_path(session),
        agent_task_output_dir(session),
    ]
    .into_iter()
    .filter(|p| p.exists())
    .collect()
}

/// 级联删除全清单（052 手动删除 / 自动清理共用的单一真相源）。
///
/// `sessions` = 主会话（归一，首位）+ 引用得到的子代理子会话；
/// `artifacts` = 上述每个会话旁存在的脚本任务台账/输出目录（095-1）。
/// 只做收集与判定，不做删除——trash 搬运与台账摘除归调用方。
pub struct CascadeTargets {
    /// 主会话在前（调用方先删主文件，再搬其余）
    pub sessions: Vec<PathBuf>,
    /// 脚本任务产物（无产物为空）
    pub artifacts: Vec<PathBuf>,
}

/// 生产入口：限定在默认 sessions root 下（见 [`cascade_delete_targets_in`]）。
pub fn cascade_delete_targets(main: &Path) -> CascadeTargets {
    match sessions_root() {
        Some(root) => cascade_delete_targets_in(&root, main),
        None => CascadeTargets {
            sessions: Vec::new(),
            artifacts: Vec::new(),
        },
    }
}

/// root 参数化变体（测试注入临时根；auto_clean 已持有 root 时也直呼本函数
/// 免去二次解析）。主文件不存在 → 空清单（删除竞态容忍）。
pub(super) fn cascade_delete_targets_in(root: &Path, main: &Path) -> CascadeTargets {
    let main_canon = canonical_session_path_in(root, main);
    if !main_canon.is_file() {
        return CascadeTargets {
            sessions: Vec::new(),
            artifacts: Vec::new(),
        };
    }
    // collect_in_root 内部会再归一一次主文件；删除是低频单次操作，
    // 两次读可接受（不为此改 collect_in_root 的签名/职责）
    let mut sessions = vec![main_canon];
    sessions.extend(collect_in_root(root, main));
    let mut artifacts = BTreeSet::new();
    for s in &sessions {
        for a in session_artifact_files(s) {
            artifacts.insert(a);
        }
    }
    CascadeTargets {
        sessions,
        artifacts: artifacts.into_iter().collect(),
    }
}

/// 递归收集 JSON 值里所有 `session_file` 字段（对象逐键 / 数组逐项）。
fn walk_session_files(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                if k == "session_file" {
                    if let Some(s) = val.as_str() {
                        if !s.is_empty() {
                            out.push(s.to_string());
                        }
                    }
                }
                walk_session_files(val, out);
            }
        }
        Value::Array(a) => {
            for val in a {
                walk_session_files(val, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::testing::{temp_root, write_session};

    /// 子会话引用三源齐发的主会话正文（直调 details + 后台 settled entry
    /// + completion message），另掺噪声行（非 JSON / 无字段 / root 外 /
    /// 非 jsonl / 自引用）。
    fn parent_body(root: &Path, child_a: &Path, outside: &str) -> String {
        let ca = child_a.to_string_lossy().replace('\\', "\\\\");
        format!(
            concat!(
                "{{\"type\":\"message\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"toolCall\",\"details\":{{\"child_id\":\"c1\",\"session_file\":\"{ca}\"}}}}]}}}}\n",
                "{{\"type\":\"custom\",\"customType\":\"subagent-settled\",\"data\":{{\"childId\":\"c1\",\"session_file\":\"{ca}\"}}}}\n",
                "{{\"type\":\"custom\",\"customType\":\"subagent-completion\",\"details\":{{\"childId\":\"c2\",\"session_file\":\"{ca}\"}}}}\n",
                "not json at all\n",
                "{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":\"mention session_file word only\"}}}}\n",
                "{{\"type\":\"message\",\"details\":{{\"session_file\":\"{outside}\"}}}}\n",
                "{{\"type\":\"message\",\"details\":{{\"session_file\":\"{ca}\"}}}}\n"
            ),
            ca = ca,
            outside = outside,
        )
    }

    #[test]
    fn collect_picks_referenced_child_sessions_only() {
        let root = temp_root("cascade");
        let child = write_session(&root, "D:\\proj-a", "child1", "{}\n");
        let outside = std::env::temp_dir().join("cascade-outside.jsonl");
        let body = parent_body(&root, &child, &outside.to_string_lossy());
        let parent = write_session(&root, "D:\\proj-a", "parent1", &body);

        let hits = collect_in_root(&root, &parent);
        assert_eq!(hits.len(), 1, "三源同文件去重；噪声/root 外/非 jsonl 全滤");
        assert_eq!(hits[0], child, "归一后指向子会话文件");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outside);
    }

    #[test]
    fn collect_survives_missing_file() {
        // 主文件不存在 → 空而非 panic（删除竞态容忍）；生产入口 root 缺失
        // 同样空（sessions_root None 分支）
        let ghost = std::env::temp_dir().join("cascade-ghost-parent.jsonl");
        let root = temp_root("cascade-ghost");
        assert!(collect_in_root(&root, &ghost).is_empty());
        assert!(collect_subagent_session_files(&ghost).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn artifacts_lists_existing_ledger_and_output_dir_only() {
        use crate::paths::{agent_task_ledger_path, agent_task_output_dir};
        let root = temp_root("cascade-artifacts");
        let parent = write_session(&root, "D:\\proj-a", "parent2", "{}\n");
        let clean = write_session(&root, "D:\\proj-a", "clean2", "{}\n");
        // 旁路产物：台账 + 输出目录（含一个 .out）；目录空也纳入（一并回收）
        std::fs::write(agent_task_ledger_path(&parent), "{\"type\":\"started\"}\n").unwrap();
        let outdir = agent_task_output_dir(&parent);
        std::fs::create_dir_all(&outdir).unwrap();
        std::fs::write(outdir.join("t1.out"), "hello").unwrap();

        let hits = session_artifact_files(&parent);
        assert_eq!(hits.len(), 2, "台账 + 输出目录都在");
        assert!(hits.contains(&agent_task_ledger_path(&parent)));
        assert!(hits.contains(&outdir));
        assert!(session_artifact_files(&clean).is_empty(), "无产物 → 空");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 052 端到端场景（2026-11-30）：主会话 + 2 个子代理子会话 + 2 个后台
    /// 脚本任务（主会话台账 2 任务 / 输出 2 个 .out），另铺一个子会话自己的
    /// 脚本任务与一个无关邻居会话——删除主会话后级联清单覆盖全部目标，
    /// 邻居完好。
    #[test]
    fn cascade_targets_cover_two_subsessions_and_two_script_tasks() {
        use crate::paths::{agent_task_ledger_path, agent_task_output_dir};
        let root = temp_root("cascade-targets");
        let sub1 = write_session(&root, "D:\\proj-a", "sub1", "{}\n");
        let sub2 = write_session(&root, "D:\\proj-a", "sub2", "{}\n");
        let neighbor = write_session(&root, "D:\\proj-a", "neighbor", "{}\n");
        // 主 transcript 三源引两个子会话：details→sub1、settled→sub1、
        // completion→sub2（collect 三源形状回归）
        let s1 = sub1.to_string_lossy().replace('\\', "\\\\");
        let s2 = sub2.to_string_lossy().replace('\\', "\\\\");
        let body = format!(
            concat!(
                "{{\"type\":\"message\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"toolCall\",\"details\":{{\"child_id\":\"c1\",\"session_file\":\"{s1}\"}}}}]}}}}\n",
                "{{\"type\":\"custom\",\"customType\":\"subagent-settled\",\"data\":{{\"childId\":\"c1\",\"session_file\":\"{s1}\"}}}}\n",
                "{{\"type\":\"custom\",\"customType\":\"subagent-completion\",\"details\":{{\"childId\":\"c2\",\"session_file\":\"{s2}\"}}}}\n"
            ),
            s1 = s1,
            s2 = s2,
        );
        let main = write_session(&root, "D:\\proj-a", "main1", &body);

        // 主会话 2 个后台脚本任务：台账 4 行（started/updated/settled ×2，
        // 形状同 pf-taskrunner LedgerRow）+ 输出目录 2 个 .out
        let ledger = agent_task_ledger_path(&main);
        std::fs::write(
            &ledger,
            concat!(
                "{\"ts\":1,\"seq\":1,\"type\":\"started\",\"taskId\":\"t1\",\"carrier\":\"shell\",\"command\":\"dir\",\"cwd\":\"D:\\\\proj-a\",\"shell\":\"bash\",\"startedAt\":1,\"outputPath\":\"o1\"}\n",
                "{\"ts\":2,\"seq\":2,\"type\":\"updated\",\"taskId\":\"t1\",\"outputBytes\":10,\"truncated\":false}\n",
                "{\"ts\":3,\"seq\":3,\"type\":\"settled\",\"taskId\":\"t1\",\"status\":\"completed\",\"exitCode\":0}\n",
                "{\"ts\":4,\"seq\":4,\"type\":\"started\",\"taskId\":\"t2\",\"carrier\":\"shell\",\"command\":\"ls\",\"cwd\":\"D:\\\\proj-a\",\"shell\":\"bash\",\"startedAt\":4,\"outputPath\":\"o2\"}\n",
                "{\"ts\":5,\"seq\":5,\"type\":\"settled\",\"taskId\":\"t2\",\"status\":\"completed\",\"exitCode\":0}\n",
            ),
        )
        .unwrap();
        let outdir = agent_task_output_dir(&main);
        std::fs::create_dir_all(&outdir).unwrap();
        std::fs::write(outdir.join("t1.out"), "out-1").unwrap();
        std::fs::write(outdir.join("t2.out"), "out-2").unwrap();

        // 子会话 sub1 里也跑了 1 个脚本任务（产物落子会话旁）
        std::fs::write(
            agent_task_ledger_path(&sub1),
            "{\"ts\":9,\"seq\":1,\"type\":\"started\",\"taskId\":\"s1\"}\n",
        )
        .unwrap();
        let sub_out = agent_task_output_dir(&sub1);
        std::fs::create_dir_all(&sub_out).unwrap();
        std::fs::write(sub_out.join("s1.out"), "sub-out").unwrap();
        // 邻居也有台账（不在会话清单内 → 不得进产物清单）
        std::fs::write(agent_task_ledger_path(&neighbor), "{}\n").unwrap();

        let targets = cascade_delete_targets_in(&root, &main);
        assert_eq!(targets.sessions.len(), 3, "主 + 2 个子会话");
        for p in [&main, &sub1, &sub2] {
            assert!(targets.sessions.contains(p), "缺 {p:?}");
        }
        assert!(!targets.sessions.contains(&neighbor), "邻居不得入选");
        assert_eq!(
            targets.artifacts.len(),
            4,
            "主台账+主输出目录+子1台账+子1输出目录"
        );
        for p in [&ledger, &outdir, &agent_task_ledger_path(&sub1), &sub_out] {
            assert!(targets.artifacts.contains(&p.to_path_buf()), "缺 {p:?}");
        }
        assert!(
            !targets
                .artifacts
                .contains(&agent_task_ledger_path(&neighbor))
        );

        // 删除演练：按清单逐项搬除（测试用 fs 删除模拟 trash 语义；
        // trash 调用本身归 app，pi-link 只保证清单完整）→ 磁盘验收
        let mut removed = 0;
        std::fs::remove_file(&targets.sessions[0]).unwrap(); // 主会话硬删（现状口径）
        removed += 1;
        for p in targets.sessions.iter().skip(1) {
            std::fs::remove_file(p).unwrap();
            removed += 1;
        }
        for p in &targets.artifacts {
            if p.is_dir() {
                std::fs::remove_dir_all(p).unwrap();
            } else {
                std::fs::remove_file(p).unwrap();
            }
            removed += 1;
        }
        assert_eq!(removed, 7, "3 会话 + 4 产物全清");
        for p in [&main, &sub1, &sub2, &ledger, &outdir, &sub_out] {
            assert!(!p.exists(), "{p:?} 应已删除");
        }
        assert!(neighbor.is_file(), "邻居会话完好");
        assert!(agent_task_ledger_path(&neighbor).is_file(), "邻居台账完好");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cascade_targets_without_side_files() {
        // 无子会话引用、无产物 → 单会话清单 + 空产物；主文件缺失 → 全空
        let root = temp_root("cascade-bare");
        let main = write_session(&root, "D:\\proj-a", "bare1", "{}\n");
        let t = cascade_delete_targets_in(&root, &main);
        assert_eq!(t.sessions, vec![main.clone()]);
        assert!(t.artifacts.is_empty());
        let ghost = root.join("ghost.jsonl");
        let t2 = cascade_delete_targets_in(&root, &ghost);
        assert!(t2.sessions.is_empty() && t2.artifacts.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
