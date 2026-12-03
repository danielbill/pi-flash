// test/048-共车内存 fixture：048 会话共享 node 子进程的验收夹具。
//
// 生成 4 个真实形态 pi 会话（分布在 2 个 cwd，验证 cwd 不在池键里）+ 从
// 真实 pi 会话库拷贝 1 个带 usage 历史的会话（footer/导航完整断言用，
// 头行 cwd 改写为夹具 cwdA，正文不动）。
//
// 会话清单（id → 目标）：
//   a-small → cwdA  T1/T2/T4 主力（~1.5MB）
//   a-mid   → cwdA  大一点（~3MB）
//   b-small → cwdB  跨项目共车证据
//   tiny    → cwdA  T4 崩溃后「干净重建」的开罐会话
//   real    → cwdA  真实历史拷贝（usage/footer）
//
// 用法：node fixture.mjs <root> [realSessionJsonl]
//   无 realSessionJsonl 时自动挑 <repo 会话库> pi-flash 项目组下最新 >1MB
//   会话；找不到就跳过 real（run.sh 对应断言自动降级为记录-only）。
import { mkdirSync, writeFileSync, readFileSync, statSync, readdirSync, existsSync } from "node:fs";
import { join } from "node:path";
import { homedir } from "node:os";

const root = process.argv[2];
if (!root) {
  console.error("usage: node fixture.mjs <root> [realSessionJsonl]");
  process.exit(1);
}
const cwdA = join(root, "cwdA");
const cwdB = join(root, "cwdB");
const slug = (cwd) => "--" + cwd.replace(/[:/\\]/g, "-") + "--";
const dirA = join(root, "sessions", slug(cwdA));
const dirB = join(root, "sessions", slug(cwdB));
mkdirSync(cwdA, { recursive: true });
mkdirSync(cwdB, { recursive: true });
mkdirSync(dirA, { recursive: true });
mkdirSync(dirB, { recursive: true });
writeFileSync(join(cwdA, "readme.txt"), "048 fixture cwdA\n");
writeFileSync(join(cwdB, "readme.txt"), "048 fixture cwdB\n");

// ~8KB 文本块 + 2KB 中块（对齐 bench-fixture 口径：大 toolResult + system
// sections 是投影/折叠的负载主角）
const BIG = ("0123456789abcdef".repeat(4) + "\n").repeat(128);
const SYS = ("0123456789abcdef".repeat(4) + "\n").repeat(320);
const MID = BIG.slice(0, 2048);

// 用户指定：夹具会话统一引用 glm-5.3-flash / 思考强度 low（与真实工作会话同源）
const MODEL = { api: "openai-completions", provider: "zai", model: "glm-5.3-flash", thinkingLevel: "low" };
const e = (id, parent, role, content) =>
  JSON.stringify({ type: "message", id, parentId: parent, message: { role, content } }) + "\n";
// assistant 条带模型引用 + usage（footer usage 行在合成会话上也能断）
const ae = (id, parent, content, stop = "stop") => {
  const input = 12000 + ((id.length * 37) % 4000);
  const output = 300 + ((id.length * 91) % 700);
  const reasoning = 100 + ((id.length * 53) % 400);
  const usage = {
    input,
    output,
    cacheRead: 0,
    cacheWrite: 0,
    reasoning,
    totalTokens: input + output + reasoning,
    cost: { input: input * 2e-7, output: output * 5e-7, cacheRead: 0, cacheWrite: 0, total: input * 2e-7 + output * 5e-7, totalFromProvider: false },
  };
  return JSON.stringify({ type: "message", id, parentId: parent, message: { role: "assistant", content, ...MODEL, stopReason: stop, usage } }) + "\n";
};
const sysMsg = (id, parent, i) =>
  JSON.stringify({
    type: "message",
    id,
    parentId: parent,
    message: {
      role: "system",
      content: "fixture base prompt",
      sections: { rules: `<rules>fixture rule ${i} ${SYS}</rules>`, preamble: `you are fixture ${i}` },
      toolsAdded: [{ name: "read", description: "read a file", parameters: { type: "object" } }],
    },
  }) + "\n";

/** 生成一个会话文件：主链 main 条 + 中段 dead 条死分支（不进叶链）。
 *  5 拍循环 user / assistant(+toolCall) / toolResult(大块) / system / system */
function gen(file, sid, cwd, main, dead) {
  let out = "";
  let n = 0;
  const id = () => `${sid}-${String(++n).padStart(5, "0")}`;
  // 链头：model_change + thinking_level_change（glm-5.3-flash / low），
  // 主链从 thinking 条起挂 parentId
  const mc = `${sid}-mc`;
  const tl = `${sid}-tl`;
  out += JSON.stringify({ type: "model_change", id: mc, parentId: null, provider: "zai", modelId: "glm-5.3-flash" }) + "\n";
  out += JSON.stringify({ type: "thinking_level_change", id: tl, parentId: mc, thinkingLevel: "low" }) + "\n";
  let prev = tl;
  const forkAt = Math.floor(main / 2);
  for (let i = 0; i < main; i++) {
    const cur = id();
    if (i === forkAt && dead > 0) {
      let dp = prev;
      for (let j = 0; j < dead; j++) {
        const d = id() + "d";
        out += ae(d, dp, [
          { type: "text", text: `dead branch ${j} ${BIG}` },
          { type: "toolCall", id: `dtc${j}`, name: "read", arguments: { path: `dead/${j}.rs` } },
        ], "toolUse");
        dp = d;
      }
    }
    switch (i % 5) {
      case 0:
        out += e(cur, prev, "user", `fixture turn ${i}: ${MID}`);
        break;
      case 1:
        out += ae(cur, prev, [
          { type: "text", text: `assistant reply ${i} ${MID}` },
          { type: "toolCall", id: `tc${i}`, name: "read", arguments: { path: `src/${i}.rs` } },
        ], "toolUse");
        break;
      case 2:
        out += e(cur, prev, "toolResult", [{ type: "text", text: `tool result ${i} ${BIG}` }]);
        break;
      default:
        out += sysMsg(cur, prev, i);
    }
    prev = cur;
  }
  // pi 会话头行（SessionInfo.cwd 来源；没有它 app 侧 same_ws 过滤直接丢）
  const header = JSON.stringify({ type: "session", version: 3, id: sid, cwd }) + "\n";
  writeFileSync(file, header + out);
  return (out.length / 1048576).toFixed(2);
}

const made = [];
made.push(["a-small", gen(join(dirA, "a-small.jsonl"), "a-small", cwdA, 300, 80)]);
made.push(["a-mid", gen(join(dirA, "a-mid.jsonl"), "a-mid", cwdA, 800, 150)]);
made.push(["b-small", gen(join(dirB, "b-small.jsonl"), "b-small", cwdB, 300, 0)]);
made.push(["tiny", gen(join(dirA, "tiny.jsonl"), "tiny", cwdA, 40, 0)]);
// T10 十会话规模组：s01..s10（同 a-small 规格），奇偶交替 cwd 验多项目大池
const S_N = 10;
for (let i = 1; i <= S_N; i++) {
  const nm = `s${String(i).padStart(2, "0")}`;
  const cwd = i % 2 === 0 ? cwdB : cwdA;
  made.push([nm, gen(join(cwd === cwdA ? dirA : dirB, `${nm}.jsonl`), nm, cwd, 300, 80)]);
}

// ---- real：从真实会话库拷一个带 usage 历史的（footer 断言的最低门槛）----
function pickReal() {
  if (process.argv[3]) return process.argv[3];
  const base = join(homedir(), ".pi", "agent", "sessions");
  if (!existsSync(base)) return null;
  // 挑所有组里 mtime 最新且 >1MB 的会话（当前工作正在写的天然带 usage）
  let best = null;
  let bestM = 0;
  for (const g of readdirSync(base)) {
    const gd = join(base, g);
    let files = [];
    try {
      files = readdirSync(gd);
    } catch {
      continue;
    }
    for (const f of files) {
      if (!f.endsWith(".jsonl") || f.endsWith(".tasks.jsonl")) continue;
      const p = join(gd, f);
      try {
        const st = statSync(p);
        if (st.size > 1024 * 1024 && st.mtimeMs > bestM) {
          best = p;
          bestM = st.mtimeMs;
        }
      } catch {
        /* 忽略 */
      }
    }
  }
  return best;
}

const realSrc = pickReal();
if (realSrc) {
  const lines = readFileSync(realSrc, "utf8").split("\n");
  // 只改头行 cwd → cwdA（正文含 usage/压缩历史原样保留）
  const hi = lines.findIndex((l) => l.includes('"type":"session"'));
  if (hi >= 0) {
    try {
      const h = JSON.parse(lines[hi]);
      h.cwd = cwdA;
      lines[hi] = JSON.stringify(h);
    } catch {
      /* 头行坏就原样拷贝 */
    }
  }
  writeFileSync(join(dirA, "real.jsonl"), lines.join("\n"));
  made.push([
    "real",
    (statSync(realSrc).size / 1048576).toFixed(2) + " (src " + realSrc.split(/[\\/]/).pop() + ")",
  ]);
} else {
  console.log("fixture: 无真实会话可拷，real.jsonl 缺席（footer 断言降级）");
}

for (const [name, mb] of made) console.log(`fixture ${name}: ${mb} MB`);
console.log(`fixture root: ${root}`);
