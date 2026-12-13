import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { TaskRunner } from "../src/runner.ts";
import { backgroundReceipt, buildToolDefs, toolNames } from "../src/tools.ts";
import type { ExtensionContext } from "@earendil-works/pi-coding-agent";
import { makeTmpDir, nodeDelayedEcho, nodeEcho, nodeFail, waitFor } from "./helpers.ts";

function fakeCtx(dir: string): ExtensionContext {
	return {
		cwd: dir,
		sessionManager: { sessionFile: join(dir, "sess.jsonl") },
	} as unknown as ExtensionContext;
}

function defsFor(dir: string) {
	const runner = new TaskRunner();
	const defs = buildToolDefs(runner);
	const find = (name: string) => {
		const def = defs.find((d) => d.name === name);
		assert.ok(def, `missing tool ${name}`);
		return def;
	};
	const start = (command: string, description?: string) =>
		runner.start({ command, description, cwd: dir, sessionFile: join(dir, "sess.jsonl") });
	return { runner, defs, find, start, ctx: fakeCtx(dir) };
}

test("工具面就是一件（执行交给 bash 接管），刻意没有 wait_* 与读输出工具", () => {
	assert.deepEqual(toolNames(), ["bash_bg_task"]);
	const { defs } = defsFor(makeTmpDir().dir);
	assert.equal(defs.length, 1);
	assert.ok(!defs.some((d) => /wait|read|poll|status_list/i.test(d.name)));
	for (const def of defs) assert.equal(def.exposure, "direct");
});

test("转后台回执沿用 run_async 话术：给路不只给禁令（单块 \\n\\n 分段）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, start } = defsFor(dir);
		const snap = start(nodeEcho("receipt"));
		const receipt = backgroundReceipt(snap, { timeoutMs: 240_000, tail: "partial-out", foregroundSeconds: 120 });
		const text = receipt.content.map((c) => c.text).join("\n");
		assert.equal(receipt.isError, undefined);
		assert.match(text, new RegExp(`Started ${snap.taskId}`));
		assert.match(text, /running in background; you will be notified when it exits/);
		assert.match(text, /wake cannot be missed/i);
		assert.match(text, /end your turn now/);
		assert.match(text, /nothing you can call to pass the time/);
		assert.match(text, /never in a poll loop/);
		// 段落顺序定版（2026-12-06 用户定）：唤醒说明紧跟 Started，任务身份在后
		assert.ok(text.indexOf("The wake cannot be missed") < text.indexOf("command:"), "唤醒说明必须在第二段");
		// 声明了 timeout 就报声明值 + 软预估语义（2026-12-13：上限 → 预估 + 到点
		// 自动延长一次）；未声明报默认锅盖 + 说清那是硬顶（无延长）
		assert.match(text, /timeout: 4m00s \(your estimate\) — not a hard fuse/);
		assert.match(text, /auto-extended once to 10 min and you are woken once/);
		const immediate = backgroundReceipt(start(nodeEcho("x"))).content[0]?.text ?? "";
		assert.match(immediate, /timeout: 10 min \(default\)/);
		assert.match(immediate, /this is the hard cap: it gets killed there/);
		// 回执文案只有一种形态（旧 run_async 原文），不按转后台原因分叉
		assert.match(immediate, /^Started task-/);
		assert.doesNotMatch(immediate, /exceeded/);
		// 转后台时把已产出尾巴带上，模型不必先读文件
		assert.match(text, /already produced \(first 120s\):\npartial-out/);
		// PF 渲染把多 text 块/单换行黏成一段，必须用空行分段
		assert.match(text, /\n\n/);
		assert.doesNotMatch(text, /query_async_bash_task/);
		runner.stopAll();
	} finally {
		cleanup();
	}
});

// 【实验 2026-12-11】list 注销，两条 list 测试暂 skip（回退时去掉 skip 即可）
test("bash_bg_task list 全链路：bash 起任务 → 查询 → 输出文件可读（真实子进程）", { skip: "实验：list action 暂时注销（见 tools.ts【实验 2026-12-11】）" }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, find, start, ctx } = defsFor(dir);
		const snap = start(nodeEcho("tool-hello"), "echo");
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && now.status !== "running";
		});
		const query = await find("bash_bg_task").execute("call-2", { action: "list" }, undefined, undefined, ctx);
		const queryText = query.content.map((c) => c.text).join("\n");
		assert.match(queryText, /tool-hello|echo/);
		assert.match(queryText, /completed/);
		// 模型侧读输出 = 自带 read 工具直接读文件（无专用工具）
		assert.equal(readFileSync(snap.outputPath, "utf8").includes("tool-hello"), true);
	} finally {
		cleanup();
	}
});

test("bash_bg_task stop 拒绝未知任务，走 isError", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { find, ctx } = defsFor(dir);
		const unknown = await find("bash_bg_task").execute("c", { action: "stop", taskId: "task_nope" }, undefined, undefined, ctx);
		assert.equal(unknown.isError, true);
		assert.match(unknown.content[0]?.text ?? "", /unknown taskId/);
	} finally {
		cleanup();
	}
});

test("bash_bg_task stop：运行中 → stopped；已完成 → 明确告知 nothing to stop；未知 action → isError", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, find, start, ctx } = defsFor(dir);
		const long = start(nodeDelayedEcho("slow", 30_000));
		assert.ok(runner.get(long.taskId));
		const stopped = await find("bash_bg_task").execute("c2", { action: "stop", taskId: long.taskId }, undefined, undefined, ctx);
		assert.match(stopped.content[0]?.text ?? "", /Stopped/);
		const again = await find("bash_bg_task").execute("c3", { action: "stop", taskId: long.taskId }, undefined, undefined, ctx);
		assert.match(again.content[0]?.text ?? "", /nothing to stop/);

		const quick = start(nodeFail("x"));
		await waitFor(() => runner.get(quick.taskId)?.status === "failed");
		assert.match(
			(await find("bash_bg_task").execute("c5", { action: "stop", taskId: quick.taskId }, undefined, undefined, ctx)).content[0]?.text ?? "",
			/already failed/,
		);
		const badAction = await find("bash_bg_task").execute("c6", { action: "purge" }, undefined, undefined, ctx);
		assert.equal(badAction.isError, true);
		assert.match(badAction.content[0]?.text ?? "", /unknown action/);
	} finally {
		cleanup();
	}
});

test("bash_bg_task list 支持状态过滤与 limit 上限", { skip: "实验：list action 暂时注销（见 tools.ts【实验 2026-12-11】）" }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, find, start, ctx } = defsFor(dir);
		const a = start(nodeEcho("a"));
		await waitFor(() => runner.get(a.taskId)?.status === "completed");
		const onlyRunning = await find("bash_bg_task").execute("c2", { action: "list", status: "running" }, undefined, undefined, ctx);
		assert.match(onlyRunning.content.map((c) => c.text).join("\n"), /No tasks match/);
		const capped = await find("bash_bg_task").execute("c3", { action: "list", limit: 999 }, undefined, undefined, ctx);
		assert.match(capped.content.map((c) => c.text).join("\n"), /snapshot only/);
	} finally {
		cleanup();
	}
});
