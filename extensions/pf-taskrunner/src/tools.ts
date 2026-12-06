/**
 * 两件工具（095-1 §4.1 终版）—— 后台化已不是工具，而是 **bash 接管的内部行为**
 * （`bash-override.ts`）：agent 侧只剩「执行 + 查询」。
 *
 * - 执行：`bash`（注册同名工具覆盖内置）。预算内同步返回真实结果；超预算 /
 *   声明超预算 → 转后台，回执沿用旧 run_async 那套提示（started / 输出路径 /
 *   结束回合=挂起等闹钟）。
 * - 查询：`query_tasks`；停止：`stop_task`（与 PF 面板停止钮同一实现）。
 *
 * 为何删 run_async（2026-12-06 对齐 zcode）：它是「手动后台化」，接管后同一件
 * 事自动发生；两个都能跑命令的出口只会诱发误选（模型曾把它当等待器用，
 * echo 毛病的前因）。等待仍不提供工具（一旦有 wait 工具就会被当 sleep 用），
 * 输出也不设读工具（自带 `read` 读文件即可）。
 */

import type { ExtensionContext } from "@earendil-works/pi-coding-agent";

import { DEFAULT_TIMEOUT_MS, MAX_QUERY_ROWS } from "./constants.ts";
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
	const queryTasks: ToolDef = {
		name: "query_tasks",
		label: "Query Tasks",
		description:
			"List tasks that bash moved to the background: status, elapsed, exit code, output size. Returns the 20 most recent tasks (cap). Pass running_only=1 to list only still-running tasks. In-memory snapshot, microsecond-cheap — but it is still polling if you call it in a loop; wait for the notification instead.",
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
			properties: { taskId: { type: "string", description: "Task id from a backgrounded bash call / query_tasks." } },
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

	return [queryTasks, stopTask];
}

export function toolNames(): string[] {
	return ["query_tasks", "stop_task"];
}

/**
 * 转后台回执（旧 run_async 那套提示的原样迁移，2026-12-06）：bash 接管后只有
 * 「转后台」这一支用它，模型看到的话术与历史一致，零迁移成本。
 *
 * 回执是模型决定「下一步干什么」的瞬时位置，必须给路而不只给禁令：旧文案
 * 只写「别查状态」不说该做什么，模型于是自己发明 echo 空转（035/095-1 的根因）。
 * 结束回合 = 挂起等闹钟，唤醒必达。
 */
export function backgroundReceipt(
	snap: TaskSnapshot,
	opts: { timeoutMs?: number; tail?: string; foregroundSeconds?: number } = {},
): ToolTextResult {
	// zcode 文案同构：超过阻塞预算被转后台时，第一句必须说清「不是失败、仍在跑、
	// 完成会叫你」；派发即转后台（声明了更长的 timeout）则直说 Started。
	const head =
		(opts.foregroundSeconds ?? 0) > 0
			? `Command exceeded the ${opts.foregroundSeconds}s blocking budget and was moved to the background (ID: ${snap.taskId}, pid ${snap.pid ?? "?"}, ${snap.shell}) — it is still running; you will be notified when it exits (status + duration, failure and kill included).`
			: `Started ${snap.taskId} (pid ${snap.pid ?? "?"}, ${snap.shell}) — running in background; you will be notified when it exits (status + duration, failure and kill included).`;
	const lines = [
		head,
		`command: ${shortCommand(snap.command, 200)}`,
		`output: ${snap.outputPath}`,
		`timeout: ${opts.timeoutMs === undefined ? `${DEFAULT_TIMEOUT_MS / 60_000} min (default)` : fmtDuration(opts.timeoutMs)} — auto-stopped and notified on expiry.`,
	];
	const tail = opts.tail?.trim();
	if (tail) lines.push(`already produced (first ${opts.foregroundSeconds ?? 0}s):\n${tail}`);
	lines.push(
		"The wake cannot be missed: it arrives as a new turn (or steers into the current one) — so end your turn now and do real work, or just wait. There is nothing you can call to pass the time; no-op calls (echo, true, short sleeps) wait for nothing and only burn turns. Use query_tasks or read the output file on demand, never in a poll loop.",
	);
	return ok(lines.join("\n\n"));
}
