// test/性能测试 codemode-adoption.mjs：codemode 的真实采用率。
//
// pi 自带 codemode：模型写一段脚本调多个工具，天然就是 batch（还能串依赖、
// 在脚本里过滤输出），所以 PF 不必再造批量工具。但「能力在」不等于「在用」
// ——本脚本量的是后者：多少轮用了、主力模型用不用、用了的脚本批量了几次。
//
// 口径注意：脚本里的 tools.x( 是按源码静态数的，`.map(x => tools.bash(x))`
// 这种循环只记 1 次、实际执行 N 次——所以批量度是下限。
//
// 用法：node "test/性能测试/codemode-adoption.mjs" [--since=YYYY-MM] [--sessions=<dir>]
// 只读；只输出聚合数字。
import {
  fmtBytes,
  listSessions,
  monthOf,
  options,
  pct,
  quantile,
  scanSession,
  sessionsRoot,
  top,
} from "./lib.mjs";

const opt = options();
const files = listSessions(sessionsRoot(opt.sessions), opt.since);

const toolNames = new Map();
let turns = 0; // 含工具调用的轮
let codeTurns = 0; // 用了 codemode 的轮
let codeCalls = 0;
let codeErr = 0;
const nested = []; // 每个脚本里的 tools.x( 次数（有结果的）
const nestedBash = [];
const resultSizes = [];
let parallel = 0; // 用了 Promise.all / allSettled 的脚本数
const scriptTools = new Map();
const byModel = new Map(); // 模型 → { turns, codeTurns }
const byMonth = new Map();

for (const file of files) {
  const month = monthOf(file);
  const { turns: sessionTurns, results } = scanSession(file);
  const scripts = new Map(); // codemode 调用 id → { nested, bash, parallel }
  for (const turn of sessionTurns) {
    turns++;
    let model = byModel.get(turn.model);
    if (!model) byModel.set(turn.model, (model = { turns: 0, codeTurns: 0 }));
    let mon = byMonth.get(month);
    if (!mon) byMonth.set(month, (mon = { turns: 0, codeTurns: 0 }));
    model.turns++;
    mon.turns++;
    let hasCode = false;
    for (const c of turn.calls) {
      toolNames.set(c.name, (toolNames.get(c.name) ?? 0) + 1);
      if (c.name !== "codemode") continue;
      hasCode = true;
      codeCalls++;
      const src = typeof c.arguments === "string" ? c.arguments : String(c.arguments?.code ?? "");
      const used = [...src.matchAll(/tools\.([A-Za-z0-9_]+)\s*\(/g)].map((x) => x[1]);
      for (const t of used) scriptTools.set(t, (scriptTools.get(t) ?? 0) + 1);
      scripts.set(c.id, {
        nested: used.length,
        bash: used.filter((t) => t === "bash").length,
        parallel: /Promise\.(all|allSettled)\s*\(/.test(src),
      });
    }
    if (hasCode) {
      codeTurns++;
      model.codeTurns++;
      mon.codeTurns++;
    }
  }
  for (const [id, r] of results) {
    if (r.toolName !== "codemode") continue;
    if (r.isError) codeErr++;
    resultSizes.push(Buffer.byteLength(r.text, "utf8"));
    const rec = scripts.get(id);
    if (!rec) continue;
    nested.push(rec.nested);
    nestedBash.push(rec.bash);
    if (rec.parallel) parallel++;
  }
}

console.log(`工具调用总数(直调): ${[...toolNames.values()].reduce((a, b) => a + b, 0)}`);
console.log("工具名分布 Top15: " + top(toolNames, 15));
console.log(`含工具调用的轮: ${turns} | 用了 codemode 的轮: ${codeTurns} (${pct(codeTurns, turns)}) | 只直调的轮: ${pct(turns - codeTurns, turns)}`);
console.log(`codemode 调用数: ${codeCalls} | 出错: ${codeErr} (${pct(codeErr, codeCalls)})`);
console.log(
  `每个脚本里的 tools.x( 次数(下限): 中位 ${quantile(nested, 0.5)} | p75 ${quantile(nested, 0.75)} | p90 ${quantile(nested, 0.9)} | 最大 ${Math.max(0, ...nested)}`,
);
console.log(`其中 bash 次数: 中位 ${quantile(nestedBash, 0.5)} | p75 ${quantile(nestedBash, 0.75)} | p90 ${quantile(nestedBash, 0.9)}`);
console.log(
  `脚本里只有 0~1 次调用的: ${pct(nested.filter((x) => x <= 1).length, nested.length)} | 用了 Promise.all 的脚本: ${pct(parallel, nested.length)}`,
);
console.log(`codemode 结果大小: 中位 ${fmtBytes(quantile(resultSizes, 0.5))} | p90 ${fmtBytes(quantile(resultSizes, 0.9))}`);
console.log("脚本里调用的工具 Top10: " + top(scriptTools, 10));
console.log("按模型（轮数 ≥ 30）:");
for (const [model, r] of [...byModel.entries()].sort((a, b) => b[1].turns - a[1].turns)) {
  if (r.turns < 30) continue;
  console.log(`   ${model.padEnd(46)} 轮 ${String(r.turns).padStart(6)} | codemode 轮占比 ${pct(r.codeTurns, r.turns)}`);
}
console.log(
  "按月: " +
    [...byMonth.entries()]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([m, r]) => `${m}: 轮${r.turns} codemode轮${pct(r.codeTurns, r.turns)}`)
      .join(" | "),
);
