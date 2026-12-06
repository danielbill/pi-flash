import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import pfTaskrunner from "../src/index.ts";
import { resetShellCache } from "../src/shell.ts";
import type { ExtensionContext } from "@earendil-works/pi-coding-agent";
import { makeTmpDir, nodeDelayedEcho, nodeEcho, nodeFail, waitFor } from "./helpers.ts";

interface FakePi {
	tools: Map<string, { name: string; description: string; execute: (...args: unknown[]) => Promise<unknown> }>;
	hooks: Map<string, (...args: unknown[]) => unknown>;
	messages: Array<{ message: Record<string, unknown>; options?: Record<string, unknown> }>;
	entries: Array<{ type: string; data: unknown }>;
	notices: string[];
	noticeLevels: string[];
	commands: Map<string, { description: string }>;
}

function mountFakePi(): FakePi {
	const fake: FakePi = {
		tools: new Map(),
		hooks: new Map(),
		messages: [],
		entries: [],
		notices: [],
		noticeLevels: [],
		commands: new Map(),
	};
	const pi = {
		registerTool: (def: never) => {
			const d = def as { name: string; description: string; execute: (...args: unknown[]) => Promise<unknown> };
			fake.tools.set(d.name, d);
		},
		on: (event: string, handler: (...args: unknown[]) => unknown) => {
			fake.hooks.set(event, handler);
		},
		sendMessage: (message: Record<string, unknown>, options?: Record<string, unknown>) => {
			fake.messages.push({ message, options });
		},
		appendEntry: (type: string, data: unknown) => {
			fake.entries.push({ type, data });
		},
		registerCommand: (name: string, def: { description: string }) => {
			fake.commands.set(name, def);
		},
	};
	pfTaskrunner(pi as never);
	return fake;
}

function ctxOf(dir: string, idle = true, fake?: FakePi): ExtensionContext {
	return {
		cwd: dir,
		sessionManager: { sessionFile: join(dir, "sess.jsonl") },
		isIdle: () => idle,
		ui: {
			notify: (message: string, level?: string) => {
				fake?.notices.push(message);
				fake?.noticeLevels.push(level ?? "info");
			},
		},
	} as unknown as ExtensionContext;
}

test("入口注册三件工具 + 两个会话钩子，没有 wait / 读输出工具", () => {
	const fake = mountFakePi();
	assert.deepEqual([...fake.tools.keys()].sort(), ["query_tasks", "run_async", "stop_task"]);
	assert.ok(fake.hooks.has("session_start"));
	assert.ok(fake.hooks.has("session_shutdown"));
	assert.ok(fake.commands.has("pf-task-stop"), "行内停止钮依赖 /pf-task-stop 扩展命令");
	for (const name of fake.tools.keys()) assert.ok(!/wait/i.test(name), name);
	assert.match(fake.tools.get("run_async")?.description ?? "", /You are notified when the task exits/);
});

test("tool_call 钩子：sleep 30 被 block，报错指向 run_async", () => {
	const fake = mountFakePi();
	const hook = fake.hooks.get("tool_call");
	assert.ok(hook);
	const blocked = hook({ toolName: "bash", input: { command: "sleep 30" } }, ctxOf(process.cwd())) as {
		block?: boolean;
		reason?: string;
	};
	assert.equal(blocked.block, true);
	assert.match(blocked.reason ?? "", /Blocked: standalone sleep 30\./);
	assert.match(blocked.reason ?? "", /call run_async/);

	// 阈值以下 / 非 bash 工具 / 非字符串输入：一律放行
	assert.equal(hook({ toolName: "bash", input: { command: "sleep 20" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "read", input: { command: "sleep 30" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "bash", input: {} }, ctxOf(process.cwd())), undefined);
});

test("tool_call 钩子：显式 timeout 不再前置拦截（2026-12-06 复盘删闸，zcode 从不拦 timeout）", () => {
	const fake = mountFakePi();
	const hook = fake.hooks.get("tool_call");
	assert.ok(hook);
	// zcode 只做 min(输入||120s, 600s) 钳制且超时转后台，从不拒绝 timeout：
	// `cargo test` 配 timeout:120 是默认预算内的正当用法，不得误伤。
	assert.equal(
		hook({ toolName: "bash", input: { command: "cargo test -p app", timeout: 1200 } }, ctxOf(process.cwd())),
		undefined,
	);
	assert.equal(hook({ toolName: "bash", input: { command: "cargo check" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "bash", input: { command: "ls", timeout: 25 } }, ctxOf(process.cwd())), undefined);
	// 非字符串 command（参数残缺）直接放行，交 pi 原生校验
	assert.equal(hook({ toolName: "bash", input: { timeout: 1200 } }, ctxOf(process.cwd())), undefined);
});

test("tool_call 钩子：等待语境里的裸 echo 被 block（echo 毛病），无语境放行", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const hook = fake.hooks.get("tool_call");
		assert.ok(hook);

		// 无 running、无 timeout：放行（测工具的裸 echo 不误伤）
		assert.equal(hook({ toolName: "bash", input: { command: "echo probe" } }, ctx), undefined);

		// 2026-12-06 复盘：显式 timeout 不再前置拦截（timeout 是击杀上限，
		// `cargo test` 配 timeout:120 是 zcode 默认预算内的正当用法）；
		// 只有「裸 echo + timeout」这种把 timeout 当等待时长的组合才被空转闸拦。
		assert.equal(hook({ toolName: "bash", input: { command: "cargo test", timeout: 120 } }, ctx), undefined);
		assert.equal(hook({ toolName: "bash", input: { command: "npm run build", timeout: 600 } }, ctx), undefined);

		// 派发一个真任务，制造 running 等待语境
		const run = fake.tools.get("run_async");
		assert.ok(run);
		await run.execute("c", { command: nodeDelayedEcho("slow", 30_000) }, undefined, undefined, ctx);

		// 真机原样：echo + timeout:15 空转等通知 → 拦，报错点名结束回合
		const blocked = hook(
			{ toolName: "bash", input: { command: "echo wait-capture3", timeout: 15 } },
			ctx,
		) as { block?: boolean; reason?: string };
		assert.equal(blocked.block, true);
		assert.match(blocked.reason ?? "", /bare echo with timeout 15s/);
		assert.match(blocked.reason ?? "", /end your turn/);

		// 无重定向的真实写入不拦；非 bash 工具不拦
		assert.equal(hook({ toolName: "bash", input: { command: "echo x > f.txt" } }, ctx), undefined);
		assert.equal(hook({ toolName: "read", input: { command: "echo x" } }, ctx), undefined);

		// 收尾（避免 30s 子进程留到测试结束后）
		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);
	} finally {
		cleanup();
	}
});

test("tool_call 钩子：cmd 方言放行（until 不可用）", () => {
	const prev = process.env.PF_TASKRUNNER_SHELL;
	process.env.PF_TASKRUNNER_SHELL = "C:\\Windows\\System32\\cmd.exe";
	resetShellCache();
	try {
		const fake = mountFakePi();
		const hook = fake.hooks.get("tool_call");
		assert.ok(hook);
		assert.equal(
			hook({ toolName: "bash", input: { command: "sleep 300" } }, ctxOf(process.cwd())),
			undefined,
		);
	} finally {
		if (prev === undefined) delete process.env.PF_TASKRUNNER_SHELL;
		else process.env.PF_TASKRUNNER_SHELL = prev;
		resetShellCache();
	}
});

test("session_start 打开台账；shutdown(quit) 全杀并落 settled", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = fake.tools.get("run_async");
		assert.ok(run);
		const result = (await run.execute("call", { command: nodeDelayedEcho("slow", 30_000) }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const taskId = /Started (task_\S+)/.exec(result.content[0]?.text ?? "")?.[1];
		assert.ok(taskId, result.content[0]?.text);

		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);

		const query = (await fake.tools.get("query_tasks")?.execute("q", {}, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		assert.match(query.content.map((c) => c.text).join("\n"), new RegExp(`${taskId}\\s+stopped`));
	} finally {
		cleanup();
	}
});

test("结算发 task-completion custom message：display:false、appendEntry + toast、空闲 triggerTurn", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = fake.tools.get("run_async");
		assert.ok(run);
		const result = (await run.execute("call", { command: nodeEcho("done") }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const taskId = /Started (task_\S+)/.exec(result.content[0]?.text ?? "")?.[1];
		assert.ok(taskId);

		await waitFor(() => fake.messages.length === 1);
		const sent = fake.messages[0];
		assert.equal(sent.message.customType, "task-completion");
		assert.equal(sent.message.display, false);
		assert.match(String(sent.message.content), new RegExp(taskId));
		assert.equal((sent.message.details as { taskId: string }).taskId, taskId);
		assert.deepEqual(sent.options, { triggerTurn: true });
		assert.equal(fake.entries[0]?.type, "task-settled");
		assert.equal((fake.entries[0]?.data as { taskId: string }).taskId, taskId);
		assert.equal(fake.notices.length, 1);
		assert.match(fake.notices[0] ?? "", new RegExp(taskId));
	} finally {
		cleanup();
	}
});

test("toast 主标签 = description（任务列表同款），级别跟终态走：完成 info / 失败 error", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = fake.tools.get("run_async");
		assert.ok(run);
		// 带 description：toast 用 description，不出现 taskId
		await run.execute(
			"call",
			{ command: nodeEcho("done"), description: "回归测试任务" },
			undefined,
			undefined,
			ctx,
		);
		await waitFor(() => fake.notices.length === 1);
		const toast = fake.notices[0] ?? "";
		assert.match(toast, /后台任务完成/);
		assert.match(toast, /回归测试任务/);
		assert.doesNotMatch(toast, /task_/);
		// 完成任务 = info 级别（PF 青色成功框）
		assert.equal(fake.noticeLevels[0], "info");

		// 失败任务：title 带停因 + error 级别（PF 红色 danger 框——2026-12 用户报：
		// 失败也弹成功框）
		await run.execute(
			"call",
			{ command: nodeFail("boom"), description: "失败回归任务" },
			undefined,
			undefined,
			ctx,
		);
		await waitFor(() => fake.notices.length === 2);
		const failedToast = fake.notices[1] ?? "";
		assert.match(failedToast, /后台任务结束（failed）/);
		assert.match(failedToast, /失败回归任务/);
		assert.equal(fake.noticeLevels[1], "error");

		// 不带 description：退回 taskId（向后兼容）
		await run.execute("call", { command: nodeEcho("done") }, undefined, undefined, ctx);
		await waitFor(() => fake.notices.length === 3);
		assert.match(fake.notices[2] ?? "", /task_[0-9a-f-]{8,}/);
	} finally {
		cleanup();
	}
});

test("流式中结算走 steer，不抢当前轮", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, false, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = fake.tools.get("run_async");
		assert.ok(run);
		await run.execute("call", { command: nodeEcho("done") }, undefined, undefined, ctx);

		await waitFor(() => fake.messages.length === 1);
		assert.deepEqual(fake.messages[0].options, { deliverAs: "steer" });
	} finally {
		cleanup();
	}
});

test("shutdown(reload) 不杀任务：后台可脱离 turn，不可脱离 session", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = fake.tools.get("run_async");
		assert.ok(run);
		const result = (await run.execute("call", { command: nodeDelayedEcho("slow", 30_000) }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const taskId = /Started (task_\S+)/.exec(result.content[0]?.text ?? "")?.[1];
		assert.ok(taskId);

		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "reload" }, ctx);
		const query = (await fake.tools.get("query_tasks")?.execute("q", { status: "running" }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		assert.match(query.content.map((c) => c.text).join("\n"), new RegExp(taskId));

		// 收尾（避免 30s 子进程留到测试结束后）
		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);
	} finally {
		cleanup();
	}
});

test("重启后台账重放：历史任务可查询（命令来自 started 行）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const first = mountFakePi();
		const ctx = ctxOf(dir);
		await first.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = first.tools.get("run_async");
		assert.ok(run);
		const res = (await run.execute("c", { command: nodeEcho("hist"), description: "历史" }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const taskId = /Started (task_\S+)/.exec(res.content[0]?.text ?? "")?.[1];
		assert.ok(taskId);
		// 等结算行落盘（退出事件异步；轮询台账而不是猜时长）
		const ledger = join(dir, "sess.tasks.jsonl");
		await waitFor(() => readFileSync(ledger, "utf8").includes('"settled"'), 10_000);

		const second = mountFakePi();
		await second.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const query = (await second.tools.get("query_tasks")?.execute("q", {}, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const text = query.content.map((c) => c.text).join("\n");
		assert.match(text, new RegExp(taskId));
		assert.match(text, /"历史"/);
	} finally {
		cleanup();
	}
});

test("query_tasks：running_only=1 只回 running；默认上限 20 行（最近优先）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const run = fake.tools.get("run_async");
		assert.ok(run);

		// 1 个活任务 + 21 个秒退任务：默认查询应只回最近 20 行，running_only 只回活的那条
		const slow = (await run.execute("c", { command: nodeDelayedEcho("slow", 30_000) }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const runningId = /Started (task_\S+)/.exec(slow.content[0]?.text ?? "")?.[1];
		assert.ok(runningId);

		const quickIds: string[] = [];
		for (let i = 0; i < 21; i++) {
			const res = (await run.execute("c", { command: nodeEcho(`q${i}`) }, undefined, undefined, ctx)) as {
				content: Array<{ text: string }>;
			};
			quickIds.push(/Started (task_\S+)/.exec(res.content[0]?.text ?? "")?.[1] ?? "");
		}
		// 等 21 个秒退任务全部结算（轮询台账 settled 行数，不猜时长）
		const ledger = join(dir, "sess.tasks.jsonl");
		await waitFor(() => (readFileSync(ledger, "utf8").match(/"settled"/g) ?? []).length >= 21, 15_000);

		const all = (await fake.tools.get("query_tasks")?.execute("q", {}, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		// 首行反轮询提醒 + 1 行表头 + 最多 20 行任务
		assert.equal(all.content.length, 22);
		assert.match(all.content[0]?.text ?? "", /Do not poll with this tool/);
		assert.match(all.content[1]?.text ?? "", /1 running \/ 21 finished/);
		// 最近优先：最早的 q0 被截掉，最新的 q20 在
		const allText = all.content.map((c) => c.text).join("\n");
		assert.doesNotMatch(allText, new RegExp(quickIds[0]));
		assert.match(allText, new RegExp(quickIds[20]));

		const runningOnly = (await fake.tools.get("query_tasks")?.execute("q", { running_only: 1 }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		assert.equal(runningOnly.content.length, 3); // 反轮询提醒 + 表头 + 唯一的 running 行
		const roText = runningOnly.content.map((c) => c.text).join("\n");
		assert.match(roText, new RegExp(`${runningId}\\s+running`));
		assert.match(roText, /1 running \/ 21 finished/);

		// 收尾（避免 30s 子进程留到测试结束后）
		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);
	} finally {
		cleanup();
	}
});
