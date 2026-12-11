// test/性能测试 lib.mjs：会话画像脚本的公共件。
//
// profile-bash / batch-bound / codemode-adoption / output-tokens / polling
// 五个脚本共用：会话根定位、JSONL 遍历、单文件投影、分位数、命令分类。
// 分类规则（只读 / 必须 bash / 四级）只在这里定义一份——各脚本的口径必须
// 同源，否则跨脚本对账（如 batch 上限 × 时间账）会对不上。
//
// 口径：只读，不写任何文件；只输出聚合数字，不输出命令/结果正文。
// 参数（各脚本通用）：--sessions=<dir> 指定会话根；--since=YYYY-MM 只看该
// 日期之后的会话（按文件名时间戳比较）。
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

/** 解析通用参数。 */
export function options(argv = process.argv.slice(2)) {
  const opt = { since: undefined, sessions: undefined };
  for (const a of argv) {
    if (a.startsWith("--since=")) opt.since = a.slice("--since=".length);
    else if (a.startsWith("--sessions=")) opt.sessions = a.slice("--sessions=".length);
  }
  return opt;
}

/**
 * 会话根：--sessions > PI_CODING_AGENT_SESSION_DIR > <agent 目录>/sessions
 * （agent 目录取 PI_CODING_AGENT_DIR，默认 ~/.pi/agent）。settings.json 的
 * sessionDir 不读——用到它的人自己传 --sessions。
 */
export function sessionsRoot(explicit) {
  if (explicit) return expandHome(explicit);
  const env = process.env.PI_CODING_AGENT_SESSION_DIR;
  if (env && env.trim()) return expandHome(env);
  const agent = process.env.PI_CODING_AGENT_DIR ?? path.join(os.homedir(), ".pi", "agent");
  return path.join(expandHome(agent), "sessions");
}

/** pi 惯例：路径支持 `~` 前缀。 */
function expandHome(p) {
  if (p === "~") return os.homedir();
  if (p.startsWith("~/") || p.startsWith("~\\")) return path.join(os.homedir(), p.slice(2));
  return p;
}

/**
 * 遍历会话 JSONL（含子代理会话；*.tasks.jsonl 是 095-1 台账，排除）。
 * since 按文件名比较——文件名以 ISO 时间戳开头，字典序即时间序；不以
 * 数字开头的异常文件名在给了 since 时一并排除。
 */
export function listSessions(root, since) {
  // 根不存在必须报错：静默输出全 0 会被当成「没有瓶颈」
  if (!fs.existsSync(root)) {
    console.error(`FATAL: 会话根不存在: ${root}（用 --sessions=<dir> 指定）`);
    process.exit(2);
  }
  const out = [];
  const walk = (dir) => {
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of entries) {
      const p = path.join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.name.endsWith(".jsonl") && !e.name.endsWith(".tasks.jsonl")) {
        if (since && !(e.name >= since)) continue;
        out.push(p);
      }
    }
  };
  walk(root);
  return out;
}

/**
 * 一个会话文件的紧凑投影。
 * turns：含工具调用的 assistant 消息，按文件序（= 时间序）；
 * results：toolCallId → 结果；llmMs：全部 assistant 消息耗时之和（含纯文本轮）。
 * 分叉会话的公共前缀会重复计入——画像看的是量级，不追求去重。
 */
export function scanSession(file) {
  const turns = [];
  const results = new Map();
  let llmMs = 0;
  let text;
  try {
    text = fs.readFileSync(file, "utf8");
  } catch {
    return { turns, results, llmMs };
  }
  for (const line of text.split("\n")) {
    if (!line) continue;
    let o;
    try {
      o = JSON.parse(line);
    } catch {
      continue; // 坏行跳过
    }
    if (o.type !== "message") continue;
    const m = o.message;
    if (m.role === "assistant") {
      if (typeof m.durationMs === "number") llmMs += m.durationMs;
      const calls = Array.isArray(m.content) ? m.content.filter((c) => c.type === "toolCall") : [];
      if (calls.length > 0) turns.push({ model: String(m.model ?? "?"), ms: m.durationMs ?? 0, calls });
    } else if (m.role === "toolResult") {
      const body = Array.isArray(m.content) ? m.content.map((c) => c.text ?? "").join("\n") : "";
      results.set(m.toolCallId, { toolName: m.toolName, text: body, isError: m.isError === true, ms: m.durationMs ?? 0 });
    }
  }
  return { turns, results, llmMs };
}

/** 一轮里的 bash 直调。codemode 脚本里的嵌套调用在 transcript 里不可见，不计。 */
export const bashCalls = (turn) => turn.calls.filter((c) => c.name === "bash");
/** 轮里是否有 codemode 调用。 */
export const hasCodemode = (turn) => turn.calls.some((c) => c.name === "codemode");
/** bash 调用的命令正文（没有 command 参数时为空串）。 */
export const commandOf = (call) => String(call.arguments?.command ?? "");
/** 会话文件的月份（文件名前 7 字符）；异常文件名记 "?"。 */
export const monthOf = (file) => path.basename(file).match(/^\d{4}-\d{2}/)?.[0] ?? "?";

/** 去掉前导 `cd X &&` / `cd X ;` 前缀。 */
export function stripCdPrefix(cmd) {
  let s = String(cmd ?? "").trim();
  for (;;) {
    const m = s.match(/^cd\s+(?:"[^"]*"|'[^']*'|\S+)\s*(&&|;)\s*/);
    if (!m) return s;
    s = s.slice(m[0].length);
  }
}

/** 命令各段的首词（小写、去路径、去引号）；cd 段不计。分级与首词统计共用。 */
function stageVerbs(stripped) {
  const segs = stripped
    .split(/2>&1|\||&&|\|\||;/)
    .map((s) => s.trim())
    .filter((s) => s && !/^cd\s/.test(s));
  return segs
    .map((s) => (s.match(/^[A-Za-z0-9_.\\/"]+|'[^']*'/)?.[0] ?? "").replace(/^.*[\\/]/, "").replace(/^["']/, "").toLowerCase())
    .filter(Boolean);
}

/** 命令首词（去过 cd 前缀）；只剩 cd 的记 "(cd-only)"。 */
export const verbOf = (cmd) => stageVerbs(stripCdPrefix(cmd))[0] ?? "(cd-only)";

/** 可在进程内零 spawn 实现的命令（fastsh 内建清单的子集）——L0/L2 分级用。 */
const CORE = new Set([
  "ls", "cat", "head", "tail", "wc", "grep", "rg", "find", "fd", "echo", "pwd", "sort", "uniq", "sed",
  "awk", "jq", "diff", "stat", "du", "basename", "dirname", "true", "false", "test", "[", "cut", "tr",
  "which", "date", "env", "printenv", "seq", "md5sum", "sha256sum", "xargs", "tee", "nl", "iconv",
  "realpath", "readlink", "sha1sum", "hostname", "whoami", "mkdir", "rm", "cp", "mv", "touch",
]);

/** 只有真 bash 才能可靠执行的构造（逐条列出，避免长正则误判）——命中即 L3。 */
const BASH_ONLY = [
  /\$\(/, // 命令替换 $(...)
  /`/, // 反引号
  /\b(for|while|until)\b.*\bdo\b/,
  /\bif\b.*\bthen\b/,
  /\bcase\b.*\besac\b/,
  /\bfunction\b|\(\)\s*\{/, // 函数定义
  /<\(/, // 进程替换
  /<</, // heredoc
  /\b(trap|local|declare|readonly|mapfile|readarray|eval|exec|jobs|wait|alias|history|shopt|pushd|popd)\b/,
  /\bset\s-[aeu]/,
  /\$\{[#?!\$@*]|\$\(\(/, // ${#x} ${!x} $(( 算术
  /\|\&/,
  /\[\[/,
  /\bsource\b/,
  /\{[^\n}]*\.\.[^\n}]*\}/, // 大括号展开 {1..5}
];

/** 有副作用嫌疑的调用——批量/并行前不能当「只读」。 */
const WRITE = [
  /\bsed\b[^|;&]*\s-i\b/,
  />>|(?<![0-9&])>(?![&=])/,
  /\b(rm|mv|cp|mkdir|touch|tee|chmod|ln)\b/,
  /\b(python[0-9.]*|node|npm|pnpm|cargo|rustc|git|gh|bd|pip|uv|taskkill|reg|netstat)\b/,
  /\bsleep\b|\buntil\b|\bfor\b.*\bdo\b/,
  /\bxargs\b/,
];

export const isBashOnly = (cmd) => BASH_ONLY.some((re) => re.test(cmd));
export const isWrite = (cmd) => WRITE.some((re) => re.test(cmd));

export const LEVEL_NAMES = {
  L0: "纯内建管道",
  L1: "单外部命令",
  L2: "组合（cd&& / 管道 / &&）",
  L3: "必须 bash",
};

/**
 * 命令分级——估「零 spawn 快路径」能盖住多少调用：
 *   L0 纯内建管道 / L1 单外部命令 / L2 组合（cd&&、管道、&&）/ L3 必须 bash。
 * 是静态启发式：L2 把「首词是普通命令名」的一律算作引擎可解析，偏乐观。
 */
export function classifyLevel(cmd) {
  const c = String(cmd ?? "").trim();
  const stripped = stripCdPrefix(c);
  const vs = stageVerbs(stripped);
  if (isBashOnly(c)) return "L3";
  if (vs.length > 0 && vs.every((v) => CORE.has(v)) && !/&&|\|\||;|>/.test(stripped)) return "L0";
  if (vs.length === 1 && /^[A-Za-z0-9_./"-]+\s+[^|;&`$]*$/.test(stripped)) return "L1";
  if (vs.length > 0 && vs.every((v) => CORE.has(v) || /^[a-z0-9_.-]+$/.test(v))) return "L2";
  return "L3";
}

/** 实义 token：≥4 字符的标识符/路径片段。 */
const tokens = (s) => new Set(String(s ?? "").match(/[A-Za-z0-9_][A-Za-z0-9_./\\-]{3,}/g) ?? []);

/**
 * 真依赖代理：b 的命令里出现了「a 的结果里有、a 的命令里没有」的 token。
 * 只认字面证据——语义依赖（比如 b 做不做取决于 a 成不成）认不出来，
 * 所以判「可预先计划」的一侧偏乐观，给 batch 收益当上限用。
 */
export function dependsOn(prevCmd, prevResult, cmd) {
  const prevCmdTokens = tokens(prevCmd);
  const prevResultTokens = tokens(prevResult);
  for (const t of tokens(cmd)) {
    if (prevResultTokens.has(t) && !prevCmdTokens.has(t)) return true;
  }
  return false;
}

/** 分位数（最近秩）；空数组返回 NaN。 */
export function quantile(arr, p) {
  if (arr.length === 0) return NaN;
  const s = [...arr].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.floor(s.length * p))];
}

export const mean = (arr) => arr.reduce((a, b) => a + b, 0) / Math.max(1, arr.length);
export const pct = (n, d) => `${((n / Math.max(1, d)) * 100).toFixed(1)}%`;
export const fmtBytes = (b) => (b >= 1048576 ? `${(b / 1048576).toFixed(1)}MB` : `${(b / 1024).toFixed(1)}KB`);

/** 按显示宽度右侧补空格到 n 列（CJK 计 2 列）——padEnd 对中文标签会错位。 */
export function pad(s, n) {
  let width = 0;
  for (const ch of s) width += ch.codePointAt(0) > 0x2e7f ? 2 : 1;
  return s + " ".repeat(Math.max(0, n - width));
}

/** Map<key, count> 按计数降序取前 n，格式 "k:v k:v"。 */
export function top(map, n) {
  return [...map.entries()]
    .sort((a, b) => b[1] - a[1])
    .slice(0, n)
    .map(([k, v]) => `${k}:${v}`)
    .join(" ");
}
