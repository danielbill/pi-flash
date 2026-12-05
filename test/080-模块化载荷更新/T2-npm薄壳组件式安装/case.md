# 080-模块化载荷更新 T2：npm 薄壳组件式安装（manifest 多模块下载 + 本地复用 + 整包回落）

bd：pi-flash-i2r2。规范：`docs/模块设计/080-软件分发/080-模块化载荷更新.md` §4/§5/§7/§8
（T2 实施语义已回写 §7）。实现主体在 `npm/bin/lib.js`，e2e 在 `npm/test/e2e.js`。

## 做了什么

| 位置 | 改动 |
|---|---|
| `lib.js` `parseManifest` | 解析 + 逐项验形（format / 恰好四模块 / tag `v\d+\.\d+\.\d+` / asset 白名单 / sha256 64 位十六进制）；version 参数核与 URL 一致；任何不合规抛错 |
| `lib.js` `fetchManifest` | 候选源同 `downloadAssetFile`；**任一源答 404 = 该版没有 manifest**，直接回落整包（镜像只是反代）；非 404 才换源；取到但不识别同样回落 |
| `lib.js` `resolveReuseSource` | 复用源 = 带可解析模块戳的版本最高完整载荷目录（稳定 `payload/` 与 `payload-<版本>/` 同池，判据与 `resolvePayload` 逐条相同） |
| `lib.js` `verifyModuleFiles` | 复用前校验：清单逐条（存在 + 字节数）+ 路径消毒（`isPayloadRel`）；过 → 规范化清单（排序去重），不过 → `{ why }` |
| `lib.js` `stageModule` / `installModules` | 逐模块复用或下载（URL 按条目 tag、sha256 以 manifest 钉死）→ 解压 `tmp/x/<mod>/` → 搬入组装树 `tmp/asm/`（路径重叠 = 抛错）→ 结构门禁（exe 在位）→ `replacePayload` → 模块戳先写、版本戳最后写 |
| `lib.js` `httpGet` | keep-alive 竞态兜底：响应头到达前断在复用连接（ECONNRESET + `reusedSocket`）→ 新连接重试一次（组件式通道模块间夹 spawnSync 长解压，见下） |
| `lib.js` `extractZip` | PowerShell 兜底显式 `exit 1`（`-Command` 下失败只写 stderr、进程仍退 0，空解压会被当成成功） |
| `e2e.js` | 组件式夹具（`buildModuleRelease` 逐版推进 + 请求日志站）与场景 ⑬-㉒、⑳ 纯函数门禁 |

## §8 回落规则（T2/T3 对齐）

组装阶段**任何一步**失败都不让安装失败：模块 zip 下载失败（404 / 被引用的旧 release
资产被清 / 网络）、sha256 不符、解压失败、空包、复用失配后重下也失败……一律清残骸、
回落整包（迁移期整包每版照发）。只有 manifest 拿得到且四模块全部就位才算模块化成功；
落位与写戳在回落域之外。

## 自动化

```bash
node --check npm/bin/lib.js && node --check npm/test/e2e.js
node npm/test/e2e.js        # 22 场景，95 项断言，本地假源，不联网（夹具站 127.0.0.1）
```

关键场景：⑬ 首装（请求序列 = manifest + 四模块、树与戳逐字节对账）⑭ 只换 app（未变
模块与整包零请求）⑮ 复用源失配降级 ⑯ 复用清单混入别模块路径 = 视同失配（防旧盖新）
⑰ 复用源取版本最高者（081 目录可复用、源目录原样）⑱ format 不识别回落 ⑲ 模块资产
404 回落 ㉑ 回落组（sha256 不符 / 非 404 下载失败 / 解压失败 / 空包 / 复用失配且重下
404）⑳ 纯函数门禁（19 例坏 manifest + 11 例坏清单一律拒绝）㉒ keep-alive 竞态回归
（服务端空闲超时 2s + 子进程同步阻塞 3s，未加重连必现）。

原 ①-⑫ 场景（整包通道）不受影响，全部保留。

改动 `npm/bin/lib.js` / `npm/test/e2e.js` 后：上两条命令跑绿即验收。

## 实测记录（2026-12-05）

- e2e 全绿：95 ✓ / 0 ✗（约 4 分钟，含 npm pack/install 子进程）。
- keep-alive 竞态是真实规模演练抓到的：pi-core 1.9 万文件 spawnSync 解压阻塞事件循环
  数十秒，错过服务端空闲关闭 → 下一请求 ECONNRESET（超时 5s + 阻塞 8s 必现 4/4）。
  exe 侧（T3）无此竞态：模块先全部下完再统一解压、每次下载新连接——两侧次序不同，
  改动任一侧需复核另一侧（已回写规范 §7）。

## 人工验收

1. 真机 `npm i -g pi-flash`（下一版发版后）：日志出现「组件式载荷 vX.Y.Z：4 模块」与
   逐模块「下载模块 …」/「复用本地 …」；`payload/.payload-modules.json` 与
   `.payload-version` 同在。
2. 再装下一版（只动 Rust）：只下 app 模块，node / pi-core / exts 复用本地。
