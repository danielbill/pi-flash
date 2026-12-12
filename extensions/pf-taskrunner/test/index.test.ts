import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import pfTaskrunner, { taskrunnerDiagnostics } from "../src/index.ts";
import { resetShellCache } from "../src/shell.ts";
import type { TaskRunner } from "../src/runner.ts";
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
	/** 本实例的 TaskRunner：agent 侧已无启动后台任务的工具，测试走这条诊断缝 */
	runner: TaskRunner;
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
		runner: null as unknown as TaskRunner,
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
	assert.ok(taskrunnerDiagnostics.runner, "extension must publish its runner");
	fake.runner = taskrunnerDiagnostics.runner;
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

test("入口注册一件工具（执行交给 bash 接管）+ 两个会话钩子，没有 wait / 读输出工具", () => {
	const fake = mountFakePi();
	assert.deepEqual([...fake.tools.keys()], ["bash_bg_task"]);
	assert.ok(fake.runner, "扩展必须发布 runner（bash 接管走它；测试从这里起任务）");
	assert.ok(fake.hooks.has("session_start"));
	assert.ok(fake.hooks.has("session_shutdown"));
	assert.ok(fake.commands.has("pf-task-stop"), "行内停止钮依赖 /pf-task-stop 扩展命令");
	for (const name of fake.tools.keys()) assert.ok(!/wait/i.test(name), name);
	assert.match(fake.tools.get("bash_bg_task")?.description ?? "", /that bash moved to the background/);
});

test("tool_call 钩子：sleep 30 被 block，报错指向 bash until-loop", () => {
	const fake = mountFakePi();
	const hook = fake.hooks.get("tool_call");
	assert.ok(hook);
	const blocked = hook({ toolName: "bash", input: { command: "sleep 30" } }, ctxOf(process.cwd())) as {
		block?: boolean;
		reason?: string;
	};
	assert.equal(blocked.block, true);
	assert.match(blocked.reason ?? "", /Blocked: standalone sleep 30\./);
	assert.match(blocked.reason ?? "", /until-loop in bash/);

	// 阈值以下 / 非 bash 工具 / 非字符串输入：一律放行
	assert.equal(hook({ toolName: "bash", input: { command: "sleep 20" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "read", input: { command: "sleep 30" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "bash", input: {} }, ctxOf(process.cwd())), undefined);
});

test("tool_call 钩子：timeout:240 不再被拦（参数闸已删，改由 bash 接管转后台）", () => {
	// 2026-12-06 第三轮：参数级预算闸解决不了真机问题——模型第二次调用直接
	// 不写 timeout，闸一条都不触发，turn 照样阻塞（真机实景）。现由
	// bash-override 接管执行权：到 120s 真转后台，与模型怎么写无关。
	const fake = mountFakePi();
	const hook = fake.hooks.get("tool_call");
	assert.ok(hook);

	assert.equal(
		hook(
			{ toolName: "bash", input: { command: "python scripts/capture.py . test --out frames", timeout: 240 } },
			ctxOf(process.cwd()),
		),
		undefined,
	);
	assert.equal(hook({ toolName: "bash", input: { command: "cargo test", timeout: 120 } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "bash", input: { command: "cargo check" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "read", input: { command: "x", timeout: 240 } }, ctxOf(process.cwd())), undefined);
});

test("tool_call 钩子：裸 echo 在无等待语境不拦（正常输出/脚本片段）", () => {
	// 2026-12-06：空转闸是无界枚举的可绕词法闸，无 running 上下文就放行；
	// 2026-12-07 重设后这条语义保留（noop-wait.ts：无等待语境不记不打扰），
	// 真机场景原样钉住：wait-capture3 + timeout:15 放行，引导交给
	// before_agent_start 的 background_wait 节与 bash 接管 guideline。
	const fake = mountFakePi();
	const hook = fake.hooks.get("tool_call");
	assert.ok(hook);
	assert.equal(hook({ toolName: "bash", input: { command: "echo wait-capture3", timeout: 15 } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "bash", input: { command: "echo probe" } }, ctxOf(process.cwd())), undefined);
	assert.equal(hook({ toolName: "bash", input: { command: "echo x > f.txt" } }, ctxOf(process.cwd())), undefined);
});

test("tool_call 钩子：等待语境下空转刻度先教后拦（2026-12-07 真机回归）", async () => {
	// session 01a24f51 实录：转后台后 echo 刻度连发，连用户两次 steer 都压不住。
	// 现在机械化：第 1–2 次放行（注解在 bash-override 结果上），第 3 次拦。
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const hook = fake.hooks.get("tool_call");
		assert.ok(hook);
		const ctx = ctxOf(dir);
		const { taskId } = fake.runner.start({
			command: nodeDelayedEcho("slow", 30_000),
			cwd: dir,
			sessionFile: join(dir, "sess.jsonl"),
		});
		assert.equal(fake.runner.registry.runningCount(), 1, "等待语境就位");

		assert.equal(hook({ toolName: "bash", input: { command: "echo wait-for-tests" } }, ctx), undefined, "第 1 次放行");
		assert.equal(hook({ toolName: "bash", input: { command: "echo ." } }, ctx), undefined, "第 2 次放行");
		const blocked = hook({ toolName: "bash", input: { command: "echo ." } }, ctx) as { block: boolean; reason: string };
		assert.equal(blocked?.block, true, "第 3 次拦");
		assert.match(blocked.reason, /Blocked: `echo \.` is your 3rd consecutive no-op/);
		assert.match(blocked.reason, /echo wait-for-tests/, "拦文案点名历史刻度");

		// 真工作经过 → 连续性清零，下一次 echo 重新从第 1 次起算
		assert.equal(hook({ toolName: "bash", input: { command: "ls" } }, ctx), undefined);
		assert.equal(hook({ toolName: "bash", input: { command: "echo ." } }, ctx), undefined, "清零后重新教学");

		// 后台任务结算 → 全清；无等待语境后 echo 永远放行
		fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
		assert.equal(hook({ toolName: "bash", input: { command: "echo ." } }, ctx), undefined, "结算后刻度台账清零");
	} finally {
		cleanup();
	}
});

test("tool_call 钩子：主会话与子代理按会话文件隔离计数（v2）", async () => {
	// 2026-12-07 用户拍板：同进程内主会话与子代理各记各的账，互不合并互不清零。
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const hook = fake.hooks.get("tool_call");
		assert.ok(hook);
		const mkCtx = (name: string) =>
			({
				cwd: dir,
				sessionManager: { sessionFile: join(dir, name) },
				isIdle: () => true,
				ui: { notify: () => {} },
			}) as unknown as ExtensionContext;
		const ctxA = mkCtx("a.jsonl");
		const ctxB = mkCtx("b.jsonl");
		fake.runner.start({
			command: nodeDelayedEcho("slow", 30_000),
			cwd: dir,
			sessionFile: join(dir, "a.jsonl"),
		});
		const taskId = fake.runner.registry.running()[0]?.taskId;

		// A 连 tick 两次；B 的第一次 echo 仍是自己的第 1 次（不继承 A 的连击）
		assert.equal(hook({ toolName: "bash", input: { command: "echo x" } }, ctxA), undefined);
		assert.equal(hook({ toolName: "bash", input: { command: "echo x" } }, ctxA), undefined);
		assert.equal(hook({ toolName: "bash", input: { command: "echo y" } }, ctxB), undefined, "B 不继承 A 的计数");
		// A 第 3 次拦；B 第 2 次仍放行（各自的第 3 次各自拦）
		const blocked = hook({ toolName: "bash", input: { command: "echo x" } }, ctxA) as { block: boolean };
		assert.equal(blocked?.block, true, "A 自己的第 3 次拦");
		assert.equal(hook({ toolName: "bash", input: { command: "echo y" } }, ctxB), undefined, "B 独立走到自己的第 2 次");

		// 收尾：先停任务等结算，再 cleanup（否则台账落盘打 ENOENT uncaughtException）
		if (taskId) fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
	} finally {
		cleanup();
	}
});

test("bash 接管：预算内 echo 在等待语境下结果尾部追加 noop 教学注", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, false);
		// 内置 bash 层（exposeSessionEnvironment 默认开）要读会话环境；fake ctx 补齐
		(ctx.sessionManager as Record<string, unknown>).getSessionId = () => "test-session";
		(ctx.sessionManager as Record<string, unknown>).getSessionFile = () => join(dir, "sess.jsonl");
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const bashTool = fake.tools.get("bash");
		assert.ok(bashTool, "SDK 可解析时 bash 接管必须注册（同名义覆盖内置）");

		// 无等待语境：echo 正常执行，无注解
		const plain = (await bashTool.execute("t1", { command: "echo ." }, undefined, undefined, ctx)) as {
			content: Array<{ type: string; text: string }>;
		};
		assert.ok(!plain.content.some((c) => c.text.includes("no-op tick")), "无 running 不注");

		// 等待语境：tool_call 记刻度 → bash 结果尾部带教学注（真实输出仍在）
		const hook = fake.hooks.get("tool_call");
		assert.ok(hook);
		const { taskId } = fake.runner.start({
			command: nodeDelayedEcho("slow", 30_000),
			cwd: dir,
			sessionFile: join(dir, "sess.jsonl"),
		});
		assert.equal(hook({ toolName: "bash", input: { command: "echo ." } }, ctx), undefined);
		const annotated = (await bashTool.execute("t2", { command: "echo ." }, undefined, undefined, ctx)) as {
			content: Array<{ type: string; text: string }>;
		};
		const lastText = annotated.content[annotated.content.length - 1]?.text ?? "";
		assert.match(lastText, /\./, "echo 真实输出保留");
		assert.match(lastText, /no-op tick 1/, "注解点名刻度次数");
		assert.match(lastText, /END YOUR TURN/);

		fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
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

// 【实验 2026-12-11】测试体内用 list 查证台账，随 list 注销暂 skip（回退时去掉 skip 即可）
test("session_start 打开台账；shutdown(quit) 全杀并落 settled", { skip: "实验：list action 暂时注销（见 tools.ts【实验 2026-12-11】）" }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const { taskId } = fake.runner.start({ command: nodeDelayedEcho("slow", 30_000), cwd: dir, sessionFile: join(dir, "sess.jsonl") });

		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);

		const query = (await fake.tools.get("bash_bg_task")?.execute("q", { action: "list" }, undefined, undefined, ctx)) as {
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
		const { taskId } = fake.runner.start({ command: nodeEcho("done"), cwd: dir, sessionFile: join(dir, "sess.jsonl") });

		// 派发点注入快照（0→1 变化点，steer——095-2 决策 #16 定稿）：
		await waitFor(() => fake.messages.length >= 1);
		assert.equal(fake.messages[0].message.customType, "pf-running-tasks");
		assert.equal(fake.messages[0].message.display, false);
		assert.match(String(fake.messages[0].message.content), new RegExp(taskId));
		assert.deepEqual(fake.messages[0].options, { deliverAs: "steer" });

		// 结算：completion（triggerTurn）；随后 N→0 发空壳清除信号（实况
		// 口径：content="" 的 pf-running-tasks，面板收到即撤下旧快照；
		// 模型侧由 context 钩子滤空壳）
		await waitFor(() => fake.messages.length === 3);
		const sent = fake.messages[1];
		assert.equal(sent.message.customType, "task-completion");
		assert.equal(sent.message.display, false);
		assert.match(String(sent.message.content), new RegExp(taskId));
		assert.equal((sent.message.details as { taskId: string }).taskId, taskId);
		assert.deepEqual(sent.options, { triggerTurn: true });
		const hollow = fake.messages[2];
		assert.equal(hollow.message.customType, "pf-running-tasks", "结算后发空壳清除信号");
		assert.equal(String(hollow.message.content), "");
		assert.deepEqual(hollow.options, { deliverAs: "steer" });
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
		// 带 description：toast 用 description，不出现 taskId
		fake.runner.start({ command: nodeEcho("done"), description: "回归测试任务", cwd: dir, sessionFile: join(dir, "sess.jsonl") });
		await waitFor(() => fake.notices.length === 1);
		const toast = fake.notices[0] ?? "";
		assert.match(toast, /后台任务完成/);
		assert.match(toast, /回归测试任务/);
		assert.doesNotMatch(toast, /task_/);
		// 完成任务 = info 级别（PF 青色成功框）
		assert.equal(fake.noticeLevels[0], "info");

		// 失败任务：title 带停因 + error 级别（PF 红色 danger 框——2026-12 用户报：
		// 失败也弹成功框）
		fake.runner.start({ command: nodeFail("boom"), description: "失败回归任务", cwd: dir, sessionFile: join(dir, "sess.jsonl") });
		await waitFor(() => fake.notices.length === 2);
		const failedToast = fake.notices[1] ?? "";
		assert.match(failedToast, /后台任务结束（failed）/);
		assert.match(failedToast, /失败回归任务/);
		assert.equal(fake.noticeLevels[1], "error");

		// 不带 description：退回 taskId（向后兼容）
		fake.runner.start({ command: nodeEcho("done"), cwd: dir, sessionFile: join(dir, "sess.jsonl") });
		await waitFor(() => fake.notices.length === 3);
		assert.match(fake.notices[2] ?? "", /task-[0-9a-z]{6}-[0-9]{12}/);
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
		fake.runner.start({ command: nodeEcho("done"), cwd: dir, sessionFile: join(dir, "sess.jsonl") });

		await waitFor(() => fake.messages.length === 1);
		assert.deepEqual(fake.messages[0].options, { deliverAs: "steer" });
	} finally {
		cleanup();
	}
});

test("shutdown(reload) 不杀任务：后台可脱离 turn，不可脱离 session", { skip: "实验：list action 暂时注销（见 tools.ts【实验 2026-12-11】）" }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const { taskId } = fake.runner.start({ command: nodeDelayedEcho("slow", 30_000), cwd: dir, sessionFile: join(dir, "sess.jsonl") });

		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "reload" }, ctx);
		const query = (await fake.tools.get("bash_bg_task")?.execute("q", { action: "list", status: "running" }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		assert.match(query.content.map((c) => c.text).join("\n"), new RegExp(taskId));

		// 收尾（避免 30s 子进程留到测试结束后）
		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);
	} finally {
		cleanup();
	}
});

// 【实验 2026-12-11】list 注销，两条 list 测试暂 skip（回退时去掉 skip 即可）
test("重启后台账重放：历史任务可查询（命令来自 started 行）", { skip: "实验：list action 暂时注销（见 tools.ts【实验 2026-12-11】）" }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const first = mountFakePi();
		const ctx = ctxOf(dir);
		await first.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const { taskId } = first.runner.start({ command: nodeEcho("hist"), description: "历史", cwd: dir, sessionFile: join(dir, "sess.jsonl") });
		// 等结算行落盘（退出事件异步；轮询台账而不是猜时长）
		const ledger = join(dir, "sess.tasks.jsonl");
		await waitFor(() => readFileSync(ledger, "utf8").includes('"settled"'), 10_000);

		const second = mountFakePi();
		await second.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const query = (await second.tools.get("bash_bg_task")?.execute("q", { action: "list" }, undefined, undefined, ctx)) as {
			content: Array<{ text: string }>;
		};
		const text = query.content.map((c) => c.text).join("\n");
		assert.match(text, new RegExp(taskId));
		assert.match(text, /"历史"/);
	} finally {
		cleanup();
	}
});

test("bash_bg_task list：running_only=1 只回 running；默认上限 20 行（最近优先）", { skip: "实验：list action 暂时注销（见 tools.ts【实验 2026-12-11】）" }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);

		// 1 个活任务 + 21 个秒退任务：默认查询应只回最近 20 行，running_only 只回活的那条
		const { taskId: runningId } = fake.runner.start({ command: nodeDelayedEcho("slow", 30_000), cwd: dir, sessionFile: join(dir, "sess.jsonl") });

		const quickIds: string[] = [];
		for (let i = 0; i < 21; i++) {
			quickIds.push(fake.runner.start({ command: nodeEcho(`q${i}`), cwd: dir, sessionFile: join(dir, "sess.jsonl") }).taskId);
		}
		// 等 21 个秒退任务全部结算（轮询台账 settled 行数，不猜时长）
		const ledger = join(dir, "sess.tasks.jsonl");
		await waitFor(() => (readFileSync(ledger, "utf8").match(/"settled"/g) ?? []).length >= 21, 15_000);

		const all = (await fake.tools.get("bash_bg_task")?.execute("q", { action: "list" }, undefined, undefined, ctx)) as {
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

		const runningOnly = (await fake.tools.get("bash_bg_task")?.execute("q", { action: "list", running_only: 1 }, undefined, undefined, ctx)) as {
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
