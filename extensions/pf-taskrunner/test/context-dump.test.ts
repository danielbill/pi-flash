/**
 * context-dump 单测（095-2 决策 #17）：钉死「面板只显示 agent 看到的定制消息」
 * 的数据面契约——
 * 1. 提取：只收 role:"custom"（user/assistant/toolResult/system 不进），idx =
 *    在最终集合里的位置，customType/display/content 忠实，数组 content 拼文本；
 * 2. 非法输入回 null（不覆盖上一份好数据）；
 * 3. 写盘：路径 = 会话名换 .json、原子覆盖、env 未设不写；
 * 4. 钩子接线：`context_with_system` 每次事件写一份，内容 = 事件消息集里
 *    的 custom 条目（keep-latest 滤旧后的真实集合）。
 */

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";

import { join } from "node:path";

import pfTaskrunner from "../src/index.ts";
import { contextViewPath, extractContextView, writeContextView } from "../src/context-dump.ts";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { makeTmpDir } from "./helpers.ts";

test("extractContextView: 只收 custom，idx 取最终集合下标", () => {
	const now = new Date("2026-12-12T06:30:00.000Z");
	const view = extractContextView(
		[
			{ role: "system", content: "sys" },
			{ role: "user", content: [{ type: "text", text: "hi" }] },
			{ role: "custom", customType: "pf-running-tasks", display: false, content: "<running_tasks>\n(none)\n</running_tasks>" },
			{ role: "assistant", content: [{ type: "text", text: "ok" }] },
			{ role: "custom", customType: "task-completion", display: false, content: [{ type: "text", text: "done" }] },
			{ role: "toolResult", content: [] },
		],
		now,
	);
	assert.ok(view);
	assert.equal(view.total, 6);
	assert.equal(view.customCount, 2);
	assert.equal(view.ts, "2026-12-12T06:30:00.000Z");
	assert.deepEqual(view.entries, [
		{ idx: 2, customType: "pf-running-tasks", display: false, content: "<running_tasks>\n(none)\n</running_tasks>" },
		{ idx: 4, customType: "task-completion", display: false, content: "done" },
	]);
});

test("extractContextView: display 缺省 true，customType/content 缺失兜底", () => {
	const view = extractContextView([{ role: "custom", content: "x" }]);
	assert.ok(view);
	assert.deepEqual(view.entries, [{ idx: 0, customType: "(unknown)", display: true, content: "x" }]);
});

test("extractContextView: 非法输入回 null", () => {
	assert.equal(extractContextView(undefined), null);
	assert.equal(extractContextView("nope"), null);
	// 数组里的非对象/脏项跳过不炸
	const view = extractContextView([null, 42, { role: "custom", content: "ok" }]);
	assert.ok(view);
	assert.equal(view.customCount, 1);
});

test("contextViewPath: 会话名 .jsonl → .json，同目录", () => {
	assert.equal(
		contextViewPath("C:/pf/context-view", "C:/sessions/2026-12-12T05-45-43_01a268c9.jsonl"),
		join("C:/pf/context-view", "2026-12-12T05-45-43_01a268c9.json"),
	);
});

test("writeContextView: 原子覆盖写；无会话文件不写", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const view = extractContextView([{ role: "custom", customType: "a", content: "1" }])!;
		const session = join(dir, "sess.jsonl");
		writeContextView(join(dir, "cv"), session, view);
		const path = contextViewPath(join(dir, "cv"), session);
		assert.ok(existsSync(path));
		assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), view);

		// 覆盖
		const v2 = extractContextView([{ role: "custom", customType: "b", content: "2" }])!;
		writeContextView(join(dir, "cv"), session, v2);
		assert.deepEqual(JSON.parse(readFileSync(path, "utf8")), v2);

		// 无会话文件：不写不炸
		writeContextView(join(dir, "cv"), undefined, v2);
	} finally {
		cleanup();
	}
});

test("钩子接线: context_with_system 事件 → dump 文件只含 custom 条目", () => {
	const { dir, cleanup } = makeTmpDir();
	const prevEnv = process.env.PI_FLASH_CONTEXT_DIR;
	process.env.PI_FLASH_CONTEXT_DIR = join(dir, "cv");
	const session = join(dir, "wiring.jsonl");
	try {
		const handlers = new Map<string, (event: unknown, ctx: unknown) => unknown>();
		const pi = {
			on: (name: string, handler: (event: unknown, ctx: unknown) => unknown) => {
				handlers.set(name, handler);
			},
			registerTool: () => {},
			registerCommand: () => {},
			sendMessage: () => {},
			appendEntry: () => {},
			appendCustomMessage: () => {},
			getActiveTools: () => [],
			getAllTools: () => [],
			setActiveTools: () => {},
			exec: () => "",
			setStatus: () => {},
			events: {},
		} as unknown as ExtensionAPI;
		pfTaskrunner(pi);
		const hook = handlers.get("context_with_system");
		assert.ok(hook, "context_with_system 钩子必须注册");
		hook(
			{
				type: "context_with_system",
				messages: [
					{ role: "system", content: "sys" },
					{ role: "user", content: "hi" },
					{ role: "custom", customType: "pf-plan-context", display: false, content: "plan on" },
				],
			},
			{ sessionManager: { sessionFile: session } },
		);
		const path = contextViewPath(join(dir, "cv"), session);
		assert.ok(existsSync(path), "dump 文件必须写出");
		const written = JSON.parse(readFileSync(path, "utf8"));
		assert.equal(written.total, 3);
		assert.equal(written.customCount, 1);
		assert.equal(written.entries[0].customType, "pf-plan-context");
	} finally {
		if (prevEnv === undefined) delete process.env.PI_FLASH_CONTEXT_DIR;
		else process.env.PI_FLASH_CONTEXT_DIR = prevEnv;
		cleanup();
	}
});
