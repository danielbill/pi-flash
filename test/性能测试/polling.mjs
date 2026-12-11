// test/性能测试 polling.mjs：模型自己写轮询等服务，占掉多少时间。
//
// 对应 fastsh 的 session.wait_for（就绪即通知）这类提案：模型没有「等就绪」
// 的原语时，会写 until / while / sleep 循环去探。量它占总时长的比例，判断
// 值不值得给原语。探活命令（curl / netstat / tasklist…）单列——它们大多不是
// 轮询，只作参照。
//
// 用法：node "test/性能测试/polling.mjs" [--since=YYYY-MM] [--sessions=<dir>]
// 只读；只输出聚合数字。
import {
  bashCalls,
  commandOf,
  listSessions,
  options,
  pad,
  pct,
  quantile,
  scanSession,
  sessionsRoot,
} from "./lib.mjs";

/** 轮询形态 → 类名；按顺序首个命中为准。 */
const POLL = [
  [/\buntil\b[\s\S]*\bdone\b/, "until 轮询"],
  [/\bwhile\b[\s\S]*\bdone\b/, "while 轮询"],
  [/\bfor\b[\s\S]*\bsleep\b[\s\S]*\bdone\b/, "for+sleep 循环"],
  [/^\s*sleep\s+\d/i, "裸 sleep"],
];
const PROBE = /\b(curl|netstat|tasklist|taskkill|invoke-webrequest|wget|test-netconnection|reg\b|sc\b query|wmic|ps\b|jobs\b|lsof)\b/i;

const opt = options();
const files = listSessions(sessionsRoot(opt.sessions), opt.since);

let llmMs = 0;
let bashCount = 0;
let bashMs = 0;
const byKind = new Map(); // 类名 → { n, ms, all[] }
let probeCount = 0;
let probeMs = 0;

for (const file of files) {
  const { turns, results, llmMs: fileLlmMs } = scanSession(file);
  llmMs += fileLlmMs;
  for (const turn of turns) {
    for (const call of bashCalls(turn)) {
      const r = results.get(call.id);
      if (!r) continue;
      bashCount++;
      bashMs += r.ms;
      const cmd = commandOf(call);
      const kind = POLL.find(([re]) => re.test(cmd))?.[1];
      if (kind) {
        const rec = byKind.get(kind) ?? { n: 0, ms: 0, all: [] };
        rec.n++;
        rec.ms += r.ms;
        rec.all.push(r.ms);
        byKind.set(kind, rec);
      }
      if (PROBE.test(cmd)) {
        probeCount++;
        probeMs += r.ms;
      }
    }
  }
}

const pollCount = [...byKind.values()].reduce((a, r) => a + r.n, 0);
const pollMs = [...byKind.values()].reduce((a, r) => a + r.ms, 0);

console.log(`LLM 总耗时(s): ${(llmMs / 1000).toFixed(0)} | bash 总耗时(s): ${(bashMs / 1000).toFixed(0)} | bash 调用: ${bashCount}`);
console.log(
  `轮询类调用合计: ${pollCount} 次 | ${(pollMs / 1000).toFixed(0)} s | 占 bash 耗时 ${pct(pollMs, bashMs)} | 占 LLM+bash 总耗时 ${pct(pollMs, llmMs + bashMs)}`,
);
console.log(`含探活命令（curl/netstat/tasklist…）的调用: ${probeCount} 次 | ${(probeMs / 1000).toFixed(0)} s`);
console.log("轮询明细:");
for (const [kind, r] of byKind) {
  console.log(`   ${pad(kind, 16)} 次数 ${String(r.n).padStart(4)} | 合计 ${(r.ms / 1000).toFixed(0).padStart(5)} s | 中位 ${quantile(r.all, 0.5)} ms`);
}
