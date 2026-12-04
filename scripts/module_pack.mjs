#!/usr/bin/env node
// 模块化载荷·发版侧（080-模块化载荷更新 §9）：把 dist/pi-flash 组装树切成
// app / node / pi-core / exts 四个模块 zip，生成 manifest.json，并出 SHA256SUMS
// 与 ship 前置校验。release.sh 第 6 步 / ship.sh 调用；实现分歧以规范为准。
//
//   pack      拆包 + 压缩（内容寻址缓存）+ manifest.json（跨 release 引用 + 守卫）
//   sums      SHA256SUMS + 整包 sidecar
//   retag     --upload a,b：把模块改为 tag=本版（ship 探到被引用的旧资产不在位时的处置）
//   preflight ship 前置校验：本地资产对 manifest/SHA256SUMS、被引用旧资产在位；
//             stdout 逐行输出待上传的模块 zip（机器读），人读日志走 stderr
//
// 公共参数（默认值 = 仓库根下的标准发版现场；测试/演练用 --tree/--out/--cache 改道）：
//   --tree <dir>         组装树（默认 dist/pi-flash）
//   --out <dir>          资产输出目录（默认 dist）
//   --cache <dir>        内容寻址缓存（默认 <out>/module-cache，可随时删、自愈重压）
//   --version <x.y.z>    PF 版本（默认读 crates/app/Cargo.toml）
//   --node-version <v>   node 模块版本（默认取运行本脚本的 node）
//   --repo <owner/name>  GitHub 仓（默认从 origin 解析）
//   --prev-tag <v>       上一版 tag（默认取最高的其它语义化 tag）
//   --prev-manifest <f>  上一版 manifest 离线样本；`-` = 明确无上一版（首个模块化版本口径）
//   --prev-release <f>   `gh api repos/<slug>/releases/tags/<tag>` 的离线样本（资产体积表）
//   --max-total-mb <n>   Σ 上限（默认 250，仅测试用）
//
// 环境变量：PF_7Z 指定 7-Zip 路径；PF_MODULE_DRIFT_OK=node,pi-core 显式放行漂移守卫。
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";
import zlib from "node:zlib";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const NAME_CHECK = path.join(ROOT, "scripts", "zip_name_check.mjs");
const MODULES = ["app", "node", "pi-core", "exts"];
// 版本随 PF 走的模块（资产名用 PF 版本）；node / pi-core 用组件自身版本
const PF_VERSIONED = ["app", "exts"];
const PLATFORM = "win32-x64";
const MAX_TOTAL_MB = 250; // §9.4：Σ(整包 + 模块 zip + manifest) 绝对上限
const SEMVER = /^v?\d+\.\d+\.\d+/;
// 哈希 worker 的身份标记：本文件被当 worker 起起来时，workerData 里带这个键就只做哈希
const HASH_ROLE = "pf-module-pack-hash";

// --- 基础设施 -----------------------------------------------------------------

let logSink = console.log;
const log = (msg) => logSink(`    ${msg}`);
const warn = (msg) => logSink(`    ⚠ ${msg}`);
function fail(msg) {
  console.error(`✗ ${msg}`);
  process.exit(1);
}
const now = () => performance.now();
const fmtSec = (ms) => `${(ms / 1000).toFixed(1)}s`;
const fmtMB = (bytes) => `${(bytes / 1024 / 1024).toFixed(1)}MB`;
const short = (hex) => (hex || "").slice(0, 12);
const utf8Order = (a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b));
const isDir = (p) => {
  try {
    return fs.statSync(p).isDirectory();
  } catch {
    return false;
  }
};

function parseArgs(argv) {
  const cmd = argv[0] && !argv[0].startsWith("--") ? argv.shift() : "";
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const m = /^--([a-z-]+)(?:=(.*))?$/.exec(argv[i]);
    if (!m) fail(`无法识别的参数：${argv[i]}`);
    opts[m[1]] =
      m[2] !== undefined
        ? m[2]
        : argv[i + 1] !== undefined && !argv[i + 1].startsWith("--")
          ? argv[++i]
          : true;
  }
  return { cmd, opts };
}

function argStr(opts, key) {
  const v = opts[key];
  if (v !== undefined && typeof v !== "string") fail(`--${key} 缺少取值`);
  return v || "";
}

function cargoVersion() {
  const toml = fs.readFileSync(path.join(ROOT, "crates/app/Cargo.toml"), "utf8");
  return /^version\s*=\s*"([^"]+)"/m.exec(toml)?.[1] || "";
}

// 版本段要进资产文件名：先卡字符集，路径分隔符 / ".." 混不进来
function cleanVersion(label, raw) {
  const v = String(raw).trim().replace(/^v/, "");
  if (!/^\d+\.\d+\.\d+[0-9A-Za-z.+-]*$/.test(v)) {
    fail(`${label} 版本号异常：${JSON.stringify(String(raw))}`);
  }
  return v;
}

function resolveOpts(opts) {
  const str = (key) => argStr(opts, key);
  const out = path.resolve(str("out") || path.join(ROOT, "dist"));
  const version = cleanVersion("PF", str("version") || cargoVersion());
  return {
    out,
    cache: path.resolve(str("cache") || path.join(out, "module-cache")),
    tree: path.resolve(str("tree") || path.join(out, "pi-flash")),
    version,
    nodeVersion: cleanVersion("node", str("node-version") || process.version),
    fullZip: `pi-flash-${version}-${PLATFORM}.zip`,
    maxTotalMb: str("max-total-mb") ? Number(str("max-total-mb")) : MAX_TOTAL_MB,
  };
}

// 读文件：Defender 对刚落盘文件的瞬时锁（release.sh 烟测同款实录）→ 歇 200ms 重试
function readWithRetry(p, tries = 6) {
  for (let i = 1; ; i++) {
    try {
      return fs.readFileSync(p);
    } catch (err) {
      if (i >= tries || !["EBUSY", "EPERM", "EACCES"].includes(err.code)) throw err;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 200);
    }
  }
}

const sha256 = (buf) => createHash("sha256").update(buf).digest("hex");
const sha256File = (p) => sha256(readWithRetry(p));

// 落盘一律「临时名 + rename」：半截产物不会顶着正式名被下一次运行或 ship 当真
function put(p, buf) {
  const tmp = `${p}.tmp-${process.pid}`;
  fs.writeFileSync(tmp, buf);
  fs.renameSync(tmp, p);
}

// --- 组装树：扫描 / 哈希 / 拆分 --------------------------------------------------

// 模块归属（§9.1）：node.exe → node；vendor/pi/** → pi-core；extensions/** → exts；
// 其余（载荷根散件）一律归 app——app 是兜底，四份并集恒等于组装树全集。
function moduleOf(rel) {
  if (rel === "node.exe") return "node";
  if (rel.startsWith("vendor/pi/")) return "pi-core";
  if (rel.startsWith("extensions/")) return "exts";
  return "app";
}

function scanTree(treeDir) {
  const files = new Map();
  const dirs = new Set();
  const visit = (rel) => {
    const abs = rel ? path.join(treeDir, rel) : treeDir;
    for (const d of fs.readdirSync(abs, { withFileTypes: true })) {
      const r = rel ? `${rel}/${d.name}` : d.name;
      // 符号链接 / junction 按 target 类型归类（cp -r 进包的已是真实文件，此处只是不漏）
      const isDirectory =
        d.isDirectory() || (!d.isFile() && fs.statSync(path.join(abs, d.name)).isDirectory());
      if (isDirectory) {
        dirs.add(r);
        visit(r);
      } else {
        files.set(r, null);
      }
    }
  };
  visit("");
  return { treeDir, files, dirs };
}

function hashTree(tree) {
  for (const rel of [...tree.files.keys()].sort(utf8Order)) {
    const buf = readWithRetry(path.join(tree.treeDir, rel));
    tree.files.set(rel, { size: buf.length, sha256: sha256(buf), crc32: zlib.crc32(buf) });
  }
}

// 哈希是等待型的，不是算力型的：组装树是刚拷出来的新文件，杀软对每个文件的首次打开
// 都要同步扫一遍（T1 实测：冷文件单次读 ~20ms、读过一遍 0.2ms；1.9 万文件串行 = 3.5
// 分钟，首压实测哈希 211s vs 重跑 4.5s）。开一组 worker 各自同步读自己那一份，把等待
// 摊平——发版日组装树永远是冷的，这一步省不掉。
async function hashTreeParallel(tree, concurrency = Math.min(16, os.availableParallelism() || 4)) {
  const rels = [...tree.files.keys()].sort(utf8Order);
  const jobs = [];
  for (let i = 0; i < concurrency; i++) {
    const mine = rels.filter((_, j) => j % concurrency === i);
    if (mine.length) {
      jobs.push(
        hashWorker(tree.treeDir, mine).then((rows) => {
          mine.forEach((rel, k) => tree.files.set(rel, rows[k]));
        }),
      );
    }
  }
  await Promise.all(jobs);
}

function hashWorker(treeDir, rels) {
  return new Promise((resolve, reject) => {
    const w = new Worker(fileURLToPath(import.meta.url), {
      workerData: { [HASH_ROLE]: { treeDir, rels } },
    });
    w.once("message", resolve);
    w.once("error", reject);
  });
}

if (!isMainThread && workerData?.[HASH_ROLE]) {
  const { treeDir, rels } = workerData[HASH_ROLE];
  parentPort.postMessage(
    rels.map((rel) => {
      const buf = readWithRetry(path.join(treeDir, rel));
      return { size: buf.length, sha256: sha256(buf), crc32: zlib.crc32(buf) };
    }),
  );
}

// 模块 key（§9.2）= sha256(按路径排序的 [文件 sha256, 相对路径] 行流)。只含文件内容与
// 路径——mtime / 压缩器 / 压缩时刻都不进 key：树没变 key 就不变，缓存删了重压也不会
// 被误判成「变更」。
function treeKey(mod) {
  const h = createHash("sha256");
  for (const rel of [...mod.files.keys()].sort(utf8Order)) {
    h.update(`${mod.files.get(rel).sha256}  ${rel}\n`);
  }
  return h.digest("hex");
}

// 拆四份 + 并集校验（§9.1，硬失败）+ 每模块的压缩根。
function partition(tree) {
  const mods = new Map(
    MODULES.map((name) => [name, { name, files: new Map(), dirs: new Set(), roots: [] }]),
  );
  const under = new Map(); // 目录 → 其下挂了哪些模块（空目录按路径规则算）
  const withFiles = new Set(); // 其下有文件的目录
  const up = (dir, fn) => {
    for (let d = dir; ; ) {
      fn(d);
      const i = d.lastIndexOf("/");
      if (i < 0) break;
      d = d.slice(0, i);
    }
  };
  for (const [rel, info] of tree.files) {
    const m = moduleOf(rel);
    mods.get(m).files.set(rel, info);
    const i = rel.lastIndexOf("/");
    if (i >= 0) {
      const dir = rel.slice(0, i);
      up(dir, (d) => {
        if (!under.has(d)) under.set(d, new Set());
        under.get(d).add(m);
        withFiles.add(d);
      });
    }
  }
  for (const d of tree.dirs) {
    if (withFiles.has(d)) continue;
    up(d, (x) => {
      if (!under.has(x)) under.set(x, new Set());
      under.get(x).add(moduleOf(`${d}/x`));
    });
  }

  // 并集校验：逐文件恰好一份 + 条数对账。归属是全函数、按构造必对，这里独立复核——
  // 规范把「漏条目即失败」定为硬纪律，不靠「应该不会」。
  const union = new Set();
  let total = 0;
  for (const mod of mods.values()) {
    total += mod.files.size;
    for (const rel of mod.files.keys()) {
      if (union.has(rel)) fail(`并集校验失败：${rel} 落进两份模块`);
      union.add(rel);
    }
  }
  if (total !== tree.files.size || union.size !== tree.files.size) {
    fail(`并集校验失败：四份并集 ${union.size} 条 ≠ 组装树全集 ${tree.files.size} 条`);
  }

  // 压缩根 = 「子树整棵只属本模块、且父目录不满足」的最浅路径。祖先目录（如混合目录
  // vendor/ 下只切 vendor/pi）可以不出现、出现也算合法目录条目，对账时放行。
  const parentOf = (p) => {
    const i = p.lastIndexOf("/");
    return i < 0 ? "" : p.slice(0, i);
  };
  for (const mod of mods.values()) {
    const only = (d) => under.get(d)?.size === 1 && under.get(d).has(mod.name);
    const isRoot = (p) => parentOf(p) === "" || !only(parentOf(p));
    for (const rel of mod.files.keys()) if (isRoot(rel)) mod.roots.push(rel);
    for (const d of tree.dirs) {
      if (!only(d)) continue;
      mod.dirs.add(d);
      if (isRoot(d)) mod.roots.push(d);
    }
    for (const r of mod.roots) {
      if (parentOf(r)) up(parentOf(r), (d) => mod.dirs.add(d));
    }
    mod.roots.sort(utf8Order);
  }
  return mods;
}

// --- zip：中央目录解析 + 对账 ------------------------------------------------------

// 只认经典 EOCD（条目 < 65535、32 位偏移）：最大的模块 pi-core ≈ 2 万条，离 zip64
// 阈值还远（同 zip_name_check.mjs）；触线时这里直接失败，届时再扩。
function readZip(zipPath) {
  const buf = readWithRetry(zipPath);
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50 && i + 22 + buf.readUInt16LE(i + 20) === buf.length) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error(`不是 zip 或 EOCD 损坏：${zipPath}`);
  const count = buf.readUInt16LE(eocd + 10);
  let p = buf.readUInt32LE(eocd + 16);
  if (count === 0xffff || p === 0xffffffff) throw new Error(`zip64 归档不在支持范围：${zipPath}`);
  const utf8 = new TextDecoder("utf-8", { fatal: true });
  const entries = [];
  for (let i = 0; i < count; i++) {
    if (buf.readUInt32LE(p) !== 0x02014b50) throw new Error(`中央目录损坏（偏移 ${p}）：${zipPath}`);
    const flags = buf.readUInt16LE(p + 8);
    const nameLen = buf.readUInt16LE(p + 28);
    const extraLen = buf.readUInt16LE(p + 30);
    const cmtLen = buf.readUInt16LE(p + 32);
    const raw = buf.subarray(p + 46, p + 46 + nameLen);
    let name;
    if (flags & 0x800) name = utf8.decode(raw);
    else if (raw.every((b) => b < 0x80)) name = raw.toString("latin1");
    else throw new Error(`条目名非 ASCII 却未置 EFS 标志：${raw.toString("latin1")}`);
    entries.push({
      name,
      dir: name.endsWith("/"),
      efs: !!(flags & 0x800),
      crc32: buf.readUInt32LE(p + 16),
      size: buf.readUInt32LE(p + 24),
    });
    p += 46 + nameLen + extraLen + cmtLen;
  }
  return { buf, entries };
}

// 模块 zip 对账——「发布的字节 = 测过的字节」的机器证明：条目集必须恰为该模块的文件集，
// 逐条字节数 + CRC-32 与组装树一致；多一条、少一条、错一个字节都失败（调用方决定是
// 重压还是中止）。
function verifyModuleZip(zipPath, mod) {
  const { buf, entries } = readZip(zipPath);
  const seen = new Set();
  for (const e of entries) {
    const p = e.dir ? e.name.slice(0, -1) : e.name;
    if (p === "" || p.includes("\\") || /^[A-Za-z]:/.test(p) || p.split("/").some((s) => !s || s === "..")) {
      throw new Error(`条目名异常：${JSON.stringify(e.name)}（应为载荷根相对路径、/ 分隔、无包装目录）`);
    }
    if (e.dir) {
      if (!mod.dirs.has(p)) throw new Error(`多出目录条目：${e.name}`);
      continue;
    }
    const info = mod.files.get(p);
    if (!info) throw new Error(`多出条目：${p}`);
    if (info.size !== e.size || info.crc32 !== e.crc32) throw new Error(`条目与组装树不一致：${p}`);
    seen.add(p);
  }
  for (const p of mod.files.keys()) if (!seen.has(p)) throw new Error(`缺条目：${p}`);
  return { buf, sha256: sha256(buf), bytes: buf.length };
}

// 压缩器择优，纪律与 release.sh 第 6 步整包一致：① System32 bsdtar（必带
// --options zip:hdrcharset=UTF-8——0.5.0 实录：libarchive 在 Windows 默认按本机 ACP
// 写名且不置 EFS，解压端落盘乱码名）→ ② 7-Zip → ③ Compress-Archive 兜底。
function findTools() {
  const exists = (p) => !!p && fs.existsSync(p);
  let tar = process.env.SystemRoot ? path.join(process.env.SystemRoot, "System32", "tar.exe") : "";
  if (!exists(tar)) tar = "C:\\Windows\\System32\\tar.exe";
  let seven = exists(process.env.PF_7Z) ? process.env.PF_7Z : "";
  if (!seven) {
    for (const dir of (process.env.PATH || "").split(path.delimiter)) {
      seven = ["7z.exe", "7z"].map((n) => path.join(dir, n)).find(exists) || "";
      if (seven) break;
    }
  }
  if (!seven) {
    seven =
      [
        "D:\\softwares\\7-Zip\\7z.exe",
        "C:\\Program Files\\7-Zip\\7z.exe",
        "C:\\Program Files (x86)\\7-Zip\\7z.exe",
      ].find(exists) || "";
  }
  return { tar: exists(tar) ? tar : "", seven };
}

// 从组装树直接切（cwd = 组装树，入参 = 该模块的压缩根）：条目名即载荷根相对路径、
// 无 pi-flash/ 包装目录（§3），字节与烟测对象同源，不经暂存拷贝。
function compressModule(mod, tree, outZip) {
  const tools = findTools();
  const opts = { cwd: tree.treeDir, encoding: "utf8", windowsHide: true };
  const why = (r) =>
    `${r.stderr || r.stdout || r.error?.message || `退出码 ${r.status}`}`.trim().split(/\r?\n/).at(-1);
  if (tools.tar) {
    const r = spawnSync(
      tools.tar,
      ["-a", "--options", "zip:hdrcharset=UTF-8", "-cf", outZip, ...mod.roots],
      opts,
    );
    if (r.status === 0) return "bsdtar";
    fs.rmSync(outZip, { force: true }); // 半截产物绝不留给下一档追加成混合包
    warn(`bsdtar 压 ${mod.name} 失败（${why(r)}），回落 7-Zip`);
  }
  if (tools.seven) {
    const r = spawnSync(
      tools.seven,
      ["a", "-tzip", "-y", "-mx=9", "-bso0", "-bsp0", outZip, ...mod.roots],
      opts,
    );
    if (r.status === 0) return "7z";
    fs.rmSync(outZip, { force: true });
    warn(`7-Zip 压 ${mod.name} 失败（${why(r)}），回落 Compress-Archive`);
  }
  // Compress-Archive 不认 cwd、按通配符所在目录展平：把模块文件按载荷相对路径摆进
  // 暂存目录再压 <stage>\*，条目才落在载荷根
  const stage = path.join(path.dirname(outZip), `.module-stage-${process.pid}`);
  fs.rmSync(stage, { recursive: true, force: true });
  try {
    for (const rel of mod.files.keys()) {
      fs.mkdirSync(path.dirname(path.join(stage, rel)), { recursive: true });
      fs.copyFileSync(path.join(tree.treeDir, rel), path.join(stage, rel));
    }
    const r = spawnSync(
      "powershell.exe",
      [
        "-NoProfile",
        "-Command",
        `Compress-Archive -Path '${stage}\\*' -DestinationPath '${outZip}' -Force`,
      ],
      opts,
    );
    if (r.status === 0) return "Compress-Archive";
    fs.rmSync(outZip, { force: true });
    throw new Error(`三档压缩器均不可用（Compress-Archive：${why(r)}）`);
  } finally {
    fs.rmSync(stage, { recursive: true, force: true });
  }
}

// 每个模块 zip 过条目名编码门禁：与整包同一支脚本，--module 模式另查条目不越界
function nameCheck(zipPath, moduleName) {
  const r = spawnSync(process.execPath, [NAME_CHECK, zipPath, `--module=${moduleName}`], {
    encoding: "utf8",
  });
  if (r.status !== 0) fail(`${moduleName} 模块 zip 未过条目名编码门禁：${(r.stderr || "").trim()}`);
  process.stdout.write(r.stdout);
}

// --- manifest --------------------------------------------------------------------

const assetName = (name, version) => `${name}-${version}-${PLATFORM}.zip`;

// manifest 条目形状校验：上版条目要跨 release 引用（tag/asset/sha256/bytes 原样沿用到
// 新 manifest），坏条目不能混进去——按「已变更」处理并告警。
function validEntry(m) {
  return (
    !!m &&
    MODULES.includes(m.name) &&
    typeof m.version === "string" &&
    SEMVER.test(m.version) &&
    typeof m.tag === "string" &&
    /^v\d+\.\d+\.\d+$/.test(m.tag) &&
    typeof m.asset === "string" &&
    /^[A-Za-z0-9._-]+$/.test(m.asset) &&
    typeof m.sha256 === "string" &&
    /^[a-f0-9]{64}$/.test(m.sha256) &&
    Number.isSafeInteger(m.bytes) &&
    m.bytes > 0
  );
}

// 解析 manifest（format 须为 1）。调用方决定解析失败是中止（本地 / 显式给的样本）还是
// 降级（gh 拉回的上一版）；条目不合规只告警丢弃。
function parseManifest(text, label) {
  let raw;
  try {
    raw = JSON.parse(text);
  } catch (err) {
    throw new Error(`${label}不是合法 JSON：${err.message}`);
  }
  if (raw?.format !== 1 || !Array.isArray(raw.modules)) {
    throw new Error(`${label}格式不识别（format 须为 1 且带 modules 数组）`);
  }
  const modules = [];
  for (const m of raw.modules) {
    if (!validEntry(m)) {
      warn(`${label}条目不合规，按已变更处理：${JSON.stringify(m)}`);
      continue;
    }
    if (modules.some((x) => x.name === m.name)) throw new Error(`${label}模块重复：${m.name}`);
    modules.push({
      name: m.name,
      version: m.version,
      tag: m.tag,
      asset: m.asset,
      sha256: m.sha256,
      bytes: m.bytes,
      tree: typeof m.tree === "string" && /^[a-f0-9]{64}$/.test(m.tree) ? m.tree : "",
    });
  }
  return { format: 1, version: String(raw.version ?? ""), modules };
}

function gh(args) {
  const r = spawnSync("gh", args, { encoding: "utf8", maxBuffer: 64 << 20 });
  const ok = r.status === 0;
  return {
    ok,
    text: r.stdout || "",
    why: ok
      ? ""
      : `${r.stderr || r.error?.message || `退出码 ${r.status}`}`.trim().split(/\r?\n/).at(-1),
  };
}

function gitOut(args) {
  const r = spawnSync("git", args, { cwd: ROOT, encoding: "utf8" });
  return r.status === 0 ? r.stdout.trim() : "";
}

function repoSlug() {
  // owner/repo.git 从任意 origin 形式提取（https / scp 别名 / ssh URL 都认，同 ship.sh）
  const m = /([^/:]+)\/([^/:]+?)(?:\.git)?\/?$/.exec(gitOut(["remote", "get-url", "origin"]));
  return m ? `${m[1]}/${m[2]}` : "";
}

// 上一版 = 最高的其它语义化 tag（非语义化 tag 如 v57-* 不算）
function latestPrevTag(version) {
  return (
    gitOut(["tag", "--sort=-v:refname"])
      .split(/\r?\n/)
      .find((t) => /^v\d+\.\d+\.\d+$/.test(t) && t !== `v${version}`) || ""
  );
}

// 上一版 manifest + 资产体积表。任一环取不到都降级为「无上一版」——首个模块化版本口径：
// 全条目 tag=本版、跳过跨 release 引用与漂移守卫。与体积守卫的离线降级同一纪律：不阻塞
// 打包，但降级必须出声。离线样本（--prev-manifest / --prev-release）解析失败是硬失败：
// 显式给的东西坏了不该被静默吞掉。
function loadPrev(opts, o) {
  const str = (key) => argStr(opts, key);
  const none = (why, sizes = null, tag = "") => ({ manifest: null, sizes, tag, why });
  const sizesOf = (release) => new Map((release?.assets || []).map((a) => [a.name, a.size]));
  if (str("prev-manifest")) {
    if (str("prev-manifest") === "-") return none("指定无上一版 manifest");
    const manifest = parseManifest(
      fs.readFileSync(str("prev-manifest"), "utf8"),
      "上一版 manifest 样本",
    );
    let release = null;
    if (str("prev-release")) {
      try {
        release = JSON.parse(fs.readFileSync(str("prev-release"), "utf8"));
      } catch (err) {
        fail(`--prev-release 样本不是合法 JSON：${err.message}`);
      }
    }
    return { manifest, sizes: sizesOf(release), tag: String(release?.tag_name || ""), why: "" };
  }
  const slug = str("repo") || repoSlug();
  const prevTag = str("prev-tag") || latestPrevTag(o.version);
  if (!slug || !prevTag) return none("解析不出 owner/repo 或上一版 tag");
  const rel = gh(["api", `repos/${slug}/releases/tags/${prevTag}`]);
  if (!rel.ok) return none(`gh api 取不到 release ${prevTag}（${rel.why}）`);
  let release;
  try {
    release = JSON.parse(rel.text);
  } catch (err) {
    return none(`release ${prevTag} 响应不是 JSON（${err.message}）`);
  }
  const sizes = sizesOf(release);
  const asset = (release.assets || []).find((a) => a.name === "manifest.json");
  if (!asset) return none(`上一版 ${prevTag} 无 manifest.json 资产（迁移期首版）`, sizes, prevTag);
  const raw = gh([
    "api",
    `repos/${slug}/releases/assets/${asset.id}`,
    "-H",
    "Accept: application/octet-stream",
  ]);
  if (!raw.ok) return none(`下载上一版 manifest.json 失败（${raw.why}）`, sizes, prevTag);
  try {
    return { manifest: parseManifest(raw.text, "上一版 manifest.json"), sizes, tag: prevTag, why: "" };
  } catch (err) {
    return none(err.message, sizes, prevTag);
  }
}

// 动态比（§9.4）：对 app zip 单独比（唯一每版必变项；node/pi-core/exts 由漂移守卫兜住）。
// 上版还没有 app 资产（迁移期首版）按整包比——老口径的保护不留空窗。
function dynamicGuard(prev, appBytes, fullBytes) {
  if (!prev.sizes) {
    warn("取不到上一版资产体积（离线或 gh 失效），跳过动态对比（Σ 上限已过）");
    return;
  }
  const prevApp = [...prev.sizes.keys()].find((n) =>
    /^app-\d+\.\d+\.\d+[0-9A-Za-z.+-]*-win32-x64\.zip$/.test(n),
  );
  const legacy = !prevApp && prev.tag;
  const [label, cur, was] = prevApp
    ? ["app zip", appBytes, prev.sizes.get(prevApp)]
    : [
        "整包（上版无 app 资产，迁移期口径）",
        fullBytes,
        legacy ? prev.sizes.get(`pi-flash-${prev.tag.slice(1)}-win32-x64.zip`) : 0,
      ];
  if (!cur || !was) {
    warn("取不到上一版可比资产体积，跳过动态对比（Σ 上限已过）");
    return;
  }
  // 整数 MB 口径与原 release.sh 守卫逐字一致（CUR_MB > PREV_MB × 18 / 10 + 1）
  const curMb = Math.trunc(cur / 1024 / 1024);
  const prevMb = Math.trunc(was / 1024 / 1024);
  const limitMb = Math.trunc((prevMb * 18) / 10) + 1;
  if (curMb > limitMb) {
    fail(`${label}体积 ${curMb}MB > 上一版 ${prevMb}MB × 1.8 = ${limitMb}MB——打包现场混入异物，清完重跑`);
  }
  log(`${label}体积 ${fmtMB(cur)} / 上一版 ${fmtMB(was)}，正常`);
}

// --- pack -------------------------------------------------------------------------

async function cmdPack(o, opts) {
  const t0 = now();
  if (!isDir(o.tree)) fail(`组装树不存在：${o.tree}`);
  const tree = scanTree(o.tree);
  const tScan = now();
  await hashTreeParallel(tree);
  const tHash = now();
  const mods = partition(tree);

  for (const mod of mods.values()) {
    if (!mod.files.size) {
      fail(`模块 ${mod.name} 为空——四模块每版必有（manifest 固定四条），组装树缺对应路径`);
    }
    mod.key = treeKey(mod);
  }
  // 组件版本（§3 资产命名 <模块>-<自身版本>-win32-x64.zip）：app/exts 用 PF 版本；
  // node 用打进包的那支（release.sh 传 --node-version）；pi-core 用包内 vendor/pi/VERSION。
  const versions = {
    app: o.version,
    node: o.nodeVersion,
    "pi-core": cleanVersion(
      "pi-core",
      readWithRetry(path.join(o.tree, "vendor", "pi", "VERSION")).toString("utf8"),
    ),
    exts: o.version,
  };

  const prev = loadPrev(opts, o);
  const prevBy = new Map((prev.manifest?.modules || []).map((m) => [m.name, m]));
  if (prev.manifest) log(`上一版 manifest：${prev.tag || "离线样本"}（v${prev.manifest.version}）`);
  else warn(`取不到上一版 manifest（${prev.why}）→ 全部模块 tag=本版，跳过跨 release 引用与漂移守卫`);

  // 漂移守卫（§9.4）：node / pi-core 组件版本没变、树哈希却变了 = 同一组件版本要出两份
  // 不同字节。多半是打包现场混入异物（0.9.0 实录：vendor/pi/tmp-repro*.mjs 随包），硬失败；
  // 确属有意变更由所有者用 PF_MODULE_DRIFT_OK 显式放行。压缩前判，省掉必败的那几十秒。
  const driftOk = new Set(
    String(process.env.PF_MODULE_DRIFT_OK || "").split(",").map((s) => s.trim()),
  );
  for (const name of ["node", "pi-core"]) {
    const p = prevBy.get(name);
    const key = mods.get(name).key;
    if (!p?.tree || p.tree === key || p.version !== versions[name]) continue;
    if (driftOk.has(name)) {
      warn(`${name} 模块树哈希变了，已由 PF_MODULE_DRIFT_OK 放行（将以 tag=本版 重新上传）`);
      continue;
    }
    fail(
      `${name} 模块组件版本未变（${p.version}）但树哈希变了（上版 ${short(p.tree)} → 本版 ${short(key)}）——` +
        `同一组件版本不允许出两份不同字节（§9.4 漂移守卫）。\n` +
        `  排查 ${name === "node" ? "打进包的 node 是否被换过" : "dist/pi-flash/vendor/pi/ 是否混入异物"}；` +
        `确属有意变更：PF_MODULE_DRIFT_OK=${name} scripts/release.sh … 显式放行`,
    );
  }

  // 逐模块：缓存命中（key 同 = 字节同）→ 直接落 dist；未命中 → 压缩 → 对账 → 入缓存。
  fs.mkdirSync(o.out, { recursive: true });
  fs.mkdirSync(o.cache, { recursive: true });
  const local = new Map();
  let tZip = 0;
  let recompressed = 0;
  for (const mod of mods.values()) {
    const tz = now();
    const asset = assetName(mod.name, versions[mod.name]);
    const target = path.join(o.out, asset);
    const cached = path.join(o.cache, `${mod.key}.zip`);
    let info = null;
    let how = "缓存命中";
    if (fs.existsSync(cached)) {
      try {
        info = verifyModuleZip(cached, mod);
      } catch (err) {
        warn(`缓存条目对账不上，作废重压：${path.basename(cached)}（${err.message}）`);
        fs.rmSync(cached, { force: true });
      }
    }
    if (!info) {
      recompressed += 1;
      // bsdtar -a 按扩展名选格式：临时名必须以 .zip 结尾
      const tmpZip = `${target}.tmp-${process.pid}.zip`;
      const tool = compressModule(mod, tree, tmpZip);
      try {
        info = verifyModuleZip(tmpZip, mod);
      } catch (err) {
        fail(`${asset}（${tool} 产物）：${err.message}`);
      }
      fs.rmSync(tmpZip, { force: true });
      put(cached, info.buf);
      how = `${tool} 压缩`;
    }
    put(target, info.buf);
    nameCheck(target, mod.name);
    local.set(mod.name, { asset, sha256: info.sha256, bytes: info.bytes });
    tZip += now() - tz;
    const rawBytes = [...mod.files.values()].reduce((n, f) => n + f.size, 0);
    log(
      `${mod.name.padEnd(7)} ${String(mod.files.size).padStart(6)} 文件 ${fmtMB(rawBytes)} → ${asset} ${fmtMB(info.bytes)}（${how}，${fmtSec(now() - tz)}）key=${short(mod.key)}`,
    );
  }

  // manifest：树哈希与上版同 = 未变 → 条目原样沿用上版（tag 指回首发它的 release，ship
  // 不重传，§4）；否则 tag=本版，哈希取本地 zip。
  const modules = MODULES.map((name) => {
    const p = prevBy.get(name);
    if (p?.tree && p.tree === mods.get(name).key) return p;
    const l = local.get(name);
    return {
      name,
      version: versions[name],
      tag: `v${o.version}`,
      asset: l.asset,
      sha256: l.sha256,
      bytes: l.bytes,
      tree: mods.get(name).key,
    };
  });
  const text = `${JSON.stringify({ format: 1, version: o.version, modules }, null, 2)}\n`;

  // 总量守卫（§9.4）：Σ(整包 + 模块 zip + manifest) ≤ 250MB。整包此时已在 dist（release.sh
  // 第 6 步先压整包）；演练 / 测试现场没有整包就只计模块，出声说明。
  const fullBytes = fs.existsSync(path.join(o.out, o.fullZip))
    ? fs.statSync(path.join(o.out, o.fullZip)).size
    : 0;
  const sum =
    fullBytes + [...local.values()].reduce((n, l) => n + l.bytes, 0) + Buffer.byteLength(text);
  if (sum > o.maxTotalMb * 1024 * 1024) {
    fail(
      `资产总量 ${fmtMB(sum)} 超 Σ 上限 ${o.maxTotalMb}MB（整包 ${fmtMB(fullBytes)} + 四模块 zip + manifest）——打包现场混入异物，清完重跑`,
    );
  }
  log(
    `Σ(整包 + 模块 zip + manifest) = ${fmtMB(sum)} / 上限 ${o.maxTotalMb}MB` +
      (fullBytes ? "，正常" : `（${o.fullZip} 不在 ${o.out}，未计入）`),
  );
  dynamicGuard(prev, local.get("app").bytes, fullBytes);

  put(path.join(o.out, "manifest.json"), Buffer.from(text, "utf8"));
  for (const m of modules) {
    log(
      `${m.name.padEnd(7)} → ${m.tag}${m.tag === `v${o.version}` ? "" : "（引用上版资产，不重传）"}  ${m.asset}`,
    );
  }
  log(
    `[perf] 模块拆包 ${fmtSec(now() - t0)}：扫描 ${fmtSec(tScan - t0)} / 哈希 ${fmtSec(tHash - tScan)} / 压缩对账 ${fmtSec(tZip)}；重压 ${recompressed} 模块、缓存命中 ${MODULES.length - recompressed}`,
  );
}

// --- sums / retag -----------------------------------------------------------------

function readOutManifest(o) {
  const p = path.join(o.out, "manifest.json");
  if (!fs.existsSync(p)) fail(`缺 ${p}（先跑 scripts/release.sh）`);
  try {
    const manifest = parseManifest(fs.readFileSync(p, "utf8"), p);
    if (manifest.version !== o.version) {
      fail(`dist/manifest.json 是 ${manifest.version} 的，发版版本是 ${o.version}——上一轮残迹，先重跑 scripts/release.sh`);
    }
    return manifest;
  } catch (err) {
    fail(err.message);
  }
}

// SHA256SUMS = 整包 zip + manifest.json + 本版上传的模块 zip。未变模块不在本 release 的
// 资产里（ship 不重传），不列——列了就是「清单里有、资产里没有」的死行；它的哈希经
// manifest 引用上版，而 manifest.json 自身的哈希就在这份清单里（钉定点前移到 manifest）。
function cmdSums(o) {
  const manifest = readOutManifest(o);
  const full = path.join(o.out, o.fullZip);
  if (!fs.existsSync(full)) fail(`缺 ${full}（整包 zip 迁移期每版必发；先跑 scripts/release.sh）`);
  const lines = [`${sha256File(full)}  ${o.fullZip}`];
  fs.writeFileSync(path.join(o.out, `${o.fullZip}.sha256`), `${lines[0]}\n`);
  lines.push(`${sha256File(path.join(o.out, "manifest.json"))}  manifest.json`);
  for (const m of manifest.modules) {
    if (m.tag !== `v${manifest.version}`) continue;
    const p = path.join(o.out, m.asset);
    if (!fs.existsSync(p)) fail(`缺 dist/${m.asset}（manifest 标为本版上传；先跑 scripts/release.sh）`);
    lines.push(`${sha256File(p)}  ${m.asset}`);
  }
  fs.writeFileSync(path.join(o.out, "SHA256SUMS"), `${lines.join("\n")}\n`);
  log(`SHA256SUMS：${lines.map((l) => l.slice(66)).join("、")}`);
}

// 被引用的旧 release 资产不在位时的处置（§9.5）：把指定模块改为 tag=本版、按本地模块 zip
// 重取哈希。本地的四份模块 zip 由 pack 逐文件 CRC 对过组装树，拿来重传是同一批字节。
function cmdRetag(o, opts) {
  const manifest = readOutManifest(o);
  const want = argStr(opts, "upload")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (!want.length) fail("retag 需要 --upload <模块>[,<模块>…]（如 --upload=node,pi-core）");
  const cur = `v${manifest.version}`;
  for (const name of want) {
    const m = manifest.modules.find((x) => x.name === name);
    if (!m) fail(`manifest 里没有模块 ${name}`);
    if (m.tag === cur) continue;
    // 资产名按本版重算：app/exts 跟 PF 版本走；node/pi-core 组件版本没变，名字本来就不变
    const version = PF_VERSIONED.includes(name) ? manifest.version : m.version;
    const asset = assetName(name, version);
    const p = path.join(o.out, asset);
    if (!fs.existsSync(p)) {
      fail(`缺 dist/${asset}（${name} 改为本版上传需要本地的模块 zip；先跑 scripts/release.sh）`);
    }
    Object.assign(m, { version, tag: cur, asset, sha256: sha256File(p), bytes: fs.statSync(p).size });
    warn(`${name} 改为 tag=${cur} 上传：${asset}`);
  }
  put(
    path.join(o.out, "manifest.json"),
    Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`, "utf8"),
  );
}

// --- preflight --------------------------------------------------------------------

// sha256sum 行格式（兼容 `<hash>  file` 与 `<hash> *file`），同 npm 薄壳 parseHashFor
function parseSums(text) {
  const map = new Map();
  for (const line of text.split(/\r?\n/)) {
    const m = /^([a-fA-F0-9]{64})\s+\*?(.+)$/.exec(line.trim());
    if (m) map.set(m[2].trim().replace(/^\.\//, ""), m[1].toLowerCase());
  }
  return map;
}

// ship 前置校验，三件事全过才放行。任何一件不过都必须拦在推 tag 之前——tag 一推 CI 就
// 发薄壳、用户就能更新到半截 release：
//   ① 本版上传的模块 zip 在位，且与 manifest 的 sha256 / bytes 一致；
//   ② SHA256SUMS 恰为「整包 + manifest.json + 本版模块 zip」，逐个哈希吻合（防传坏 / 传错批次）；
//   ③ 被引用的旧 release 资产在位且字节数吻合（§9.5 的「HEAD 必须 200」：ship 本就要在线，
//      走 gh api 取资产表，比直连 HEAD 少一层「本机 github 间歇不通」的误判）。
function cmdPreflight(o, opts) {
  logSink = console.error; // stdout 只留给机器读的上传清单
  const manifest = readOutManifest(o);
  const cur = `v${manifest.version}`;
  const upload = [];
  const referenced = [];
  for (const m of manifest.modules) {
    if (m.tag !== cur) {
      referenced.push(m);
      continue;
    }
    const p = path.join(o.out, m.asset);
    if (!fs.existsSync(p)) fail(`缺 dist/${m.asset}（manifest 标为本版上传；先跑 scripts/release.sh）`);
    const actual = sha256File(p);
    if (actual !== m.sha256 || fs.statSync(p).size !== m.bytes) {
      fail(`dist/${m.asset} 与 manifest 不符（manifest ${short(m.sha256)}，实际 ${short(actual)}）——先重跑 scripts/release.sh`);
    }
    upload.push(m.asset);
  }
  const sumsPath = path.join(o.out, "SHA256SUMS");
  if (!fs.existsSync(sumsPath)) fail(`缺 ${sumsPath}（先跑 scripts/release.sh）`);
  const sums = parseSums(fs.readFileSync(sumsPath, "utf8"));
  const expect = [o.fullZip, "manifest.json", ...upload];
  const got = [...sums.keys()];
  if (got.length !== expect.length || expect.some((n) => !sums.has(n))) {
    fail(
      `dist/SHA256SUMS 条目与 manifest 不符：应为 ${expect.join("、")}，实际 ${got.join("、") || "(空)"}——先重跑 scripts/release.sh`,
    );
  }
  for (const [name, hash] of sums) {
    if (!fs.existsSync(path.join(o.out, name)) || sha256File(path.join(o.out, name)) !== hash) {
      fail(`dist/${name} 与 SHA256SUMS 不符——先重跑 scripts/release.sh`);
    }
  }
  log(`本地资产对上 manifest / SHA256SUMS（整包 + manifest.json + ${upload.length} 个模块 zip）`);

  if (referenced.length) {
    const slug = argStr(opts, "repo") || repoSlug();
    if (!slug) fail("解析不出 owner/repo，无法核对被引用的旧 release 资产（--repo 可指定）");
    const releases = new Map();
    const broken = [];
    for (const m of referenced) {
      if (!releases.has(m.tag)) {
        const r = gh(["api", `repos/${slug}/releases/tags/${m.tag}`]);
        if (!r.ok) fail(`gh api 取不到 release ${m.tag}（${r.why}）——ship 需要在线，网络恢复后重跑`);
        releases.set(m.tag, JSON.parse(r.text));
      }
      const a = (releases.get(m.tag).assets || []).find((x) => x.name === m.asset);
      if (!a) broken.push([m.name, `${m.name} → ${m.tag}/${m.asset} 不在位`]);
      else if (a.size !== m.bytes) {
        broken.push([m.name, `${m.name} → ${m.tag}/${m.asset} 字节数 ${a.size} ≠ manifest ${m.bytes}`]);
      }
    }
    if (broken.length) {
      fail(
        `manifest 引用的旧 release 资产不可用（规范 §9.5：上传前必须在位）：\n    ${broken.map((b) => b[1]).join("\n    ")}\n` +
          `  处置：这些模块改 tag=本版 重传——PF_MODULE_FORCE_UPLOAD=${[...new Set(broken.map((b) => b[0]))].join(",")} scripts/ship.sh ${manifest.version} <说明文件>`,
      );
    }
    log(
      `被引用的 ${referenced.length} 个旧 release 资产在位且字节数吻合（${[...new Set(referenced.map((m) => m.tag))].join("、")}）`,
    );
  }
  process.stdout.write(`${upload.join("\n")}\n`);
}

// --- 入口 -------------------------------------------------------------------------

// 被 import（单测取内部函数）或被当哈希 worker 起起来时，不执行入口
if (isMainThread && process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    const { cmd, opts } = parseArgs(process.argv.slice(2));
    const o = resolveOpts(opts);
    if (cmd === "pack") await cmdPack(o, opts);
    else if (cmd === "sums") cmdSums(o);
    else if (cmd === "retag") cmdRetag(o, opts);
    else if (cmd === "preflight") cmdPreflight(o, opts);
    else {
      console.error("用法: node scripts/module_pack.mjs <pack|sums|retag|preflight> [参数…]（见文件头注释）");
      process.exit(2);
    }
  } catch (err) {
    fail(err?.message || String(err));
  }
}

export {
  readZip,
  verifyModuleZip,
  scanTree,
  hashTree,
  hashTreeParallel,
  partition,
  treeKey,
  moduleOf,
  parseManifest,
  parseSums,
};
