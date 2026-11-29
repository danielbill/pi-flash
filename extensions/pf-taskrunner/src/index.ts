/**
 * pf-taskrunner — extension entry（095-1 T1：骨架）。
 *
 * 只有接线：注册四件工具 + 两个会话钩子。业务在 runner/registry/ledger/bash。
 *
 * 三条边界，改代码前先读：
 * 1. **扩展不发注入**：结算只写台账 + claim，不 sendMessage/triggerTurn（完成
 *    唤醒唯一通路是 095-0 Wake，见 095-1 §3）。
 * 2. **不碰 transcript**：任务事件只进 tasks.jsonl，绝不写会话 JSONL（044-0 的
 *    卡顿前车之鉴）。
 * 3. **正常退出全杀、崩溃不假装收尾**：pi 被 SIGKILL 时本钩子不会跑，孤儿由
 *    PF 侧 pid 探活裁决（095-1 §6/§7）。
 */

import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

import { TaskRunner } from "./runner.ts";
import { isPosixShell, resolveShell } from "./shell.ts";
import { evaluateForegroundSleep } from "./sleep-guard.ts";
import { buildToolDefs } from "./tools.ts";

function sessionFileOf(ctx: ExtensionContext): string | undefined {
	return (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
}

export default function pfTaskrunner(pi: ExtensionAPI): void {
	const runner = new TaskRunner();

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

	// 095-1 §4.5：前台长 sleep 硬拦截。pi 的 `bash` 同步阻塞，「等状态」只能写
	// sleep 轮询；这里在工具真正执行前挡住最贵的错落点，并在报错里给正确写法
	// （run_async + until 循环）。四层里的第②③层；根治靠 095-0 Wake。
	//
	// 放行条件照抄 zcode：非 Bash 方言（cmd/PowerShell，until 不可用）、
	// 阈值以下、首元素不是裸 `sleep N`。子代理与主会话同进程同扩展，天然一起拦。
	pi.on("tool_call", (event) => {
		if (event.toolName !== "bash") return;
		const input = event.input as { command?: unknown } | undefined;
		const command = input?.command;
		if (typeof command !== "string") return;
		const verdict = evaluateForegroundSleep(command, {
			posixShell: isPosixShell(resolveShell()),
			// run_async 由本扩展自己注册（4.1），后台出口恒可用；
			// 留参数是为了将来执行端口受限时有地方落放行条件。
			backgroundAvailable: true,
		});
		if (!verdict) return;
		return { block: true, reason: verdict.reason };
	});

	pi.on("session_start", async (_event, ctx) => {		// 重放开账本（幂等）：进程重启后内存 registry 为空，历史终态从台账重建；
		// 上一轮遗留 running 保持原样，等 PF 探活判 lost（扩展没有可信的存活视图）。
		try {
			runner.ensureSession(sessionFileOf(ctx));
		} catch {
			// 台账不可写（只读盘/权限）：工具仍可用，只是没有历史与台账
		}
	});

	pi.on("session_shutdown", async (event) => {
		// 只有 quit 是「这个会话真的要结束了」；reload/new/resume/fork 之后 pi
		// 还活着，任务必须继续跑（后台可脱离 turn，不可脱离 session）。
		if (event.reason === "quit") {
			runner.stopAll();
		}
	});
}
