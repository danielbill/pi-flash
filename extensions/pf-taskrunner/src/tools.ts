/**
 * 四件工具（095-1 §4.1）—— **刻意没有 wait_task**。
 *
 * 「等待」是 runtime 的 promise，不是模型的时间片：run_async 立即返回，退出事件
 * 推回来唤醒模型。模型一旦拿到 wait 工具就会把它当 sleep 用，阻塞语义原地复活
 * （zcode 的 `run_in_background` 与 pi 的 subagent 同为 dispatch-and-return）。
 *
 * 描述里的政策句（「不要用短 sleep 轮询」「until 循环交给本工具」）不是装饰：
 * 它是模型决定用哪件工具的第一触点；T2 的 sleep 守卫会把同一政策做成硬拦截。
 */

import type { ExtensionContext } from "@earendil-works/pi-coding-agent";

import {
	FOREGROUND_SLEEP_MIN_SECONDS,
	MAX_QUERY_ROWS,
	OUTPUT_TAIL_MAX_BYTES,
	READ_TAIL_DEFAULT_BYTES,
} from "./constants.ts";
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
			"Run a shell command in the background and return immediately. Use this for anything slow (builds, test suites, dev servers, log tailing) and for waiting on a condition: `run_async('until grep -q ready build.log; do sleep 2; done')`. You are notified when the task exits. Output goes to a file (never into this conversation) — use read_task_output for progress and query_tasks for status; do not poll with short sleeps.",
		promptSnippet: "Start a long command in the background; you are notified when it exits",
		promptGuidelines: [
			`Use run_async instead of a foreground \`bash\` command that sleeps ${FOREGROUND_SLEEP_MIN_SECONDS}s or more, and instead of any sleep-poll loop: launch the wait with run_async and let the completion notification wake you.`,
			"Do not check progress in a tight loop; query_tasks and read_task_output are for on-demand inspection.",
		],
		parameters: {
			type: "object",
			properties: {
				command: { type: "string", description: "Shell command (bash syntax) to run in the background." },
				description: { type: "string", description: "Short human label for the task list, e.g. \"cargo test -p pi-link\"." },
				timeoutMs: { type: "number", description: "Optional hard limit; the task is killed and marked killed when exceeded." },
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
					"You will be notified when it exits (status + duration). Do not sleep-poll: use read_task_output for progress, query_tasks for status.",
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
			"List background tasks started with run_async: status, elapsed, exit code, output size. In-memory snapshot, microsecond-cheap — but it is still polling if you call it in a loop; wait for the notification instead.",
		promptSnippet: "List background tasks and their status",
		parameters: {
			type: "object",
			properties: {
				status: {
					type: "string",
					description: "Optional filter: running | completed | failed | cancelled | killed | stopped | lost",
				},
				includeTerminal: { type: "boolean", description: "Include finished tasks (default true)." },
				limit: { type: "number", description: `Max rows (default and cap: ${MAX_QUERY_ROWS}).` },
			},
		},
		exposure: "direct",
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			runner.ensureSession(ctx ? sessionFileOf(ctx) : undefined);
			const status = typeof params.status === "string" && params.status.trim() ? params.status.trim() : undefined;
			const includeTerminal = params.includeTerminal !== false;
			const limit = Math.min(
				typeof params.limit === "number" && params.limit > 0 ? Math.floor(params.limit) : MAX_QUERY_ROWS,
				MAX_QUERY_ROWS,
			);
			const rows = runner.query({
				status: status as TaskSnapshot["status"] | undefined,
				includeTerminal,
				limit,
			});
			const running = runner.registry.runningCount();
			const terminal = runner.registry.size - running;
			if (rows.length === 0) return ok(`No tasks match. (${running} running / ${terminal} finished)`);
			return ok(
				`${running} running / ${terminal} finished — snapshot only, not a polling API.`,
				...rows.map((snap) => describeTask(snap)),
			);
		},
	};

	const readTaskOutput: ToolDef = {
		name: "read_task_output",
		label: "Read Task Output",
		description: `Read the tail of a background task's output file. Default ${READ_TAIL_DEFAULT_BYTES / 1024} KiB, max ${OUTPUT_TAIL_MAX_BYTES / 1024} KiB. Large output stays in the file; only the tail enters the conversation.`,
		promptSnippet: "Read the tail of a background task's output",
		parameters: {
			type: "object",
			properties: {
				taskId: { type: "string", description: "Task id from run_async / query_tasks." },
				tailBytes: { type: "number", description: "How many bytes from the end to read." },
			},
			required: ["taskId"],
		},
		exposure: "direct",
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			runner.ensureSession(ctx ? sessionFileOf(ctx) : undefined);
			const taskId = String(params.taskId ?? "").trim();
			if (!taskId) return fail("read_task_output: `taskId` is required");
			const tailBytes =
				typeof params.tailBytes === "number" && params.tailBytes > 0 ? Math.floor(params.tailBytes) : undefined;
			try {
				const { snapshot, read } = runner.readOutput(taskId, tailBytes);
				const head = `${snapshot.taskId} ${snapshot.status} · ${fmtDuration(snapshot.durationMs)} · ${fmtBytes(read.bytes)} total${
					read.truncated ? " (tail only)" : ""
				}`;
				if (!read.text) return ok(head, "(no output yet)");
				return ok(head, read.text);
			} catch (error) {
				return fail(`read_task_output: ${error instanceof Error ? error.message : String(error)}`);
			}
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

	return [runAsync, queryTasks, readTaskOutput, stopTask];
}

export function toolNames(): string[] {
	return ["run_async", "query_tasks", "read_task_output", "stop_task"];
}
