// 034 R7 探针：工具三档切换 = 会话状态（无重启、无 --tools）。
//
// 生产 spawn 形状（crates/app/src/session/runtime/spawn.rs → tools_recipe::preset_args）：
//   pi --mode rpc [-ne] -e <gate full_activate.ts> -e <plan_mode.ts>
// 不发 --tools；档位由 gate 扩展的 `/pf-preset <key>` 命令切换，
// gate 每轮把 active 集对齐到档位表。
//
// 断言：
//   S 启动态（无 entry）：档位 custom、不干预（pi 默认集 read/bash/edit/write + 新注册 direct）
//   R /pf-preset read-only → active = read,grep,find,ls（顺序同表）
//   D /pf-preset default    → active = read,bash,edit,write
//   P 只读档 + 计划态：/plan on → present_plan 追加；/plan off → 摘除（plan_mode 管，
//     gate 透传）；非计划态 gate 从不凭空加 present_plan
//   M 注册刷新（registerTool→refreshTools，MCP 连接期同路径）后 direct 工具被激活
//     → gate 的 applyPreset 把 active 压回档位表。真实触发点是下一轮
//     before_agent_start（需模型，本探针无模型依赖）：这里用 /pf-preset 重申
//     同档位调用**同一个** applyPreset，验证算法；钩子接线由源码断言覆盖
//     （gate 的 before_agent_start → applyPreset）。
//   C /pf-preset custom → 不干预（保留当时的 pi 默认集）
//   F 冷恢复：档位 entry 落盘 → --session 重开 → session_start 恢复 read-only 并广播
//   X 同一 pid 全程（无重启）：proc.exitCode 始终 null 且无 session_shutdown
// 无模型依赖。用法: node "test/034-会话池/probe-preset-switch.mjs"
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, readFileSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..", "..");
const CLI = join(
	ROOT,
	"vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js",
);
const GATE = join(ROOT, "crates/app/assets/full_activate.ts");
const PLAN = join(ROOT, "crates/app/src/mode/plan_mode.ts");
const PROBE_EXT = join(ROOT, "test/031-计划模式/probe-tools-ext.mjs");
const work = mkdtempSync(join(tmpdir(), "pf-preset-switch-"));

const results = [];
const check = (name, ok, detail = "") => {
	results.push({ name, ok });
	console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? ` — ${detail}` : ""}`);
};
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

function launch(extraArgs) {
	const proc = spawn(
		process.execPath,
		[CLI, "--mode", "rpc", "-ne", ...extraArgs, "-e", GATE, "-e", PLAN, "-e", PROBE_EXT],
		{ cwd: work, stdio: ["pipe", "pipe", "pipe"] },
	);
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
			} catch {
				/* 非JSON行忽略 */
			}
		}
	});
	let nextId = 0;
	return {
		proc,
		events,
		responses,
		send(obj) {
			const id = `c${++nextId}`;
			proc.stdin.write(JSON.stringify({ ...obj, id }) + "\n");
			return id;
		},
	};
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(name, cond, timeoutMs = 15000) {
	const t0 = Date.now();
	while (Date.now() - t0 < timeoutMs) {
		const r = cond();
		if (r !== undefined && r !== false) return r;
		await wait(80);
	}
	throw new Error(`timeout waiting: ${name}`);
}
const statusEvents = (events, key) =>
	events.filter(
		(e) => e.type === "extension_ui_request" && e.method === "setStatus" && e.statusKey === key,
	);
const lastPreset = (events) => statusEvents(events, "pf-tools-preset").at(-1)?.statusText;
/** 取当前 active 集（发 /probe-tools 并等新广播） */
async function activeOf(h) {
	const before = statusEvents(h.events, "pf-probe").length;
	const id = h.send({ type: "prompt", message: "/probe-tools" });
	await until("/probe-tools response", () => h.responses.get(id));
	return until("pf-probe broadcast", () => {
		const all = statusEvents(h.events, "pf-probe");
		if (all.length <= before) return undefined;
		try {
			const v = JSON.parse(all.at(-1).statusText);
			return Array.isArray(v) ? v : undefined;
		} catch {
			return undefined;
		}
	});
}
async function setPreset(h, key) {
	const before = statusEvents(h.events, "pf-tools-preset").length;
	const id = h.send({ type: "prompt", message: `/pf-preset ${key}` });
	await until(`/pf-preset ${key} response`, () => h.responses.get(id));
	check(
		`/pf-preset ${key} disposition handled`,
		h.responses.get(id)?.data?.disposition === "handled",
	);
	await until(`preset broadcast ${key}`, () => {
		const all = statusEvents(h.events, "pf-tools-preset");
		return all.length > before && all.at(-1).statusText === key;
	});
}

/** 优雅退出：关 stdin 让 pi 自己收尾落盘（硬杀可能丢末尾 entry） */
async function quit(h) {
	const exited = new Promise((r) => h.proc.once("exit", r));
	h.proc.stdin.end();
	await Promise.race([exited, wait(5000)]);
	if (h.proc.exitCode === null) h.proc.kill();
}
const READ_ONLY = ["read", "grep", "find", "ls"];
const DEFAULT = ["read", "bash", "edit", "write"];

let sessionFile;
try {
	// ============ 阶段 1：活进程切档 ============
	const a = launch([]);
	await until("startup preset broadcast", () => lastPreset(a.events) !== undefined);
	check("S 启动态档位 custom（无 entry）", lastPreset(a.events) === "custom");
	const sess = a.send({ type: "get_state" });
	await until("get_state", () => a.responses.get(sess));
	sessionFile = a.responses.get(sess)?.data?.sessionFile;
	check("拿到 sessionFile（冷恢复用）", typeof sessionFile === "string" && sessionFile.length > 0);

	const startup = await activeOf(a);
	check(
		"S custom 不干预：read/bash/edit/write 都在（pi 默认集）",
		DEFAULT.every((t) => startup.includes(t)),
		JSON.stringify(startup),
	);
	check(
		"S 非计划态无 present_plan",
		!startup.includes("present_plan"),
		JSON.stringify(startup),
	);

	await setPreset(a, "read-only");
	let act = await activeOf(a);
	check("R read-only active = 档位表", eq(act, READ_ONLY), JSON.stringify(act));

	await setPreset(a, "default");
	act = await activeOf(a);
	check("D default active = 档位表", eq(act, DEFAULT), JSON.stringify(act));

	// P：计划态叠加（plan_mode 管，gate 透传）
	let id = a.send({ type: "prompt", message: "/plan on" });
	await until("/plan on", () => a.responses.get(id));
	act = await activeOf(a);
	check(
		"P default + 计划态：present_plan 追加在档位表之后",
		eq(act, [...DEFAULT, "present_plan"]),
		JSON.stringify(act),
	);
	await setPreset(a, "read-only");
	act = await activeOf(a);
	// 顺序不保证：pi _applyToolLoadout 保序——active 里已有的保留原位
	// （/plan on 先加的 present_plan 在切 read-only 前就在 active 里）
	check(
		"P read-only + 计划态：present_plan 透传保留（集合相等）",
		act.length === READ_ONLY.length + 1 && READ_ONLY.every((t) => act.includes(t)) && act.includes("present_plan"),
		JSON.stringify(act),
	);
	id = a.send({ type: "prompt", message: "/plan off" });
	await until("/plan off", () => a.responses.get(id));
	act = await activeOf(a);
	check("P /plan off → present_plan 摘除", eq(act, READ_ONLY), JSON.stringify(act));

	// M：注册刷新把 direct 工具激活进 active（MCP 连接期同路径）
	id = a.send({ type: "prompt", message: "/probe-refresh" });
	await until("/probe-refresh", () => a.responses.get(id));
	act = await activeOf(a);
	const polluted = act.includes("probe_refresh_tool");
	check("M 前置：注册刷新后 direct 工具进了 active（复现漂移）", polluted, JSON.stringify(act));
	// 下一轮 before_agent_start 的等价物：gate 重申同档位（applyPreset）
	await setPreset(a, "read-only");
	act = await activeOf(a);
	check("M gate 重申档位 → 表外工具压回", !act.includes("probe_refresh_tool"), JSON.stringify(act));

	// C：切回 custom = 还原进限制档之前的集（快照：含进档前已注册的插件/MCP 工具；
	// 限制期间才注册的不在快照里——边缘场景，之后新注册的由 pi 刷新自然进 active）
	await setPreset(a, "custom");
	act = await activeOf(a);
	check(
		"C custom 还原进限制档之前的集",
		eq(act, startup),
		JSON.stringify(act),
	);
	// 注：pi 对同名 registerTool 不算"新工具"（transcript 已提及），probe-refresh
	// 二次调用不会再次激活——custom 不干预的运行期证据由 pi 自身保证
	// （_refreshToolRegistry 在无 gate 压制时自然把新 direct 工具加进 active）。

	// X：全程同一进程
	check(
		"X 全程无重启（进程存活、无 session_shutdown）",
		a.proc.exitCode === null && !a.events.some((e) => e.type === "session_shutdown"),
	);
	await quit(a);

	// ============ 阶段 2：冷恢复（手工会话文件，同 probe-plan-tool-exposure F 段） ============
	// pi 退出时清理无用户消息的会话，活进程的 sessionFile 不能用于冷恢复——
	// 手写一条带 read-only entry 的链（restore 给一个含插件工具的集）
	const sessFile = join(work, "cold.jsonl");
	const now = new Date().toISOString();
	writeFileSync(
		sessFile,
		[
			JSON.stringify({ type: "session", version: 3, id: randomUUID(), timestamp: now, cwd: work }),
			JSON.stringify({
				type: "custom", id: "e1", parentId: null, timestamp: now,
				customType: "pf-tools-preset", data: { preset: "read-only", restore: DEFAULT },
			}),
		].join(String.fromCharCode(10)) + String.fromCharCode(10),
	);
	const b = launch(["--session", sessFile]);
	await until("cold start preset broadcast", () => lastPreset(b.events) !== undefined);
	check("F 冷恢复档位 = entry（read-only）", lastPreset(b.events) === "read-only");
	// 启动期漂移窗口：session_start 之后才加载完的扩展会把 direct 工具
	// 自动激活进 active（web_* 等）——pi 没有工具注册事件，gate 靠下一轮
	// before_agent_start 压回（模型面安全：每轮模型调用前必经）。这里读到的
	// 是窗口内快照：档位表在、可能多出启动期激活的。
	const cold = await activeOf(b);
	check(
		"F 冷恢复 session_start 对齐：档位表全在",
		READ_ONLY.every((t) => cold.includes(t)) && !cold.includes("bash"),
		JSON.stringify(cold),
	);
	// before_agent_start 等价物（同档重申调同一 applyPreset）：压回档位表
	await setPreset(b, "read-only");
	const coldPinned = await activeOf(b);
	check("F 冷恢复每轮对齐：漂移压回档位表", eq(coldPinned, READ_ONLY), JSON.stringify(coldPinned));
	await setPreset(b, "custom");
	const bCustom = await activeOf(b);
	// restore 里的 probe_refresh_tool 在本进程未注册（手写文件），pi 静默忽略
	check("F 冷恢复后 custom 还原 entry 里的 restore（已注册部分）", eq(bCustom, DEFAULT), JSON.stringify(bCustom));
	// 切档后 entry 追加落盘（文件末条 = custom）
	await setPreset(b, "read-only");
	await quit(b);
	const entries = readFileSync(sessFile, "utf8")
		.split(String.fromCharCode(10))
		.filter(Boolean)
		.map((l) => JSON.parse(l))
		.filter((e) => e.type === "custom" && e.customType === "pf-tools-preset")
		.map((e) => e.data?.preset);
	check("F entry 链追加落盘：[read-only, custom, read-only]", eq(entries, ["read-only", "custom", "read-only"]), JSON.stringify(entries));

	// ============ 阶段 3：再冷恢复 = 读最后一条 entry ============
	const c = launch(["--session", sessFile]);
	await until("cold start 2 preset broadcast", () => lastPreset(c.events) !== undefined);
	check("F 二次冷恢复 = 最后一条 entry（read-only）", lastPreset(c.events) === "read-only");
	await quit(c);

	// ============ 阶段 4：custom 冷启动还原（transcript 卡档陷阱） ============
	// 上个进程在 read-only 跑过 → transcript 最后 system 消息 tools = 只读集；
	// 之后切 custom（entry 带 restore）→ 冷启动 preset=custom：不还原则 active
	// = transcript 只读集，全量+ 卡只读。
	const sessFile2 = join(work, "cold-custom.jsonl");
	const sysTools = [...READ_ONLY];
	writeFileSync(
		sessFile2,
		[
			JSON.stringify({ type: "session", version: 3, id: randomUUID(), timestamp: now, cwd: work }),
			// 只读档跑过一轮：system 消息记录的 loadout = 只读集（_restoreToolsFromTranscript 读它）
			JSON.stringify({
				type: "system", id: "s1", parentId: null, timestamp: now, role: "system",
				content: [{ type: "text", text: "<system_prompt>" }], tools: sysTools.map((n) => ({ name: n, description: `${n} desc`, parameters: { type: "object", properties: {} } })),
			}),
			JSON.stringify({
				type: "custom", id: "e2", parentId: "s1", timestamp: now,
				customType: "pf-tools-preset", data: { preset: "read-only", restore: DEFAULT },
			}),
			JSON.stringify({
				type: "custom", id: "e3", parentId: "e2", timestamp: now,
				customType: "pf-tools-preset", data: { preset: "custom", restore: DEFAULT },
			}),
		].join(String.fromCharCode(10)) + String.fromCharCode(10),
	);
	const d = launch(["--session", sessFile2]);
	await until("cold-custom preset broadcast", () => lastPreset(d.events) !== undefined);
	check("G custom 冷启动档位 = custom", lastPreset(d.events) === "custom");
	const gCold = await activeOf(d);
	check(
		"G custom 冷启动还原 restore（不卡 transcript 只读集）",
		eq(gCold, DEFAULT),
		JSON.stringify(gCold),
	);
	await quit(d);

	// ============ 阶段 5：H 切档告知注入（bd gbl4；需可用模型，同
	// probe-plan-mode-gate 先例取 get_available_models 末项）============
	//   H1 不切档发 prompt → transcript 无 pf-preset-context
	//   H2 切档后发 prompt → 恰一条，内容为定稿两行、display:false
	//   H3 同档重发 → 不再注入（一次性）
	//   H4 冷启动重开 → 不注入（不算切换）
	const ctxEntries = async (h) => {
		const id = h.send({ type: "get_entries" });
		await until("get_entries", () => h.responses.get(id));
		const es = h.responses.get(id)?.data?.entries ?? [];
		// pi 落盘形状：{type:"custom_message", customType, content, display}（顶层）
		return es.filter((e) => e.type === "custom_message" && e.customType === "pf-preset-context");
	};
	const e = launch(["--session", sessionFile]);
	await until("H cold start preset broadcast", () => lastPreset(e.events) !== undefined);
	const idm = e.send({ type: "get_available_models" });
	await until("H models list", () => e.responses.get(idm));
	const models = e.responses.get(idm)?.data?.models ?? [];
	if (!models.length) throw new Error("H: no available models configured");
	const pick = models.at(-1);
	const ids = e.send({ type: "set_model", provider: pick.provider, modelId: pick.id ?? pick.modelId });
	await until("H set_model", () => e.responses.get(ids));
	let turnEnds = 0;
	e.events.push({ type: "agent_end" }); // 占位：下方计数从现有起算
	const turnEndCount = () => e.events.filter((x) => x.type === "agent_end").length;
	const sendPrompt = async (text) => {
		const before = turnEndCount();
		const id = e.send({ type: "prompt", message: text });
		await until("H prompt response", () => e.responses.get(id), 10000);
		if (!e.responses.get(id)?.success) throw new Error("H prompt rejected: " + e.responses.get(id)?.error);
		await until("H agent_end", () => turnEndCount() > before, 60000);
		await wait(300);
	};
	await sendPrompt("Reply with exactly: ok");
	let notes = await ctxEntries(e);
	check("H1 不切档不注入", notes.length === 0, JSON.stringify(notes.map((n) => n.content)));
	await setPreset(e, "default");
	await sendPrompt("Reply with exactly: ok");
	notes = await ctxEntries(e);
	check(
		"H2 切档后首轮注入恰一条（定稿两行，display:false）",
		notes.length === 1 && notes[0].display === false &&
			notes[0].content === "Toolset switched.\nCurrent preset: Default.",
		JSON.stringify(notes.map((n) => ({ d: n.display, c: n.content }))),
	);
	await sendPrompt("Reply with exactly: ok");
	notes = await ctxEntries(e);
	check("H3 同档不重复注入", notes.length === 1, String(notes.length));
	await quit(e);
	const f = launch(["--session", sessionFile]);
	await until("H cold restart preset broadcast", () => lastPreset(f.events) !== undefined);
	const idm2 = f.send({ type: "get_available_models" });
	await until("H models list 2", () => f.responses.get(idm2));
	const ids2 = f.send({ type: "set_model", provider: pick.provider, modelId: pick.id ?? pick.modelId });
	await until("H set_model 2", () => f.responses.get(ids2));
	const idf = f.send({ type: "prompt", message: "Reply with exactly: ok" });
	await until("H cold prompt response", () => f.responses.get(idf), 10000);
	await until("H cold agent_end", () => f.events.some((x) => x.type === "agent_end"), 60000);
	await wait(300);
	notes = await ctxEntries(f);
	check("H4 冷启动不算切换，不注入", notes.length === 1, String(notes.length));
	await quit(f);
} catch (e) {
	console.error("PROBE ERROR:", e?.stack ?? e);
	results.push({ name: "probe crashed", ok: false });
	process.exitCode = 2;
} finally {
	try {
		rmSync(work, { recursive: true, force: true });
	} catch (e) {
		console.error("cleanup:", e.code ?? e.message);
	}
	const failed = results.filter((r) => !r.ok);
	console.log(`\n${results.length - failed.length}/${results.length} passed`);
	if (failed.length) {
		console.log("FAILED: " + failed.map((f) => f.name).join(" | "));
		process.exit(1);
	}
}
