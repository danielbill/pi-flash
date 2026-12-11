// test/性能测试 bench-spawn.mjs：冷启动基准——每条 bash 命令的固定开销有多大。
//
// 现状是每条命令冷 spawn 一个 shell（pf-taskrunner bash.ts spawnShell）。本脚本
// 把「固定开销」量成几档对照，估「零 spawn / 常驻执行器」类提案的上限：
//   A 现状：bash -c（与 PF 接管同形：detached + windowsHide + 双 pipe）
//   B 绕过 shell 直接起进程——省掉 shell 中间层能得多少
//   C PowerShell 基线——fastsh BENCHMARKS 的对照口径
//   D 进程内零 spawn 等价物（单线程读目录 / stat）——内置命令的地板
//   E 孤儿句柄：shell 已退、后台子进程仍持有 stdout 时，exit 与管道 EOF 差多久
//   F 两条路径同速性：内置路径（等管道收口）vs 接管路径（等 exit）——
//     bash.ts 改了 spawn 形状后看这里有没有多出开销
//
// shell 取 pf-taskrunner 的 resolveShell()（与生产同口径，含 PF_TASKRUNNER_SHELL
// 覆写），所以需要 Node ≥ 24（直接加载 .ts）。cwd = 仓库根。
// 约 1~2 分钟（起真进程）；全程只读。
//
// 用法：node "test/性能测试/bench-spawn.mjs"
import { spawn } from "node:child_process";
import { readdirSync, statSync } from "node:fs";
import path from "node:path";
import { performance } from "node:perf_hooks";

import { pad } from "./lib.mjs";

const ROOT = path.resolve(import.meta.dirname, "..", "..");

let shell;
let shellArgs;
try {
  const m = await import("../../extensions/pf-taskrunner/src/shell.ts");
  shell = m.resolveShell();
  shellArgs = m.shellArgs;
} catch (error) {
  console.error(`FATAL: 无法加载 extensions/pf-taskrunner/src/shell.ts（需要 Node ≥ 24）: ${error.message}`);
  process.exit(2);
}

/** 起一次进程，量 exit / close 两个时刻（ms）。 */
function run(file, args, { detached = true } = {}) {
  return new Promise((resolve, reject) => {
    const t0 = performance.now();
    const child = spawn(file, args, { cwd: ROOT, windowsHide: true, detached, stdio: ["ignore", "pipe", "pipe"] });
    child.stdout.on("data", () => {});
    child.stderr.on("data", () => {});
    child.on("error", reject);
    let exited;
    child.on("exit", () => {
      exited = performance.now() - t0;
    });
    child.on("close", () => resolve({ exit: exited, close: performance.now() - t0 }));
  });
}

/** 预热 1 次后取 n 个样本：exit 中位 / close 中位 / close p90。 */
async function bench(label, file, args, n = 21) {
  try {
    await run(file, args);
    const exits = [];
    const closes = [];
    for (let i = 0; i < n; i++) {
      const r = await run(file, args);
      exits.push(r.exit);
      closes.push(r.close);
    }
    console.log(
      pad(label, 40),
      `exit中位 ${quantile(exits).toFixed(1).padStart(6)} ms | close中位 ${quantile(closes).toFixed(1).padStart(6)} ms | p90 ${quantile(closes, 0.9).toFixed(1).padStart(6)} ms`,
    );
  } catch (error) {
    console.log(pad(label, 40), `跳过（${error.code ?? error.message}）`);
  }
}
const quantile = (arr, p = 0.5) => [...arr].sort((a, b) => a - b)[Math.floor(arr.length * p)];
const B = (command) => [shell, shellArgs(shell, command)];

console.log(`shell: ${shell}`);
console.log("== A. 现状：每条命令冷 spawn（shell -c）==");
await bench("true", ...B("true"));
await bench("echo ok", ...B("echo ok"));
await bench("pwd", ...B("pwd"));
await bench("ls crates | head -3", ...B("ls crates | head -3"));
await bench("echo hi | grep h | wc -l", ...B("echo hi | grep h | wc -l"));
await bench("git --version", ...B("git --version"));
await bench("rg --version | head -1", ...B("rg --version | head -1"));
await bench("cat Cargo.toml | wc -l", ...B("cat Cargo.toml | wc -l"));

console.log("== B. 绕过 shell 直接起进程 ==");
await bench("git --version (direct)", "git", ["--version"]);
await bench("rg --version (direct)", "rg", ["--version"]);

if (process.platform === "win32") {
  console.log("== C. PowerShell 基线（fastsh 基准对照）==");
  await bench("powershell -NoProfile 'echo ok'", "powershell", ["-NoProfile", "-Command", "echo ok"]);
}

console.log("== D. 进程内零 spawn 等价物（单线程）==");
for (let i = 0; i < 200; i++) readdirSync(ROOT);
let t0 = performance.now();
for (let i = 0; i < 2000; i++) readdirSync(ROOT);
console.log(pad("readdirSync(仓库根) 单次", 40), `${((performance.now() - t0) / 2000 * 1000).toFixed(1).padStart(6)} µs`);
t0 = performance.now();
for (let i = 0; i < 20000; i++) statSync(path.join(ROOT, "Cargo.toml"));
console.log(pad("statSync 单次", 40), `${((performance.now() - t0) / 20000 * 1000).toFixed(1).padStart(6)} µs`);

console.log("== E. 孤儿句柄：sleep 3 & echo ready ==");
{
  const r = await run(shell, shellArgs(shell, "sleep 3 & echo ready"));
  console.log(
    pad("shell exit 到达 / 管道 EOF 到达", 40),
    `${r.exit.toFixed(0)} ms / ${r.close.toFixed(0)} ms  ← 按管道收口的路径会白等`,
  );
}

console.log("== F. 两条路径同速性（echo ok）==");
{
  const once = async (label, detached) => {
    await run(shell, shellArgs(shell, "echo ok"), { detached });
    const a = [];
    for (let i = 0; i < 41; i++) a.push(await run(shell, shellArgs(shell, "echo ok"), { detached }));
    console.log(
      pad(label, 40),
      `exit中位 ${quantile(a.map((x) => x.exit)).toFixed(1).padStart(6)} ms | close中位 ${quantile(a.map((x) => x.close)).toFixed(1).padStart(6)} ms`,
    );
  };
  await once("内置路径（非 detached，等管道收口）", false);
  await once("PF 接管路径（detached，等 exit）", true);
}
