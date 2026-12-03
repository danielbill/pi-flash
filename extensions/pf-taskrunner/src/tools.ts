/**
 * 三件工具（095-1 §4.1）—— **刻意没有 wait_task，也没有读输出的工具**。
 *
 * 「等待」是 runtime 的 promise，不是模型的时间片：run_async 立即返回，退出事件
 * 推回来唤醒模型。模型一旦拿到 wait 工具就会把它当 sleep 用，阻塞语义原地复活
 * （zcode 的 `run_in_background` 与 pi 的 subagent 同为 dispatch-and-return）。
 * 读输出同理不设工具：输出文件路径随 run_async 结果返回，模型用自带 `read`
 * 工具读尾巴即可（zcode `TaskOutput` DEPRECATED 同向，2026-11-29 用户拍板减工具面）。
 *
 * 描述里的政策句（「不要用短 sleep 轮询」「until 循环交给本工具」）不是装饰：
 * 它是模型决定用哪件工具的第一触点；T2 的 sleep 守卫会把同一政策做成硬拦截。
 */

import type { ExtensionContext } from "@earendil-works/pi-coding-agent";

import { FOREGROUND_SLEEP_MIN_SECONDS, MAX_QUERY_ROWS } from "./constants.ts";
import type { TaskRunner } from "./runner.ts";
import { isTerminalStatus, type TaskSnapshot } from "./types.ts";

export interface ToolTextResult {
	content: Array<{ type: "text"; text: string }>;
	isError?: boolean;
}

function ok(...lines: string[]): ToolTextResult {
	return { content: lines.map((text) => ({ type: "text" as const, text })) };
}

function fail(message: string): ToolTextResult {
	return { content: [{ type: "text", text: message }], isError: true };
}

export function fmtDuration(ms: number | undefined): string {
	if (ms === undefined || !Number.isFinite(ms)) return "—";
	if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`;
	const s = ms / 1000;
	if (s < 60) return `${s.toFixed(1)}s`;
	const m = Math.floor(s / 60);
	const rest = Math.round(s % 60);
	if (m < 60) return `${m}m${rest.toString().padStart(2, "0")}s`;
	return `${Math.floor(m / 60)}h${(m % 60).toString().padStart(2, "0")}m`;
}

export function fmtBytes(n: number): string {
	if (n < 1024) return `${n}B`;
	if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)}KB`;
	return `${(n / (1024 * 1024)).toFixed(1)}MB`;
}

function shortCommand(command: string, max = 120): string {
	const one = command.replace(/\s+/g, " ").trim();
	return one.length <= max ? one : `${one.slice(0, max - 1)}…`;
}

export function describeTask(snap: TaskSnapshot, now = Date.now()): string {
	const elapsed = snap.durationMs ?? now - snap.startedAt;
	const parts = [
		`${snap.taskId}  ${snap.status.padEnd(9)}  ${fmtDuration(elapsed).padStart(7)}`,
		snap.description ? `  "${snap.description}"` : "",
		`  cmd: ${shortCommand(snap.command)}`,
		`  out: ${fmtBytes(snap.outputBytes)}`,
	];
	if (snap.exitCode !== undefined && snap.exitCode !== null) parts.push(`  exit: ${snap.exitCode}`);
	if (snap.signal) parts.push(`  signal: ${snap.signal}`);
	return parts.join("");
}

function sessionFileOf(ctx: ExtensionContext): string | undefined {
	return (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
}

export interface ToolDef {
	name: string;
	label: string;
	description: string;
	promptSnippet: string;
	promptGuidelines?: string[];
	parameters: unknown;
	exposure: "direct";
	execute: (
		toolCallId: string,
		params: Record<string, unknown>,
		signal?: AbortSignal,
		onUpdate?: unknown,
		ctx?: ExtensionContext,
	) => Promise<ToolTextResult>;
}

export function buildToolDefs(runner: TaskRunner): ToolDef[] {
	const runAsync: ToolDef = {
		name: "run_async",
		label: "Run Async",
		description:
			`Run a shell command in the background and return immediately. Use this for anything that takes longer than ${FOREGROUND_SLEEP_MIN_SECONDS} seconds or duration is uncertain (builds, test suites, dev servers, log tailing) and for waiting on a condition: \`run_async('until grep -q ready build.log; do sleep 2; done')\`. You are notified when the task exits. Output goes to a file (never into this conversation) — read that file with the read tool for progress and query_tasks for status; do not poll with short sleeps. Arm timeoutMs for build/test commands: the harness tree-kills the whole process group on timeout, while shell-level \`timeout\` or piping through grep/tail can orphan a test executable that still holds the output pipe — the task then never exits and never settles (a stall notice every few minutes is your only signal).`,
		promptSnippet: "Start a long command in the background; you are notified when it exits",
		promptGuidelines: [
			`Tasks that take more than ${FOREGROUND_SLEEP_MIN_SECONDS} seconds or duration is uncertain (builds, test suites, waiting on conditions) always run asynchronously via run_async and never block the main conversation — that includes foreground sleeps ≥${FOREGROUND_SLEEP_MIN_SECONDS}s and sleep-poll loops: start it and end your turn, the completion notification wakes you.`,
			"Do not check progress in a tight loop or immediately after starting a task; the exit notification is guaranteed, so query_tasks and reading the output file are for on-demand inspection only. While waiting, waiting means ending your turn — never emit filler output (echo, idle chatter) to pass time; a stall notice (no output growth for a few minutes) is informational, not proof of a hang: keep waiting unless one check proves it stuck.",
		],
		parameters: {
			type: "object",
			properties: {
				command: { type: "string", description: "Shell command (bash syntax) to run in the background." },
				description: { type: "string", description: "Short human label for the task list, e.g. \"cargo test -p pi-link\"." },
				timeoutMs: { type: "number", description: "Optional hard limit; tree-kills the whole process tree and marks killed. Arm it for build/test commands — shell-level `timeout` is NOT equivalent (kills only the direct child, orphaning test exes that hold pipes)." },
			},
			required: ["command"],
		},
		exposure: "direct",
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			const command = String(params.command ?? "");
			if (!command.trim()) return fail("run_async: `command` is required");
			const timeoutMs = typeof params.timeoutMs === "number" && params.timeoutMs > 0 ? params.timeoutMs : undefined;
			try {
				const snap = runner.start({
					command,
					description: typeof params.description === "string" ? params.description : undefined,
					cwd: ctx?.cwd ?? process.cwd(),
					sessionFile: ctx ? sessionFileOf(ctx) : undefined,
					timeoutMs,
					shell: process.env.PF_TASKRUNNER_SHELL?.trim() || undefined,
				});
				return ok(
					`Started ${snap.taskId} (pid ${snap.pid ?? "?"}, ${snap.shell}) — running in background.`,
					`command: ${shortCommand(snap.command, 200)}`,
					`output: ${snap.outputPath}`,
					...(timeoutMs === undefined
						? [
								"No timeoutMs armed: if this command never exits it never settles (stall notices every few minutes are the only signal). Arm timeoutMs for build/test commands — the harness tree-kill is not equivalent to shell-level `timeout`.",
						]
						: []),
					"You will be notified when it exits (status + duration) — failure and kill included, the wake cannot be missed. Do not check status now and do not sleep-poll: query_tasks and the output file are for on-demand inspection, not for reassurance.",
				);
			} catch (error) {
				return fail(`run_async failed: ${error instanceof Error ? error.message : String(error)}`);
			}
		},
	};

	const queryTasks: ToolDef = {
		name: "query_tasks",
		label: "Query Tasks",
		description:
			"List background tasks started with run_async: status, elapsed, exit code, output size. Returns the 20 most recent tasks (cap). Pass running_only=1 to list only still-running tasks. In-memory snapshot, microsecond-cheap — but it is still polling if you call it in a loop; wait for the notification instead.",
		promptSnippet: "List background tasks and their status",
		parameters: {
			type: "object",
			properties: {
				status: {
					type: "string",
					description: "Optional filter: running | completed | failed | cancelled | killed | stopped | lost",
				},
				running_only: { type: "number", description: "1 = return only tasks still running (default 0). Wins over status/includeTerminal." },
				includeTerminal: { type: "boolean", description: "Include finished tasks (default true)." },
				limit: { type: "number", description: `Max rows (default and cap: ${MAX_QUERY_ROWS}).` },
			},
		},
		exposure: "direct",
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			runner.ensureSession(ctx ? sessionFileOf(ctx) : undefined);
			const status = typeof params.status === "string" && params.status.trim() ? params.status.trim() : undefined;
			// running_only=1：只看活任务，压过 status/includeTerminal（模型不用记三个参数的优先级）。
			const runningOnly = params.running_only === 1;
			const includeTerminal = runningOnly ? false : params.includeTerminal !== false;
			const limit = Math.min(
				typeof params.limit === "number" && params.limit > 0 ? Math.floor(params.limit) : MAX_QUERY_ROWS,
				MAX_QUERY_ROWS,
			);
			const rows = runner.query({
				status: runningOnly ? "running" : status as TaskSnapshot["status"] | undefined,
				includeTerminal,
				limit,
			});
			const running = runner.registry.runningCount();
			const terminal = runner.registry.size - running;
			if (rows.length === 0)
				return ok(
					"Do not poll with this tool: every task exit is pushed to you automatically — query only for on-demand status checks.",
					`No tasks match. (${running} running / ${terminal} finished)`,
				);
			return ok(
				"Do not poll with this tool: every task exit is pushed to you automatically — query only for on-demand status checks.",
				`${running} running / ${terminal} finished — snapshot only, not a polling API.`,
				...rows.map((snap) => describeTask(snap)),
			);
		},
	};

	const stopTask: ToolDef = {
		name: "stop_task",
		label: "Stop Task",
		description:
			"Stop a running background task and its whole process tree. The task is marked stopped before the kill (so a natural exit cannot win the race), then killed; finished tasks are a no-op.",
		promptSnippet: "Stop a running background task",
		parameters: {
			type: "object",
			properties: { taskId: { type: "string", description: "Task id from run_async / query_tasks." } },
			required: ["taskId"],
		},
		exposure: "direct",
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			runner.ensureSession(ctx ? sessionFileOf(ctx) : undefined);
			const taskId = String(params.taskId ?? "").trim();
			if (!taskId) return fail("stop_task: `taskId` is required");
			try {
				const before = runner.get(taskId);
				if (!before) return fail(`stop_task: unknown taskId ${taskId}`);
				// registry 是原地冻结，stop() 之后同一个对象就变终态了——必须先把
				// 「调用前是否已终态」记下来，否则永远走进 already 分支。
				const wasTerminal = isTerminalStatus(before.status);
				const snap = runner.stop(taskId);
				if (wasTerminal) {
					return ok(`${taskId} already ${snap.status}; nothing to stop.`);
				}
				return ok(`Stopped ${snap.taskId} (${snap.status}, ${fmtDuration(snap.durationMs)}).`);
			} catch (error) {
				return fail(`stop_task: ${error instanceof Error ? error.message : String(error)}`);
			}
		},
	};

	return [runAsync, queryTasks, stopTask];
}

export function toolNames(): string[] {
	return ["run_async", "query_tasks", "stop_task"];
}
