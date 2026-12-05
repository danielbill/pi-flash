//! 模块化载荷测试夹具（tests / stage_tests 共用）：本地假源（多请求静态站 + 请求
//! 日志）、模块 zip 与 release/manifest 摆放、组装树对账、运行期入口驱动（Rig）。
//! 全部 `pub(crate)`——只被本目录的测试模块消费。

use super::*;
use crate::services::updater::{ReleaseInfo, exe_rel, stage_update_best};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(crate) fn scratch_name(name: &str) -> String {
    format!(
        "pf-upd-mod-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
    )
}

/// 独立临时目录（测试进程共用 target/，不污染真安装根）。
pub(crate) fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(scratch_name(name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 造一个「完整载荷目录」：exe（假文件）+ 版本戳。
pub(crate) fn fake_payload(dir: &Path, ver: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(exe_rel()), b"fake-exe").unwrap();
    std::fs::write(dir.join(".payload-version"), format!("{ver}\n")).unwrap();
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(data))
}

/// 模块夹具：名字 / 组件版本 / 字节所属的 release 版本（= tag）/ 文件 / 只以目录
/// 条目出现的空目录。
pub(crate) struct FixModule {
    pub(crate) name: &'static str,
    pub(crate) version: String,
    /// 未变模块指回首发它的版本（跨 release 引用）
    pub(crate) owner: String,
    pub(crate) files: Vec<(String, Vec<u8>)>,
    pub(crate) extra_dirs: Vec<&'static str>,
}

pub(crate) fn zip_opts() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
}

/// 造模块 zip（与发版侧 module_pack 产物同形）：条目 = 载荷根相对路径、无包装
/// 目录、带目录条目（含空目录）、非 ASCII 名走 EFS。
pub(crate) fn module_zip_bytes(m: &FixModule) -> Vec<u8> {
    use std::io::Write as _;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut dirs: BTreeMap<String, ()> = m.extra_dirs.iter().map(|d| (d.to_string(), ())).collect();
    for (rel, _) in &m.files {
        let parts: Vec<&str> = rel.split('/').collect();
        let mut cur = String::new();
        for part in &parts[..parts.len() - 1] {
            cur = format!("{cur}{part}/");
            dirs.insert(cur.clone(), ());
        }
    }
    for d in dirs.keys() {
        w.add_directory(d.as_str(), zip_opts()).unwrap();
    }
    for (rel, body) in &m.files {
        w.start_file(rel.as_str(), zip_opts()).unwrap();
        w.write_all(body).unwrap();
    }
    w.finish().unwrap().into_inner()
}

pub(crate) fn asset_of(name: &str, version: &str) -> String {
    format!("{name}-{version}-win32-x64.zip")
}

pub(crate) fn write_manifest(site: &Path, ver: &str, manifest: &ModuleManifest) {
    let modules: Vec<serde_json::Value> = manifest
        .modules
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name, "version": m.version, "tag": m.tag, "asset": m.asset,
                "sha256": m.sha256, "bytes": m.bytes, "tree": "0".repeat(64),
            })
        })
        .collect();
    let dir = site.join(format!("v{ver}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::json!({ "format": 1, "version": ver, "modules": modules }).to_string(),
    )
    .unwrap();
}

/// 把一版「release」摆上假源：模块 zip 落 `v<owner>/<asset>`，manifest 落 `v<ver>/`。
pub(crate) fn publish(site: &Path, ver: &str, mods: &[FixModule]) -> ModuleManifest {
    let mut modules = Vec::new();
    for m in mods {
        let asset = asset_of(m.name, &m.version);
        let bytes = module_zip_bytes(m);
        let path = site.join(format!("v{}", m.owner)).join(&asset);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &bytes).unwrap(); // 未变模块的资产重复摆放 = 同字节覆盖
        modules.push(ModuleEntry {
            name: m.name,
            version: m.version.clone(),
            tag: format!("v{}", m.owner),
            asset,
            sha256: sha256_hex(&bytes),
            bytes: bytes.len() as u64,
        });
    }
    let manifest = ModuleManifest {
        version: ver.to_string(),
        modules,
    };
    write_manifest(site, ver, &manifest);
    manifest
}

/// 整包 release 夹具（回落通道用）：根带 `pi-flash/` 包装目录 + sidecar + SHA256SUMS。
pub(crate) fn publish_full(site: &Path, ver: &str, marker: &str) {
    use std::io::Write as _;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.add_directory("pi-flash/", zip_opts()).unwrap();
    w.start_file(format!("pi-flash/{}", exe_rel()), zip_opts())
        .unwrap();
    w.write_all(b"full-zip-exe").unwrap();
    w.start_file("pi-flash/marker.txt", zip_opts()).unwrap();
    w.write_all(marker.as_bytes()).unwrap();
    let bytes = w.finish().unwrap().into_inner();
    let asset = format!("pi-flash-{ver}-win32-x64.zip");
    let dir = site.join(format!("v{ver}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(&asset), &bytes).unwrap();
    let hash = sha256_hex(&bytes);
    std::fs::write(
        dir.join(format!("{asset}.sha256")),
        format!("{hash}  {asset}\n"),
    )
    .unwrap();
    std::fs::write(dir.join("SHA256SUMS"), format!("{hash}  {asset}\n")).unwrap();
}

pub(crate) fn app_files(exe: &[u8], ver: &str) -> Vec<(String, Vec<u8>)> {
    vec![
        (exe_rel().replace('\\', "/"), exe.to_vec()),
        ("pif-secret.exe".into(), b"secret-helper".to_vec()),
        // 非 ASCII 名：EFS 条目 + 清单里记解码后的本地路径
        (
            "启动说明.txt".into(),
            format!("pi-flash v{ver}\n").into_bytes(),
        ),
        ("CHANGELOG.md".into(), format!("## [{ver}]\n").into_bytes()),
    ]
}
pub(crate) fn node_files() -> Vec<(String, Vec<u8>)> {
    vec![("node.exe".into(), b"node-binary-bytes".to_vec())]
}
pub(crate) fn pi_core_files() -> Vec<(String, Vec<u8>)> {
    vec![
        ("vendor/pi/VERSION".into(), b"1.8.0\n".to_vec()),
        (
            "vendor/pi/node_modules/@earendil-works/pi-coding-agent/index.js".into(),
            b"console.log('pi')\n".to_vec(),
        ),
        (
            "vendor/pi/node_modules/@earendil-works/pi-agent-core/lib/a.js".into(),
            b"a".to_vec(),
        ),
    ]
}
pub(crate) fn exts_files() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "extensions/pf-subagents/index.mjs".into(),
            b"export {}".to_vec(),
        ),
        ("extensions/pf-taskrunner/a/b.wasm".into(), vec![0, 97, 128]),
    ]
}

pub(crate) fn four_modules(release: &str, exe: &[u8]) -> Vec<FixModule> {
    vec![
        FixModule {
            name: "app",
            version: release.to_string(),
            owner: release.to_string(),
            files: app_files(exe, release),
            extra_dirs: Vec::new(),
        },
        FixModule {
            name: "node",
            version: "24.21.0".into(),
            owner: release.to_string(),
            files: node_files(),
            extra_dirs: Vec::new(),
        },
        FixModule {
            name: "pi-core",
            version: "1.8.0".into(),
            owner: release.to_string(),
            files: pi_core_files(),
            // 空目录只以目录条目存在
            extra_dirs: vec!["vendor/pi/empty-dir/"],
        },
        FixModule {
            name: "exts",
            version: release.to_string(),
            owner: release.to_string(),
            files: exts_files(),
            extra_dirs: Vec::new(),
        },
    ]
}

/// 下一版 release 夹具：只有 app 换新字节，其余三模块原封不动——版本 / 字节所属的
/// release 都沿用 `prev`（= 发版侧「未变模块整条沿用上一版 manifest 条目」）。
pub(crate) fn next_release(prev: &str, ver: &str, exe: &[u8]) -> Vec<FixModule> {
    let mut next = four_modules(prev, exe);
    next[0] = FixModule {
        name: "app",
        version: ver.to_string(),
        owner: ver.to_string(),
        files: app_files(exe, ver),
        extra_dirs: Vec::new(),
    };
    next
}

/// 目录树 → 相对路径（/ 分隔）→ 内容，不含两个戳。
pub(crate) fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                let rel = e
                    .path()
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel.ends_with(".payload-version") || rel.ends_with(".payload-modules.json") {
                    continue;
                }
                out.insert(rel, std::fs::read(e.path()).unwrap());
            }
        }
    }
    out
}

pub(crate) fn union(mods: &[FixModule]) -> BTreeMap<String, Vec<u8>> {
    mods.iter()
        .flat_map(|m| m.files.iter().map(|(p, b)| (p.clone(), b.clone())))
        .collect()
}

/// 多请求静态文件站 + 请求日志（URL 路径直接映射 root 下相对文件，缺失 404）。
pub(crate) fn serve_dir_logged(root: &Path, log: &Arc<Mutex<Vec<String>>>) -> String {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let root = root.to_path_buf();
    let log = log.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let mut req = [0u8; 4096];
            if s.read(&mut req).is_err() {
                continue;
            }
            let req = String::from_utf8_lossy(&req);
            let Some(path) = req.split_whitespace().nth(1) else {
                continue;
            };
            log.lock().unwrap().push(path.to_string());
            match std::fs::read(root.join(path.trim_start_matches('/'))) {
                Ok(data) => {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(&data);
                }
                Err(_) => {
                    let _ = s.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                    );
                }
            }
        }
    });
    format!("http://{addr}")
}

pub(crate) struct Rig {
    pub(crate) root: PathBuf,
    pub(crate) me: PathBuf,
    pub(crate) site: PathBuf,
    base: String,
    log: Arc<Mutex<Vec<String>>>,
}

/// 当前载荷 = `<root>/payload`（npm 薄壳布局），假源站点 = `<root>/site`。
pub(crate) fn rig(name: &str) -> Rig {
    let root = temp_dir(name);
    let me = root.join("payload");
    fake_payload(&me, "0.1.8");
    let site = root.join("site");
    std::fs::create_dir_all(&site).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let base = serve_dir_logged(&site, &log);
    Rig {
        root,
        me,
        site,
        base,
        log,
    }
}

impl Rig {
    pub(crate) fn requests(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    pub(crate) fn clear_requests(&self) {
        self.log.lock().unwrap().clear();
    }
    /// 运行期入口落位（PI_FLASH_MIRROR 定向假源）。调用方须持 PROGRESS_LOCK。
    pub(crate) fn stage(&self, me: &Path, ver: &str) -> Result<String, String> {
        // SAFETY：调用方持 PROGRESS_LOCK，活跃用例里只有持锁者读写 PI_FLASH_MIRROR
        unsafe { std::env::set_var("PI_FLASH_MIRROR", &self.base) };
        let rel = ReleaseInfo {
            version: ver.to_string(),
            body: String::new(),
        };
        let out = stage_update_best(me, &rel);
        // SAFETY：同上
        unsafe { std::env::remove_var("PI_FLASH_MIRROR") };
        out
    }
}

/// 安装根下不该有的残骸：半截下载目录。
pub(crate) fn tmp_residue(root: &Path) -> Vec<String> {
    std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("update.tmp-"))
        .collect()
}

/// 两个路径是否同一文件（硬链接判定）：比卷序列号 + 文件 ID。`MetadataExt::file_index`
/// 还在 nightly（windows_by_handle），直接问 `GetFileInformationByHandle`——只要读
/// 权限，被 FILE_SHARE_READ 句柄占着的文件也查得了。
#[cfg(windows)]
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    fn file_id(p: &Path) -> (u32, u32, u32) {
        let f = std::fs::File::open(p).unwrap();
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY：info 是合法可写缓冲，f 的句柄在调用期间存活
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as isize, &mut info) } != 0;
        assert!(ok, "{} 查不到文件信息", p.display());
        (
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        )
    }
    file_id(a) == file_id(b)
}

/// 给 `file` 灌硬链接灌到卷上限（链接落在 `dir` 下，随 `dir` 一起清）。超过 4096
/// 还没到顶 = 这个卷的夹具不成立，宁可报错也不假装测过。NTFS 单文件上限 1023。
#[cfg(windows)]
pub(crate) fn fill_hard_links(file: &Path, dir: &Path) {
    let mut n = 0;
    loop {
        match std::fs::hard_link(file, dir.join(format!("fill-{n}"))) {
            Ok(()) => n += 1,
            Err(_) if n >= 1000 => return,
            Err(e) => panic!("灌硬链接失败（已灌 {n} 个）：{e}"),
        }
        assert!(n < 4096, "该卷单文件硬链接上限超过 4096，夹具不成立");
    }
}
