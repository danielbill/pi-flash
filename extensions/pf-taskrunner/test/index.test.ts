import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import pfTaskrunner, { taskrunnerDiagnostics } from "../src/index.ts";
import { attachFinishingWork, FINISHING_WORK_SECTION_KEY } from "../src/finishing-work.ts";
import { TaskLedger } from "../src/ledger.ts";
import { ledgerPathForSession } from "../src/paths.ts";
import { resetShellCache } from "../src/shell.ts";
import {
	RUNNING_TASKS_CHANGE_EVENT,
	RUNNING_TASKS_CUSTOM_TYPE,
} from "../src/running-section.ts";
import { SubagentLedger } from "../../pf-subagents/src/ledger.ts";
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
	/** 扩展总线替身（pi.events）：频道 → 订阅者 */
	bus: Map<string, Array<(data: unknown) => void>>;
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
		bus: new Map(),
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
		events: {
			on: (channel: string, handler: (data: unknown) => void) => {
				const list = fake.bus.get(channel) ?? [];
				list.push(handler);
				fake.bus.set(channel, list);
				return () => {};
			},
			emit: () => {},
		},
	};
	pfTaskrunner(pi as never);
	assert.ok(taskrunnerDiagnostics.runner, "extension must publish its runner");
	fake.runner = taskrunnerDiagnostics.runner;
	return fake;
}

/**
 * pf-subagents 的真台账适配器（落行 + onChange），onChange 接到替身总线上
 * ——与 pf-subagents index.ts 的接线同一条路径，只是 bus 换成替身。两端用
 * 同一个常量与同一张台账文件对拍：子代理行起止 → pf-taskrunner 推快照。
 */
function subagentWriter(fake: FakePi, sessionFile: string): SubagentLedger {
	const ledger = new SubagentLedger({
		onChange: (change) => {
			for (const poke of fake.bus.get(RUNNING_TASKS_CHANGE_EVENT) ?? []) poke(change);
		},
	});
	ledger.ensureSession(sessionFile);
	return ledger;
}

const runningBodies = (fake: FakePi): string[] =>
	fake.messages
		.filter((m) => m.message.customType === RUNNING_TASKS_CUSTOM_TYPE)
		.map((m) => String(m.message.content));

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

test("入口注册一件工具（执行交给 bash 接管）+ 会话钩子 + 系统提示节，没有 wait / 读输出工具", () => {
	const fake = mountFakePi();
	assert.deepEqual([...fake.tools.keys()], ["bash_bg_task"]);
	assert.ok(fake.runner, "扩展必须发布 runner（bash 接管走它；测试从这里起任务）");
	assert.ok(fake.hooks.has("session_start"));
	assert.ok(fake.hooks.has("session_shutdown"));
	assert.ok(fake.hooks.has("before_agent_start"), "系统提示节经 before_agent_start 注入");
	assert.ok(fake.commands.has("pf-task-stop"), "行内停止钮依赖 /pf-task-stop 扩展命令");
	for (const name of fake.tools.keys()) assert.ok(!/wait/i.test(name), name);
	assert.match(fake.tools.get("bash_bg_task")?.description ?? "", /that bash moved to the background/);
});

test("系统提示节：加回 finishing_work，文案对齐 zcode Finishing work", () => {
	// fake pi 的 hooks Map 只存同名最后一个钩子（index.ts 里 running_tasks 那支
	// 也注册了 before_agent_start），所以这里直接测 attachFinishingWork 注册的处理器。
	let handler: ((event: unknown) => void) | undefined;
	attachFinishingWork({
		on: (name: string, fn: (event: unknown) => void) => {
			if (name === "before_agent_start") handler = fn;
		},
	} as never);
	assert.ok(handler);
	const event = { systemPromptOptions: {} as { sections?: Record<string, string> } };
	handler(event);
	const sections = event.systemPromptOptions.sections ?? {};
	assert.equal(FINISHING_WORK_SECTION_KEY, "finishing_work");
	assert.ok(sections.finishing_work, "节名 finishing_work");
	const text = sections.finishing_work ?? "";
	assert.match(text, /Ending your turn means your work stops there until asked to continue/);
	assert.match(text, /avoid stopping while work the user asked for is still owed/);
	assert.match(text, /suspend-with-alarm/, "pi 后台任务挂起语义");
	assert.match(text, /wake notification already includes the last 50 lines/);
	assert.match(text, /Do not check a running task's output frequently/);
	assert.match(text, /do real work or just wait/);
	assert.doesNotMatch(text, /One look at a running task's output/);
	assert.doesNotMatch(text, /\b(minute|seconds?|60s)\b/i, "查看间隔不外露给模型");
	assert.match(text, /wake|notification/i);
	assert.doesNotMatch(text, /teaching note|tick/i);
	// 幂等：同一 event 重调文本不变（pi sections diff 零成本）
	handler(event);
	assert.equal(event.systemPromptOptions.sections?.finishing_work, text);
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

test("tool_call 钩子：等待语境下空转首击即 block+terminate 停模型（不教学）", async () => {
	// 2026-12-16 用户拍板：zcode 实录同模型无空转闸也不空转 → 不教学、不数梯子，
	// 命中空转（无信息增益命令或读在跑任务输出）立即 block + terminate 结束本回合。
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

		const blocked = hook({ toolName: "bash", input: { command: "echo wait-for-tests" } }, ctx) as {
			block: boolean;
			reason: string;
			terminate?: boolean;
		};
		assert.equal(blocked?.block, true, "第一次空转就拦");
		assert.equal(blocked?.terminate, true, "terminate：告完理由直接停机，模型零输出");
		assert.equal(blocked.reason, "Blocked: no-op command is not allowed.");
		assert.doesNotMatch(blocked.reason, /turn|tick|note|Do real work/i, "不教学");

		// 真工作放行
		assert.equal(hook({ toolName: "bash", input: { command: "ls" } }, ctx), undefined);

		// 后台任务结算 → 无等待语境：echo 永远放行
		fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
		assert.equal(hook({ toolName: "bash", input: { command: "echo ." } }, ctx), undefined, "结算后无等待语境放行");
	} finally {
		cleanup();
	}
});

test("tool_call 钩子：有后台任务在跑时 sleep 拦文案只教结束回合（会话 01a27bd0）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const hook = fake.hooks.get("tool_call");
		assert.ok(hook);
		const { taskId } = fake.runner.start({
			command: nodeDelayedEcho("slow", 30_000),
			cwd: dir,
			sessionFile: join(dir, "sess.jsonl"),
		});
		const blocked = hook(
			{ toolName: "bash", input: { command: "sleep 60 && cat out.txt" } },
			ctxOf(dir),
		) as { block?: boolean; reason?: string };
		assert.equal(blocked?.block, true);
		assert.match(blocked.reason ?? "", /A background task is already running/);
		assert.doesNotMatch(blocked.reason ?? "", /until-loop/, "有任务在跑时不得再教 until-loop（会造出后台监听器）");
		fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
	} finally {
		cleanup();
	}
});

test("tool_call 钩子：运行中查看输出有 1 分钟间隔锁（首查放行，1 分钟内再查停，满 1 分钟放行）", async () => {
	const { dir, cleanup } = makeTmpDir();
	const realNow = Date.now;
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
		const outPath = join(dir, `${taskId}.out`);
		const pollCmd = { toolName: "bash", input: { command: `tail -3 "${outPath}"` } };
		const readOut = { toolName: "read", input: { path: outPath, offset: 1, limit: 30 } };

		let now = realNow();
		Date.now = () => now;
		assert.equal(hook(pollCmd, ctx), undefined, "第一次查看放行");
		const blocked = hook(pollCmd, ctx) as { block?: boolean; reason?: string; terminate?: boolean };
		assert.equal(blocked?.block, true, "1 分钟内再次查看被拦");
		assert.equal(blocked?.terminate, true);
		assert.equal(blocked.reason, "Blocked: do not check a running task's output frequently — do real work or just wait.");
		assert.doesNotMatch(blocked.reason ?? "", /minute|second|60|turn|tick|note/i, "不暴露间隔/不教学");

		// bash 与 read 共用同一把锁
		const blockedRead = hook(readOut, ctx) as { block?: boolean };
		assert.equal(blockedRead?.block, true, "read 与 bash 共用锁");

		now += 59_999;
		const stillBlocked = hook(pollCmd, ctx) as { block?: boolean };
		assert.equal(stillBlocked?.block, true, "差 1ms 仍拦");
		now += 1;
		assert.equal(hook(readOut, ctx), undefined, "满 1 分钟放行");
		const blockedAgain = hook(pollCmd, ctx) as { block?: boolean };
		assert.equal(blockedAgain?.block, true, "放行后重新计时");

		Date.now = realNow;
		fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
	} finally {
		Date.now = realNow;
		cleanup();
	}
});

test("tool_call 钩子：read 读在跑任务输出共用间隔锁（首查放行，1 分钟内再查停）", async () => {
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
		const outPath = join(dir, `${taskId}.out`);
		const readOut = { toolName: "read", input: { path: outPath, offset: 1, limit: 30 } };
		assert.equal(hook(readOut, ctx), undefined, "首次 read 输出放行");
		const blocked = hook(readOut, ctx) as { block?: boolean; reason?: string; terminate?: boolean };
		assert.equal(blocked?.block, true, "1 分钟内再 read 被拦");
		assert.equal(blocked?.terminate, true);
		assert.equal(blocked.reason, "Blocked: do not check a running task's output frequently — do real work or just wait.");

		// 普通文件放行；任务结算后同一路径放行（读完整结果是合法工作）
		assert.equal(hook({ toolName: "read", input: { path: join(dir, "src", "main.ts") } }, ctx), undefined);
		fake.runner.stop(taskId);
		await waitFor(() => fake.runner.registry.runningCount() === 0);
		assert.equal(hook({ toolName: "read", input: { path: outPath } }, ctx), undefined, "结算后读全量结果放行");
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

		// 派发点注入快照（0→1 变化点，**不唤醒**——steer 会把模型拽起来多跑
		// 一轮空转，会话 01a26e78 实录）：
		await waitFor(() => fake.messages.length >= 1);
		assert.equal(fake.messages[0].message.customType, "pf-running-tasks");
		assert.equal(fake.messages[0].message.display, false);
		assert.match(String(fake.messages[0].message.content), new RegExp(taskId));
		assert.equal(fake.messages[0].options, undefined, "状态快照不带 deliverAs：写转录等下一轮带走");

		// 结算：completion（triggerTurn）；随后 N→0 发空壳清除信号（实况
		// 口径：content="" 的 pf-running-tasks，面板收到即撤下旧快照；
		// 模型侧由 context 钩子滤空壳）
		await waitFor(() => fake.messages.length === 3);
		const sent = fake.messages[1];
		assert.equal(sent.message.customType, "task-completion");
		assert.equal(sent.message.display, false);
		assert.match(String(sent.message.content), new RegExp(taskId));
		assert.match(String(sent.message.content), /Last 50 lines of output:\ndone/);
		assert.equal((sent.message.details as { taskId: string }).taskId, taskId);
		assert.deepEqual(sent.options, { triggerTurn: true });
		const hollow = fake.messages[2];
		assert.equal(hollow.message.customType, "pf-running-tasks", "结算后发空壳清除信号");
		assert.equal(String(hollow.message.content), "");
		assert.equal(hollow.options, undefined, "空壳同样不唤醒");
		assert.equal(fake.entries[0]?.type, "task-settled");
		assert.equal((fake.entries[0]?.data as { taskId: string }).taskId, taskId);
		assert.equal(fake.notices.length, 1);
		assert.match(fake.notices[0] ?? "", new RegExp(taskId));
	} finally {
		cleanup();
	}
});

test("结算文案：预估远低于实际 → 不再杀（自动延长），结算里回报预估偏低", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const sessionFile = join(dir, "sess.jsonl");
		const completionOf = (id: string) =>
			fake.messages.find((m) => m.message.customType === "task-completion" && String(m.message.content).includes(id));

		// 2026-12-13 软预估（会话 01a26f10 的反面）：旧行为下 150ms 预估会杀掉一个
		// 3s 的任务，模型只好重跑；现在到点先延长到锅盖，任务活到底。
		const slow = fake.runner.start({ command: nodeDelayedEcho("late", 3000), cwd: dir, sessionFile, timeoutMs: 150 });
		await waitFor(() => completionOf(slow.taskId) !== undefined, 8000);
		const text = String(completionOf(slow.taskId)?.message.content);
		assert.match(text, new RegExp(slow.taskId));
		assert.match(text, /completed/, "预估低估不再杀任务");
		assert.doesNotMatch(text, /timeout cap/);
		// 预估 vs 实际对照 = 免费教学（不额外唤醒）
		assert.match(text, /Your 150ms timeout estimate was short/);

		// 正常完成（未超预估）不该出现对照提示
		const ok = fake.runner.start({ command: nodeEcho("ok"), cwd: dir, sessionFile, timeoutMs: 5000 });
		await waitFor(() => completionOf(ok.taskId) !== undefined, 5000);
		assert.doesNotMatch(String(completionOf(ok.taskId)?.message.content), /estimate was short/);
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

test("流式中：快照不唤醒，结算 completion 才 steer", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, false, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		fake.runner.start({ command: nodeEcho("done"), cwd: dir, sessionFile: join(dir, "sess.jsonl") });

		// 派发快照：无 options = _pendingCustomMessages → turn_end 落盘，不额外
		// 唤醒（steer 会强制下一次 LLM 调用，模型无事可做就 echo——01a26e78）。
		await waitFor(() => fake.messages.length >= 1);
		assert.equal(fake.messages[0].options, undefined);

		// 结算：completion 走 steer（任务真结束了，有信息增益）；快照仍不唤醒。
		await waitFor(() => fake.messages.length === 3);
		const completion = fake.messages[1];
		assert.equal(completion.message.customType, "task-completion");
		assert.deepEqual(completion.options, { deliverAs: "steer" }, "流式中结算走 steer，不抢当前轮");
		assert.equal(fake.messages[2].options, undefined);
	} finally {
		cleanup();
	}
});

// ---- 2026-12-13 滞留修复：子代理行与 bash 任务同频（变化点 + 清场 + 开机对账）----

test("子代理行变化点：派发即推、结算递减、N→0 发空壳清除——与 bash 任务同频", async () => {
	// 真机（会话 01a26cb2）：三个子代理派发时零推送；每次 completion 唤醒新
	// 一轮才在轮首注入；最后一个结束后集合为空，轮首遇 null 静默——面板快照
	// 永久滞留。现由 pf-subagents 落行戳总线，走 bash 任务同一条推送路径。
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const sessionFile = join(dir, "sess.jsonl");
		assert.equal(fake.messages.length, 0, "开局即空：零消息");

		const subs = subagentWriter(fake, sessionFile);
		const child = (name: string) => join(dir, name);
		subs.started({
			childId: "sub-1",
			sessionFile: child("c1.jsonl"),
			label: "搜中文光计算动态",
			profile: "东财财经专员",
		});
		assert.equal(fake.messages.length, 1, "派发即推（与 bash onStarted 同一个变化点）");
		assert.equal(fake.messages[0].message.customType, RUNNING_TASKS_CUSTOM_TYPE);
		assert.equal(fake.messages[0].message.display, false);
		assert.equal(fake.messages[0].options, undefined, "快照不唤醒，只写转录");
		assert.match(runningBodies(fake)[0] ?? "", /sub-1 \[搜中文光计算动态\] 东财财经专员/);

		subs.started({
			childId: "sub-2",
			sessionFile: child("c2.jsonl"),
			label: "搜海外光计算动态",
			profile: "东财财经专员",
		});
		assert.equal(fake.messages.length, 2);
		assert.match(runningBodies(fake)[1] ?? "", /sub-1/);
		assert.match(runningBodies(fake)[1] ?? "", /sub-2/);

		// 部分结算（N→M）：递减后的新快照
		subs.settled({ childId: "sub-1", childSessionFile: child("c1.jsonl"), stopReason: "completed" });
		assert.equal(fake.messages.length, 3);
		assert.match(runningBodies(fake)[2] ?? "", /sub-2/, "剩余子代理仍在快照里");
		assert.doesNotMatch(runningBodies(fake)[2] ?? "", /sub-1/, "已结算的撤出");

		// 最后一个结算（N→0）：空壳清除信号——PF 面板收到即撤下旧快照
		subs.settled({ childId: "sub-2", childSessionFile: child("c2.jsonl"), stopReason: "completed" });
		assert.equal(fake.messages.length, 4, "最后一个子代理结束必须发清除信号");
		const hollow = fake.messages[3];
		assert.ok(hollow);
		assert.equal(hollow.message.customType, RUNNING_TASKS_CUSTOM_TYPE);
		assert.equal(hollow.message.content, "", "空壳 = 清除信号");
		assert.equal(hollow.message.display, false);
		assert.equal(hollow.options, undefined, "空壳不唤醒");

		// 幂等门挡下的重复结算：不落行 → 不戳 → 零消息
		subs.settled({ childId: "sub-2", childSessionFile: child("c2.jsonl"), stopReason: "completed" });
		assert.equal(fake.messages.length, 4);

		// 清空后的轮首兜底：静默（不重复发）
		assert.equal(fake.hooks.get("before_agent_start")?.({ type: "before_agent_start" }, ctx), undefined);
		assert.equal(fake.messages.length, 4);
	} finally {
		cleanup();
	}
});

test("轮首兜底：变化点漏发（集合已空而在册有快照）→ before_agent_start 发空壳撤下", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const sessionFile = join(dir, "sess.jsonl");
		const turn = () =>
			fake.hooks.get("before_agent_start")?.({ type: "before_agent_start" }, ctx) as
				| { message: { customType: string; content: string } }
				| undefined;

		// 派发时在册了非空快照
		subagentWriter(fake, sessionFile).started({
			childId: "sub-1",
			sessionFile: join(dir, "c1.jsonl"),
			label: "调研",
		});
		assert.equal(fake.messages.length, 1);

		// 台账行被外部收口（没有任何变化点通知）→ 轮首必须兜底清除
		new TaskLedger(ledgerPathForSession(sessionFile)).appendRaw({
			type: "settled",
			taskId: "sub:c1.jsonl",
			carrier: "subagent",
			status: "completed",
			outputBytes: 0,
		});
		const clear = turn();
		assert.ok(clear?.message, "在册有快照而实况已空：轮首发空壳");
		assert.equal(clear.message.customType, RUNNING_TASKS_CUSTOM_TYPE);
		assert.equal(clear.message.content, "");
		assert.equal(turn(), undefined, "撤下后静默");
	} finally {
		cleanup();
	}
});

test("开机对账：转录尾部的滞留快照 → session_start 立即发空壳撤下；无快照 / 已清 / 与实况一致则零消息", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const sessionFile = join(dir, "sess.jsonl");
		const start = async (branch: unknown[]): Promise<FakePi> => {
			const fake = mountFakePi();
			const ctx = ctxOf(dir);
			(ctx.sessionManager as Record<string, unknown>).getBranch = () => branch;
			await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
			return fake;
		};
		const snapshot = {
			type: "custom_message",
			customType: RUNNING_TASKS_CUSTOM_TYPE,
			display: false,
			content: "<running_tasks>\n  <subagent>\n    sub-2 [搜海外光计算动态] 东财财经专员\n  </subagent>\n</running_tasks>",
		};

		// 存量会话：上个进程留下的非空快照挂在转录尾部，子代理早已结束
		const stale = await start([{ type: "message", message: { role: "user" } }, snapshot]);
		assert.equal(stale.messages.length, 1, "开机即撤下滞留快照，不必等首轮");
		assert.equal(stale.messages[0].message.customType, RUNNING_TASKS_CUSTOM_TYPE);
		assert.equal(stale.messages[0].message.content, "");
		assert.equal(stale.messages[0].options, undefined, "开机对账不唤醒");

		// 全新会话 / 转录尾部已是空壳：零消息
		assert.equal((await start([{ type: "message", message: { role: "user" } }])).messages.length, 0);
		assert.equal((await start([])).messages.length, 0);
		assert.equal(
			(await start([snapshot, { ...snapshot, content: "" }])).messages.length,
			0,
			"已清过的会话不重复发",
		);

		// 在册 == 实况（任务确实还在跑）：不重复注入
		const live = mountFakePi();
		await live.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctxOf(dir));
		subagentWriter(live, sessionFile).started({
			childId: "sub-2",
			sessionFile: join(dir, "c2.jsonl"),
			label: "跑着的",
		});
		assert.equal(live.messages.length, 1);
		assert.equal(
			(await start([{ ...snapshot, content: runningBodies(live)[0] }])).messages.length,
			0,
			"在册 == 实况：静默",
		);
	} finally {
		cleanup();
	}
});

test("session_shutdown 后总线静默：关停结算的戳不再往会话推快照", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const ctx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, ctx);
		const sessionFile = join(dir, "sess.jsonl");
		const subs = subagentWriter(fake, sessionFile);
		subs.started({ childId: "sub-1", sessionFile: join(dir, "c1.jsonl"), label: "调研" });
		assert.equal(fake.messages.length, 1);

		await fake.hooks.get("session_shutdown")?.({ type: "session_shutdown", reason: "quit" }, ctx);
		subs.settled({ childId: "sub-1", childSessionFile: join(dir, "c1.jsonl"), stopReason: "completed" });
		assert.equal(fake.messages.length, 1, "关停后不再推（遗留快照由下次开机对账收口）");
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

test("软预估：预估到点自动延长一次，发 task-extended 唤醒（空闲 triggerTurn / 流式 steer）", async () => {
	const prevEnv = process.env.PI_FLASH_TASK_TIMEOUT_MS;
	const prevGrace = process.env.PI_FLASH_EXTENSION_GRACE_MS;
	// QA 旋钮：真机硬顶 10 分钟，缩短到 800ms 才能验延长路径；防抖宽限关掉
	// （延长发生在预估到点当时，快照 elapsed 才能是 0）
	process.env.PI_FLASH_TASK_TIMEOUT_MS = "800";
	process.env.PI_FLASH_EXTENSION_GRACE_MS = "0";
	const { dir, cleanup } = makeTmpDir();
	try {
		const fake = mountFakePi();
		const idleCtx = ctxOf(dir, true, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, idleCtx);
		const sessionFile = join(dir, "sess.jsonl");
		const snap = fake.runner.start({
			command: nodeDelayedEcho("never", 5_000),
			cwd: dir,
			sessionFile,
			timeoutMs: 200,
		});
		await waitFor(() => fake.messages.some((m) => m.message.customType === "task-extended"), 5_000);
		const wake = fake.messages.find((m) => m.message.customType === "task-extended");
		const text = String(wake?.message.content);
		assert.match(text, /is still running: your 200ms timeout estimate expired/);
		assert.match(text, /auto-extended once to a 800ms hard cap/);
		// 护栏 1/2：结束回合是最省力选项 + 只禁「因过期就 stop 重派」（真卡死有出口）
		assert.match(text, /do not stop it just for that/);
		assert.match(text, /stop it with bash_bg_task stop/);
		assert.match(text, /nothing to answer here, you will be woken/);
		assert.equal((wake?.options as { triggerTurn?: boolean } | undefined)?.triggerTurn, true, "空闲时延长通知必须唤醒");
		assert.equal(fake.notices.length, 1, "人也该看到一次 toast");
		// 快照行首分母换成硬顶（延长后不能还显示 200ms）
		const bodies = runningBodies(fake);
		// 800ms 硬顶按秒取整成 1s（生产值都是整秒，测试值才有小数）
		assert.match(bodies[bodies.length - 1] ?? "", /\[0\/1s\]/, "快照分母换成硬顶（不是预估 200ms）");

		// 延长后仍超硬顶 → killed（只延一次）
		await waitFor(() => {
			const now = fake.runner.get(snap.taskId);
			return !!now && now.status === "killed";
		}, 5_000);

		// 流式中：延长通知走 steer（与结算同款），不额外 triggerTurn
		const busyCtx = ctxOf(dir, false, fake);
		await fake.hooks.get("session_start")?.({ type: "session_start", reason: "startup" }, busyCtx);
		fake.messages.length = 0;
		const busyTask = fake.runner.start({ command: nodeDelayedEcho("never", 5_000), cwd: dir, sessionFile, timeoutMs: 200 });
		await waitFor(() => fake.messages.some((m) => m.message.customType === "task-extended"), 5_000);
		const busyWake = fake.messages.find((m) => m.message.customType === "task-extended");
		assert.equal((busyWake?.options as { deliverAs?: string } | undefined)?.deliverAs, "steer");
		fake.runner.stop(busyTask.taskId);
	} finally {
		if (prevEnv === undefined) delete process.env.PI_FLASH_TASK_TIMEOUT_MS;
		else process.env.PI_FLASH_TASK_TIMEOUT_MS = prevEnv;
		if (prevGrace === undefined) delete process.env.PI_FLASH_EXTENSION_GRACE_MS;
		else process.env.PI_FLASH_EXTENSION_GRACE_MS = prevGrace;
		cleanup();
	}
});
