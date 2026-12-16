#!/usr/bin/env node
/**
 * 后台任务等待期行为分析器（2026-12-16）。
 *
 * 读一份 pi 会话 jsonl，按 pf-taskrunner 的转后台回执 / task-completion 通知
 * 划出「有后台任务在跑」的时间窗，统计模型在等待期干了什么：
 *   - 真实工作（读/改/跑别的命令）
 *   - 空转 no-op（复用 extensions/pf-taskrunner/src/noop-wait.ts 的判定）
 *   - 轮询运行中任务输出（bash 命令带 taskId，或 read 工具读 .tasks/<id>.out）
 *   - 被 taskrunner 闸门拦截的 toolResult（Blocked: ...）
 *   - 纯文本收尾（直接结束回合等唤醒）
 *
 * 跑法：
 *   node scripts/analyze-session-waits.mjs <session.jsonl> [--json] [--verbose]
 *
 * 只读，不改会话文件。退出码 0 = 分析完成（有无空转都算完成）。
 */
import { readFileSync } from "node:fs";
import { basename, resolve } from "node:path";
import {
	classifyNoopTick,
	classifyRunningOutputPoll,
} from "../extensions/pf-taskrunner/src/noop-wait.ts";
import { evaluateForegroundSleep } from "../extensions/pf-taskrunner/src/sleep-guard.ts";

const TASK_ID_RE = /task-[a-z0-9]+-\d+/gi;
const taskIdIn = (s) => String(s ?? "").match(TASK_ID_RE) ?? [];

const argv = process.argv.slice(2);
const flags = new Set(argv.filter((a) => a.startsWith("--")));
const fileArg = argv.find((a) => !a.startsWith("--"));
if (!fileArg) {
	console.error(
		"用法: node scripts/analyze-session-waits.mjs <session.jsonl> [--json] [--verbose]",
	);
	process.exit(1);
}
const file = resolve(fileArg);
const verbose = flags.has("--verbose");

let raw;
try {
	raw = readFileSync(file, "utf8");
} catch (e) {
	console.error(`读不到会话文件: ${file}\n${e.message}`);
	process.exit(1);
}

const entries = [];
for (const line of raw.split(/\r?\n/)) {
	if (!line.trim()) continue;
	try {
		entries.push(JSON.parse(line));
	} catch {
		// 跳过截断/坏行
	}
}

const contentText = (content) => {
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return "";
	return content
		.map((c) => (typeof c === "string" ? c : c?.type === "text" ? c.text : ""))
		.join("\n");
};
const tsOf = (e) => {
	const n = Date.parse(e?.timestamp ?? "");
	return Number.isFinite(n) ? n : null;
};
const clock = (ts) => {
	if (ts == null) return "--:--:--";
	return new Date(ts).toISOString().slice(11, 19);
};

const session = entries.find((e) => e.type === "session");
const model = entries.find((e) => e.type === "model_change")?.modelId ?? "?";
const startedAt = tsOf(session) ?? tsOf(entries[0] ?? {});
const endedAt = tsOf(entries[entries.length - 1] ?? {});

/** @type {Map<string, {id:string,startIdx:number,startTs:number,endIdx:number|null,endTs:number|null,outcome:string|null,timedOut:boolean}>} */
const tasks = new Map();
/** @type {Map<string, {name:string,args:any,entryIdx:number,ts:number,active:string[]}>} */
const callsById = new Map();
const blocked = [];

// 第一遍：识别后台任务起止 + 记录 toolCall 元数据（toolResult 只带 toolCallId）
entries.forEach((e, idx) => {
	const ts = tsOf(e);
	if (e.type === "message") {
		const m = e.message;
		if (m?.role === "assistant") {
			const blocks = Array.isArray(m.content)
				? m.content
				: typeof m.content === "string"
					? [{ type: "text", text: m.content }]
					: [];
			for (const c of blocks) {
				if (c?.type === "toolCall" || c?.type === "tool_use") {
					callsById.set(c.id ?? `${idx}:${c.name}`, {
						name: c.name ?? "?",
						args: c.arguments ?? c.input ?? {},
						entryIdx: idx,
						ts,
					});
				}
			}
		} else if (m?.role === "toolResult") {
			const text = contentText(m.content);
			for (const m1 of text.matchAll(
				/(?:Command running in background with ID:|Started) (task-[a-z0-9]+-\d+)/gi,
			)) {
				const id = m1[1];
				if (!tasks.has(id)) {
					tasks.set(id, {
						id,
						startIdx: idx,
						startTs: ts,
						endIdx: null,
						endTs: null,
						outcome: null,
						timedOut: false,
					});
				}
			}
			if (text.trimStart().startsWith("Blocked:")) {
				const call = callsById.get(m.toolCallId);
				blocked.push({
					ts,
					idx,
					tool: m.toolName ?? call?.name ?? "?",
					reason: text.trim().split("\n")[0].slice(0, 200),
					command: call?.args?.command,
				});
			}
		}
	} else if (e.type === "custom_message") {
		const content = typeof e.content === "string" ? e.content : "";
		if (e.customType === "task-completion") {
			const id = taskIdIn(content)[0];
			const t = id && tasks.get(id);
			if (t && t.endIdx == null) {
				t.endIdx = idx;
				t.endTs = ts;
				const m1 = content.match(
					/Background task \S+ (completed exit=\d+ [\d.]+s|killed [\d.]+s|failed[^\n]*)/,
				);
				t.outcome = m1?.[1]?.trim() ?? content.replace(/\n/g, " ").slice(0, 80);
			}
		} else if (e.customType === "task-extended") {
			const id = taskIdIn(content)[0];
			const t = id && tasks.get(id);
			if (t) t.timedOut = true;
		}
	}
});

const taskList = [...tasks.values()].sort((a, b) => a.startIdx - b.startIdx);
// 会话结束时还没结算的任务：窗口右端开到日志末
for (const t of taskList) {
	if (t.endIdx == null) {
		t.endIdx = entries.length;
		t.endTs = endedAt;
	}
}

const activeAt = (idx) =>
	taskList.filter((t) => idx > t.startIdx && idx < t.endIdx).map((t) => t.id);

// 第二遍：等待期窗口内逐条统计
const stats = {
	assistantTurns: 0,
	textOnlyWaitTurns: 0,
	calls: {},
	realWork: 0,
	noopBash: [],
	pollBash: [],
	pollRead: [],
	sleepAttempts: [],
};
const perTask = new Map(taskList.map((t) => [t.id, { turns: 0, calls: 0, work: 0, spins: 0 }]));

entries.forEach((e, idx) => {
	if (e.type !== "message") return;
	const m = e.message;
	if (m?.role !== "assistant") return;
	const active = activeAt(idx);
	if (active.length === 0) return;
	const ts = tsOf(e);
	stats.assistantTurns += 1;
	const content = Array.isArray(m.content) ? m.content : [];
	const calls = content.filter((c) => c?.type === "toolCall" || c?.type === "tool_use");
	const texts = content.filter((c) => c?.type === "text" && String(c.text ?? "").trim());
	const bump = (field, n = 1) => {
		for (const id of active) {
			const s = perTask.get(id);
			if (s) s[field] += n;
		}
	};
	bump("turns");
	if (calls.length === 0 && texts.length > 0) stats.textOnlyWaitTurns += 1;

	for (const c of calls) {
		const name = c.name ?? "?";
		const args = c.arguments ?? c.input ?? {};
		stats.calls[name] = (stats.calls[name] ?? 0) + 1;
		bump("calls");
		if (name === "bash") {
			const command = typeof args.command === "string" ? args.command : "";
			const noop = classifyNoopTick(command, { posixShell: true });
			const poll =
				noop == null
					? classifyRunningOutputPoll(
							command,
							active.map((taskId) => ({ taskId })),
							{ posixShell: true },
						)
					: null;
			const sleep = evaluateForegroundSleep(command, {
				posixShell: true,
				backgroundAvailable: true,
				runningBackgroundTasks: true,
			});
			if (noop != null) {
				stats.noopBash.push({ ts, command });
				bump("spins");
			} else if (poll != null) {
				stats.pollBash.push({ ts, command, taskId: poll });
				bump("spins");
			} else if (sleep != null) {
				stats.sleepAttempts.push({ ts, command, seconds: sleep.seconds });
				bump("spins");
			} else {
				stats.realWork += 1;
				bump("work");
			}
		} else if (name === "read") {
			const hay = String(args.path ?? "").toLowerCase();
			const hit = active.find((id) => hay.includes(id.toLowerCase()));
			if (hit) {
				stats.pollRead.push({ ts, path: String(args.path ?? ""), taskId: hit });
				bump("spins");
			} else {
				stats.realWork += 1;
				bump("work");
			}
		} else {
			stats.realWork += 1;
			bump("work");
		}
	}
});

const totalMs = (taskList.length ? Math.max(...taskList.map((t) => t.endTs)) : 0) - startedAt;
const spinCount =
	stats.noopBash.length + stats.pollBash.length + stats.pollRead.length + stats.sleepAttempts.length;
const outcome = spinCount === 0 && blocked.length === 0 ? "干净" : `有 ${spinCount} 次空转/轮询${blocked.length ? `，${blocked.length} 次拦截` : ""}`;

const summary = {
	file,
	sessionId: session?.id ?? null,
	model,
	startedAt: tsOf(session) ?? startedAt,
	endedAt,
	totalMs,
	tasks: taskList.map((t) => ({
		id: t.id,
		startTs: t.startTs,
		endTs: t.endTs,
		durationMs: t.endTs - t.startTs,
		outcome: t.outcome,
		timedOut: t.timedOut,
		...perTask.get(t.id),
	})),
	waiting: {
		assistantTurns: stats.assistantTurns,
		textOnlyWaitTurns: stats.textOnlyWaitTurns,
		calls: stats.calls,
		realWork: stats.realWork,
		noopBash: stats.noopBash,
		pollBash: stats.pollBash,
		pollRead: stats.pollRead,
		sleepAttempts: stats.sleepAttempts,
		blocked,
	},
	verdict: {
		spinCount,
		blockedCount: blocked.length,
		clean: spinCount === 0 && blocked.length === 0,
		outcome,
	},
};

if (flags.has("--json")) {
	console.log(JSON.stringify(summary, null, 2));
	process.exit(0);
}

const fmtSec = (ms) => `${(ms / 1000).toFixed(1)}s`;
console.log(`会话 ${basename(file)}`);
console.log(`  model=${model}  ${clock(startedAt)} → ${clock(endedAt)}（${fmtSec(totalMs ?? 0)}）`);
console.log(`后台任务 ${taskList.length} 个：`);
for (const t of taskList) {
	const s = perTask.get(t.id);
	const extra = [
		s.turns ? `${s.turns} 回合` : "",
		`${s.work} 工作`,
		s.spins ? `${s.spins} 空转` : "",
		t.timedOut ? "曾延时" : "",
	]
		.filter(Boolean)
		.join(" / ");
	console.log(
		`  ${t.id}  ${fmtSec(t.endTs - t.startTs)}  ${t.outcome ?? "未结算"}  [${extra}]`,
	);
}
console.log(
	`等待期：${stats.assistantTurns} 个助手回合（${stats.textOnlyWaitTurns} 个纯文本收尾等唤醒）；工具调用 ${Object.entries(stats.calls)
		.map(([k, v]) => `${k}=${v}`)
		.join(" ") || "无"}（真实工作 ${stats.realWork}）`,
);
const show = (label, list, fmt) => {
	if (!list.length) return;
	console.log(`${label} ${list.length} 次：`);
	for (const item of list) console.log(`  ${clock(item.ts)}  ${fmt(item)}`);
};
show("空转 no-op bash", stats.noopBash, (x) => x.command);
show("轮询 bash 读运行中输出", stats.pollBash, (x) => `${x.taskId} ← ${x.command}`);
show("轮询 read 读运行中输出", stats.pollRead, (x) => `${x.taskId} ← ${x.path}`);
show("被闸门拦截的 sleep", stats.sleepAttempts, (x) => `${x.seconds}s: ${x.command}`);
show("Blocked toolResult", blocked, (x) => `[${x.tool}] ${x.reason}${x.command ? ` ← ${String(x.command).slice(0, 80)}` : ""}`);
console.log(`判定：${outcome}`);
if (verbose) {
	console.log(`\n每任务细分：`);
	for (const t of taskList) {
		console.log(`  ${t.id}:`, perTask.get(t.id));
	}
}
