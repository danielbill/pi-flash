# 080-模块化载荷更新 T3：exe 更新器模块化组装（manifest 选路 + 硬链接复用 + 回落整包）

bd：pi-flash-utxo。规范：`docs/模块设计/080-软件分发/080-模块化载荷更新.md` §4-§6、§8
（实施中回写的缺口见该文 §4 取源细则、§5 / §6 / §8 与附录 C）。

## 做了什么

| 文件 | 改动 |
|---|---|
| `crates/app/src/services/updater/modules.rs`（新） | manifest 解析（format / 四模块 / 条目逐项验形）、本地模块戳 `.payload-modules.json` 读写、changed / unchanged 计划切分、未变模块复用（逐文件比对 + 硬链接，失败回退 copy）、zip 目录取文件清单 |
| `crates/app/src/services/updater/modules/tests.rs`（新） | 下述全部用例与夹具（本地假源 + 真 zip + 请求日志） |
| `crates/app/src/services/updater/fetch.rs` | `fetch_manifest`：直连 404 是权威结论不问镜像、`PI_FLASH_MIRROR` 只问它；取到但不合形同样报错 |
| `crates/app/src/services/updater/download.rs` | `ProgressWindow { done_before, total }`：多模块串行下载时百分比按 manifest 字节数加权到整条流水线；解压按解压后字节数加权 |
| `crates/app/src/services/updater/stage.rs` | 选路 `stage_update_best`（manifest 不可用或模块化通道任一步失败 → 整包）；模块化管线 `stage_update_modules_cfg`；两条通道的收尾共用 `finalize_payload`；现 `stage_update_in` 原样保留为回落 |
| `crates/app/src/services/updater/payload.rs` | `touch_paths`：只触本次新落盘的文件（硬链接文件跳过） |

## 自动化

```bash
cargo test -p app --bin pi-flash updater
```

`updater::modules::tests` 17 项 + updater 其余原有用例（整包通道回归，行为不变）。

| 组 | 用例 | 断言要点 |
|---|---|---|
| manifest 解析 | `manifest_parse_accepts_valid_and_canonicalizes_order` | 顺序任意出来按固定序；tag 可跨 release；哈希大小写归一 |
| | `manifest_parse_rejects_anything_not_v1` | format≠1 / 模块不齐 / 重名 / tag 无 v 头 / 资产名带路径或非 zip / 哈希长度不对 / bytes=0 / 版本非数字段 → 一律 None |
| 模块戳与计划 | `stamp_roundtrip_and_plan_split` | 读写往返；sha 相同才复用；清单为空的戳不可信；无戳全模块当变更 |
| | `stamp_drops_modules_with_unsafe_paths` | 上跳路径的模块整条丢弃，别的模块照常 |
| 本地复用 | `reuse_links_files_and_falls_back_to_copy` | 灌满硬链接数（NTFS 单文件 1023）→ 那个文件回退 copy 并进 `fresh`，其余硬链接 |
| | `reuse_links_running_image` | 运行中的 exe 镜像（测试进程自身）照样硬链接 |
| | `reuse_reports_missing_and_size_mismatch` | 缺文件 / 字节数不符 → Err + 报出已落文件 |
| 落位端到端 | `first_install_without_stamp_downloads_all_modules` | 请求 = manifest + 四模块 zip（无整包）；落位树 = 四模块并集；两戳就位；交接认账；无残骸 |
| | `update_reuses_unchanged_modules_by_hardlink` | 只变 app：请求 = manifest + app zip；未变模块与旧载荷同 inode；未变模块资产名沿用首发版本 |
| | `update_downloads_module_when_local_files_mismatch` | 被删 / 被截短的模块按各自 tag 回炉下载，其余不动 |
| | `update_falls_back_to_copy_when_hard_link_fails` | 硬链接不成 → copy，模块照样不下载，落位树齐全 |
| 回落整包 | `manifest_missing_or_unknown_format_falls_back_to_full_zip` | manifest 404：请求序与旧版一致，不写模块戳 |
| | `manifest_unknown_format_falls_back_to_full_zip` | format=2 同样回落 |
| | `module_hash_mismatch_falls_back_to_full_zip` | 哈希不符后不再下后续模块，整包装上 |
| | `module_asset_404_falls_back_to_full_zip` | 被引用的模块资产 404 → 整包装上 |
| | `both_channels_failing_leave_no_trace` | 报最终失败；旧载荷原样；无新目录 / 无残骸 |
| 进度 | `progress_window_math` | `pct_of` 除零 / 钳顶 |

夹具：`%TEMP%\pf-upd-mod-*`，本地多请求静态站（请求落日志，断言请求序列），不联网。
端到端用例持 `PROGRESS_LOCK`（`PI_FLASH_MIRROR` 是进程级环境变量，与 `updater::tests`
同套路）。`reuse_links_running_image` 的落点在测试二进制旁（硬链接不跨卷，`%TEMP%` 在 C:
而 target 在 D:）。

改动 `crates/app/src/services/updater/**` 后：上表跑绿 + `cargo test -p pi-link` +
`cargo build --release -p app -p pi-link --bin pi-flash --bin pif-secret --bin pi`。

## 实测记录（2026-12-05）

| 项 | 结果 |
|---|---|
| updater 用例 | 47 过 / 0 败 / 2 忽略（原有忽略项）；新增 17 项约 5 s，其中两次灌满 1023 个硬链接占大部分 |
| 占用 vs 硬链接 | `FILE_SHARE_READ` 独占共享的文件、运行中的 exe 镜像都能建硬链接（`CreateHardLink` 不参与共享模式检查）——规范 §6 原文把「占用」列为失败成因，已回写附录 C #2 |
| 硬链接开销 | 0.63-0.72 ms/文件（串行），8 / 16 worker 并行 0.77 / 0.92 ms/文件（无增益）；拷贝 1.2-1.3 ms/文件 |

## 人工验收

1. 真实升级一版：日志出现「下载 app-…（组件 v… @ v…）」「node 未变，复用本地：硬链接 1、
   拷贝 0」等行；新载荷目录下 `.payload-modules.json` 与 `.payload-version` 同在。
2. 在资源管理器里对旧 / 新载荷的 `node.exe` 执行 `fsutil hardlink list`，两条路径同列。
3. 下下版只改 Rust 侧：更新日志只有 manifest + app zip 两个请求。
