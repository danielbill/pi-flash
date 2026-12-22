# pi-flash 发版规范（RELEASE）

> 本文是发版的**唯一操作规范**。机制与设计见 `docs/模块设计/080-软件分发.md`
> 用户可见变更史见 `docs/CHANGELOG.md`。
> 实操命令均已在 v0.1.0 发版中验证通过（2026-10-10）。

---

## 0. 版本纪律（铁律）

1. **版本号唯一决定人 = 仓库所有者。**
2. **版本号唯一写入入口 = `scripts/release.sh`**：入参 → `crates/app/Cargo.toml` +
   `npm/package.json` + `Cargo.lock` 三处单点同步。禁止手工改版本字段。
3. **已发布版本永不复用**：npm 不允许重发同版本，git tag 不动。同一版本号发布后即封存。
4. **发错只能前向修复**：由所有者拍板下一个版本号后走完整流程；禁止修改已发布产物、
   禁止改写 CHANGELOG 已有版本段、禁止删改已发布 tag/release。
5. CHANGELOG 只增不改：`[Unreleased]` 段在发版时由 release.sh 收编进新版本段，历史段永不回头编辑。

## 1. 产物与通道

  **平台范围：只发 Windows x64。不发布 macOS 版本**
`release-macos.yml` 已 `disabled_manually`，不做 darwin 资产，npm 薄壳在 macOS 上会报「暂无发布资产」。

| 产物 | 通道 | 产生方式 | 备注 |
|---|---|---|---|
| `pi-flash-<v>-win32-x64.zip` + `.sha256` + `SHA256SUMS` | GitHub Release | 本地 `scripts/release.sh` | ≈90MB；解压 299MB（esbuild 已裁非宿主平台）；**每版必发**（两客户端的回落通道） |
| `manifest.json` + 本版变更的模块 zip（`<模块>-<自身版本>-win32-x64.zip`） | GitHub Release | release.sh 第 6 步 `module_pack.mjs pack` 拆包 + 第 7 步 `sums` | 只传**变更**模块；未变模块由 manifest 的 `tag` 跨 release 引用首发它的版本，ship 不重传；SHA256SUMS = 整包 + manifest + 本版模块 zip（080-模块化载荷更新 §4/§9） |
| ~~`pi-flash-<v>-darwin-arm64.zip`~~ | — | **不发布** | macOS 不在支持范围；薄壳代码仍保留 darwin 分支，只是不出资产 |
| `pi-flash` npm 薄壳（仅 bin/） | npm 官方源 | **首发手动一次（0.1.0 已完成）→ 此后 `publish-npm.yml` OIDC 自动** | 薄壳安装时先取 manifest 走组件式（只下变更模块），404 / 不识别回落整包；全程 SHA-256 校验 |
| `docs/CHANGELOG.md` + `docs/CHANGELOG_EN.md` 新版本段 | 仓库 | release.sh 5/8：说明文件中文段收编中文版、`<!-- EN -->` 后英文段收编英文版 | 机制定调（2026-12）：**release notes ↔ GitHub Release 正文 1:1 直接对应**；拆解收编进两份 CHANGELOG = 项目更新历史归档（开发日志，不入包）。同一 tag 下中英同页 |
| provenance 签名 | npm 包页 | OIDC 发布自动生成 | 供应链徽章，免配置 |

**依赖关系**：npm 包本身不装载荷，安装成败取决于 Release 资产是否已挂 → 资产先行。

## 2. 前置条件（checklist）

- [ ] 所有者已拍板本次版本号
- [ ] git 工作区干净（release.sh 门禁拒绝 tracked 改动；**并行会话的活必须先由其本人提交**，
      勿 stash、勿代提交）。门禁自动放行两类同版本残迹、无需手工还原：① 版本三件套
      （中止后重跑）；② 两份 CHANGELOG 的未提交差异**只落在本版本段内**（预写的新段、
      上一轮 step5 收编的段、修因后改了措辞的段都算）。CHANGELOG **段外**有改动仍须先
      提交——ship.sh 会把整份文件卷进发版提交
- [ ] CHANGELOG写完交所有者审批，审批通过方可继续
- [ ] 门禁：`scripts/gate.sh`——确认 HEAD 上的 CI 结论。ci.yml 每次 push 都在 Windows runner 上
      跑全量（check_arch 完整版 + pi-link 测试 + e2e），绿即过，秒级；CI 红 / 被取消 / 还没
      跑完 / gh 查不到时脚本自动改走本地兜底（`cargo test --quiet` ∥ e2e ∥
      `check_arch.sh --static`，冷测试产物约 6–10 分钟；cargo 限 2 路并行，`PF_GATE_JOBS` 可调）。
      发版日**不再在本地把整套重跑一遍**
      （0.10.7 实录 15 分钟，是同一份代码的第三遍检查）。行数红线口径不变：按**非测试行数**
      计，超线存量冻结在 `scripts/arch-lines-baseline.txt`，新增超线/存量增长 = 先拆分或
      口径复核再发版；基线只许人工 `--update-baseline` 刷新
- [ ] `pi-flash.exe` 未运行（debug 实例锁着 `target/debug/pi-flash.exe`，会让 debug 构建撞 exe 锁。烟测只按 PID 杀自己的隔离实例，在跑的实例不受波及）
- [ ] 发布说明就绪：`tmp/release-notes-<v>.md`（安装/更新命令 + 本版要点；**双语硬门禁**：中文段在上、
      单独一行 `<!-- EN -->`、下接英文段，见 `docs/CHANGELOG规范.md`；中文段收编 CHANGELOG.md、
      英文段收编 CHANGELOG_EN.md、全文作 Release 正文。缺 `<!-- EN -->` = release.sh 入参校验直接硬失败，
      不再存在「纯中文先发、英文后补」路径）
- [ ] 宿主证明已注入（090-5 L3）：签名材料与密钥流转见内部发布文档（不入库）；
      缺失 = release.sh **硬失败**，绝不静默出占位符包——占位符包的内层 wasm 插件全部拒载
- [ ] 网络：github.com 可达（推送 + 资产上传）；npm 已登录（**仅首发/回退需要**）
- [ ] Trusted Publisher 若已配置：确认本次发版落在其 **2 天绑定窗口**内（见 §4）
- [ ] 说明文件在 `tmp/` 下（untracked，不触门禁）

## 3. 标准操作序列（唯一路径）

> 机器耗时预算（2026-12-22 起）：门禁秒级 + release.sh 约 5.5 分钟（构建 4 分、组装加预热
> 约 25 秒、烟测/压缩/拆包 1.5 分、验收包解压 15 秒）+ ship 约 2 分钟，合计约 **8 分钟**；
> 其余是发布说明审批与人工验收的时间。改前 0.10.7 实录 28 分钟（门禁 15 + release.sh 11 +
> ship 2）。

### 3.1 跑发布脚本

```bash
scripts/release.sh <v> tmp/release-notes-<v>.md
```

八步（任一失败即中止，修因后可整脚重跑，脚本自清 dist 幂等）：

1. 版本三处同步（Cargo + npm + lock）
2. 签宿主证明（签名流程见内部发布文档）+ `cargo build --release -p app -p pi-link
   --bin pi-flash --bin pif-secret --bin pi`（一次 cargo 调用并行构建；pif-secret/pi
   是独立 bin 不在 app 依赖图，必须显式 --bin）+
   **exe 烙入自检**（proof b64 前缀必须命中，未烙入 = 拒打包）+ 回显构建输出的 warning 数
   （「构建无新警告」在这里数，不再另跑一遍 dev 构建）
3. 组装 `dist/pi-flash`：exe + **pif-secret.exe**（缺源即中止）+ **pi.exe**
   （全局 pi 前置 shim，缺源即中止）+ node.exe + vendor/pi **裁非宿主 esbuild** + 启动说明
   + 随包扩展分发（清单与双向清点在 step 0.5 构建前已过）。vendor/pi 与随包扩展用
   robocopy `/MT:32` 多线程拷——MSYS `cp -r` 逐文件串行，新文件首次打开要等杀软 ~22ms，
   0.10.7 实录 5 分 55 秒，robocopy 8 秒；随后 32 路并发**预热**整棵树（robocopy 写出的文件
   还没被杀软扫过，不预热的话后面压缩每个文件要等 ~16ms，实测 266 秒 vs 预热 16 秒后 23 秒）；
   组装完跑 **dist 总量
   守卫**（> 500MB = 混入异物即中止，正常 ≈320MB，按文件字节数统计；0.5.0 事故态 4.8GB）
   ——step 0.5（构建前）已做：extensions/*/target-check|target 开发缓存预清理
   （0.5.0 曾 4.3GB 随包撑到 1.4GB）+ **随包扩展双向清点**（`SHIP_EXTS` 清单：
   extensions/ 下清单外目录 = 硬失败、清单登记但目录缺失 = 硬失败；0.5.0 曾两连漏
   pfctx-manager / pf-svc-runtime）——失败只花 1 秒，不留到构建/压缩后才发现
4. **GUI 烟测**：**隔离数据目录**启动（`PI_FLASH_DIR=dist/smoke-home`，不碰真实
   `~/.pi-flash`）→ 等**就绪信号**（隔离 home 的 pfctx.log 出现调度 recover 行 = 启动泵
   已跑完；上限 60s）→ 再停留 5s；**stdout/stderr 必须零输出**（`[perf]` 行 = 门控回归，
   查 `PI_FLASH_PERF`）。只按 PID 杀烟测实例自身，不动在跑的实例。Defender 对新拷 exe
   的瞬时锁自动歇 3s 重试一轮（0.5.0 Permission denied 实录），两轮都败才中止；失败现场
   留 `dist/smoke.log` + `dist/smoke-home/pfctx.log`。隔离 home 为空 → 走首装启动路径，
   「恢复上次会话」那条路径由 §3.2 人工验收覆盖
5. CHANGELOG：中文段收编 `docs/CHANGELOG.md`、英文段收编 `docs/CHANGELOG_EN.md`
   （双语以单独一行 `<!-- EN -->` 分隔；无英文段则只收中文，英文版不动）
6. 压缩 `pi-flash-<v>-win32-x64.zip`（压缩器择优：System32 bsdtar 优先 → 7-Zip
   （`PF_7Z` 可覆盖路径）→ Compress-Archive 兜底；产物同为标准 deflate zip，
   根带 `pi-flash/` 包装目录，npm 薄壳两条解压路径均可读）。
   **非 ASCII 条目名必须 EFS/UTF-8**：bsdtar 带 `--options zip:hdrcharset=UTF-8`
   （libarchive 默认按本机 ACP/GBK 写名不置标志，Rust zip crate 解压端按 CP437
   解 → 落盘乱码名，0.5.0 实录 `启动说明.txt` → `╞⌠╢»╦╡├≈.txt`）；压缩后跑
   `scripts/zip_name_check.mjs` 硬门禁，不过即拒发。
   **体积硬守卫**：整包 > 250MB 绝对上限即中止；能取到上一版资产体积（gh api，
   owner/repo 从 origin 解析）则动态比 1.8×，离线降级跳过动态对比不阻塞打包
   （0.5.0 曾 1.4GB 靠人眼在第 8 步才发现）。压缩后**模块拆包**（`module_pack
   pack`：四模块 zip + manifest.json + 内容寻址缓存 `dist/module-cache/`），
   守卫加两条——Σ（整包 + 4 模块 + manifest）≤ 250MB；漂移守卫（node/pi-core
   同组件版本而 tree-key 变 = 硬失败，`PF_MODULE_DRIFT_OK` 显式放行，080 §9.4）
7. 生成 `SHA256SUMS` + `<资产>.sha256`（`module_pack sums`：清单 = 整包 +
   manifest.json + **本版上传的**模块 zip；未变模块不在本 release 资产里不列，
   它经 manifest 引用上版；sidecar 照旧只给整包 zip）
8. 完成后把新包自动解压到验收目录 `D:\下载\pi-flash`（旧目录送回收站；`PF_ACCEPT_DIR` 可改；
   上一版验收实例还开着则跳过并给出手工命令）并响提示音，再打印尾部块（下一步是 §3.2
   人工验收，不是直接 ship）

### 3.2 发布包人工验收（所有者执行；八步全绿之后、ship.sh 之前）

验收对象 = `dist/pi-flash-<v>-win32-x64.zip`（即将上传的那份）。
release.sh 第 8 步结束时会自动把这份 zip 解压到 `D:\下载\pi-flash`（zip 根自带 `pi-flash/` 包装目录，
落地即该目录；旧目录送回收站）并响提示音——听到即可直接运行该目录包内 `pi-flash.exe`，不必等 agent。
自动解压没成功时（上一版验收实例还开着、`D:\下载` 不存在等），脚本会回显下面这条手工命令
（Git Bash 下 `tar` 是 GNU tar，不识 zip 会报 "This does not look like a tar archive"，必须用 System32 bsdtar 全路径）：

```bash
/c/Windows/System32/tar.exe -xf dist/pi-flash-<v>-win32-x64.zip -C "D:/下载"
```
所有者直接运行该目录包内 `pi-flash.exe`，由所有者验证本版改动是否生效。

- 通过 → `touch dist/MANUAL-OK-<v>`（ship.sh 前置校验认此标记；release.sh 重跑会清掉标记，重打包即重验）
- 不通过 → 修因后整脚重跑 release.sh

### 3.3 发版收尾（一条命令；排查时按手动序列逐步走）

```bash
scripts/ship.sh <v> tmp/release-notes-<v>.md
```

前置校验（版本三处一致、dist 资产在位、tag 未占用、§3.2 标记在位）→ **模块
preflight**（`module_pack preflight` 在**推 tag 之前**跑：本地资产 vs manifest /
SHA256SUMS 对账 + 被引用的旧 release 资产经 `gh api` 核在位与字节数；不过的处置
`PF_MODULE_FORCE_UPLOAD=<模块,…>` → `retag --upload` 改 tag=本版并重出 SHA256SUMS，
080 §9.5）→ 发版提交（pathspec 限五文件）→ tag → 推 main + tags →
`gh release create` 挂**整包三件 + manifest.json + 本版模块 zip**。等价手动序列（顺序敏感）：

```bash
git add crates/app/Cargo.toml npm/package.json Cargo.lock docs/CHANGELOG.md docs/CHANGELOG_EN.md
git commit -m "release v<v>" -- crates/app/Cargo.toml npm/package.json Cargo.lock docs/CHANGELOG.md docs/CHANGELOG_EN.md
git tag v<v>
MODULE_ASSETS=$(node scripts/module_pack.mjs preflight --version "<v>")   # stdout = 上传清单
git push && git push --tags                       # ① 先推 tag（触发 publish-npm OIDC job）
gh release create "v<v>" --verify-tag --title "v<v>" \
  --notes-file "tmp/release-notes-<v>.md" \
  "dist/pi-flash-<v>-win32-x64.zip" \
  "dist/pi-flash-<v>-win32-x64.zip.sha256" \
  "dist/SHA256SUMS" \
  "dist/manifest.json" \
  ${MODULE_ASSETS}                                # ② 紧跟其后；模块 zip 只传本版变更的
cd npm && npm publish                             # ③ 仅首发/回退需要；配好 OIDC 后由 CI 自动，跳过
```

- **commit 必须带 pathspec**（如上）：工作区可能有并行会话 staged 的内容，裸 `git commit` 会把它卷进发版提交
- **不发布 macOS**（§1 定夺）：`release-macos` workflow 已停用，不会自建 release，①→② 无需抢时间
- 尾部块内的 `npm publish` 与 CI 的 `publish-npm.yml` **二选一**，勿双跑（重复发版报 EPUBLISHCONFLICT，job 红）
- tag 已存在且指向旧提交（测试期残留）时：发版前 `git tag -f v<v>` + 强制推 tag。`gh release create --verify-tag` 只校核tag 存在，不校核指向哪个 commit

### 3.4 等 publish-npm

tag 推送后 `publish-npm.yml` 自动 OIDC 发薄壳（分钟级），无需干预；失败看 §6。

## 4. npm 发布的自动化边界

| 环节 | 归属 | 说明 |
|---|---|---|
| 0.1.0 首发 | 手动（已完成） | npm 不支持 OIDC 发首版（npm/cli#8544），浏览器 2FA 仅此一次 |
| Trusted Publisher 配置 | 手动，npmjs 网页 | `danielbill/pi-flash` + workflow **`publish-npm.yml`**（逐字）+ **勾 Allowed action `npm publish`**；Environment name 留空；**配置后 2 天内须有一次成功发布完成绑定**，过期删除重建（不可编辑） |
| 此后每次发版 npm publish | 自动 | tag 推送 → `publish-npm.yml`：`id-token: write` OIDC 换票（零长效 token）、npm ≥11.5.1、自动 provenance |
| 终态加固 | 手动，一次性 | OIDC 验证成功后：Package Settings → Publishing access → **Require 2FA and disallow tokens**（此后长效 token 全禁，2027-01 bypass-token 直发移除前完成过渡） |

## 5. 发版后验收

> 定位：本节是**确认**不是发现——e2e 类验证的触发点在**提交日**（谁改谁当场跑，
> 0.5.0 实录：打包清单变更的 secret-e2e 攒到发版日补跑被终止，悬了一整个发版周期）。

- [ ] 凭据取回链路（**触发点=提交日**：本周期内任何动了 auth.json / pif-secret /
      打包清单（release.sh、extensions/）的提交，其作者当场跑过并绿；发版日仅确认）：
      `cargo build --release -p app && cargo build --release -p pi-link --bin pif-secret && scripts/secret-e2e.sh`
      （模拟包内存 key → 标记指向包内 helper → 凭据库取回 → 藏起即断放回即通；
      隔离目录 + pif-ui，不碰真实 ~/.pi；带 `E2E_SECRET_KEY=<真 key>` 加验真对话，
      用例见 test/042-1/pif-secret-packaging/case.md）
- [ ] `gh release view v<v>`：整包三件 + `manifest.json` + 本版模块 zip 在
      （模块 zip 数量 = 本版变更模块数；**首个组件式版本四模块全传**，此后 node /
      pi-core / exts 走缓存与跨 release 引用，通常只有 app 或连 app 也没有）
- [ ] `gh release view v<v>` 正文双语（`<!-- EN -->` 为 HTML 注释不渲染；纯中文发版的用
      `gh release edit v<v> --notes-file <双语文件>` 补挂英文）
- [ ] `npm view pi-flash version --registry=https://registry.npmjs.org/` == `<v>`
      （OIDC 自动发时另看 Actions `publish-npm` 绿。CI 绿 ≠ registry 立即可查：
      npm "being processed" 有 **1–2 分钟**传播延迟，日志见 `+ pi-flash@<v>` 即发成功，稍等再核。
      npmjs.com 版本页显示 **Validating** = 已收件、校验中，registry 404 属预期——
      **agent 不轮询等待，通知用户即可**，处置见 §6 校验滞留行）
- [ ] 真机更新链路（**触发点=提交日**：本周期内任何动了 updater / npm 薄壳 / 载荷结构
      的提交，其作者当场跑过并绿；发版日仅确认）：
      `cargo build && scripts/upd-e2e.sh`
      （081 §7 的夹具：真 release zip + 本地假 API/镜像，隔离目录 + pif-ui 驱动，
      不碰真实安装、不改版本号；组件式四场景见 080-软件自动更新 §7——组件式
      夹具还需 `dist/pi-flash/` 组装树）
      （github 直连/镜像与 release 构建需有网环境另验）
- [ ] macOS：不在支持范围，**无 darwin 资产可验**
- [ ] 通知测试者；镜像站（npmmirror）同步有延迟，**首装带 `--registry` 官方源**

## 6. 异常处置

| 症状 | 处置 |
|---|---|
| 烟测 ✗ 启动有输出 | 脚本已自动歇 3s 重试一轮（Defender 对新拷 exe 的瞬时锁属瞬时失败，0.5.0 实录）；两轮都败才看 `dist/smoke.log`；perf 行 = `PI_FLASH_PERF` 门控回归，修码重跑；其它前缀行（如 `[scheduler]` / `[tasks]`）同理 = 该模块诊断没落 pfctx.log 的门控回归，修码重跑（排查判据见 `docs/agents/engineering.md` 发版脚本节） |
| 烟测 ✗ 就绪信号超时 | 实例 60s 内没走到调度泵。看 `dist/smoke-home/pfctx.log` 走到了哪一步、`dist/smoke.log` 有无报错；启动卡死 / 崩溃 = 修码重跑。若改过调度器日志 tag、或默认关了 `auto_tasks`（含环境变量 `PI_FLASH_AUTO_TASKS=0`），同步改 release.sh 的 `SMOKE_READY_RE` |
| 烟测 ✗ 调度 recover 失败 | 隔离 home 首启连任务库都打不开 = 首装即坏，修码重跑 |
| 烟测 ✗ 烟测实例未能终止 | 按 PID 树杀后 5s 仍存活：`tasklist` 里找 `dist\pi-flash\pi-flash.exe` 手动结束后重跑 |
| 门禁 ✗ 工作区不干净 | 等并行会话自行提交；勿 stash / 勿代提交。CHANGELOG 差异只在本版本段内的（预写的新段 / 上一轮收编的段）脚本已自动放行；段外改动自行提交后再整脚重跑 |
| 体积守卫 ✗（>250MB 或 > 上一版 ×1.8） | 打包现场混入异物（0.5.0：extensions 里 target-check 4.3GB 随包）；step 0.5 预清理只清已知模式，按 `du -sh dist/pi-flash/*` 查体积构成，清完重跑。模块拆包段另看 Σ 上限（整包 + 4 模块 + manifest，080 §9.4） |
| 漂移守卫 ✗（node/pi-core 同组件版本、tree-key 变了） | 同一组件版本出了两份字节 = 构建非确定性或源被污染，**先查因**（`git status`、vendor 改动、node_modules 重装）；确属有意变更 → 由所有者确认后 `PF_MODULE_DRIFT_OK=node,pi-core` 重跑，禁止默认放行 |
| ship preflight ✗（被引用的旧 release 资产缺失/字节不符） | 上版资产被清或被改 → 这些模块必须随本版重传：`PF_MODULE_FORCE_UPLOAD=<模块,…> scripts/ship.sh …`（自动 `retag --upload` + 重出 SHA256SUMS 后继续） |
| 模块缓存起疑（`dist/module-cache/` 命中但校验不过） | 自愈重压，无需干预；反复出现 = 磁盘问题，删整个 `module-cache/` 重跑 |
| ship.sh ✗ tag 已存在 / push 断网 / release 撞名 | 分别见 §0 永不复用、§6 git push 断网、§6 release 撞名；脚本各步失败信息已带对应处置 |
| ship.sh ✗ 缺 `dist/MANUAL-OK-<v>` | 未做 §3.2 人工验收，或 release.sh 重跑后标记已清（重打包即重验）→ 按 §3.2 验收通过后 `touch dist/MANUAL-OK-<v>` 再 ship |
| git push 断网 | 网络恢复重推，本地提交不丢；勿强推 |
| 资产漏挂 / 传坏 | `gh release upload v<v> <文件> --clobber` |
| `gh release create` 撞名 | 多半是同名 release 已存在 → `gh release upload v<v> <资产> --clobber` 补挂 |
| npm publish ENEEDAUTH/EOTP | 检查 trusted publisher 是否配好（Actions 里看 OIDC 日志）；未配则手动浏览器授权；勿新建长效 token（除非走 bypass-token 过渡方案） |
| Trusted Publisher 过期 | npmjs 删除重建，2 天窗口内再发一版完成绑定 |
| npm 版本发错 | 禁止重发同版本 → 前向修复，版本号由所有者拍板（§0） |
| `publish-npm` 报 cannot publish over the previously published versions | 测试期手发过同号：先 `npm unpublish pi-flash@<v>`（**需登录 + 2FA，注意 72h 窗口**），再 `gh run rerun <publish-npm run id>` 让 OIDC 重发。本机 npmjs token 可能已失效（写操作 exit 0 但 registry 无变化）→ unpublish 后必须回 registry 核对 `npm view pi-flash versions` |
| npmjs.com 版本页显示 **Validating**、registry 一直 404（0.1.6 实录：CI exit 0 + provenance 已签，滞留 1h+，status 页全绿） | 请求已被 npm 收件、正跑校验队列，非内容被拒。**禁重发、禁重跑 CI job**（实体化后必撞重号）；**agent 不轮询等待，通知用户即可，后续由用户定夺**。参考阈值：滞留 12h 可提 npm support 工单、24h 必提（材料：包名/版本/publish 时刻/CI run 链接/shasum/provenance 透明日志链接）。版本未实体化 ≠ 已发布（§0.3 不烧号），若最终被弃，经所有者点头可重发同号 |
| 薄壳安装 404（包已上线、资产未挂） | 竞态窗口：等资产挂完，`npm rebuild pi-flash` 重试 |
| 薄壳下载 SHA-256 不符 | 自动删除并失败；确认资产与 sidecar 同批上传，重装 |
| gate.sh 没秒过、走了本地兜底 | CI 红：看 Actions 日志，修码后重新推送；CI 只是还没跑完：等它绿后重跑 `scripts/gate.sh`（秒级），或让兜底跑完（约 6–10 分钟）。两个都红 = 不发 |
| 兜底里 cargo 报 `memory allocation of … bytes failed` | 内存不够，不是代码问题：关掉些占内存的程序再跑，或再调低 `PF_GATE_JOBS`（默认 2） |
| 验收包自动解压没成 | 多半是上一版验收实例还开着（exe 被占用）：关掉后按脚本回显的手工命令解压。旧目录一律送回收站，脚本不会永久删除 |

## 7. 速查

```bash
# 版本现状（三处 + tag）
grep -m1 '^version' crates/app/Cargo.toml && grep -m1 '"version"' npm/package.json && git tag
# 发版门禁（确认 HEAD 的 CI；不绿则本地兜底 cargo test ∥ e2e ∥ check_arch --static）
scripts/gate.sh
# 架构守卫本地快查（行数/视图函数红线，非测试行数口径；完整版在 CI 每次 push 跑）
scripts/check_arch.sh --static
# 官方源核对
npm view pi-flash version dist-tags --registry=https://registry.npmjs.org/
# 发布包人工验收通过标记（§3.2；release.sh 重跑即作废，ship.sh 缺它拒发）
touch dist/MANUAL-OK-<v>
```

## 8. 关联

- 设计：`docs/模块设计/080-软件分发.md`（方案、包结构、运行机制、限制）
- 变更史：`docs/CHANGELOG.md` 、 `docs/CHANGELOG_EN.md`
- CHANGELOG编写规范：`docs/CHANGELOG规范.md`
