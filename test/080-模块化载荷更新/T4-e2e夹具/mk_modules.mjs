// e2e 夹具：把一棵真实载荷树按发版侧规则拆成四模块 zip + manifest.json（080 §9.1
// 同口径，喂 scripts/upd-e2e.sh 的 manifest 场景）。
//
// 拆分 / 哈希 / 内容键直接 import scripts/module_pack.mjs 的实现（规则只有一份）；
// 压缩走 System32 bsdtar，同 module_pack 的首选档（--options zip:hdrcharset=UTF-8，
// 条目 = 载荷根相对路径、无包装目录）。夹具只管形状正确，不追求字节确定性。
//
// 用法：
//   node mk_modules.mjs --src <载荷树> --out <site 目录> --version <版本>
//        [--owner <模块>=<版本> ...]   # 未变模块沿用既有 zip：tag / asset 名 / 组件版本
//        [--manifest-only]             # 只出 manifest（四个模块全部沿用 owner），不压 zip
//                                      #   沿用首发版本（与发版侧「未变模块整条沿用」同形）
//
// 产物：<out>/v<owner>/<name>-<owner版本>-win32-x64.zip（已存在则不重压，字节复用）
//       <out>/v<version>/manifest.json（format 1，tree = 内容键，客户端不消费）
//
// 组件版本：变更模块取 --version，沿用模块取 owner 版本（客户端只认 asset / tag /
// sha256，不校验版本段语义）。

import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { scanTree, hashTreeParallel, partition, treeKey } from "../../../scripts/module_pack.mjs";

function fatal(msg) {
  console.error(`✗ ${msg}`);
  process.exit(1);
}

const sha256File = (p) => createHash("sha256").update(fs.readFileSync(p)).digest("hex");

function argOf(flag) {
  const i = process.argv.indexOf(flag);
  return i > 0 ? process.argv[i + 1] : undefined;
}

const src = argOf("--src");
const out = argOf("--out");
const version = argOf("--version");
if (!src || !out || !version) {
  fatal("用法：node mk_modules.mjs --src <载荷树> --out <site 目录> --version <版本> [--owner 模块=版本 …]");
}
if (!fs.existsSync(path.join(src, "pi-flash.exe"))) {
  fatal(`--src 不是载荷树（缺 pi-flash.exe）：${src}`);
}

// --owner node=9.9.3 → 该模块 tag 指回 v9.9.3，zip 复用 v9.9.3 的既有产物（不重压）
const owners = {};
const argv = process.argv;
for (let i = 0; i < argv.length; i++) {
  if (argv[i] !== "--owner") continue;
  const [name, ver] = String(argv[i + 1] || "").split("=");
  if (!name || !ver) fatal(`--owner 形如 node=9.9.3：${argv[i + 1]}`);
  owners[name] = ver;
}

const tree = scanTree(src);
// 戳不是载荷内容（安装时 finalize 另写），半截下载目录更不能进包
for (const rel of [...tree.files.keys()]) {
  if (rel === ".payload-version" || rel === ".payload-modules.json") tree.files.delete(rel);
}
for (const d of [...tree.dirs]) {
  if (d.startsWith("update.tmp-")) tree.dirs.delete(d);
}
await hashTreeParallel(tree);
const mods = [...partition(tree).values()];

const tar = path.join(process.env.SystemRoot || "C:\\Windows", "System32", "tar.exe");
if (!fs.existsSync(tar)) fatal("缺 System32 tar.exe（bsdtar）");

const manifestOnly = process.argv.includes("--manifest-only");

const manifestModules = mods.map((mod) => {
  const ver = owners[mod.name] ?? version;
  const asset = `${mod.name}-${ver}-win32-x64.zip`;
  const zipPath = path.join(out, `v${ver}`, asset);
  if (!fs.existsSync(zipPath)) {
    if (manifestOnly) {
      fatal(`--manifest-only 但 ${zipPath} 不存在（该模块没法「沿用」）`);
    }
    fs.mkdirSync(path.dirname(zipPath), { recursive: true });
    const r = spawnSync(
      tar,
      // 输出须绝对路径：bsdtar 的 cwd 在载荷树里，相对路径会落错地方
      ["-a", "--options", "zip:hdrcharset=UTF-8", "-cf", path.resolve(zipPath), ...mod.roots],
      { cwd: tree.treeDir, encoding: "utf8", windowsHide: true },
    );
    if (r.status !== 0) {
      fatal(
        `bsdtar 压 ${mod.name} 失败：${(r.stderr || r.stdout || "").trim().split(/\r?\n/).at(-1)}`,
      );
    }
  }
  return {
    name: mod.name,
    version: ver,
    tag: `v${ver}`,
    asset,
    sha256: sha256File(zipPath), // 复用与现压同一口径：字节即事实
    bytes: fs.statSync(zipPath).size,
    tree: treeKey(mod),
  };
});

const verDir = path.join(out, `v${version}`);
fs.mkdirSync(verDir, { recursive: true });
const manifestPath = path.join(verDir, "manifest.json");
const manifest = { format: 1, version, modules: manifestModules };
const tmp = `${manifestPath}.tmp-${process.pid}`;
fs.writeFileSync(tmp, `${JSON.stringify(manifest, null, 2)}\n`);
fs.renameSync(tmp, manifestPath);

for (const m of manifestModules) {
  const owner = owners[m.name] ?? version;
  console.log(
    `${m.name.padEnd(8)} tag=v${owner}  ${(m.bytes / 1048576).toFixed(1)}MB  ${m.sha256.slice(0, 12)}…`,
  );
}
console.log(`manifest → ${manifestPath}`);
