#!/usr/bin/env node
"use strict";
// pi-flash npm 薄壳端到端自测（本地回环：不访问 GitHub/npm registry，不启动 GUI）。
//
//   node npm/test/e2e.js            # 全量跑，结束打印 PASS/FAIL 汇总
//   node npm/test/e2e.js --keep     # 保留工作目录 tmp/e2e-auto 便于排查
//
// 覆盖 docs/模块设计/080-软件分发.md §5 P1 验收中可本地验证的项：
//   ① 薄壳安装（postinstall 下载+校验+落位）      ② stdio/退出码透传
//   ③ 删载荷自愈                                  ④ 版本戳不符自愈
//   ⑤ --ignore-scripts 首启自愈                   ⑥ SHA256SUMS 兜底
//   ⑦ 损坏载荷被 SHA-256 拦截                      ⑧ 旧→新版本更新=同一条命令
//   ⑨ 同版本快路径不重复下载
//   ⑩ 081 应用内更新：payload-<版本>/ 新载荷目录 → 启动时选它跑
//   ⑪ 载荷比薄壳新（应用内更新先行）→ 不降级、不重复下载
//   ⑫ 版本预取：壳滞后于 GitHub latest → 载荷直接装 latest（080）
//   ⑬ 组件式首装：manifest + 四模块 → 载荷树 = 四模块并集（080-模块化载荷更新）
//   ⑭ 更新只下变更模块，未变模块复用本地（零请求）
//   ⑮ 复用源失配：本地文件被删 / 字节数不符 → 该模块降级重下
//   ⑯ 复用清单越界：本地清单混进别的模块的路径 → 视同失配，降级重下
//   ⑰ 复用源取版本最高者：081 落的 payload-<版本>/ 可直接复用
//   ⑱ 整包回落：manifest format 不识别 → 走整包    ⑲ 模块资产 404 → 回落整包
//   ⑳ manifest 解析 / 复用前校验的纯函数门禁（不联网）
//   ㉑ 模块化通道任一步失败（sha 不符 / 下载失败 / 解压失败 / 空包 / 复用失配重下失败）→ 回落整包
//   ㉒ keep-alive 复用死亡回归：同步阻塞后复用连接已被断开（服务端注入式断连，非竞态）
//
// 夹具：把 node 可执行文件冒充 pi-flash.exe（spawn 语义与真 exe 等价），
// 载荷 zip 复刻 release.sh 的 Compress-Archive 包装目录布局（根为 pi-flash/）。
// ⑬ 起的组件式夹具用纯 Node zip 写入器从组装树切模块 zip（条目 = 载荷根、带目录条目、
// 中文名 EFS/UTF-8，与 release.sh 产物同构）；①-⑫ 的夹具刻意不供 manifest.json，
// 逐例覆盖 404 回落整包。仅支持 win32-x64 开发机（fixture 布局按 win32 设计）。

const { spawn, spawnSync } = require("child_process");
const zlib = require("zlib");
const http = require("http");
const fs = require("fs");
const path = require("path");
const crypto = require("crypto");

const REPO = path.resolve(__dirname, "..", "..");
const WORK = path.join(REPO, "tmp", "e2e-auto");
const NPM_DIR = path.join(REPO, "npm");
const KEEP = process.argv.includes("--keep");

// 夹具版本刻意用 9.9.x 假版本，与 registry / GitHub Release 上的真实发版脱钩
// （曾经写死 0.1.1→0.1.2，真实 0.1.2 发布后看测试输出易混淆）。语义依赖：
// TEST_OLD < TEST_NEW（⑧ 更新、⑪ 不降级）；④ 的「更旧才修」戳用 9.9.0。
const TEST_OLD = "9.9.1";
const TEST_NEW = "9.9.2";

let failures = 0;
function check(name, cond, detail = "") {
  if (cond) console.log(`  ✓ ${name}`);
  else {
    failures += 1;
    console.log(`  ✗ ${name}${detail ? `  —— ${detail}` : ""}`);
  }
}
function fatal(msg) {
  console.error(`✗ ${msg}`);
  process.exit(1);
}

// 异步执行：本进程兼当本地下载服务器，sync 阻塞事件循环会让下载请求饿死（30s 超时）
function runAsync(cmd, args, opts = {}) {
  return new Promise((resolve) => {
    const child = spawn(cmd, args, { windowsHide: true, ...opts });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("error", (error) => resolve({ status: -1, stdout, stderr: stderr + error.message }));
    child.on("close", (status) => resolve({ status, stdout, stderr }));
  });
}
async function npm(args, env = {}) {
  // npm 是 .cmd，Node ≥18.20 对 .cmd 必须走 shell
  return runAsync(`npm ${args.join(" ")}`, [], {
    shell: true,
    env: { ...process.env, ...baseEnv(), ...env },
  });
}
function nodeRun(script, args, env = {}) {
  return runAsync(process.execPath, [script, ...args], {
    env: { ...process.env, ...baseEnv(), ...env },
  });
}
// 版本预取 API 默认指向 dead port：连不上即回退壳自身版本（lib.js 的兜底
// 分支），现有用例的版本预期全部不变；⑫ 用真 API 夹具显式覆盖
function baseEnv() {
  return { PI_FLASH_RELEASES_API: "http://127.0.0.1:1/releases" };
}
function sha256File(file) {
  return crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
}

// --- 本地“GitHub Releases”静态站 ---------------------------------------------
// log 传数组则按到达顺序记请求路径（含 404）——⑬ 起据此断言「下了什么、没下什么」。
// 故障注入：路径含「.500.」的资产回 500（㉑ 的模块下载失败用例）。
function startServer(root, port, log) {
  const server = http.createServer((req, res) => {
    const rel = decodeURIComponent(req.url.split("?")[0]);
    if (log) log.push(rel);
    if (rel.includes(".500.")) {
      res.statusCode = 500;
      return res.end("boom");
    }
    const file = path.join(root, rel);
    fs.readFile(file, (err, data) => {
      if (err) {
        res.statusCode = 404;
        return res.end("not found");
      }
      res.end(data);
    });
  });
  return new Promise((resolve, reject) => {
    server.listen(port, "127.0.0.1", () => resolve(server));
    server.on("error", reject);
  });
}

// --- 载荷夹具 -----------------------------------------------------------------
function buildPayload(siteDir, version) {
  const fixRoot = path.join(WORK, `fix-${version}`);
  const pkg = path.join(fixRoot, "pi-flash");
  fs.mkdirSync(pkg, { recursive: true });
  fs.copyFileSync(process.execPath, path.join(pkg, "pi-flash.exe")); // 冒充真 exe
  fs.writeFileSync(path.join(pkg, "marker.txt"), `payload-v${version}\n`);

  const verDir = path.join(siteDir, `v${version}`);
  fs.mkdirSync(verDir, { recursive: true });
  const zip = path.join(verDir, `pi-flash-${version}-win32-x64.zip`);
  // 复刻 release.sh：Compress-Archive -Path <fix>\pi-flash → zip 根带 pi-flash/ 包装目录
  const r = spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-ExecutionPolicy",
      "Bypass",
      "-Command",
      `Compress-Archive -LiteralPath '${fixRoot}\\pi-flash' -DestinationPath '${zip}' -Force`,
    ],
    { encoding: "utf8", windowsHide: true },
  );
  if (r.status !== 0) fatal(`夹具压缩失败：${r.stderr}`);
  const hash = sha256File(zip);
  const name = path.basename(zip);
  fs.writeFileSync(path.join(verDir, `${name}.sha256`), `${hash}  ${name}\n`);
  fs.writeFileSync(path.join(verDir, "SHA256SUMS"), `${hash}  ${name}\n`);
  return zip;
}

function payloadDirOf(prefix) {
  return path.join(prefix, "node_modules", "pi-flash", "payload");
}
function stampOf(prefix) {
  try {
    return fs.readFileSync(path.join(payloadDirOf(prefix), ".payload-version"), "utf8").trim();
  } catch {
    return null;
  }
}
function launcherOf(prefix) {
  return path.join(prefix, "node_modules", "pi-flash", "bin", "pi-flash.js");
}
function markerOf(dir) {
  return fs.readFileSync(path.join(dir, "marker.txt"), "utf8");
}
function fetcherOf(prefix) {
  return path.join(prefix, "node_modules", "pi-flash", "bin", "fetch-payload.js");
}
// 载荷目录里的载荷文件清单：剔除两枚戳本身（戳不是载荷内容）
const isStamp = (rel) => rel === ".payload-version" || rel === ".payload-modules.json";
const payloadFiles = (dir) => listFiles(dir).filter(([rel]) => !isStamp(rel));
function modulesOf(dir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(dir, ".payload-modules.json"), "utf8"));
  } catch {
    return null;
  }
}

// --- 组件式夹具（080-模块化载荷更新 §3/§4）--------------------------------------
// 组装树按发版侧归属切四份（规则同 scripts/module_pack.mjs）：node = node.exe、
// pi-core = vendor/pi/**、exts = extensions/**，其余归 app（含混合目录 vendor/ 下不属于
// pi-core 的散件）。未变模块不重压：manifest 条目原样沿用上版（tag 指回首发它的 release，
// §9.3）——同一棵树重压出的 zip 字节就不同，重压模拟不出「未变」。
const MOD_NAMES = ["app", "node", "pi-core", "exts"];
// 压缩根 =「子树整棵只属本模块」的最浅路径（§9.1）：vendor/ 是混合目录，app 只切到散件
const MOD_ROOTS = {
  app: ["pi-flash.exe", "pif-secret.exe", "启动说明.txt", "CHANGELOG.md", "marker.txt", "vendor/extra.txt"],
  node: ["node.exe"],
  "pi-core": ["vendor/pi"],
  exts: ["extensions"],
};
const MOD_V1 = "9.9.3"; // 组件式首装
const MOD_V2 = "9.9.4"; // 只换 app（⑭ 更新复用）
const MOD_V3 = "9.9.5"; // 只换 app（⑮ 复用源失配）
const MOD_V4 = "9.9.6"; // 只换 app（⑯ 复用清单越界）
const MOD_V5 = "9.9.7"; // 只换 app（⑰ 复用源取 payload-<版本>/）
const MOD_V6 = "9.9.8"; // manifest format 2 + 整包（⑱）
const MOD_V7 = "9.9.9"; // node 条目指向已清掉的旧 release + 整包（⑲）
// ㉑ 模块化通道任一步失败 → 回落整包：四版各坏一处，整包照发
const MOD_V8 = "9.9.10"; // app 条目 sha256 写错
const MOD_V9 = "9.9.11"; // node 资产服务端 500
const MOD_V10 = "9.9.12"; // pi-core 资产哈希对得上、但不是 zip（解压必败）
const MOD_V11 = "9.9.13"; // 本地 node.exe 被改 + node 条目指向已清掉的旧 release
const MOD_V12 = "9.9.14"; // pi-core 资产是合法的空 zip（哈希对得上，解压出零个文件）
const MOD_V13 = "9.9.15"; // manifest.json 缺席（迁移期老版本 / 资产没挂全）
// 冒充 081 应用内更新落的目录版本：须 < 壳版本 9.9.1，补齐才会被触发
const FAKE_081 = "9.9.0";

// 夹具压缩：纯 Node 写经典 zip，不调系统 bsdtar。2026-12-05 实录：windows-2025 runner
// 的 bsdtar 3.8.9 对非 ASCII 条目名（argv 经 ANSI 转码成 ????.txt）直接 0xC0000005 崩溃
// 且零输出（本机 3.5.2 + 系统 UTF-8 码页侥幸全绿）——夹具绝不能再依赖随 runner 镜像
// 漂移、按本机码页转码 argv 的外部压缩器。语义对齐 release.sh：条目名一律 UTF-8、
// 非 ASCII 置 EFS 标志（0.5.0 实录：无标志名解压端落乱码）、目录条目、deflate。
const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return t;
})();
function crc32(buf) {
  let c = 0xffffffff;
  for (const b of buf) c = CRC_TABLE[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
// 固定 DOS 时间戳（2020-01-01 00:00:00）：同树同字节，压两版才能对出「真没变」
const DOS_TIME = 0;
const DOS_DATE = ((2020 - 1980) << 9) | (1 << 5) | 1;

function tarZip(zip, cwdDir, entries) {
  const list = [];
  const walk = (abs, rel) => {
    if (fs.statSync(abs).isDirectory()) {
      list.push({ name: `${rel}/`, dir: true });
      for (const e of fs.readdirSync(abs)) walk(path.join(abs, e), `${rel}/${e}`);
    } else {
      list.push({ name: rel, data: fs.readFileSync(abs) });
    }
  };
  for (const entry of entries) {
    const st = fs.statSync(path.join(cwdDir, entry));
    if (st.isDirectory()) walk(path.join(cwdDir, entry), entry);
    else list.push({ name: entry, data: fs.readFileSync(path.join(cwdDir, entry)) });
  }
  const chunks = [];
  const central = [];
  let offset = 0;
  for (const it of list) {
    const nameBuf = Buffer.from(it.name, "utf8");
    const flags = /[^\x00-\x7F]/.test(it.name) ? 0x0800 : 0; // EFS：名字按 UTF-8 解
    const data = it.dir ? Buffer.alloc(0) : zlib.deflateRawSync(it.data);
    const hdr = Buffer.alloc(30);
    hdr.writeUInt32LE(0x04034b50, 0);
    hdr.writeUInt16LE(20, 4); // version needed
    hdr.writeUInt16LE(flags, 6);
    hdr.writeUInt16LE(it.dir ? 0 : 8, 8); // store / deflate
    hdr.writeUInt16LE(DOS_TIME, 10);
    hdr.writeUInt16LE(DOS_DATE, 12);
    hdr.writeUInt32LE(it.dir ? 0 : crc32(it.data), 14);
    hdr.writeUInt32LE(data.length, 18);
    hdr.writeUInt32LE(it.dir ? 0 : it.data.length, 22);
    hdr.writeUInt16LE(nameBuf.length, 26);
    const cdh = Buffer.alloc(46);
    cdh.writeUInt32LE(0x02014b50, 0);
    cdh.writeUInt16LE(20, 4);
    cdh.writeUInt16LE(20, 6);
    cdh.writeUInt16LE(flags, 8);
    cdh.writeUInt16LE(it.dir ? 0 : 8, 10);
    cdh.writeUInt16LE(DOS_TIME, 12);
    cdh.writeUInt16LE(DOS_DATE, 14);
    cdh.writeUInt32LE(it.dir ? 0 : crc32(it.data), 16);
    cdh.writeUInt32LE(data.length, 20);
    cdh.writeUInt32LE(it.dir ? 0 : it.data.length, 24);
    cdh.writeUInt16LE(nameBuf.length, 28);
    if (it.dir) cdh.writeUInt32LE(0x10, 38); // 外部属性：目录位
    cdh.writeUInt32LE(offset, 42);
    chunks.push(hdr, nameBuf, data);
    central.push(Buffer.concat([cdh, nameBuf]));
    offset += hdr.length + nameBuf.length + data.length;
  }
  const cd = Buffer.concat(central);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(list.length, 8);
  eocd.writeUInt16LE(list.length, 10);
  eocd.writeUInt32LE(cd.length, 12);
  eocd.writeUInt32LE(offset, 16);
  fs.writeFileSync(zip, Buffer.concat([...chunks, cd, eocd]));
}

// 一版的组装树（含 pi-flash/ 包装目录）。pi-flash.exe 用假字节：本组只验下载 / 组装 / 戳，
// 不启动载荷（启动透传见 ②）。node / pi-core / exts 的文件跨版本逐字节相同——未变模块的前提。
function buildModuleTree(version) {
  const fixRoot = path.join(WORK, `fix-mod-${version}`);
  const tree = path.join(fixRoot, "pi-flash");
  const write = (rel, data) => {
    fs.mkdirSync(path.dirname(path.join(tree, rel)), { recursive: true });
    fs.writeFileSync(path.join(tree, rel), data);
  };
  write("pi-flash.exe", `MZ-pi-flash ${version}\n`);
  write("pif-secret.exe", `pif-secret ${version}\n`);
  write("启动说明.txt", `pi-flash v${version} — 启动说明\n`);
  write("CHANGELOG.md", `# ${version}\n`);
  write("marker.txt", `payload-v${version}\n`);
  write("vendor/extra.txt", "vendor 散件，归 app\n");
  write("node.exe", `MZ-node 22.19.0\n${"0123456789abcdef".repeat(512)}`);
  write("vendor/pi/VERSION", "1.7.0\n");
  write("vendor/pi/package.json", '{ "name": "pi", "version": "1.7.0" }\n');
  write(
    "vendor/pi/node_modules/@earendil-works/pi-coding-agent/package.json",
    '{ "name": "@earendil-works/pi-coding-agent" }\n',
  );
  write("vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/index.js", "export {};\n");
  write("extensions/pf-subagents/index.mjs", "export default {};\n");
  write("extensions/pf-subagents/.pi-plugin/plugin.json", '{ "name": "pf-subagents" }\n');
  return { fixRoot, tree };
}

// 出一版的组件式资产：changed 模块现压（tag = 本版），其余沿用 prev 的条目；整包每版照发
// （迁移期，含 sidecar + SHA256SUMS）。patch 供回落用例改写 manifest。tree 是发版侧内容键，
// 客户端不消费，填占位值。
function buildModuleRelease(siteDir, version, { changed = MOD_NAMES, prev, patch } = {}) {
  const { fixRoot, tree } = buildModuleTree(version);
  const verDir = path.join(siteDir, `v${version}`);
  fs.mkdirSync(verDir, { recursive: true });
  const versions = { app: version, node: "22.19.0", "pi-core": "1.7.0", exts: version };
  const modules = MOD_NAMES.map((name) => {
    // 沿用 = 值拷贝：真实 manifest 每版是独立文件，patch 上版条目不能串到别的版本
    if (!changed.includes(name)) return { ...prev.find((m) => m.name === name) };
    const asset = `${name}-${versions[name]}-win32-x64.zip`;
    tarZip(path.join(verDir, asset), tree, MOD_ROOTS[name]);
    const zipPath = path.join(verDir, asset);
    return {
      name,
      version: versions[name],
      tag: `v${version}`,
      asset,
      sha256: sha256File(zipPath),
      bytes: fs.statSync(zipPath).size,
      tree: "f".repeat(64),
    };
  });
  const full = `pi-flash-${version}-win32-x64.zip`;
  tarZip(path.join(verDir, full), fixRoot, ["pi-flash"]); // 整包根带包装目录
  const hash = sha256File(path.join(verDir, full));
  fs.writeFileSync(path.join(verDir, `${full}.sha256`), `${hash}  ${full}\n`);
  fs.writeFileSync(path.join(verDir, "SHA256SUMS"), `${hash}  ${full}\n`);
  const manifest = { format: 1, version, modules };
  if (patch) patch(manifest);
  fs.writeFileSync(path.join(verDir, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  return { manifest, tree };
}

// 期望值一律由测试侧独立算出（不复用 lib.js 的实现）：文件清单、按归属拆分、逐文件摘要
function listFiles(dir) {
  const out = [];
  const walk = (abs, rel) => {
    for (const entry of fs.readdirSync(abs, { withFileTypes: true })) {
      const childRel = rel ? `${rel}/${entry.name}` : entry.name;
      const childAbs = path.join(abs, entry.name);
      if (entry.isDirectory()) walk(childAbs, childRel);
      else out.push([childRel, fs.statSync(childAbs).size]);
    }
  };
  walk(dir, "");
  return out.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
}
function moduleOf(rel) {
  if (rel === "node.exe") return "node";
  if (rel.startsWith("vendor/pi/")) return "pi-core";
  if (rel.startsWith("extensions/")) return "exts";
  return "app";
}
const filterModule = (digest, name) =>
  new Map([...digest].filter(([rel]) => moduleOf(rel) === name));
function treeDigest(dir, files = listFiles(dir)) {
  return new Map(files.map(([rel]) => [rel, sha256File(path.join(dir, ...rel.split("/")))]));
}
const sameList = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const sameDigest = (a, b) => a.size === b.size && [...a].every(([rel, hash]) => b.get(rel) === hash);
const modOf = (rel, name) => rel.manifest.modules.find((m) => m.name === name);
const filesOf = (rel, name) => listFiles(rel.tree).filter(([p]) => moduleOf(p) === name);

// --- 主流程 -------------------------------------------------------------------
async function main() {
  if (process.platform !== "win32") {
    console.log("本夹具按 win32-x64 布局设计，请在 Windows 开发机上运行。");
    process.exit(0);
  }
  if (fs.existsSync(WORK)) fs.rmSync(WORK, { recursive: true, force: true });
  fs.mkdirSync(WORK, { recursive: true });

  const site = path.join(WORK, "site");
  console.log("构建夹具载荷…");
  buildPayload(site, TEST_OLD);
  buildPayload(site, TEST_NEW);

  const PORT = 18000 + (process.pid % 900);
  const siteSrv = await startServer(site, PORT);
  const mirror = `http://127.0.0.1:${PORT}`;
  // 损坏站：复制 TEST_OLD 后往 zip 尾部追加字节（hash 失效）
  const badSite = path.join(WORK, "site-bad");
  fs.cpSync(site, badSite, { recursive: true });
  const badZip = path.join(badSite, `v${TEST_OLD}`, `pi-flash-${TEST_OLD}-win32-x64.zip`);
  fs.appendFileSync(badZip, "CORRUPT");
  const badSrv = await startServer(badSite, PORT + 1);
  const badMirror = `http://127.0.0.1:${PORT + 1}`;

  // 版本预取 API 夹具（⑫）：固定返回 TEST_NEW——壳 TEST_OLD 也能装到 TEST_NEW 载荷
  const apiSite = path.join(WORK, "api");
  fs.mkdirSync(path.join(apiSite, "releases"), { recursive: true });
  fs.writeFileSync(
    path.join(apiSite, "releases", "latest"),
    JSON.stringify({ tag_name: `v${TEST_NEW}` }),
  );
  const apiSrv = await startServer(apiSite, PORT + 2);
  const apiBase = `http://127.0.0.1:${PORT + 2}/releases`;

  // TEST_OLD 薄壳 tgz（改写副本版本字段，不碰仓库里的 npm/package.json）
  const pkgCopy = path.join(WORK, "pkg");
  fs.cpSync(NPM_DIR, pkgCopy, { recursive: true });
  const pkgJson = JSON.parse(fs.readFileSync(path.join(pkgCopy, "package.json"), "utf8"));
  pkgJson.version = TEST_OLD;
  fs.writeFileSync(path.join(pkgCopy, "package.json"), JSON.stringify(pkgJson, null, 2));
  const pack = await npm(["pack", pkgCopy, "--pack-destination", WORK]);
  const tgzName = pack.stdout.trim().split(/\r?\n/).pop();
  const tgz = path.join(WORK, tgzName);
  if (!fs.existsSync(tgz)) fatal(`npm pack 失败：${pack.stdout}${pack.stderr}`);
  const tgzNew = path.join(WORK, tgzName.replace(TEST_OLD, TEST_NEW));
  pkgJson.version = TEST_NEW;
  fs.writeFileSync(path.join(pkgCopy, "package.json"), JSON.stringify(pkgJson, null, 2));
  await npm(["pack", pkgCopy, "--pack-destination", WORK]);
  if (!fs.existsSync(tgzNew)) fatal(`npm pack ${TEST_NEW} 失败`);

  const prefix1 = path.join(WORK, "prefix1");

  console.log("\n① 薄壳安装：postinstall 下载 + SHA-256 校验 + 落位");
  let r = await npm(["install", "-g", "--prefix", prefix1, tgz], { PI_FLASH_MIRROR: mirror });
  check("安装成功", r.status === 0, (r.stderr || ""));
  check(`版本戳 = ${TEST_OLD}`, stampOf(prefix1) === TEST_OLD, `实际 ${stampOf(prefix1)}`);
  check(
    "marker 落位（包装目录内容被搬正）",
    fs.existsSync(path.join(payloadDirOf(prefix1), "marker.txt")),
  );

  console.log("\n② 启动：stdio 透传 + 退出码透传");
  r = await nodeRun(launcherOf(prefix1), ["--version"], { PI_FLASH_MIRROR: mirror });
  check("--version 输出", /^v\d+\./m.test(r.stdout), r.stdout);
  r = await nodeRun(launcherOf(prefix1), ["-e", "console.log('OUT-OK'); process.exit(7)"], {
    PI_FLASH_MIRROR: mirror,
  });
  check("stdout 透传", r.stdout.includes("OUT-OK"), r.stdout);
  check("退出码 7 透传", r.status === 7, `实际 ${r.status}`);

  console.log("\n③ 删载荷自愈 / ④ 版本戳不符自愈");
  fs.rmSync(payloadDirOf(prefix1), { recursive: true, force: true });
  r = await nodeRun(launcherOf(prefix1), ["--version"], { PI_FLASH_MIRROR: mirror });
  check("删除后首启补下", r.status === 0 && stampOf(prefix1) === TEST_OLD, r.stderr);
  // 081 语义：戳比包版本新 = 应用内更新先行，不修；戳更旧才补下 → 用 9.9.0
  fs.writeFileSync(path.join(payloadDirOf(prefix1), ".payload-version"), "9.9.0\n");
  await nodeRun(launcherOf(prefix1), ["--version"], { PI_FLASH_MIRROR: mirror });
  check(`戳修复回 ${TEST_OLD}`, stampOf(prefix1) === TEST_OLD, `实际 ${stampOf(prefix1)}`);

  console.log("\n⑤ --ignore-scripts 安装 → 首启自愈");
  const prefix2 = path.join(WORK, "prefix2");
  r = await npm(
    ["install", "-g", "--prefix", prefix2, "--ignore-scripts", tgz],
    { PI_FLASH_MIRROR: mirror },
  );
  check("安装成功且无载荷", r.status === 0 && stampOf(prefix2) === null);
  r = await nodeRun(launcherOf(prefix2), ["--version"], { PI_FLASH_MIRROR: mirror });
  check("首启自愈补齐", r.status === 0 && stampOf(prefix2) === TEST_OLD, r.stderr);

  console.log("\n⑥ 无 sidecar → SHA256SUMS 兜底");
  const sidecar = path.join(site, `v${TEST_OLD}`, `pi-flash-${TEST_OLD}-win32-x64.zip.sha256`);
  const sidecarBak = `${sidecar}.bak`;
  fs.renameSync(sidecar, sidecarBak);
  const prefix3 = path.join(WORK, "prefix3");
  r = await npm(["install", "-g", "--prefix", prefix3, tgz], { PI_FLASH_MIRROR: mirror });
  check("SHA256SUMS 校验通过", r.status === 0 && stampOf(prefix3) === TEST_OLD, (r.stderr || "").slice(-300));
  fs.renameSync(sidecarBak, sidecar);

  console.log("\n⑦ 损坏载荷必须被拦截（安装失败、无半截残留）");
  const prefix4 = path.join(WORK, "prefix4");
  r = await npm(["install", "-g", "--prefix", prefix4, tgz], { PI_FLASH_MIRROR: badMirror });
  check("安装失败", r.status !== 0);
  check("报 SHA-256 不符", /SHA-256/.test(`${r.stdout}${r.stderr}`));
  check("无半截载荷残留", stampOf(prefix4) === null);

  console.log(`\n⑧ 更新 ${TEST_OLD} → ${TEST_NEW}（同一条命令）`);
  r = await npm(["install", "-g", "--prefix", prefix1, tgzNew], { PI_FLASH_MIRROR: mirror });
  check("安装成功", r.status === 0, (r.stderr || ""));
  check(`版本戳 = ${TEST_NEW}`, stampOf(prefix1) === TEST_NEW, `实际 ${stampOf(prefix1)}`);
  const marker = fs.readFileSync(path.join(payloadDirOf(prefix1), "marker.txt"), "utf8");
  check("载荷内容已换新", marker.includes(`payload-v${TEST_NEW}`), marker);

  console.log("\n⑨ 同版本快路径：镜像不可达也不该触发下载");
  const t0 = Date.now();
  r = await nodeRun(launcherOf(prefix1), ["--version"], { PI_FLASH_MIRROR: "http://127.0.0.1:1" });
  const ms = Date.now() - t0;
  check(`直接启动（${ms}ms）`, r.status === 0 && ms < 5000, r.stderr);

  console.log("\n⑩ 081 应用内更新：payload-<版本>/ → 启动时跑版本最高者");
  const prefix5 = path.join(WORK, "prefix5");
  r = await npm(["install", "-g", "--prefix", prefix5, tgz], { PI_FLASH_MIRROR: mirror });
  check(`安装 ${TEST_OLD} 成功`, r.status === 0 && stampOf(prefix5) === TEST_OLD, (r.stderr || ""));
  // 应用内更新的落位：解压出一个新载荷目录（不 rename、不碰 payload/）
  const newPayload = path.join(prefix5, "node_modules", "pi-flash", `payload-${TEST_NEW}`);
  fs.mkdirSync(newPayload, { recursive: true });
  fs.copyFileSync(process.execPath, path.join(newPayload, "pi-flash.exe"));
  fs.writeFileSync(path.join(newPayload, "marker.txt"), `payload-v${TEST_NEW}\n`);
  fs.writeFileSync(path.join(newPayload, ".payload-version"), `${TEST_NEW}\n`);
  // ① 启动：打印真实被 spawn 的 exe 路径（process.execPath）——必须落在新目录
  r = await nodeRun(launcherOf(prefix5), ["-e", "console.log(process.execPath)"], {
    PI_FLASH_MIRROR: mirror,
  });
  check(`启动的是 ${TEST_NEW} 载荷目录`, r.stdout.includes(`payload-${TEST_NEW}`), r.stdout);
  check(
    `旧载荷目录未被碰（${TEST_OLD}）`,
    markerOf(payloadDirOf(prefix5)).includes(`payload-v${TEST_OLD}`),
    markerOf(payloadDirOf(prefix5)),
  );

  console.log("\n⑪ 载荷比薄壳新：不降级、不重复下载");
  const t1 = Date.now();
  r = await nodeRun(launcherOf(prefix5), ["--version"], { PI_FLASH_MIRROR: "http://127.0.0.1:1" });
  const ms1 = Date.now() - t1;
  check(`直接启动（${ms1}ms）`, r.status === 0 && ms1 < 5000, r.stderr);
  check(`安装目录载荷未被重下（仍 ${TEST_OLD}）`, stampOf(prefix5) === TEST_OLD, `实际 ${stampOf(prefix5)}`);
  check(
    `新载荷目录保持 ${TEST_NEW}`,
    markerOf(newPayload).includes(`payload-v${TEST_NEW}`),
  );
  // 半截新载荷（无版本戳）不得被选中
  fs.rmSync(path.join(newPayload, ".payload-version"));
  r = await nodeRun(launcherOf(prefix5), ["-e", "console.log(process.execPath)"], {
    PI_FLASH_MIRROR: "http://127.0.0.1:1",
  });
  check("半截载荷目录（无戳）回退旧载荷", !r.stdout.includes("payload-"), r.stdout);

  console.log("\n⑫ 版本预取：壳滞后于 GitHub latest → 载荷直接装 latest");
  const prefix6 = path.join(WORK, "prefix6");
  r = await npm(["install", "-g", "--prefix", prefix6, tgz], {
    PI_FLASH_MIRROR: mirror,
    PI_FLASH_RELEASES_API: apiBase,
  });
  check("安装成功", r.status === 0, (r.stderr || "").slice(-300));
  check(
    `壳 ${TEST_OLD} 拿到载荷 ${TEST_NEW}`,
    stampOf(prefix6) === TEST_NEW,
    `实际 ${stampOf(prefix6)}`,
  );
  check(
    `载荷内容为 ${TEST_NEW}`,
    fs
      .readFileSync(path.join(payloadDirOf(prefix6), "marker.txt"), "utf8")
      .includes(`payload-v${TEST_NEW}`),
  );

  // --- 组件式（080-模块化载荷更新 §7）---
  console.log(`\n⑬ 组件式首装：manifest + 四模块 → 载荷树 = 四模块并集`);
  const modSite = path.join(WORK, "site-mod");
  const modLog = [];
  const modSrv = await startServer(modSite, PORT + 3, modLog);
  const modEnv = {
    PI_FLASH_MIRROR: `http://127.0.0.1:${PORT + 3}`,
    PI_FLASH_RELEASES_API: apiBase,
  };
  // 版本预取夹具逐版改写（⑫ 已跑完）：每个用例把 latest 指到自己的目标版本
  const setLatest = (version) =>
    fs.writeFileSync(
      path.join(apiSite, "releases", "latest"),
      JSON.stringify({ tag_name: `v${version}` }),
    );
  // 模块下载地址按条目的 tag（字节所属 release），不按本次要装的版本
  const req = (m) => `/v${m.tag.slice(1)}/${m.asset}`;
  // 逐版推进：每版只换 app，node / pi-core / exts 沿用上一版条目
  const nextRelease = (version, prev, extra = {}) =>
    buildModuleRelease(modSite, version, { changed: ["app"], prev: prev.manifest.modules, ...extra });
  const rel1 = buildModuleRelease(modSite, MOD_V1);
  const rel2 = nextRelease(MOD_V2, rel1);
  const rel3 = nextRelease(MOD_V3, rel2);
  const rel4 = nextRelease(MOD_V4, rel3);
  const rel5 = nextRelease(MOD_V5, rel4);
  const rel6 = nextRelease(MOD_V6, rel5, {
    changed: [],
    patch: (m) => {
      m.format = 2;
    },
  });
  const rel7 = nextRelease(MOD_V7, rel5, {
    // 被引用的旧 release 已被清：站上没有 v9.8.0
    patch: (m) => {
      m.modules.find((x) => x.name === "node").tag = "v9.8.0";
    },
  });
  const entryOf = (m, name) => m.modules.find((x) => x.name === name);
  const rel8 = nextRelease(MOD_V8, rel5, {
    patch: (m) => {
      entryOf(m, "app").sha256 = "0".repeat(64);
    },
  });
  const rel9 = nextRelease(MOD_V9, rel5, {
    patch: (m) => {
      const asset = "node-22.19.0-win32-x64.500.zip";
      fs.writeFileSync(path.join(modSite, `v${MOD_V9}`, asset), "boom");
      Object.assign(entryOf(m, "node"), { tag: `v${MOD_V9}`, asset });
    },
  });
  const rel10 = nextRelease(MOD_V10, rel5, {
    changed: ["app", "pi-core"],
    patch: (m) => {
      const file = path.join(modSite, `v${MOD_V10}`, "pi-core-1.7.0-win32-x64.zip");
      fs.writeFileSync(file, "不是 zip：解压必败\n");
      Object.assign(entryOf(m, "pi-core"), { sha256: sha256File(file), bytes: fs.statSync(file).size });
    },
  });
  const rel11 = nextRelease(MOD_V11, rel5, {
    patch: (m) => {
      entryOf(m, "node").tag = "v9.8.0";
    },
  });
  const rel12 = nextRelease(MOD_V12, rel5, {
    changed: ["app", "pi-core"],
    patch: (m) => {
      // 只有 EOCD 的合法空 zip：bsdtar 退出 0、解压出零个文件
      const file = path.join(modSite, `v${MOD_V12}`, "pi-core-1.7.0-win32-x64.zip");
      fs.writeFileSync(file, Buffer.from("504b05060000000000000000000000000000", "hex"));
      Object.assign(entryOf(m, "pi-core"), { sha256: sha256File(file), bytes: fs.statSync(file).size });
    },
  });

  setLatest(MOD_V1);
  const prefix7 = path.join(WORK, "prefix7");
  const pay7 = payloadDirOf(prefix7);
  r = await npm(["install", "-g", "--prefix", prefix7, tgz], modEnv);
  check("安装成功", r.status === 0, r.stderr); // 全量 stderr：解压失败错误头（tar 段）在尾部 400 字符之外
  check(`版本戳 = ${MOD_V1}`, stampOf(prefix7) === MOD_V1, `实际 ${stampOf(prefix7)}`);
  check(
    "载荷树 = 四模块并集（路径 + 字节数）",
    sameList(payloadFiles(pay7), listFiles(rel1.tree)),
    JSON.stringify(payloadFiles(pay7)),
  );
  check("载荷树逐文件字节一致", sameDigest(treeDigest(pay7, payloadFiles(pay7)), treeDigest(rel1.tree)));
  let stamp = modulesOf(pay7);
  check(
    "模块戳：四模块键同序、sha256 = manifest、files = 组装树按归属的文件清单",
    !!stamp &&
      JSON.stringify(Object.keys(stamp)) === JSON.stringify(MOD_NAMES) &&
      rel1.manifest.modules.every(
        (m) => stamp[m.name].sha256 === m.sha256 && sameList(stamp[m.name].files, filesOf(rel1, m.name)),
      ),
  );
  check(
    "请求序列 = manifest + 四模块，整包零请求",
    modLog.join("\n") === [`/v${MOD_V1}/manifest.json`, ...rel1.manifest.modules.map(req)].join("\n"),
    modLog.join(" "),
  );

  console.log(`\n⑭ 更新只下变更：${MOD_V2} 只换 app，node/pi-core/exts 复用本地（零请求）`);
  // 更新入口 = 包目录持久的补齐（npm rebuild / 首启自愈）：版本戳写旧触发 ensure。实测 npm
  // 换版是整目录替换包目录（旧包退役成 node_modules/.pi-flash-*，postinstall 跑完即删），
  // 那条路上新包目录里本就没有旧载荷——复用只发生在包目录持久的补齐路径上。
  const before = treeDigest(pay7, payloadFiles(pay7));
  fs.writeFileSync(path.join(pay7, ".payload-version"), `${FAKE_081}\n`);
  setLatest(MOD_V2);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix7), [], modEnv);
  check("补齐成功", r.status === 0, r.stderr);
  check(`版本戳 = ${MOD_V2}`, stampOf(prefix7) === MOD_V2, `实际 ${stampOf(prefix7)}`);
  check(
    "请求序列 = manifest + app：未变模块与整包零请求",
    modLog.join("\n") === [`/v${MOD_V2}/manifest.json`, req(modOf(rel2, "app"))].join("\n"),
    modLog.join(" "),
  );
  const after = treeDigest(pay7, payloadFiles(pay7));
  check(
    "未变模块逐文件字节不变",
    MOD_NAMES.filter((name) => name !== "app").every((name) =>
      sameDigest(filterModule(before, name), filterModule(after, name)),
    ),
  );
  check("app 已换新", fs.readFileSync(path.join(pay7, "marker.txt"), "utf8") === `payload-v${MOD_V2}\n`);
  check("载荷树 = 四模块并集", sameList(payloadFiles(pay7), listFiles(rel2.tree)));
  stamp = modulesOf(pay7);
  check(
    "模块戳已更新：app = 新哈希 + 新清单，其余沿用",
    !!stamp &&
      rel2.manifest.modules.every(
        (m) => stamp[m.name].sha256 === m.sha256 && sameList(stamp[m.name].files, filesOf(rel2, m.name)),
      ),
  );
  check(
    "日志逐模块标明复用",
    ["node", "pi-core", "exts"].every((name) => r.stderr.includes(`复用本地 ${name}（`)),
    (r.stderr || "").split(/\r?\n/).filter((line) => /复用|下载|不符/.test(line)).join(" | "),
  );

  console.log(`\n⑮ 复用源失配：未变模块的本地文件被删 / 字节数不符 → 该模块降级重下`);
  fs.rmSync(path.join(pay7, "vendor", "pi", "package.json")); // pi-core：缺文件
  fs.appendFileSync(path.join(pay7, "extensions", "pf-subagents", "index.mjs"), "// 本地被改\n"); // exts：字节数不符
  const nodeHash = sha256File(path.join(pay7, "node.exe")); // node：原样 → 仍复用
  fs.writeFileSync(path.join(pay7, ".payload-version"), `${FAKE_081}\n`);
  setLatest(MOD_V3);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix7), [], modEnv);
  check("补齐成功", r.status === 0, r.stderr);
  check(
    "请求序列 = manifest + app + pi-core + exts（后两者取自旧 tag），node 零请求",
    modLog.join("\n") ===
      [`/v${MOD_V3}/manifest.json`, ...["app", "pi-core", "exts"].map((name) => req(modOf(rel3, name)))].join("\n"),
    modLog.join(" "),
  );
  check("node 未重下且字节不变", sha256File(path.join(pay7, "node.exe")) === nodeHash);
  check(
    "失配模块已还原：载荷树 = 四模块并集",
    sameList(payloadFiles(pay7), listFiles(rel3.tree)) &&
      sameDigest(treeDigest(pay7, payloadFiles(pay7)), treeDigest(rel3.tree)),
  );
  check(
    "日志说明降级原因（哪个模块、哪个文件）",
    /本地 pi-core 与模块戳不符（vendor\/pi\/package\.json 不存在）/.test(r.stderr) &&
      /本地 exts 与模块戳不符（.*字节数/.test(r.stderr) &&
      r.stderr.includes("复用本地 node（"),
    (r.stderr || "").split(/\r?\n/).filter((line) => /复用|不符/.test(line)).join(" | "),
  );

  console.log(`\n⑯ 复用清单越界：未变模块的本地清单混进别的模块的路径 → 视同失配，降级重下`);
  // 篡改本地模块戳：往 node 的 files 里塞一条 app 的路径（字节数做对，好越过「存在 + 字节数」
  // 那道校验）。不拦的话 app 先落位的新 CHANGELOG.md 会被 node 复用时拿旧文件盖掉。
  const tampered = modulesOf(pay7);
  tampered.node.files.push(["CHANGELOG.md", fs.statSync(path.join(pay7, "CHANGELOG.md")).size]);
  fs.writeFileSync(path.join(pay7, ".payload-modules.json"), JSON.stringify(tampered));
  fs.writeFileSync(path.join(pay7, ".payload-version"), `${FAKE_081}\n`);
  setLatest(MOD_V4);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix7), [], modEnv);
  check("补齐成功", r.status === 0, r.stderr);
  check(
    "请求序列 = manifest + app + node（pi-core / exts 仍复用）",
    modLog.join("\n") ===
      [`/v${MOD_V4}/manifest.json`, ...["app", "node"].map((name) => req(modOf(rel4, name)))].join("\n"),
    modLog.join(" "),
  );
  check(
    "载荷树 = 四模块并集：新版 CHANGELOG.md 没被旧文件盖掉",
    sameList(payloadFiles(pay7), listFiles(rel4.tree)) &&
      sameDigest(treeDigest(pay7, payloadFiles(pay7)), treeDigest(rel4.tree)),
  );
  check(
    "日志点明路径重叠，模块戳已重写（node 清单回到只有 node.exe）",
    r.stderr.includes("本地 node 与模块戳不符（CHANGELOG.md 与其他模块路径重叠），重新下载") &&
      sameList(modulesOf(pay7).node.files, [
        ["node.exe", fs.statSync(path.join(pay7, "node.exe")).size],
      ]),
  );

  console.log(`\n⑰ 复用源取版本最高者：081 落的 payload-<版本>/ 可直接复用`);
  // 冒充 081 应用内更新：当前载荷整目录复制成 payload-<版本>/（版本戳 + 模块戳同格式）；
  // 稳定 payload/ 弄成半截（删版本戳 + 删 node.exe）——node.exe 只剩 payload-<版本>/ 里有，
  // 复用源若选错（选了 payload/）node 就会被重下，请求序列会暴露。
  const byExe = path.join(prefix7, "node_modules", "pi-flash", `payload-${FAKE_081}`);
  fs.cpSync(pay7, byExe, { recursive: true });
  fs.writeFileSync(path.join(byExe, ".payload-version"), `${FAKE_081}\n`);
  const byExeStamp = fs.readFileSync(path.join(byExe, ".payload-modules.json"));
  fs.rmSync(path.join(pay7, ".payload-version"));
  fs.rmSync(path.join(pay7, "node.exe"));
  setLatest(MOD_V5);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix7), [], modEnv);
  check("补齐成功", r.status === 0, r.stderr);
  check(
    `请求序列 = manifest + app：三个未变模块全部复用自 payload-${FAKE_081}/`,
    modLog.join("\n") === [`/v${MOD_V5}/manifest.json`, req(modOf(rel5, "app"))].join("\n"),
    modLog.join(" "),
  );
  check("载荷树 = 四模块并集", sameList(payloadFiles(pay7), listFiles(rel5.tree)));
  check(
    `复用源目录原样未动（payload-${FAKE_081}/）`,
    fs.readFileSync(path.join(byExe, ".payload-modules.json")).equals(byExeStamp) &&
      fs.readFileSync(path.join(byExe, ".payload-version"), "utf8") === `${FAKE_081}\n` &&
      fs.existsSync(path.join(byExe, "node.exe")) &&
      sha256File(path.join(pay7, "node.exe")) === sha256File(path.join(byExe, "node.exe")),
  );

  console.log(`\n⑱ 整包回落：manifest format 不识别 → 走整包（迁移期每版照发）`);
  fs.writeFileSync(path.join(pay7, ".payload-version"), `${FAKE_081}\n`); // 触发补齐
  setLatest(MOD_V6);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix7), [], modEnv);
  const full6 = `pi-flash-${MOD_V6}-win32-x64.zip`;
  check(`补齐成功（载荷 = ${MOD_V6}）`, r.status === 0 && stampOf(prefix7) === MOD_V6, r.stderr);
  check(
    "请求序列 = manifest + 整包 + sidecar：模块 zip 零请求",
    modLog.join("\n") ===
      [`/v${MOD_V6}/manifest.json`, `/v${MOD_V6}/${full6}`, `/v${MOD_V6}/${full6}.sha256`].join("\n"),
    modLog.join(" "),
  );
  check("日志标明不识别并回落", /manifest\.json 不识别/.test(r.stderr) && /回落整包/.test(r.stderr));
  check("载荷树 = 整包内容（包装目录搬正）", sameList(payloadFiles(pay7), listFiles(rel6.tree)));
  check("整包通道不写模块戳", modulesOf(pay7) === null);

  console.log(`\n⑲ 模块资产 404 → 回落整包（被引用的旧 release 资产被清，§8）`);
  // 首装目录（无复用源，四个模块都要下）：--ignore-scripts 只装壳，再手动跑补齐
  const prefix8 = path.join(WORK, "prefix8");
  await npm(["install", "-g", "--prefix", prefix8, "--ignore-scripts", tgz], modEnv);
  setLatest(MOD_V7);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix8), [], modEnv);
  const full7 = `pi-flash-${MOD_V7}-win32-x64.zip`;
  check(`补齐成功（载荷 = ${MOD_V7}）`, r.status === 0 && stampOf(prefix8) === MOD_V7, r.stderr);
  check(
    "请求序列 = manifest + app + node（404）+ 整包 + sidecar",
    modLog.join("\n") ===
      [
        `/v${MOD_V7}/manifest.json`,
        req(modOf(rel7, "app")),
        req(modOf(rel7, "node")),
        `/v${MOD_V7}/${full7}`,
        `/v${MOD_V7}/${full7}.sha256`,
      ].join("\n"),
    modLog.join(" "),
  );
  check(
    "载荷树 = 整包内容",
    sameList(payloadFiles(payloadDirOf(prefix8)), listFiles(rel7.tree)),
  );
  check("整包通道不写模块戳", modulesOf(payloadDirOf(prefix8)) === null);
  check("日志标明资产缺失并回落", /资产缺失/.test(r.stderr) && /回落整包/.test(r.stderr));

  console.log(`\n㉑ 模块化通道任一步失败 → 回落整包（§8：四模块全部就位才算模块化成功）`);
  // 每例：触发补齐 → 模块化组装在某一步失败 → 清残骸走整包。断言请求序列（失败模块之后
  // 紧跟整包 + sidecar）、载荷 = 整包内容、日志点明原因。
  const expectFallback = async (label, prefix, rel, requests, reason) => {
    const dir = payloadDirOf(prefix);
    const version = rel.manifest.version;
    fs.writeFileSync(path.join(dir, ".payload-version"), `${FAKE_081}\n`);
    setLatest(version);
    modLog.length = 0;
    const run = await nodeRun(fetcherOf(prefix), [], modEnv);
    const full = `pi-flash-${version}-win32-x64.zip`;
    check(
      `${label}：回落整包后载荷就绪`,
      run.status === 0 && stampOf(prefix) === version && modulesOf(dir) === null,
      (run.stderr || "").slice(-300),
    );
    check(
      `${label}：请求序列 = manifest + 已尝试的模块 + 整包 + sidecar`,
      modLog.join("\n") ===
        [
          `/v${version}/manifest.json`,
          ...requests,
          `/v${version}/${full}`,
          `/v${version}/${full}.sha256`,
        ].join("\n"),
      modLog.join(" "),
    );
    check(`${label}：载荷树 = 整包内容`, sameList(payloadFiles(dir), listFiles(rel.tree)));
    check(
      `${label}：日志点明原因并回落`,
      reason.test(run.stderr) && run.stderr.includes("回落整包"),
      (run.stderr || "").split(/\r?\n/).filter((line) => /回落整包|不符|失败|缺失/.test(line)).join(" | "),
    );
  };
  // prefix8 在 ⑲ 之后是整包装的 9.9.9（无模块戳）→ 前三例都是无复用源的四模块尝试
  await expectFallback("sha256 不符", prefix8, rel8, [req(entryOf(rel8.manifest, "app"))], /模块 app SHA-256 不符/);
  await expectFallback(
    "下载失败（非 404）",
    prefix8,
    rel9,
    ["app", "node"].map((name) => req(entryOf(rel9.manifest, name))),
    /模块 node 下载失败/,
  );
  await expectFallback(
    "解压失败",
    prefix8,
    rel10,
    ["app", "node", "pi-core"].map((name) => req(entryOf(rel10.manifest, name))),
    /模块 pi-core 解压失败/,
  );
  await expectFallback(
    "空包（解压出零个文件）",
    prefix8,
    rel12,
    ["app", "node", "pi-core"].map((name) => req(entryOf(rel12.manifest, name))),
    /模块 pi-core 解压后没有文件/,
  );
  // 复用失配 + 重下也失败：复用源是 prefix7 里冒充 081 的 payload-9.9.0/（带模块戳）；把它的
  // node.exe 改长 → 复用校验不过 → 降级重下 → 条目指向已清掉的旧 release → 404 → 回落
  fs.appendFileSync(path.join(byExe, "node.exe"), "// 本地被改\n");
  await expectFallback(
    "复用失配且重下 404",
    prefix7,
    rel11,
    ["app", "node"].map((name) => req(entryOf(rel11.manifest, name))),
    /本地 node 与模块戳不符.*重新下载[\s\S]*模块 node 资产缺失/,
  );

  console.log("\n⑳ 纯函数门禁：manifest 解析 / 复用前校验（不联网）");
  const lib = require(path.join(NPM_DIR, "bin", "lib.js"));
  const entry = (patch) => ({
    name: "app",
    version: "9.9.3",
    tag: "v9.9.3",
    asset: "app-9.9.3-win32-x64.zip",
    sha256: "a".repeat(64),
    bytes: 1,
    tree: "b".repeat(64),
    ...patch,
  });
  const four = (...modules) => JSON.stringify({ format: 1, version: "9.9.3", modules });
  const others = ["node", "pi-core", "exts"].map((name) =>
    entry({ name, asset: `${name}-1.0.0-win32-x64.zip` }),
  );
  // [说明, 文本, 传给 parseManifest 的 version]
  const badManifests = [
    ["不是 JSON", "{"],
    ["顶层是数组", "[]"],
    ["format 2", JSON.stringify({ format: 2, version: "9.9.3", modules: [entry({}), ...others] })],
    ["缺 format", JSON.stringify({ version: "9.9.3", modules: [entry({}), ...others] })],
    ["缺 modules", JSON.stringify({ format: 1, version: "9.9.3" })],
    ["modules 非数组", JSON.stringify({ format: 1, version: "9.9.3", modules: {} })],
    ["只有三个模块", four(entry({}), others[0], others[1])],
    ["多一个未知模块", four(entry({}), ...others, entry({ name: "extra" }))],
    ["模块重名", four(entry({}), ...others, entry({ name: "app", sha256: "c".repeat(64) }))],
    ["条目不是对象", four(null, ...others)],
    ["tag 缺 v", four(entry({ tag: "9.9.3" }), ...others)],
    ["tag 带预发布后缀", four(entry({ tag: "v9.9.3-rc1" }), ...others)],
    ["tag 夹路径", four(entry({ tag: "v9.9.3/../x" }), ...others)],
    ["asset 夹路径", four(entry({ asset: "../app.zip" }), ...others)],
    ["asset 不是 zip", four(entry({ asset: "app-9.9.3-win32-x64.exe" }), ...others)],
    ["sha256 少一位", four(entry({ sha256: "a".repeat(63) }), ...others)],
    ["sha256 非十六进制", four(entry({ sha256: "g".repeat(64) }), ...others)],
    ["缺 sha256", four(entry({ sha256: undefined }), ...others)],
    ["版本不符", four(entry({}), ...others), "9.9.4"],
  ];
  const letThrough = badManifests.filter(([label, text, version]) => {
    try {
      lib.parseManifest(text, version ?? null);
      return true;
    } catch {
      return false;
    }
  });
  check(
    `不合规 manifest 一律拒绝（${badManifests.length} 例）`,
    letThrough.length === 0,
    `放行了：${letThrough.map((c) => c[0]).join("、")}`,
  );
  const parsed = lib.parseManifest(four(others[2], others[0], entry({}), others[1]), "9.9.3");
  check(
    "合规 manifest：保持 manifest 顺序、sha256 归一小写、tree 不取",
    JSON.stringify(parsed.modules.map((m) => m.name)) === JSON.stringify(["exts", "node", "app", "pi-core"]) &&
      lib.parseManifest(four(entry({ sha256: "A".repeat(64) }), ...others)).modules[0].sha256 ===
        "a".repeat(64) &&
      !("tree" in parsed.modules[0]),
  );

  const vf = path.join(WORK, "verify");
  fs.mkdirSync(path.join(vf, "d"), { recursive: true });
  fs.writeFileSync(path.join(vf, "a.txt"), "abc");
  fs.writeFileSync(path.join(vf, "d", "b.txt"), "bcdef");
  const ok = lib.verifyModuleFiles(vf, [["d/b.txt", 5], ["a.txt", 3], ["a.txt", 3]]);
  check(
    "清单吻合 → 规范化清单（排序 + 去重）",
    JSON.stringify(ok.files) === JSON.stringify([["a.txt", 3], ["d/b.txt", 5]]),
  );
  const badLists = [
    ["清单缺失", null],
    ["清单为空", []],
    ["条目不是二元组", [["a.txt"]]],
    ["字节数是字符串", [["a.txt", "3"]]],
    ["字节数不符", [["a.txt", 4]]],
    ["文件缺失", [["missing.txt", 1]]],
    ["目录当文件", [["d", 0]]],
    ["越界 ../", [["../verify/a.txt", 3]]],
    ["绝对路径", [["/a.txt", 3]]],
    ["盘符", [["C:/a.txt", 3]]],
    ["反斜杠", [["d\\b.txt", 5]]],
  ];
  const passed = badLists.filter(([label, files]) => {
    const result = lib.verifyModuleFiles(vf, files);
    return result.files !== undefined || !result.why;
  });
  check(
    `失配 / 不合规清单一律不过（${badLists.length} 例）`,
    passed.length === 0,
    `放行了：${passed.map((c) => c[0]).join("、")}`,
  );
  const stampPath = path.join(vf, ".payload-modules.json");
  fs.writeFileSync(stampPath, "[]");
  const emptyArray = lib.readModulesStamp(vf);
  fs.writeFileSync(stampPath, "not json");
  const garbage = lib.readModulesStamp(vf);
  check(
    "模块戳读不出 / 顶层不是对象 → null",
    lib.readModulesStamp(rel1.tree) === null && emptyArray === null && garbage === null,
  );
  check(
    "载荷文件清单与测试侧独立实现一致",
    sameList(lib.listPayloadFiles(rel1.tree), listFiles(rel1.tree)),
  );

  console.log("\n㉒ keep-alive 复用死亡回归：同步阻塞后复用连接已被断开（服务端注入式断连）");
  // 组件式通道每个模块下完要 spawnSync 解压（真实 pi-core 约 1.9 万文件，阻塞数十秒），客户端
  // 处理不了服务端的空闲关闭，下一个请求会抓到那根已断的连接 → ECONNRESET（reusedSocket）。
  // 不可用 keepAliveTimeout 竞态构造：服务端空闲超时会变成响应头 Keep-Alive: timeout=N 广播，
  // Node 19+ 客户端会 honor 它、把空闲池化 socket 提前 N-1s 自关（实测 2000→响应后1s 自关、
  // 1000→立即关），连接死亡时机分裂为「服务端空闲 FIN / 客户端 hint 自关 / 复用窗口」三方赛
  // 跑，runner 与本地谁赢不可控（runner 矩阵实测新连接=2 且零错误静默换新）。改为注入式：
  // kaSrv keepAliveTimeout=0（不广播 hint、不空闲断连，socket 全程存活、复用必发生），收到
  // 第2个请求时直接断连不响应 → 客户端 ECONNRESET+reusedSocket 全平台确定，重试请求照常服务。
  let kaSeen = 0;
  const kaSrv = http.createServer((req, res) => {
    kaSeen += 1;
    if (kaSeen === 2) {
      // 第2个请求（复用连接上）：直接断连不响应；稍候 50ms 确保客户端写入已完成
      setTimeout(() => req.socket.destroy(), 50);
      return;
    }
    res.end(fs.readFileSync(path.join(modSite, decodeURIComponent(req.url.split("?")[0]))));
  });
  kaSrv.keepAliveTimeout = 0;
  await new Promise((resolve, reject) => {
    kaSrv.listen(0, "127.0.0.1", resolve);
    kaSrv.on("error", reject);
  });
  const kaBase = `http://127.0.0.1:${kaSrv.address().port}`;
  const kaDir = path.join(WORK, "keepalive");
  fs.mkdirSync(kaDir, { recursive: true });
  const kaScript = [
    "const lib = require(process.argv[1]);",
    "(async () => {",
    "  await lib.downloadToFile(process.argv[2], process.argv[3]);",
    "  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 3000);",
    '  await lib.downloadToFile(process.argv[2], process.argv[3] + ".2");',
    '  console.log("KA-OK");',
    '})().catch((err) => console.log("KA-FAIL " + err.code));',
  ].join("\n");
  r = await nodeRun(
    "-e",
    [
      kaScript,
      path.join(NPM_DIR, "bin", "lib.js"),
      `${kaBase}/v${MOD_V1}/manifest.json`,
      path.join(kaDir, "m.json"),
    ],
    { ...modEnv, PI_FLASH_MIRROR: kaBase },
  );
  kaSrv.close();
  check("阻塞后第二个请求仍成功", r.stdout.includes("KA-OK"), `${r.stdout}${r.stderr}`);
  check("确实先撞上复用死亡再重连（日志可见）", r.stderr.includes("重连重试"), r.stderr);
  check(
    "两次拿到的内容一致",
    sha256File(path.join(kaDir, "m.json")) === sha256File(path.join(kaDir, "m.json.2")),
  );

  console.log(`\n㉓ manifest 404 → 回落整包（迁移期老版本，§8）`);
  const rel13 = nextRelease(MOD_V13, rel5);
  fs.rmSync(path.join(modSite, `v${MOD_V13}`, "manifest.json")); // 整包 + sidecar 保留
  fs.writeFileSync(path.join(pay7, ".payload-version"), `${FAKE_081}\n`);
  setLatest(MOD_V13);
  modLog.length = 0;
  r = await nodeRun(fetcherOf(prefix7), [], modEnv);
  const full13 = `pi-flash-${MOD_V13}-win32-x64.zip`;
  check(`补齐成功（载荷 = ${MOD_V13}）`, r.status === 0 && stampOf(prefix7) === MOD_V13, r.stderr);
  check(
    "请求序列 = manifest（404）+ 整包 + sidecar：零模块 zip",
    modLog.join("\n") ===
      [`/v${MOD_V13}/manifest.json`, `/v${MOD_V13}/${full13}`, `/v${MOD_V13}/${full13}.sha256`].join("\n"),
    modLog.join(" "),
  );
  check(
    "日志标明无 manifest 并回落",
    /无 manifest\.json，回落整包/.test(r.stderr),
    (r.stderr || "").split(/\r?\n/).filter((line) => /manifest|回落/.test(line)).join(" | "),
  );
  check(
    "载荷树 = 整包内容",
    sameList(payloadFiles(pay7), listFiles(rel13.tree)) &&
      sameDigest(treeDigest(pay7, payloadFiles(pay7)), treeDigest(rel13.tree)),
  );
  check("整包通道不写模块戳", modulesOf(pay7) === null);

  siteSrv.close();
  badSrv.close();
  apiSrv.close();
  modSrv.close();
  if (!KEEP) fs.rmSync(WORK, { recursive: true, force: true });

  console.log(
    failures === 0
      ? "\n全部通过 ✓"
      : `\n✗ ${failures} 项失败${KEEP ? `（工作目录保留：${WORK}）` : ""}`,
  );
  process.exit(failures === 0 ? 0 : 1);
}

main().catch((error) => {
  console.error(`✗ 异常：${error.stack || error}`);
  process.exit(1);
});
