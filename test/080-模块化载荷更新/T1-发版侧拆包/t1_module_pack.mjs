#!/usr/bin/env node
// 080-模块化载荷更新 T1（发版侧拆包）自动化——用例说明见同目录 case.md。
//
//   node "test/080-模块化载荷更新/T1-发版侧拆包/t1_module_pack.mjs" [--keep]
//
// 零依赖：合成一棵小型组装树（非 ASCII 名 / 嵌套目录 / 空目录 / 混合目录 vendor/），
// 驱动 scripts/module_pack.mjs 的四个子命令，并直接单测其内部函数。夹具全部落系统
// 临时目录，跑完即删（--keep 留现场）。不联网：preflight 的 gh 分支由人工演练覆盖
// （case.md「人工验收」）。改动 scripts/module_pack.mjs / zip_name_check.mjs 后必须跑绿。
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  hashTree,
  moduleOf,
  parseManifest,
  partition,
  readZip,
  scanTree,
  verifyModuleZip,
} from "../../../scripts/module_pack.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const PACK = path.join(ROOT, "scripts", "module_pack.mjs");
const GATE = path.join(ROOT, "scripts", "zip_name_check.mjs");
const KEEP = process.argv.includes("--keep");
const WORK = fs.mkdtempSync(path.join(os.tmpdir(), "pf-modpack-"));

// 夹具版本刻意用 9.9.x 假版本，与真实发版脱钩（同 npm/test/e2e.js）
const V1 = "9.9.1";
const V2 = "9.9.2";
const NODE_VER = process.version.slice(1);
const asset = (name, version) => `${name}-${version}-win32-x64.zip`;

let failures = 0;
let passed = 0;
function check(name, cond, detail = "") {
  if (cond) {
    passed += 1;
    console.log(`  ✓ ${name}`);
  } else {
    failures += 1;
    console.log(`  ✗ ${name}${detail ? `  —— ${detail}` : ""}`);
  }
}
const section = (title) => console.log(`\n== ${title}`);
const run = (script, args, env = {}) => {
  const r = spawnSync(process.execPath, [script, ...args], {
    encoding: "utf8",
    env: { ...process.env, ...env },
  });
  return { status: r.status, out: r.stdout, err: r.stderr.trim() };
};
const rnd = (n) => crypto.randomBytes(n);
const sha = (p) => crypto.createHash("sha256").update(fs.readFileSync(p)).digest("hex");
const write = (dir, rel, data) => {
  fs.mkdirSync(path.dirname(path.join(dir, rel)), { recursive: true });
  fs.writeFileSync(path.join(dir, rel), data);
};
const byName = (manifest) => Object.fromEntries(manifest.modules.map((m) => [m.name, m]));
const throws = (re, fn) => {
  try {
    fn();
    return false;
  } catch (err) {
    return re.test(err.message);
  }
};
const count = (text, needle) => text.split(needle).length - 1;

// 组装树：根散件 + node.exe + vendor/pi/** + extensions/**。
// vendor/extra/x.txt 是混合目录用例——vendor/ 下既有 pi-core 的 pi/，又有归 app 的散件。
function makeTree(dir) {
  write(dir, "pi-flash.exe", rnd(300 * 1024));
  write(dir, "pif-secret.exe", rnd(20 * 1024));
  write(dir, "pi.exe", rnd(8 * 1024));
  write(dir, "启动说明.txt", `pi-flash v${V1} — 启动说明\n`);
  write(dir, "CHANGELOG.md", `## [${V1}]\n`);
  write(dir, "CHANGELOG_EN.md", `## [${V1}]\n`);
  write(dir, "node.exe", rnd(400 * 1024));
  write(dir, "vendor/pi/VERSION", "1.8.0\n");
  write(dir, "vendor/pi/package.json", '{"name":"pi-flash-vendor-pi"}\n');
  write(dir, "vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js", rnd(50 * 1024));
  write(dir, "vendor/pi/node_modules/x/index.js", "module.exports = 1;\n");
  write(dir, "vendor/extra/x.txt", "extra\n");
  fs.mkdirSync(path.join(dir, "vendor/pi/empty-dir"), { recursive: true });
  write(dir, "extensions/pf-subagents/index.mjs", "export {};\n");
  write(dir, "extensions/pf-taskrunner/a/b.wasm", rnd(3 * 1024));
  return dir;
}
const clone = (from, dir) => {
  fs.cpSync(from, dir, { recursive: true });
  return dir;
};

const CACHE = path.join(WORK, "cache");
const T1 = makeTree(path.join(WORK, "tree-1"));
const OUT1 = path.join(WORK, "out-1");
const pack = (args, env) => run(PACK, ["pack", ...args], env);
const base = (tree, out, version, extra = []) => [
  "--tree",
  tree,
  "--out",
  out,
  "--cache",
  CACHE,
  "--version",
  version,
  ...extra,
];

// --- ① 首个模块化版本 -----------------------------------------------------------
section(`① 首个模块化版本（v${V1}）：四模块全量压缩，manifest 全条目 tag=本版`);
const r1 = pack(base(T1, OUT1, V1, ["--prev-manifest", "-"]));
check("pack 退出 0", r1.status === 0, r1.err);
check(
  "四模块全部现场压缩、零缓存命中",
  count(r1.out, "压缩，") === 4 && count(r1.out, "缓存命中，") === 0,
  r1.out,
);
const manifestOf = (out) => JSON.parse(fs.readFileSync(path.join(out, "manifest.json"), "utf8"));
const m1 = manifestOf(OUT1);
const a1 = byName(m1);
check("manifest format=1 / version", m1.format === 1 && m1.version === V1);
check(
  "模块顺序与资产名（app/exts 用 PF 版本，node/pi-core 用组件版本）",
  JSON.stringify(m1.modules.map((m) => m.asset)) ===
    JSON.stringify([asset("app", V1), asset("node", NODE_VER), asset("pi-core", "1.8.0"), asset("exts", V1)]),
);
check(
  "全条目 tag=本版；sha256 / bytes 与落盘文件一致；tree 为内容寻址键",
  m1.modules.every(
    (m) =>
      m.tag === `v${V1}` &&
      /^[a-f0-9]{64}$/.test(m.tree) &&
      m.sha256 === sha(path.join(OUT1, m.asset)) &&
      m.bytes === fs.statSync(path.join(OUT1, m.asset)).size,
  ),
);
check(
  "并集校验：四模块条目数之和 = 组装树文件数",
  m1.modules.reduce((n, m) => n + readZip(path.join(OUT1, m.asset)).entries.filter((e) => !e.dir).length, 0) ===
    [...walkFiles(T1)].length,
);
function* walkFiles(dir, rel = "") {
  for (const d of fs.readdirSync(path.join(dir, rel), { withFileTypes: true })) {
    const r = rel ? `${rel}/${d.name}` : d.name;
    if (d.isDirectory()) yield* walkFiles(dir, r);
    else yield r;
  }
}

const entries = (out, name) => readZip(path.join(out, name)).entries.map((e) => e.name);
const zApp = entries(OUT1, asset("app", V1));
check(
  "app 模块：条目=载荷根（无 pi-flash/ 包装目录），启动说明为 EFS/UTF-8 名",
  zApp.includes("启动说明.txt") &&
    readZip(path.join(OUT1, asset("app", V1))).entries.find((e) => e.name === "启动说明.txt").efs &&
    zApp.every((n) => !n.startsWith("pi-flash/")),
  JSON.stringify(zApp),
);
check("app 模块：混合目录 vendor/ 下的散件归 app", zApp.includes("vendor/extra/x.txt"));
check("node 模块：只有 node.exe", JSON.stringify(entries(OUT1, asset("node", NODE_VER))) === '["node.exe"]');
const zPi = entries(OUT1, asset("pi-core", "1.8.0"));
check(
  "pi-core 模块：条目全在 vendor/pi/ 下（vendor/ 祖先目录条目放行），含空目录条目",
  zPi.every((n) => n === "vendor/" || n.startsWith("vendor/pi/")) && zPi.includes("vendor/pi/empty-dir/"),
  JSON.stringify(zPi),
);
check(
  "exts 模块：条目全在 extensions/ 下",
  entries(OUT1, asset("exts", V1)).every((n) => n.startsWith("extensions/")),
);
check(
  "门禁 --module：拿 app 的口径查 pi-core 包 → 拒",
  run(GATE, [path.join(OUT1, asset("pi-core", "1.8.0")), "--module=app"]).status === 1,
);
check(
  "门禁整包口径查模块包 → 拒（模块包没有 pi-flash/ 包装目录）",
  run(GATE, [path.join(OUT1, asset("pi-core", "1.8.0"))]).status === 1,
);

const full1 = path.join(OUT1, `pi-flash-${V1}-win32-x64.zip`);
fs.writeFileSync(full1, rnd(60 * 1024)); // sums / preflight 只认「文件在 + 哈希对」，不解析整包
const sums = (out, version) => run(PACK, ["sums", "--out", out, "--version", version]);
const sumsLines = (out) =>
  fs
    .readFileSync(path.join(out, "SHA256SUMS"), "utf8")
    .trim()
    .split("\n")
    .map((l) => [l.slice(0, 64), l.slice(66)]);
const s1 = sums(OUT1, V1);
check(
  "sums：清单 = 整包 + manifest.json + 四模块 zip",
  s1.status === 0 &&
    JSON.stringify(sumsLines(OUT1).map((l) => l[1])) ===
      JSON.stringify([`pi-flash-${V1}-win32-x64.zip`, "manifest.json", ...m1.modules.map((m) => m.asset)]),
  s1.err,
);
check(
  "sums：逐行哈希与文件吻合；整包 sidecar 同批生成",
  sumsLines(OUT1).every(([h, n]) => sha(path.join(OUT1, n)) === h) &&
    fs.readFileSync(`${full1}.sha256`, "utf8").startsWith(sha(full1)),
);
check(
  "preflight：全模块 tag=本版 → 不触 gh，通过并列出四个待上传模块",
  (() => {
    const r = run(PACK, ["preflight", "--out", OUT1, "--version", V1]);
    return r.status === 0 && r.out.trim().split("\n").sort().join() === m1.modules.map((m) => m.asset).sort().join();
  })(),
);

// --- ② 下一版：app 变、其余未变 --------------------------------------------------
section(`② 下一版（v${V2}）：app 变、node/pi-core/exts 未变 → 引用上版资产、不重压`);
const PREV1 = path.join(WORK, `prev-${V1}.json`);
fs.copyFileSync(path.join(OUT1, "manifest.json"), PREV1); // 上一版 manifest 原样
const T2 = clone(T1, path.join(WORK, "tree-2"));
write(T2, "pi-flash.exe", rnd(300 * 1024));
write(T2, "CHANGELOG.md", `## [${V2}]\n`);
write(T2, "启动说明.txt", `pi-flash v${V2} — 启动说明\n`);
const OUT2 = path.join(WORK, "out-2");
const r2 = pack(base(T2, OUT2, V2, ["--prev-manifest", PREV1]));
check("pack 退出 0", r2.status === 0, r2.err);
check(
  "只重压 app，其余三个走缓存",
  count(r2.out, "压缩，") === 1 && count(r2.out, "缓存命中，") === 3,
  r2.out,
);
const m2 = manifestOf(OUT2);
const a2 = byName(m2);
check(
  "未变模块的条目原样沿用上版（tag 指回 v" + V1 + "，sha256/bytes 不变）",
  ["node", "pi-core", "exts"].every((n) => JSON.stringify(a2[n]) === JSON.stringify(a1[n])),
);
check(
  "app → tag=本版、资产名跟新版本",
  a2.app.tag === `v${V2}` && a2.app.asset === asset("app", V2) && a2.app.tree !== a1.app.tree,
);
// 未变模块的本地副本照样落在 dist（演练夹具 / 旧资产 404 时 retag 重传要用）。app/exts
// 的本地文件名跟本版 PF 版本走，manifest 条目沿用上版名字——两者不必同名。
check(
  "未变模块的本地 zip 仍落在 dist",
  ["node", "pi-core", "exts"].every((n) =>
    fs.existsSync(path.join(OUT2, asset(n, n === "exts" ? V2 : a2[n].version))),
  ),
);
fs.writeFileSync(path.join(OUT2, `pi-flash-${V2}-win32-x64.zip`), rnd(60 * 1024));
const s2 = sums(OUT2, V2);
check(
  "sums：未变模块不进本版 SHA256SUMS",
  s2.status === 0 &&
    JSON.stringify(sumsLines(OUT2).map((l) => l[1])) ===
      JSON.stringify([`pi-flash-${V2}-win32-x64.zip`, "manifest.json", asset("app", V2)]),
  s2.err,
);
const preflight = (out, version) => run(PACK, ["preflight", "--out", out, "--version", version]);
check(
  "preflight：manifest 版本 ≠ 发版版本 → 拒（上一轮残迹）",
  preflight(OUT2, "9.9.3").status === 1 && /上一轮残迹/.test(preflight(OUT2, "9.9.3").err),
);
const rt = run(PACK, ["retag", "--out", OUT2, "--version", V2, "--upload", "node,pi-core,exts"]);
const m2b = manifestOf(OUT2);
check(
  "retag：把被引用的模块改为 tag=本版，哈希取本地 zip",
  rt.status === 0 &&
    ["node", "pi-core", "exts"].every((n) => {
      const m = byName(m2b)[n];
      return m.tag === `v${V2}` && m.sha256 === sha(path.join(OUT2, m.asset)) && m.bytes === fs.statSync(path.join(OUT2, m.asset)).size;
    }),
  rt.err,
);
sums(OUT2, V2);
const pf2 = preflight(OUT2, V2);
check(
  "retag + sums 后 preflight 通过，stdout 列出四个待上传模块 zip（日志走 stderr）",
  pf2.status === 0 &&
    pf2.out.trim().split("\n").sort().join() === m2b.modules.map((m) => m.asset).sort().join() &&
    pf2.err.includes("本地资产对上"),
  `${pf2.out} | ${pf2.err}`,
);
const appZip2 = path.join(OUT2, asset("app", V2));
const goodApp = fs.readFileSync(appZip2);
fs.appendFileSync(appZip2, "x");
const pfBad = preflight(OUT2, V2);
check("preflight：模块 zip 与 manifest 不符 → 拒", pfBad.status === 1 && /与 manifest 不符/.test(pfBad.err), pfBad.err);
fs.writeFileSync(appZip2, goodApp);
fs.appendFileSync(path.join(OUT2, "SHA256SUMS"), `${"0".repeat(64)}  ghost.zip\n`);
const pfSums = preflight(OUT2, V2);
check("preflight：SHA256SUMS 多出条目 → 拒", pfSums.status === 1 && /SHA256SUMS 条目与 manifest 不符/.test(pfSums.err), pfSums.err);
sums(OUT2, V2);
fs.appendFileSync(path.join(OUT2, `pi-flash-${V2}-win32-x64.zip`), "x");
const pfFull = preflight(OUT2, V2);
check("preflight：整包被改 → 拒（防传坏）", pfFull.status === 1 && /与 SHA256SUMS 不符/.test(pfFull.err), pfFull.err);

// --- ③ pi 升版 ------------------------------------------------------------------
section("③ pi 升版：pi-core 组件版本变了 = 正当变更，tag=本版，不触发漂移守卫");
const T3 = clone(T1, path.join(WORK, "tree-3"));
write(T3, "vendor/pi/VERSION", "1.9.0\n");
write(T3, "vendor/pi/package.json", '{"dependencies":{"@earendil-works/pi-coding-agent":"1.9.0"}}\n');
const OUT3 = path.join(WORK, "out-3");
const r3 = pack(base(T3, OUT3, "9.9.3", ["--prev-manifest", PREV1]));
const a3 = byName(manifestOf(OUT3));
check(
  "pi-core → tag=本版、资产名用新组件版本",
  r3.status === 0 && a3["pi-core"].tag === "v9.9.3" && a3["pi-core"].asset === asset("pi-core", "1.9.0"),
  r3.err,
);
check("node / exts 仍引用上版", a3.node.tag === `v${V1}` && a3.exts.tag === `v${V1}`);

// --- ④ 漂移守卫 -----------------------------------------------------------------
section("④ 漂移守卫：node 组件版本没变、字节变了 → 硬失败，显式放行才过");
const T4 = clone(T1, path.join(WORK, "tree-4"));
write(T4, "node.exe", rnd(400 * 1024));
const OUT4 = path.join(WORK, "out-4");
const drift = () => base(T4, OUT4, "9.9.4", ["--prev-manifest", PREV1]);
const r4 = pack(drift());
check(
  "默认硬失败，报出守卫与放行口令",
  r4.status === 1 && /漂移守卫/.test(r4.err) && /PF_MODULE_DRIFT_OK=node/.test(r4.err),
  r4.err,
);
check(
  "压缩前即拦：dist 里没落任何模块 zip",
  !fs.existsSync(OUT4) || fs.readdirSync(OUT4).every((f) => !f.endsWith(".zip")),
);
const r4b = pack(drift(), { PF_MODULE_DRIFT_OK: "node" });
check(
  "PF_MODULE_DRIFT_OK 放行后通过，node 改 tag=本版",
  r4b.status === 0 && byName(manifestOf(OUT4)).node.tag === "v9.9.4" && /已由 PF_MODULE_DRIFT_OK 放行/.test(r4b.out),
  r4b.err,
);
check(
  "放行后 node 以本版资产上传：哈希取本地新 zip",
  byName(manifestOf(OUT4)).node.sha256 === sha(path.join(OUT4, asset("node", NODE_VER))),
);

// --- ⑤ 缓存自愈 -----------------------------------------------------------------
section("⑤ 缓存自愈：坏缓存条目作废重压，产物仍逐文件对账");
const cachedNode = path.join(CACHE, `${a1.node.tree}.zip`);
fs.copyFileSync(path.join(CACHE, `${a1.exts.tree}.zip`), cachedNode); // 冒名顶替：名字是 node 的 key，内容是别的模块
const OUT5 = path.join(WORK, "out-5");
const r5 = pack(base(T1, OUT5, "9.9.5", ["--prev-manifest", "-"]));
check(
  "识别坏条目、告警，node 重压",
  r5.status === 0 &&
    /缓存条目对账不上/.test(r5.out) &&
    r5.out.split("\n").some((l) => /^\s+node\s/.test(l) && l.includes("压缩，")),
  r5.out,
);
// 注意不能断言「重压产物与首次逐字节相同」：bsdtar 的 zip 本地头 UT 扩展域带 atime，
// 文件被读过一次（哈希就是读）再压就差一个字节——这正是未变判定必须走树哈希、
// 不能比 zip 哈希的原因（manifest 的 tree 字段由此而来）。
check(
  "重压后的 node 条目仍逐文件对账通过，manifest 哈希 = 本地文件哈希",
  byName(manifestOf(OUT5)).node.sha256 === sha(path.join(OUT5, asset("node", NODE_VER))) &&
    byName(manifestOf(OUT5)).node.tree === a1.node.tree,
);

// --- ⑥ 对账器与拆分规则的鉴别力（内部函数直测） -------------------------------------
section("⑥ 对账器与拆分规则（内部函数直测）");
const fresh = () => {
  const tree = scanTree(T1); // hashTree 就地填 sha256/CRC，不返回值
  hashTree(tree);
  return partition(tree);
};
const mods = fresh();
const nodeZip = path.join(OUT1, asset("node", NODE_VER));
const withMod = (name, mutate, re) => {
  const mod = fresh().get(name);
  mutate(mod);
  return throws(re, () => verifyModuleZip(path.join(OUT1, a1[name].asset), mod));
};
check("CRC 不符 → 拒", withMod("node", (m) => (m.files.get("node.exe").crc32 ^= 1), /条目与组装树不一致/));
check("树里多出一个文件 → 拒（zip 缺条目）", withMod("node", (m) => m.files.set("ghost.txt", { size: 1, crc32: 0, sha256: "0".repeat(64) }), /缺条目/));
check("树里少一个文件 → 拒（zip 多出条目）", withMod("node", (m) => m.files.delete("node.exe"), /多出条目/));
check("目录条目不在放行名单 → 拒", withMod("pi-core", (m) => m.dirs.clear(), /多出目录条目/));
check(
  "未改动的树对账通过，返回的哈希即文件哈希",
  verifyModuleZip(nodeZip, fresh().get("node")).sha256 === sha(nodeZip),
);
const roots = Object.fromEntries([...mods.values()].map((m) => [m.name, m.roots]));
check(
  "压缩根：混合目录下 pi-core 只切 vendor/pi；exts 整目录；node 单文件；app = 根散件 + vendor/extra",
  JSON.stringify(roots["pi-core"]) === '["vendor/pi"]' &&
    JSON.stringify(roots.exts) === '["extensions"]' &&
    JSON.stringify(roots.node) === '["node.exe"]' &&
    roots.app.length === 7 &&
    roots.app.includes("vendor/extra") &&
    roots.app.includes("启动说明.txt"),
  JSON.stringify(roots),
);
const T6 = clone(T1, path.join(WORK, "tree-6"));
fs.rmSync(path.join(T6, "vendor/extra"), { recursive: true, force: true });
const tree6 = scanTree(T6);
hashTree(tree6);
check(
  "vendor/ 下只有 pi/ → 压缩根收敛为 vendor",
  JSON.stringify(partition(tree6).get("pi-core").roots) === '["vendor"]',
);
check(
  "moduleOf 归属：node.exe / vendor/pi/** / extensions/**，其余归 app",
  moduleOf("node.exe") === "node" &&
    moduleOf("vendor/pi/VERSION") === "pi-core" &&
    moduleOf("extensions/x") === "exts" &&
    moduleOf("vendor/other/x") === "app" &&
    moduleOf("启动说明.txt") === "app",
);
const good = m1.modules[0];
check(
  "parseManifest：format≠1 抛错；坏条目丢弃；模块重复抛错",
  throws(/格式不识别/, () => parseManifest('{"format":2,"modules":[]}', "x")) &&
    parseManifest(JSON.stringify({ format: 1, version: "1.0.0", modules: [{ name: "bad" }, good] }), "x").modules.length === 1 &&
    throws(/模块重复/, () => parseManifest(JSON.stringify({ format: 1, modules: [good, good] }), "x")),
);
const badPrev = path.join(WORK, "prev-broken.json");
fs.writeFileSync(badPrev, "{ not json");
check(
  "显式给的上一版 manifest 样本坏了 → 硬失败（不静默降级）",
  pack(base(T1, path.join(WORK, "out-x"), "9.9.0", ["--prev-manifest", badPrev])).status === 1,
);

// --- ⑦ 守卫：Σ 上限 / 动态比 -------------------------------------------------------
section("⑦ 守卫：Σ 上限、app zip 动态比（含迁移期整包口径）");
const r7 = pack(base(T1, path.join(WORK, "out-7"), "9.9.7", ["--prev-manifest", "-", "--max-total-mb", "0"]));
check("Σ 超上限 → 硬失败", r7.status === 1 && /超 Σ 上限/.test(r7.err), r7.err);
const T8 = clone(T1, path.join(WORK, "tree-8"));
write(T8, "pi-flash.exe", rnd(3 * 1024 * 1024)); // 只动 app：node/pi-core/exts 与上版一致，不触发漂移守卫
const OUT8 = path.join(WORK, "out-8");
const REL = path.join(WORK, "prev-release.json");
const dyn = () => base(T8, OUT8, "9.9.8", ["--prev-manifest", PREV1, "--prev-release", REL]);
fs.writeFileSync(REL, JSON.stringify({ tag_name: `v${V1}`, assets: [{ name: asset("app", V1), size: 1000 }] }));
const r8 = pack(dyn());
check("app zip 超上版 × 1.8 → 硬失败", r8.status === 1 && /app zip体积.*× 1.8/.test(r8.err), r8.err);
fs.writeFileSync(REL, JSON.stringify({ tag_name: `v${V1}`, assets: [{ name: `pi-flash-${V1}-win32-x64.zip`, size: 1000 }] }));
fs.writeFileSync(path.join(OUT8, "pi-flash-9.9.8-win32-x64.zip"), rnd(3 * 1024 * 1024));
const r8b = pack(dyn());
check(
  "迁移期口径：上版无 app 资产 → 按整包比，同样硬失败",
  r8b.status === 1 && /整包（上版无 app 资产，迁移期口径）体积.*× 1.8/.test(r8b.err),
  r8b.err,
);
fs.writeFileSync(REL, JSON.stringify({ tag_name: `v${V1}`, assets: [{ name: asset("app", V1), size: 100 * 1024 * 1024 }] }));
const r8c = pack(dyn());
check("上版体积正常 → 通过并出对比行", r8c.status === 0 && /app zip体积 .* \/ 上一版/.test(r8c.out), r8c.out);

console.log(`\n${failures ? "FAIL" : "PASS"}：${passed} 项通过，${failures} 项失败`);
if (KEEP) console.log(`现场保留：${WORK}`);
else fs.rmSync(WORK, { recursive: true, force: true });
process.exit(failures ? 1 : 0);
