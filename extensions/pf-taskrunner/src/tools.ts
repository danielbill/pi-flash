/**
 * 一件工具（095-1 §4.1 终版）—— 后台化已不是工具，而是 **bash 接管的内部行为**
 * （`bash-override.ts`）：agent 侧只剩「执行 + 查询/停止」。
 *
 * - 执行：`bash`（注册同名工具覆盖内置）。预算内同步返回真实结果；超预算 /
 *   声明超预算 → 转后台，回执沿用旧 run_async 那套提示（started / 输出路径 /
 *   结束回合=挂起等闹钟）。
 * - 查询/停止：`bash_bg_task` 两 action——`list` 查状态快照、`stop` 停任务
 *   （与 PF 面板停止钮同一实现）。
 *
 * 【实验 2026-12-11】list action 暂时注释，工具只剩 stop：防 agent 无意义
 * 反复调 list 烧 token。运行中任务的活性感知已由 `<running_tasks>` 状态消息
 * 承担（095-2，集合变化即注入，2026-12-12 从系统提示词节迁移），
 * 终态通知必达，输出按需 read 文件。回退：全文件搜「【实验 2026-12-11】」。
 *
 * 为何删 run_async（2026-12-06 对齐 zcode）：它是「手动后台化」，接管后同一件
 * 事自动发生；两个都能跑命令的出口只会诱发误选（模型曾把它当等待器用，
 * echo 毛病的前因）。等待仍不提供工具（一旦有 wait 工具就会被当 sleep 用），
 * 输出也不设读工具（自带 `read` 读文件即可）。2026-12-10 再收敛：查询/停止
 * 两件并成一件 `bash_bg_task`（action 分派）——少一个工具名，模型选择面更小。
 */

import type { ExtensionContext } from "@earendil-works/pi-coding-agent";

import { DEFAULT_TASK_TIMEOUT_MS /* 【实验 2026-12-11】MAX_QUERY_ROWS 随 list 注销暂不引用 */ } from "./constants.ts";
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
	// 整秒不带小数：回执里 `timeout: 30s` 比 `30.0s` 好看（10ms 内的误差忽略不计）。
	if (s < 60) return ms % 1000 === 0 ? `${s}s` : `${s.toFixed(1)}s`;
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
	const bashBgTask: ToolDef = {
		name: "bash_bg_task",
		label: "Bash BG Task",
		// 【实验 2026-12-11】description 收成 stop-only，原文见下方注释
		description:
			"Stop one task that bash moved to the background (taskId required) and its whole process tree — the task is marked stopped before the kill. Every task exit is pushed to you automatically and finished output is read from the output file.",
		/* —— 【实验 2026-12-11】原双 action 描述，回退时还原 ——
		description:
			"Two actions on tasks that bash moved to the background. action=list: status, elapsed, exit code, output size — the 20 most recent tasks; pass running_only=1 to list only still-running tasks. action=stop: stop one task (taskId required) and its whole process tree — the task is marked stopped before the kill (so a natural exit cannot win the race); finished tasks are a no-op. The list is an in-memory snapshot, microsecond-cheap, but it is still polling if you call it in a loop; wait for the notification instead. The latest running set arrives as a `<running_tasks>` message whenever it changes — rely on that message for liveness instead of calling list; use list for terminal states and history only.",
		—— 实验注释结束 —— */
		promptSnippet: "Stop one background task",
		parameters: {
			type: "object",
			properties: {
				// 【实验 2026-12-11】action 只剩 stop；list 专属参数见下方注释
				action: { type: "string", enum: ["stop"], description: "kill one task's whole process tree, taskId is needed" },
				taskId: { type: "string", description: "action=stop: task id from a backgrounded bash receipt or a `<running_tasks>` message." },
				/* —— 【实验 2026-12-11】list 专属参数，回退时还原 ——
				status: {
					type: "string",
					description: "action=list, optional filter: running | completed | failed | cancelled | killed | stopped | lost",
				},
				running_only: { type: "number", description: "action=list: 1 = return only tasks still running (default 0). Wins over status/includeTerminal." },
				includeTerminal: { type: "boolean", description: "action=list: include finished tasks (default true)." },
				limit: { type: "number", description: `action=list: max rows (default and cap: ${MAX_QUERY_ROWS}).` },
				—— 实验注释结束 —— */
			},
			required: ["action"],
		},
		exposure: "direct",
		async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
			runner.ensureSession(ctx ? sessionFileOf(ctx) : undefined);
			const action = String(params.action ?? "stop").trim().toLowerCase();
			if (action === "stop") return stopTask(runner, params);
			// 【实验 2026-12-11】list 分支注销：调 list/其它 action 一律报错拦下（错误
			// 文案给唯一合法值，模型一次即改）。回退：还原下方注释块 + description/parameters。
			return fail(`bash_bg_task: unknown action "${action}" (only "stop" is available; task exits are pushed to you automatically)`);
			/* —— 【实验 2026-12-11】原 list 分派，回退时还原 ——
			if (action !== "list") return fail(`bash_bg_task: unknown action "${action}" (use "list" or "stop")`);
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
					"Do not poll with this tool: every task exit is pushed to you automatically, query only for on-demand status checks.",
					`No tasks match. (${running} running / ${terminal} finished)`,
				);
			return ok(
				"Do not poll with this tool: every task exit is pushed to you automatically — query only for on-demand status checks.",
				`${running} running / ${terminal} finished — snapshot only, not a polling API.`,
				...rows.map((snap) => describeTask(snap)),
			);
			—— 实验注释结束 —— */
		},
	};

	return [bashBgTask];
}

/** action=stop 的执行体（独立成函数：分派层只管 action 路由）。 */
function stopTask(runner: TaskRunner, params: Record<string, unknown>): ToolTextResult {
	const taskId = String(params.taskId ?? "").trim();
	if (!taskId) return fail("bash_bg_task stop: `taskId` is required");
	try {
		const before = runner.get(taskId);
		if (!before) return fail(`bash_bg_task stop: unknown taskId ${taskId}`);
		// registry 是原地冻结，stop() 之后同一个对象就变终态了——必须先把
		// 「调用前是否已终态」记下来，否则永远走进 already 分支。
		const wasTerminal = isTerminalStatus(before.status);
		const snap = runner.stop(taskId);
		if (wasTerminal) {
			return ok(`${taskId} already ${snap.status}; nothing to stop.`);
		}
		return ok(`Stopped ${snap.taskId} (${snap.status}, ${fmtDuration(snap.durationMs)}).`);
	} catch (error) {
		return fail(`bash_bg_task stop: ${error instanceof Error ? error.message : String(error)}`);
	}
}

export function toolNames(): string[] {
	return ["bash_bg_task"];
}

/**
 * 转后台回执（旧 run_async 那套提示的原样迁移，2026-12-06）：bash 接管后只有
 * 「转后台」这一支用它，模型看到的话术与历史一致，零迁移成本。
 *
 * 回执是模型决定「下一步干什么」的瞬时位置，必须给路而不只给禁令：旧文案
 * 只写「别查状态」不说该做什么，模型于是自己发明 echo 空转（035/095-1 的根因）。
 * 结束回合 = 挂起等闹钟，唤醒必达。
 */
/** `timeout` 回执行（2026-12-13 软预估）：三种口径——未声明 / 低于锅盖（到点
 * 延一次）/ 不低于锅盖（只延不缩 ⇒ 自己就是硬顶）。 */
function timeoutLine(declaredMs: number | undefined): string {
	const ceilingMin = DEFAULT_TASK_TIMEOUT_MS / 60_000;
	if (declaredMs === undefined) {
		return `timeout: ${ceilingMin} min (default) — no estimate given, so this is the hard cap: it gets killed there.`;
	}
	if (declaredMs >= DEFAULT_TASK_TIMEOUT_MS) {
		return `timeout: ${fmtDuration(declaredMs)} (your estimate) — at or above the ${ceilingMin} min auto-extend ceiling, so it is a hard cap: killed there if it overruns.`;
	}
	return `timeout: ${fmtDuration(declaredMs)} (your estimate) — not a hard fuse: if it is still running then, it is auto-extended once to ${ceilingMin} min and you are woken once; only that hard cap kills it. An under-estimate costs one extra wake, not the task.`;
}

export function backgroundReceipt(
	snap: TaskSnapshot,
	opts: { timeoutMs?: number; tail?: string; foregroundSeconds?: number } = {},
): ToolTextResult {
	// 回执文案定稿（2026-12-06 用户两次拍板）：就是旧 run_async 那套，一字不改。
	// 「超预算被转后台」这类 zcode 原文**不进回执**——模型不需要知道内部为何转后台，
	// 它只需要 taskId + 输出路径 + 「结束回合等唤醒」。
	const lines = [
		`Started ${snap.taskId} (pid ${snap.pid ?? "?"}, ${snap.shell}) — running in background; you will be notified when it exits (status + duration, failure and kill included).`,
		// 2026-12-06 用户定版：「结束回合等唤醒」提到第二段
		// 【实验 2026-12-11】「Use bash_bg_task or」摘掉：工具已无 list，留着只会诱导
		// 模型来查状态吃错误。原句：`Use bash_bg_task or read the output file on demand, never in a poll loop.`
		"The system wake cannot be missed: so end your turn now and do real work, or just wait for further user instruction. Running tasks arrive as `<running_tasks>` messages whenever the running set changes. There is nothing you can call to pass the time; no-op calls (echo, true, short sleeps) wait for nothing and only burn turns. Read the output file on demand, never in a poll loop.",
		`command: ${shortCommand(snap.command, 200)}`,
		`output: ${snap.outputPath}`,
		// 2026-12-13 软预估：回执是模型下次写 timeout 的唯一参照点，必须把
		// "上限→预估" 说透，否则它会按硬上限理解而写得更保守（120→60→15）。
		// 三种口径分开写：未声明（无延长）、低于锅盖（到点延一次）、
		// 不低于锅盖（只延不缩 ⇒ 自己就是硬顶，不延）。
		timeoutLine(opts.timeoutMs),
	];
	const tail = opts.tail?.trim();
	if (tail) lines.push(`already produced (first ${opts.foregroundSeconds ?? 0}s):\n${tail}`);
	return ok(lines.join("\n\n"));
}
