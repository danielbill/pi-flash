import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { TaskRunner } from "../src/runner.ts";
import { buildToolDefs, toolNames } from "../src/tools.ts";
import { FOREGROUND_SLEEP_MIN_SECONDS } from "../src/constants.ts";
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
	return { runner, defs, find, ctx: fakeCtx(dir) };
}

test("工具面就是三件，刻意没有 wait_* 与读输出工具（等待属于通知轮，读文件走自带 read）", () => {
	assert.deepEqual(toolNames(), ["run_async", "query_tasks", "stop_task"]);
	const { defs } = defsFor(makeTmpDir().dir);
	assert.equal(defs.length, 3);
	assert.ok(!defs.some((d) => /wait|read/i.test(d.name)));
	for (const def of defs) assert.equal(def.exposure, "direct");
});

test("引导与拦截同源：description/guideline 读同一个阈值常量，覆盖慢工作与耗时不确定", () => {
	const { find } = defsFor(makeTmpDir().dir);
	const run = find("run_async");
	const limit = String(FOREGROUND_SLEEP_MIN_SECONDS);
	assert.match(run.description, new RegExp(`takes longer than ${limit} seconds or duration is uncertain`));
	const guidelines = run.promptGuidelines ?? [];
	assert.equal(guidelines.length, 3);
	assert.match(guidelines[0] ?? "", new RegExp(`more than ${limit} seconds or duration is uncertain`));
	assert.match(guidelines[0] ?? "", /always run asynchronously via run_async/);
	assert.match(guidelines[0] ?? "", /never block the main conversation/);
	assert.match(guidelines[0] ?? "", /end your turn/);
	assert.match(guidelines[0] ?? "", /completion notification wakes you/);
	assert.match(guidelines[1] ?? "", /immediately after starting a task/);
	assert.match(guidelines[1] ?? "", /the exit notification is guaranteed/);
	// 第三条（空转闸同源引导）：点名裸 echo 与 timeout 语义，防 echo 毛病
	assert.match(guidelines[2] ?? "", /bare echo returns instantly/);
	assert.match(guidelines[2] ?? "", /kill-cap, not a sleep/);
	assert.match(guidelines[2] ?? "", /end your turn/);
	const timeoutDesc = String((run.parameters as { properties: { timeoutMs: { description: string } } }).properties.timeoutMs.description);
	assert.match(timeoutDesc, /Omitted: 10-minute default/);
});

test("run_async → query_tasks 全链路；输出落文件由自带 read 工具读（真实子进程）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, find, ctx } = defsFor(dir);
		const run = await find("run_async").execute("call-1", { command: nodeEcho("tool-hello"), description: "echo" }, undefined, undefined, ctx);
		assert.equal(run.isError, undefined);
		const started = run.content.map((c) => c.text).join("\n");
		const taskId = /Started (task_\S+)/.exec(started)?.[1];
		assert.ok(taskId, started);
		assert.match(started, /you will be notified when it exits/);
		assert.match(started, /wake cannot be missed/i);
		// 回执必须给出路（不只禁令）：结束回合=挂起等闹钟 + 点名无操作原语空转无益。
		// 旧文案只写「别查状态」不说该做什么，正是 echo 毛病的动机源（095-1）。
		assert.match(started, /end your turn now/);
		assert.match(started, /nothing you can call to pass the time/);
		assert.match(started, /never in a poll loop/);
		// 默认超时兜底（pi-flash-6bxp）：返回必须带「多久后超时杀任务并通知」——未传传默认值
		assert.match(started, /timeout: 10 min \(default\) — auto-stopped and notified on expiry/);
		// 单块 \n\n 分行：PF 渲染把多 text 块/单换行黏成一段，空行段落断才保得住（pi-flash 渲染黏连实录）
		assert.match(started, /\n\n/);
		// 焦虑回归钉：返回文案不再邀请模型立刻查状态（曾写 "query_tasks for status"）
		assert.doesNotMatch(started, /query_tasks for status/);
		const outputPath = /output: (.+)/.exec(started)?.[1]?.trim();
		assert.ok(outputPath, "run_async 结果必须带输出文件路径");

		await waitFor(() => {
			const now = runner.get(taskId);
			return !!now && now.status !== "running";
		});
		const query = await find("query_tasks").execute("call-2", {}, undefined, undefined, ctx);
		const queryText = query.content.map((c) => c.text).join("\n");
		assert.match(queryText, /tool-hello|echo/);
		assert.match(queryText, /completed/);

		// 模型侧读输出 = 自带 read 工具直接读文件（无专用工具）
		assert.equal(readFileSync(outputPath, "utf8").includes("tool-hello"), true);
	} finally {
		cleanup();
	}
});

test("run_async 拒绝空命令 / stop_task 拒绝未知任务，都走 isError", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { find, ctx } = defsFor(dir);
		const empty = await find("run_async").execute("c", { command: " " }, undefined, undefined, ctx);
		assert.equal(empty.isError, true);
		const unknown = await find("stop_task").execute("c", { taskId: "task_nope" }, undefined, undefined, ctx);
		assert.equal(unknown.isError, true);
		assert.match(unknown.content[0]?.text ?? "", /unknown taskId/);
	} finally {
		cleanup();
	}
});

test("stop_task：运行中 → stopped；已完成 → 明确告知 nothing to stop", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, find, ctx } = defsFor(dir);
		const long = await find("run_async").execute("c1", { command: nodeDelayedEcho("slow", 30_000) }, undefined, undefined, ctx);
		const longId = /Started (task_\S+)/.exec(long.content[0]?.text ?? "")?.[1];
		assert.ok(longId && runner.get(longId));
		const stopped = await find("stop_task").execute("c2", { taskId: longId }, undefined, undefined, ctx);
		assert.match(stopped.content[0]?.text ?? "", /Stopped/);
		const again = await find("stop_task").execute("c3", { taskId: longId }, undefined, undefined, ctx);
		assert.match(again.content[0]?.text ?? "", /nothing to stop/);

		const quick = await find("run_async").execute("c4", { command: nodeFail("x") }, undefined, undefined, ctx);
		const quickId = /Started (task_\S+)/.exec(quick.content[0]?.text ?? "")?.[1];
		assert.ok(quickId);
		await waitFor(() => runner.get(quickId)?.status === "failed");
		assert.match((await find("stop_task").execute("c5", { taskId: quickId }, undefined, undefined, ctx)).content[0]?.text ?? "", /already failed/);
	} finally {
		cleanup();
	}
});

test("query_tasks 支持状态过滤与 limit 上限", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const { runner, find, ctx } = defsFor(dir);
		const a = await find("run_async").execute("c1", { command: nodeEcho("a") }, undefined, undefined, ctx);
		const aId = /Started (task_\S+)/.exec(a.content[0]?.text ?? "")?.[1];
		assert.ok(aId);
		await waitFor(() => runner.get(aId)?.status === "completed");
		const onlyRunning = await find("query_tasks").execute("c2", { status: "running" }, undefined, undefined, ctx);
		assert.match(onlyRunning.content.map((c) => c.text).join("\n"), /No tasks match/);
		const capped = await find("query_tasks").execute("c3", { limit: 999 }, undefined, undefined, ctx);
		assert.match(capped.content.map((c) => c.text).join("\n"), /snapshot only/);
	} finally {
		cleanup();
	}
});
