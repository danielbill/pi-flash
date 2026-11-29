//! S2：外部会话追加（`~/.pi/agent/sessions/**` 被别的写入者——pi-web / CLI
//! ——追加时，让对应 runtime 重读磁盘尾部）。
//!
//! 取代原 `startup::spawn_external_append_watch` 的 3s 全池轮询：
//! - 轮询每 3s 扫一遍所有 runtime 的文件长度，空闲期纯空转（会话多时是
//!   持续唤醒磁盘）；
//! - watcher 只在真有人写时出信号，且带出**具体路径**，一次只惊动一个会话。
//!
//! 防抖与去重：
//! - 文件写入在流式输出时是高频的（每次 delta 一次 append），所以先收
//!   1s 窗口的脏集合再逐路径判 sig（长度 + mtime），sig 没变就不发事件——
//!   幂等由「sig 比较」当场完成，eventId 里也带 sig（总线幂等表再兜一层）。
//! - `Refresh` 语义：只让 runtime 重读，不注入消息（模型没问就被叫醒 = 污染）。
//!
//! 失败即降级：watcher 起不来（返回 false）→ 调用方保留旧 3s 轮询。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use crate::services::eventbus::{self, Delivery, Envelope};
use crate::services::watcher;

/// 源标识（也是 eventId 前缀）
pub(crate) const SOURCE_ID: &str = "s2.external_append";
/// 脏集合的合并窗口（流式写入合并成一跳）
const DEBOUNCE: Duration = Duration::from_secs(1);
/// sig 台账容量（守卫性上限：正常 < 项目数 × 会话数，超出就整表清空重算）
const SIG_LIMIT: usize = 4096;

/// 挂上 S2。`false` = 这个环境里 watcher 起不来，调用方保留旧的 3s 轮询。
pub(crate) fn spawn() -> bool {
    let Some(root) = pi_link::sessions::sessions_root() else {
        return false;
    };
    let (tx, rx) = mpsc::channel::<PathBuf>();
    let Ok(handle) = watcher::watch_paths(&root, tx) else {
        return false;
    };
    std::thread::Builder::new()
        .name("pf-evt-s2".into())
        .spawn(move || run(rx, handle))
        .is_ok()
}

fn run(rx: mpsc::Receiver<PathBuf>, _handle: watcher::FsWatcher) {
    let mut sigs: HashMap<PathBuf, Sig> = HashMap::new();
    loop {
        let Ok(first) = rx.recv() else { return };
        // 合并窗口：流式追加会连续打进来，攒一秒再判
        let deadline = Instant::now() + DEBOUNCE;
        let mut dirty: HashSet<PathBuf> = HashSet::new();
        dirty.insert(first);
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match rx.recv_timeout(deadline - now) {
                Ok(p) => {
                    dirty.insert(p);
                }
                Err(_) => break,
            }
        }
        for path in dirty {
            if !is_session_file(&path) {
                continue;
            }
            let Some(sig) = read_sig(&path) else { continue };
            if sigs.get(&path) == Some(&sig) {
                continue; // 长度/时间都没变：不是新内容
            }
            sigs.insert(path.clone(), sig);
            // 只关心「谁的文件」：路径即目标（唤醒器负责映射回池键）
            let target = path.to_string_lossy().into_owned();
            eventbus::publish(
                Envelope::new(
                    SOURCE_ID,
                    Some(target.clone()),
                    format!("{SOURCE_ID}:{target}:{}:{}", sig.len, sig.mtime_ns),
                )
                .with_detail(target)
                .with_delivery(Delivery::Refresh)
                .with_ttl(Duration::from_secs(30)),
            );
        }
        if sigs.len() > SIG_LIMIT {
            sigs.clear(); // 台账超容：整表重算，代价是下一跳全量发一次
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sig {
    len: u64,
    mtime_ns: u128,
}

fn read_sig(path: &Path) -> Option<Sig> {
    let md = std::fs::metadata(path).ok()?;
    let mtime_ns = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(Sig {
        len: md.len(),
        mtime_ns,
    })
}

/// 只看会话文件本体（`.jsonl`）；目录/子代理/临时文件一律不惊动。
fn is_session_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("jsonl")
        && !path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with('~') || (n.starts_with('#') && n.ends_with('#')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_jsonl_session_files_are_interesting() {
        assert!(is_session_file(Path::new("/s/abc.jsonl")));
        assert!(!is_session_file(Path::new("/s/abc.json")));
        assert!(!is_session_file(Path::new("/s/abc.jsonl~")));
        assert!(!is_session_file(Path::new("/s/abc.jsonl.bak")));
        assert!(!is_session_file(Path::new("/s")));
    }

    #[test]
    fn sig_changes_with_content() {
        let dir = std::env::temp_dir().join(format!("piflash-s2sig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.jsonl");
        std::fs::write(&f, "a").unwrap();
        let s1 = read_sig(&f).unwrap();
        std::fs::write(&f, "abcdef").unwrap();
        let s2 = read_sig(&f).unwrap();
        assert_ne!(s1.len, s2.len);
        assert_eq!(s2, read_sig(&f).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
