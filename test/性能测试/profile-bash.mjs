// test/性能测试 profile-bash.mjs：bash 用量画像——bash 在真实会话里是什么样子。
//
// 「优化 bash 值不值」先得知道钱花在哪：调用占比、耗时分布（对照 LLM 轮
// 耗时）、输出大小分布、命令分级（多少能走零 spawn 快路径）、每轮发几条。
// 这里的数是其余四个脚本的分母——batch 上限、codemode 采用率、输出字节、
// 轮询占用都回到这里对账。
//
// 用法：node "test/性能测试/profile-bash.mjs" [--since=YYYY-MM] [--sessions=<dir>]
// 只读；只输出聚合数字。
import {
  LEVEL_NAMES,
  bashCalls,
  classifyLevel,
  commandOf,
  fmtBytes,
  listSessions,
  monthOf,
  options,
  pct,
  quantile,
  scanSession,
  sessionsRoot,
  top,
  verbOf,
} from "./lib.mjs";

const opt = options();
const files = listSessions(sessionsRoot(opt.sessions), opt.since);

let allCalls = 0; // 全部直调工具调用（codemode 嵌套调用不可见，不计）
let llmMs = 0; // 全部 assistant 消息耗时
let bashMs = 0; // bash 结果耗时之和
let isError = 0;
const durations = []; // bash 结果耗时
const sizes = []; // bash 结果字节
const turnMs = []; // 含 bash 的轮耗时
const perTurn = new Map(); // 一轮里 bash 调用数 → 轮数
const levels = { L0: 0, L1: 0, L2: 0, L3: 0 };
const levelMs = { L0: 0, L1: 0, L2: 0, L3: 0 };
const verbs = new Map();
const byMonth = new Map(); // 月 → { ms[], bytes[] }

for (const file of files) {
  const month = monthOf(file);
  const { turns, results, llmMs: fileLlmMs } = scanSession(file);
  llmMs += fileLlmMs;
  for (const turn of turns) {
    allCalls += turn.calls.length;
    const calls = bashCalls(turn);
    if (calls.length === 0) continue;
    perTurn.set(calls.length, (perTurn.get(calls.length) ?? 0) + 1);
    turnMs.push(turn.ms);
    for (const call of calls) {
      const r = results.get(call.id);
      if (!r) continue; // 没有结果的调用（中止/分叉截断）不进分布
      const cmd = commandOf(call);
      const bytes = Buffer.byteLength(r.text, "utf8");
      durations.push(r.ms);
      bashMs += r.ms;
      sizes.push(bytes);
      if (r.isError) isError++;
      const level = classifyLevel(cmd);
      levels[level]++;
      levelMs[level] += r.ms;
      const verb = verbOf(cmd);
      verbs.set(verb, (verbs.get(verb) ?? 0) + 1);
      const rec = byMonth.get(month) ?? { ms: [], bytes: [] };
      rec.ms.push(r.ms);
      rec.bytes.push(bytes);
      byMonth.set(month, rec);
    }
  }
}

const n = durations.length;
const totalBytes = sizes.reduce((a, b) => a + b, 0);
const bigBytes = sizes.filter((s) => s > 16384).reduce((a, b) => a + b, 0);

console.log(`会话: ${files.length} | 工具调用(直调): ${allCalls} | bash(有结果): ${n} (${pct(n, allCalls)})`);
console.log(
  `bash 耗时(ms): 中位 ${quantile(durations, 0.5)} | p75 ${quantile(durations, 0.75)} | p90 ${quantile(durations, 0.9)} | p99 ${quantile(durations, 0.99)} | 最大 ${Math.max(0, ...durations)}`,
);
console.log(`带 bash 的 LLM 轮耗时(ms): 中位 ${quantile(turnMs, 0.5)} | p75 ${quantile(turnMs, 0.75)} | p90 ${quantile(turnMs, 0.9)}`);
console.log(
  `输出(bytes): 中位 ${fmtBytes(quantile(sizes, 0.5))} | p75 ${fmtBytes(quantile(sizes, 0.75))} | p90 ${fmtBytes(quantile(sizes, 0.9))} | p99 ${fmtBytes(quantile(sizes, 0.99))} | 最大 ${fmtBytes(Math.max(0, ...sizes))}`,
);
console.log(
  `输出 >16KB 的调用: ${pct(sizes.filter((s) => s > 16384).length, n)} | 但占全部输出字节: ${pct(bigBytes, totalBytes)} | >50KB: ${pct(sizes.filter((s) => s > 51200).length, n)}`,
);
console.log(`错误率: ${pct(isError, n)}`);
console.log(
  "命令分级: " +
    Object.keys(levels)
      .map((k) => `${k} ${LEVEL_NAMES[k]} ${levels[k]} (${pct(levels[k], n)})`)
      .join(" | "),
);
console.log("各级总耗时(s): " + Object.entries(levelMs).map(([k, v]) => `${k}=${(v / 1000).toFixed(0)}`).join(" "));
console.log(
  `LLM 总耗时(s): ${(llmMs / 1000).toFixed(0)} | bash 总耗时(s): ${(bashMs / 1000).toFixed(0)} | bash 占比 ${pct(bashMs, llmMs + bashMs)}`,
);
console.log(
  "每轮 bash 调用数: " +
    [...perTurn.entries()]
      .sort((a, b) => a[0] - b[0])
      .slice(0, 8)
      .map(([k, v]) => `${k}个:${v}`)
      .join("  "),
);
console.log("去 cd 前缀后的首词 Top36: " + top(verbs, 36));
console.log(
  "按月: " +
    [...byMonth.entries()]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([m, r]) => `${m}: n=${r.ms.length} 中位${quantile(r.ms, 0.5)}ms/${fmtBytes(quantile(r.bytes, 0.5))}`)
      .join(" | "),
);
