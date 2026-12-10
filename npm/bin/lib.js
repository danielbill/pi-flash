"use strict";
// pi-flash npm 薄壳的共享逻辑：Node/平台探测、下载源、载荷布局、校验、解压、落位。
// 设计蓝本：docs/模块设计/080-软件分发.md §3（冲突以该文为准）。
//
// 载荷布局（包目录内，npm uninstall 随包清除）：
//   <pkg>/payload/.payload-version          安装时的载荷版本戳，最后写入（戳在 = 完整）
//   <pkg>/payload/pi-flash.exe              稳定入口（npm 命令与快捷方式都指它）
//   <pkg>/payload-<版本>/.payload-version   应用内更新（081）解压出的新载荷目录
//   <pkg>/payload-<版本>/pi-flash.exe       ——只解压不 rename，启动时跑版本最高者
//   <pkg>/payload/.payload-modules.json     模块戳（080-模块化载荷更新 §5）：每模块 zip 哈希 +
//                                            文件清单，组件式更新据此复用未变模块；只有组件式
//                                            安装落的载荷才有，随版本戳同窗、先于它写
//
// 下载源：GitHub 直连优先，测速不过阈值自动按序切默认镜像列表（080 §3.2）；
// PI_FLASH_MIRROR 指定唯一源、PI_FLASH_MIRRORS 追加候选。镜像须保持同构布局
// <base>/v<version>/<asset>。
const fs = require("fs");
const path = require("path");
const crypto = require("crypto");
const http = require("http");
const https = require("https");
const { spawnSync } = require("child_process");
const zlib = require("zlib"); // extractZipInProc 第三段兜底解 deflate 用

const pkgDir = path.join(__dirname, "..");
const pkgVersion = require(path.join(pkgDir, "package.json")).version;

// 对齐 pi-web 的 Node 门槛（bin/node-version.js）
const MIN_NODE = "22.19.0";
// 本薄壳仅发布这两类资产；其余平台给出明确报错而不是瞎猜
const SUPPORTED_TAGS = ["win32-x64", "darwin-arm64"];

const TMP_PREFIX = "payload.tmp-";
const PAYLOAD_DIR = path.join(pkgDir, "payload");
const STAMP_FILE = path.join(PAYLOAD_DIR, ".payload-version");
const MODULES_STAMP_FILE = path.join(PAYLOAD_DIR, ".payload-modules.json");
// manifest 固定四模块（080-模块化载荷更新 §3），与发版侧 module_pack.mjs 同名同序
const MODULE_NAMES = ["app", "node", "pi-core", "exts"];

// --- Node 版本 -------------------------------------------------------------

function parseNodeVersion(version) {
  const match = /^v?(\d+)\.(\d+)\.(\d+)/.exec(version || "");
  if (!match) return null;
  return match.slice(1).map(Number);
}

function isNodeVersionSupported(version) {
  const current = parseNodeVersion(version);
  const minimum = parseNodeVersion(MIN_NODE);
  if (!current || !minimum) return false;
  for (let i = 0; i < minimum.length; i += 1) {
    if (current[i] > minimum[i]) return true;
    if (current[i] < minimum[i]) return false;
  }
  return true;
}

function nodeVersionMessage(version) {
  return [
    `pi-flash 需要 Node.js ${MIN_NODE} 或更新版本。`,
    `当前 Node.js 版本：${version}。`,
    "升级 Node.js 后重试：https://nodejs.org/",
  ].join("\n");
}

// --- 平台与下载源 -----------------------------------------------------------

function platformTag() {
  const plat = { win32: "win32", darwin: "darwin" }[process.platform];
  const arch = { x64: "x64", arm64: "arm64" }[process.arch];
  const tag = plat && arch ? `${plat}-${arch}` : `${process.platform}-${process.arch}`;
  if (!SUPPORTED_TAGS.includes(tag)) {
    throw new Error(
      `暂无 ${tag} 平台的发布资产（当前支持：${SUPPORTED_TAGS.join(" / ")}）。` +
        `可从 GitHub Releases 手动下载绿色包，或设 PI_FLASH_MIRROR 指向自建镜像。`,
    );
  }
  return tag;
}

// 候选源：直连优先（官方源健康时不经第三方）；首段测速不过阈值按序切换。
// 默认镜像为 2026-10 实测可用的前缀加速服务（同构布局）；失效后用
// PI_FLASH_MIRROR / PI_FLASH_MIRRORS 指定，或直接 PR 更新此表。
const DIRECT_BASE = "https://github.com/danielbill/pi-flash/releases/download";
const DEFAULT_MIRRORS = [
  "https://gh-proxy.com/https://github.com/danielbill/pi-flash/releases/download",
  "https://ghfast.top/https://github.com/danielbill/pi-flash/releases/download",
  "https://ghproxy.net/https://github.com/danielbill/pi-flash/releases/download",
];

function releaseBase() {
  const mirror = process.env.PI_FLASH_MIRROR;
  if (mirror) return mirror.replace(/\/+$/, "");
  return DIRECT_BASE;
}

// 显式 PI_FLASH_MIRROR = 只用这一个（跳过测速切换）；否则直连 + 追加 + 默认
function downloadBases() {
  if (process.env.PI_FLASH_MIRROR) return [releaseBase()];
  const extra = (process.env.PI_FLASH_MIRRORS || "").split(/[\s,]+/).filter(Boolean);
  return [DIRECT_BASE, ...extra, ...DEFAULT_MIRRORS];
}

// 版本预取（080，2026-10-15 实录）：npm 镜像同步滞后会让 @latest 装出旧壳，
// 壳版本再传导成旧载荷。下载载荷前先问 GitHub releases API 要真实最新版
// （api.github.com 轻量一般不被墙，与 app 侧更新器同名环境变量），任何失败
// （网络/超时/格式）都回退壳自身版本——预取永不阻塞、永不改变失败语义。
function releasesApiBase() {
  return (
    process.env.PI_FLASH_RELEASES_API ||
    "https://api.github.com/repos/danielbill/pi-flash/releases"
  );
}

async function resolveLatestVersion() {
  try {
    const res = await httpGet(`${releasesApiBase()}/latest`, 5, 5000);
    const chunks = [];
    let size = 0;
    for await (const chunk of res) {
      size += chunk.length;
      if (size > 1024 * 1024) throw new Error("latest 响应超过 1MB，拒绝");
      chunks.push(chunk);
    }
    const tag = String(JSON.parse(Buffer.concat(chunks).toString("utf8")).tag_name || "");
    const v = tag.trim().replace(/^v/, "");
    if (!/^\d+\.\d+\.\d+$/.test(v)) throw new Error(`latest 版本号异常：${tag}`);
    return v;
  } catch {
    return pkgVersion;
  }
}

function baseLabel(base) {
  return base === DIRECT_BASE ? "GitHub 直连" : `镜像 ${new URL(base).host}`;
}

function assetUrls(tag, version = pkgVersion) {
  const base = `${releaseBase()}/v${version}`;
  const asset = `pi-flash-${version}-${tag}.zip`;
  return {
    asset,
    zip: `${base}/${asset}`,
    sidecar: `${base}/${asset}.sha256`,
    sums: `${base}/SHA256SUMS`,
    releasePage: `https://github.com/danielbill/pi-flash/releases/tag/v${version}`,
  };
}

// --- 载荷路径与状态 -----------------------------------------------------------

function exeRelPath(tag) {
  return tag.startsWith("darwin")
    ? path.join("pi-flash.app", "Contents", "MacOS", "pi-flash")
    : "pi-flash.exe";
}

function exePath(tag = platformTag()) {
  return path.join(PAYLOAD_DIR, exeRelPath(tag));
}

// x.y.z 逐段数值比较（081：应用内更新后载荷可能比薄壳新）
function compareVersions(a, b) {
  const ka = String(a).trim().replace(/^v/, "").split(".").map((p) => parseInt(p, 10) || 0);
  const kb = String(b).trim().replace(/^v/, "").split(".").map((p) => parseInt(p, 10) || 0);
  const n = Math.max(ka.length, kb.length);
  for (let i = 0; i < n; i += 1) {
    const x = ka[i] || 0;
    const y = kb[i] || 0;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

// --- 载荷目录解析（081 v0.1.11 改版）---------------------------------------------
// 安装目录 payload/ 是稳定入口（薄壳命令与快捷方式都指它）；应用内更新把新载荷
// 解压到 <pkg>/payload-<版本>/，**只解压不 rename**（0.1.6~0.1.10 的落位死循环
// 全源自整目录 rename 撞 Windows 文件句柄）。这里选**版本最高的完整载荷**启动：
// 目录名带 -<x.y.z> 且 .payload-version 戳吻合、exe 在位（戳最后写，戳在 = 完整）。
function stampOfDir(dir) {
  try {
    return fs.readFileSync(path.join(dir, ".payload-version"), "utf8").trim() || null;
  } catch {
    return null;
  }
}

function resolvePayload(tag = platformTag()) {
  let best = { dir: PAYLOAD_DIR, version: stampOfDir(PAYLOAD_DIR) };
  let entries = [];
  try {
    entries = fs.readdirSync(pkgDir);
  } catch {}
  for (const entry of entries) {
    const m = /^(.+)-(\d+(?:\.\d+)+)$/.exec(entry);
    if (!m) continue;
    const dir = path.join(pkgDir, entry);
    if (stampOfDir(dir) !== m[2]) continue;
    if (!fs.existsSync(path.join(dir, exeRelPath(tag)))) continue;
    if (compareVersions(m[2], best.version || "0") > 0) best = { dir, version: m[2] };
  }
  return best;
}

// 载荷可信 = 最优载荷的版本戳不旧于包版本（应用内自动更新先行：戳比包版本新
// 也算可信），且 exe 在位。戳更旧/缺失才走 ensure 补齐（不降级）。
function payloadOk(tag = platformTag()) {
  const best = resolvePayload(tag);
  if (compareVersions(best.version || "0", pkgVersion) < 0) return false;
  return fs.existsSync(path.join(best.dir, exeRelPath(tag)));
}

// --- 复用源（080-模块化载荷更新 §7）---------------------------------------------
// 组件式安装前找「带模块戳的版本最高载荷目录」：未变模块从这里 copy，免掉约七成下载。
// 候选与 resolvePayload 同一套——稳定 payload/ 加每个完整的 payload-<版本>/（081 应用内
// 更新落的目录同住 <pkg>，可直接复用）。没有 = 首装或旧版载荷 → null，全模块下载，不是错误。

// 读模块戳：读不到 / 不是 JSON / 顶层不是对象，一律当没有（半截、旧版、被改坏同类）
function readModulesStamp(dir) {
  let raw;
  try {
    raw = JSON.parse(fs.readFileSync(path.join(dir, ".payload-modules.json"), "utf8"));
  } catch {
    return null;
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  return raw;
}

function resolveReuseSource(tag = platformTag()) {
  const candidates = [{ dir: PAYLOAD_DIR, version: stampOfDir(PAYLOAD_DIR) }];
  // 完整目录判据与 resolvePayload 逐条相同（目录名 -<x.y.z>、戳与目录版本吻合、exe 在位），
  // 改一处须同步另一处
  let entries = [];
  try {
    entries = fs.readdirSync(pkgDir);
  } catch {}
  for (const entry of entries) {
    const m = /^(.+)-(\d+(?:\.\d+)+)$/.exec(entry);
    if (!m) continue;
    const dir = path.join(pkgDir, entry);
    if (stampOfDir(dir) !== m[2]) continue;
    if (!fs.existsSync(path.join(dir, exeRelPath(tag)))) continue;
    candidates.push({ dir, version: m[2] });
  }
  // 版本降序取第一个带可解析模块戳者；同版本稳定目录优先（sort 稳定，payload/ 本就在首位）
  candidates.sort((a, b) => compareVersions(b.version || "0", a.version || "0"));
  for (const { dir, version } of candidates) {
    const stamp = readModulesStamp(dir);
    if (stamp) return { dir, version, stamp };
  }
  return null;
}

// --- 网络 -------------------------------------------------------------------

// 测速切换：开传 probeMs（默认 3s）时平均速度仍低于 minSpeedBps（默认
// 128KB/s）→ 放弃当前源换下一个。环境变量可调，便于慢网测试。
function minSpeedBps() {
  return (parseFloat(process.env.PI_FLASH_MIN_KBPS) || 128) * 1024;
}

function probeMs() {
  return parseInt(process.env.PI_FLASH_PROBE_MS, 10) || 3000;
}

function fmtMB(n) {
  return `${(n / 1024 / 1024).toFixed(1)}MB`;
}

function fmtSpeed(bps) {
  return bps >= 1024 * 1024
    ? `${(bps / 1048576).toFixed(1)}MB/s`
    : `${Math.round(bps / 1024)}KB/s`;
}

// 进度行：\r 原地刷新，尾部补空格清残影（postinstall 的 stderr 直接进终端）
let progressLen = 0;

function drawProgress(got, total, bps) {
  const speedText = bps > 0 ? ` ${fmtSpeed(bps)}` : "";
  const line =
    total > 0
      ? `   [${String(Math.min(99, Math.floor((got / total) * 100))).padStart(3)}%] ${fmtMB(got)}/${fmtMB(total)}${speedText}`
      : `   ${fmtMB(got)}${speedText}`;
  const pad = " ".repeat(Math.max(0, progressLen - line.length));
  process.stderr.write(`\r${line}${pad}`);
  progressLen = line.length;
}

function clearProgress() {
  if (progressLen > 0) {
    process.stderr.write(`\r${" ".repeat(progressLen)}\r`);
    progressLen = 0;
  }
}

// 单次请求（不重试）；err.reusedSocket 标给 httpGet 判「是不是断在复用的 keep-alive 连接上」
function httpGetOnce(url, redirectsLeft = 5, timeoutMs = 30_000) {
  return new Promise((resolve, reject) => {
    const lib = url.startsWith("http:") ? http : https;
    // connection 必须显式带 keep-alive：headers 里只要出现任何键，Node 就不再自动补默认的
    // Connection: keep-alive——缺省按 close 处理，响应后 socket 即销毁，跨请求复用归零
    // （runner 矩阵实测：每轮新连接=2；keep-alive 竞态兜底与复用场景全都失去前提）。
    const req = lib.get(
      url,
      { headers: { "user-agent": "pi-flash-installer", connection: "keep-alive" } },
      (res) => {
        const status = res.statusCode || 0;
        if (status >= 300 && status < 400 && res.headers.location) {
          res.resume();
          if (redirectsLeft <= 0) return reject(new Error(`重定向次数过多：${url}`));
          return resolve(httpGet(new URL(res.headers.location, url).toString(), redirectsLeft - 1, timeoutMs));
        }
        if (status !== 200) {
          res.resume();
          const err = new Error(`HTTP ${status}: ${url}`);
          err.status = status;
          return reject(err);
        }
        resolve(res);
      },
    );
    req.setTimeout(timeoutMs, () => req.destroy(new Error(`请求超时：${url}`)));
    req.on("error", (err) => {
      err.reusedSocket = req.reusedSocket === true;
      reject(err);
    });
  });
}

// keep-alive 竞态兜底：两次请求之间夹着同步重活（组件式通道每个模块下完要 spawnSync 解压，
// pi-core 约 1.9 万文件，事件循环阻塞数十秒）时，客户端处理不了服务端的空闲关闭，下一个
// 请求会抓到那根已被关闭的连接 → ECONNRESET（Node 不自动重试，只在 req.reusedSocket 留
// 标记；实测超时 5s 的服务端 + 阻塞 8s 必现）。GET 幂等：响应头到达之前断在复用连接上就
// 换新连接重试一次，其余错误原样上抛（超时 / 真断流照旧走换源）。
function httpGet(url, redirectsLeft = 5, timeoutMs = 30_000) {
  return httpGetOnce(url, redirectsLeft, timeoutMs).catch((err) => {
    if (err.code !== "ECONNRESET" || !err.reusedSocket) throw err;
    console.error("   连接已被服务端关闭（keep-alive 空闲超时），重连重试");
    return httpGetOnce(url, redirectsLeft, timeoutMs);
  });
}

// 单源下载：进度回调 + 速度守卫——开传满 probeMs 平均速度仍不达标则中止
// （ETOO_SLOW），由上层换源；30s 无活动超时兜底完全断流。
async function downloadToFile(url, dest, { onProgress } = {}) {
  const res = await httpGet(url);
  const total = parseInt(res.headers["content-length"] || "", 10) || 0;
  return new Promise((resolve, reject) => {
    const out = fs.createWriteStream(dest);
    let got = 0;
    let settled = false;
    const t0 = Date.now();
    const settle = (fail, err) => {
      if (settled) return;
      settled = true;
      clearInterval(timer);
      if (fail) {
        out.destroy();
        res.destroy();
        reject(err);
      } else {
        resolve();
      }
    };
    const timer = setInterval(() => {
      const elapsed = Date.now() - t0;
      const speed = elapsed > 0 ? got / (elapsed / 1000) : 0;
      if (onProgress) onProgress(got, total, speed);
      if (elapsed >= probeMs() && speed < minSpeedBps()) {
        const err = new Error(
          `${fmtSpeed(speed)} < 阈值 ${fmtSpeed(minSpeedBps())}`,
        );
        err.code = "ETOO_SLOW";
        settle(true, err);
      }
    }, 500);
    res.on("data", (chunk) => {
      got += chunk.length;
    });
    res.pipe(out);
    out.on("finish", () => settle(false));
    out.on("error", (err) => settle(true, err));
    res.on("error", (err) => settle(true, err));
  });
}

// 多源 failover：按序试 downloadBases()，速度过慢/网络错误都换下一个，
// 全灭才报错（附 release 页与 PI_FLASH_MIRROR 用法）。返回命中的 base，
// 供校验和钉定官方源用（080 §3.2）。
async function downloadAssetFile(asset, dest, version = pkgVersion) {
  const errors = [];
  const statuses = []; // 各源失败的 HTTP 状态（网络错误/超时/过慢 = 0），只给调用方判失败性质
  for (const base of downloadBases()) {
    const label = baseLabel(base);
    process.stderr.write(`   源：${label}\n`);
    try {
      await downloadToFile(`${base}/v${version}/${asset}`, dest, {
        onProgress: drawProgress,
      });
      clearProgress();
      return base;
    } catch (err) {
      clearProgress();
      const why =
        err.code === "ETOO_SLOW" ? `测速不过（${err.message}）` : err.message;
      console.error(`   ${label} 不可用（${why}），换下一个源`);
      errors.push(`${label}：${why}`);
      statuses.push(err.status || 0);
    }
  }
  const failed = new Error(
    `所有下载源均失败：\n    ${errors.join("\n    ")}\n` +
      `  可设 PI_FLASH_MIRROR=<base> 指定唯一源（布局 <base>/v<version>/<asset>），\n` +
      `  或手动下载：${assetUrls(platformTag()).releasePage}`,
  );
  failed.statuses = statuses;
  throw failed;
}

async function fetchText(url) {
  const res = await httpGet(url);
  const chunks = [];
  let size = 0;
  for await (const chunk of res) {
    size += chunk.length;
    if (size > 2 * 1024 * 1024) {
      res.destroy();
      throw new Error(`响应异常（超过 2MB，拒绝）：${url}`);
    }
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString("utf8");
}

// --- 校验与解压 ---------------------------------------------------------------

function sha256File(filePath) {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash("sha256");
    const stream = fs.createReadStream(filePath);
    stream.on("error", reject);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("end", () => resolve(hash.digest("hex")));
  });
}

// 解析 sha256sum 格式（兼容 `<hash>  file` 与 `<hash> *file`）
function parseHashFor(text, filename) {
  for (const line of text.split(/\r?\n/)) {
    const m = /^([a-fA-F0-9]{64})\s+\*?(.+)$/.exec(line.trim());
    if (m && m[2].trim().replace(/^\.\//, "") === filename) return m[1].toLowerCase();
  }
  return null;
}

// 校验和取用顺序：直连 sidecar → 直连 SHA256SUMS → 命中源 sidecar → 命中源
// SHA256SUMS。直连优先钉定官方哈希（zip 走镜像时防串包）；单请求不做重试，
// 源足够多，网络不通（非 404）直接换下一源。
async function resolveExpectedHash(asset, chosenBase, version = pkgVersion) {
  const bases =
    chosenBase === DIRECT_BASE ? [DIRECT_BASE] : [DIRECT_BASE, chosenBase];
  for (const base of bases) {
    for (const url of [
      `${base}/v${version}/${asset}.sha256`,
      `${base}/v${version}/SHA256SUMS`,
    ]) {
      let text;
      try {
        text = await fetchText(url);
      } catch (err) {
        if (err.status === 404) continue; // sidecar 缺失 → 同源兜底 SHA256SUMS
        break; // 该源网络不可用 → 换源
      }
      const hash = parseHashFor(text, asset);
      if (hash) return hash;
    }
  }
  throw new Error(
    `在 release 资产里找不到 ${asset} 的 SHA-256（试过直连与 ${chosenBase}）。\n` +
      `  请到 ${assetUrls(platformTag()).releasePage} 核对；不要在未校验的情况下手动安装载荷。`,
  );
}

function extractZip(zipPath, destDir) {
  const args = ["-xf", zipPath, "-C", destDir];
  const quiet = { stdio: ["ignore", "pipe", "pipe"], encoding: "utf8" };
  if (process.platform === "win32") {
    // 条目名无需任何特判：release 产物非 ASCII 名一律 EFS/UTF-8
    // （zip_name_check.mjs 硬门禁）。首选系统自带 bsdtar 的绝对路径（Win10 1803+
    // 支持 zip）。不能裸调 PATH 里的 "tar"：git-bash 环境会抢到 GNU tar，而它把
    // "D:" 当远程主机名直接报错。
    const sysTar = process.env.SystemRoot
      ? path.join(process.env.SystemRoot, "System32", "tar.exe")
      : null;
    const tarBin = sysTar && fs.existsSync(sysTar) ? sysTar : "tar";
    // 首选 bsdtar：快、静默。但它有 Windows 专属硬伤（2026-12 runner bsdtar 3.8.9 实录）：
    // 解压期条目名走 wchar↔MBS(ACP) 往返转换，ACP 表不出的名字（en-US/1252 遇 UTF-8 中文）
    // 直接报 "Archive entry has empty or unreadable filename" 跳条目、退出码 1；
    // --options hdrcharset=UTF-8 也救不了（runner 实测同报错；读侧选项管不到解压期 MBS
    // 往返）。本机 ACP=65001 全绿纯属侥幸。zh-CN(936) 名字表得出，不受影响。
    let r = spawnSync(tarBin, args, { ...quiet, windowsHide: true });
    if (r.status === 0) return;
    const tarErr = (r.error ? r.error.message : r.stderr || "").trim() || "(无输出)";
    // 必须让 PowerShell 显式 exit：-Command 下 Expand-Archive 失败只往 stderr 写错误、进程
    // 仍退 0（实测「中央目录损坏」即如此），只看退出码会把空解压 / 半截解压当成成功
    const ps =
      `$ErrorActionPreference = 'Stop'; try { Expand-Archive -LiteralPath '${zipPath.replace(/'/g, "''")}' ` +
      `-DestinationPath '${destDir.replace(/'/g, "''")}' -Force -ErrorAction Stop } ` +
      `catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }`;
    // PSModulePath 必须摘掉：pwsh 7 父进程（CI 步骤 shell、终端用户壳）会把它传给
    // powershell.exe 5.1，5.1 按 PATH 优先误载 PS7 的 Microsoft.PowerShell.Archive，
    // 其内部的三参 ExtractToDirectory 在 .NET Framework 不存在 → "Cannot find an
    // overload for \"ExtractToDirectory\" and the argument count: \"3\""（bun/posthog
    // 同款实录）。删掉让它回退内建默认模块路径，加载 5.1 自己的 Archive。
    const psEnv = { ...process.env };
    delete psEnv.PSModulePath;
    r = spawnSync(
      "powershell.exe",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps],
      { ...quiet, windowsHide: true, env: psEnv },
    );
    if (r.status === 0) return;
    const psErr = (r.error ? r.error.message : r.stderr || "").trim() || "(无输出)";
    // 末段兜底：纯 Node 进程内解包（零依赖，条目名永远按 UTF-8/EFS 解，不吃 ACP）——
    // 前两段都是外部进程，各有环境性死法；我们自己压的 zip 形状自可知（经典 zip：store
    // 目录 / deflate 文件 / 无加密 / 无 zip64），读它只要几十行，换来 en-US 裸机也能装。
    try {
      extractZipInProc(zipPath, destDir);
      return;
    } catch (nodeErr) {
      throw new Error(
        `解压失败：\n    ${tarBin}: ${tarErr}\n    PowerShell: ${psErr}\n    Node: ${nodeErr.message}`,
      );
    }
  }
  const r = spawnSync("tar", args, quiet);
  if (r.status !== 0) {
    throw new Error(`解压失败：tar 退出码 ${r.status} ${(r.stderr || "").trim()}`);
  }
}

// zip 根布局：win32 带 pi-flash/ 包装目录（release.sh 压缩产物约定，压缩器无关），darwin 根即 .app

// 进程内 zip 解包器（extractZip 第三段兜底专用）：只认自家/常规工具产的经典 zip——
// store(0) 与 deflate(8)、目录条目尾部 '/'、可选 EFS 标志（Bit 11，名字一律按 UTF-8 解，
// 纯 ASCII 名两种编码字节相同）、经典 EOCD。其余形状（加密 Bit 0、数据描述符、zip64、
// 其他压缩方法）一律报错走人——载荷 zip 由 release 链生成，形状自可知，碰到不认识的
// 宁可失败让上层报出来，也不解出半截载荷。逐条目 CRC32 校验后才落盘。
function extractZipInProc(zipPath, destDir) {
  const buf = fs.readFileSync(zipPath);
  // EOCD：签名 0x06054b50，从尾部往前找（zip 允许注释尾随，最长相邻 0xffff）
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("未找到 EOCD（非经典 zip）");
  const count = buf.readUInt16LE(eocd + 10);
  let off = buf.readUInt32LE(eocd + 16);
  if (count === 0xffff || off === 0xffffffff) throw new Error("zip64 不支持");
  for (let n = 0; n < count; n++) {
    if (off + 46 > buf.length || buf.readUInt32LE(off) !== 0x02014b50)
      throw new Error(`中央目录第 ${n + 1} 条签名不符`);
    const flags = buf.readUInt16LE(off + 8);
    const method = buf.readUInt16LE(off + 10);
    const crc = buf.readUInt32LE(off + 16);
    const compSize = buf.readUInt32LE(off + 20);
    const nameLen = buf.readUInt16LE(off + 28);
    const extraLen = buf.readUInt16LE(off + 30);
    const commentLen = buf.readUInt16LE(off + 32);
    const lhoOff = buf.readUInt32LE(off + 42);
    const name = buf.toString("utf8", off + 46, off + 46 + nameLen);
    off += 46 + nameLen + extraLen + commentLen;
    if (flags & 0x0001) throw new Error(`条目 ${name} 加密，不支持`);
    if (flags & 0x0008) throw new Error(`条目 ${name} 用数据描述符，不支持`);
    if (method !== 0 && method !== 8) throw new Error(`条目 ${name} 压缩方法 ${method}，不支持`);
    // 本地头里也有尺寸/名字（同值，但本地头有自己的 extra，得按它的头长跳到数据）
    if (lhoOff + 30 > buf.length || buf.readUInt32LE(lhoOff) !== 0x04034b50)
      throw new Error(`条目 ${name} 本地头签名不符`);
    const lhNameLen = buf.readUInt16LE(lhoOff + 26);
    const lhExtraLen = buf.readUInt16LE(lhoOff + 28);
    const dataAt = lhoOff + 30 + lhNameLen + lhExtraLen;
    if (dataAt + compSize > buf.length) throw new Error(`条目 ${name} 数据越界`);
    if (name.endsWith("/")) continue; // 目录条目：落盘时 mkdir 顺带建，不单独立项
    let data;
    if (method === 0) data = buf.subarray(dataAt, dataAt + compSize);
    else data = zlib.inflateRawSync(buf.subarray(dataAt, dataAt + compSize));
    if (crc32Of(data) !== crc) throw new Error(`条目 ${name} CRC32 不符`);
    const to = path.join(destDir, ...name.split("/"));
    if (!to.startsWith(destDir + path.sep)) throw new Error(`条目 ${name} 越出目标目录`);
    fs.mkdirSync(path.dirname(to), { recursive: true });
    fs.writeFileSync(to, data);
  }
}
const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return t;
})();
function crc32Of(buf) {
  let c = 0xffffffff;
  for (const b of buf) c = CRC_TABLE[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

// zip 根布局：win32 带 pi-flash/ 包装目录（release.sh 压缩产物约定，压缩器无关），darwin 根即 .app
function locateContentRoot(extractDir, tag) {
  const exeRel = exeRelPath(tag);
  for (const root of [path.join(extractDir, "pi-flash"), extractDir]) {
    if (fs.existsSync(path.join(root, exeRel))) return root;
  }
  throw new Error(`载荷结构异常：${extractDir} 下找不到 ${exeRel}`);
}

// --- 组件式载荷（080-模块化载荷更新 §4/§5/§7）-----------------------------------
//
// manifest 在位 → 只下变更模块、未变模块验本地后复用；没有 / 不识别 → 整包通道（迁移期
// 回落，见 ensure）。模块 zip 条目 = 载荷根（无 pi-flash/ 包装目录），四模块路径空间不相交，
// 并集即整棵载荷树。

// manifest 解析：任何一项不合规都抛错，调用方按「不识别」回落整包——绝不猜。format 非 1、
// 模块不是恰好那四个、条目的 tag / asset / sha256 形状不对都算。version 给了就必须与
// manifest 自述一致：/v<x>/ 下放着别的版本 = 源不对，装上去就是「戳写 x、字节是 y」。
// tree 是发版侧的内容键，客户端不消费，不取。
function parseManifest(text, version = null) {
  let raw;
  try {
    raw = JSON.parse(text);
  } catch (err) {
    throw new Error(`不是合法 JSON（${err.message}）`);
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error("顶层不是对象");
  }
  if (raw.format !== 1) {
    throw new Error(`format ${JSON.stringify(raw.format)} 不识别（须为 1）`);
  }
  if (!Array.isArray(raw.modules)) throw new Error("缺 modules 数组");
  if (version !== null && raw.version !== version) {
    throw new Error(`版本不符（v${version} 下是 ${JSON.stringify(raw.version)}）`);
  }
  const seen = new Set();
  const modules = raw.modules.map((m) => {
    const bad = (why) => new Error(`模块条目不合规（${why}）：${JSON.stringify(m)}`);
    if (!m || typeof m !== "object" || Array.isArray(m)) throw bad("不是对象");
    if (!MODULE_NAMES.includes(m.name)) {
      throw bad(`模块名须为 ${MODULE_NAMES.join(" / ")}`);
    }
    if (seen.has(m.name)) throw bad("模块重复");
    seen.add(m.name);
    if (typeof m.tag !== "string" || !/^v\d+\.\d+\.\d+$/.test(m.tag)) {
      throw bad("tag 须形如 v0.9.1");
    }
    if (typeof m.asset !== "string" || !/^[A-Za-z0-9._-]+\.zip$/.test(m.asset)) {
      throw bad("asset 文件名异常");
    }
    if (typeof m.sha256 !== "string" || !/^[a-fA-F0-9]{64}$/.test(m.sha256)) {
      throw bad("sha256 须为 64 位十六进制");
    }
    return { name: m.name, tag: m.tag, asset: m.asset, sha256: m.sha256.toLowerCase() };
  });
  if (modules.length !== MODULE_NAMES.length) {
    throw new Error(
      `模块须恰好 ${MODULE_NAMES.length} 个（${MODULE_NAMES.join(" / ")}），实际 ${modules.length}`,
    );
  }
  return { format: 1, version: String(raw.version ?? ""), modules };
}

// 拉 manifest：候选源与次序同 downloadAssetFile。直连优先钉定——某个源只要答了 404，就是
// 该版没有 manifest（早于组件式发布，或 release 资产还没挂全）：镜像只是同一 origin 的
// 反代，不再逐个问，直接回落；非 404（网络 / 超时）才换下一个源。返回 null = 无 manifest
// 或不识别，调用方走整包通道（迁移期整包每版照发，§8）。
async function fetchManifest(version = pkgVersion) {
  let lastWhy = "";
  for (const base of downloadBases()) {
    const label = baseLabel(base);
    let text;
    try {
      text = await fetchText(`${base}/v${version}/manifest.json`);
    } catch (err) {
      if (err.status === 404) {
        console.error(`   ${label}：v${version} 无 manifest.json，回落整包`);
        return null;
      }
      lastWhy = `${label}：${err.message}`;
      console.error(`   ${label} 取 manifest 失败（${err.message}），换下一个源`);
      continue;
    }
    try {
      return parseManifest(text, version);
    } catch (err) {
      console.error(`   manifest.json 不识别（${err.message}），回落整包`);
      return null;
    }
  }
  console.error(`   manifest.json 取不到（${lastWhy}），回落整包`);
  return null;
}

// 载荷根相对路径的形状：/ 分隔、无盘符、无空段与 ./..（同 module_pack.mjs 的条目名校验）。
// 戳里的路径来自本地文件，照样要卡——越界路径会把载荷树外的文件拷进载荷。
function isPayloadRel(rel) {
  if (typeof rel !== "string" || rel.includes("\\") || /^[A-Za-z]:/.test(rel)) return false;
  return rel.split("/").every((part) => part && part !== "." && part !== "..");
}

const byRel = (a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0);

// 载荷树文件清单 [[相对路径, 字节数]…]：只收文件（目录不记，同戳的约定），按路径排序
function listPayloadFiles(dir) {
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
  return out.sort(byRel);
}

// 复用前校验（§5）：清单里每个文件都在、字节数都吻合才算过。不重算哈希——哈希在安装时
// 已对下载字节验过，磁盘文件被认为不会被改到长度不变。过 → { files }（规范化：去重、
// 排序，写戳直接用）；不过 → { why }（首条失配，供降级日志），调用方把该模块降级为下载。
function verifyModuleFiles(dir, files) {
  if (!Array.isArray(files) || files.length === 0) return { why: "清单缺失或为空" };
  const seen = new Map();
  for (const entry of files) {
    if (!Array.isArray(entry) || entry.length !== 2) {
      return { why: `清单条目形状异常：${JSON.stringify(entry)}` };
    }
    const [rel, size] = entry;
    if (!isPayloadRel(rel) || !Number.isSafeInteger(size) || size < 0) {
      return { why: `清单条目不合规：${JSON.stringify(entry)}` };
    }
    let stat;
    try {
      stat = fs.statSync(path.join(dir, ...rel.split("/")));
    } catch {
      return { why: `${rel} 不存在` };
    }
    if (!stat.isFile()) return { why: `${rel} 不是文件` };
    if (stat.size !== size) return { why: `${rel} 字节数 ${stat.size} ≠ 戳 ${size}` };
    seen.set(rel, size);
  }
  return { files: [...seen].sort(byRel) };
}

// --- 落位 ---------------------------------------------------------------------

function isBusyError(err) {
  return ["EBUSY", "EPERM", "ENOTEMPTY"].includes(err && err.code);
}

function busyMessage() {
  return "载荷目录被占用——请先退出正在运行的 pi-flash，再重新执行安装/更新。";
}

// 清本机残留（080 §3.3）：超过 1 小时未动过的半截下载 payload.tmp-<pid>
// （活跃下载持续写盘 mtime 常新，停更 1 小时 = 进程已死）。每次启动与下载前都跑。
function rmLeftovers() {
  let entries;
  try {
    entries = fs.readdirSync(pkgDir);
  } catch {
    return;
  }
  for (const entry of entries) {
    if (!entry.startsWith(TMP_PREFIX)) continue;
    const p = path.join(pkgDir, entry);
    try {
      if (Date.now() - fs.statSync(p).mtimeMs > 3600_000) {
        fs.rmSync(p, { recursive: true, force: true });
      }
    } catch {}
  }
}

// 整目录替换：删旧 payload → 逐项 rename（同卷、原子）→ 失败给可操作的提示
function replacePayload(contentRoot) {
  try {
    fs.rmSync(PAYLOAD_DIR, { recursive: true, force: true });
  } catch (err) {
    if (isBusyError(err)) throw new Error(busyMessage());
    throw err;
  }
  fs.mkdirSync(PAYLOAD_DIR, { recursive: true });
  for (const entry of fs.readdirSync(contentRoot)) {
    const from = path.join(contentRoot, entry);
    const to = path.join(PAYLOAD_DIR, entry);
    try {
      fs.renameSync(from, to);
    } catch (err) {
      if (isBusyError(err)) throw new Error(busyMessage());
      throw err;
    }
  }
}

// --- 组件式安装 -----------------------------------------------------------------
//
// 组装树 tmp/asm/ = 四模块并集（变更的解压后搬入、未变的从复用源 copy），整目录替换落位，
// 再写两枚戳。源载荷在替换前只读不写：中途失败旧载荷原样保留，与整包通道同一纪律。

// 单模块落进组装树，返回写戳用的 { sha256, files }；任何失败直接上抛，由 installModules
// 统一回落整包（§8）。tag = 该模块字节所属的 release（未变时指回首发它的旧版），所以下载
// 地址用 tag、不用本次要装的版本。placed = 已落进组装树的路径。
async function stageModule(mod, source, { tmp, assembly, placed }) {
  const local = source && source.stamp[mod.name];
  if (local && String(local.sha256 || "").toLowerCase() === mod.sha256) {
    const check = verifyModuleFiles(source.dir, local.files);
    // 模块路径空间不相交：清单里出现别的模块已落的路径 = 本地清单不可信，同样降级——
    // 否则后处理的复用模块会拿旧文件盖掉先处理的变更模块（app 先落位、被 node 的清单盖掉）
    const clash = check.files && check.files.find(([rel]) => placed.has(rel));
    if (check.files && !clash) {
      for (const [rel] of check.files) {
        const to = path.join(assembly, ...rel.split("/"));
        fs.mkdirSync(path.dirname(to), { recursive: true });
        fs.copyFileSync(path.join(source.dir, ...rel.split("/")), to);
      }
      console.error(`   复用本地 ${mod.name}（${check.files.length} 文件，免下载）`);
      return { sha256: mod.sha256, files: check.files };
    }
    console.error(
      `   本地 ${mod.name} 与模块戳不符（${clash ? `${clash[0]} 与其他模块路径重叠` : check.why}），重新下载`,
    );
  }
  const zipPath = path.join(tmp, mod.asset);
  const tagVersion = mod.tag.replace(/^v/, "");
  console.error(`   下载模块 ${mod.name}：${mod.asset}（${mod.tag}）`);
  const t0 = Date.now();
  const chosen = await downloadAssetFile(mod.asset, zipPath, tagVersion);
  console.error(
    `   ${mod.name} 下载完成，用时 ${Math.max(1, Math.round((Date.now() - t0) / 1000))}s（源：${baseLabel(chosen)}）`,
  );
  // 模块哈希以 manifest 为唯一权威（钉定点前移，不再走 sidecar 链）
  const actual = await sha256File(zipPath);
  if (actual !== mod.sha256) {
    throw new Error(
      `SHA-256 不符（期望 ${mod.sha256}，实际 ${actual}）。\n` +
        `  已删除下载文件。请到 ${assetUrls(platformTag(), tagVersion).releasePage} 手动核对，或稍后重试。`,
    );
  }
  const modDir = path.join(tmp, "x", mod.name);
  fs.mkdirSync(modDir, { recursive: true });
  extractZip(zipPath, modDir);
  const files = listPayloadFiles(modDir);
  // 解压「成功」却一个文件都没有（空包 / 工具静默失败）：四模块每版必有内容，缺位不能
  // 装作就位——否则装出一份缺模块的载荷还写下模块戳
  if (files.length === 0) {
    throw new Error(`解压后没有文件（${mod.asset}）`);
  }
  for (const [rel] of files) {
    if (placed.has(rel)) {
      throw new Error(`载荷结构异常：${rel} 与其他模块路径重叠`);
    }
    const to = path.join(assembly, ...rel.split("/"));
    fs.mkdirSync(path.dirname(to), { recursive: true });
    fs.renameSync(path.join(modDir, ...rel.split("/")), to);
  }
  fs.rmSync(modDir, { recursive: true, force: true }); // 只剩空目录
  return { sha256: mod.sha256, files };
}

// 模块化组装失败的一行原因（回落日志用）：哪个模块、什么性质。只取错误信息首行——
// 各源的逐条失败原因 downloadAssetFile 已经打过了。
function moduleFailureWhy(mod, err) {
  const firstLine = String((err && err.message) || err).split("\n")[0].replace(/[：:。\s]+$/, "");
  if (!mod) return `模块化组装未完成（${firstLine}）`;
  const statuses = err.statuses || [];
  if (statuses.includes(404)) return `模块 ${mod.name} 资产缺失（${mod.tag}/${mod.asset}）`;
  if (statuses.length) return `模块 ${mod.name} 下载失败（所有源均不可用）`;
  return `模块 ${mod.name} ${firstLine}`;
}

// 组件式安装主流程：选复用源 → 逐模块落进组装树 → 整目录替换 → 写模块戳 → 版本戳最后写
// （戳在 = 完整，且模块戳在、清单可信，半截 / 中断天然落选）。
//
// §8 回落规则：组装阶段任何一步失败都不让安装失败——某个模块 zip 下载失败（404 / 被引用的
// 旧 release 资产被清 / 网络错）、sha256 不符、解压失败、复用失配后重下也失败……一律清掉
// 本次组装残骸、返回 false，交给 ensure 按整包路径重来（迁移期整包每版照发）。只有 manifest
// 拿得到且四个模块全部就位才算模块化成功。落位与写戳在回落域之外：四模块已就位后的失败
// （如载荷目录被占用）整包重下只会撞同一堵墙，照旧报错。
async function installModules(manifest, { ver, tmp, tag = platformTag() } = {}) {
  const source = resolveReuseSource(tag);
  const from = source
    ? `，复用源 ${path.basename(source.dir)}/${source.version ? `（v${source.version}）` : ""}`
    : "";
  console.error(`   组件式载荷 v${ver}：${manifest.modules.length} 模块${from}`);
  const assembly = path.join(tmp, "asm");
  fs.mkdirSync(assembly, { recursive: true });
  const stamps = {};
  const placed = new Set(); // 已落进组装树的路径，验模块路径空间不相交
  let current = null; // 正在处理的模块，失败日志用
  try {
    for (const mod of manifest.modules) {
      current = mod;
      const staged = await stageModule(mod, source, { tmp, assembly, placed });
      for (const [rel] of staged.files) placed.add(rel);
      stamps[mod.name] = staged;
    }
    // 同整包通道的结构门禁：装出来的树必须带 exe
    if (!fs.existsSync(path.join(assembly, exeRelPath(tag)))) {
      throw new Error(`载荷结构异常：v${ver} 的模块清单里没有 ${exeRelPath(tag)}`);
    }
  } catch (err) {
    console.error(`   ${moduleFailureWhy(current, err)}，回落整包`);
    fs.rmSync(assembly, { recursive: true, force: true });
    fs.rmSync(path.join(tmp, "x"), { recursive: true, force: true });
    return false;
  }
  replacePayload(assembly);
  fs.writeFileSync(MODULES_STAMP_FILE, `${JSON.stringify(stamps, null, 2)}\n`);
  fs.writeFileSync(STAMP_FILE, `${ver}\n`); // 版本戳最后写：中途崩溃 = 未完成，下次重来
  console.error(`   载荷就绪：${exePath(tag)}（v${ver}）`);
  return true;
}

// 主流程：版本戳不合 → 清残留 → 预取真实最新版（壳可能来自滞后的 npm 镜像，
// 载荷版本以 GitHub releases 为准）→ 有 manifest 走组件式（只下变更模块、未变复用
// 本地）；没有 / 不识别 / 组装失败 → 整包：测速选源下载 → 校验 → 解压 →
// 落位 → 最后写版本戳
async function ensure({ force = false, version = null } = {}) {
  const tag = platformTag(); // 不支持的平台在这里就明确报错
  if (!force && payloadOk(tag)) return;

  const ver = version || (await resolveLatestVersion());
  const urls = assetUrls(tag, ver);
  const manifest = await fetchManifest(ver); // null = 走下方整包通道（迁移期回落）
  rmLeftovers();
  const tmp = path.join(pkgDir, `${TMP_PREFIX}${process.pid}`);
  fs.rmSync(tmp, { recursive: true, force: true });
  fs.mkdirSync(tmp, { recursive: true });

  try {
    // 组件式通道落位即返回（finally 照常清 tmp）；返回 false = 组装阶段任一步失败（§8），落到整包
    if (manifest && (await installModules(manifest, { ver, tmp, tag }))) return;

    const zipPath = path.join(tmp, urls.asset);
    const t0 = Date.now();
    console.error(`   下载载荷 ${urls.asset}`);
    const chosen = await downloadAssetFile(urls.asset, zipPath, ver);
    console.error(
      `   下载完成，用时 ${Math.max(1, Math.round((Date.now() - t0) / 1000))}s（源：${baseLabel(chosen)}）`,
    );

    const expected = await resolveExpectedHash(urls.asset, chosen, ver);
    const actual = await sha256File(zipPath);
    if (actual !== expected) {
      throw new Error(
        `SHA-256 不符（期望 ${expected}，实际 ${actual}）。\n` +
          `  已删除下载文件。请到 ${urls.releasePage} 手动核对，或稍后重试。`,
      );
    }

    const extractDir = path.join(tmp, "x");
    fs.mkdirSync(extractDir, { recursive: true });
    extractZip(zipPath, extractDir);

    replacePayload(locateContentRoot(extractDir, tag));
    fs.writeFileSync(STAMP_FILE, `${ver}\n`); // 版本戳最后写：中途崩溃 = 未完成，下次重来
    console.error(`   载荷就绪：${exePath(tag)}（v${ver}）`);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

module.exports = {
  pkgDir,
  pkgVersion,
  MIN_NODE,
  MODULE_NAMES,
  MODULES_STAMP_FILE,
  parseNodeVersion,
  isNodeVersionSupported,
  nodeVersionMessage,
  platformTag,
  releaseBase,
  downloadBases,
  baseLabel,
  assetUrls,
  exeRelPath,
  exePath,
  resolvePayload,
  payloadOk,
  compareVersions,
  readModulesStamp,
  resolveReuseSource,
  minSpeedBps,
  probeMs,
  fmtMB,
  fmtSpeed,
  sha256File,
  parseHashFor,
  parseManifest,
  resolveExpectedHash,
  downloadToFile,
  downloadAssetFile,
  fetchManifest,
  resolveLatestVersion,
  extractZip,
  extractZipInProc, // 测试直接测第三段兜底
  isPayloadRel,
  listPayloadFiles,
  verifyModuleFiles,
  moduleFailureWhy,
  stageModule,
  installModules,
  ensure,
  busyMessage,
  rmLeftovers,
};
