//! 模块化载荷单测（080-模块化载荷更新 §10）：manifest 解析（含 format 拒绝 / 条目
//! 逐项验形）/ 模块戳读写与计划切分 / 本地复用（硬链接 + 回退 copy + 清单失配）。
//! 落位端到端与回落整包在 `stage_tests`，夹具在 `testkit`。

use super::testkit::*;
use super::*;
use crate::services::updater::{ProgressWindow, pct_of};

// --- manifest 解析 ---------------------------------------------------------------

#[test]
fn manifest_parse_accepts_valid_and_canonicalizes_order() {
    let text = serde_json::json!({
        "format": 1,
        "version": "0.9.1",
        "modules": [
            { "name": "exts",    "version": "0.9.1",  "tag": "v0.9.1", "asset": "exts-0.9.1-win32-x64.zip",     "sha256": "A".repeat(64), "bytes": 210000,  "tree": "t" },
            { "name": "pi-core", "version": "1.8.0",  "tag": "v0.8.9", "asset": "pi-core-1.8.0-win32-x64.zip", "sha256": "b".repeat(64), "bytes": 42200000, "tree": "t" },
            { "name": "node",    "version": "22.19.0","tag": "v0.9.0", "asset": "node-22.19.0-win32-x64.zip",   "sha256": "c".repeat(64), "bytes": 34900000 },
            { "name": "app",     "version": "0.9.1",  "tag": "v0.9.1", "asset": "app-0.9.1-win32-x64.zip",      "sha256": "d".repeat(64), "bytes": 28123456 }
        ]
    })
    .to_string();
    let m = parse_manifest(&text).expect("合规 manifest 应解析成功");
    assert_eq!(m.version, "0.9.1");
    let names: Vec<_> = m.modules.iter().map(|x| x.name).collect();
    assert_eq!(names, ["app", "node", "pi-core", "exts"], "出来按固定序");
    let node = &m.modules[1];
    assert_eq!(
        node.tag, "v0.9.0",
        "tag 可以不等于 manifest 版本（跨 release 引用）"
    );
    assert_eq!(node.sha256, "c".repeat(64));
    assert_eq!(node.bytes, 34900000);
    assert_eq!(
        m.modules[2].sha256,
        "b".repeat(64).to_ascii_lowercase(),
        "十六进制大小写归一"
    );
}

/// format 不是 1、模块不齐、条目任何一项不合形——一律 None，绝不猜。
#[test]
fn manifest_parse_rejects_anything_not_v1() {
    let good: serde_json::Value = serde_json::from_str(
        &serde_json::json!({
            "format": 1, "version": "0.9.1",
            "modules": [
                { "name": "app", "version": "0.9.1", "tag": "v0.9.1", "asset": "app-0.9.1-win32-x64.zip", "sha256": "a".repeat(64), "bytes": 1 },
                { "name": "node", "version": "22.19.0", "tag": "v0.9.1", "asset": "node-22.19.0-win32-x64.zip", "sha256": "b".repeat(64), "bytes": 1 },
                { "name": "pi-core", "version": "1.8.0", "tag": "v0.9.1", "asset": "pi-core-1.8.0-win32-x64.zip", "sha256": "c".repeat(64), "bytes": 1 },
                { "name": "exts", "version": "0.9.1", "tag": "v0.9.1", "asset": "exts-0.9.1-win32-x64.zip", "sha256": "d".repeat(64), "bytes": 1 }
            ]
        })
        .to_string(),
    )
    .unwrap();
    assert!(
        parse_manifest(&good.to_string()).is_some(),
        "基线本身必须合规"
    );
    let bad = |twiddle: fn(&mut serde_json::Value)| {
        let mut v = good.clone();
        twiddle(&mut v);
        assert!(parse_manifest(&v.to_string()).is_none(), "应拒绝：{v}");
    };
    bad(|v| v["format"] = serde_json::json!(2));
    bad(|v| {
        v["modules"].as_array_mut().unwrap().pop();
    });
    bad(|v| v["modules"][3]["name"] = serde_json::json!("node")); // 重名 = 缺一个
    bad(|v| v["modules"][0]["tag"] = serde_json::json!("0.9.1"));
    bad(|v| v["modules"][0]["asset"] = serde_json::json!("../../etc/evil.zip"));
    bad(|v| v["modules"][0]["asset"] = serde_json::json!("app-0.9.1-win32-x64.exe"));
    bad(|v| v["modules"][1]["sha256"] = serde_json::json!("abc"));
    bad(|v| v["modules"][1]["bytes"] = serde_json::json!(0));
    bad(|v| v["modules"][2]["version"] = serde_json::json!("one.eight"));
    assert!(parse_manifest("not json").is_none());
    assert!(parse_manifest("{\"format\":1}").is_none());
}

// --- 模块戳与计划 ----------------------------------------------------------------

#[test]
fn stamp_roundtrip_and_plan_split() {
    let dir = temp_dir("stamp");
    let files = vec![
        ("node.exe".to_string(), 17u64),
        ("vendor/pi/启动说明.txt".to_string(), 5),
    ];
    let mut stamp = ModuleStamp::default();
    stamp.0.insert(
        "node".into(),
        StampEntry {
            sha256: "a".repeat(64),
            files: files.clone(),
        },
    );
    write_module_stamp(&dir, &stamp).unwrap();
    assert!(
        dir.join(".payload-modules.json").is_file(),
        "戳文件名是两侧契约"
    );
    let read = read_module_stamp(&dir).unwrap();
    assert_eq!(read.get("node").unwrap().sha256, "a".repeat(64));
    assert_eq!(read.get("node").unwrap().files, files);
    assert!(read.get("app").is_none(), "没写的模块不凭空出现");

    // 计划：只有 sha256 对得上的模块复用
    let site = dir.join("site");
    let m = publish(&site, "9.9.1", &four_modules("9.9.1", b"exe"));
    let node_sha = m.modules[1].sha256.clone();
    stamp.0.get_mut("node").unwrap().sha256 = node_sha.clone();
    let plan = plan_modules(&m, Some(&stamp));
    assert_eq!(plan[0], ModulePlan::Download, "app：戳里没有 → 下载");
    assert_eq!(plan[1], ModulePlan::Reuse(files), "node：sha 相同 → 复用");
    assert_eq!(plan[2], ModulePlan::Download);
    stamp.0.get_mut("node").unwrap().sha256 = "f".repeat(64);
    assert_eq!(
        plan_modules(&m, Some(&stamp))[1],
        ModulePlan::Download,
        "sha 不同 → 下载"
    );
    stamp.0.get_mut("node").unwrap().sha256 = node_sha;
    stamp.0.get_mut("node").unwrap().files = Vec::new();
    assert_eq!(
        plan_modules(&m, Some(&stamp))[1],
        ModulePlan::Download,
        "清单为空的戳不可信 → 下载"
    );
    assert!(
        plan_modules(&m, None)
            .iter()
            .all(|p| *p == ModulePlan::Download),
        "老载荷无戳 → 全模块当变更（不报错）"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 戳里混进越界路径：丢那一条（该模块按变更处理），别的模块照常。
#[test]
fn stamp_drops_modules_with_unsafe_paths() {
    let dir = temp_dir("stamp-unsafe");
    std::fs::write(
        dir.join(".payload-modules.json"),
        serde_json::json!({
            "node": { "sha256": "a".repeat(64), "files": [["../../outside.exe", 1]] },
            "exts": { "sha256": "b".repeat(64), "files": [["extensions/x/index.mjs", 3]] }
        })
        .to_string(),
    )
    .unwrap();
    let read = read_module_stamp(&dir).unwrap();
    assert!(read.get("node").is_none(), "上跳路径的模块整条丢弃");
    assert_eq!(read.get("exts").unwrap().files.len(), 1);
    assert!(
        read_module_stamp(&dir.join("nowhere")).is_none(),
        "缺文件 = 无戳"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// --- 本地复用 --------------------------------------------------------------------

/// 硬链接优先；链接不成回退 copy，并报出回退拷贝的文件（新 inode，要 touch）。
/// 成因用「硬链接数到顶」——NTFS 单文件上限 1023，是本机能稳定复现的唯一成因
///（占用挡不住 `CreateHardLink`，见 `reuse_links_running_image`）。
#[cfg(windows)]
#[test]
fn reuse_links_files_and_falls_back_to_copy() {
    let dir = temp_dir("reuse");
    let (src, dst) = (dir.join("me"), dir.join("x"));
    std::fs::create_dir_all(src.join("vendor/pi")).unwrap();
    std::fs::write(src.join("node.exe"), b"busy-node").unwrap();
    std::fs::write(src.join("vendor/pi/VERSION"), b"1.8.0\n").unwrap();
    fill_hard_links(&src.join("node.exe"), &dir);
    let files = vec![
        ("node.exe".to_string(), b"busy-node".len() as u64),
        ("vendor/pi/VERSION".to_string(), 6),
    ];
    let out = reuse_module(&src, &dst, &files).unwrap_or_else(|(why, _)| panic!("{why}"));
    assert_eq!(out.linked, 1, "没到顶的文件走硬链接");
    assert_eq!(out.copied, 1, "硬链接不成回退 copy");
    assert_eq!(out.fresh, ["node.exe"], "回退拷贝的是新 inode，要 touch");
    assert!(same_file(
        &src.join("vendor/pi/VERSION"),
        &dst.join("vendor/pi/VERSION")
    ));
    assert!(!same_file(&src.join("node.exe"), &dst.join("node.exe")));
    assert_eq!(std::fs::read(dst.join("node.exe")).unwrap(), b"busy-node");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 运行中的 exe 镜像照样能硬链接：`CreateHardLink` 只要写属性权限，不参与共享
/// 模式检查。拿本测试进程自己的镜像试——复用不会被「文件在用」挡住（node.exe 正
/// 是更新时还在跑的那个）。
#[cfg(windows)]
#[test]
fn reuse_links_running_image() {
    let exe = std::env::current_exe().unwrap();
    // 硬链接不跨卷：落点放镜像旁边（target/），不放 %TEMP%
    let dir = exe.parent().unwrap().join(scratch_name("reuse-running"));
    let _ = std::fs::remove_dir_all(&dir);
    let files = vec![(
        exe.file_name().unwrap().to_string_lossy().to_string(),
        std::fs::metadata(&exe).unwrap().len(),
    )];
    let out = reuse_module(exe.parent().unwrap(), &dir.join("x"), &files)
        .unwrap_or_else(|(why, _)| panic!("{why}"));
    assert_eq!((out.linked, out.copied), (1, 0), "运行中的镜像走硬链接");
    assert!(same_file(
        &exe,
        &dir.join("x").join(exe.file_name().unwrap())
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 清单对不上（文件缺失 / 字节数不符）→ Err，并报出已落进组装树的文件供撤掉。
#[test]
fn reuse_reports_missing_and_size_mismatch() {
    let dir = temp_dir("reuse-mismatch");
    let (src, dst) = (dir.join("me"), dir.join("x"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.js"), b"aaa").unwrap();
    std::fs::create_dir_all(&dst).unwrap();

    let (why, placed) = reuse_module(&src, &dst, &[("a.js".into(), 3), ("gone.js".into(), 1)])
        .expect_err("缺文件必须报错");
    assert!(why.contains("gone.js") && why.contains("读不到"), "{why}");
    assert_eq!(placed, [("a.js".to_string(), 3u64)], "已落的文件要报回去");
    assert!(dst.join("a.js").exists(), "撤不撤由调用方决定");

    let (why, placed) =
        reuse_module(&src, &dst, &[("a.js".into(), 99)]).expect_err("字节数不符必须报错");
    assert!(why.contains("字节数不符"), "{why}");
    assert!(placed.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn progress_window_math() {
    assert_eq!(pct_of(0, 0), 0, "total 为 0 不得除零");
    assert_eq!(pct_of(0, 200), 0);
    assert_eq!(pct_of(50, 200), 25);
    assert_eq!(pct_of(200, 200), 100);
    assert_eq!(pct_of(300, 200), 100, "钳到 100");
    assert_eq!(
        ProgressWindow::SINGLE,
        ProgressWindow::default(),
        "单文件口径 = 关窗"
    );
}
