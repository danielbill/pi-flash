//! 模块化落位端到端（080-模块化载荷更新 §10）：本地假源（PI_FLASH_MIRROR 定向，
//! 与 updater::tests 同套路）+ 真 zip，断言网络请求清单；回落整包（manifest 不可用、
//! 模块哈希不符、模块资产 404、两通道皆败）。夹具在 `testkit`。
//!
//! 持 `PROGRESS_LOCK`：PI_FLASH_MIRROR 与进度全局量跨测试共享。

use super::super::tests::PROGRESS_LOCK;
use super::testkit::*;
use super::*;
use crate::services::updater::{PHASE_IDLE, exe_rel, update_phase};

// --- 模块化通道 -------------------------------------------------------------------

/// 旧载荷无模块戳（或首装）：四模块全下，网络请求 = manifest + 4 个 zip（无整包）；
/// 落位树 = 四模块并集（含空目录）；模块戳与版本戳就位；交接认账；无残骸。
#[cfg(windows)]
#[test]
fn first_install_without_stamp_downloads_all_modules() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-first");
    let m = publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe-9.9.1"));

    assert_eq!(r.stage(&r.me, "9.9.1").unwrap(), "9.9.1");
    assert_eq!(
        r.requests(),
        [
            "/v9.9.1/manifest.json",
            "/v9.9.1/app-9.9.1-win32-x64.zip",
            "/v9.9.1/node-24.21.0-win32-x64.zip",
            "/v9.9.1/pi-core-1.8.0-win32-x64.zip",
            "/v9.9.1/exts-9.9.1-win32-x64.zip",
        ],
        "四模块按固定序各下一次，没有整包"
    );
    let target = r.root.join("payload-9.9.1");
    assert_eq!(tree(&target), union(&four_modules("9.9.1", b"exe-9.9.1")));
    assert!(
        target.join("vendor/pi/empty-dir").is_dir(),
        "模块 zip 的目录条目照常解出（含空目录）"
    );
    assert_eq!(
        std::fs::read_to_string(target.join(".payload-version")).unwrap(),
        "9.9.1\n"
    );
    let stamp = read_module_stamp(&target).expect("模块戳随版本戳就位");
    for e in &m.modules {
        let got = &stamp
            .get(e.name)
            .unwrap_or_else(|| panic!("戳缺 {}", e.name));
        assert_eq!(got.sha256, e.sha256);
        let mut want: Vec<_> = four_modules("9.9.1", b"exe-9.9.1")
            .iter()
            .find(|f| f.name == e.name)
            .unwrap()
            .files
            .iter()
            .map(|(p, b)| (p.clone(), b.len() as u64))
            .collect();
        want.sort();
        let mut got_files = got.files.clone();
        got_files.sort();
        assert_eq!(got_files, want, "{} 的清单 = zip 目录", e.name);
    }
    assert_eq!(
        staged_newer(&r.root, "0.1.8").map(|(v, _)| v),
        Some("9.9.1".to_string()),
        "启动交接认账"
    );
    assert!(tmp_residue(&r.root).is_empty());
    assert_eq!(update_phase(), PHASE_IDLE);
    let _ = std::fs::remove_dir_all(&r.root);
}

/// 典型更新：只有 app 变 → 网络只发 manifest + app zip；node / pi-core / exts 从当前
/// 载荷硬链接复用；模块戳与版本戳翻新。
#[cfg(windows)]
#[test]
fn update_reuses_unchanged_modules_by_hardlink() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-reuse");
    publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe-9.9.1"));
    r.stage(&r.me, "9.9.1").unwrap();
    // 交接后 app 跑在版本化目录里：它就是下一次更新的「当前载荷」
    let me = r.root.join("payload-9.9.1");

    // 新 release：app 换字节，其余三模块字节不变、tag 指回首发它们的 v9.9.1
    let next = next_release("9.9.1", "9.9.2", b"exe-9.9.2");
    let m2 = publish(&r.site, "9.9.2", &next);
    assert_eq!(m2.modules[1].tag, "v9.9.1");
    assert_eq!(
        m2.modules[3].asset, "exts-9.9.1-win32-x64.zip",
        "未变模块资产名沿用首发版本"
    );
    r.clear_requests();

    assert_eq!(r.stage(&me, "9.9.2").unwrap(), "9.9.2");
    assert_eq!(
        r.requests(),
        ["/v9.9.2/manifest.json", "/v9.9.2/app-9.9.2-win32-x64.zip"],
        "未变模块零下载"
    );
    let target = r.root.join("payload-9.9.2");
    assert_eq!(tree(&target), union(&next));
    assert_eq!(
        std::fs::read(target.join(exe_rel())).unwrap(),
        b"exe-9.9.2",
        "app 是新字节"
    );
    for rel in [
        "node.exe",
        "vendor/pi/VERSION",
        "extensions/pf-subagents/index.mjs",
    ] {
        assert!(
            same_file(&me.join(rel), &target.join(rel)),
            "{rel} 应是硬链接"
        );
    }
    assert!(
        !same_file(&me.join(exe_rel()), &target.join(exe_rel())),
        "app 是新解压的文件"
    );
    assert_eq!(
        std::fs::read_to_string(target.join(".payload-version")).unwrap(),
        "9.9.2\n"
    );
    let stamp = read_module_stamp(&target).unwrap();
    assert_eq!(stamp.get("app").unwrap().sha256, m2.modules[0].sha256);
    assert_eq!(stamp.get("pi-core").unwrap().sha256, m2.modules[2].sha256);
    assert_eq!(stamp.get("pi-core").unwrap().files.len(), 3);
    assert!(tmp_residue(&r.root).is_empty());
    let _ = std::fs::remove_dir_all(&r.root);
}

/// 未变模块的本地文件对不上（被删 / 改过大小）→ 该模块降级下载并补齐，其余照常复用。
#[cfg(windows)]
#[test]
fn update_downloads_module_when_local_files_mismatch() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-mismatch");
    publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe-9.9.1"));
    r.stage(&r.me, "9.9.1").unwrap();
    let me = r.root.join("payload-9.9.1");
    let next = next_release("9.9.1", "9.9.2", b"exe-9.9.2");
    publish(&r.site, "9.9.2", &next);
    // 篡改本地：删一个 pi-core 文件、把一个 exts 文件截短
    std::fs::remove_file(me.join("vendor/pi/VERSION")).unwrap();
    std::fs::write(me.join("extensions/pf-taskrunner/a/b.wasm"), b"x").unwrap();
    r.clear_requests();

    assert_eq!(r.stage(&me, "9.9.2").unwrap(), "9.9.2");
    assert_eq!(
        r.requests(),
        [
            "/v9.9.2/manifest.json",
            "/v9.9.2/app-9.9.2-win32-x64.zip",
            "/v9.9.1/pi-core-1.8.0-win32-x64.zip",
            "/v9.9.1/exts-9.9.1-win32-x64.zip",
        ],
        "失配的两个模块按各自的 tag（v9.9.1）回炉下载，node 不动"
    );
    let target = r.root.join("payload-9.9.2");
    assert_eq!(tree(&target), union(&next), "新载荷四模块齐全且字节正确");
    assert!(same_file(&me.join("node.exe"), &target.join("node.exe")));
    let _ = std::fs::remove_dir_all(&r.root);
}

/// 硬链接不成（node.exe 的链接数已到卷上限）→ 回退 copy，模块照样不下载；回退
/// 拷贝是新 inode，字节数得对、落位照常收尾。
#[cfg(windows)]
#[test]
fn update_falls_back_to_copy_when_hard_link_fails() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-copy-fallback");
    publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe-9.9.1"));
    r.stage(&r.me, "9.9.1").unwrap();
    let me = r.root.join("payload-9.9.1");
    let next = next_release("9.9.1", "9.9.2", b"exe-9.9.2");
    publish(&r.site, "9.9.2", &next);
    fill_hard_links(&me.join("node.exe"), &r.root);
    r.clear_requests();

    assert_eq!(r.stage(&me, "9.9.2").unwrap(), "9.9.2");
    assert_eq!(
        r.requests(),
        ["/v9.9.2/manifest.json", "/v9.9.2/app-9.9.2-win32-x64.zip"],
        "回退 copy 不算下载"
    );
    let target = r.root.join("payload-9.9.2");
    assert_eq!(tree(&target), union(&next), "新载荷四模块齐全且字节正确");
    assert!(
        !same_file(&me.join("node.exe"), &target.join("node.exe")),
        "链接数到顶的文件是拷贝"
    );
    assert!(same_file(
        &me.join("vendor/pi/VERSION"),
        &target.join("vendor/pi/VERSION")
    ));
    assert_eq!(
        std::fs::read_to_string(target.join(".payload-version")).unwrap(),
        "9.9.2\n"
    );
    assert!(tmp_residue(&r.root).is_empty());
    let _ = std::fs::remove_dir_all(&r.root);
}

// --- 回落整包（§8） ---------------------------------------------------------------

/// 模块 zip 的 SHA-256 与 manifest 不符：模块化通道作废，回落整包照常装上（哈希钉
/// 定点不同：整包走 sidecar）。已下的模块字节不进新载荷，模块戳不写。
#[cfg(windows)]
#[test]
fn module_hash_mismatch_falls_back_to_full_zip() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-bad-hash");
    let mut m = publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe"));
    m.modules[1].sha256 = "0".repeat(64); // node 的哈希钉错
    write_manifest(&r.site, "9.9.1", &m);
    publish_full(&r.site, "9.9.1", "full-v9.9.1\n");

    assert_eq!(r.stage(&r.me, "9.9.1").unwrap(), "9.9.1");
    assert_eq!(
        r.requests(),
        [
            "/v9.9.1/manifest.json",
            "/v9.9.1/app-9.9.1-win32-x64.zip",
            "/v9.9.1/node-24.21.0-win32-x64.zip",
            "/v9.9.1/pi-flash-9.9.1-win32-x64.zip",
            "/v9.9.1/pi-flash-9.9.1-win32-x64.zip.sha256",
        ],
        "node 哈希不符后不再下 pi-core / exts，直接回落整包"
    );
    let target = r.root.join("payload-9.9.1");
    assert_eq!(
        std::fs::read(target.join("marker.txt")).unwrap(),
        b"full-v9.9.1\n"
    );
    assert!(read_module_stamp(&target).is_none(), "整包通道不写模块戳");
    assert_eq!(
        std::fs::read_to_string(target.join(".payload-version")).unwrap(),
        "9.9.1\n"
    );
    assert!(
        tmp_residue(&r.root).is_empty(),
        "模块化通道的半截组装树已清"
    );
    let _ = std::fs::remove_dir_all(&r.root);
}

/// 被引用的模块资产 404（旧 release 资产被清）：同样回落整包装上。
#[cfg(windows)]
#[test]
fn module_asset_404_falls_back_to_full_zip() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-asset-404");
    publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe"));
    std::fs::remove_file(r.site.join("v9.9.1/pi-core-1.8.0-win32-x64.zip")).unwrap();
    publish_full(&r.site, "9.9.1", "full-v9.9.1\n");

    assert_eq!(r.stage(&r.me, "9.9.1").unwrap(), "9.9.1");
    assert_eq!(
        r.requests(),
        [
            "/v9.9.1/manifest.json",
            "/v9.9.1/app-9.9.1-win32-x64.zip",
            "/v9.9.1/node-24.21.0-win32-x64.zip",
            "/v9.9.1/pi-core-1.8.0-win32-x64.zip",
            "/v9.9.1/pi-flash-9.9.1-win32-x64.zip",
            "/v9.9.1/pi-flash-9.9.1-win32-x64.zip.sha256",
        ],
        "pi-core 404 后不再下 exts，直接回落整包"
    );
    assert_eq!(
        std::fs::read(r.root.join("payload-9.9.1/marker.txt")).unwrap(),
        b"full-v9.9.1\n"
    );
    assert!(tmp_residue(&r.root).is_empty());
    let _ = std::fs::remove_dir_all(&r.root);
}

/// 两条通道都失败：报错收场，旧载荷原样，无新目录 / 无残骸。
#[cfg(windows)]
#[test]
fn both_channels_failing_leave_no_trace() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-all-fail");
    let mut m = publish(&r.site, "9.9.1", &four_modules("9.9.1", b"exe"));
    m.modules[1].sha256 = "0".repeat(64); // node 的哈希钉错
    write_manifest(&r.site, "9.9.1", &m);
    // 没摆整包：回落通道也 404

    let err = r.stage(&r.me, "9.9.1").unwrap_err();
    assert!(
        err.contains("pi-flash-9.9.1-win32-x64.zip"),
        "报的是最终失败：{err}"
    );
    assert_eq!(
        std::fs::read_to_string(r.me.join(".payload-version")).unwrap(),
        "0.1.8\n",
        "旧载荷原样"
    );
    assert!(!r.root.join("payload-9.9.1").exists(), "无新载荷目录");
    assert!(tmp_residue(&r.root).is_empty());
    assert_eq!(update_phase(), PHASE_IDLE);
    let _ = std::fs::remove_dir_all(&r.root);
}

/// manifest 拉 404（迁移期老版本）→ 回落整包通道，行为与旧版一致。
#[cfg(windows)]
#[test]
fn manifest_missing_or_unknown_format_falls_back_to_full_zip() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-fallback");
    publish_full(&r.site, "9.9.3", "full-v9.9.3\n");

    // 没有 manifest.json：先问过 manifest（404），再走整包 + sidecar，零模块 zip
    assert_eq!(r.stage(&r.me, "9.9.3").unwrap(), "9.9.3");
    let reqs = r.requests();
    assert_eq!(
        reqs,
        [
            "/v9.9.3/manifest.json",
            "/v9.9.3/pi-flash-9.9.3-win32-x64.zip",
            "/v9.9.3/pi-flash-9.9.3-win32-x64.zip.sha256",
        ],
        "整包通道的请求序与旧版一致"
    );
    let target = r.root.join("payload-9.9.3");
    assert_eq!(
        std::fs::read(target.join("marker.txt")).unwrap(),
        b"full-v9.9.3\n"
    );
    assert!(read_module_stamp(&target).is_none(), "整包通道不写模块戳");
    let _ = std::fs::remove_dir_all(&r.root);
}

/// format 不是 1 的 manifest 同样回落（绝不猜）。
#[cfg(windows)]
#[test]
fn manifest_unknown_format_falls_back_to_full_zip() {
    let _guard = PROGRESS_LOCK.lock().unwrap();
    let r = rig("mod-fallback-format");
    publish_full(&r.site, "9.9.4", "full-v9.9.4\n");
    std::fs::write(
        r.site.join("v9.9.4/manifest.json"),
        serde_json::json!({ "format": 2, "version": "9.9.4", "modules": [] }).to_string(),
    )
    .unwrap();
    r.clear_requests();
    assert_eq!(r.stage(&r.me, "9.9.4").unwrap(), "9.9.4");
    assert!(
        r.requests()
            .contains(&"/v9.9.4/pi-flash-9.9.4-win32-x64.zip".to_string()),
        "{:?}",
        r.requests()
    );
    assert_eq!(
        std::fs::read(r.root.join("payload-9.9.4/marker.txt")).unwrap(),
        b"full-v9.9.4\n"
    );
    let _ = std::fs::remove_dir_all(&r.root);
}
