# 080-模块化载荷更新 T4：e2e 夹具（npm manifest 场景组 + upd-e2e 组件式四场景）

bd：pi-flash-vqph。规范：`docs/模块设计/080-软件分发/080-模块化载荷更新.md` §10
（回落规则 §8；exe 侧实现语义见附录 C、npm 侧见 §7）。

## 做了什么

npm 侧的场景组大头在 T2 一并落地（e2e.js ⑬-㉒），T4 补齐两处：

| 文件 | 改动 |
|---|---|
| `npm/test/e2e.js` | 场景 ㉓：manifest 404（迁移期老版本 / 资产没挂全）→ 回落整包——请求序列 = manifest（404）+ 整包 + sidecar、零模块 zip、日志点明「无 manifest.json，回落整包」、整包通道不写模块戳 |
| `test/080-模块化载荷更新/T4-e2e夹具/mk_modules.mjs`（新） | exe 侧夹具：把真实载荷树按发版侧规则拆四模块 zip + manifest.json——`import` scripts/module_pack.mjs 的 `scanTree / hashTreeParallel / partition / treeKey`（拆分、哈希、内容键只有一份实现），压缩走 System32 bsdtar（同 module_pack 首选档，条目 = 载荷根、无包装目录）；`--owner 模块=版本` 沿用既有 zip（未变模块整条沿用），`--manifest-only` 只出 manifest；自动剔除两枚戳与 update.tmp-*（戳不是载荷内容） |
| `scripts/upd-e2e.sh` | 阶段④-⑦ 组件式四场景 + `restart_into <版本> [quiet]` 重启原语 + 请求清单断言（python http.server 每请求一行落 http.log）；APP/PUI 可用环境变量覆盖（release 口径验证用） |

夹具与 T2 的 npm 侧共用一套形状约定（发版侧 §9.1）：模块 zip 条目 = 载荷根相对
路径、四模块路径空间互不相交、manifest = `{format:1, version, modules:[…]}`、
下载 URL `{base}/v{tag去v}/{asset}`。**与任务原文的差异**：夹具不「从真实 dist zip
拆出」而是从真实 dist 组装树（`dist/pi-flash/`）直接切——同一棵树、同一条
module_pack 代码路径，省掉解包再打包的中间态；真树拆包已由 T1 在 0.9.0 上对账
（19411 文件缺失 0 / 多余 0 / 字节不符 0）。夹具产物只落 `tmp/upd-e2e/`。

## exe 侧四场景（阶段④-⑦，每场景一轮真实更新）

| 场景 | 夹具动作 | 断言 |
|---|---|---|
| ④ 无模块戳首装 | latest 指向 V2，当前载荷 = 整包装的 0.9.1（无戳） | 请求 = manifest + 四模块 zip、整包零请求；双戳就位；无残骸 |
| ⑤ 只变 app | V3 = payload-V2 硬链接副本 + 换 CHANGELOG.md；node/pi-core/exts 沿用 vV2 zip | 请求 = manifest + app zip；node.exe 与 V2 同文件（`fsutil hardlink list` 认账）；模块戳翻新 |
| ⑥ 清单失配降级 | 删 payload-V3 的 vendor/pi/VERSION；V4 manifest 全沿用 | 请求 = manifest + pi-core zip（按旧 tag vV2 回炉）；app/node/exts 零下载；失配文件补齐 |
| ⑦ 模块资产 404 | 删当前载荷的模块戳（退回整包用户无戳态 = 全模块当变更），manifest 四条目 tag 整体指向已清的旧 release v9.8.8；整包（真 zip 改名）照发 | 请求 = manifest + app（404）+ 整包 + sidecar；整包装上、不写模块戳。若各条目与本地戳 sha 全同则计划全「复用」、永不下载——404 只有在真会发起下载时才撞得上，这是首轮实测抓出的夹具设计缺口 |

每场景收尾把 latest 翻回真版本再 quiet 重启，boot 检查看到「已是最新」不瞎下。

## 自动化

```bash
node npm/test/e2e.js                          # 23 场景 / 100 断言
bash -n scripts/upd-e2e.sh
PUI=target/release/pif-ui.exe APP=target/release/pi-flash.exe scripts/upd-e2e.sh
#   阶段①-③ 整包回归 + ④-⑦ 组件式；需 dist/pi-flash-*.zip 与 dist/pi-flash/ 组装树
#   debug 口径：cargo build && scripts/upd-e2e.sh（exe 未锁时）
```

改动 `npm/test/e2e.js` / `scripts/upd-e2e.sh` / `mk_modules.mjs` 后：上列跑绿。

## 实测记录（2026-12-05）

| 项 | 结果 |
|---|---|
| npm e2e | 23 场景全绿（100 ✓），新增 ㉓ 一次过 |
| 真树拆包冒烟 | dist 0.9.0（19411 文件）27s：app 26.5 / node 33.3 / pi-core 46.3 / exts 0.2 MB——与 T1 首压逐字节同口径 |
| exe e2e 迭代 | 第 1 轮折在 restart_into 的 set -u `$2` unbound；第 2 轮暴露夹具缺陷——整包解出的 exe 是 0.9.0 旧发布产物（无 manifest 分支），④ 起跑的竟是旧更新器 → 落位后换当前构建（夹具「只改名与版本号」惯例）；第 3 轮 ①-⑥ 全绿（55 ✓），⑦ 三个断言暴露「sha 全同 → 计划全复用 → 404 撞不上」→ 场景改为无戳 + tag 指向已清 release；**第 4 轮全绿：58 ✓ / 0 ✗（exit 0，约 40 分钟，release 口径 `PUI=target/release/pif-ui.exe APP=target/release/pi-flash.exe`）** |

## 人工验收

1. 下个发版日跑一遍完整 `scripts/upd-e2e.sh`（debug 口径）确认 ④-⑦ 与 ①-③ 同绿。
2. 真机升级一版后看 `~/.pi-flash`（或安装根）：新载荷目录带 `.payload-modules.json`，
   `fsutil hardlink list <旧 payload>\node.exe` 列出新目录路径 = 复用生效。
