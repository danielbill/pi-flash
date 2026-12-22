# Rust / 工具链工程杂项

覆盖全仓（crates/**、脚本、手工流程），不专属于某个模块。随踩随补。

- **Windows PowerShell 5.1 读无 BOM 的 UTF-8 `.ps1` 会按 ANSI（本机 GBK）解**：脚本里的中文字符串会炸成
  `TerminatorExpectedAtEndOfString`（解析期就挂）。`.ps1` 要么带 UTF-8 BOM，要么内部只用 ASCII（`-File` 跑时；
  `-Command` 走另一条路，不受影响）。
- **删除须进回收站**（仓库规则）：MSYS `rm` 不进回收站；用 PowerShell 的
  `[Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile/DeleteDirectory($p,'OnlyErrorDialogs','SendToRecycleBin')`
  （先 `Add-Type -AssemblyName Microsoft.VisualBasic`）。一批小文件先 `Move-Item` 打进一个临时目录再整包回收，
  回收站里只留一条记录。
- 大补丁用脚本文件，勿用 bash heredoc（会静默截断）；方法链中间插入语句后漏/多 `),` → 结构性编译错误。
- `gen` 是 edition 2024 保留字。
- python 脚本整文件重写会把 CRLF 翻成 LF：改前探 `\r`、写回保原行尾；子串替换锚点带行首 `\n` 防缩进误匹配。
- Windows 路径：`Path::components()` RootDir 保留原始分隔符（不可做路径 key）；盘符大小写双写（`d:\` vs `D:\`）跨写方真实存在 → 归一化键小写化（pi-link `path_key`）。
- 深递归 JSON 测试（deep_tree）在 Windows 默认测试栈溢出：**已修**——用例内自抬 `stack_size(32MB)`（bead 0bk），`cargo test -p pi-link` 裸跑即绿，`RUST_MIN_STACK` 绕道已废。生产侧 pi-rpc-reader 显式 16MB（`get_tree` 深嵌套 + Value 递归析构都在这条线程）；解析入口 `json.rs` 故意不限深（限深会复发「整行丢弃 → fork 按钮失灵」）。
- UI 自动化断言交互 bug 必须走**真实按键链**（`input.keys`）：直调 setter 测不出 on_change 类缺陷（菜单 latch 泄漏即漏测案例）。
- **git-bash 的 `grep -i -F --` 会 core dump**（GNU grep 3.0 / MSYS，SIGABRT，退出码 134）：`grep -qiF -- pat` / `grep -iF -- pat` 必崩（`-qF --`、`-qi`、`-q` 都正常）。脚本里做「路径子串包含」判断不要用 grep，用 bash `case "${line,,}" in *"${pat,,}"*)`——轮询里顺带省掉反复起进程的开销（`scripts/upd-e2e.sh` 实录）。
- **改脚本/文档别把行尾换行吃了**：`edit` 的 oldText 带 `\n` 而 newText 不带，会把两行并成一行。`scripts/upd-e2e.sh` 里 `$PUI shot …` 那行曾被并进前一行 `… || bad …` 的尾部，而 `A && B || C && D` 的链式求值照样打印 ✓ ——**假绿**。测试脚本改完必须 `bash -n` + 真跑一遍数断言（本次就是靠「断言数 19/19 但 PNG 不在」才发现）。

## 测试挂死排查：先怀疑测试自己，再看环境（2026-12-03 实锤）

048 P2 期间一个 6 行测试（`failed_state_is_retryable`）被报「running over 60 seconds」，
前后两小时被误判为 Defender 扫描 / cargo 抢锁 / 并行干扰。真实原因三条，全是可自查的：

1. **std Mutex 自死锁**：测试持着 `state.lock()` 的 guard 又调 `is_ready_state()`
   （内部再锁同一把**不可重入**的锁）→ 永久阻塞。写法错误在于**把 guard 活过了断言**。
   规范：`assert!` 里不要出现会再取同一把锁的方法；需要断言时先 `drop(guard)`
   或写回 `*pool.state.lock().unwrap() = …`（临时 guard 语句末即释放）。
   生产代码同型隐患：`ensure_ready` 持 state 锁调 `start_demux`，而后者在
   线程创建失败分支里又锁 state——已改为 `start_demux -> bool`，失败态由持锁方置。
2. **`timeout` / 任务 kill 只杀 cargo，不杀测试 exe**：僵尸测试进程仍占着
   `deps/pi_link-<hash>.exe` → 下一次 `link.exe` **LNK1104**（看起来像编译问题）；
   同时它继承着管道写端，`shell → cargo` 的 pipeline **永不关闭**，后台任务于是
   「永远不结束、永远不发完成通知」（实测 `timeout 300` 的任务跑到 658s 才收尾，
   是我手动 `taskkill` 关的管道）。症状：0B 输出 + 任务卡死不退。
   处置：`tasklist | grep -i pi_link` 杀残留 exe，再重跑。
3. **长任务不要用 `| tail -N` / `| grep` 包裹**：管道**块缓冲**，cargo 不退出就
   0 字节输出，被杀即 0B、无从判断「编译未完成」还是「测试挂」。要么直出（`2>&1`
   落文件），要么先 `cargo build --tests` 单独编译、再跑测试，把「编译吃超时」
   和「测试挂」两件事分开。

口诀：**先把测试进程杀净、单跑该测试（精确路径 `mod::tests::fn -- --exact`）、
拿干净输出；别在「测试体看起来无阻塞」的直觉上往环境上推。**

## target/ 磁盘占用（实测 26G 膨胀的教训）

- **deps/ 与 incremental/ 会无限囤积**：同一 crate 按指纹（feature/参数不同即换 hash）囤好几份副本，cargo 只偶尔清旧的。长期开发后 `target/debug` 膨胀到 26G（deps 15G + incremental 7.4G），大头是陈旧指纹而非当前构建。定期 `cargo clean`（或直接删这两个子目录）即可，全部可再生，无损源码。
- **多会话共用同一 target/**：agent 会话、编辑器 rust-analyzer、手动 `CARGO_INCREMENTAL=1` 的构建都会往里写。清理后“又长出来”不奇怪——先查有没有活跃 cargo/rustc/rust-analyzer 进程再删，别删正在写的缓存。
  **症状**：另一会话正在跑 `cargo test` 时，本会话重新链接会以 `LNK1104: cannot open file '…\deps\pi_flash-<hash>.exe'` 失败——同名测试二进制正被对方执行中。看到 LNK1104（而非编译错误）就是撞车：等对方跑完重试，别改代码。
- **2026-10 配置决策**：`[profile.dev] incremental = false`（根 Cargo.toml），incremental/ 常驻从 ~7G 砍到 0；代价是改动所在 crate 重编译慢 20~40%，快迭代临时 `CARGO_INCREMENTAL=1`（env 覆盖 profile），用完记得会重新囤。deps/ 瘦身早有铺垫（`[profile.dev.package."*"] debug = false`），勿动 gpui/gpui-component 的 `debug = 1`（断点进 vendor 内部用）。

## 发版脚本（scripts/release.sh）踩过的坑

- **esbuild 路径会随 npm hoist 变**：断言原写死 `node_modules/@earendil-works/pi-coding-agent/node_modules/@esbuild`，新版 pi 把 `@esbuild/win32-x64` 提升到 `vendor/pi/node_modules/@esbuild` → 裁非宿主平台那步整脚失败。两处都认（先试嵌套再回落顶层）。
- **烟测「启动零输出」与更新探查鸡生蛋**：release 构建默认跑更新检查（`PI_FLASH_UPDATE_CHECK` 未设时 `!cfg!(debug_assertions)` 为真），而 GitHub Release 还没建时 `/releases/latest` 必 404 → `eprintln!("[updater] 检查更新失败…")` 把门禁打红。烟测须 `export PI_FLASH_UPDATE_CHECK=0`（门禁只验启动，不验更新）。
- **CHANGELOG 收编不能假设首行是版本段**：文件顶部的 `# 更新日志` 标题 + 说明段会被原 `tail -n +2` 吃掉，且同版本段已存在时会写出两份 → 已改成幂等 `upsert_section`（同版本段原地替换，否则插到首个 `## [` 之前，前言原样保留）。收编前还要去**段首空行**，否则 `<!-- EN -->` 前后空行会在英文段标题下多出一行。
- 烟测**只按 PID 杀自己的隔离实例**（0.6.1 后）：`/proc/$!/winpid` 取 Windows PID → `taskkill //PID … //T //F`，在跑的用户实例不受波及。历史：旧版 `taskkill //IM pi-flash.exe //F` 杀全部同名实例（草稿/回合会丢），当时要求发版前用户自己优雅关实例。**隔离的只是数据目录**：release 构建每次启动都做用户级注册（pif-secret / pi shim 入 `%LOCALAPPDATA%\pi-flash\bin`，`pi-target.json` 把全局 `pi` 指向**本载荷所在目录**），无开关——发版日烟测后命令行 `pi` 跑的是 `dist\pi-flash` 那份，下次启动正式版自愈归位；手工验证烟测段前先备份该指针文件，验完按字节还原。
- **拆文件必须同步重写 ui-raw 基线路径（两次踩坑：4b284fcc、0.5.0 发版前）**：check_arch §4 按**路径逐条**比对基线，「超规文件全拆 ≤500 行」把代码搬进目录模块后，旧路径消失按 0 计、新路径无档按新增计 → 40+ 文件全红，看似债暴涨实为漂移。判别法：在发版 tag 的 worktree 上跑 `python -I scripts/check_ui_raw.py --list` 对账总量——**总账不涨（甚至下降）= 纯漂移**，走「所有者确认 → `--update-baseline` 重写」；总账真涨才算新增违规。agent 不得自行刷基线，对账数字须写进 commit message 备案。**0.5.0 后基线卫生已机器化**：check_ui_raw.py 对「基线键指向不存在文件」直接硬失败，拆分当场红，不再攒到发版日对账。
- **打包现场预清理 + 体积硬守卫（0.5.0 实录）**：extensions/pf-subagents/target-check（CARGO_TARGET_DIR 检查缓存 4.3GB）随 `cp -r` 进包，90MB → 1.4GB，靠人眼在第 8 步才发现。已固化：release.sh step 0.5 预清理 `extensions/*/target-check|target`；压缩后体积守卫 >250MB 绝对上限或 > 上一版 ×1.8（gh api 取基线，离线降级）即中止。**发版看脚本输出不能只看 ✓/✗，产物体积必须过守卫，不许靠目测。**
- **同版本残迹卡门禁（0.5.0 实录）**：release.sh step1 改版本号后中止，重跑被自家残迹卡门禁，每轮手工 `git checkout --` 三件套。已固化：门禁识别「脏文件仅限版本三件套且内容已是目标版本」自动放行。**0.6.1 后扩到 CHANGELOG**：整脚跑完（step5 已收编）再重跑是 §3.2 验收不过的既定路径，两份 CHANGELOG 必脏，旧门禁每轮都卡（0.6.1 多发一个中间提交）。现放行「差异只落在 `[VERSION]` 段内」——把该段从 HEAD 版与工作区版各自剥掉后须逐字节相同（行尾 CRLF/LF 归一后比）；段外有改动仍硬失败，ship.sh 会把整份文件卷进发版提交。
- **Defender 对新拷 exe 瞬时锁（0.5.0 实录）**：烟测首启 `Permission denied`，重跑即过＝瞬时失败。已固化：烟测失败歇 3s 自动重试一轮，两轮都败才中止。
- **烟测「启动零输出」会被启动时序侥幸放过（0.6.1 实录）**：`[scheduler]` source 注册 / recover 两行是无条件 `eprintln`，烟测实例若在 6s 窗口内没走到调度泵就「零输出」通过——0.6.0 与 0.6.1 首包都是这样过的，重跑时实例走到才把门禁打红。判据：pfctx.log 里该次 `[boot]` 之后有没有 `sqlite(context.db) ready` 行（走到调度泵 0.6–0.8s 内必有）。**正常路径上的诊断一律不得 `eprintln` 直打**：落 pfctx.log（`pf_context::log(tag, msg)`，宿主模块留痕入口；debug 构建可 `cfg(debug_assertions)` 另回显终端），与 `[perf]` 的 `PI_FLASH_PERF` 门控同一纪律。烟测红了先看 `dist/smoke.log` 的前缀定模块（`[scheduler]` / `[tasks]` 两族 0.6.1 后已收口）。**空放行已堵（0.6.1 后）**：烟测改等就绪信号——隔离 home 的 pfctx.log 出现 `[scheduler] recover` 行（启动泵收尾语句之后的第一步）再停留 5s 才杀，上限 60s；实例跑在 `PI_FLASH_DIR=dist/smoke-home`（空 home = 首装启动路径，到期任务不会被真实派发；也不覆盖「恢复上次会话」，那条归 §3.2 人工验收）。调度器日志 tag 或 `auto_tasks` 默认值一改，同步改 release.sh 的 `SMOKE_READY_RE`——忘改的表现是就绪信号超时硬失败，不会空放行。
- **改 release.sh 的门禁 / 烟测，不必整脚重跑发版来验**（0.6.1 后）：① 门禁——`awk '/^# --- 0\.5 打包现场预清理/ { exit } { print }'` 抽出脚本头，尾部接 `echo GATE PASSED`，放进 `mktemp -d` 的合成仓库（三件套 + 两份 CHANGELOG + notes + vendor cli.js 占位）跑场景、断言退出码；改动前后各跑一遍，确认用例有鉴别力（放行类在旧门禁上必须失败）。② 烟测——`sed -n '/^# SMOKE_BEGIN/,/^# SMOKE_END/p'` 抽出自包含段，`source` 后对现有 `dist/pi-flash` 跑 `smoke_run`（同一条烟测链路，不算「直接执行打包产物」）。不启动进程的旁证：对 exe 做只读字节检索（旧字面量 0 处 / 新写法在）。
- **门禁命令禁接 `| tail`（0.6.1 实录）**：管道后退出码是 `tail` 的，前段测试红了链式 `&&` 照样往下走；汇总行还可能正好被截掉（`cargo test -p pi-link | tail -5` 只剩 doctest 的 `0 passed`）。门禁一律全量输出落 `tmp/` 日志、逐项回显 `exit=$?`，再对日志查 `test result:` / `FAILED`。
- **开发缓存落位纪律（target-check 事故根因）**：在 extensions/* 里跑 cargo 检查/构建时，`CARGO_TARGET_DIR` 指到 `tmp/<名字>-target`（仓库根 tmp/），**勿把 target-check / target 留在扩展目录里**——release.sh `cp -r` 随包盲拷，0.5.0 曾把 4.3GB 缓存打进包（90MB→1.4GB）。step 0.5 预清理 + dist 侧剥离是兜底，根因在落位。

- **bsdtar 的 zip 产物不是字节确定的**（2026-12-05，080-模块化载荷更新 T1 实测）：zip 本地头的 UT 扩展域带 atime，同一棵树重压出的 zip 就差字节（实测差 1 字节）。任何「内容没变 ⇒ 产物哈希没变」的推断都不成立——模块化载荷的未变判定与缓存键都走树哈希（manifest 的 `tree`），zip 的 sha256 只用来钉「发出去的那一份」。想复现：同一文件 `sha256sum`（读一次）前后各压一次，比对本地头偏移 62 附近。
- **bsdtar 3.8.9（windows-2025 runner）对非 ASCII 条目名直接崩**（2026-12-05，CI 连红 4 次实录）：spawnSync 调 System32 tar 压带中文名的夹具，runner 上退出码 0xC0000005（访问违例）且 stdout/stderr 双空、zip 还写了一半出来；本机 bsdtar 3.5.2 + 系统 UTF-8 码页（ACP=65001）侥幸全绿——「本机能跑 ≠ CI 能跑」。根因链：bsdtar 的 argv 走 ANSI 转码，非 ACP 可表示的名字变 `?????.txt`，新版 libarchive 处理时崩。纪律：**测试夹具/脚本禁用随 runner 镜像漂移、按本机码页转码 argv 的外部压缩器**——e2e 夹具已改纯 Node zip 写入器（EFS 标志 + 目录条目 + 固定 DOS 时间戳，跨码页确定性）；发版侧 `module_pack.mjs` 保留 bsdtar 首选（开发机可控）但有 7-Zip/Compress-Archive 降级链 + zip_name_check 硬门禁兑底，诊断同类「空 stderr 失败」先怀疑访问违例（退出码 3221225477）而非编码报错。
- **写入器修好后，安装端又连红**——解压侧同源陷阱 ×2（2026-12-05，run 47472137689 实录）：
  1. **Windows bsdtar 解压期条目名走 wchar↔MBS(ACP) 往返**：ACP 表不出的名字（en-US/1252 遇 UTF-8 中文）直接报 `Archive entry has empty or unreadable filename` 跳条目、退出码 1；`--options hdrcharset=UTF-8` 救不了（读侧选项，管不到解压期 MBS 往返，runner 矩阵实测同报错）。EFS 标志（Bit 11）只保证「读出来是 UTF-8」，救不了「写回 MBS 失败」。zh-CN(936) 名字表得出，不受影响；本机 ACP=65001 全绿纯属第二重侥幸。
  2. **pwsh 7 父进程污染 PSModulePath → PS 5.1 误载 PS7 的 Microsoft.PowerShell.Archive**：其内部三参 `ExtractToDirectory` 在 .NET Framework 不存在，报 `Cannot find an overload for "ExtractToDirectory" and the argument count: "3"`（bun/posthog 同款实录；CI 步骤 shell 恰是 pwsh）。PS 5.1 的 .NET ZipArchive 按 EFS 正确解 UTF-8 名，所以修法 = spawn powershell.exe 时删掉 `PSModulePath`。
  落地：`npm/bin/lib.js` extractZip 三段回落链 tar → PS5.1（清洗 PSModulePath）→ 纯 Node 进程内解包器（`extractZipInProc`，零依赖、名字永远按 UTF-8 解、逐条目 CRC32；只认自家经典 zip 形状，加密/数据描述符/zip64 一律拒解）。诊断心法：夹具改纯 Node 后若安装端仍挂，先看 e2e 报错头（stderr 别 slice 截断，错误头在尾部 400 字符之外），再上 debug 分支做「写入器 × 解压器 × 环境位」矩阵实验——一次 cycle 同时分辨结构问题/名字问题/解压器问题。
- **服务端 keepAliveTimeout 会变成 `Keep-Alive: timeout=N` 响应头广播，Node 19+ 客户端会 honor 它、把空闲池化 socket 提前 N-1s 自关**（本地微实验决定性数字：kat=2000→客户端 socket 响应后约1s自关、kat=1000→立即关、kat=0→正常入池不限时）。所以用「服务端空闲超时制造连接死亡」的 e2e 场景，死亡时机分裂为「服务端空闲 FIN / 客户端 hint 自关 / 复用窗口」三方赛跑，runner 与本地谁赢不可控（runner 矩阵实测：客户端零错误静默换新连接，本地同代码 ECONNRESET+重连）——**这类场景必 flaky，禁用**。确定性构造：mock 服务 `keepAliveTimeout=0`（不广播 hint、不空闲断连，socket 全程存活→复用必发生）+ 服务端在收到第2个请求时 `req.socket.destroy()`（稍候50ms保写入完成）注入死亡，`ECONNRESET+reusedSocket` 全平台确定（e2e ㉒ 实录）。旁支：显式 `connection: keep-alive` header 不改变行为——Node http.get 默认本就发。
- **新文件的首次打开要等杀软（~20ms/文件），1.9 万文件串行读 = 3.5 分钟**（T1 实测：模块拆包首压「哈希」211s、同树重跑 4.5s，进程 CPU 几乎不涨；NVMe + 16GB 内存，不是盘慢）。发版日 `dist/pi-flash` 永远是刚拷出来的冷树，批量读文件的步骤必须并发——`scripts/module_pack.mjs` 的 `hashTreeParallel` 开 16 个 worker 各同步读一段，冷树 33s 内对完两棵 1.9 万文件的树。看到「首跑慢、重跑快、CPU 低」先想这个，不是代码慢。
- **同一条杀软陷阱的拷贝与统计侧（2026-12-22，0.10.7 发版计时实录）**：release.sh 组装用 MSYS `cp -r vendor/pi`，16283 文件 5 分 55 秒（22ms/文件），比 release 构建（3 分 54 秒）还长；体积守卫的 `du -sm` 冷树 263 秒、热树 2 秒（逐文件 stat）。已改：拷树 `robocopy /E /MT:32`（21477 文件 8 秒；退出码 <8 均为成功，≥8 才是失败；Git Bash 会把 `/E` `/MT:32` 当路径改写，须 `MSYS_NO_PATHCONV=1`），体积统计用 node 遍历（<1 秒；口径 = 文件字节数之和，比 du 的磁盘占用小一份簇余量，0.10.7 实测 312 vs 342）。**robocopy 写出的文件还没被扫过，拷完必须 32 路并发预热一遍**（release.sh `warm_tree`，16 秒），否则后面单线程的 bsdtar 压缩每个文件首次打开要等 ~16ms（实测 266 秒 vs 预热后 23 秒）——`cp -r` 慢正是因为它写每个文件时同步被扫。**规则：万级小文件的拷贝/统计别用 MSYS 的 cp/du，用多线程原生工具或 node。** 旁支：robocopy 的汇总表随系统语言本地化（zh-CN 是「字节:」不是 `Bytes :`），要解析只能按列位置，别按文字匹配。
- **发版日门禁 = 确认 CI，不是重跑（2026-12-22）**：`scripts/gate.sh` 查 HEAD 上 ci.yml 的结论，绿即过（实测 2 秒）；CI 红 / 被取消 / 没跑完 / gh 查不到才走本地兜底（`cargo test --quiet -j 2` ∥ e2e ∥ `check_arch.sh --static`，并行）。**兜底的 cargo 必须限并行度**：cargo 默认按逻辑核数并行（本机 16），全工作区测试构建里几个 60MB 级测试二进制同时链接会把提交内存吃穿——2026-12-22 实录 15GB 内存、空闲提交 10GB 时 rustc 报 `memory allocation of 2097152 bytes failed`，同一份代码在内存宽裕的 17:44 编得过；默认 `-j 2`，`PF_GATE_JOBS` 可调，看到该报错先想内存不是代码。此前发版前在本地串行跑 cargo check → cargo test -p pi-link → e2e → check_arch 完整版，0.10.7 实录 15 分钟，而 ci.yml 每次 push 已在 Windows runner 上跑过同样的东西（同一天的第三遍）。「构建无新警告」改在 release.sh 里数 release 构建的输出。单测见 `test/080-模块化载荷更新/T5-发版提速/`。
- **ship 的资产校验必须拦在推 tag 之前**：tag 一推 publish-npm 就发薄壳、用户就能更新到半截 release。`ship.sh` 的 preflight（模块 zip 对 manifest / SHA256SUMS 对账 / 被引用的旧 release 资产在位）排在发版提交之前，任何一项不过即非零退出。被引用的旧资产用 `gh api` 取 release 资产表核对（在位 + 字节数），不走直连 HEAD——本机 github 间歇不通会把「网络不通」误判成 404。

## 发版 agent 行为守则（0.5.0 检讨固化）

- **禁直接执行打包产物**：pi-flash.exe 无 `--help`，任何参数都启动 GUI——占住 shell、锁住 exe、还可能触真实数据目录。诊断启动问题只允许走烟测链路或查文件锁。
- **诊断输出禁截断**：跑守卫/脚本看失败原因时禁 `| tail -N` 把报错正文截掉（0.5.0 曾因此白跑一轮 check_arch）。
- **可选重跑先声明意图**：非必需的整脚重跑（如验证新增守卫）先说明理由与代价再动手，不许默默烧十分钟的构建。
- **长任务短轮询**：后台任务用即时状态速览跟进，不做长阻塞等待；并讲清「拒掉等待调用 ≠ 停掉后台任务」。

## npm 相关（本机环境事实）

- 本机 `~/.npmrc` 里 `//registry.npmjs.org/:_authToken` **已失效**（`/-/whoami` 返401）→ `npm unpublish/publish` 这类写操作会静默 no-op：`npm unpublish` 竟 exit 0 并打印 `- pkg@version`，但 registry 的 `versions` 毫无变化（内部 PUT `/-rev/<rev>` 返 404）。**写操作后必须回 registry 核对 versions**，别信退出码。
- 同一版本号不可重发：测试期手发过的版本，正式发版前必须先 unpublish（注意 72h 窗口），否则 `publish-npm` OIDC job 报 “cannot publish over the previously published versions”。
- **npm 版本号一经使用永不可复用**（docs.npmjs.com/policies/unpublish：“Once `package@version` has been used, you can never use it again”，unpublish 不可撤销）。测试期手发过 x.y.z → 正式发版只能换新号，别指望 unpublish 后重发同一号（packument 的 `time` 墓碑会让 PUT 持续 400）。
- **本机 github.com 是「间歇不通」，不是永久不通**（2026-10-17 复测：真 0.1.9 通过 `api.github.com` 认到 0.1.10，且从 `github.com/.../releases/download` 直连下载成功跑到 95%）。所以薄壳安装链路可在通的时候真机验；不通时才走本地镜像（`PI_FLASH_MIRROR=http://127.0.0.1:8765`，把 `dist/` 里的 zip + `.sha256` + `SHA256SUMS` 摆成 `<base>/v<版本>/` 布局用 `python -m http.server` 挂上）。

## 标准 debug home 与 0.1.9 升级测试台

- **标准 debug home：`./pi-flash-dev`**（已进 `.gitignore`）。**2026-10-18 起 paths 层焊死双 home：debug/test 构建（cargo run / cargo test）默认自动落它，release 才落 `~/.pi-flash`；`PI_FLASH_DIR` 仍可显式覆盖**。历史命令带不带前缀都等价：`cargo run -p app`。它跨轮保留（设置 / 更新状态 / 缓存），所以测试实例不用重新登录。注意：`cargo run --release` 走正式 home，想隔离请显式 `PI_FLASH_DIR`。
- **测试实例与真实 pi 的边界**：`PI_FLASH_DIR` 只搬 app 自有文件；pi 侧车仍用真实 `~/.pi/agent`（凭据/会话/设置）——测试实例产生的会话会出现在正常会话列表里，这是故意的（免登录）。
- **0.1.9 升级测试台**（人工复现升级/打断；2026-10-17 搭）：`D:\pf-test-019\`
  - `payload\` = 真 0.1.9 载荷（`dist/pi-flash-0.1.9-win32-x64.zip` 解压）；`baseline\payload\` = 母本（硬链接克隆，还原用）
  - `① 启动 0.1.9 测试实例.cmd`（`PI_FLASH_DIR` → `./pi-flash-dev`）/ `② 查看现状.cmd`（只读清单：残留条目名 + 载荷 exe 的 sha256 是否还等于干净 0.1.9）/ `③ 一键恢复干净的 0.1.9.cmd`（杀本目录进程 → 打印残留清单 → 清空 → 母本硬链接还原 + 校验）
  - 真源可用，无需假源（见上一条）
  - 打断实测（下载完成、待重启时杀进程）：留下 `payload.stage-0.1.10`（263MB）+ `update-staged.json`，`payload\` 本身没被碰（老方案 stage 阶段不动在用目录）
  - `③` 的还原是**硬删**（工作副本可反复重建，不进回收站）；母本 `baseline\` 才是真副本，别手删
  - **怎么让新代码被测到**（真源下新代码永远"已是最新"，因为自我版本 = 编译进 exe 的版本号 = 真源最新发布）：临时降版窗口——`crates/app/Cargo.toml` 的 version 降到旧版 → `cargo build -p app` → 把产物装进测试台载荷 → 立刻改回 + `git checkout -- Cargo.lock`。实测全程 2 分钟、`git status`/`git diff` 零残留（做不到时先确认没有别的 cargo/rustc 在跑）。改完 updater 想再测一次安装链路，就得重走一遍
  - **新代码档启动必须带 `PI_FLASH_UPDATE_CHECK=1`**（debug 构建默认不检查更新，真实发版包是 release 默认查）
  - ⚠️ 原 `tools/rig.py` 脚手架与 `D:\pf-test-019\` 测试台已拆除（目录不存在）；要复现升级链路需现搭
  - 实测（2026-10-17，真源 0.1.10 资产 + 新代码）：下载走 `github.com/.../releases/download` → 解压 → 落位 → **`安装收尾：读过 15033/15033 个文件，301 ms`**（8 线程）→ `update.state=ready`。即"安装期把每个文件读一遍"对 15k 文件几乎不增加安装耗时
- npm ≥11.5.1 的 `allowScripts` 门控会对薄壳 postinstall 报“not yet covered by allowScripts”警告（实测安装仍会跑脚本，失败则 npm 回滚）；命中拦截时的兜底是 `pi-flash.js` 启动时 `payloadOk()` 自愈补齐。

## 启动时凭空多一个终端窗口（Windows 子系统/spawn flags）

**症状**：PF 主窗口出现前先弹一个终端窗口（Windows Terminal，tab 名 = `pi-flash`，
里面只有一行 `libpng warning: iCCP: known incorrect sRGB profile`，之后无提示符）。

**根因**：`crates/app/src/main.rs` 缺 `#![windows_subsystem = "windows"]` →
链接出的 exe 是 **console subsystem** → 进程一启动 Windows 就给它分配控制台 →
机器若以 Windows Terminal 作默认终端宿主，系统替它开一个 WT 窗口（那行 iCCP 警告
是 WT 自己加载 PNG 图标的诊断，与 PF 无关）。GUI 程序还会白挂一个
`conhost.exe 0x4` 子进程。

**判定姿势（可复用）**：

- `Get-CimInstance Win32_Process` 看进程树：谁名下挂着 `conhost.exe`（父进程即
  `AllocConsole` 的那个）；`conhost.exe --headless …` 则是内置终端的 ConPTY
  服务端（不显示窗口，正常）。
- 进程内自查：`GetConsoleProcessList` + `GetConsoleWindow`，`attached=true` 即
  本进程已在控制台里（临时 extern "system" 打两个点，诊断完删）。
- 只想验证 gpui 是否有责：写个 `#![windows_subsystem = "windows"]` 的最小 bin
  链 gpui 开空窗——**实测 gpui 无罪**（无 conhost 子进程），病根在 app 自身。

**铁律**：

1. `main.rs` 的 `#![windows_subsystem = "windows"]` **勿删**（文件头注释已写缘由）。
2. **任何** `std::process::Command` spawn Windows 子进程都要带
   `CREATE_NO_WINDOW`（0x0800_0000）。GUI 宿主 spawn console 程序（git /
   powershell / node）时，子进程默认新建控制台 → 又一个 WT 窗口。已带 flag 的：
   `pi-link/{client,vendor,registry}.rs`、`services/token_probe.rs`；
   本轮补上：`services/git.rs`（新增 `git_cmd()` 统一口径）、`services/file_index.rs`。
   **测试代码也不例外**：updater.rs 测试里的 powershell（Compress-Archive 造
   zip 夹具）漏 flag，每跑一轮 `cargo test -p app updater::` 就弹一个带进度条
   的 PS 窗抢屏幕（2026-10-18 实锤，agent 代跑测试时尤甚）——已加
   `hidden_powershell()` 帮手统一口径。**并发 spawn 也不例外**：测试里裸
   `Command::new("git")` 多线程同时 spawn 会撞 conhost 分配竞态——code=-1073741502
   （0xC0000142 STATUS_DLL_INIT_FAILED）、stderr 为空、单跑又必过（2026-10-19
   status_tests 实锤）——测试也要走 `git_cmd()`，别自建 Command。
3. 读 PE Subsystem 别手撸偏移——本地 python 按 `pe+24+68` 读 debug exe 得出 2、
   release 得出 3，与实测行为矛盾；**以「进程树里有没有 conhost / 探针
   attached」为准**，别信自己算的字段。

**实测（debug exe，隔离 home，启动后 15s 采样）**：修复前 PF 名下有
`conhost.exe 0x4` + `GetConsoleProcessList` 在 `main` 第一行就 `attached=true`；
修复后同一探针 `attached=false`、进程树只剩 `node.exe`（pi 侧车）与 `git.exe`
（都 CREATE_NO_WINDOW），无 conhost、无 WT 新进程。

## pif-ui 台架残留实例：先杀净再跑（2026-11-11 实锤）

pif-ui 按 `PI_FLASH_DIR/automation/<pid>.json` 发现实例；调试期手动起的
app 忘了 quit，残留 automation 登记会让后续台架 `pif-ui` 报「没有找到自动化
实例」或连到死实例（C2 曾因此假 FAIL，单跑复现即 PASS）。pi 侧车（node/pi）
退出 app 后仍可能握着 cwd 目录锁，`rm -rf` 报 Device or resource busy。
跑台架前先按可执行路径杀净：

```bash
powershell -NoProfile -Command "Get-CimInstance Win32_Process | Where-Object { `$_.ExecutablePath -like '*pi-flash\target*' } | ForEach-Object { Stop-Process -Id `$_.ProcessId -Force }"
```

（按路径过滤，勿按进程名——会误杀本机安装版。）

## git 子进程语义三坑：pathspec / porcelain 路径基准 / -z rename（2026-10-19 实锤）

外部用户实测报告（`docs/pi-flash-file-tree-freeze-20261019/`，含复现脚本与
微基准）钉死，`services/git.rs` 的坑，全是「cwd==repo_root 时看不出问题」型：

1. **`git status` 无 pathspec = 扫整仓**：cwd 是仓库子目录时照扫仓库根，
   `-uall` 还递归展开全部未跟踪目录——家目录遗留仓库 + Windows junction
   实测 270 万条 / 414MB / 99.9s。PF 把结果全存 `ws.git_files`，点文件夹时
   UI 线程 `flatten()` 全量重建 HashMap → 冻死数秒。status/numstat 一律带
   `-- .` 钉在项目内（同环境 0.095s / 3289 条）。
2. **porcelain 输出是仓库根相对路径，不是 cwd 相对路径**：`cwd.join()` 在
   cwd==repo_root 时碰巧对，子目录项目全拼成假路径——徽标永远不亮、
   `changed_ancestor_dirs` 造出几十万个假祖先目录。修法：`git rev-parse
   --show-toplevel` 定根，重定基到 cwd（与 read_dir 同形态，git_map 才命中）。
3. **`-z` 下 rename/copy 是两条 NUL 记录**（`R  new\0old\0`），没有 TAB 可切；
   按 TAB 解析永远不命中，old path 还会被当成独立条目。修法：X/Y 为 R/C 时
   消费紧跟的下一条记录。

## 并行会话同文件混 WIP：只提交自己的块（2026-11-23 实锤）

对方的未提交功能块与自己的改动块交错在同一文件（0.6.1 后 `tasks/mod.rs`、`run.rs`），
整文件 `git add` 会把对方 WIP 卷进自己的提交。非交互版 `git add -p`：

1. **自己那份单独成型**：`git worktree add --detach tmp/verify-wt HEAD` + 只 apply 自己的
   补丁——顺手就是隔离的编译验证环境（`CARGO_TARGET_DIR` 指主 `target/`，只跑
   `cargo check -p <crate> --tests`，不另起构建目录）。在该副本上 `rustfmt --check`
   必须干净：钩子对「工作区差异不只是排版」的文件会跳过格式化并放行，没人替你排版。
2. **私有索引提交**：`GIT_INDEX_FILE=tmp/idx git read-tree HEAD` →
   `git update-index --cacheinfo 100644,$(git -C tmp/verify-wt hash-object -w <f>),<f>` →
   `git commit -F <msg>`。**不能用 `git commit -- <path>`**：pathspec 形式取的是工作区
   整文件，等于没拆。
3. **提交后 `git reset -q HEAD -- <paths>`** 把共享索引对齐到新 HEAD。否则这些路径在
   共享索引里还是旧 blob，对方下一次裸 `git commit` 会把它当反向改动提交 = 撤掉你的提交。
4. **提交前钉住基线**：`[ "$(git rev-parse HEAD)" = <起手时的 HEAD> ]`。HEAD 若已前移，
   私有索引里的旧基线会把对方刚提交的内容改回去。

**blob 别直接取工作区文件**。文档类没法走 worktree 补丁时尤其容易中招——实测取 blob
前几秒对方刚往同一文档加了一行，被连带提交，靠 `commit --amend`（同样走私有索引）才剔除。
要么从已提交 blob 推导（`git show HEAD:<f>` 去掉对方行 → `hash-object -w --no-filter`），
要么取 blob 前后各看一次 `git diff -U0`。验收：`git diff -- <f>` 里不再有自己的标记行
（固定字符串 `grep -F` 逐个数），对方的块原样还在。

## 格式化：全自动（pre-commit 机械处理，2026-10-20 转向）

**现状**：本仓是 rustfmt-clean 仓。**排版不需要记任何规则，也不需要主动跑任何命令**：

- `.githooks/pre-commit` 对本次暂存的 `crates/**.rs` 跑 rustfmt，改了就自动
  `git add` 回暂存区 → 提交里看到的已是格式化后的版本。工作区有额外差异的
  暂存文件分两种：差异**只是排版**（上一轮 hook 中止遗留）→ 自动识别并回
  暂存收敛；含真 WIP → 跳过不接管（防把未暂存内容卷进提交）。`git add` 带
  重试，index.lock 持续被占（并行会话）则硬中止——2026-11-06 前此处静默
  失败，曾把未格式化版本带进历史并留工作区遗留（itlq.12 / itlq.9 两例）。
- 配置在仓库根 `rustfmt.toml`（`edition = "2024"`）。
- **`vendor/**` 永不格式化**：gpui / gpui-component 是 vendored 上游副本（workspace
  exclude），格式化会把本地补丁面炸开。钩子与 `scripts/fmt.sh` 都用 `crates/*.rs`
  的 pathspec 限死。
- 文案表已拆 `crates/app/src/i18n/table/` 分表（base/settings/session/market/
  models/extensions/editor），各分表 `TABLE` 常量由 `#[rustfmt::skip]` 豁免。
  **那个属性不能删**：`i18n_audit` 扫 `i18n/table/` 目录全部 .rs 按行解析表行（行 trim 后
  以 `(` 起 + 切 4 列），折行即 panic（实测 812 → 2546 行）。
- 基线提交 `b36f9b2`（121 个文件）登记在根 `.git-blame-ignore-revs`。
- 手工入口（平时用不到）：`scripts/fmt.sh <file.rs>` / `--all` / `--check --all`。

### 为什么现在能放开（此前 2026-10-18 曾全面禁用 rustfmt）

当时禁 fmt 不是口味问题，而是**「没有基线」**导致的三件事：

1. 整包或单文件格式化都会把无关行重排 → 功能提交掺进大片纯排版 diff
   （`1f66410` 实录：`markdown/*`、`shell/render.rs` 的噪音）。
2. `rustfmt mod.rs` 递归洗**整棵子树**（点名 2 个文件，实际脏了 33 个）。
3. `i18n.rs` TABLE 被按行解析，折行即爆。

有基线之后三条同时消失：格式化**幂等**（只动你新写的行）、子树已 clean（递归 =
空操作）、表行被 `#[rustfmt::skip]` 冻结。于是「格式化」从**风险动作**变成
**机械动作**，可以放心交给钩子——这也正是「排版问题用脚本解决、别变成 agent
的记忆负担」这条原则的落地方式。


### 事故处置

| 症状 | 处置 |
|---|---|
| 有人手工跑了整包 rustfmt，工作区一片脏 | `scripts/fmt-flood-clean.sh`（.rs 封进 stash，可恢复） |
| 只想回滚某个被洗的文件 | `git checkout HEAD -- <path>` |
| 基线本身要撤掉 | `git revert b36f9b2`，并把该行从 `.git-blame-ignore-revs` 删掉，然后 `git config --unset blame.ignoreRevsFile` |
| 想确认基线是否完好 | `scripts/fmt.sh --check --all`（期望：`0 个不符合`） |

## pre-push 静态守卫：UI 改动红灯前置（2026-11-26）

**背景（25 次 CI 16 红，全是 UI 提交的复盘）**：`check_arch` 门禁只在 CI
跑，push 后 ~13 分钟才反馈，且一次只露一个错——feat(015) 连红 5 次即
反馈环路太长。而 §1-§4 是纯文本扫描，本地秒级。

**机制**：`.githooks/pre-push` 在 push 前跑 `bash scripts/check_arch.sh --static`
（只跑 §1-§4，跳过 §5 编译+测试——`pi-flash.exe` 运行中会锁 target，§5
留给 CI 兑底）。红灯推不出去，ui-raw 手搓控件 / 行数超线当场结算。

**§1 行数口径（080-T3 实录）**：`#[cfg(test)] mod x;` 的排除解析只找**声明处
同级**的 `x.rs` / `x/mod.rs`——嵌套模块（`modules.rs` 里的 `mod tests;` 解析到
`updater/tests.rs`，而不是 `updater/modules/tests.rs`）与**独立测试文件**都不在
排除内，全量按非测试行数计。写大测试文件前按「会被全量计数」预算行数，过
1000 就拆（T3 拆成 `testkit.rs` 夹具 + `tests.rs` 单测 + `stage_tests.rs` 端到端
三件，各远离红线）；不要为行数去改守卫脚本。

**误伤规避（并行会话同仓）**：违规文件**全部**属于未提交改动（WIP/未跟
踪）时降级为警告放行——别人的半成品不拦干净提交的 push；该文件真被提
交后，工作树即等于提交内容，下次 push 自会硬拦。

**注意口径**：守卫按**工作树**扫，不是被推提交（用户否决 worktree 方案：
多副本占磁盘）。推非 HEAD 提交时会提示仅供参考。

**逃生口**：`git push --no-verify` 或 `PI_FLASH_SKIP_PREPUSH=1 git push`
（例如确信红灯来自别人 WIP 且急需通道时）。

**配套**：改颜色/尺寸常量时顺手 `cargo test -p app --bin pi-flash`（热缓
存约 1 分钟）——常量↔测试断言失配（如 TERM_FG 降亮忘改 palette 测试，
2026-11-26 两连红）只有测试能抓，静态守卫覆盖不到。同理 i18n 词表删行
也会打断钉死标本的测试（2026-12-02 git.stage_all 随 038-2 删行，CI 连
红一下午）：删词表行/动 table/ 时先跑 i18n 测试，新写的回归测试尽量让
标本运行期自选（见 i18n.rs untranslated_falls_back_to_zh），不钉死具体键。

## 禁区守卫：AGENTS.md 铁律进钩子（2026-12-15）

原则同「格式化」：**能用脚本拦的规则不进 agent 记忆**。铁律里机械可判的条目
由钩子当场拦截，拦截信息自带处置与逃生旗标：

| 守卫 | 位置 | 逃生旗标 |
|---|---|---|
| CHANGELOG 发版驱动勿碰 | pre-commit（docs/CHANGELOG*.md） | `PI_FLASH_RELEASE=1` |
| Settings 模块冻结 | pre-commit（crates/app/src/settings/**） | `PI_FLASH_ALLOW_SETTINGS=1` |
| 临时文件/调研笔记不入库 | pre-commit（tmp/*、*.tmp/*.bak/*.log/*.pyc/__pycache__、docs/调研/*） | 移出暂存即可 |
| pi 扩展改动自动跑测试 | pre-commit（extensions/<名>/ 有 package.json 且含 test 脚本才触发；pf-svc-runtime 无测试自动跳过） | `PI_FLASH_SKIP_EXT_TEST=1` |
| 安装版 pi-flash.exe 防替换 | pre-push（sha256 对照 scripts/installed-piflash.sha256 基线，随仓提交） | `PI_FLASH_ALLOW_INSTALL_UPDATE=1`；PF 自更新/发版后刷新基线：`sha256sum <exe> > scripts/installed-piflash.sha256` |
| docs 正文勿引用 docs/调研 | pre-push（@{u}...HEAD 增量行扫描；规则手册 docs/agents/** 豁免） | `git push --no-verify` |

注：release.sh step5 只改 CHANGELOG 不提交，收编提交需手动带 `PI_FLASH_RELEASE=1`。

## 任务栏固定随更新失效（081 布局 × Windows pin 语义，2026-10-23）

机制与修复主体在 `services/win_pin.rs` 的 `//!` 头注释：pin lnk 记录**固定那
一刻**窗口进程的 exe 绝对路径，而 081 启动链让窗口常年跑在 `payload-<版本>\`，
cleanup 删旧版本目录 → pin 死。修复三件套 = 显式 AUMID + 开始菜单稳定入口
lnk + `User Pinned\TaskBar` 死链自愈。这里只记工程陷阱：

- **`SetCurrentProcessExplicitAppModelID` 静态链接必炸**：windows 0.61 与
  windows-sys 0.52 的元数据都没生成它，且**SDK 的 shell32.lib 符号表里根本没有**
  （MSDN 标的导入库名有误；`grep` 过 10.0.26100 的 lib 实锤）→ 手写
  `#[link(name="shell32")]` 声明必报 `LNK2019: __imp_SetCurrentProcessExplicitAppModelID`。
  唯一稳路 = windows-sys `GetModuleHandleA` + `GetProcAddress` 运行时绑定
  （`win_pin::set_process_aumid`，HMODULE 在 0.52 里是 `isize`，判 `== 0`）。
- **AUMID（`dev.piflash.app`）发布后永不可改**：用户的 pin lnk / 跳转列表里
  记着它，改 = 全体用户固定全失效。
- **explorer「固定运行中窗口」的身份认领机制**：窗口带显式 AUMID 时，优先
  认领开始菜单里**同 AUMID** 的现成 lnk（Chrome 跨版本固定不坏的同款机制）；
  没有才现场造一个指向当前 exe 的 lnk——所以「开始菜单稳定入口」是修复的支点，
  只设 AUMID 不建 lnk 没用。
- **PROPVARIANT 手构造的释放陷阱**：windows 0.61 的 `PROPVARIANT` 实现 Drop
  （`PropVariantClear` 按 VT_LPWSTR 释放 `pwszVal`）。`IPropertyStore::SetValue`
  内部已拷贝 → 构造后必须 `mem::forget`，否则 Drop 会对 Vec 缓冲区 `CoTaskMemFree`
  二次释放（UB）。读取侧（`GetValue` 返回系统分配的）则走 Drop 正常清。
- **`PKEY_AppUserModel_ID` 在 windows 0.61 挪到了 `Win32::Storage::EnhancedStorage`**
  （元数据错位；去 PropertiesSystem 找不到）。
- **CLSID_ShellLink 无 CoClass 包装**：0.61 没生成 `ShellLink` 类，`CoCreateInstance`
  直接喂 GUID `00021401-0000-0000-C000-000000000046`。

## dev-flags（开发旗标：重型模块发版排除）

机制主体在 `crates/pi-link/src/dev_flags.rs`（`//!` 头注释），AGENTS.md 原有的长解释收编至此：

- **事实源** = `<PF数据目录>/dev-flags.json`（debug = `./pi-flash-dev/`、release = `~/.pi-flash/`；用户机器无此文件 = 各键走默认值）。解析走 `config::read_json`：容忍 `//` 注释 / 尾逗号 / BOM，缺文件 = 空对象，坏文件 fail-closed。
- **优先级**：env `PI_FLASH_<键大写>`（`1`/`true` 强开、`0`/`false` 强关）> 文件键值 > 默认值。键住址 = `dev_flags::KNOWN`；**接入约定**：KNOWN 加键 → 消费点调 `dev_flag_enabled("键")` → env 覆盖自动获得。现键（7 个）：`subagents`（默认**开**，044-0 拍板）、`auto_tasks`（默认**开**，046 / 0.6.0）、`taskrunner`（默认**开**，095-1 / 0.8.0）、`session_auto_clean`（默认**随构建档位**：release 开 / debug 关——dev 实例不做 052 破坏性回收，防跨 home 互删 pin 会话 + 实验代码误删真实数据，pi-flash-0caq）、`multiplex_pool`（默认**开**，2026-12-03——048 会话共享 node；此前默认关导致「全量切换 ✅」只在文档里，用户机 10 会话仍 10 个 node，回滚 `PI_FLASH_MULTIPLEX_POOL=0`）、`pool_prewarm`（默认**开**，095-0-A 会话池预热；solo 进程不受益，须 `multiplex_pool` 同开）、`pi_native_market`（默认关，**已无读取点**——040-1 原生市场页 2026-10-24 起不加闸门，键暂留 KNOWN 仅为启动状态行不缺项；旧 `pi_ext_market` 键已随旧市场页删除）。
- **改动重启生效**：渲染侧走 `workspace::dev_flag_enabled` 的 OnceLock 快照，不热加载。
- **可观测**：debug 构建启动 stderr 打 `[startup] dev-flags:` 状态行（含未知键 typo 提示）；release 包必须 stdout/stderr 零输出（包内烟测门禁，见「发版脚本」节）。
- 关态生效点示例（subagents，7 处）：不注入 `-e pi-subagents`、full 档 `--tools` 不点名 agent、设置页/操作栏按钮/徽标隐藏、会话激活不建面板缓存不起轮询（零 IO）。



## trash 禁上主线程：COM apartment 两个方向都会炸（2026-11-10 实锤）

trash（Windows 回收站删除）必须**只在 `background_spawn` 线程池线程调用**，两个方向的坑都实锤过：

- **后台线程池是 MTA**：trash 默认请求 STA（apartmentthreaded）→ `RPC_E_CHANGED_MODE(0x80010106)` panic——这是 Cargo.toml 给 trash 配 `coinit_multithreaded` 的原因（该注释只写了这半边）。
- **主线程是 STA**：winit 启动时 `OleInitialize` 主线程成 STA，配了 `coinit_multithreaded` 的 trash 在主线程请求 MTA → 同样 `RPC_E_CHANGED_MODE` panic。**任何 feature 组合都两头不讨好**，per-thread COM 语义决定了没有万能配置。
- panic 还会雪上加霜：从 gpui 事件帧里 panic 无法 unwind（extern 帧），`panic in a function that cannot unwind` → 整进程 abort（实测删除自定义子代理崩溃，`settings/agents/mod.rs::mc_agent_delete`，修复 a80cc1fd）。

**范式**（抄 `function_panel/file_actions_delete.rs::tree_delete_commit`）：
1. 主线程只做状态准备 + `cx.spawn`；
2. 真删包 `cx.background_spawn` + `catch_unwind(AssertUnwindSafe(|| trash::delete(..)))` 双保险（trash 内部再 panic 也降级成 Err）；
3. 完成回 `this.update` 收尾。存量违规点用 `grep -rn "trash::delete" crates/app/src` 查。

**2026-11-30 再犯**：`73ec5e91` 级联删除把 `trash::delete` 直写进
`pool::open.rs::delete_session`（UI 线程）——本节 2026-11-10 就已写明两个方向都会炸，
新代码引入第三方 IO 前先 `grep -rn "trash::delete"` 过一遍范式。同事故还暴露崩溃日志
缺陷：同一次崩溃「原 panic + nounwind 卫 panic」两连写，秒级同名文件互相覆盖把原
panic 真实位置毁掉（删会话两连崩只看到 `panic in a function that cannot unwind`，
靠 CrashDumps + pdbtool 从栈内存反推）——write_crash_log 文件名已加进程内 seq。
dump 定位手法见 buglist 2026-11-30 条（python minidump 扫栈 + pdb crate 解 RVA）。

## 防休眠单次调用守不住：Modern Standby 会静默掊请求（2026-12-21 实锤）

`SetThreadExecutionState(ES_CONTINUOUS|ES_SYSTEM_REQUIRED)` 单次挂住**不够**：Modern Standby
（S0）机器上 OS 会在睡眠/电源切换时丢弃已持有的执行状态请求——微软文档明文规定电池下
睡眠定时器到期 5 分钟后强制清除。实测：8:31 进待机流程（进程还活着、网络通、查询成功），
8:36 整 5 分钟后被掊真睡断网；当刻前 2 秒有 Kernel-Power 105 电源切换事件（本机 8:04-8:10
六次抖动，供电不稳）。PowerToys 同款坑 #44286（唤醒后不重申请）/ #36864（电源切换后不
重申请），0.98 用重申请修掉。**唯一救法：常驻线程心跳重发**（keep_awake.rs 15s tick，
意图与自身应用态不同才切换，off 清本线程残留）。

排查工具链：`powercfg /a` 看待机模型（S0 断网型本本：进待机=断网，连接待机不支持）；
`powercfg /q SCHEME_CURRENT SUB_SLEEP` 看睡眠超时；Kernel-Power 506/507 = 进/出新式待
机、105 = 电源源切换；管理员 `powercfg /requests` 看进程请求是否在场（非管理员看不到，
sleepstudy 同）。ES_SYSTEM_REQUIRED 设计上防不了合盖/手动睡眠；事件驱动后舆 Usage 类扩
展还各有 5min 缓存 + 30s 退避，唤醒撞上网络重连空窗会 stale 几分钟——别当 PF bug 查。
