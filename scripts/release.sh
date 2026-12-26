#!/usr/bin/env bash
# pi-flash 打包发布标准程序（Windows x64 绿色包）。
#
# 用法：
#   scripts/release.sh <版本号> <说明文件.md>
#   例：scripts/release.sh 0.2.0 tmp/release-notes-0.2.0.md
#
# 步骤：校验工作区 → 更新版本号（Cargo + npm 薄壳同同步）→ release 构建 →
# 组装 dist/pi-flash（exe + pif-secret.exe + node.exe + vendor/pi 裁非宿主
# esbuild + 启动说明）
# → 包内烟测 → 更新 CHANGELOG.md / CHANGELOG_EN.md → 压缩 dist/pi-flash-<版本>-win32-x64.zip
# → 模块拆包 + manifest.json（同一棵组装树切 app/node/pi-core/exts 四模块 zip，
# 080-模块化载荷更新 §9）
# → 生成 SHA256SUMS 与 <资产>.sha256（npm 薄壳下载校验用，080-软件分发 §4）
# → 自动把新包解压到验收目录（RELEASE.md §3.2 人工验收的第一步；PF_ACCEPT_DIR 可指定）。
#
# 结束后跑 scripts/ship.sh <版本> <说明文件> 收尾（发版提交 → tag 推送触发
# publish-npm.yml 自动发薄壳 → gh release create 挂资产）。
# macOS 不发布（RELEASE.md §1，2026-10-12 所有者定夺）。
#
# ⛔ 本脚本绝不跑格式化：不在这里插任何 `cargo fmt` / rustfmt 步骤。发版阶段只做
# 校验/构建/打包，源码必须保持「跑过测试的那一份」（理由与实测代价见
# docs/agents/engineering.md §多 agent 风格不一致）。

set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)

VERSION=${1:-}
NOTES_FILE=${2:-}
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "用法: scripts/release.sh <x.y.z> <说明文件.md>"; exit 1; }
[[ -f "$NOTES_FILE" ]] || { echo "说明文件不存在: $NOTES_FILE"; exit 1; }
grep -q '^<!-- EN -->\r\?$' "$NOTES_FILE" || { echo "说明文件必须双语（中文段 + <!-- EN --> + 英文段）: $NOTES_FILE"; exit 1; }
ZIP_NAME="pi-flash-${VERSION}-win32-x64.zip"

# --- 0. 前置校验 -----------------------------------------------------------
# only tracked changes block a release; untracked scratch files (e.g.
# buglist.md) never enter the build
# 同版本残迹放行（0.5.0 实录：上一次中止的 step1 已改版本号，重跑被自家残迹卡门禁，
# 每轮都要手工还原三件套）：脏文件仅限版本三件套、且 Cargo.toml / package.json
# 内容已是目标版本 = 确定性残迹，放行（step1 的 sed 幂等重打）；Cargo.lock 由
# step2 构建确定性重生成，同批放行。版本不符 = 人工误动，照旧硬失败。
# CHANGELOG 段内残迹放行（0.6.1 实录：整脚跑完后修因重跑——§3.2 验收不过的既定
# 路径——被上一次 step5 收编的两份 CHANGELOG 卡门禁，每轮先手工提交、多发一个
# 中间提交）：两份 CHANGELOG 的未提交差异只许落在**本版本段**内（段外逐字节同
# HEAD）= 确定性残迹，放行（step5 upsert 幂等原地重写该段）。段外有改动照旧硬
# 失败——ship.sh 把整份文件卷进发版提交，段外未提交内容绝不能搭车。
DIRTY=$(git status --porcelain --untracked-files=no)
if [[ -n "$DIRTY" ]]; then
  RESIDUE_OK=1
  # 去掉 [VERSION] 段（其标题行至下一个 `## [` 之前），段外内容原样输出
  strip_ver_section() {
    awk -v ver="$VERSION" '
      BEGIN { esc = ver; gsub(/\./, "\\.", esc) }
      /^## \[/ { skip = ($0 ~ "^## \\[" esc "\\]") }
      !skip'
  }
  # 段外与 HEAD 逐字节一致（行尾 CRLF/LF 归一后比）→ 0；文件未入库/被删 → 1
  changelog_residue_ok() {
    [[ -n "$(git show "HEAD:$1" 2>/dev/null)" ]] || return 1
    diff <(git show "HEAD:$1" | strip_ver_section | tr -d '\r') \
         <(tr -d '\r' < "$1" | strip_ver_section) > /dev/null 2>&1
  }
  while IFS= read -r line; do
    f=${line#?? }; f=${f#\"}; f=${f%\"}
    case "$f" in
      Cargo.lock) ;;
      crates/app/Cargo.toml) grep -q "^version = \"$VERSION\"" "$f" || RESIDUE_OK=0 ;;
      npm/package.json)      grep -q "\"version\": \"$VERSION\"" "$f" || RESIDUE_OK=0 ;;
      docs/CHANGELOG.md|docs/CHANGELOG_EN.md)
        changelog_residue_ok "$f" || RESIDUE_OK=0 ;;
      *) RESIDUE_OK=0 ;;
    esac
  done <<< "$DIRTY"
  if [[ "$RESIDUE_OK" == 1 ]]; then
    echo "    检测到同版本残迹（三件套已是 $VERSION，CHANGELOG 差异仅在本版本段内），放行整脚重跑"
  else
    echo "✗ 工作区有未提交改动，先提交再发布："
    git status --short
    exit 1
  fi
fi
[[ -f vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js ]] || {
  echo "✗ vendor/pi 未安装（cd vendor/pi && npm ci）"; exit 1;
}

# --- 0.5 打包现场预清理 + 随包扩展清点（全部前移到构建前：失败只花 1 秒，
# --- 留在组装期/压缩期才发现 = 白跑 4 分钟构建 + 16 秒压缩）-----------------
# 0.5.0 实录：extensions/pf-subagents/target-check（CARGO_TARGET_DIR 检查缓存，
# 4.3GB）随 cp -r 进包，90MB → 1.4GB，靠人眼在第 8 步才发现。git 已忽略的
# cargo 检查/构建缓存不属发版现场——仓库侧直接清，杜绝「dist 侧剥离漏网」与拷贝耗时。
# 0.10.5 实录：extensions/pf-subagents/node_modules（148MB，扩展目录内 npm install
# 的 pi 全量依赖树）随包撑爆 Σ 250MB 守卫（270MB）——随包扩展运行时只依赖包内
# vendored pi（peer 由宿主解析），发版现场一律不带 node_modules。
for junk in extensions/*/target-check extensions/*/target extensions/*/node_modules; do
  [[ -d "$junk" ]] || continue
  echo "    预清理开发缓存：$junk"
  rm -rf "$junk"
done

# 045 / 001-4 / 090-6：随包扩展清单（唯一事实源）——PF 用 `-e <path>` 挂载，
# 运行时 lazy import SDK，无需构建，放 exe 旁 extensions/，与 subagents.rs /
# pfctx_manager.rs / service_ext.rs 的查找顺序一致。缺件 = 静默缺席：
#   pf-subagents    缺 = 没有 agent 工具（044）
#   pfctx-manager   缺 = 自我调试工具不注入（001，真机 2026-11-11 实锤）
#   pf-svc-runtime  缺 = ctx.service 执行域 shim 落空、service 声明告警（090-6）
#   pf-taskrunner   缺 = bash_bg_task（list/stop）不注册（095-1）
#   pf-runaway-guard 缺 = 工具参数流失控无刹车（42wm：模型空白复读可跑 25 分钟）
# 新增/下线随包扩展：改此清单 + extensions/ 仓库目录 + 对应 *_rs 查找链，三者同步。
SHIP_EXTS=(pf-subagents pfctx-manager pf-svc-runtime pf-taskrunner pf-runaway-guard)

# 双向清点（0.5.0 实录：pfctx-manager、pf-svc-runtime 两连漏，都是「目录在、
# 清单没有」的静默缺席）：清单外目录硬失败 + 登记但缺失硬失败。
if [[ -d extensions ]]; then
  for d in extensions/*/; do
    name=$(basename "$d")
    [[ " ${SHIP_EXTS[*]} " == *" $name "* ]] || {
      echo "✗ extensions/$name 不在随包清单 SHIP_EXTS：先登记发版清单并接好查找链，或移出 extensions/"; exit 1;
    }
  done
fi
for ext in "${SHIP_EXTS[@]}"; do
  [[ -d "extensions/$ext" ]] || { echo "✗ extensions/$ext 在随包清单中但目录缺失，对应能力将静默缺席"; exit 1; }
done

echo "==> 1/8 更新版本号 -> $VERSION"
sed -i "s/^version = \".*\"/version = \"$VERSION\"/" crates/app/Cargo.toml
grep -q "version = \"$VERSION\"" crates/app/Cargo.toml || { echo "✗ 版本号替换失败"; exit 1; }
# npm 薄壳包与 Cargo 同版本（080 §4：版本三处单点改写，禁止手改两处）
sed -i "s/\"version\": \".*\"/\"version\": \"$VERSION\"/" npm/package.json
grep -q "\"version\": \"$VERSION\"" npm/package.json || { echo "✗ npm 薄壳版本号替换失败"; exit 1; }

echo "==> 2/8 release 构建（先签宿主证明，再构建）"
# 090-5 L3：官方构建必须带 PF_BUILD_PROOF——占位符包的内层 wasm 插件全部拒载。
# 签名端在插件仓（inner/scripts/proof.mjs，Node 内置 crypto 零依赖）；
# build.rs 只做 env→常量（rerun-if-env-changed 已声明，env 从无到有必触发重编）。
# kid 默认 dev-2026（当前唯一密钥，公钥已随插件编译）；生成正式密钥后
# PF_RELEASE_KID=<new-kid> 覆盖，私钥缺失 = 硬失败，绝不静默出占位符包。
PF_PLUGINS_DIR="${PF_PLUGINS_DIR:-$(cd "$ROOT/.." && pwd)/pi-flash-plugins}"
PROOF_KID="${PF_RELEASE_KID:-dev-2026}"
PROOF_KEY="${PF_BUILD_KEY:-$PF_PLUGINS_DIR/inner/keys/priv/$PROOF_KID.pk8.pem}"
PROOF_SCRIPT="$PF_PLUGINS_DIR/inner/scripts/proof.mjs"
[[ -f "$PROOF_SCRIPT" ]] || { echo "✗ 找不到 proof.mjs: $PROOF_SCRIPT（PF_PLUGINS_DIR 可覆盖，默认仓旁 pi-flash-plugins）"; exit 1; }
[[ -f "$PROOF_KEY" ]] || { echo "✗ 宿主证明私钥缺失: $PROOF_KEY（插件仓跑 proof.mjs keygen --kid $PROOF_KID；流程见 pi-flash-plugins/inner/README.md）"; exit 1; }
# proof.mjs 输出两行 export（PF_BUILD_PROOF=<b64(payload).b64(sig)> / PF_BUILD_KID=<kid>；
# 纯 base64 字符集，eval 安全）。签名失败时 substitution 为空 → 下方非空校验拦截。
eval "$(PF_BUILD_KEY="$PROOF_KEY" node "$PROOF_SCRIPT" sign --kid "$PROOF_KID" --build-id "v$VERSION" --version "$VERSION")"
[[ -n "${PF_BUILD_PROOF:-}" && -n "${PF_BUILD_KID:-}" ]] || { echo "✗ 宿主证明签名失败（proof.mjs 无输出）"; exit 1; }
export PF_BUILD_PROOF PF_BUILD_KID
echo "    宿主证明已签：kid=$PF_BUILD_KID build-id=v$VERSION"
# app 与两个独立 bin 合并为一次 cargo 调用：pif-secret/pi 不在 app 依赖图里，必须
# 显式 --bin（实测 cargo build -p app 不产出它们，2026-11-02）；合并后共享依赖只编
# 一遍，三目标由 cargo jobserver 并行调度（原三条串行命令要等 app 全部落地才轮到
# 两个小 bin，白占尾部几分钟）
BUILD_T0=$SECONDS
# 输出过 tee 落 tmp/release-build.log 供数 warning（见下）；pipefail 已开，cargo 非零退出照常中止
mkdir -p "$ROOT/tmp"
cargo build --release -p app -p pi-link --bin pi-flash --bin pif-secret --bin pi 2>&1 | tee "$ROOT/tmp/release-build.log"
echo "    [perf] release 构建（app+pif-secret+pi 并行）耗时 $((SECONDS - BUILD_T0))s"
# 「构建无新警告」原由 check_arch §5 另跑一遍 dev 构建来数（发版日约 3.5 分钟；2026-12-22 起
# 发版门禁只确认 CI、不再本地重跑）。同一份源码 release 构建照样出 warning 行，直接数这次
# 构建的输出。口径不变：只回显不拦（基线对比交 CI，本地以不新增为准）。
echo "    warnings: $(grep -c '^warning' "$ROOT/tmp/release-build.log" || true)（以不新增为准）"
# 产物自检：b64("pf-official|") = cGYtb2ZmaWNpYWx8，注入成功则 proof 常量必在
# exe 字符串段（占位符字面量散布多处回退路径，不能作阴性信号，只验阳性）。
grep -aq "cGYtb2ZmaWNpYWx8" target/release/pi-flash.exe \
  || { echo "✗ exe 中未找到宿主证明（env 未生效或构建缓存异常），拒绝打包"; exit 1; }
echo "    宿主证明已烙入 exe（自检通过）"

echo "==> 3/8 组装 dist/pi-flash"
rm -rf dist/pi-flash "dist/$ZIP_NAME" "dist/${ZIP_NAME}.sha256" dist/SHA256SUMS dist/manifest.json "dist/MANUAL-OK-${VERSION}"  # 标记随产物清：重打包即重验（RELEASE.md §3.2）
mkdir -p dist/pi-flash/vendor
cp target/release/pi-flash.exe dist/pi-flash/
# 042-1：pif-secret.exe 必须与 pi-flash.exe 同目录随包分发——auth.json 标记条
# 目是 pi 从系统凭据库取回 key 的唯一桥（pi 无 keyring 能力，靠 `!cmd` 执行它），
# helper_exe() 按 current_exe 同目录写绝对路径，包里缺它 = 用户侧全断。
[[ -f target/release/pif-secret.exe ]] || {
  echo "✗ target/release/pif-secret.exe 缺失（第 2 步构建应已产出）"; exit 1;
}
cp target/release/pif-secret.exe dist/pi-flash/
# 081：pi.exe 是全局 pi 前置 shim——PF 启动/更新时注册到
# %LOCALAPPDATA%\pi-flash\bin 并写 pi-target.json 指针；包内缺席则注册静默跳过。
[[ -f target/release/pi.exe ]] || {
  echo "✗ target/release/pi.exe 缺失（第 2 步构建应已产出）"; exit 1;
}
cp target/release/pi.exe dist/pi-flash/
NODE_BIN=$(command -v node || true)
[[ -n "$NODE_BIN" ]] || { echo "✗ 找不到 node（PATH 或 PI_FLASH_NODE）"; exit 1; }
cp "$NODE_BIN" dist/pi-flash/node.exe
# 拷树用 robocopy 多线程（/MT:32）。MSYS `cp -r` 逐文件串行，新文件首次打开要等杀软 ~22ms
# （engineering.md「发版脚本」节），0.10.7 实录 vendor/pi 16283 文件 5 分 55 秒——比 release
# 构建还长；robocopy 实测 21477 文件 8 秒。退出码 <8 均为成功（1 = 拷了文件），≥8 才是失败。
# Git Bash 会把 /E /MT:32 这类开关当 POSIX 路径改写，MSYS_NO_PATHCONV 关掉转换（MSYS2 本体
# 认 MSYS2_ARG_CONV_EXCL，一并设）；没有 robocopy 的宿主回落 cp -r。
copy_tree() {
  local rc=0
  if command -v robocopy > /dev/null 2>&1; then
    MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' robocopy "$(cygpath -w "$1")" "$(cygpath -w "$2")" \
      /E /MT:32 /NFL /NDL /NJH /NJS /NP /R:1 /W:1 || rc=$?
    (( rc < 8 )) || { echo "✗ robocopy 失败（退出码 $rc）：$1 -> $2"; exit 1; }
  else
    cp -r "$1" "$2"
  fi
}
copy_tree vendor/pi dist/pi-flash/vendor/pi
# 预热：robocopy 写出的文件还没被杀软扫过，后面单线程读它的步骤（bsdtar 压缩）每个文件
# 首次打开要等 ~16ms——实测 robocopy 刚拷出的树压缩 266 秒，热树 21 秒。`cp -r` 没这个问题
# 是因为它写每个文件时就同步被扫了（这正是它慢的原因）。这里 32 路并发把每个文件打开一遍，
# 扫描成本被并发摊平，之后整棵树都是热的。失败不中止（只是优化）。
warm_tree() {
  UV_THREADPOOL_SIZE=32 node -e '
    const fs = require("fs"), p = require("path"); const root = process.argv[1]; const files = [];
    const walk = d => { for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const f = p.join(d, e.name); if (e.isDirectory()) walk(f); else if (e.isFile()) files.push(f); } };
    walk(root);
    let i = 0, live = 0, bad = 0;
    const next = () => {
      if (i >= files.length) { if (live === 0) process.exit(bad ? 1 : 0); return; }
      live++; fs.open(files[i++], "r", (err, fd) => {
        if (err) bad++; else fs.close(fd, () => {});
        live--; next();
      });
    };
    for (let k = 0; k < 32; k++) next();
  ' "$1"
}
# vendor/pi/tmp 是本地探查/更新测试的下载缓存（tgz + 解包目录，2026-11-30 实测 42MB），
# 不属发版现场——cp -r 会照搬，zip 凭空胖 19MB（94MB → 112MB）。源侧缓存不动，
# 只在包内剥掉；正常运行/更新不读这里（更新载荷落 PF 数据目录）。
if [[ -d dist/pi-flash/vendor/pi/tmp ]]; then
  rm -rf dist/pi-flash/vendor/pi/tmp
  echo "    已从包内剥离 vendor/pi/tmp（本地下载缓存，勿随包）"
fi
# 同理 vendor/pi/tmp-repro*.mjs（gitignore 的本地复现脚本；0.9.0 实录：三个脚本随包进了
# vendor/pi/）。体积守卫拦不住这种十 KB 级的异物，而 pi-core 要跨版本逐字节不变才谈得上
# 复用——本地草稿一个都不能带。源侧不动，只在包内剥。
for f in dist/pi-flash/vendor/pi/tmp-repro*.mjs; do
  [[ -f "$f" ]] || continue
  rm -f "$f"
  echo "    已从包内剥离 ${f#dist/}（本地复现脚本，勿随包）"
done
# npm 原子安装的暂存目录 `.<包名>-<6~10 位随机>`（与目标包目录同级）：npm ci 跑到一半时
# 被这里的 cp -r 撞上就会随包（0.9.0 实录：@earendil-works 下七个空壳目录）。只有
# 空壳、永不是真包，而 pi-core 要跨版本逐字节不变才谈得上复用——按名剥掉。
while IFS= read -r d; do
  case "$(dirname "$d")" in
    */node_modules|*/node_modules/@*) ;;
    *) continue ;;
  esac
  [[ "$(basename "$d")" =~ ^\.[^.]+-[A-Za-z0-9]{6,10}$ ]] || continue
  rm -rf "$d"
  echo "    已从包内剥离 ${d#dist/}（npm 安装暂存残留）"
done < <(find dist/pi-flash/vendor/pi/node_modules -mindepth 1 -type d -name '.*-*')

# 045 / 001-4 / 090-6：随包扩展分发（清单事实源与双向清点在 step 0.5，构建前已过）。
# 清点已在 step 0.5 构建前双向过掉，此处直接分发。
mkdir -p dist/pi-flash/extensions
for ext in "${SHIP_EXTS[@]}"; do
  copy_tree "extensions/$ext" "dist/pi-flash/extensions/$ext"
  echo "    $ext 扩展已随包分发"
done

# target-check/（CARGO_TARGET_DIR 检查缓存，git 已忽略）是开发期垃圾，cp -r 会照搬
# → 0.5.0 曾把包撑到 1.4GB（正常 ≈90MB），dist 侧剥掉，仓库侧不动。
for d in dist/pi-flash/extensions/*/target-check; do
  [[ -d "$d" ]] || continue
  rm -rf "$d"
  echo "    ⚠ 已从包内剥离 ${d#dist/}（开发缓存，勿入库勿随包）"
done

# 裁掉非宿主平台 esbuild 二进制（vendor/pi 416MB 里 284MB 是 26 个平台副本，
# 每包只用 win32-x64 一个 → 下载体积 200MB+ → ≈120MB；见 080 §1.2）。
# pi 1.2.0 起不再依赖 esbuild（bundle 零引用、依赖树无平台包）——目录不存在
# 即跳过裁剪，包里本来也没有可裁的东西。
ESBUILD_DIR="dist/pi-flash/vendor/pi/node_modules/@earendil-works/pi-coding-agent/node_modules/@esbuild"
# npm 提升（hoist）后 @esbuild 可能落在 vendor/pi/node_modules 顶层，两处都认
[[ -d "$ESBUILD_DIR/win32-x64" ]] || ESBUILD_DIR="dist/pi-flash/vendor/pi/node_modules/@esbuild"
if [[ -d "$ESBUILD_DIR/win32-x64" ]]; then
  for d in "$ESBUILD_DIR"/*; do
    [[ "$(basename "$d")" == "win32-x64" ]] || rm -rf "$d"
  done
  echo "    esbuild 裁剪完成（保留 win32-x64）"
else
  echo "    无 @esbuild 平台目录（pi 1.2.0+ 已不依赖 esbuild），跳过裁剪"
fi

cat > dist/pi-flash/启动说明.txt <<EOF
pi-flash v${VERSION} — pi coding agent 的桌面壳（Windows x64）

启动：双击 pi-flash.exe（无需安装，node 已内置，vendor/pi 已内置）。

首次使用：
1. 配置模型 API Key：底部「模型」-> 选择 provider -> 填入 API Key 保存
   （密钥本体存系统凭据库，auth.json 只留取回标记，与 pi CLI 共用）
   注意：包内 pif-secret.exe 是密钥取回通道，必须与 pi-flash.exe 同目录，勿删勿移。
2. 全局 pi 命令：pi-flash 首次运行/更新时把内置 pi 内核注册为系统默认
   （%LOCALAPPDATA%\pi-flash\bin\pi.exe 前置转发，新开终端生效）
3. 快捷方式请指向固定入口（安装版 payload\pi-flash.exe；解压版为解压目录内 pi-flash.exe），
   勿指向带版本号的目录，旧版本目录会被自动清理

数据位置：pi 数据 ~/.pi/agent/（sessions、settings.json、auth.json、models 缓存）；
         pi-flash 自己的配置 ~/.pi-flash/（workspace / app-settings / session-index / recents / catalog-cache）
EOF
# 本版双语 release notes（更新日志 tab 直接打开它；文件名带版本号与源文件
# 同名；双语：中文段在上、<!-- EN -->、英文段在下，中英用户同页可读；
# CHANGELOG 是开发日志，不入包）
cp "$NOTES_FILE" "dist/pi-flash/release-notes-$VERSION.md"

# dist 总量守卫（组装后、烟测/压缩前）：正常解压态 ≈320MB（exe 91M + node 90M +
# vendor 136M + 扩展 ≈200M 内），0.5.0 事故态 4.8GB——超 500MB = 组装混入异物，
# 此处中止只损失拷贝时间，留到压缩后才发现多付烟测+压缩且体积守卫报数更晚。
# 统计用 node 遍历（原生 stat，不逐文件打开）：首行 = 总量 MB，其后每行「MB<TAB>顶层条目」，
# 超限时直接当构成明细。同一条杀软陷阱的另一面——MSYS `du` 逐文件 stat，冷树实测 263 秒
# （热树 2 秒），robocopy 刚拷出的树上 181 秒；node 同树 <1 秒。node 取不到数才回落 du。
# 口径 = 文件字节数之和，比 du 的磁盘占用小一份簇余量（0.10.7 实测 312 vs 342），与下方
# 守卫注释里「正常 ≈320MB」同一口径。
TREE_REPORT=$(node -e '
  const fs = require("fs"), p = require("path"); const root = process.argv[1]; let total = 0; const top = [];
  const walk = d => { let s = 0; for (const e of fs.readdirSync(d, { withFileTypes: true })) {
    const f = p.join(d, e.name); if (e.isDirectory()) s += walk(f); else if (e.isFile()) s += fs.statSync(f).size; } return s; };
  for (const e of fs.readdirSync(root, { withFileTypes: true })) {
    const f = p.join(root, e.name); const s = e.isDirectory() ? walk(f) : (e.isFile() ? fs.statSync(f).size : 0);
    total += s; top.push([s, e.name]); }
  console.log(Math.floor(total / 1048576));
  for (const [s, n] of top.sort((a, b) => b[0] - a[0])) console.log(Math.ceil(s / 1048576) + "\t" + n);
' dist/pi-flash 2>/dev/null) || TREE_REPORT=""
DIST_MB=$(head -n 1 <<< "$TREE_REPORT")
if [[ ! "$DIST_MB" =~ ^[0-9]+$ ]]; then
  TREE_REPORT=""; DIST_MB=$(du -sm dist/pi-flash | cut -f1)
fi
if [[ "$DIST_MB" -gt 500 ]]; then
  echo "✗ dist/pi-flash 总量 ${DIST_MB}MB 超 500MB（正常 ≈320MB）——组装混入异物："
  if [[ -n "$TREE_REPORT" ]]; then
    tail -n +2 <<< "$TREE_REPORT" | head -8 | sed 's/^/      /; s/\t/MB  /'
  else
    du -sh dist/pi-flash/* | sort -rh | head -8
  fi
  exit 1
fi
echo "    dist 总量 ${DIST_MB}MB，正常"
# 树是 robocopy 拷出来的冷树，烟测和压缩都要读它：先预热（见 copy_tree 上方说明）
WARM_T0=$SECONDS
warm_tree dist/pi-flash || echo "    ⚠ 预热未完成（只是优化，继续；后续压缩会慢几分钟）"
echo "    [perf] 预热耗时 $((SECONDS - WARM_T0))s"

echo "==> 4/8 包内烟测（隔离数据目录 + 就绪信号）"
# 烟测只验「启动无输出」，更新探查不属于启动门禁：release 构建默认跑更新检查，而
# GitHub Release 尚未创建时 /releases/latest 必404 → eprintln 污染日志（首发鸡生蛋）。
PI_FLASH_UPDATE_CHECK=0
export PI_FLASH_UPDATE_CHECK
# SMOKE_BEGIN —— 烟测整段自包含（只依赖 $ROOT；抽到临时脚本 source 后可直接单测）
# 三条设计（2026-11-23 0.6.1 发版实录，逐条对应一桩事故）：
#   1. 隔离数据目录：实例跑在 PI_FLASH_DIR=dist/smoke-home 上，不碰真实 ~/.pi-flash
#      ——调度器是活的，旧版烟测窗口内到期任务会被真实派发、recover 会动真实台账。
#      隔离的只是数据目录：用户级注册（pif-secret / pi shim 入 %LOCALAPPDATA%\pi-flash\bin、
#      全局 pi 指针指向本载荷）每次 release 启动都会做，无开关，属既有行为。
#   2. 就绪信号：等到隔离 home 的 pfctx.log 出现调度 recover 行（启动泵 spawn_boot_tasks
#      收尾语句之后的第一步）再杀，杀前再停留 SMOKE_SETTLE_SECS。旧版固定 sleep 6：
#      新 exe 首启被 Defender 扫描拖慢时实例还没走到调度泵就被杀，「零输出」是空放行
#      （0.6.1 当天 4 次烟测 2 次如此）。
#   3. 只杀自身：按 PID 杀烟测实例及其子树。旧版 taskkill //IM 杀全部同名实例，连
#      用户正在跑的一起杀（草稿/回合会丢）。
# 覆盖面取舍：隔离 home 是空的 → 走首装启动路径，不覆盖「恢复上次会话」那条路径
# （由 §3.2 所有者在真实数据上的人工验收覆盖）。
SMOKE_EXE="$ROOT/dist/pi-flash/pi-flash.exe"
SMOKE_LOG="$ROOT/dist/smoke.log"
SMOKE_HOME="$ROOT/dist/smoke-home"
SMOKE_PFCTX="$SMOKE_HOME/pfctx.log"
SMOKE_READY_MAX=60     # 等就绪信号上限（秒）：Defender 首启扫描实测拖 5s+，留足余量
SMOKE_SETTLE_SECS=5    # 就绪后停留（秒）：首轮 tick / 慢启动日志都落在这个窗口
# 就绪信号 = 下式在隔离 home 的 pfctx.log 命中。调度器或日志 tag 改动时同步改这里；
# 忘改的表现是「就绪信号超时」硬失败——宁可红，不可空放行。
SMOKE_READY_RE='\[scheduler\] recover '
SMOKE_FAIL=""
SMOKE_PID=""

# 烟测实例的 Windows PID（MSYS pid ≠ Windows pid；native exe 经 exec 后此值即其 PID）
smoke_winpid() { cat "/proc/$SMOKE_PID/winpid" 2>/dev/null; }

# 杀烟测实例及其子树（只按 PID，绝不按映像名——那会连用户实例一起杀）。
smoke_kill() {
  [[ -n "$SMOKE_PID" ]] || return 0
  kill -0 "$SMOKE_PID" 2>/dev/null || return 0
  local wp i=0
  wp=$(smoke_winpid)
  [[ -n "$wp" ]] && taskkill //PID "$wp" //T //F > /dev/null 2>&1
  while kill -0 "$SMOKE_PID" 2>/dev/null && (( i < 20 )); do sleep 0.25; i=$((i + 1)); done
  kill -0 "$SMOKE_PID" 2>/dev/null && return 1
  return 0
}

# 单轮：隔离 home 起 → 等就绪 → 停留 → 杀自身 → 验零输出。0 = 过；1 = 败（$SMOKE_FAIL）
smoke_once() {
  rm -rf "$SMOKE_HOME"
  mkdir -p "$SMOKE_HOME" || { SMOKE_FAIL="隔离 home 创建失败：$SMOKE_HOME"; return 1; }
  : > "$SMOKE_LOG"
  local home_win waited=0
  home_win=$(cygpath -w "$SMOKE_HOME")
  (cd / && PI_FLASH_DIR="$home_win" exec "$SMOKE_EXE") > "$SMOKE_LOG" 2>&1 &
  SMOKE_PID=$!
  while :; do
    if ! kill -0 "$SMOKE_PID" 2>/dev/null; then SMOKE_FAIL="进程提前退出"; return 1; fi
    if [[ -f "$SMOKE_PFCTX" ]] && grep -q "$SMOKE_READY_RE" "$SMOKE_PFCTX" 2>/dev/null; then
      break
    fi
    if (( waited >= SMOKE_READY_MAX * 2 )); then
      SMOKE_FAIL="就绪信号超时（${SMOKE_READY_MAX}s 未见 pfctx.log 调度 recover 行）"
      return 1
    fi
    sleep 0.5; waited=$((waited + 1))
  done
  echo "    就绪信号已到（$((waited / 2)).$((waited % 2 * 5))s），停留 ${SMOKE_SETTLE_SECS}s"
  sleep "$SMOKE_SETTLE_SECS"
  if ! kill -0 "$SMOKE_PID" 2>/dev/null; then SMOKE_FAIL="就绪后进程自行退出"; return 1; fi
  if grep -q '\[scheduler\] recover .* 失败' "$SMOKE_PFCTX" 2>/dev/null; then
    SMOKE_FAIL="调度 recover 失败（隔离 home 首启）"; return 1
  fi
  smoke_kill || { SMOKE_FAIL="烟测实例未能终止（PID $SMOKE_PID）"; return 1; }
  if [[ -s "$SMOKE_LOG" ]]; then SMOKE_FAIL="启动有输出"; return 1; fi
  return 0
}

# 完整烟测（含 Defender 瞬时锁重试）：0 = 通过；1 = 失败（原因 $SMOKE_FAIL，
# 现场 $SMOKE_LOG / $SMOKE_HOME 保留供排查）。
smoke_run() {
  if smoke_once; then
    rm -rf "$SMOKE_HOME"
    return 0
  fi
  local first="$SMOKE_FAIL"
  smoke_kill || true   # 超时等提前返回路径：先把本轮实例清干净再重试
  # Defender 实时扫描对刚拷出的 exe 会短暂持锁 → 首启 Permission denied（0.5.0 实录，
  # 重跑即过）＝瞬时失败：歇 3 秒重试一轮，两轮都败才是真异常。
  echo "    首轮烟测未过（$first；多为 Defender 瞬时锁），3s 后重试…"
  sleep 3
  if smoke_once; then
    rm -rf "$SMOKE_HOME"
    return 0
  fi
  smoke_kill || true
  return 1
}
# SMOKE_END
if ! smoke_run; then
  echo "✗ 打包后烟测失败（两轮，$SMOKE_FAIL）："
  echo "--- stdout/stderr ---"; cat "$SMOKE_LOG"
  echo "--- 隔离 home pfctx.log ---"; cat "$SMOKE_PFCTX" 2>/dev/null || echo "(无)"
  exit 1
fi
rm -f "$SMOKE_LOG"
echo "    启动正常（就绪信号已到，stdout/stderr 零输出）"

TODAY=$(date +%F)
echo "==> 5/8 更新 CHANGELOG.md / CHANGELOG_EN.md"
# 说明文件双语约定：中文段在上，单独一行 <!-- EN --> 分隔，下接英文段。
# 中文段收编 docs/CHANGELOG.md（权威版），英文段收编 docs/CHANGELOG_EN.md，
# 全文作 GitHub Release 正文（<!-- EN --> 为 HTML 注释，渲染不可见）→ 同一 tag 下中英同页对齐。
# upsert_section <目标文件> <新版本段临时文件>：把新版本段写进 CHANGELOG——
# 同版本段已存在则原地替换（幂等，整脚重跑不会写出两份），否则插到首个 `## [` 段之前；
# 文件顶部的标题与说明段（# 更新日志 / 格式指路）原样保留。
upsert_section() {
  local target="$1" newsec="$2"
  [[ -f "$target" ]] || return 0
  awk -v vf="$newsec" -v ver="$VERSION" '
    BEGIN { while ((getline l < vf) > 0) sec = sec l ORS }
    skip && !/^## \[/ { next }
    skip { skip = 0 }   # 跳到下一段：标题行不消费，落回下方规则照常输出（0.1.2 实发曾吞掉 0.1.1 标题）
    /^## \[/ {
      if ($0 ~ "^## \\[" ver "\\]") { skip = 1; if (!inserted) { printf "%s", sec; inserted = 1 } next }
      if (!inserted) { printf "%s", sec; inserted = 1 }
    }
    { print }
    END { if (!inserted) printf "%s", sec }
  ' "$target" > "$target.new"
  mv "$target.new" "$target"
}

# 去段首空行（说明文件里 <!-- EN --> 前后常带空行，收编后会多出空行）
drop_lead_blank() {
  awk 'BEGIN{seen=0} { if (seen==0 && $0 ~ /^[[:space:]]*$/) next; seen=1; print }'
}

ZH_SEC=$(mktemp)
zh_body=$(sed '/^<!-- EN -->\r\?$/,$d' "$NOTES_FILE" | drop_lead_blank)
# 说明文件可自带 ## [v] 标题首行（规范示例款式，0.1.2 实发曾因此双标题）——
# 带了就剥掉，标题统一由这里 echo（日期归一为当天）
if head -n 1 <<<"$zh_body" | grep -qF "## [$VERSION]"; then
  zh_body=$(tail -n +2 <<<"$zh_body" | drop_lead_blank)
fi
{ echo "## [$VERSION] - $TODAY"; echo; printf '%s\n' "$zh_body"; } > "$ZH_SEC"
upsert_section docs/CHANGELOG.md "$ZH_SEC"
rm -f "$ZH_SEC"
if grep -q '^<!-- EN -->\r\?$' "$NOTES_FILE"; then
  EN_SEC=$(mktemp)
  en_body=$(sed -n '/^<!-- EN -->\r\?$/,$p' "$NOTES_FILE" | tail -n +2 | drop_lead_blank)
  if head -n 1 <<<"$en_body" | grep -qF "## [$VERSION]"; then
    en_body=$(tail -n +2 <<<"$en_body" | drop_lead_blank)
  fi
  { echo "## [$VERSION] - $TODAY"; echo; printf '%s\n' "$en_body"; } > "$EN_SEC"
  upsert_section docs/CHANGELOG_EN.md "$EN_SEC"
  rm -f "$EN_SEC"
  echo "    英文段已收编 CHANGELOG_EN.md"
else
  echo "    说明文件无 <!-- EN --> 英文段，CHANGELOG_EN.md 本次不收编"
fi

echo "==> 6/8 压缩 $ZIP_NAME"
# 压缩器择优（产物同为标准 deflate zip，根带 pi-flash/ 包装目录，npm 薄壳解压端
# System32 bsdtar -xf / Expand-Archive 回落两条路均实测可读、逐字节一致；
# 2026-11 实测 15379 文件/约300MB：bsdtar 24s·90.3MB，7z -mx=9 100s·85.9MB，
# Compress-Archive 分钟级最慢）：
# ⚠ bsdtar 必须带 --options zip:hdrcharset=UTF-8：libarchive 在 Windows 上默认
# 把非 ASCII 条目名按本机 ACP（zh-CN=GBK）写入且不置 EFS 标志，Rust zip crate
# 解压端按 CP437 解 → 落盘乱码名（0.5.0 实录：启动说明.txt → ╞⌠╢»╦╡├≈.txt）；
# EFS 名压缩后另有 zip_name_check.mjs 硬门禁兜底（任何压缩器产物不过即拒发）。
# ① System32 bsdtar（Win10 1803+ 自带，与薄壳解压端同一支，零依赖，最快）
# ② 7-Zip（PF_7Z 可覆盖路径；压得略小但慢 4 倍）
# ③ Compress-Archive 兜底（仅在前两者都缺时）
ZIP_T0=$SECONDS
ZIP_TOOL=""
SYS_TAR=""
if [[ -n "${SYSTEMROOT:-}" ]] && command -v cygpath >/dev/null 2>&1; then
  _p="$(cygpath -u "$SYSTEMROOT")/System32/tar.exe"
  [[ -f "$_p" ]] && SYS_TAR="$_p"
fi
[[ -n "$SYS_TAR" ]] || SYS_TAR="/c/Windows/System32/tar.exe"
if [[ -f "$SYS_TAR" ]] && (cd dist && "$SYS_TAR" -a --options zip:hdrcharset=UTF-8 -cf "$ZIP_NAME" pi-flash); then
  ZIP_TOOL="bsdtar"
else
  # bsdtar 失败可能留下半截产物——绝不留给后续 7z a 追加成混合包
  rm -f "dist/$ZIP_NAME"
  SEVENZIP=""
  if [[ -n "${PF_7Z:-}" ]] && [[ -f "${PF_7Z}" ]]; then
    SEVENZIP="$PF_7Z"
  else
    SEVENZIP=$(command -v 7z 2>/dev/null || true)
    if [[ -z "$SEVENZIP" ]]; then
      for c in "/d/softwares/7-Zip/7z.exe" "/c/Program Files/7-Zip/7z.exe" "/c/Program Files (x86)/7-Zip/7z.exe"; do
        if [[ -f "$c" ]]; then SEVENZIP="$c"; break; fi
      done
    fi
  fi
  if [[ -n "$SEVENZIP" ]] && (cd dist && "$SEVENZIP" a -tzip -y -mx=9 -bso0 -bsp0 "$ZIP_NAME" pi-flash); then
    ZIP_TOOL="7z"
  else
    echo "    （无 bsdtar/7-Zip，回落 Compress-Archive，较慢；建议确认 Win10 1803+ 或装 7-Zip）"
    powershell -NoProfile -Command "Compress-Archive -Path 'dist\pi-flash' -DestinationPath 'dist\\${ZIP_NAME}' -Force"
    ZIP_TOOL="Compress-Archive"
  fi
fi
echo "    压缩完成（$ZIP_TOOL，$((SECONDS - ZIP_T0))s）"

# 条目名编码硬门禁：非 ASCII 名必须 EFS/UTF-8（0.5.0 GBK 名乱码实录，机制见上）
node "$ROOT/scripts/zip_name_check.mjs" "dist/$ZIP_NAME"

# 体积硬守卫（0.5.0 实录：target-check 4.3GB 随包撑到 1.4GB，靠人眼在第 8 步才
# 发现——正常包 ≈90MB，守卫必须机器化）：整包绝对上限 250MB，模块拆包前先拦一道，
# 异物不必再花几十秒去切模块。Σ(整包 + 模块 zip + manifest) 上限、app zip 对上一版的
# 动态比（1.8×）挪进了模块拆包（080-模块化载荷更新 §9.4）；离线 / gh 失效只降级
# 跳过动态对比，不阻塞打包。
CUR_MB=$(( $(stat -c%s "dist/$ZIP_NAME") / 1024 / 1024 ))
[[ "$CUR_MB" -le 250 ]] || {
  echo "✗ 包体积 ${CUR_MB}MB 超绝对上限 250MB（正常 ≈90MB）——打包现场混入异物，清完重跑"; exit 1;
}

# 模块拆包 + manifest.json（080-模块化载荷更新 §9）：整包照常发（迁移期），另把同一棵
# 组装树切成 app / node / pi-core / exts 四个模块 zip——从树里直接切、逐文件 CRC 对账，
# 发出去的字节 = 烟测过的字节。未变模块靠内容寻址缓存免重压、靠 manifest 跨 release
# 引用免重传；node/pi-core 漂移守卫（组件版本没变、字节变了 = 硬失败）也在这里。
# 实现与参数说明见 scripts/module_pack.mjs 文件头。
node "$ROOT/scripts/module_pack.mjs" pack --version "$VERSION" --node-version "$("$NODE_BIN" --version)"

echo "==> 7/8 生成校验和（SHA256SUMS + 资产 sidecar，供 npm 薄壳下载校验）"
# SHA256SUMS = 整包 + manifest.json + 本版上传的模块 zip；未变模块经 manifest 引用上版、
# 不在本 release 资产里，不列。整包 sidecar 照旧。
node "$ROOT/scripts/module_pack.mjs" sums --version "$VERSION"

echo "==> 8/8 完成"
ls -lh "dist/$ZIP_NAME" "dist/${ZIP_NAME}.sha256" dist/SHA256SUMS dist/manifest.json

# ACCEPT_BEGIN —— 验收包就绪段自包含（只依赖 $ROOT / $VERSION / $ZIP_NAME；抽到临时脚本
# source 后可对任意 zip 单测）。RELEASE.md §3.2 人工验收的第一步「解压到下载目录」由脚本
# 代劳：所有者听到提示音即可开测。验收本身仍由所有者执行，通过后 touch dist/MANUAL-OK-<v>
# 的约定不变。
#  - 验收目录：PF_ACCEPT_DIR，默认 /d/下载（zip 根自带 pi-flash/ 包装目录，落地即 <目录>/pi-flash）
#  - 旧目录送回收站（AGENTS.md：删除须进回收站防误删），任何情况下不降级成永久删除
#  - 本段失败不中止发版（产物已齐）：回显手工命令，照旧走人工解压
ACCEPT_DIR="${PF_ACCEPT_DIR:-/d/下载}"
ACCEPT_NOTE=""
accept_prepare() {
  local dir="$ACCEPT_DIR" dest tar dir_win busy="" exe
  [[ -d "$dir" ]] || { echo "    验收目录不存在（$dir；PF_ACCEPT_DIR 可指定），未自动解压"; return 1; }
  dest="$dir/pi-flash"
  tar="/c/Windows/System32/tar.exe"
  [[ -n "${SYSTEMROOT:-}" ]] && tar="$(cygpath -u "$SYSTEMROOT")/System32/tar.exe"
  if [[ -e "$dest" ]]; then
    # 上一版验收实例还开着时 exe 被占用，回收站操作会失败甚至弹系统错误框卡住脚本：先探锁
    for exe in pi-flash.exe node.exe pi.exe pif-secret.exe; do
      [[ -f "$dest/$exe" ]] || continue
      if ! ( : >> "$dest/$exe" ) 2> /dev/null; then busy="$busy $exe"; fi
    done
    if [[ -n "$busy" ]]; then
      echo "    ✗ 上一版验收实例还在运行（$busy 被占用），关掉后手工解压：$dest"
      return 1
    fi
    dir_win=$(cygpath -w "$dest")
    powershell -NoProfile -Command "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory('$dir_win','OnlyErrorDialogs','SendToRecycleBin')" \
      || { echo "    ✗ 旧验收目录未能送回收站（不降级成永久删除）：$dest"; return 1; }
    echo "    旧验收目录已送回收站：$dest"
  fi
  "$tar" -xf "$ROOT/dist/$ZIP_NAME" -C "$dir" || { echo "    ✗ 解压失败：$ZIP_NAME -> $dir"; return 1; }
  [[ -f "$dest/pi-flash.exe" ]] || { echo "    ✗ 解压后未见 $dest/pi-flash.exe"; return 1; }
  # 提示音：不必盯着终端，听到即可开测（响不出声也无所谓）
  powershell -NoProfile -Command "[console]::beep(880,220); [console]::beep(1175,330)" > /dev/null 2>&1 || true
  ACCEPT_NOTE="验收包已解压到 $dest"
  echo "    ✓ $ACCEPT_NOTE"
}
# ACCEPT_END

echo "==> 验收包就绪（RELEASE.md §3.2 的第一步「解压到下载目录」）"
if ! accept_prepare; then
  ACCEPT_NOTE="自动解压未完成，先手工解压再验收——/c/Windows/System32/tar.exe -xf dist/${ZIP_NAME} -C \"${ACCEPT_DIR}\""
fi
cat <<EOF

后续：
  1) 人工验收（RELEASE.md §3.2，所有者执行）：${ACCEPT_NOTE:-验收包就绪}
     运行其中 pi-flash.exe 验证本版改动，通过后  touch dist/MANUAL-OK-${VERSION}
     （模块 zip 与整包切自同一棵组装树、已逐文件 CRC 对账，验收对象仍是整包，不另设一道）
  2) 一条命令收尾（缺上述标记拒发；等价手动序列见 RELEASE.md §3.3）：
     scripts/ship.sh ${VERSION} "${NOTES_FILE}"
npm 薄壳无需手动发——publish-npm.yml 随 tag 推送自动 OIDC 发布（RELEASE.md §4）。
EOF
