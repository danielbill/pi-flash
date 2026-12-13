/**
 * bash 接管 —— zcode `auto_on_timeout` 的等价物（095-1 §4.5 终版，2026-12-06）。
 *
 * 为什么必须接管执行权，而不是继续加闸：闸只能拦「声明」。模型只要不写
 * `timeout` 参数，参数级闸就一条都不触发，前台 `bash` 照样把 turn 阻塞几分钟
 * （真机实录：water-world `capture.py` 两次调用，一次带 `timeout:240`、一次
 * 完全不带）。zcode 不受这个病影响不是因为它闸多，而是 `bash.ts:239` 的
 * `mode:"auto_on_timeout"`：到预算就**转后台**，turn 立刻释放、活继续跑。
 *
 * 本文件把那层语义做进 pi（官方支持注册同名工具替换内置 `bash`：
 * `docs/extensions.md`「Overriding Built-in Tools」）。分工：
 * - **内置实现**负责 shell 解析、环境变量、输出累积/截断、`BashToolDetails`、
 *   renderer 继承 —— 我们只注入 `operations.exec`（pi 留的唯一执行缝隙），
 *   所以结果形状与内置逐字一致，PF 侧卡片渲染零改动；
 * - **本文件**负责执行权：起进程（复用 TaskRunner 的 detached + 落盘 + 台账 +
 *   退出通知），在 `FOREGROUND_BUDGET_MS` 内等结果；等到了就把输出交给内置
 *   组装成正常结果；等不到就**不杀进程**，转后台并立刻返回「你可以歇着了」。
 *
 * 两个语义定死（写进工具 guideline，模型第一触点就知道）：
 * 1. `timeout` 参数 = **任务总时长的预估**（前台等待 + 后台运行），不再是「耐心值」，
 *    也不是硬保险丝（2026-12-13 软预估）：未声明走默认 600s，声明就按声明走
 *    （超过绝对上限 7200s 才钳）；声明值到点 **只算估低了**——自动延长到硬顶
 *    `max(600s, 声明值)` 并发一条唤醒通知，到硬顶才杀（095-2 决策 #21）。
 *    任务必然结算、通知必然到达。
 * 2. `to_async_timer` 参数 = **转异步前的前台等待**，两档：缺省/非 0 = 默认
 *    15s；**0 = 不等，派发即转后台**（显式异步声明，zcode `run_in_background`
 *    收编进同一参数，避免双出口误选）；与模型写不写 `timeout` 无关
 *    （2026-12-06 用户拍板：「是 0 和 15，15 是默认值」）。
 */

import { rmSync } from "node:fs";
import { StringDecoder } from "node:string_decoder";

import {
	DEFAULT_TASK_TIMEOUT_MS,
	FOREGROUND_BUDGET_MS,
	FOREGROUND_BUDGET_SECONDS,
	MAX_TASK_TIMEOUT_MS,
	TO_ASYNC_TIMER_IMMEDIATE_SECONDS,
} from "./constants.ts";
import { readDelta, readTail } from "./output.ts";
import type { TaskRunner } from "./runner.ts";
import { backgroundReceipt, type ToolTextResult } from "./tools.ts";
import { isTerminalStatus, type TaskSnapshot } from "./types.ts";

export interface ForegroundExecOptions {
	onData: (data: Buffer) => void;
	signal?: AbortSignal;
	timeout?: number;
	env?: NodeJS.ProcessEnv;
}

export interface ForegroundExecResult {
	exitCode: number | null;
}

export interface ForegroundOpsDeps {
	runner: TaskRunner;
	/** 会话台账文件（runner.start 必需）。 */
	sessionFile?: string;
	/** 前台等待预算（ms）。生产用 FOREGROUND_BUDGET_MS，测试注入小值。 */
	budgetMs?: number;
	/** 输出轮询间隔（ms）。 */
	pollMs?: number;
	/** 模型 `timeout` 参数 → 任务总上限（ms）。默认 ×1000。 */
	capMsFor?: (timeoutSeconds: number | undefined) => number | undefined;
	/**
	 * runner.start 不可用（没有 session 文件 / 台账不可写）时的回落：内置本地
	 * shell 执行。缺省则把错误抛给模型。
	 */
	fallback?: (
		command: string,
		cwd: string,
		options: ForegroundExecOptions,
	) => Promise<ForegroundExecResult>;
}

export interface ForegroundOpsState {
	/** 本次 exec 转后台后的 taskId；预算内完成则为 null。 */
	detachedTaskId: string | null;
	/** 最近一次 exec 的 taskId（诊断/测试用）。 */
	lastTaskId: string | null;
	/** 最近一次 exec 的任务总时长上限（ms）——回执里的 timeout 行用它。 */
	lastTimeoutMs: number | undefined;
	/** 最近一次前台实际等待秒数（= 预算，或声明的更短上限）。 */
	lastForegroundSeconds: number;
}

type Outcome =
	| { kind: "settled"; snap: TaskSnapshot }
	| { kind: "budget" }
	| { kind: "abort" };

/** 一次 exec 的全部可观测结果；`exec` 返回 exit code，状态放这里。 */
export class ForegroundOperations {
	readonly state: ForegroundOpsState = {
		detachedTaskId: null,
		lastTaskId: null,
		lastTimeoutMs: undefined,
		lastForegroundSeconds: 0,
	};
	readonly #deps: ForegroundOpsDeps;

	constructor(deps: ForegroundOpsDeps) {
		this.#deps = deps;
	}

	async exec(
		command: string,
		cwd: string,
		options: ForegroundExecOptions,
	): Promise<ForegroundExecResult> {
		this.state.detachedTaskId = null;
		const { runner } = this.#deps;
		const baseBudget = this.#deps.budgetMs ?? FOREGROUND_BUDGET_MS;
		const pollMs = this.#deps.pollMs ?? 150;
		// 模型声明的 `timeout` = 任务总时长上限：声明就按声明走（3600 = 一小时），
		// 只有超过绝对上限 7200s 才钳到 MAX_TASK_TIMEOUT_MS，到点杀整棵进程树 +
		// 结算通知。未声明则交给 runner 的默认值（DEFAULT_TASK_TIMEOUT_MS，600s）。
		const declaredMs = this.#deps.capMsFor
			? this.#deps.capMsFor(options.timeout)
			: options.timeout === undefined
				? undefined
				: Math.round(options.timeout * 1000);
		const capMs = declaredMs === undefined ? undefined : Math.min(declaredMs, MAX_TASK_TIMEOUT_MS);
		// 前台等待恒为预算（默认 10s，`to_async_timer` 可调），**声明 timeout 不再跳过等待**。
		// 2026-12-06 真机教训：模型习惯给每条快命令写 `timeout:15`（grep/sed/awk），
		// 早前「声明 > 预算 → 派发即转后台」把它们全丢后台，输出不回内联，5s 形同虚设。
		// 声明只决定任务总上限（绝对锅盖 7200s）；声明比预算短就按声明等。
		const budgetMs = capMs === undefined ? baseBudget : Math.min(baseBudget, capMs);
		let snap: TaskSnapshot;
		try {
			snap = runner.start({
				command,
				cwd,
				sessionFile: this.#deps.sessionFile,
				// 不写 description：PF 面板的标题回落用 command 全文（点击看全文），
				// 早前写固定的「foreground bash」导致一堆同名条目分不清谁是谁。
				// 预算内结果内联交付，结算时不再发唤醒消息（否则每条快命令多烧一个 turn）。
				notifyOnSettle: false,
				// 转后台之前不写台账/不出现在任务面板（否则每条 grep 都挂一个
				// 「foreground bash 已完成」卡片）；`arm()` 时才补写 started 行入账。
				hidden: true,
				timeoutMs: capMs,
			});
		} catch (error) {
			if (this.#deps.fallback) return this.#deps.fallback(command, cwd, options);
			throw error;
		}
		this.state.lastTaskId = snap.taskId;
		this.state.lastTimeoutMs = capMs;
		// 向上取整：300ms 也是「被占用了 1s」，别在回执里报 0s。
		this.state.lastForegroundSeconds = Math.ceil(budgetMs / 1000);

		// 输出流式回灌：文件是唯一缓冲（大产出不进内存），内置累积器照旧截断。
		let offset = 0;
		const decoder = new StringDecoder("utf8");
		const pump = () => {
			const delta = readDelta(snap.outputPath, offset);
			offset = delta.next;
			if (delta.buffer.length === 0) return;
			const text = decoder.write(delta.buffer);
			if (text) options.onData(Buffer.from(text, "utf8"));
		};
		const ticker = setInterval(pump, pollMs);
		ticker.unref?.();
		try {
			const outcome = await raceOutcome(runner.wait(snap.taskId), budgetMs, options.signal);
			// 先把最后一段增量读完再判结局：结算（＃finish）已把 hidden 摘下，
			// 输出文件由这里删，否则 pump 会读空。
			pump();
			if (outcome.kind === "settled") {
				discardOutput(snap);
				return { exitCode: exitCodeOf(outcome.snap) };
			}
			// 预算耗尽 / abort：**不杀进程**，摘掉静默位后转后台，退出时照常唤醒。
			if (!runner.arm(snap.taskId)) {
				const latest = runner.get(snap.taskId) ?? snap;
				discardOutput(latest);
				return { exitCode: exitCodeOf(latest) };
			}
			this.state.detachedTaskId = snap.taskId;
			return { exitCode: 0 };
		} finally {
			clearInterval(ticker);
		}
	}
}

/** 便捷构造（index.ts 与测试共用）。 */
export function createForegroundOperations(deps: ForegroundOpsDeps): ForegroundOperations {
	return new ForegroundOperations(deps);
}

/** 预算内完成的前台命令：结果已内联，输出文件不留给面板/磁盘（零留痕）。 */
function discardOutput(snap: TaskSnapshot): void {
	try {
		rmSync(snap.outputPath, { force: true });
	} catch {
		/* 删不掉不影响结果 */
	}
}

/**
 * 竞速：结算 / 预算耗尽 / abort。
 *
 * abort **不杀进程**：活保住，转后台，退出时通知（与 zcode 的 turn 中止同向——
 * 中止的是等待，不是命令）。
 */
function raceOutcome(
	settled: Promise<TaskSnapshot>,
	budgetMs: number,
	signal?: AbortSignal,
): Promise<Outcome> {
	return new Promise<Outcome>((resolve) => {
		let done = false;
		const finish = (outcome: Outcome) => {
			if (done) return;
			done = true;
			clearTimeout(timer);
			signal?.removeEventListener("abort", onAbort);
			resolve(outcome);
		};
		const timer = setTimeout(() => finish({ kind: "budget" }), Math.max(0, budgetMs));
		timer.unref?.();
		const onAbort = () => finish({ kind: "abort" });
		if (signal) {
			if (signal.aborted) onAbort();
			else signal.addEventListener("abort", onAbort, { once: true });
		}
		settled.then((snap) => finish({ kind: "settled", snap }), () => finish({ kind: "budget" }));
	});
}

/** 退出码口径与内置一致：信号击杀按 128+n，无码按失败。 */
function exitCodeOf(snap: TaskSnapshot): number {
	if (typeof snap.exitCode === "number") return snap.exitCode;
	return snap.status === "completed" ? 0 : 137;
}

/** 转后台回执（旧 `run_async` 那套提示原样迁移）。无转后台则返 null。 */
export function detachReceipt(
	runner: Pick<TaskRunner, "get">,
	state: ForegroundOpsState,
): ToolTextResult | null {
	const taskId = state.detachedTaskId;
	if (!taskId) return null;
	const snap = runner.get(taskId);
	if (!snap) return null;
	let tail = "";
	try {
		tail = readTail(snap.outputPath, 4096).text;
	} catch {
		// 读不到不影响回执
	}
	return backgroundReceipt(snap, {
		timeoutMs: state.lastTimeoutMs,
		tail,
		foregroundSeconds: state.lastForegroundSeconds,
	});
}

/** 提示词元数据：`promptSnippet`/`promptGuidelines` **不继承**内置（官方明确），
 *  必须逐字抄回，再补一句接管语义——模型第一时间就知道 timeout 是总时长。 */
export const BASH_PROMPT_SNIPPET = "Execute bash commands (ls, grep, find, etc.)";

export const BASH_PROMPT_GUIDELINES: readonly string[] = [
	"You can inspect PI_* environment variables for current model and session details.",
	`A foreground command that is still running after the ${FOREGROUND_BUDGET_SECONDS}s foreground budget is moved to the background: you get a task id and are woken when it exits, so never wait for it yourself. For a command you already know is long (test suites, builds), pass to_async_timer: 0 to skip the foreground wait and dispatch it straight to the background; the timeout parameter is the task's total duration budget (an estimate, see below), not a wait duration.`,
	`The timeout parameter is an ESTIMATE of how long the command needs, not a fuse: if it is still running when the estimate expires, the task is auto-extended once (up to ${DEFAULT_TASK_TIMEOUT_MS / 60_000}s) and you are woken once; only that hard cap kills it. So write your honest expectation (120 for a quick check, 600 for a full build/test); a low estimate no longer saves time, it just costs one extra wake, and an estimate at or above ${DEFAULT_TASK_TIMEOUT_MS / 60_000}s is itself the hard cap.`,
];

/** `to_async_timer` 参数在 schema 里的长相（TypeBox 是纯 JSON schema，直接拼）。
 *  两档：0 = 直接异步；缺省/其他值 = 默认 15s（不设 maximum——非 0 值在
 *  `resolveForegroundBudgetMs` 里一律归默认档，schema 不必再拦一道）。 */
export const TO_ASYNC_TIMER_PARAM = {
	type: "number",
	description:
		`0 = dispatch straight to the background (no foreground wait) — for commands you already know are long. Omitted or any other value = default ${FOREGROUND_BUDGET_SECONDS}s foreground wait.`,
	minimum: TO_ASYNC_TIMER_IMMEDIATE_SECONDS,
} as const;

/** 把 `to_async_timer` 拼进内置 bash 的参数表（保留原字段与 required），
 *  并把 `timeout` 的描述换成接管后的真语义（2026-12-13 软预估：硬上限 →
 *  预估 + 到点自动延长一次）。不改内置描述等于没改：模型仍按「保险丝」
 *  理解，会越写越小（120 → 60 → 15）。 */
export function withToAsyncTimer(parameters: unknown): unknown {
	const base = (parameters ?? {}) as { properties?: Record<string, unknown>; required?: string[] };
	const props: Record<string, unknown> = { ...(base.properties ?? {}) };
	const timeoutParam = props.timeout as { description?: string } | undefined;
	if (timeoutParam && typeof timeoutParam === "object") {
		props.timeout = { ...timeoutParam, description: BASH_TIMEOUT_DESCRIPTION };
	}
	return { ...base, properties: { ...props, to_async_timer: TO_ASYNC_TIMER_PARAM } };
}

/** `timeout` 参数的 schema 描述（覆盖内置：内置说它是硬上限/超时秒数）。 */
export const BASH_TIMEOUT_DESCRIPTION =
	`Total duration budget in seconds — an ESTIMATE of how long the command needs, not a fuse. ` +
	`If it is still running when the estimate expires, the task is auto-extended once (up to ${DEFAULT_TASK_TIMEOUT_MS / 60_000}s) and you are woken once; only that hard cap kills it. ` +
	`Write your honest expectation (120 quick check, 600 full build); a low estimate costs one extra wake instead of saving time, and a value at or above ${DEFAULT_TASK_TIMEOUT_MS / 60_000}s is itself the hard cap.`;

/** 模型声明的 `to_async_timer` → 前台预算（ms）。**两档**：0 = 直接异步（0ms）；
 *  缺省/非法/非 0 一律按默认 15s（没有连续区间，2026-12-06 用户拍板）。 */
export function resolveForegroundBudgetMs(
	params: unknown,
	overrideMs?: number,
): number {
	if (overrideMs !== undefined) return overrideMs; // PI_FLASH_BASH_BUDGET / 测试注入优先
	const raw = (params as { to_async_timer?: unknown } | undefined)?.to_async_timer;
	if (raw === TO_ASYNC_TIMER_IMMEDIATE_SECONDS) return 0;
	return FOREGROUND_BUDGET_MS;
}

export interface BashOverrideSdk {
	createBashToolDefinition: (
		cwd: string,
		options?: { operations?: unknown },
	) => {
		description?: string;
		parameters: unknown;
		execute: (
			toolCallId: string,
			params: unknown,
			signal: AbortSignal | undefined,
			onUpdate: unknown,
			ctx: unknown,
		) => Promise<{ content: Array<{ type: "text"; text: string }> }>;
	};
	createLocalBashOperations: () => {
		exec: (command: string, cwd: string, options: ForegroundExecOptions) => Promise<ForegroundExecResult>;
	};
}

/** 极简 registerTool 面（只取用到的字段，避免把 pi 类型拖进单测）。 */
export interface RegisterToolApi {
	registerTool: (definition: Record<string, unknown>) => void;
}

export interface BashOverrideDeps {
	runner: TaskRunner;
	budgetMs?: number;
	pollMs?: number;
	sessionFileOf: (ctx: unknown) => string | undefined;
	sdk: BashOverrideSdk;
	/** 空转刻度注解（noop-wait.ts）：预算内完成的 echo/true/pwd… 在真实输出后
	 *  追加教学注；返回 null = 不注。记账在 tool_call 钩子，这里只读不记。
	 *  第二参 = 调用方 ctx：注解按会话键读数（与钩子的记账键同一来源）。 */
	annotateNoopTick?: (command: string, ctx: unknown) => string | null;
}

/**
 * 注册 `bash` 覆盖（replace 内置，官方支持，无警告）。
 *
 * 内层每次调用才创建：`createBashToolDefinition(ctx.cwd, ...)` 把 cwd 固化在
 * 定义里，而 cwd 属于会话上下文，不能在建工具时定死。
 */
export function registerBashOverride(pi: RegisterToolApi, deps: BashOverrideDeps): void {
	const { runner, sdk } = deps;
	const sample = sdk.createBashToolDefinition(process.cwd(), {});
	pi.registerTool({
		name: "bash",
		label: "bash",
		description: sample.description ?? "Execute bash commands (ls, grep, find, etc.)",
		promptSnippet: BASH_PROMPT_SNIPPET,
		promptGuidelines: BASH_PROMPT_GUIDELINES,
		parameters: withToAsyncTimer(sample.parameters),
		async execute(
			toolCallId: unknown,
			params: unknown,
			signal: AbortSignal | undefined,
			onUpdate: unknown,
			ctx: unknown,
		) {
			const cwd = (ctx as { cwd?: string } | undefined)?.cwd ?? process.cwd();
			const ops = createForegroundOperations({
				runner,
				sessionFile: deps.sessionFileOf(ctx),
				// `to_async_timer`（10–20s，默认 10s）只决定前台等多久，不看 `timeout`。
				budgetMs: resolveForegroundBudgetMs(params, deps.budgetMs),
				pollMs: deps.pollMs,
				fallback: (command, workdir, options) => sdk.createLocalBashOperations().exec(command, workdir, options),
			});
			const inner = sdk.createBashToolDefinition(cwd, { operations: ops });
			let result: { content: Array<{ type: "text"; text: string }> };
			try {
				result = await inner.execute(toolCallId, params, signal, onUpdate, ctx);
			} catch (error) {
				// abort 转后台时内置层可能抛错；回执优先，别把已接管的活弄丢
				const receipt = detachReceipt(runner, ops.state);
				if (receipt) return receipt;
				throw error;
			}
			// 转后台：整份结果换成 run_async 式回执（含已产出尾巴），不再给「半截输出」。
			// 预算内完成：空转刻度（echo/true/pwd…）在真实输出后追加教学注（noop-wait.ts）。
			const receipt = detachReceipt(runner, ops.state);
			if (receipt) return receipt;
			const command = typeof (params as { command?: unknown } | undefined)?.command === "string"
				? (params as { command: string }).command
				: "";
			const tickNote = command ? deps.annotateNoopTick?.(command, ctx) : null;
			if (!tickNote) return result;
			const last = result.content[result.content.length - 1];
			if (last?.type === "text") last.text = `${last.text}\n\n${tickNote}`;
			return result;
		},
	});
}
