// test/性能测试 batch-bound.mjs：批量执行能省多少往返——上限与时间账。
//
// batch 的收益来自「少几个 LLM 往返」，而往返只在相邻调用互不依赖时才省得掉。
// 三步收口：
//   1. 连续只读单调用串——只有串内才可能合并；每批 k 条的往返削减上限
//      （假设串内互不依赖，偏乐观）；
//   2. 相邻只读对的真依赖代理——命令字面上带着上一条结果 token 的合不了；
//      可合并的对按**不重叠**贪心配对（A-B、B-C 不能各算一次）；
//   3. 时间账——省下的直调轮耗时，减去脚本轮更贵的生成成本。脚本轮耗时给
//      三档假设（乐观 / codemode 实测中位 / 实测均值），再看「强制 only」
//      （合并不掉的轮也得写脚本）把收益吃掉多少。
//
// 「合格轮」= 恰好 1 条只读 bash 直调。任何别的工具轮（含 codemode、含别的
// 工具）都打断串——中间隔一次 read 也可能是一次依赖。
//
// 用法：node "test/性能测试/batch-bound.mjs" [--since=YYYY-MM] [--sessions=<dir>]
// 只读；只输出聚合数字。
import {
  bashCalls,
  commandOf,
  dependsOn,
  hasCodemode,
  isWrite,
  listSessions,
  mean,
  options,
  pad,
  pct,
  quantile,
  scanSession,
  sessionsRoot,
} from "./lib.mjs";

const opt = options();
const files = listSessions(sessionsRoot(opt.sessions), opt.since);

let toolTurns = 0; // 含工具调用的轮
let bashTurns = 0; // 含 bash 直调的轮
let bashCount = 0; // bash 直调数
let roCount = 0; // 其中只读
let llmMs = 0;
const runs = []; // 每条串（≥2 条）= 合格轮数组 [{ cmd, result, ms, dep }]，dep = 字面依赖上一条
const plainMs = []; // 恰好 1 条 bash 直调的轮耗时
const codeMs = []; // codemode 轮耗时

for (const file of files) {
  const { turns, results, llmMs: fileLlmMs } = scanSession(file);
  llmMs += fileLlmMs;
  let current = []; // 当前串
  const closeRun = () => {
    if (current.length >= 2) runs.push(current);
    current = [];
  };
  for (const turn of turns) {
    toolTurns++;
    if (hasCodemode(turn)) {
      codeMs.push(turn.ms);
      closeRun();
      continue;
    }
    const calls = bashCalls(turn);
    if (calls.length > 0) {
      bashTurns++;
      bashCount += calls.length;
      roCount += calls.filter((c) => !isWrite(commandOf(c))).length;
    }
    const single = turn.calls.length === 1 && calls.length === 1;
    if (!single) {
      closeRun();
      continue;
    }
    plainMs.push(turn.ms);
    const cmd = commandOf(calls[0]);
    const result = results.get(calls[0].id);
    if (isWrite(cmd) || !result) {
      closeRun();
      continue;
    }
    const last = current[current.length - 1];
    current.push({ cmd, result: result.text, ms: turn.ms, dep: last ? dependsOn(last.cmd, last.result, cmd) : false });
  }
  closeRun();
}

const inRuns = runs.reduce((a, r) => a + r.length, 0);
const adjacent = runs.reduce((a, r) => a + r.length - 1, 0);
const dependent = runs.reduce((a, r) => a + r.filter((t) => t.dep).length, 0);
const saved = (k) => runs.reduce((a, r) => a + r.length - Math.ceil(r.length / k), 0);
// 不重叠贪心配对：从串头起，相邻对可合并就配走，否则右移一位
let pairs = 0;
let pairMs = 0;
for (const r of runs) {
  let i = 1;
  while (i < r.length) {
    if (r[i].dep) {
      i++;
      continue;
    }
    pairs++;
    pairMs += r[i - 1].ms + r[i].ms;
    i += 2;
  }
}

const totalS = llmMs / 1000;
const plainMedian = quantile(plainMs, 0.5);
const plainMean = mean(plainMs);
const codeMedian = quantile(codeMs, 0.5);
const codeMean = mean(codeMs);
// 强制 only 时合并不掉、却也得写成脚本的轮数（合并掉的每对出 1 个脚本轮，成本已在毛收益里扣过）
const forcedTurns = toolTurns - 2 * pairs;
// [档名, 脚本两调用轮耗时(ms), 单轮写脚本多付的生成成本(ms)]；档名等宽，便于逐档对照
const scenarios = [
  ["乐观（脚本轮只比直调多 1s）", plainMedian + 1000, 1000],
  ["实测（codemode 轮中位）", codeMedian, codeMedian - plainMedian],
  ["实测（codemode 轮均值）", codeMean, codeMean - plainMean],
];

console.log(`含 bash 的轮: ${bashTurns} | bash 调用: ${bashCount} | 只读调用: ${roCount} (${pct(roCount, bashCount)})`);
console.log(`LLM 总耗时(s): ${totalS.toFixed(0)} | 含工具调用的轮: ${toolTurns}`);
console.log(
  `单条 bash 直调的普通轮: ${plainMs.length} | 中位 ${plainMedian} ms | 均值 ${plainMean.toFixed(0)} ms ｜ codemode 轮: ${codeMs.length} | 中位 ${codeMedian} ms | 均值 ${codeMean.toFixed(0)} ms`,
);
console.log(
  `连续只读单调用串: ${inRuns} 条调用 (${pct(inRuns, bashCount)}) | ${runs.length} 串 | 平均串长 ${(inRuns / Math.max(1, runs.length)).toFixed(1)}`,
);
console.log(
  "往返削减上限（假设串内互不依赖）: " +
    [2, 3, 4].map((k) => `每批 ${k} 条 −${saved(k)} 轮 (${pct(saved(k), toolTurns)})`).join(" | "),
);
console.log(`串内相邻只读对: ${adjacent} | 字面依赖上一条结果: ${dependent} (${pct(dependent, adjacent)})`);
console.log(`不重叠可合并对: ${pairs} (${pct(pairs, adjacent)} 的相邻对) | 两两合并少 ${pairs} 轮 (${pct(pairs, toolTurns)})`);
console.log("时间账（净省 = 两轮直调实际耗时 − 一个脚本轮）:");
for (const [label, scriptMs, delta] of scenarios) {
  const voluntary = (pairMs - pairs * scriptMs) / 1000;
  const forced = voluntary - (forcedTurns * delta) / 1000;
  console.log(
    `  ${pad(label, 26)} 自愿采用 净省 ${voluntary.toFixed(0).padStart(6)} s (${pct(voluntary, totalS)}) | 强制 only 净省 ${forced.toFixed(0).padStart(6)} s (${pct(forced, totalS)})`,
  );
}
console.log(`  （强制 only：合并不掉的 ${forcedTurns} 轮也得写脚本，每轮多付生成成本）`);
