# 080-模块化载荷更新 T1：发版侧拆包（模块 zip + 内容寻址缓存 + manifest + ship 资产清单）

bd：pi-flash-ij81。规范：`docs/模块设计/080-软件分发/080-模块化载荷更新.md` §9
（实施中回写的缺口见该文 §4 / §9 与附录 B）。

## 做了什么

| 文件 | 改动 |
|---|---|
| `scripts/module_pack.mjs`（新，Node 零依赖） | `pack` 拆包 / 缓存 / manifest / 守卫；`sums` SHA256SUMS + 整包 sidecar；`retag` 把模块改为 tag=本版；`preflight` ship 前置校验 |
| `scripts/zip_name_check.mjs` | 增 `--module=<name>`：条目 = 载荷根、无包装目录、不越界、启动说明只在 app |
| `scripts/release.sh` | 第 6 步整包之后调 `pack`、第 7 步调 `sums`；重打包清 `dist/manifest.json`；剥离 `vendor/pi/tmp-repro*.mjs` |
| `scripts/ship.sh` | preflight 拦在推 tag 之前；上传清单加 manifest.json + 本版模块 zip；`PF_MODULE_FORCE_UPLOAD` 处置 |

资产形状（T2 / T3 的消费契约）：模块 zip 条目 = 载荷根相对路径（含目录条目，非 ASCII 名
EFS/UTF-8）；`manifest.json` = `{ format: 1, version, modules: [{ name, version, tag, asset,
sha256, bytes, tree }] }`，顺序 app / node / pi-core / exts，下载 URL `{base}/v{tag去v}/{asset}`。

## 自动化

```bash
node "test/080-模块化载荷更新/T1-发版侧拆包/t1_module_pack.mjs"          # 50 项，--keep 留夹具现场
```

七组：① 首个模块化版本（四模块全量压缩、资产名、manifest、EFS 名、混合目录、空目录、
门禁负例、SHA256SUMS、preflight）② 下一版（未变模块沿用上版条目、只重压 app、未变模块
不进本版 SHA256SUMS、preflight 四种拒、retag）③ pi 升版 ④ 漂移守卫 ⑤ 缓存自愈
⑥ 对账器与拆分规则（内部函数直测）⑦ Σ 上限 / app zip 动态比（含迁移期整包口径）。
夹具落系统临时目录，不联网。

ship.sh 前置段另做隔离演练（按 `docs/agents/engineering.md`「改 release.sh 的门禁不必整脚
重跑」：抽脚本头进合成仓库，2026-12-05 跑过 11 项全过，演练脚本一次性不入库）：资产齐 → 过；
缺人工验收标记 → 拒；模块 zip 被改 → 拒；manifest 是上一版残迹 → 拒；引用的旧资产在位且
字节数吻合 → 过（真 gh api）；字节数不符 → 拒并给 `PF_MODULE_FORCE_UPLOAD`；带处置重跑 → 过。

改动 `scripts/module_pack.mjs` / `zip_name_check.mjs` / `release.sh` 第 6-7 步 / `ship.sh`
前置段后：上表自动化跑绿 + `bash -n scripts/release.sh scripts/ship.sh`。

## 本地演练实录（2026-12-05，0.9.0 发版组装树 19411 文件）

| 轮次 | 结果 |
|---|---|
| 首压 | app 26.5MB / node 33.3MB / pi-core 46.3MB / exts 0.2MB；Σ = 212.9MB / 250MB；上一版 v0.8.2 无 manifest → 迁移期首版口径，动态比自动落整包口径（106.7 vs 106.6MB） |
| 同树重跑 | 四模块全缓存命中，压缩对账 1.2s（首压 26.7s），产物哈希一致 |
| 模拟 0.9.1 只动 app | app → v0.9.1；node / pi-core / exts → v0.9.0（引用上版资产，不重传），13.6s |
| 解压并集对账 | 四模块 zip 解压并集 vs 组装树：19411 文件，缺失 0 / 多余 0 / 内容不符 0 |

## 人工验收 / 发版日确认

1. 下个版本走完整 `scripts/release.sh`：第 6 步出现四行「模块… → <资产>」与 Σ 行，第 7 步
   SHA256SUMS 为整包 + manifest.json + 本版模块 zip；`dist/module-cache/` 生成。
2. `scripts/ship.sh`：preflight 日志（本地资产 / 被引用资产）之后才推 tag；
   `gh release view <v>` 资产表 = 整包三件 + manifest.json + 四模块 zip（首个模块化版本全上传）。
3. 再下一版：node / pi-core / exts 走缓存，manifest 里 tag 指回上一版，Release 只多出
   整包 + app zip（exts 未变时连它也不传）。
4. 旧版薄壳 / 旧版 exe 更新器不认识 manifest → 仍下整包，无感（迁移期整包照常发）。
