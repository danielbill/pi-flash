// 探针：计划模式关闭后，历史 [PF PLAN MODE ACTIVE] 提醒是否还在模型上下文里
// （2026-12-07 用户报 bug：关计划后 agent 仍以为开着）。伴生扩展
// probe-context-ext.mjs 在 context 钩子（plan_mode 之后挂载 = 过滤后视角）
// 统计 pf-plan-context 条数落盘；本脚本断言：
//   C1 计划态跑一轮 → 第 1 次 context 快照 plan=0（首轮前的快照还没注入）、
//      注入后 transcript 有 1 条 pf-plan-context（display:false）
//   C2 关计划再跑一轮 → 该轮 context 快照 plan=0（历史提醒被过滤）
//   C3 再开计划跑一轮 → 快照仍 plan=0（只保留当轮注入，不累积）
// 需可用模型（同 probe-plan-mode-gate 先例）。
// 用法: node "test/031-计划模式/probe-plan-context-filter.mjs"
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..", "..");
const CLI = join(ROOT, "vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js");
const GATE = join(ROOT, "crates/app/assets/full_activate.ts");
const PLAN = join(ROOT, "crates/app/src/mode/plan_mode.ts");
const PROBE = join(ROOT, "test/031-计划模式/probe-context-ext.mjs");
const work = mkdtempSync(join(tmpdir(), "pf-plan-ctx-"));

const results = [];
const check = (name, ok, detail = "") => {
	results.push({ name, ok });
	console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? ` — ${detail}` : ""}`);
};

const proc = spawn(process.execPath, [CLI, "--mode", "rpc", "-ne", "-e", GATE, "-e", PLAN, "-e", PROBE], {
	cwd: work,
	stdio: ["pipe", "pipe", "pipe"],
});
proc.stderr.on("data", (d) => process.stderr.write(`[pi-err] ${d}`));
const events = [];
const responses = new Map();
let buf = "";
proc.stdout.on("data", (d) => {
	buf += d.toString();
	let idx;
	while ((idx = buf.indexOf("\n")) >= 0) {
		const line = buf.slice(0, idx).trim();
		buf = buf.slice(idx + 1);
		if (!line) continue;
		try {
			const v = JSON.parse(line);
			if (v.type === "response") responses.set(v.id, v);
			else events.push(v);
		} catch {}
	}
});
let seq = 0;
const send = (o) => {
	const id = `c${++seq}`;
	proc.stdin.write(JSON.stringify({ ...o, id }) + "\n");
	return id;
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(name, cond, ms = 15000) {
	const t0 = Date.now();
	while (Date.now() - t0 < ms) {
		const r = cond();
		if (r !== undefined && r !== false) return r;
		await wait(80);
	}
	throw new Error(`timeout: ${name}`);
}
const lastPlan = () => {
	const s = events.filter((e) => e.type === "extension_ui_request" && e.method === "setStatus" && e.statusKey === "pf-plan").at(-1);
	try { return JSON.parse(s.statusText).enabled; } catch { return undefined; }
};
const entries = async () => {
	const id = send({ type: "get_entries" });
	await until("get_entries", () => responses.get(id));
	return responses.get(id)?.data?.entries ?? [];
};
const turn = async (text) => {
	const before = events.filter((e) => e.type === "agent_end").length;
	const id = send({ type: "prompt", message: text });
	await until("prompt resp", () => responses.get(id), 10000);
	if (!responses.get(id)?.success) throw new Error("prompt rejected: " + responses.get(id)?.error);
	await until("agent_end", () => events.filter((e) => e.type === "agent_end").length > before, 90000);
	await wait(300);
};

try {
	await until("plan broadcast", () => lastPlan() !== undefined);
	const idm = send({ type: "get_available_models" });
	await until("models", () => responses.get(idm));
	const models = responses.get(idm)?.data?.models ?? [];
	if (!models.length) throw new Error("no available models");
	const pick = models.at(-1);
	const ids = send({ type: "set_model", provider: pick.provider, modelId: pick.id ?? pick.modelId });
	await until("set_model", () => responses.get(ids));

	// C1：开计划跑一轮
	send({ type: "prompt", message: "/plan on" });
	await until("plan on", () => lastPlan() === true);
	await turn("Reply with exactly: ok");
	let es = await entries();
	const planMsgs = es.filter((e) => e.type === "custom_message" && e.customType === "pf-plan-context");
	check("C1 计划态首轮注入 1 条提醒（display:false）", planMsgs.length === 1 && planMsgs[0].display === false, String(planMsgs.length));
	let snaps = es.filter((e) => e.type === "custom" && e.customType === "pf-probe-ctx").map((e) => e.data);
	check("C1 快照已落（≥1）", snaps.length >= 1, JSON.stringify(snaps));

	// C2：关计划再跑一轮 → 该轮快照 plan 必须为 0；关闭后首轮注入 OFF 锚点
	send({ type: "prompt", message: "/plan off" });
	await until("plan off", () => lastPlan() === false);
	await turn("Reply with exactly: ok");
	es = await entries();
	snaps = es.filter((e) => e.type === "custom" && e.customType === "pf-probe-ctx").map((e) => e.data);
	const last = snaps.at(-1);
	check("C2 关计划后 context 快照 plan=0（历史提醒已过滤）", last?.plan === 0, JSON.stringify(snaps));
	const offMsgs = es.filter((e) => e.type === "custom_message" && e.customType === "pf-plan-context" && String(e.content).startsWith("[PF PLAN MODE OFF]"));
	check("C2 关闭后首轮注入恰 1 条 OFF 锚点", offMsgs.length === 1 && offMsgs[0].display === false, String(offMsgs.length));
	check("C2 ACTIVE 提醒条数不变（关计划不注入 ACTIVE）", es.filter((e) => e.type === "custom_message" && e.customType === "pf-plan-context" && String(e.content).startsWith("[PF PLAN MODE ACTIVE]")).length === 1);

	// C2b：关计划第二轮 → OFF 不重复
	await turn("Reply with exactly: ok");
	es = await entries();
	check("C2b OFF 锚点一次性（第二轮不重复）", es.filter((e) => e.type === "custom_message" && e.customType === "pf-plan-context" && String(e.content).startsWith("[PF PLAN MODE OFF]")).length === 1);

	// C3：再开计划跑一轮 → 快照 plan=0（只保留当轮，不累积）
	send({ type: "prompt", message: "/plan on" });
	await until("plan on 2", () => lastPlan() === true);
	await turn("Reply with exactly: ok");
	es = await entries();
	snaps = es.filter((e) => e.type === "custom" && e.customType === "pf-probe-ctx").map((e) => e.data);
	check("C3 再开计划快照 plan=0（不累积）", snaps.at(-1)?.plan === 0, JSON.stringify(snaps));
	check("C3 transcript 累计 2 条 ACTIVE 提醒", es.filter((e) => e.type === "custom_message" && e.customType === "pf-plan-context" && String(e.content).startsWith("[PF PLAN MODE ACTIVE]")).length === 2);
} catch (e) {
	console.error("PROBE ERROR:", e?.stack ?? e);
	results.push({ name: "probe crashed", ok: false });
	process.exitCode = 2;
} finally {
	proc.kill();
	try { rmSync(work, { recursive: true, force: true }); } catch {}
	const failed = results.filter((r) => !r.ok);
	console.log(`\n${results.length - failed.length}/${results.length} passed`);
	if (failed.length) {
		console.log("FAILED: " + failed.map((f) => f.name).join(" | "));
		process.exit(1);
	}
}
