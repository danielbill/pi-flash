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

import { DEFAULT_TIMEOUT_MS } from "./constants.ts";
import { TaskRunner } from "./runner.ts";
import { isPosixShell, resolveShell } from "./shell.ts";
import { evaluateForegroundSleep, evaluateForegroundTimeout, evaluateNoopWait } from "./sleep-guard.ts";
import { buildToolDefs } from "./tools.ts";
import type { TaskSnapshot, TaskStatus } from "./types.ts";
import { attachWaitProtocol } from "./wait-protocol.ts";

const TASK_COMPLETION_TYPE = "task-completion";
const TASK_SETTLED_ENTRY = "task-settled";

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

function completionContent(snap: TaskSnapshot): string {
	const exit = snap.exitCode === undefined || snap.exitCode === null ? "" : ` exit=${snap.exitCode}`;
	const dur = snap.durationMs === undefined ? "" : ` ${(snap.durationMs / 1000).toFixed(1)}s`;
	const out = snap.outputPath ? `\nOutput: ${snap.outputPath}` : "";
	return `Background task ${snap.taskId} ${snap.status}${exit}${dur}.${out}\nRead the output file above for the tail; query_tasks for status.`;
}

function sessionFileOf(ctx: ExtensionContext): string | undefined {
	return (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
}

export default function pfTaskrunner(pi: ExtensionAPI): void {
	let notifySettled: ((snap: TaskSnapshot) => void) | null = null;
	const runner = new TaskRunner({ onSettled: (snap) => notifySettled?.(snap), defaultTimeoutMs: DEFAULT_TIMEOUT_MS });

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

	// 095-1 §4.5 第四层（引导）：等待协议全局节——before_agent_start 向
	// sections 注入 background_wait（结束回合=挂起等闹钟/timeout 是击杀上限/
	// 无操作原语等不到东西），从第 1 个 turn 就对齐 zcode 的「等待所有权」
	// 提示词位；sections 自带 diffing，幂等零成本。三道闸拦已发生的伪等待，
	// 这节把动机先消掉。
	attachWaitProtocol(pi);

	// 095-1 §4.5：前台慢命令硬拦截，三道闸——①长 sleep（sleep-guard：「写出来的
	// 等」）②显式 timeout 超阈值（evaluateForegroundTimeout：「声明出来的慢」，
	// 如 `cargo test` 配 timeout:1200 同步干等）③空转（evaluateNoopWait：「行为
	// 级伪装」，真机 echo 毛病：run_async 派发后 `bash echo wait-captureN` +
	// timeout:15 空转循环等通知——前两道词法闸教模型退守边界后的第四变异）。
	// pi 的 `bash` 同步阻塞，这里在工具真正执行前挡住最贵的错落点，并在报错
	// 里给正确写法（结束回合等唤醒）。四层里的第②③层；根治靠 095-0 Wake。
	//
	// sleep 闸放行条件照抄 zcode：非 Bash 方言（cmd/PowerShell，until 不可用）、
	// 阈值以下、首元素不是裸 `sleep N`；timeout 闸是纯数值判据，与方言无关；
	// 空转闸零误伤优先：无等待语境（无 running 任务且无 timeout）的裸 echo
	// 放行，重定向/管道/命令替换等有真实副作用的放行。
	// 子代理与主会话同进程同扩展，天然一起拦。
	pi.on("tool_call", (event) => {
		if (event.toolName !== "bash") return;
		const input = event.input as { command?: unknown; timeout?: unknown } | undefined;
		const command = input?.command;
		if (typeof command !== "string") return;
		const posix = isPosixShell(resolveShell());
		const sleepVerdict = evaluateForegroundSleep(command, {
			posixShell: posix,
			// run_async 由本扩展自己注册（4.1），后台出口恒可用；
			// 留参数是为了将来执行端口受限时有地方落放行条件。
			backgroundAvailable: true,
		});
		if (sleepVerdict) return { block: true, reason: sleepVerdict.reason };
		const timeoutVerdict = evaluateForegroundTimeout(input?.timeout);
		if (timeoutVerdict) return { block: true, reason: timeoutVerdict.reason };
		const noopVerdict = evaluateNoopWait(command, input?.timeout, {
			posixShell: posix,
			hasRunningTask: runner.query({ status: "running" }).length > 0,
		});
		if (noopVerdict) return { block: true, reason: noopVerdict.reason };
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
				ctx.ui.notify(completionToast(snap), notifyLevel(snap.status));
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
	});

	pi.on("session_shutdown", async (event) => {
		// 只有 quit 是「这个会话真的要结束了」；reload/new/resume/fork 之后 pi
		// 还活着，任务必须继续跑（后台可脱离 turn，不可脱离 session）。
		if (event.reason === "quit") {
			// 退出全杀不该再往正在关闭的会话发通知。
			notifySettled = null;
			runner.stopAll();
		}
	});
}
