// 048 会话共享 node 子进程（P1）：PF 多会话共车的 pi 入口脚本。
//
// 设计：docs/模块设计/048-会话共享node子进程.md §2.1/2.2；信封编解码的
// Rust 侧在 crates/pi-link/src/protocol/envelope.rs（两侧形状必须一致）。
//
// ══ 镜像来源（vendor pi 升级时必 diff，复核清单见 docs/agents/pi-rpc.md
//    「共享 node 子进程」节）══
// 1. dist/modes/rpc/rpc-mode.js —— handleCommand 命令分发 / extension UI
//    context / bindExtensions / prompt preflight / 退出语义。本文件的
//    Controller 是它的 1:1 参数化镜像（output→按 sid 信封写出，
//    session→controller.runtime.session，runtimeHost→controller.runtime）。
//    陷阱注释全部随行保留。
// 2. dist/main.js createRuntime 工厂（~L545-790）—— services + session
//    组装。RPC 形状简化：projectTrusted 按非交互口径（无 trust 门）、
//    无 interactive 分支（firstTimeSetup/主题选择器/missing-cwd 交互）。
//    HTTP 代理链（applyHttpProxySettings/configureHttpDispatcher）必须
//    保留——PF 设置页代理经此生效。
//
// 用法：node multiplex.mjs <pi_dist_abs>
//
// stdin JSONL（宿主 → pi）：
//   {"v":1,"sid":"...","cmd":{...}}          会话命令（含 extension_ui_response，
//                                            按 cmd.id 关联阻塞请求）
//   {"v":1,"ctrl":"session_new","sid":...,"params":{...}}
//   {"v":1,"ctrl":"session_close","sid":...}
//   {"v":1,"ctrl":"ping","id":...}
//   {"v":1,"ctrl":"shutdown"}
//   {"v":1,"ctrl":"prewarm","params":{cwd,extensions?,noExtensions?}}
//                                            深度预热：不建会话，只付进程内一次性装载成本
// params：{cwd(必填), sessionFile?(有=resume/无=新建落盘), sessionDir?,
//          extensions?[绝对路径], noExtensions?, tools?[数组], excludeTools?,
//          noTools?("all"|"builtin"), model?("provider/id"), provider?,
//          thinking?, models?(scope 数组),
//          unknownFlags?(成对数组 [[名(不带 --), 值]]；pi 侧 for-of 逐对解构，
//                       如 ["mcp-config", 路径] —— --mcp-config 通道),
//          env?(进程级注入；同车 env 冲突由宿主池键 env 指纹规避), name?}
//
// stdout JSONL（pi → 宿主）：
//   {"v":1,"sid":"...","ev":{...}}           会话事件/响应（内层 = rpc wire 行，
//                                            与单会话协议逐字节同形）
//   {"v":1,"ctrl":"ready","pid":N}           就绪（import 完成、stdin 接好）
//   {"v":1,"ctrl":"pong","id":...}
//   {"v":1,"ctrl":"session_new_done","sid":...,"ok":B,"error"?}
//   {"v":1,"ctrl":"session_closed","sid":...,"ok":B,"error"?}
//   {"v":1,"ctrl":"error","error":...}       信封层解析失败（行级，不影响进程）
//   {"v":1,"ctrl":"fatal","error":...}       进程级致命（多在退出前最后一条）
//   {"v":1,"ctrl":"prewarm_done","ok":B,"ms":N,"error"?}  深度预热回执（ms = 耗时）
//
// stderr：诊断（diagnosticsToStderr）与扩展 console.error，宿主恒 piped+尾缓冲。

import { join } from "node:path";
import { pathToFileURL } from "node:url";

const piDist = process.argv[2];
if (!piDist) {
  console.error("usage: node multiplex.mjs <pi_dist_abs>");
  process.exit(1);
}
const imp = (p) => import(pathToFileURL(join(piDist, p)).href);

// ── pi 内部件装载（升级复核：与 main.js 头部 import 对账）──
const { toJsonEvent } = await imp("modes/json-event.js");
const { attachJsonlLineReader, serializeJsonLine } = await imp("modes/rpc/jsonl.js");
const {
  flushRawStdout,
  takeOverStdout,
  waitForRawStdoutBackpressure,
  writeRawStdout,
} = await imp("core/output-guard.js");
const { writeDiagnosticsToStderr } = await imp("modes/diagnostics-stderr.js");
const { getAgentDir } = await imp("config.js");
const { createAgentSessionRuntime } = await imp("core/agent-session-runtime.js");
const {
  createAgentSessionFromServices,
  createAgentSessionServices,
} = await imp("core/agent-session-services.js");
const { SessionManager } = await imp("core/session-manager.js");
const { SettingsManager } = await imp("core/settings-manager.js");
const {
  collectSettingsDiagnostics,
  deduplicateDiagnostics,
} = await imp("core/settings-diagnostics.js");
const {
  applyHttpProxySettings,
  configureHttpDispatcher,
} = await imp("core/http-dispatcher.js");
const { builtInExtensions } = await imp("extensions/index.js");
const { runMigrations } = await imp("migrations.js");
const {
  hasTrustRequiringProjectResources,
  ProjectTrustStore,
} = await imp("core/trust-manager.js");
const { resolveCliModel, resolveModelScopeWithDiagnostics } = await imp(
  "core/model-resolver.js",
);
// 深度预热件（2026-12-10）：两者已被 agent-session-services.js 静态依赖，
// 这里只是取引用，零额外装载。
const { ModelRuntime } = await imp("core/model-runtime.js");
const { DefaultResourceLoader } = await imp("core/resource-loader.js");
// 包解析（npm:/git: 源，真机 reload 吃 6~41s 的嫌疑之一：git fetch 不走
// fetch/dns，慢 IO 看门狗抓不到）
const { DefaultPackageManager } = await imp("core/package-manager.js");
// 分段仪（2026-12-13 定位用）：`createAgentSessionServices` 内部只做两件慢活
// （ModelRuntime.create + DefaultResourceLoader.reload），但它在 pi 里，拿不到
// 分段数。此处裹一层 prototype，把两半各自耗时记进环形缓冲，建会话时随
// `create-phases` 一并吐出。只计时，不改语义。
const innerTimings = [];
const rememberInner = (k, ms) => {
  innerTimings.push(`${k}=${Math.round(ms)}`);
  if (innerTimings.length > 200) innerTimings.splice(0, innerTimings.length - 200);
};
// 有些诊断值不是毫秒（清单、逐源拆分），得原样落字符串，不能走 Math.round。
const rememberRaw = (k, v) => {
  innerTimings.push(`${k}=${v}`);
  if (innerTimings.length > 200) innerTimings.splice(0, innerTimings.length - 200);
};
const shortPath = (p) =>
  String(p ?? "")
    .replace(/\\/g, "/")
    .split("/")
    .filter(Boolean)
    .pop() ?? "-";
{
  const origReload = DefaultResourceLoader.prototype.reload;
  DefaultResourceLoader.prototype.reload = async function (...args) {
    const t = performance.now();
    try {
      return await origReload.apply(this, args);
    } finally {
      rememberInner(`loader.reload`, performance.now() - t);
    }
  };
  const origCreate = ModelRuntime.create;
  ModelRuntime.create = async function (...args) {
    const t = performance.now();
    try {
      return await origCreate.apply(this, args);
    } finally {
      rememberInner(`ModelRuntime.create`, performance.now() - t);
    }
  };
  // reload 内部细分（2026-12-13）：真机 create 的 services 阶段 6.0s / 21.7s /
  // 41.5s 全在 reload 里，得知道是 npm/git 包解析、扩展 TS 装载还是技能扫描。
  // 只计时，不改语义——方法不存在就跳过（升级后静态兜底）。
  const wrapAsync = (proto, method, key) => {
    const orig = proto?.[method];
    if (typeof orig !== "function") return;
    proto[method] = async function (...args) {
      const t = performance.now();
      try {
        return await orig.apply(this, args);
      } finally {
        rememberInner(key, performance.now() - t);
      }
    };
  };
  wrapAsync(DefaultPackageManager?.prototype, "resolvePackageSources", "pkg.srcs");
  wrapAsync(SettingsManager?.prototype, "reload", "settings.reload");
  wrapAsync(DefaultResourceLoader?.prototype, "loadFinalExtensionSet", "ext.load");
  wrapAsync(DefaultResourceLoader?.prototype, "updateSkillsFromPaths", "skills.scan");
  // 慢步骤点名（2026-12-13）：包源解析里到底是目录递归扫（collectPackageResources）
  // 还是逐包版本核对/现装现升。只记 ≥80ms 的，键如 `walk:modern-web-guidance=840`。
  const wrapSlow = (proto, method, key, label, limit = 80) => {
    const orig = proto?.[method];
    if (typeof orig !== "function") return;
    proto[method] = function (...args) {
      const t = performance.now();
      const done = () => {
        const ms = performance.now() - t;
        if (ms >= limit) rememberInner(`${key}:${label(args)}`, ms);
      };
      let res;
      try {
        res = orig.apply(this, args);
      } catch (e) {
        done();
        throw e;
      }
      if (res && typeof res.then === "function") return res.finally(done);
      done();
      return res;
    };
  };
  wrapSlow(DefaultPackageManager?.prototype, "collectPackageResources", "walk", (a) => shortPath(a[0]), 20);
  wrapSlow(
    DefaultPackageManager?.prototype,
    "installedNpmMatchesConfiguredVersion",
    "npmver",
    (a) => a[0]?.name ?? shortPath(a[1]),
  );
  wrapSlow(DefaultPackageManager?.prototype, "resolveExtensionSources", "extsrc", (a) => `n${a[0]?.length ?? 0}`);
}
// 包源解析缓存（2026-12-13）：`packageManager.resolve()` 每次 create 都把 9 个
// npm:/git: 包源重走一遍——`installedNpmMatchesConfiguredVersion` 逐包读
// package.json，`collectPackageResources` 递归扫各包的 extensions/skills/
// prompts/themes 目录（真机 `pkg.srcs=1469~2634ms`，占预热合流之后 create
// 总时长的 85~90%，是剩下的大头）。结果对「同一 cwd/agentDir + 信任态 +
// settings.json 未变」恒定，故按该指纹缓存整份解析产物；命中直接 deep clone
// 返回（调用方只读遍历）。带 onMissing 回调（缺包交互语义）或带安装失败的
// 结果不缓存，宁慢勿误；settings 一改指纹就变，自然失效。
const pkgResolveCache = new Map();
const fsx = await import("node:fs");
// 文件指纹（mtime:size），失败记 "-"（= 缓存永不命中，宁慢勿误）。
const stamp = (p) => {
  try {
    const s = fsx.statSync(p);
    return `${s.mtimeMs}:${s.size}`;
  } catch {
    return "-";
  }
};
{
  const origPkgResolve = DefaultPackageManager?.prototype?.resolve;
  if (typeof origPkgResolve === "function") {
    DefaultPackageManager.prototype.resolve = async function (onMissing) {
      const sm = this.settingsManager;
      const key = [
        this.cwd ?? "",
        this.agentDir ?? "",
        sm?.projectTrusted ? "t" : "f",
        stamp(join(this.agentDir ?? "", "settings.json")),
        stamp(join(this.cwd ?? "", ".pi", "settings.json")),
        // 装上/卸掉/升级包会重写 npm 清单（不改 settings.json）→ 单靠 settings
        // 指纹会让缓存留旧扩展清单，这里把 manifest 一并计入指纹。
        stamp(join(this.agentDir ?? "", "npm", "package.json")),
      ].join("\0");
      if (!onMissing && pkgResolveCache.has(key)) {
        rememberInner("pkg.resolve.hit", 0);
        return structuredClone(pkgResolveCache.get(key));
      }
      const t = performance.now();
      const res = await origPkgResolve.call(this, onMissing);
      rememberInner("pkg.resolve", performance.now() - t);
      if (!onMissing && (res?.installFailures?.length ?? 0) === 0) {
        pkgResolveCache.set(key, structuredClone(res));
        if (pkgResolveCache.size > 4) pkgResolveCache.delete(pkgResolveCache.keys().next().value);
      }
      return res;
    };
  }
  // `-e` 临时源解析同样每 create 一遍。真机 `pkg.srcs=1469~3544ms` 就是它：
  // 清单里夹着 git:/npm: 临时源（如 `git:github.com/...`），temporary 作用域下
  // 每次都要 `refreshTemporaryGitSource`/版本核对（联网）；本地目录源还会走
  // collectPackageResources 递归扫。故按「cwd + agentDir + 信任态 + 源清单 +
  // 临时源目录指纹」缓存整份结果。临时装目录一变指纹就变（PF 更新插件后），
  // 安装失败的结果不缓存。
  const extSrcCache = new Map();
  // 每个本地源的解析耗时（排查「17 个本地路径为何能吃 1.5~3.3s」用）。
  const extSrcParts = [];
  const hash8 = (s) => {
    let h = 0;
    for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0;
    return (h >>> 0).toString(36).slice(0, 6);
  };
  const origLocalSrc = DefaultPackageManager?.prototype?.resolveLocalExtensionSource;
  if (typeof origLocalSrc === "function") {
    DefaultPackageManager.prototype.resolveLocalExtensionSource = function (...args) {
      const t = performance.now();
      try {
        return origLocalSrc.apply(this, args);
      } finally {
        extSrcParts.push(`${shortPath(args[0]?.path)}=${Math.round(performance.now() - t)}`);
      }
    };
  }
  const origExtSrc = DefaultPackageManager?.prototype?.resolveExtensionSources;
  if (typeof origExtSrc === "function") {
    DefaultPackageManager.prototype.resolveExtensionSources = async function (sources, options) {
      const list = Array.isArray(sources) ? sources.map(String) : [];
      const sm = this.settingsManager;
      // 方案名仅供排查（一眼看出清单里还有没有 git:/npm: 临时源）。
      // 注意 `c:\...` 这类盘符也会命中 `^[a-z]+:`，必须先当本地路径排掉。
      const scheme = (s) =>
        /^[a-z]:[\\/]/i.test(s) ? "local" : (/^([a-z]+):/i.exec(s)?.[1] ?? "local").toLowerCase();
      // 键用**排序后**的清单：PF 侧清单来自哈希集合，顺序可变，顺序不影响结果。
      // 临时源（git:/npm:）装到 agentDir/tmp/extensions，其指纹一并计入。
      const key = list.length
        ? [
            this.cwd ?? "",
            this.agentDir ?? "",
            sm?.projectTrusted ? "t" : "f",
            [...list].sort().join("\0"),
            stamp(join(this.agentDir ?? "", "tmp", "extensions")),
          ].join("\u0001")
        : "";
      if (key && extSrcCache.has(key)) {
        rememberInner("extsrc.hit", 0);
        return structuredClone(extSrcCache.get(key));
      }
      rememberRaw(
        "extsrc.scheme",
        [...new Set(list.map(scheme))].join("+") || "-",
      );
      const t = performance.now();
      extSrcParts.length = 0;
      const res = await origExtSrc.call(this, sources, options);
      const ms = performance.now() - t;
      rememberInner("extsrc", ms);
      if (ms >= 200 && extSrcParts.length) {
        const rows = extSrcParts.map((s) => s.split("=")).sort((a, b) => Number(b[1]) - Number(a[1]));
        const sum = rows.reduce((n, [, v]) => n + Number(v), 0);
        const top = rows
          .slice(0, 6)
          .map(([n, v]) => `${n}:${v}`)
          .join(",");
        rememberRaw("extsrc.parts", top);
        rememberRaw("extsrc.sum", `${sum}/${extSrcParts.length}`);
      }
      if (!key) rememberInner("extsrc.nokey", 0);
      else if ((res?.installFailures?.length ?? 0) === 0) {
        rememberRaw("extsrc.k", hash8([...list].sort().join("\0")));
        extSrcCache.set(key, structuredClone(res));
        if (extSrcCache.size > 4) extSrcCache.delete(extSrcCache.keys().next().value);
      } else rememberInner("extsrc.fails", res.installFailures.length);
      return res;
    };
  }
}
// 慢 IO 捕获（2026-12-13 定位用）：真机 `loader.reload` 单次吃到 21.5s（≈ Windows
// 连接超时 TCP SYN 上限），但不抛错、不打日志。裹 fetch / dns.lookup，超过阈值
// 就打一条 `slow-io` diag（带调用栈前几帧）指名元凶；常态零额外开销。
const SLOW_IO_MS = 5000;
const slowIo = (kind, what, t, stack) => {
  const ms = Math.round(performance.now() - t);
  if (ms < SLOW_IO_MS) return;
  emitDiag("-", "slow-io", { kind, what: String(what).slice(0, 160), ms, at: stack });
};
const stackOf = () =>
  String(new Error().stack ?? "")
    .split("\n")
    .slice(2, 5)
    .map((s) => s.trim().replace(/^at /, ""))
    .join(" < ") || "-";
{
  const origFetch = globalThis.fetch;
  if (typeof origFetch === "function") {
    globalThis.fetch = async function (...args) {
      const t = performance.now();
      const stack = stackOf();
      const url = String(args[0]?.url ?? args[0] ?? "");
      try {
        const r = await origFetch.apply(this, args);
        slowIo("fetch", `${url} -> ${r?.status}`, t, stack);
        return r;
      } catch (e) {
        slowIo("fetch", `${url} ERR ${e?.code ?? e?.name ?? e}`, t, stack);
        throw e;
      }
    };
  }
  // CJS 对象赋值才生效（ESM 命名空间只读）。
  const { createRequire } = await import("node:module");
  const req = createRequire(import.meta.url);
  const dns = req("node:dns");
  const origLookup = dns.lookup;
  dns.lookup = function (hostname, ...rest) {
    const t = performance.now();
    const stack = stackOf();
    const cb = rest[rest.length - 1];
    if (typeof cb === "function") {
      rest[rest.length - 1] = (err, ...res) => {
        slowIo("dns", `${hostname}${err ? ` ERR ${err.code ?? err.message}` : ""}`, t, stack);
        cb(err, ...res);
      };
    }
    return origLookup.call(this, hostname, ...rest);
  };
  // 裸 socket（不走 fetch 的 http/https / net 客户端）也要能被抓：从
  // `connect` 到 `connect`/`error` 超阈值就报，host:port 直接点名。
  const net = req("node:net");
  const origConnect = net.Socket.prototype.connect;
  net.Socket.prototype.connect = function (...args) {
    const t = performance.now();
    const stack = stackOf();
    const opt = args[0];
    const target =
      typeof opt === "object" && opt !== null
        ? `${opt.host ?? opt.path ?? "?"}:${opt.port ?? ""}`
        : `${args[1] ?? "?"}:${opt ?? ""}`;
    const done = (how) =>
      slowIo("socket", `${target} ${how}`, t, stack);
    this.once("connect", () => done("ok"));
    this.once("error", (e) => done(`ERR ${e?.code ?? e?.message}`));
    return origConnect.apply(this, args);
  };
}
import * as crypto from "node:crypto";

// stdout 归 pi 协议独占（RPC 同款）：console.log 等全部改道 stderr。
takeOverStdout();

const agentDir = getAgentDir();
/** 会话表：sid → Controller。 */
const sessions = new Map();
/** 建会话中的 sid（并发防御：同 sid 重复 session_new 拒绝）。 */
const pendingNew = new Set();
/** 建会话期间的来件暂存（048-P2c 分发竞态修复）：Controller.create 要
 *  加载全部扩展+解析模型+开会话文件（数秒），期间 sid 不在 sessions 表——
 *  读者回调是 void 脱手逐行并发，紧随 session_new 的宿主命令
 *  （open 路径 spawn 一返回就发 GetMessages/GetState）会命中
 *  `sessions.get(sid)=undefined` 拿到 Unknown session 错回执：消息投影
 *  永远不落地（导航/内容区历史空白、get_state 空）。建完统一放行。
 *  只暂存目标会话的命令，其余会话的并发不受影响。 */
const deferredBySid = new Map();
/** 生命周期互斥链：session_new / session_close 串行（避免 close 撞上
 *  在建、重建窗口表状态交错；命令面仍并发）。 */
let lifecycleChain = Promise.resolve();
/** sid 建会话未完成 → 暂存此命令（建完由 drainDeferred 放行）。 */
function deferWhileBuilding(sid, run) {
  let q = deferredBySid.get(sid);
  if (!q) {
    q = [];
    deferredBySid.set(sid, q);
  }
  q.push(run);
}
/** 建会话收场（成败都算）：按序放行暂存命令——失败时命令拿到
 *  Unknown session 错回执（诚实语义），成功时正常执行。 */
function drainDeferred(sid) {
  const q = deferredBySid.get(sid);
  if (!q) return;
  deferredBySid.delete(sid);
  for (const run of q) void (async () => run())();
}
/** 诊断去重键（AgentSessionRuntime.takeUnreportedDiagnostics 同款语义在
 *  进程级做一遍：同 type+message 的诊断只发一次 stderr）。 */
const reportedDiagnosticKeys = new Set();

const emit = (obj) => writeRawStdout(serializeJsonLine(obj));
const emitEv = (sid, ev) => emit({ v: 1, sid, ev });
const emitCtrl = (obj) => emit({ v: 1, ...obj });
/** 诊断线（048-P2c ③：共车下 fire-and-forget UI 全灭）——走控制面
 *  ctrl=diag，宿主适配线程转 ext-ui.log（stdout 协议面不混体面）。
 *  轻量常驻：每会话 `ext-loader` 一行 + 前 3 次 `ui-call` + 绑定错误。 */
const emitDiag = (sid, what, extra) =>
  emitCtrl({ ctrl: "diag", sid, what, ...(extra ?? {}) });

function reportDiagnostics(diagnostics) {
  // 去重后写 stderr（stdout 是协议面，绝不混入）。
  const fresh = deduplicateDiagnostics(diagnostics).filter((d) => {
    const key = `${d.type}\0${d.message}`;
    if (reportedDiagnosticKeys.has(key)) return false;
    reportedDiagnosticKeys.add(key);
    return true;
  });
  if (fresh.length > 0) writeDiagnosticsToStderr(fresh);
}

// ══════════════════════════════════════════════════════════════════
// Controller：一个会话实例 = runtime（AgentSessionRuntime）+ 事件订阅 +
// extension UI context + 命令分发。镜像 rpc-mode.js。
// ══════════════════════════════════════════════════════════════════
class Controller {
  sid;
  runtime = null;
  unsubscribe = null;
  unsubscribeBackpressure = null;
  /** 阻塞 UI 请求挂起点（per session——共享进程下绝不能进程级共享）。
   *  pi 对每个阻塞请求持有到应答为止；并行工具可各自门出一个请求。 */
  pendingExtensionRequests = new Map();
  /** 在途命令数（prompt 未 settle 也算）。session_close 不看它（宿主显式
   *  动作）；ctx.shutdown 请求（shutdownRequested）仍按 rpc-mode 语义等空闲。 */
  activeCommands = 0;
  /** 扩展 ctx.shutdown() 请求位。rpc-mode：等 input ready + 无在途命令 + idle。 */
  shutdownRequested = false;
  disposed = false;

  constructor(sid) {
    this.sid = sid;
  }

  get session() {
    return this.runtime?.session ?? null;
  }

  /** main.js createRuntime 工厂的 RPC 简化镜像：组装段整体作为 factory
   *  闭包交给 createAgentSessionRuntime——fork/new/switch 重跑是它的
   *  设计用途（闭包捕获 params 资源装载面，rtOptions 带新 cwd/sessionManager）。
   *  params 见文件头注释。 */
  static async create(sid, params) {
    const c = new Controller(sid);
    await c.#buildRuntime(params);
    return c;
  }

  async #buildRuntime(params) {
    const cwd = params.cwd;
    if (!cwd || typeof cwd !== "string") {
      throw new Error("session_new requires params.cwd");
    }
    // 分段计时（2026-12-13：「会话打开后历史/导航/底栏一起不出」定位用）。
    // 只发一条 diag，够判断瓶颈落在装载面还是模型面；不改变任何行为。
    const tBuild = performance.now();
    const innerFrom = innerTimings.length;
    const phases = [];
    const lap = (k) => phases.push(`${k}=${Math.round(performance.now() - tBuild)}`);
    // per-session env（PF_SESSION_KEY 等会话级标识）：进程级注入，同车
    // 冲突由宿主池键（env 指纹）规避——048 §2.3。
    if (params.env && typeof params.env === "object") {
      for (const [k, v] of Object.entries(params.env)) {
        if (typeof v === "string") process.env[k] = v;
      }
    }
    // runMigrations：幂等且便宜（迁移完成即 no-op），main.js 同位。
    runMigrations(cwd);
    // bootstrap：代理设置在 services 之前（main.js 同序）。
    const bootstrapSettingsManager = SettingsManager.create(cwd, agentDir, {
      projectTrusted: false,
    });
    applyHttpProxySettings(bootstrapSettingsManager.getGlobalSettings().httpProxy);
    configureHttpDispatcher();
    reportDiagnostics(collectSettingsDiagnostics(bootstrapSettingsManager));
    lap("settings");

    // sessionManager：有 sessionFile = resume（PF --session 形状），否则新建。
    const sessionDir = params.sessionDir ?? undefined;
    const sessionManager = params.sessionFile
      ? SessionManager.open(params.sessionFile, sessionDir)
      : SessionManager.create(cwd, sessionDir);
    lap("sessionManager");
    if (params.name) {
      sessionManager.appendSessionInfo(String(params.name));
    }

    // 非 RPC 交互无 trust 门（pi-rpc.md 实测口径）：按资源有无自动信任。
    // 资源装载面闭包捕获：fork/new/switch 重跑 factory 时复用。
    const trustStore = new ProjectTrustStore(agentDir);
    const sessionCwd = sessionManager.getCwd();
    const projectTrusted =
      trustStore.get(sessionCwd) ?? !hasTrustRequiringProjectResources(sessionCwd);
    const extensionFactories = [...builtInExtensions];
    const resolvedExtensionPaths = params.extensions ?? [];

    const createRuntime = async ({ cwd, sessionManager, sessionStartEvent }) => {
      const settingsManager = SettingsManager.create(cwd, agentDir, { projectTrusted });
      const services = await createAgentSessionServices({
        cwd,
        agentDir,
        settingsManager,
        modelRuntimeSignal: AbortSignal.timeout(15_000),
        extensionFlagValues: params.unknownFlags,
        resourceLoaderOptions: {
          additionalExtensionPaths: resolvedExtensionPaths,
          noExtensions: params.noExtensions ?? undefined,
          extensionFactories,
        },
      });
      lap("services");
      // 每会话 services 就绪后按其设置刷新 dispatcher 空闲超时（main.js 同款）。
      configureHttpDispatcher(services.settingsManager.getHttpIdleTimeoutMs());
      const extRes = services.resourceLoader.getExtensions();
      this._extInfo = {
        loaded: (extRes.extensions ?? []).length,
        paths: (extRes.extensions ?? []).map((e) => String(e.path ?? e.name ?? "?")),
        errors: (extRes.errors ?? []).map((e) => `${e.path}: ${e.error}`),
      };
      emitDiag(this.sid, "ext-loader", this._extInfo);
      reportDiagnostics([
        ...services.diagnostics,
        ...collectSettingsDiagnostics(settingsManager),
        ...services.resourceLoader.getExtensions().errors.map(({ path, error }) => ({
          type: "error",
          message: `Failed to load extension "${path}": ${error}`,
        })),
        ...(services.resourceLoader.getExtensions().warnings ?? []).map(({ path, warning }) => ({
          type: "warning",
          message: `Extension package "${path}": ${warning}`,
        })),
      ]);

      // buildSessionOptions 的 RPC 简化镜像（main.js ~L392-491）：模型解析 /
      // thinking / 工具面。scopedModels 与 main.js 同源（--models 或 settings
      // enabledModels）——set_model 可用快照与 cycle 依赖它。
      const modelPatterns =
        params.models ?? services.settingsManager.getEnabledModels();
      const { scopedModels, diagnostics: modelScopeDiagnostics } =
        modelPatterns && modelPatterns.length > 0
          ? await resolveModelScopeWithDiagnostics(modelPatterns, services.modelRuntime, {
              signal: AbortSignal.timeout(15_000),
            })
          : { scopedModels: [], diagnostics: [] };
      reportDiagnostics(modelScopeDiagnostics);
      lap(`modelScope(n=${modelPatterns?.length ?? 0})`);

      const options = {};
      let cliThinkingFromModel = false;
      if (params.model) {
        // "provider/id" 形状由宿主拆好传 provider+model；也容忍 model 内嵌 "/"。
        let provider = params.provider;
        let modelId = params.model;
        if (!provider && typeof modelId === "string" && modelId.includes("/")) {
          const i = modelId.indexOf("/");
          provider = modelId.slice(0, i);
          modelId = modelId.slice(i + 1);
        }
        const resolved = resolveCliModel({
          cliProvider: provider,
          cliModel: modelId,
          cliThinking: params.thinking,
          inlineApiKey: false,
          modelRuntime: services.modelRuntime,
        });
        if (resolved.warning) {
          reportDiagnostics([{ type: "warning", message: resolved.warning }]);
        }
        if (resolved.error) {
          throw new Error(resolved.error);
        }
        if (resolved.model) {
          options.model = resolved.model;
          // "--model <pattern>:<thinking>" 简写（main.js 同款）。
          if (!params.thinking && resolved.thinkingLevel) {
            options.thinkingLevel = resolved.thinkingLevel;
            cliThinkingFromModel = true;
          }
        }
      }
      if (scopedModels.length > 0) {
        options.scopedModels = scopedModels.map((sm) => ({
          model: sm.model,
          thinkingLevel: sm.thinkingLevel,
        }));
      }
      if (params.thinking) {
        options.thinkingLevel = params.thinking;
      }
      if (params.noTools) {
        options.noTools = params.noTools === "builtin" ? "builtin" : "all";
      }
      if (params.tools) {
        options.tools = [...params.tools];
      }
      if (params.excludeTools) {
        options.excludeTools = [...params.excludeTools];
      }

      const created = await createAgentSessionFromServices({
        services,
        sessionManager,
        sessionStartEvent,
        model: options.model,
        thinkingLevel: options.thinkingLevel,
        scopedModels: options.scopedModels,
        tools: options.tools,
        excludeTools: options.excludeTools,
        noTools: options.noTools,
        customTools: undefined,
      });
      lap("session");
      // CLI thinking 收敛（main.js 同款）：模型自带 thinking 档要显式落地。
      const cliThinkingOverride = params.thinking !== undefined || cliThinkingFromModel;
      if (created.session.model && cliThinkingOverride) {
        created.session.setThinkingLevel(created.session.thinkingLevel);
      }
      if (created.modelFallbackMessage && created.session.model) {
        reportDiagnostics([{ type: "warning", message: created.modelFallbackMessage }]);
      }
      return { ...created, services, diagnostics: [] };
    };
    this.runtime = await createAgentSessionRuntime(createRuntime, {
      cwd: sessionManager.getCwd(),
      agentDir,
      sessionManager,
    });
    lap("runtime");
    emitDiag(this.sid, "create-phases", {
      total: Math.round(performance.now() - tBuild),
      phases: phases.join(" "),
      inner: innerTimings.slice(innerFrom).join(" ") || "-",
    });
  }

  /** 镜像 rpc-mode rebindSession：订阅前移到 bind 之前（#10470：扩展
   *  session_start 期事件要达宿主）；backpressure 挂 stdio 写。 */
  async rebindSession() {
    const session = this.runtime.session;
    this.unsubscribe?.();
    this.unsubscribeBackpressure?.();
    this._uiCalls ??= 0;

    this.unsubscribe = session.subscribe((event) => {
      emitEv(this.sid, toJsonEvent(event));
      if (event.type === "agent_settled") {
        this.checkShutdownRequested();
      }
    });
    this.unsubscribeBackpressure = session.agent.subscribe(async () => {
      await waitForRawStdoutBackpressure();
    });
    await session.bindExtensions({
      uiContext: this.uiContext(),
      mode: "rpc",
      commandContextActions: {
        waitForIdle: () => session.waitForIdle(),
        newSession: async (options) => this.runtime.newSession(options),
        fork: async (entryId, forkOptions) => {
          const result = await this.runtime.fork(entryId, forkOptions);
          return { cancelled: result.cancelled };
        },
        navigateTree: async (targetId, options) => {
          const result = await session.navigateTree(targetId, {
            summarize: options?.summarize,
            customInstructions: options?.customInstructions,
            replaceInstructions: options?.replaceInstructions,
            label: options?.label,
          });
          return { cancelled: result.cancelled };
        },
        switchSession: async (sessionPath, options) => {
          return this.runtime.switchSession(sessionPath, options);
        },
        reload: async () => {
          await session.reload();
        },
      },
      shutdownHandler: () => {
        // 扩展 ctx.shutdown()：该会话请求收车。共车进程不整体退——
        // 语义降级为「关本会话」（048 §3.4：会话退役 = close 实例）。
        this.shutdownRequested = true;
        setImmediate(() => this.checkShutdownRequested());
      },
      onError: (err) => {
        emitDiag(this.sid, "bind-ext-error", {
          path: String(err.extensionPath ?? ""),
          event: String(err.event ?? ""),
          error: String(err.error ?? ""),
        });
        emitEv(this.sid, {
          type: "extension_error",
          extensionPath: err.extensionPath,
          event: err.event,
          error: err.error,
        });
      },
    });
  }

  /** 镜像 rpc-mode createExtensionUIContext：阻塞件（select/confirm/input/
   *  editor）挂 pendingExtensionRequests 等宿主 extension_ui_response；
   *  fire-and-forget（notify/setStatus/setWidget/setTitle/set_editor_text）
   *  发出即忘。TUI 专属槽位照 rpc-mode 口径置空/降级。 */
  uiContext() {
    // 共车陷阱（048-P2c ③）：对象字面量的普通方法（setStatus/notify/…）
    // 被扩展以 `ui.setStatus(...)` 调用时 `this` = ui 对象而非 Controller；
    // 旧代码 `emitEv(this.sid, …)` 取到 `sid=undefined` → JSON 丢掉该键 →
    // 宿主 decode 按 BadShape 静默丢（只有 rpc_log 有痕迹），于是
    // fire-and-forget 全灭、而阻塞件（箭头函数，this 词法=Controller）照常。
    // 统一锚到 ctl，别再用 this 取会话身份。
    const ctl = this;
    // 048-P2c ③ 探针：只留前 3 次 ui.* 调用——「调了没发 / 根本没调」
    // 一步分得开，又不会按会话刷屏（回归时先看这三行）。
    const note = (m, k) => {
      if ((ctl._uiCalls ?? 0) >= 3) return;
      ctl._uiCalls = (ctl._uiCalls ?? 0) + 1;
      emitDiag(ctl.sid, "ui-call", { method: m, key: k ?? null });
    };
    const createDialogPromise = (opts, defaultValue, request, parseResponse) => {
      if (opts?.signal?.aborted) return Promise.resolve(defaultValue);
      const id = crypto.randomUUID();
      return new Promise((resolve, reject) => {
        let timeoutId;
        const cleanup = () => {
          if (timeoutId) clearTimeout(timeoutId);
          opts?.signal?.removeEventListener("abort", onAbort);
          this.pendingExtensionRequests.delete(id);
        };
        const onAbort = () => {
          cleanup();
          resolve(defaultValue);
        };
        opts?.signal?.addEventListener("abort", onAbort, { once: true });
        if (opts?.timeout) {
          timeoutId = setTimeout(() => {
            cleanup();
            resolve(defaultValue);
          }, opts.timeout);
        }
        ctl.pendingExtensionRequests.set(id, {
          resolve: (response) => {
            cleanup();
            resolve(parseResponse(response));
          },
          reject,
        });
        note(`dialog:${request.method}`);
        emitEv(ctl.sid, { type: "extension_ui_request", id, ...request });
      });
    };
    const ui = {
      select: (title, options, opts) =>
        createDialogPromise(
          opts,
          undefined,
          { method: "select", title, options, timeout: opts?.timeout },
          (r) => ("cancelled" in r && r.cancelled ? undefined : "value" in r ? r.value : undefined),
        ),
      confirm: (title, message, opts) =>
        createDialogPromise(
          opts,
          false,
          { method: "confirm", title, message, timeout: opts?.timeout },
          (r) => ("cancelled" in r && r.cancelled ? false : "confirmed" in r ? r.confirmed : false),
        ),
      input: (title, placeholder, opts) =>
        createDialogPromise(
          opts,
          undefined,
          { method: "input", title, placeholder, timeout: opts?.timeout },
          (r) => ("cancelled" in r && r.cancelled ? undefined : "value" in r ? r.value : undefined),
        ),
      notify(message, type) {
        note("notify");
        emitEv(ctl.sid, {
          type: "extension_ui_request",
          id: crypto.randomUUID(),
          method: "notify",
          message,
          notifyType: type,
        });
      },
      onTerminalInput() {
        return () => {};
      },
      setStatus(key, text) {
        note("setStatus", key);
        emitEv(ctl.sid, {
          type: "extension_ui_request",
          id: crypto.randomUUID(),
          method: "setStatus",
          statusKey: key,
          statusText: text,
        });
      },
      setWorkingMessage() {},
      setWorkingVisible() {},
      setWorkingIndicator() {},
      setHiddenThinkingLabel() {},
      setWidget(key, content, options) {
        note("setWidget", key);
        if (content === undefined || Array.isArray(content)) {
          emitEv(ctl.sid, {
            type: "extension_ui_request",
            id: crypto.randomUUID(),
            method: "setWidget",
            widgetKey: key,
            widgetLines: content,
            widgetPlacement: options?.placement,
          });
        }
      },
      setFooter() {},
      setHeader() {},
      setTitle(title) {
        note("setTitle");
        emitEv(ctl.sid, {
          type: "extension_ui_request",
          id: crypto.randomUUID(),
          method: "setTitle",
          title,
        });
      },
      async custom() {
        return undefined;
      },
      pasteToEditor(text) {
        ui.setEditorText(text);
      },
      setEditorText(text) {
        emitEv(ctl.sid, {
          type: "extension_ui_request",
          id: crypto.randomUUID(),
          method: "set_editor_text",
          text,
        });
      },
      getEditorText() {
        return "";
      },
      async editor(title, prefill) {
        const id = crypto.randomUUID();
        return new Promise((resolve, reject) => {
          ctl.pendingExtensionRequests.set(id, {
            resolve: (response) => {
              if ("cancelled" in response && response.cancelled) {
                resolve(undefined);
              } else if ("value" in response) {
                resolve(response.value);
              } else {
                resolve(undefined);
              }
            },
            reject,
          });
          emitEv(ctl.sid, { type: "extension_ui_request", id, method: "editor", title, prefill });
        });
      },
      addAutocompleteProvider() {},
      setEditorComponent() {},
      getEditorComponent() {
        return undefined;
      },
      getToolsExpanded() {
        return false;
      },
      setToolsExpanded() {},
    };
    return ui;
  }

  /** 扩展请求的收车检查（rpc-mode 同款）：只在「无在途命令 + idle」时
   *  关本会话。宿主随后可再建同 sid 新实例或任其退役。 */
  checkShutdownRequested() {
    if (
      !this.shutdownRequested ||
      this.disposed ||
      !this.runtime ||
      this.activeCommands > 0 ||
      !this.runtime.session.isIdle
    ) {
      return;
    }
    void closeSession(this.sid, "extension shutdown");
  }

  /** 镜像 rpc-mode handleCommand：switch 全 case。session 每次 contemporary
   *  取 runtime.session（fork/new/switch 后 runtime.session 已更新）。
   *  返回 undefined 的 case（prompt）自己负责回执。 */
  async handleCommand(command) {
    const id = command.id;
    const session = this.runtime.session;
    const success = (data) =>
      data === undefined
        ? { id, type: "response", command: command.type, success: true }
        : { id, type: "response", command: command.type, success: true, data };
    const error = (message) => ({
      id,
      type: "response",
      command: command.type,
      success: false,
      error: message,
    });
    switch (command.type) {
      // ── Prompting ──
      case "prompt": {
        // 立即开跑，权威回执在 preflight 成功后发（handled/queued/started
        // 三值；handled 无轮事件，宿主等待行靠它收场——pi-rpc.md #7）。
        let preflightSucceeded = false;
        this.activeCommands++;
        void session
          .prompt(command.message, {
            images: command.images,
            streamingBehavior: command.streamingBehavior,
            source: "rpc",
            preflightResult: (disposition) => {
              preflightSucceeded = true;
              emitEv(this.sid, success({ disposition }));
            },
          })
          .catch((e) => {
            if (!preflightSucceeded) {
              emitEv(this.sid, error(e.message));
            }
          })
          .finally(() => {
            this.activeCommands--;
            this.checkShutdownRequested();
          });
        return undefined;
      }
      case "steer": {
        const disposition = await session.steer(command.message, command.images, {
          source: "rpc",
        });
        return success({ disposition });
      }
      case "follow_up": {
        const disposition = await session.followUp(command.message, command.images, {
          source: "rpc",
        });
        return success({ disposition });
      }
      case "abort": {
        await session.abort();
        return success();
      }
      case "clear_queue": {
        return success(session.clearQueue());
      }
      case "new_session": {
        const options = command.parentSession
          ? { parentSession: command.parentSession }
          : undefined;
        const result = await this.runtime.newSession(options);
        return success(result);
      }
      // ── State ──
      case "get_state": {
        const state = {
          model: session.model,
          thinkingLevel: session.thinkingLevel,
          isStreaming: session.isStreaming,
          isCompacting: session.isCompacting,
          steeringMode: session.steeringMode,
          followUpMode: session.followUpMode,
          sessionFile: session.sessionFile,
          sessionId: session.sessionId,
          sessionName: session.sessionName,
          autoCompactionEnabled: session.autoCompactionEnabled,
          messageCount: session.messages.length,
          pendingMessageCount: session.pendingMessageCount,
        };
        return success(state);
      }
      // ── Model ──
      case "set_model": {
        // 快照域 = 本进程可用列表；查无即错（"Model not found: " 前缀是
        // app 侧 stale_model 兜底的锚串——pi-rpc.md 升级复核点）。
        const models = session.modelRuntime.getAvailableSnapshot();
        const model = models.find(
          (m) => m.provider === command.provider && m.id === command.modelId,
        );
        if (!model) {
          return error(`Model not found: ${command.provider}/${command.modelId}`);
        }
        await session.setModel(model);
        return success(model);
      }
      case "cycle_model": {
        const result = await session.cycleModel();
        return success(result ?? null);
      }
      case "get_available_models": {
        const models = session.modelRuntime.getAvailableSnapshot();
        return success({ models });
      }
      // ── Thinking ──
      case "set_thinking_level": {
        session.setThinkingLevel(command.level);
        return success();
      }
      case "cycle_thinking_level": {
        const level = session.cycleThinkingLevel();
        return success(level ? { level } : null);
      }
      case "get_available_thinking_levels": {
        const levels = session.getAvailableThinkingLevels();
        return success({ levels });
      }
      // ── Queue Modes ──
      case "set_steering_mode": {
        session.setSteeringMode(command.mode);
        return success();
      }
      case "set_follow_up_mode": {
        session.setFollowUpMode(command.mode);
        return success();
      }
      // ── Compaction ──
      case "compact": {
        const result = await session.compact(command.customInstructions);
        return success(result);
      }
      case "set_auto_compaction": {
        session.setAutoCompactionEnabled(command.enabled);
        return success();
      }
      // ── Retry ──
      case "set_auto_retry": {
        session.setAutoRetryEnabled(command.enabled);
        return success();
      }
      case "abort_retry": {
        session.abortRetry();
        return success();
      }
      // ── Bash ──
      case "bash": {
        const eventResult = await session.extensionRunner.emitUserBash({
          type: "user_bash",
          command: command.command,
          excludeFromContext: command.excludeFromContext ?? false,
          cwd: session.sessionManager.getCwd(),
        });
        if (eventResult?.result) {
          session.recordBashResult(command.command, eventResult.result, {
            excludeFromContext: command.excludeFromContext,
          });
          return success(eventResult.result);
        }
        const result = await session.executeBash(command.command, undefined, {
          excludeFromContext: command.excludeFromContext,
          id,
          operations: eventResult?.operations,
        });
        return success(result);
      }
      case "abort_bash": {
        session.abortBash();
        return success();
      }
      // ── Session ──
      case "get_session_stats": {
        return success(session.getSessionStats());
      }
      case "export_html": {
        const path = await session.exportToHtml(command.outputPath);
        return success({ path });
      }
      case "switch_session": {
        const result = await this.runtime.switchSession(command.sessionPath);
        return success(result);
      }
      case "fork": {
        const result = await this.runtime.fork(command.entryId);
        return success({ text: result.selectedText, cancelled: result.cancelled });
      }
      case "clone": {
        const leafId = session.sessionManager.getLeafId();
        if (!leafId) {
          return error("Cannot clone session: no current entry selected");
        }
        const result = await this.runtime.fork(leafId, { position: "at" });
        return success({ cancelled: result.cancelled });
      }
      case "get_fork_messages": {
        const messages = session.getUserMessagesForForking();
        return success({ messages });
      }
      case "get_entries": {
        const sessionManager = session.sessionManager;
        let entries = sessionManager.getEntries();
        if (command.since !== undefined) {
          const sinceIndex = entries.findIndex((e) => e.id === command.since);
          if (sinceIndex === -1) {
            return error(`Entry not found: ${command.since}`);
          }
          entries = entries.slice(sinceIndex + 1);
        }
        return success({ entries, leafId: sessionManager.getLeafId() });
      }
      case "get_tree": {
        const sessionManager = session.sessionManager;
        return success({
          tree: sessionManager.getTree(),
          leafId: sessionManager.getLeafId(),
        });
      }
      case "get_last_assistant_text": {
        const text = session.getLastAssistantText();
        return success({ text });
      }
      case "set_session_name": {
        const name = command.name.trim();
        if (!name) {
          return error("Session name cannot be empty");
        }
        session.setSessionName(name);
        return success();
      }
      // ── Messages ──
      case "get_messages": {
        return success({ messages: session.messages });
      }
      // ── Commands ──
      case "get_commands": {
        const commands = [];
        for (const command2 of session.extensionRunner.getRegisteredCommands()) {
          commands.push({
            name: command2.invocationName,
            description: command2.description,
            source: "extension",
            sourceInfo: command2.sourceInfo,
          });
        }
        for (const template of session.promptTemplates) {
          commands.push({
            name: template.name,
            description: template.description,
            source: "prompt",
            sourceInfo: template.sourceInfo,
          });
        }
        for (const skill of session.resourceLoader.getSkills().skills) {
          commands.push({
            name: `skill:${skill.name}`,
            description: skill.description,
            source: "skill",
            sourceInfo: skill.sourceInfo,
          });
        }
        return success({ commands });
      }
      default: {
        return error(`Unknown command: ${command.type}`);
      }
    }
  }

  /** 宿主 extension_ui_response 路由（rpc-mode handleInputLine 同款：
   *  按 REQUEST id 关联，不是命令序号）。 */
  resolveUiResponse(response) {
    const pending = this.pendingExtensionRequests.get(response.id);
    if (pending) {
      this.pendingExtensionRequests.delete(response.id);
      pending.resolve(response);
      return true;
    }
    return false;
  }

  /** session_close / 扩展 shutdown 的 dispose 面（rpc-mode shutdown 的
   *  runtime 部分；进程级退出另在 shutdownAll）。 */
  async dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.unsubscribe?.();
    this.unsubscribeBackpressure?.();
    this.unsubscribe = null;
    this.unsubscribeBackpressure = null;
    // 挂起的阻塞请求全部拒绝（等待方 promise reject，pi 语义 dispose 即断）。
    for (const pending of this.pendingExtensionRequests.values()) {
      try {
        pending.reject?.(new Error("session closed"));
      } catch {}
    }
    this.pendingExtensionRequests.clear();
    await this.runtime?.dispose();
  }
}

// ══════════════════════════════════════════════════════════════════
// 控制面
// ══════════════════════════════════════════════════════════════════

/** 深度预热（2026-12-10）：只付进程内**一次性装载成本**，不建会话——
 *  不跑 session_start、不连 MCP、不读会话文件；ModelRuntime 与
 *  ResourceLoader 产物即弃，模块图/转译缓存留在进程里。
 *  实测（vendored pi，真实 11 路径扩展，两个全新进程对照）：首次 reload
 *  2.46~2.83s、同清单第二次 0.08s；ModelRuntime 首建 0.33s、第二次 0.03s。
 *  所以此前「node 起来 45s 后首个 session_new 仍要 3.3s」贵在这里，
 *  不在 node 启动。params 同 session_new 的 cwd/extensions/noExtensions
 *  （同清单才暖到同一批模块）。 */
async function runPrewarm(params) {
  const t0 = performance.now();
  try {
    const cwd =
      typeof params.cwd === "string" && params.cwd ? params.cwd : process.cwd();
    await ModelRuntime.create({
      authPath: join(agentDir, "auth.json"),
      modelsPath: join(agentDir, "models.json"),
      signal: AbortSignal.timeout(15_000),
    });
    const modelMs = Math.round(performance.now() - t0);
    const settingsManager = SettingsManager.create(cwd, agentDir, {
      // 与 Controller.create 同口径取信任态：预热用 false 会解析出**另一套**
      // 资源集（项目级 packages/扩展被屏蔽），既没暖到真会话要的模块图，
      // 也让包源解析缓存（键含信任态）与 create 对不上、首开又付一次全扫。
      projectTrusted:
        new ProjectTrustStore(agentDir).get(cwd) ?? !hasTrustRequiringProjectResources(cwd),
    });
    const loader = new DefaultResourceLoader({
      additionalExtensionPaths: Array.isArray(params.extensions)
        ? params.extensions
        : [],
      noExtensions: params.noExtensions ?? undefined,
      extensionFactories: [...builtInExtensions],
      cwd,
      agentDir,
      settingsManager,
    });
    await loader.reload();
    const extRes = loader.getExtensions();
    const total = Math.round(performance.now() - t0);
    // 2026-12-13：冷/热两半分开可查（真机实测同一进程首轮 20s、后续 3.6s，
    // 要分清是 ModelRuntime 还是 loader）。
    emitDiag("-", "prewarm-phases", {
      modelMs,
      loaderMs: total - modelMs,
      loaded: (extRes.extensions ?? []).length,
    });
    return {
      ok: true,
      ms: total,
      modelMs,
      loaderMs: total - modelMs,
      loaded: (extRes.extensions ?? []).length,
      errors: (extRes.errors ?? []).length,
    };
  } catch (e) {
    return {
      ok: false,
      ms: Math.round(performance.now() - t0),
      error: e instanceof Error ? e.message : String(e),
    };
  }
}

// 预热单飞（2026-12-13 真机实录）：启动期 boot prewarm 与用户首开会话的
// create 会撑车——两轮冷装载并行，各自 5~6s（create-phases 里两条 5.5s
// reload）；且后到的 prewarm 会盖掉前一个等待方的回执（30.8s ack timeout）。
// 这里三件事：
//  ① 同清单重复 prewarm 不开第二辆车（等首批完事，回一条 coalesced 回执）；
//  ② 不同清单的 prewarm 串行等前一个（禁止两轮冷装载抢 CPU）；
//  ③ 同清单预热在飞时 create 先等它——模块图暖了再建，量级 0.5s（冷装 3~6s）。
let prewarmTask = null;
let prewarmKey = null;
const PREWARM_JOIN_CAP_MS = 8000;
const extKeyOf = (params) =>
  JSON.stringify(Array.isArray(params?.extensions) ? params.extensions : []);
/** 等 p 完成，超时返回哨兵（不抛，不抢断 p）。 */
const withCap = (p, ms) =>
  Promise.race([p, new Promise((r) => setTimeout(() => r("__cap__"), ms))]);

/** 深度预热入口（带单飞）。params 同 session_new 的
 * cwd/extensions/noExtensions（同清单才暖到同一批模块）。 */
async function handlePrewarm(params) {
  const key = extKeyOf(params);
  if (prewarmTask && key !== prewarmKey) {
    await withCap(prewarmTask, PREWARM_JOIN_CAP_MS);
  }
  if (prewarmTask && key === prewarmKey) {
    // 同清单在飞：不重复装载，等它出结果后回同一条回执
    const tJoin = performance.now();
    const joined = await prewarmTask;
    emitCtrl({
      ...joined,
      ctrl: "prewarm_done",
      coalesced: true,
      ms: joined?.ms ?? Math.round(performance.now() - tJoin),
    });
    return;
  }
  prewarmKey = key;
  prewarmTask = runPrewarm(params);
  let res;
  try {
    res = await prewarmTask;
  } finally {
    prewarmTask = null;
    prewarmKey = null;
  }
  emitCtrl({ ...res, ctrl: "prewarm_done" });
}

async function handleSessionNew(sid, params) {
  // 048-P2c：占位（pendingNew.add）已由分发器同步完成，这里不再重查——
  // 查了会在链式微任务里把自己拒掉（creation in flight）。
  try {
    // 预热在飞且同清单：先等它（模块图/转译缓存暖了，create 只需 0.5s 量级；
    // 并行跑则是两轮冷装载互抢，实测 5~6s）。超时兑现不抢断预热。
    if (prewarmTask && extKeyOf(params) === prewarmKey) {
      await withCap(prewarmTask, PREWARM_JOIN_CAP_MS);
    }
    const tCreate = performance.now();
    const controller = await Controller.create(sid, params ?? {});
    const createMs = Math.round(performance.now() - tCreate);
    // rebind 回调：fork/new/switch 后 AgentSessionRuntime 自动调。
    controller.runtime.setRebindSession(async () => {
      await controller.rebindSession();
      reportDiagnostics(controller.runtime.takeUnreportedDiagnostics());
    });
    const tRebind = performance.now();
    await controller.rebindSession();
    const rebindMs = Math.round(performance.now() - tRebind);
    sessions.set(sid, controller);
    reportDiagnostics(controller.runtime.takeUnreportedDiagnostics());
    emitDiag(sid, "create", { createMs, rebindMs });
    emitCtrl({ ctrl: "session_new_done", sid, ok: true });
  } catch (e) {
    emitCtrl({
      ctrl: "session_new_done",
      sid,
      ok: false,
      error: e instanceof Error ? e.message : String(e),
    });
  } finally {
    pendingNew.delete(sid);
    // 048-P2c：无论成败，建会话期间的暂存命令都在这里放行——放在
    // finally 保证失败路径也能给宿主诚实回执，不再静默悬空。
    drainDeferred(sid);
  }
}

async function closeSession(sid, reason) {
  const controller = sessions.get(sid);
  if (!controller) {
    emitCtrl({
      ctrl: "session_closed",
      sid,
      ok: false,
      error: `Unknown session: ${sid}${reason ? ` (${reason})` : ""}`,
    });
    return;
  }
  sessions.delete(sid);
  try {
    await controller.dispose();
    emitCtrl({ ctrl: "session_closed", sid, ok: true });
  } catch (e) {
    emitCtrl({
      ctrl: "session_closed",
      sid,
      ok: false,
      error: e instanceof Error ? e.message : String(e),
    });
  }
}

let shuttingDown = false;
async function shutdownAll(exitCode = 0) {
  if (shuttingDown) return;
  shuttingDown = true;
  const jobs = [...sessions.values()].map((c) => c.dispose().catch(() => {}));
  sessions.clear();
  await Promise.allSettled(jobs);
  await flushRawStdout();
  process.exit(exitCode);
}

// ── stdin：信封分发 ──
/** 单条会话命令执行（sessions 表在册才可调；建会话暂存路径也走这里）。
 *  从分发循环抽出：P2c 的暂存放行需要复用同一套 handleCommand + 回执 +
 *  背压语义，不能复制两份。 */
async function dispatchSessionCommand(sid, parsed) {
  const controller = sessions.get(sid);
  if (!controller) {
    emitEv(sid, {
      id: parsed.cmd.id,
      type: "response",
      command: parsed.cmd.type ?? "unknown",
      success: false,
      error: `Unknown session: ${sid}`,
    });
    return;
  }
  if (parsed.cmd.type === "extension_ui_response") {
    controller.resolveUiResponse(parsed.cmd);
    return;
  }
  try {
    const response = await controller.handleCommand(parsed.cmd);
    if (response) {
      emitEv(sid, response);
      await waitForRawStdoutBackpressure();
    }
  } catch (e) {
    emitEv(sid, {
      id: parsed.cmd.id,
      type: "response",
      command: parsed.cmd.type,
      success: false,
      error: e instanceof Error ? e.message : String(e),
    });
    await waitForRawStdoutBackpressure();
  }
}

attachJsonlLineReader(process.stdin, (line) => {
  void (async () => {
    let parsed;
    try {
      parsed = JSON.parse(line);
    } catch (e) {
      emitCtrl({
        ctrl: "error",
        error: `Failed to parse envelope: ${e instanceof Error ? e.message : String(e)}`,
      });
      await waitForRawStdoutBackpressure();
      return;
    }
    if (typeof parsed !== "object" || parsed === null || parsed.v !== 1) {
      emitCtrl({ ctrl: "error", error: "envelope requires {v:1,...}" });
      return;
    }
    const { sid } = parsed;
    if (typeof sid === "string" && sid.length > 0) {
      if (parsed.ctrl === "session_new") {
        // 048-P2c：生命周期串行链 + 建会话暂存命令。占位必须**同步**做：
        // handleSessionNew 挂在链上要等微任务，而宿主紧随 session_new 的
        // 命令信封（open 路径 spawn 一返回就发 GetMessages/GetState）
        // 同拍就到——不同步占位，暂存通道看不见它，照旧打 Unknown
        // session（竞态回归步实测抓过）。
        if (sessions.has(sid)) {
          emitCtrl({
            ctrl: "session_new_done",
            sid,
            ok: false,
            error: `session already exists: ${sid}`,
          });
          return;
        }
        if (pendingNew.has(sid)) {
          emitCtrl({
            ctrl: "session_new_done",
            sid,
            ok: false,
            error: `session creation in flight: ${sid}`,
          });
          return;
        }
        pendingNew.add(sid);
        lifecycleChain = lifecycleChain
          .then(() => handleSessionNew(sid, parsed.params))
          .then(
            () => {},
            () => {},
          );
        return;
      }
      if (parsed.ctrl === "session_close") {
        lifecycleChain = lifecycleChain
          .then(() => closeSession(sid))
          .then(
            () => {},
            () => {},
          );
        return;
      }
      if (parsed.cmd && typeof parsed.cmd === "object") {
        // 048-P2c：建会话中（不在 sessions 表）→ 暂存而非回 Unknown
        // session。建完由 drainDeferred 按到达序放行。
        if (pendingNew.has(sid)) {
          deferWhileBuilding(sid, () => {
            void (async () => {
              try {
                await dispatchSessionCommand(sid, parsed);
              } catch (e) {
                emitEv(sid, {
                  id: parsed.cmd.id,
                  type: "response",
                  command: parsed.cmd.type ?? "unknown",
                  success: false,
                  error: e instanceof Error ? e.message : String(e),
                });
              }
              await waitForRawStdoutBackpressure();
            })();
          });
          return;
        }
        const controller = sessions.get(sid);
        if (!controller) {
          // 未知 sid 只回错不崩（zed：未知 session warn 丢弃——这里宿主
          // 需要回执配对，回 error response 而非静默）。
          emitEv(sid, {
            id: parsed.cmd.id,
            type: "response",
            command: parsed.cmd.type ?? "unknown",
            success: false,
            error: `Unknown session: ${sid}`,
          });
          return;
        }
        await dispatchSessionCommand(sid, parsed);
        return;
      }
      emitCtrl({ ctrl: "error", sid, error: "envelope requires cmd or session ctrl" });
      return;
    }
    // 进程级控制面（无 sid）
    if (parsed.ctrl === "ping") {
      emitCtrl({ ctrl: "pong", id: parsed.id });
      return;
    }
    if (parsed.ctrl === "shutdown") {
      await shutdownAll(0);
      return;
    }
    if (parsed.ctrl === "prewarm") {
      await handlePrewarm(parsed.params ?? {});
      return;
    }
    emitCtrl({ ctrl: "error", error: `unknown control: ${parsed.ctrl ?? "(missing)"}` });
  })().catch((e) => {
    emitCtrl({ ctrl: "fatal", error: e instanceof Error ? e.message : String(e) });
  });
});

console.error("[mux-trace] stdin attached");
// EOF = 全部收车（rpc-mode onInputEnd 同款：PF 停进程 = 关 stdin）。
process.stdin.on("end", () => {
  void shutdownAll(0);
});
process.stdin.on("error", () => {
  void shutdownAll(1);
});

// 信号（rpc-mode 同款：首个信号优雅退，重复信号强杀）。
let signalCount = 0;
for (const signal of ["SIGTERM", "SIGHUP"]) {
  process.on(signal, () => {
    signalCount++;
    if (!shuttingDown) {
      void shutdownAll(signal === "SIGHUP" ? 129 : 143);
    } else if (signalCount > 1) {
      process.exit(signal === "SIGHUP" ? 129 : 143);
    }
  });
}

emitCtrl({ ctrl: "ready", pid: process.pid });

// 事件循环卡顿看门狗（2026-12-13 定位用）：主循环被同步重活挤占时，
// 各会话的建会话/命令回执会被一起拖慢——这里直接量出卡顿时段与幅度，
// 阈值 500ms（正常一帧级抖动不会触发；emit 本身是极短的 raw 写）。
let lagBase = performance.now();
setInterval(() => {
  const now = performance.now();
  const lag = Math.round(now - lagBase - 1000);
  lagBase = now;
  if (lag > 500) emitCtrl({ ctrl: "diag", what: "loop-lag", sid: "-", lag });
}, 1000).unref?.();

// Keep process alive forever
await new Promise(() => {});
