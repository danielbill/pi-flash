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

import { TaskRunner, type StallNotice } from "./runner.ts";
import { isPosixShell, resolveShell } from "./shell.ts";
import { evaluateForegroundSleep, evaluateForegroundTimeout } from "./sleep-guard.ts";
import { buildToolDefs, fmtDuration } from "./tools.ts";
import type { TaskSnapshot } from "./types.ts";

const TASK_COMPLETION_TYPE = "task-completion";
const TASK_SETTLED_ENTRY = "task-settled";
const TASK_STALL_TYPE = "task-stall";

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
	const dur = snap.durationMs === undefined ? "" : ` · ${(snap.durationMs / 1000).toFixed(1)}s`;
	return `${title} ${snap.taskId}${dur}`;
}

function completionContent(snap: TaskSnapshot): string {
	const exit = snap.exitCode === undefined || snap.exitCode === null ? "" : ` exit=${snap.exitCode}`;
	const dur = snap.durationMs === undefined ? "" : ` ${(snap.durationMs / 1000).toFixed(1)}s`;
	const out = snap.outputPath ? `\nOutput: ${snap.outputPath}` : "";
	return `Background task ${snap.taskId} ${snap.status}${exit}${dur}.${out}\nRead the output file above for the tail; query_tasks for status.`;
}

/** stall toast（人的通知）：一分钟精度就够，别制造秒级紧迫感。 */
function stallToast(notice: StallNotice): string {
	const min = Math.max(1, Math.round(notice.stalledMs / 60_000));
	return `后台任务 ${min} 分钟无输出 · ${notice.taskId}`;
}

/** stall 正文（只给 agent）：6bxp/ctkv/1ut0 的共同终点——传达「informational」，
 *  堵死 echo 空转；0B 与非 0B 文案分流（块缓冲 vs 静默阶段）。 */
function stallContent(notice: StallNotice): string {
	const shape =
		notice.outputBytes === 0
			? "Zero bytes so far — block-buffered pipes (grep/tail/sort in the command) stay at 0B until exit, and silent compiling looks identical; this is informational, not proof of a hang."
			: "Output went quiet — it may still be a silent phase (compile/link) rather than a hang.";
	return [
		`Background task ${notice.taskId} has produced no new output for ${fmtDuration(notice.stalledMs)} (total elapsed ${fmtDuration(notice.elapsedMs)}, output ${notice.outputBytes}B).`,
		shape,
		"Do not echo-idle and do not start duplicate work: end your turn and keep waiting — the next stall notice or the completion notification will wake you. Optionally inspect once via query_tasks / read the output file, and stop_task only if it is proven stuck.",
	].join("\n");
}

function sessionFileOf(ctx: ExtensionContext): string | undefined {
	return (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
}

export default function pfTaskrunner(pi: ExtensionAPI): void {
	let notifySettled: ((snap: TaskSnapshot) => void) | null = null;
	let notifyStall: ((notice: StallNotice) => void) | null = null;
	// stall 窗口可用 env 覆盖（运维调参 / 测试注入小值；默认读 constants，勿在此散改）。
	const stallMsEnv = Number(process.env.PF_TASKRUNNER_STALL_MS);
	const stallBackoffEnv = Number(process.env.PF_TASKRUNNER_STALL_BACKOFF);
	const runner = new TaskRunner({
		onSettled: (snap) => notifySettled?.(snap),
		onStall: (notice) => notifyStall?.(notice),
		stallMs: Number.isFinite(stallMsEnv) && stallMsEnv > 0 ? stallMsEnv : undefined,
		stallBackoff: Number.isFinite(stallBackoffEnv) && stallBackoffEnv > 1 ? stallBackoffEnv : undefined,
	});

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
	// `stop_task` 同一份实现的方式（pi 在进入 agent 轮之前同步执行，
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

	// 095-1 §4.5：前台慢命令硬拦截，两道闸——①长 sleep（sleep-guard：「写出来的
	// 等」）②显式 timeout 超阈值（evaluateForegroundTimeout：「声明出来的慢」，
	// 如 `cargo test` 配 timeout:1200 同步干等）。pi 的 `bash` 同步阻塞，这里在
	// 工具真正执行前挡住最贵的错落点，并在报错里给正确写法（run_async）。
	// 四层里的第②③层；根治靠 095-0 Wake。
	//
	// sleep 闸放行条件照抄 zcode：非 Bash 方言（cmd/PowerShell，until 不可用）、
	// 阈值以下、首元素不是裸 `sleep N`；timeout 闸是纯数值判据，与方言无关。
	// 子代理与主会话同进程同扩展，天然一起拦。
	pi.on("tool_call", (event) => {
		if (event.toolName !== "bash") return;
		const input = event.input as { command?: unknown; timeout?: unknown } | undefined;
		const command = input?.command;
		if (typeof command !== "string") return;
		const sleepVerdict = evaluateForegroundSleep(command, {
			posixShell: isPosixShell(resolveShell()),
			// run_async 由本扩展自己注册（4.1），后台出口恒可用；
			// 留参数是为了将来执行端口受限时有地方落放行条件。
			backgroundAvailable: true,
		});
		if (sleepVerdict) return { block: true, reason: sleepVerdict.reason };
		const timeoutVerdict = evaluateForegroundTimeout(input?.timeout);
		if (timeoutVerdict) return { block: true, reason: timeoutVerdict.reason };
	});

	pi.on("session_start", async (_event, ctx) => {
		// 重放开账本（幂等）：进程重启后内存 registry 为空，历史终态从台账重建；
		// 上一轮遗留 running 保持原样，等 PF 探活判 lost（扩展没有可信的存活视图）。
		try {
			runner.ensureSession(sessionFileOf(ctx));
		} catch {
			// 台账不可写（只读盘/权限）：工具仍可用，只是没有历史与台账
		}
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
				ctx.ui.notify(completionToast(snap), "info");
			} catch {
				// toast 失败不影响 agent 通知
			}
			pi.sendMessage(
				{
					customType: TASK_COMPLETION_TYPE,
					content: completionContent(snap),
					display: false,
					details,
				},
				idle ? { triggerTurn: true } : { deliverAs: "steer" },
			);
		};
		// Stall 看门狗（6bxp/ctkv/1ut0 兜底信号）走同一套渠道：toast 给人、
		// custom message 只给 agent。不落 entry——PF 面板只认 task-settled，
		// stall 是运行中瞬时态，面板无需投影（台账 updated 行已是事实源）。
		notifyStall = (notice) => {
			const idle = typeof ctx.isIdle === "function" ? ctx.isIdle() : true;
			try {
				ctx.ui.notify(stallToast(notice), "info");
			} catch {
				// toast 失败不影响 agent 通知
			}
			pi.sendMessage(
				{
					customType: TASK_STALL_TYPE,
					content: stallContent(notice),
					display: false,
					details: { ...notice },
				},
				idle ? { triggerTurn: true } : { deliverAs: "steer" },
			);
		};
	});

	pi.on("session_shutdown", async (event) => {
		// 只有 quit 是「这个会话真的要结束了」；reload/new/resume/fork 之后 pi
		// 还活着，任务必须继续跑（后台可脱离 turn，不可脱离 session）。
		if (event.reason === "quit") {
			// 退出全杀不该再往正在关闭的会话发通知。
			notifySettled = null;
			notifyStall = null;
			runner.stopAll();
		}
	});
}
