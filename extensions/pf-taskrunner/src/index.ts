/**
 * pf-taskrunner — extension entry（095-1 T1：骨架）。
 *
 * 只有接线：注册三件工具 + 两个会话钩子。业务在 runner/registry/ledger/bash。
 *
 * 三条边界，改代码前先读：
 * 1. **通知走 pi 原生渠道，与 pf-subagents 完全同款**：结算只写台账 +
 *    claim；随后由 `onSettled` 走三件套——`appendEntry("task-settled")`
 *    （面板当帧切终态）+ `ctx.ui.notify`（**人的通知 = 扩展消息 toast**，
 *    pf-subagents 的「子代理完成」也走这条通道）+ `pi.sendMessage
 *    ({customType:"task-completion", display:false})`（只给 agent，空闲
 *    `triggerTurn`、流式中 `steer`）。不向 PF 用户队列注入。
 * 2. **transcript 零接触**：台账是 started/updated 的唯一去处；终态 custom
 *    message 只给模型读，PF 侧三处过滤（msgs_from_tail/ingest/stream），
 *    不渲染任何会话内元素（2026-11-29 用户定调：通知 = toast，不要卡片/行）。
 * 3. **正常退出全杀、崩溃不假装收尾**：pi 被 SIGKILL 时本钩子不会跑，孤儿由
 *    PF 侧 pid 探活裁决（095-1 §6/§7）。
 */

import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

import { DEFAULT_TASK_TIMEOUT_MS, EXTENSION_GRACE_MS, OUTPUT_VIEW_LOCK_MS } from "./constants.ts";
import { registerBashOverride, type BashOverrideSdk } from "./bash-override.ts";
import { TaskRunner } from "./runner.ts";
import { isPosixShell, resolveShell } from "./shell.ts";
import { classifyNoopTick, classifyRunningOutputPoll, classifyRunningOutputRead, noopStopReason } from "./noop-wait.ts";
import { attachFinishingWork } from "./finishing-work.ts";
import { evaluateForegroundSleep } from "./sleep-guard.ts";
import { completionContent, extensionContent } from "./notify.ts";
import { readReceiptTail } from "./output.ts";
import {
	evalRunningTasksMessage,
	lastSnapshotInBranch,
	RUNNING_TASKS_CHANGE_EVENT,
	RUNNING_TASKS_CUSTOM_TYPE,
} from "./running-section.ts";
import { buildToolDefs, fmtDuration } from "./tools.ts";
import type { TaskSnapshot, TaskStatus } from "./types.ts";

const TASK_COMPLETION_TYPE = "task-completion";
const TASK_SETTLED_ENTRY = "task-settled";
/** 预估到点自动延长的唤醒消息类型（095-2 决策 #21）：独立类型而不是复用
 *  task-completion——PF 面板/产物按类型分支，结算语义不能被延长污染。 */
const TASK_EXTENDED_TYPE = "task-extended";

/**
 * 诊断/测试缝：扩展之外拿到本实例的 `TaskRunner`。
 *
 * agent 侧已经没有「启动后台任务」的工具（run_async 已并入 bash 接管），
 * 而通知链路（settle → appendEntry/notify/sendMessage）仍需有地方起一个任务——
 * 这在测试与真机排障里是唯一入口，不想为它保留一个隐藏工具。
 */
export const taskrunnerDiagnostics: { runner: TaskRunner | null } = { runner: null };

/** toast 主标签软裁剪：toast 固定 500px 可换行，这里只防超长描述失控。 */
const TOAST_LABEL_CHARS = 80;

function clip(text: string, max: number): string {
	return text.length > max ? `${text.slice(0, max)}…` : text;
}

function completionDetails(snap: TaskSnapshot) {
	return {
		taskId: snap.taskId,
		status: snap.status,
		exitCode: snap.exitCode ?? null,
		durationMs: snap.durationMs ?? null,
		outputPath: snap.outputPath ?? null,
	};
}

/** toast 标题照搬 pf-subagents `title()`：完成一个词，其余带停因。 */
function completionToast(snap: TaskSnapshot): string {
	const title = snap.status === "completed" ? "后台任务完成" : `后台任务结束（${snap.status}）`;
	// 主标签 = description（任务列表同款人类可读名），没传才退回 taskId——
	// 2026-12 用户报：toast 显示裸 UUID 与列表（description）不一致。
	const label = clip(snap.description?.trim() ? snap.description : snap.taskId, TOAST_LABEL_CHARS);
	const dur = snap.durationMs === undefined ? "" : ` · ${(snap.durationMs / 1000).toFixed(1)}s`;
	return `${title} ${label}${dur}`;
}

/** toast 级别跟终态走：完成=info；failed/lost=error；用户中断/杀停=warning。
 * 2026-12 用户报：失败任务也传 info，PF 弹成功框（青 check）提示出错内容。 */
function notifyLevel(status: TaskStatus): "info" | "warning" | "error" {
	switch (status) {
		case "completed":
			return "info";
		case "failed":
			case "lost":
			return "error";
		default:
			return "warning";
	}
}

function sessionFileOf(ctx: ExtensionContext): string | undefined {
	return (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
}

/** 当前 leaf 链（开机播种在册快照用）；sessionManager 不带 getBranch = 空链。 */
function sessionBranchOf(ctx: ExtensionContext): unknown[] {
	return (ctx.sessionManager as unknown as { getBranch?: () => unknown[] }).getBranch?.() ?? [];
}

/**
 * 前台等待预算（ms）：`PI_FLASH_BASH_BUDGET` 可覆盖——`0` 在调用处直接禁用接管，
 * 正数是秒数（QA/调试用小预算验转后台路径）。
 *
 * **未设必须返回 undefined**：`undefined` = 交给每次调用自己的 `to_async_timer`
 * 决定（默认 10s、10–20s 可调）；这里若回落成默认值，参数就永远被盖掉
 * （2026-12-06 真机：`to_async_timer: 20` 不生效的根因就是这里返回了 10s）。
 */
function budgetMsFromEnv(): number | undefined {
	const raw = process.env.PI_FLASH_BASH_BUDGET;
	if (raw === undefined || raw.trim() === "") return undefined;
	const seconds = Number(raw);
	if (!Number.isFinite(seconds) || seconds <= 0) return undefined;
	return Math.round(seconds * 1000);
}

/** 默认锅盖（ms）：`PI_FLASH_TASK_TIMEOUT_MS` 可覆盖——**仅供 QA/调试**缩短
 * 硬顶以验证软预估路径（真机要等 10 分钟才能看到一次延长）。与
 * `PI_FLASH_BASH_BUDGET` 同类：未设就是生产值，设错（非数字/≤0）也回落。 */
function defaultTaskTimeoutMs(): number {
	const raw = process.env.PI_FLASH_TASK_TIMEOUT_MS;
	if (raw === undefined || raw.trim() === "") return DEFAULT_TASK_TIMEOUT_MS;
	const ms = Number(raw);
	if (!Number.isFinite(ms) || ms <= 0) return DEFAULT_TASK_TIMEOUT_MS;
	return Math.round(ms);
}

/** 防抖宽限（ms）：`PI_FLASH_EXTENSION_GRACE_MS` 可覆盖——**仅供 QA/测试**缩短
 *  软预估到点的防抖窗口（生产 EXTENSION_GRACE_MS = 3s），与
 *  `PI_FLASH_TASK_TIMEOUT_MS` 同类：未设就是生产值，设错（负数/非数字）回落。
 *  显式 `0` 是合法值（关掉防抖），与「设错回落」区分。 */
function extensionGraceMs(): number {
	const raw = process.env.PI_FLASH_EXTENSION_GRACE_MS;
	if (raw === undefined || raw.trim() === "") return EXTENSION_GRACE_MS;
	const ms = Number(raw);
	if (!Number.isFinite(ms) || ms < 0) return EXTENSION_GRACE_MS;
	return Math.round(ms);
}

/** 运行时取 pi SDK（`createBashToolDefinition`）——失败就回落到内置 bash。 */
async function loadBashOverrideSdk(): Promise<BashOverrideSdk | null> {
	try {
		return (await import("@earendil-works/pi-coding-agent")) as unknown as BashOverrideSdk;
	} catch {
		return null;
	}
}

export default function pfTaskrunner(pi: ExtensionAPI): void {
	let notifySettled: ((snap: TaskSnapshot) => void) | null = null;
	let notifyStarted: ((snap: TaskSnapshot) => void) | null = null;
	let notifyExtended: ((snap: TaskSnapshot) => void) | null = null;
	let bashOverrideDone = false;
	/** 运行中任务输出查看锁：taskId → 上次放行时间。首次放行，之后距上次
	 * 不足 OUTPUT_VIEW_LOCK_MS 的查看一律 block + terminate（决策 #29）。
	 * 间隔不告诉模型；任务结算即清。 */
	const lastOutputViewAt = new Map<string, number>();
	const allowOutputView = (taskId: string, now = Date.now()): boolean => {
		const last = lastOutputViewAt.get(taskId);
		if (last !== undefined && now - last < OUTPUT_VIEW_LOCK_MS) return false;
		lastOutputViewAt.set(taskId, now);
		return true;
	};
	const runner = new TaskRunner({
		onSettled: (snap) => {
			lastOutputViewAt.delete(snap.taskId);
			notifySettled?.(snap);
		},
		// 095-2 决策 #16：变化点主动注入快照（派发 = 0→N 可见变化；session_start
		// 里赋 notifyStarted，未赋时无操作）
		onStarted: (snap) => {
			notifyStarted?.(snap);
		},
		// 095-2 决策 #21：预估到点自动延长 = 唯一的决策点，唤醒一次（模型自己
		// 决定 stop 还是继续等）。结算通知链不受影响。
		onExtended: (snap) => {
			notifyExtended?.(snap);
		},
		defaultTimeoutMs: defaultTaskTimeoutMs(),
		extensionGraceMs: extensionGraceMs(),
	});
	taskrunnerDiagnostics.runner = runner;

	for (const def of buildToolDefs(runner)) {
		pi.registerTool({
			name: def.name,
			label: def.label,
			description: def.description,
			promptSnippet: def.promptSnippet,
			promptGuidelines: def.promptGuidelines,
			parameters: def.parameters as never,
			exposure: def.exposure,
			async execute(
				toolCallId: string,
				params: Record<string, unknown>,
				signal: AbortSignal | undefined,
				onUpdate: unknown,
				ctx: ExtensionContext,
			) {
				return (await def.execute(toolCallId, params, signal, onUpdate, ctx)) as never;
			},
		});
	}

	// 095-1-T3【停止】的用户入口：PF 功能栏行内停止钮发 `/pf-task-stop <id>`。
	// RPC 没有「调用工具」通道，扩展命令是唯一能让**用户**点到与模型
	// `bash_bg_task` stop 同一份实现的方式（pi 在进入 agent 轮之前同步执行，
	// disposition=handled，不进 transcript）。
	pi.registerCommand("pf-task-stop", {
		description: "停止一个运行中的后台任务（PF 功能栏停止按钮）",
		handler: async (args) => {
			const taskId = args.trim();
			if (!taskId) return;
			try {
				runner.stop(taskId);
			} catch {
				// 未知/已结算：面板按台账收敛，这里不制造噪音
			}
		},
	});

	// 095-1 §4.5 第四层（系统提示）：2026-12-07 删的等待协议节 2026-12-16 加回，
	// 文案对齐 zcode 系统提示的 Finishing work 节（finishing-work.ts）。
	attachFinishingWork(pi);

	// 095-1 §4.5（硬闸）——只留一道：zcode 同款的「前台 sleep ≥ 25s 拦」。
	//
	// 这里的进化史值得留着：参数级闸全部死在这条规律上——**闸只能拦「声明」，
	// 拦不住模型不写参数**。
	// - 「显式 timeout > 25s 拦」：把 zcode 只用于 sleep 的 25s 误套到 timeout
	//   参数上，既误伤 `cargo test`+timeout:120，又制造了「退守写 timeout:15」
	//   的 Goodhart 边界（空转 echo 的前因）；已删。
	// - 「裸 echo 空转拦」：无界枚举（true/pwd/date/:/printf 换原语即绕过）+ 无
	//   running 上下文即放行；zcode 根本没这道闸；已删。
	// - 「显式 timeout > 120s 拦」：真机里 `bash capture.py`（**不带 timeout**）
	//   照样阻塞 turn 几分钟——闸根本没参手。已删，改由 bash-override 接管
	//   执行权（到预算真转后台，与模型怎么写无关）。
	//
	// 所以等待的治理现在分两层：系统提示（finishing_work 节）+ zcode 式回执
	// 管动机，bash 接管管事实，sleep 闸管那个 zcode 也拦的特例。
	//
	// 空转闸（2026-12-16 定稿）：等待语境（有 running 后台任务）下，无信息增益
	// 命令（echo/true/pwd/date/短 sleep/exit…）或读在跑任务输出（带 taskId）
	// 一旦命中就 blocked + terminate 直接停掉本回合——不教学、不数梯子。
	// zcode 实录（同模型无空转闸也从不空转）证明教学不是关键；教学注与长拦截
	// 文案只是等待期上下文噪声（docs/模块设计/095-1 §4.5）。
	// 2026-12-19：结算/超时唤醒回执已直接附末 50 行输出（readReceiptTail），
	// 模型不需要自己偷看；但正常诊断/用户要求时看一次仍合理，所以不是一刀切：
	// 运行中查看同一任务输出有 1 分钟间隔锁（首查放行，1 分钟内再查 block +
	// terminate；间隔不告诉模型，决策 #29），任务结算后读全量不受限。
	pi.on("tool_call", (event) => {
		if (event.toolName === "bash") {
			const command = (event.input as { command?: unknown } | undefined)?.command;
			if (typeof command !== "string") return;
			const posix = isPosixShell(resolveShell());
			const sleepVerdict = evaluateForegroundSleep(command, {
				posixShell: posix,
				// bash 接管恒可用（注册失败或应急开关关掉时才有回落）；
				// 留参数是为了将来执行端口受限时有地方落放行条件。
				backgroundAvailable: true,
				// 已有后台任务在跑 → 建议文案改成「结束回合」。旧文案教的 until-loop
				// 会造出第二个后台「监听器」任务（2026-12-15 会话 01a27bd0 教训）。
				runningBackgroundTasks: runner.registry.runningCount() > 0,
			});
			if (sleepVerdict) return { block: true, reason: sleepVerdict.reason };
			const running = runner.registry.running();
			// 无等待语境的 echo（正常输出/脚本片段）不是空转，不拦。
			if (running.length === 0) return;
			const tick = classifyNoopTick(command, { posixShell: posix });
			if (tick) {
				// 空转命中：不教学，直接 block + terminate 停止模型（结束本回合，等唤醒）。
				return { block: true, reason: noopStopReason("no-op"), terminate: true };
			}
			const pollTaskId = classifyRunningOutputPoll(command, running, { posixShell: posix });
			if (!pollTaskId) return;
			if (allowOutputView(pollTaskId)) return;
			return { block: true, reason: noopStopReason("poll"), terminate: true };
		}
		// read 同封底（2026-12-18 会话 01a28b35：bash 闸拦得住，read 读在跑
		// 任务 .out 泄漏 3 次）：与 bash 轮询共用同一把查看间隔锁。
		if (event.toolName === "read") {
			const running = runner.registry.running();
			if (running.length === 0) return;
			const path = (event.input as { path?: unknown } | undefined)?.path;
			if (typeof path !== "string") return;
			const pollTaskId = classifyRunningOutputRead(path, running);
			if (!pollTaskId) return;
			if (allowOutputView(pollTaskId)) return;
			return { block: true, reason: noopStopReason("poll"), terminate: true };
		}
	});

	// 095-2【<running_tasks> 状态消息】——运行中任务的模型侧任务感知上下文。
	// 2026-12-12 用户令：系统提示词节 → role:"custom" 消息（变更驱动）。依据：
	// 探针实测节 patch 折进系统提示词区被模型当环境背景（与 <cwd> 同权重，
	// 注意力低位），custom 消息落请求尾部紧贴用户消息；教训同源：plan_mode
	// 提醒此前从未到达模型。纪律不变：数据非教学、静态字段零 churn、渲染
	// 纯函数（running-section.ts 头注）。**变更驱动**：内容与上次已发一致则
	// 静默，集合变化才注入一条 display:false 消息。**注入点**：
	// 变化点主动（任务派发 onStarted / 结算 onSettled 后，**非唤醒**通道
	// ——不带走一轮，见 pushRunningTasks 注释的真机教训）
	// + 轮首 before_agent_start 兑底（没变化仍静默）。**集合
	// N→0 清空时发一条空壳（content=""）作为清除信号**：PF 面板收到
	// 即撤下旧快照（2026-12-12 用户令：面板=实况，不残留历史注入）；
	// 模型侧由 context 钩子滤空壳，不增加噪音。任务结束知会仍由
	// task-completion 通知承担。求值失败不阻塞。
	//
	// **求值点（2026-12-13 定稿：bash 任务与子代理行同频）**——哨兵 = 转录在册
	// 快照，任何求值点同一条规则：实况 == 在册 → 静默；否则落一条（非空 =
	// 快照，空集合 = 空壳）。
	// - 变化点主动（不唤醒）：bash 派发 / 转后台 / 结算；**子代理行落台账**
	//   （pf-subagents 经 RUNNING_TASKS_CHANGE_EVENT 戳一下——两扩展内存不共享，
	//   台账是唯一事实源，事件只触发重读）；
	// - 轮首 before_agent_start 兜底（没变化仍静默）；
	// - 开机 session_start 对账：哨兵从转录尾部播种——上个进程留下的非空快照
	//   一开机就在册，实况已空则立即发空壳撤下（存量会话自愈）。
	// 真机教训（2026-12-13，会话 01a26cb2）：子代理行此前只有轮首一个求值点，
	// 派发不推、结算不清——最后一个子代理结束后集合为空，轮首遇 null 直接
	// return，面板快照永久滞留。
	let onRecord: string | null = null; // 转录在册的最新快照；null = 无 / 空壳已清
	/** 实况求值 + 比对：与在册一致 → null（静默）；否则返回要落盘的正文
	 * （空集合 = ""）。不改在册值——落盘成功后由调用方 commit。 */
	const planRunningTasks = (ctx: ExtensionContext): string | null => {
		const content = evalRunningTasksMessage(
			runner.registry.running(),
			sessionFileOf(ctx),
			Date.now(),
		);
		if (content === onRecord) return null;
		return content ?? "";
	};
	const commitRunningTasks = (body: string): void => {
		onRecord = body || null;
	};
	/** 变化点主动注入（**不唤醒**：纯状态补充，写入转录等下一轮带走）。
	 *
	 * 2026-12-13 会话 01a26e78 真机实录：原来用 `deliverAs:"steer"`，而 pi 的
	 * steer 语义是「当前 assistant 轮的工具调用跑完后、下一次 LLM 调用前
	 * 投递」——模型刚把活丢到后台就被这条状态消息拽起来多跑一轮，可这一轮
	 * 没活可干，于是 `echo ok`/`echo .` 空转 10 次。ZCode 同类场景运行期
	 * 模型流零注入（只有回执 + 终态通知），同模型不空转。
	 *
	 * 不带 deliverAs 的语义（agent-session.js）：流式中 → `_pendingCustomMessages`
	 * 在 turn_end 落盘（不额外唤醒）；空闲时 → 立即 `_appendCustomMessage`。
	 * 两者都写进转录，下一次 prompt 自然带上——状态消息也从来没有「必须现在
	 * 就告诉模型」的时效性，它只是补充上下文。
	 * 唤醒是 task-completion 的职责（任务真结束了，那是有信息增益的事）。 */
	const pushRunningTasks = (ctx: ExtensionContext): void => {
		try {
			const body = planRunningTasks(ctx);
			if (body === null) return;
			pi.sendMessage({
				customType: RUNNING_TASKS_CUSTOM_TYPE,
				display: false,
				content: body,
			});
			commitRunningTasks(body);
		} catch {
			// fail-soft：注入失败不影响任务本体（在册未 commit，下次求值重发）
		}
	};
	// 子代理行变化点：pf-subagents 落行后戳一下 → 与 bash 任务同一条推送路径。
	// liveCtx 由 session_start 绑定；未绑定（本扩展的 session_start 还没跑）
	// 时不评——开机对账会兜住。总线按会话隔离；旧宿主没有总线则静默降级为
	// 仅轮首求值。
	let liveCtx: ExtensionContext | null = null;
	const bus = (pi as unknown as { events?: { on(channel: string, handler: () => void): unknown } }).events;
	bus?.on(RUNNING_TASKS_CHANGE_EVENT, () => {
		if (liveCtx) pushRunningTasks(liveCtx);
	});
	pi.on("before_agent_start", (_event, ctx) => {
		try {
			const body = planRunningTasks(ctx as ExtensionContext);
			if (body === null) return; // 无变化：静默（含开局即空）
			commitRunningTasks(body);
			// 空集合而在册有快照 → 空壳 = 兜底清除信号（变化点漏发时轮首撤下）
			return {
				message: {
					customType: RUNNING_TASKS_CUSTOM_TYPE,
					display: false,
					content: body,
				},
			};
		} catch {
			// fail-soft：求值失败本轮无消息，下轮重试
		}
	});

	// ---- 模型视角只留最新一份（keep-latest，plan_mode 同款）----
	// 变更驱动注入快照，但旧快照仍留在 transcript——不在 context 相滤除的话
	// 模型会看到多版运行中列表（历史垃圾）。本钩子只留最后一条
	// pf-running-tasks：上下文恒一条最新快照，与 plan_mode 的
	// pf-plan-context keep-latest 同一手法。
	pi.on("context", async (event) => {
		const msgs = event.messages as Array<{
			role?: string;
			customType?: string;
			content?: unknown;
		}>;
		// 空壳（content 为空）= 面板清除信号，不进模型上下文；余下仍只留
		// 最后一条非空快照（keep-latest）。
		const isEmptyBody = (m: { content?: unknown }): boolean => {
			const c = m.content;
			if (typeof c === "string") return c.length === 0;
			if (!Array.isArray(c)) return true;
			return !c.some(
				(b) => b && typeof b === "object" && typeof (b as { text?: unknown }).text === "string" && (b as { text: string }).text.length > 0,
			);
		};
		const isRunning = (m: { role?: string; customType?: string }): boolean =>
			m.role === "custom" && m.customType === RUNNING_TASKS_CUSTOM_TYPE;
		const keep = msgs.filter((m) => !(isRunning(m) && isEmptyBody(m)));
		let lastIdx = -1;
		for (let i = 0; i < keep.length; i++) {
			if (isRunning(keep[i])) lastIdx = i;
		}
		if (keep.length === msgs.length && lastIdx < 0) return undefined;
		return {
			messages: keep.filter((m, i) => !isRunning(m) || i === lastIdx),
		};
	});
	pi.on("session_start", async (_event, ctx) => {
		// 总线求值上下文先就位（下方有 await；pf-subagents 的 session_start
		// 可能先跑并戳一下）。
		liveCtx = ctx;
		// bash 接管（zcode auto_on_timeout 等价物）：与模型写法无关地释放 turn。
		// 注册只需一次；`PI_FLASH_BASH_BUDGET=0` 为紧急回落开关（不注册 = 内置行为）。
		if (!bashOverrideDone && process.env.PI_FLASH_BASH_BUDGET !== "0") {
			const sdk = await loadBashOverrideSdk();
			if (sdk) {
				try {
					registerBashOverride(pi as unknown as { registerTool: (d: Record<string, unknown>) => void }, {
						runner,
						sdk,
						budgetMs: budgetMsFromEnv(),
						sessionFileOf: (inner) => sessionFileOf(inner as ExtensionContext),
					});
					bashOverrideDone = true;
				} catch {
					// 注册失败不影响其余工具：内置 bash 继续用（只是没有转后台）
				}
			}
		}
		// 重放开账本（幂等）：进程重启后内存 registry 为空，历史终态从台账重建；
		// 上一轮遗留 running 保持原样，等 PF 探活判 lost（扩展没有可信的存活视图）。
		try {
			runner.ensureSession(sessionFileOf(ctx));
		} catch {
			// 台账不可写（只读盘/权限）：工具仍可用，只是没有历史与台账
		}
		notifyStarted = () => pushRunningTasks(ctx as ExtensionContext);
		notifyExtended = (snap) => {
			const idle = typeof ctx.isIdle === "function" ? ctx.isIdle() : true;
			const details = completionDetails(snap);
			// 不写 task-settled entry：任务还在跑，写进去会让面板提前切终态。
			// 硬顶（capMs）已随快照进面板/模型，够用。
			try {
				ctx.ui.notify(
					`后台任务已自动延时 ${clip(snap.description?.trim() ? snap.description : snap.taskId, TOAST_LABEL_CHARS)} · 预估 ${fmtDuration(snap.timeoutMs)}`,
					"info",
				);
			} catch {
				// toast 失败不影响 agent 通知
			}
			pi.sendMessage(
				{
					customType: TASK_EXTENDED_TYPE,
					content: extensionContent(snap, Date.now(), snap.outputPath ? readReceiptTail(snap.outputPath) : null),
					display: false,
					details,
				},
				// 延长通知是唤醒（与结算同款）：空闲 triggerTurn、流式 steer。
				// 与 pf-running-tasks 快照的差别就在「有没有可执行的下一步」。
				idle ? { triggerTurn: true } : { deliverAs: "steer" },
			);
			pushRunningTasks(ctx as ExtensionContext);
		};
		notifySettled = (snap) => {
			const idle = typeof ctx.isIdle === "function" ? ctx.isIdle() : true;
			const details = completionDetails(snap);
			// 三件套与 pf-subagents 同款：entry 让 PF 面板立即切终态（不唤醒
			// 模型）；toast 是人的通知（扩展消息通道）；sendMessage 只给
			// agent（display:false，PF transcript 三处过滤不渲染）。
			try {
				pi.appendEntry(TASK_SETTLED_ENTRY, details);
			} catch {
				// entry 只是加速面板；台账仍是事实源
			}
			try {
				ctx.ui.notify(completionToast(snap), notifyLevel(snap.status));
			} catch {
				// toast 失败不影响 agent 通知
			}
			pi.sendMessage(
				{
					customType: TASK_COMPLETION_TYPE,
					content: completionContent(snap, snap.outputPath ? readReceiptTail(snap.outputPath) : null),
					display: false,
					details,
				},
				idle ? { triggerTurn: true } : { deliverAs: "steer" },
			);
			// 结算后集合变化（N→M）：注入新快照；N→0 → 空壳清除信号（面板
			// 撤下旧快照，模型侧 context 钩子滤空壳）。
			pushRunningTasks(ctx);
		};
		// 开机对账：哨兵从转录尾部播种（上个进程留下的快照一开机就在册），
		// 再立即求值一次——实况已空而在册非空 → 发空壳撤下（存量会话自愈）。
		onRecord = null;
		try {
			onRecord = lastSnapshotInBranch(sessionBranchOf(ctx));
		} catch {
			// 读不到转录：按「无快照在册」起步
		}
		pushRunningTasks(ctx);
	});

	pi.on("session_shutdown", async (event) => {
		// 运行时即将拆除：总线求值上下文先撤——pf-subagents 关停结算会连戳
		// 几下，不该再往正在关闭的会话推快照（遗留快照由下次开机对账收口）。
		liveCtx = null;
		// 只有 quit 是「这个会话真的要结束了」；reload/new/resume/fork 之后 pi
		// 还活着，任务必须继续跑（后台可脱离 turn，不可脱离 session）。
		if (event.reason === "quit") {
			// 退出全杀不该再往正在关闭的会话发通知。
			notifySettled = null;
			runner.stopAll();
		}
	});
}
