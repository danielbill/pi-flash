//! 落位管线（081）：下载 + SHA-256 校验 + 解压到新载荷目录 `<root>/<基名>-<版本>/`
//!（版本戳最后写）+ 触达预热 + 稳定入口预拷 + pif-secret/pi 指针注册 + 更新日志
//! 缓存。自 fetch.rs 切出（itlq.9 超规拆分，纯结构搬移）。
//!
//! 080-模块化载荷更新起有两条通道，落位收尾共用（`finalize_payload`）：
//! - 模块化通道 `stage_update_modules_cfg`：只下变更模块，未变模块比对本地模块戳
//!   的文件清单后硬链接复用；
//! - 整包通道 `stage_update_in`：manifest 拉 404 / format 不识别、或模块化通道任一步
//!   失败时的回落路径（迁移期整包照常发），旧版更新器的行为原样保留。
//! 选路在 `stage_update_best`。

use super::*;
use std::path::{Path, PathBuf};

pub(crate) fn stage_update(rel: &ReleaseInfo) -> Result<String, String> {
    let me = my_exe_dir().ok_or("无法定位当前载荷目录")?;
    stage_update_best(&me, rel)
}

/// 选路（规范 §6 / §8）：拉得到 manifest 就走模块化通道；拉 404 / format 不识别 /
/// 形状不合规 → 回落整包。模块化通道内**任何一步失败**同样回落整包（模块资产 404
///——含被引用的旧 release 资产被清、哈希不符、解压失败）：迁移期整包每版照常发布，
/// 没理由让一次更新失败。下载源走 download_bases()（测试用 PI_FLASH_MIRROR 定向
/// 本地假源）。
pub(crate) fn stage_update_best(me: &Path, rel: &ReleaseInfo) -> Result<String, String> {
    let manifest = match fetch_manifest(&version_key_string(&rel.version)) {
        Ok(m) => m,
        Err(why) => {
            eprintln!("[updater] manifest 不可用（{why}），回落整包");
            return stage_update_in(me, rel);
        }
    };
    let staged = stage_update_modules_cfg(
        me,
        rel,
        &manifest,
        &download_bases(),
        speed_probe(),
        min_speed_bps(),
    );
    match staged {
        Ok(v) => Ok(v),
        Err(why) => {
            eprintln!("[updater] 模块化更新失败（{why}），回落整包");
            stage_update_in(me, rel)
        }
    }
}

/// 整包通道（回落路径）：下载 + SHA-256 校验（sidecar → SHA256SUMS 兜底，080 §3.2
/// 同序）+ 解压到新的载荷目录 `<root>/<基名>-<版本>/`（版本戳最后写）。成功返回
/// 版本号。落位目标就是「更新后要运行的目录」——没有 rename、没有标记文件。
///
/// 显式传入**当前载荷目录**的版本（测试注入用：测试进程的 current_exe 指向
/// target/，不隔离）。下载源仍走 download_bases()（测试用 PI_FLASH_MIRROR
/// 定向本地假源）。
pub(crate) fn stage_update_in(me: &Path, rel: &ReleaseInfo) -> Result<String, String> {
    let root = install_root(me)?;
    let ver = version_key_string(&rel.version);
    let target = payload_target(me, &root, &ver)?;
    let tmp = fresh_tmp(&root)?;
    std::fs::create_dir_all(tmp.join("x")).map_err(|e| format!("{e}"))?;

    let result = (|| -> Result<(), String> {
        let asset = asset_name(&ver);
        let zip_path = tmp.join(&asset);

        set_phase(PHASE_DOWNLOAD);
        // 下载（测速自动换源：直连慢/挂就按序切镜像），边下边算 SHA-256
        let (zip_hash, chosen) = download_mirrored(&asset, &zip_path, &ver)?;

        // 校验和：直连优先钉定官方哈希（zip 走镜像时防串包）→ 命中源兜底；
        // sidecar 404 → SHA256SUMS 兜底
        let expected = {
            let mut found = None;
            let mut bases = vec![RELEASES_DOWNLOAD_BASE.to_string()];
            if chosen != RELEASES_DOWNLOAD_BASE {
                bases.push(chosen);
            }
            'outer: for b in &bases {
                for suffix in [format!("{asset}.sha256"), "SHA256SUMS".to_string()] {
                    match fetch_text(&format!("{b}/v{ver}/{suffix}")) {
                        Ok(text) => {
                            if let Some(h) = parse_hash_for(&text, &asset) {
                                found = Some(h);
                                break 'outer;
                            }
                        }
                        Err(_) => continue, // 404 / 网络抖动 → 试下一个来源
                    }
                }
            }
            found.ok_or_else(|| format!("release 资产里找不到 {asset} 的 SHA-256，放弃安装"))?
        };
        if zip_hash != expected {
            return Err(format!("SHA-256 不符（期望 {expected}，实际 {zip_hash}）"));
        }

        set_phase(PHASE_EXTRACT);
        extract_zip(&zip_path, &tmp.join("x"))?;
        let content =
            locate_content_root(&tmp.join("x")).ok_or("载荷结构异常：找不到 pi-flash.exe")?;

        // 上一轮半截的同版本目录先清（解压中断/被清），再 rename 成最终目录
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&content, &target).map_err(|e| format!("载荷落位失败：{e}"))?;

        finalize_payload(&root, me, &target, &ver, rel, None, Touch::WholeTree)
    })();

    set_phase(PHASE_IDLE);
    let _ = std::fs::remove_dir_all(&tmp);
    result.map(|_| ver)
}

/// 模块化通道（规范 §6）：计划 → 未变模块比对本地清单后硬链接复用 → 变更模块逐个
/// 下载（按模块自己的 tag 拼 URL、manifest.sha256 钉死）并解压进组装树 → 组装树
/// rename 成新载荷目录 → 只 touch 新落盘的文件 → 写模块戳 + 版本戳。下载源与测速
/// 参数显式传入（运行期入口走 download_bases()，测试注入本地假源）。
pub(crate) fn stage_update_modules_cfg(
    me: &Path,
    rel: &ReleaseInfo,
    manifest: &ModuleManifest,
    bases: &[String],
    probe: Duration,
    min_bps: f64,
) -> Result<String, String> {
    let root = install_root(me)?;
    let ver = version_key_string(&rel.version);
    if manifest.version != ver {
        return Err(format!(
            "manifest 版本 {} 与 release v{ver} 不符",
            manifest.version
        ));
    }
    let target = payload_target(me, &root, &ver)?;
    let tmp = fresh_tmp(&root)?;
    // 组装树：四个模块的路径空间互不相交，变更模块解压进来、未变模块链接进来
    let x = tmp.join("x");

    let result = (|| -> Result<ModuleStamp, String> {
        std::fs::create_dir_all(&x).map_err(|e| format!("{e}"))?;

        // ① 计划：逐模块比对 sha256。老载荷没有模块戳 → 全模块当「变更」（不报错不提示）
        let mut plan = plan_modules(manifest, read_module_stamp(me).as_ref());

        // ② 未变模块先落组装树：逐文件比对 + 硬链接（失败回退 copy）；任一文件对不上
        // → 该模块降级为下载，已落进去的撤掉
        let mut fresh: Vec<String> = Vec::new();
        for i in 0..plan.len() {
            let ModulePlan::Reuse(files) = &plan[i] else {
                continue;
            };
            let name = manifest.modules[i].name;
            match reuse_module(me, &x, files) {
                Ok(done) => {
                    eprintln!(
                        "[updater] {name} 未变，复用本地：硬链接 {}、拷贝 {}",
                        done.linked, done.copied
                    );
                    fresh.extend(done.fresh);
                }
                Err((why, placed)) => {
                    for (rel, _) in &placed {
                        let _ = std::fs::remove_file(x.join(rel));
                    }
                    eprintln!("[updater] {name} 本地清单对不上（{why}），改为下载");
                    plan[i] = ModulePlan::Download;
                }
            }
        }

        // ③ 变更模块逐个下载（串行）。进度按 manifest 字节数加权到 Σ changed。
        let downloads: Vec<usize> = (0..plan.len())
            .filter(|&i| plan[i] == ModulePlan::Download)
            .collect();
        let total: u64 = downloads.iter().map(|&i| manifest.modules[i].bytes).sum();
        let mut done_before = 0u64;
        // (模块下标, zip 路径, zip 目录里的文件清单)
        let mut fetched: Vec<(usize, PathBuf, FileList)> = Vec::new();
        set_phase(PHASE_DOWNLOAD);
        for &i in &downloads {
            let m = &manifest.modules[i];
            let zip_path = tmp.join(format!("mod-{}.zip", m.name));
            // 跨 release 引用：模块的 tag 是它字节所属的 release，URL 按 tag 拼、
            // 不按 manifest 的 version；哈希以 manifest 为准，不再走 sidecar 链
            eprintln!(
                "[updater] 下载 {}（组件 v{} @ {}，{} 字节）",
                m.asset, m.version, m.tag, m.bytes
            );
            let (hash, _) = download_mirrored_win(
                &m.asset,
                &zip_path,
                m.tag.trim_start_matches('v'),
                bases,
                probe,
                min_bps,
                ProgressWindow { done_before, total },
            )?;
            if hash != m.sha256 {
                return Err(format!(
                    "{} SHA-256 不符（期望 {}，实际 {hash}）",
                    m.asset, m.sha256
                ));
            }
            let files = zip_file_list(&zip_path)?;
            fetched.push((i, zip_path, files));
            done_before += m.bytes;
        }

        // ④ 解压：百分比按解压后字节数加权
        set_phase(PHASE_EXTRACT);
        let x_total: u64 = fetched
            .iter()
            .map(|(_, _, l)| l.iter().map(|f| f.1).sum::<u64>())
            .sum();
        let mut x_before = 0u64;
        for (_, zip_path, files) in &fetched {
            extract_zip_win(
                zip_path,
                &x,
                ProgressWindow {
                    done_before: x_before,
                    total: x_total,
                },
            )?;
            x_before += files.iter().map(|f| f.1).sum::<u64>();
        }

        // ⑤ 组装树 rename 成新载荷目录（上一轮半截的同版本目录先清）
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&x, &target).map_err(|e| format!("载荷落位失败：{e}"))?;

        // ⑥ 模块戳：未变模块沿用戳里的清单，变更模块用 zip 目录
        let mut stamp = ModuleStamp::default();
        for (i, p) in plan.iter().enumerate() {
            let files = match p {
                ModulePlan::Reuse(files) => files.clone(),
                ModulePlan::Download => fetched
                    .iter()
                    .find(|(j, _, _)| *j == i)
                    .map_or_else(Vec::new, |(_, _, l)| l.clone()),
            };
            stamp.0.insert(
                manifest.modules[i].name.to_string(),
                StampEntry {
                    sha256: manifest.modules[i].sha256.clone(),
                    files,
                },
            );
        }
        // 只 touch 新落盘的文件（解压出来的 + 回退拷贝的）：硬链接与旧文件同 inode，
        // 杀软已扫过
        let mut touch = fresh;
        for (_, _, files) in &fetched {
            touch.extend(files.iter().map(|f| f.0.clone()));
        }
        finalize_payload(
            &root,
            me,
            &target,
            &ver,
            rel,
            Some(&stamp),
            Touch::Files(&touch),
        )?;
        Ok(stamp)
    })();

    set_phase(PHASE_IDLE);
    let _ = std::fs::remove_dir_all(&tmp);
    result.map(|_| ver)
}

// ---------------------------------------------------------------------------
// 共用件
// ---------------------------------------------------------------------------

/// 安装根 = 当前载荷目录的父目录（`<root>/payload…/`）。
fn install_root(me: &Path) -> Result<PathBuf, String> {
    me.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "无法定位安装根目录".to_string())
}

/// 新载荷目录 `<root>/<基名>-<版本>`；就是当前运行目录则拒绝（防自覆盖）。
fn payload_target(me: &Path, root: &Path, ver: &str) -> Result<PathBuf, String> {
    let stem = base_name(&me.file_name().unwrap_or_default().to_string_lossy());
    let target = root.join(format!("{stem}-{ver}"));
    if target == me {
        return Err(format!("目标目录就是当前运行目录（v{ver}），拒绝覆盖"));
    }
    Ok(target)
}

/// 下载 / 组装用的临时目录（每次开头清一次上一轮的残骸）。
fn fresh_tmp(root: &Path) -> Result<PathBuf, String> {
    let tmp = root.join(format!("update.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{e}"))?;
    Ok(tmp)
}

/// 落位后要 touch 的范围：整包通道触全树；模块化通道只触新落盘的文件。
enum Touch<'a> {
    WholeTree,
    Files(&'a [String]),
}

/// 落位收尾（两条通道共用，行为不变）：把新文件的「首次打开」成本花掉 → 写模块戳
///（模块化通道才有）→ 写版本戳（**最后写**：戳在 = 装好且成本已付）→ 稳定入口
/// 预拷 → pif-secret / pi 指针注册 → 更新日志缓存。
fn finalize_payload(
    root: &Path,
    me: &Path,
    target: &Path,
    ver: &str,
    rel: &ReleaseInfo,
    module_stamp: Option<&ModuleStamp>,
    touch: Touch<'_>,
) -> Result<(), String> {
    // 安装阶段把成本花完：每个新文件读一遍，然后才写版本戳。有戳 = 装好且
    // 成本已付（点重启、以后每次打开都是秒开）；没戳 = 没装（交接不用它，
    // 下次重装）。
    match touch {
        Touch::WholeTree => {
            touch_tree(target);
        }
        Touch::Files(list) if !list.is_empty() => {
            touch_paths(target, list);
        }
        Touch::Files(_) => {}
    }
    if let Some(stamp) = module_stamp {
        write_module_stamp(target, stamp)?;
    }
    std::fs::write(target.join(".payload-version"), format!("{ver}\n"))
        .map_err(|e| format!("写版本戳失败：{e}"))?;

    // T1 预拷（ab0c 优化，release only）：趁老进程锁不住大部分文件，后台
    // 把新载荷尽量刷进稳定入口 `payload\`——锁住的记 `.payload-stage` 标
    // 记，首启 refresh_stable_entry 按清单收尾。debug 构建不碰安装树（与
    // win_pin / 自愈同纪律），e2e 夹具也不受扰动。
    if !cfg!(debug_assertions) {
        let precopy_root = root.to_path_buf();
        let precopy_me = me.to_path_buf();
        let precopy_target = target.to_path_buf();
        let precopy_ver = ver.to_string();
        let _ = std::thread::Builder::new()
            .name("precopy".into())
            .spawn(move || {
                precopy_stable_entry(&precopy_root, &precopy_me, &precopy_target, &precopy_ver);
            });
    }

    // 051：新载荷落位后顺手确保 pif-secret 稳定安装（幂等毫秒级）——
    // 版本化载荷目录随升级漂移，helper 的归宿永远是用户级 PATH 目录。
    let _ = pi_link::register_to_sys::ensure_installed();
    // 081：内置 pi 内核注册为系统全局 `pi`——指针直接指向 **staged 新载
    // 荷**（交接后用户敲 `pi` 即新内核）。旧包没有 pi.exe → 复制静默跳
    // 过、指针照写，下版起效。
    let node = {
        let bundled = target.join("node.exe");
        if bundled.is_file() {
            bundled.to_string_lossy().into_owned()
        } else {
            pi_link::vendor::node_bin()
        }
    };
    let _ = pi_link::register_to_sys::ensure_pi_shim(
        &node,
        &target
            .join(pi_link::vendor::VENDOR_DIR_NAME)
            .join(pi_link::vendor::NODE_MODULES_REL),
    );

    // 更新日志缓存（重启后的更新日志页直接读本地）
    if !rel.body.is_empty() {
        if let Some(p) = pi_link::paths::changelog_cache_file(ver) {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&p, &rel.body);
        }
    }
    Ok(())
}
