//! 模块化载荷的协议与纯逻辑（080-模块化载荷更新）：manifest 解析 / 本地模块戳
//! `.payload-modules.json` / changed-unchanged 计划切分 / 未变模块的本地复用（逐
//! 文件比对 + 硬链接，失败回退 copy）。网络在 `fetch::fetch_manifest`，落位管线在
//! `stage`，下载与进度窗口在 `download`。
//!
//! 资产形状（发版侧 `scripts/module_pack.mjs` 定案）：四模块 app / node / pi-core /
//! exts 的 zip 条目 = 载荷根相对路径（无包装目录），路径空间互不相交、并集 = 整棵
//! 载荷树；模块 zip 的 sha256 在 manifest 里钉死，不走 sidecar 链（钉定点前移到
//! manifest）。复用只搬文件不搬空目录——载荷内的空目录没有功能意义。

#[cfg(test)]
mod stage_tests;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod tests;

use super::*;
use std::collections::BTreeMap;
use std::path::Path;

/// 模块名（固定四个）。manifest 解析后与模块戳都按此序。
pub(crate) const MODULE_NAMES: [&str; 4] = ["app", "node", "pi-core", "exts"];
/// 本地模块戳（载荷根下），与 `.payload-version` 同窗最后写。
pub(crate) const MODULES_STAMP_FILE: &str = ".payload-modules.json";

/// release 的 `manifest.json`（规范 §4）。
#[derive(Debug, Clone)]
pub(crate) struct ModuleManifest {
    pub version: String,
    pub modules: Vec<ModuleEntry>,
}

#[derive(Debug, Clone)]
pub(crate) struct ModuleEntry {
    pub name: &'static str,
    /// 组件自身版本（node / pi-core 用自身版本命名资产；只作展示）
    pub version: String,
    /// 该模块字节所属的 release：未变模块指回首发它的 release（跨 release 引用），
    /// 下载 URL 按 tag 拼，不按 manifest 的 version
    pub tag: String,
    pub asset: String,
    /// 模块 zip 的 SHA-256（manifest 为唯一权威）
    pub sha256: String,
    /// 模块 zip 字节数（下载进度按它加权）
    pub bytes: u64,
}

/// 解析 manifest：format 须为 1，模块恰为已知的四个（顺序任意，出来按固定序），每个
/// 条目的 tag / asset / sha256 / bytes 逐项验形。任何一项不合规 = None——绝不猜，
/// 调用方回落整包。`tree` 是发版侧的内容寻址键，客户端不消费。
pub(crate) fn parse_manifest(text: &str) -> Option<ModuleManifest> {
    if text.len() > 1024 * 1024 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    if v.get("format")?.as_u64()? != 1 {
        return None;
    }
    let version = component_version(v.get("version")?.as_str()?)?;
    let mut by_name = BTreeMap::new();
    for m in v.get("modules")?.as_array()? {
        let name = *MODULE_NAMES
            .iter()
            .find(|n| m.get("name").and_then(|x| x.as_str()) == Some(*n))?;
        let entry = ModuleEntry {
            name,
            version: component_version(m.get("version")?.as_str()?)?,
            tag: format!(
                "v{}",
                component_version(m.get("tag")?.as_str()?.strip_prefix('v')?)?
            ),
            asset: valid_asset(m.get("asset")?.as_str()?)?.to_string(),
            sha256: valid_sha256(m.get("sha256")?.as_str()?)?,
            bytes: m.get("bytes")?.as_u64().filter(|b| *b > 0)?,
        };
        if by_name.insert(name, entry).is_some() {
            return None; // 同名模块出现两次
        }
    }
    let modules = MODULE_NAMES
        .iter()
        .map(|n| by_name.remove(*n))
        .collect::<Option<Vec<_>>>()?;
    Some(ModuleManifest { version, modules })
}

/// 组件版本：`x.y.z` 起头（允许尾随后缀，发版侧 cleanVersion 同口径），只取前三段。
fn component_version(s: &str) -> Option<String> {
    let head: Vec<&str> = s.splitn(3, '.').collect();
    let numeric = head.len() == 3
        && head
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    (numeric
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c)))
    .then(|| head.join("."))
}

/// 资产名进 URL 也进文件名：字符集白名单 + 必须 .zip 收尾，路径分隔符 / `..` 混不进来。
fn valid_asset(s: &str) -> Option<&str> {
    (s.len() <= 200
        && s.ends_with(".zip")
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
    .then_some(s)
}

fn valid_sha256(s: &str) -> Option<String> {
    (s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

// ---------------------------------------------------------------------------
// 本地模块戳（规范 §5）
// ---------------------------------------------------------------------------

/// 文件清单：`[相对路径（/ 分隔）, 字节数]`。
pub(crate) type FileList = Vec<(String, u64)>;

#[derive(Debug, Clone)]
pub(crate) struct StampEntry {
    /// 该模块 zip 的 SHA-256（与 manifest 同名条目比对即知变没变）
    pub sha256: String,
    pub files: FileList,
}

/// 本地模块戳：模块 →（zip 的 sha256, 文件清单）。与 `.payload-version` 同窗最后
/// 写——版本戳在 = 模块戳在且清单可信。戳缺失 = 旧版载荷 → 无复用源，全模块当
/// 「变更」（不是错误，不提示）。
#[derive(Debug, Default)]
pub(crate) struct ModuleStamp(pub(crate) BTreeMap<String, StampEntry>);

impl ModuleStamp {
    pub(crate) fn get(&self, name: &str) -> Option<&StampEntry> {
        self.0.get(name)
    }
}

/// 读模块戳：文件缺失 / JSON 坏 = None；单个条目不合规只丢那一条（该模块按变更处理）。
pub(crate) fn read_module_stamp(dir: &Path) -> Option<ModuleStamp> {
    let text = std::fs::read_to_string(dir.join(MODULES_STAMP_FILE)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mut stamp = ModuleStamp::default();
    for (name, entry) in v.as_object()? {
        let Some(e) = entry.as_object() else { continue };
        let (Some(sha256), Some(files)) = (
            e.get("sha256").and_then(|x| x.as_str()),
            e.get("files").and_then(|x| x.as_array()),
        ) else {
            continue;
        };
        let mut list = FileList::new();
        let mut ok = !sha256.is_empty();
        for f in files {
            match f
                .as_array()
                .and_then(|p| Some((p.first()?.as_str()?, p.get(1)?.as_u64()?)))
            {
                Some((rel, size)) if is_safe_rel(rel) => list.push((rel.to_string(), size)),
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            stamp.0.insert(
                name.clone(),
                StampEntry {
                    sha256: sha256.to_ascii_lowercase(),
                    files: list,
                },
            );
        }
    }
    Some(stamp)
}

/// 写模块戳（紧凑 JSON；node 侧薄壳同样 JSON.parse，不看排版）。调用方保证它在
/// `.payload-version` 之前写。
pub(crate) fn write_module_stamp(dir: &Path, stamp: &ModuleStamp) -> Result<(), String> {
    let mut obj = serde_json::Map::new();
    for (name, e) in &stamp.0 {
        let files: Vec<serde_json::Value> = e
            .files
            .iter()
            .map(|(p, n)| serde_json::json!([p, n]))
            .collect();
        obj.insert(
            name.clone(),
            serde_json::json!({ "sha256": e.sha256, "files": files }),
        );
    }
    let text = serde_json::Value::Object(obj).to_string();
    std::fs::write(dir.join(MODULES_STAMP_FILE), text).map_err(|e| format!("写模块戳失败：{e}"))
}

/// 模块戳里的相对路径要拼到载荷目录上读文件：只许 `/` 分隔、无盘符、无上跳。
fn is_safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\\')
        && !rel.contains(':')
        && !rel.starts_with('/')
        && rel
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

// ---------------------------------------------------------------------------
// 计划与复用
// ---------------------------------------------------------------------------

/// 一个模块在本次更新里的去向。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModulePlan {
    /// 要下载：zip 的 sha256 与本地戳不同（或根本没有戳）。
    Download,
    /// 复用本地：戳的 sha256 相同，`files` = 戳里的清单（落位时逐个比对 + 链接）。
    Reuse(FileList),
}

/// 计划切分（规范 §6）：逐模块比对 sha256。戳缺失（旧版载荷）= 全模块当「变更」。
pub(crate) fn plan_modules(
    manifest: &ModuleManifest,
    stamp: Option<&ModuleStamp>,
) -> Vec<ModulePlan> {
    manifest
        .modules
        .iter()
        .map(|m| match stamp.and_then(|s| s.get(m.name)) {
            Some(e) if e.sha256 == m.sha256 && !e.files.is_empty() => {
                ModulePlan::Reuse(e.files.clone())
            }
            _ => ModulePlan::Download,
        })
        .collect()
}

/// 复用一个未变模块的结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReuseOutcome {
    pub linked: usize,
    pub copied: usize,
    /// 回退拷贝落盘的文件（新 inode，杀软没扫过，装完要 touch）
    pub fresh: Vec<String>,
}

/// 把未变模块从 `src`（当前载荷目录）落进组装树 `dst`：逐个比对戳内清单（存在 +
/// 字节数吻合），对上的文件硬链接过去（同卷同 inode：零拷贝，杀软已扫过）；链接
/// 不成（卷不支持硬链接 / 链接数到顶）回退 copy。任一文件缺失或字节数不符 →
/// `Err(原因, 已落进组装树的文件)`，调用方把该模块降级为下载并撤掉这些文件——
/// 盲信本地等于重开漂移口子（规范 §2）。
pub(crate) fn reuse_module(
    src: &Path,
    dst: &Path,
    files: &[(String, u64)],
) -> Result<ReuseOutcome, (String, FileList)> {
    let mut out = ReuseOutcome::default();
    let mut placed = FileList::new();
    for (rel, size) in files {
        let from = src.join(rel);
        let meta = match std::fs::metadata(&from) {
            Ok(m) => m,
            Err(e) => return Err((format!("{} 读不到（{e}）", rel), placed)),
        };
        if !meta.is_file() || meta.len() != *size {
            return Err((
                format!("{} 字节数不符（戳 {size}，实际 {}）", rel, meta.len()),
                placed,
            ));
        }
        match link_or_copy(&from, &dst.join(rel)) {
            Ok(Placed::Linked) => out.linked += 1,
            Ok(Placed::Copied) => {
                out.copied += 1;
                out.fresh.push(rel.clone());
            }
            Err(e) => return Err((format!("{} 落进组装树失败（{e}）", rel), placed)),
        }
        placed.push((rel.clone(), *size));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed {
    /// 硬链接：与旧文件同 inode，零拷贝
    Linked,
    /// 回退拷贝（独立 inode）
    Copied,
}

/// 硬链接优先，失败回退 copy。会让 hard_link 失败的是卷侧成因：卷不支持硬链接
///（FAT32/exFAT、部分网络共享）/ 链接数到顶（NTFS 单文件 1023）。文件被占用**不
/// 是**成因——`CreateHardLink` 只要写属性权限、不参与共享模式检查，运行中的 exe
/// 镜像照样能链；copy 只要读权限。
pub(crate) fn link_or_copy(from: &Path, to: &Path) -> std::io::Result<Placed> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => Ok(Placed::Linked),
        Err(_) => std::fs::copy(from, to).map(|_| Placed::Copied),
    }
}

/// 从 zip 目录读文件清单（规范 §5：解压时从 zip 目录记录）：`[相对路径, 解压后字节
/// 数]`。只含会被解压落盘的文件条目——目录条目不算，越界条目名 extract_zip 那边
/// 跳过不解压，这边也不记，两边同一套路径消毒。
pub(crate) fn zip_file_list(zip_path: &Path) -> Result<FileList, String> {
    let f = std::fs::File::open(zip_path).map_err(|e| format!("{e}"))?;
    let mut archive = zip::ZipArchive::new(f).map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| format!("{e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = decode_zip_entry_name(entry.name_raw());
        if let Some(rel) = safe_zip_path(Path::new(""), &name) {
            out.push((rel.to_string_lossy().replace('\\', "/"), entry.size()));
        }
    }
    Ok(out)
}
