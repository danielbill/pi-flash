// test/性能测试 output-tokens.mjs：工具输出的字节都花在哪，顺带数乱码。
//
// 「输出蒸馏」该做在哪，看总量不看调用数：bash 调用多但单次小，可能远不如
// 某个搜索工具的几次大结果。第二段数 bash 结果里的 U+FFFD（非 UTF-8 输出被
// 替换——中文 Windows 上 powershell / tasklist / reg 的 GBK 输出、grep 读
// GBK 旧文件），并给出来源命令首词。
//
// 用法：node "test/性能测试/output-tokens.mjs" [--since=YYYY-MM] [--sessions=<dir>]
// 只读；只输出聚合数字。
import {
  commandOf,
  fmtBytes,
  listSessions,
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

const byTool = new Map(); // 工具名 → { n, bytes, sizes }
let bashResults = 0;
let garbled = 0;
const garbledVerbs = new Map();

for (const file of files) {
  const { turns, results } = scanSession(file);
  const cmds = new Map(); // toolCallId → 命令
  for (const turn of turns) for (const c of turn.calls) cmds.set(c.id, commandOf(c));
  for (const [id, r] of results) {
    const bytes = Buffer.byteLength(r.text, "utf8");
    const rec = byTool.get(r.toolName) ?? { n: 0, bytes: 0, sizes: [] };
    rec.n++;
    rec.bytes += bytes;
    rec.sizes.push(bytes);
    byTool.set(r.toolName, rec);
    if (r.toolName !== "bash") continue;
    bashResults++;
    if (!r.text.includes("\uFFFD")) continue;
    garbled++;
    const verb = cmds.has(id) ? verbOf(cmds.get(id)) : "(未知)";
    garbledVerbs.set(verb, (garbledVerbs.get(verb) ?? 0) + 1);
  }
}

const total = [...byTool.values()].reduce((a, r) => a + r.bytes, 0);

console.log(`工具结果总字节: ${fmtBytes(total)} | 按工具（总量降序 Top14）:`);
for (const [name, r] of [...byTool.entries()].sort((a, b) => b[1].bytes - a[1].bytes).slice(0, 14)) {
  console.log(
    `   ${name.padEnd(22)} 次数 ${String(r.n).padStart(5)} | 合计 ${fmtBytes(r.bytes).padStart(8)} | 占比 ${pct(r.bytes, total).padStart(5)} | 中位 ${fmtBytes(quantile(r.sizes, 0.5)).padStart(8)} | p90 ${fmtBytes(quantile(r.sizes, 0.9)).padStart(8)}`,
  );
}
console.log(`bash 结果数: ${bashResults} | 含 U+FFFD 替换字符的: ${garbled} (${((garbled / Math.max(1, bashResults)) * 100).toFixed(2)}%)`);
console.log("乱码来源命令首词: " + top(garbledVerbs, 15));
