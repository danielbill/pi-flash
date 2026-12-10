/**
 * running-section 单测（095-2 T1）——钉死四件事：
 * 1. 渲染纯函数：空态 / 组结构 / 排序 / 截断 / 兜底 / 同输入恒同输出（零 churn）；
 * 2. 台账折叠：started/settled/resume 语义，shell 行与 updated 行忽略；
 * 3. stat 门控投影：未变化走缓存（同对象）、台账变化后重读；
 * 4. before_agent_start 接线：节恒写非空文本（空态 (none)），registry 行可见。
 */

import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { test } from "node:test";

import { join } from "node:path";

import pfTaskrunner, { taskrunnerDiagnostics } from "../src/index.ts";
import { TaskLedger } from "../src/ledger.ts";
import { ledgerPathForSession } from "../src/paths.ts";
import {
	clipSummary,
	evalRunningTasksSection,
	foldSubagentRows,
	formatStartAt,
	readSubagentRunningRows,
	renderRunningTasks,
	RUNNING_TASKS_SECTION_KEY,
} from "../src/running-section.ts";
import type { TaskSnapshot } from "../src/types.ts";
import { makeTmpDir } from "./helpers.ts";

function shellRow(taskId: string, startedAt: number, command: string): TaskSnapshot {
	return {
		taskId,
		carrier: "shell",
		status: "running",
		command,
		cwd: "",
		shell: "bash",
		startedAt,
		outputPath: "",
		outputBytes: 0,
		notified: false,
	};
}

/** 本地构造 → 本地格式化往返：与机器时区无关地钉住 `MM-DD HH:MM` 形状。 */
function startAtOf(y: number, mo: number, d: number, h: number, mi: number): number {
	return new Date(y, mo - 1, d, h, mi).getTime();
}

// ---------------------------------------------------------------------------
// 渲染纯函数
// ---------------------------------------------------------------------------

test("renderRunningTasks: 空态恒 (none)", () => {
	assert.equal(renderRunningTasks([], []), "(none)");
});

test("renderRunningTasks: bash 组升序、全 taskId、单空格分隔", () => {
	const late = shellRow("task_eeeeffff-1111-2222-3333-444455556666", startAtOf(2026, 12, 8, 9, 3), "python capture.py");
	const early = shellRow("task_aaaabbbb-1111-2222-3333-444455556666", startAtOf(2026, 12, 8, 8, 57), "cargo build --release");
	const out = renderRunningTasks([late, early], []);
	const lines = out.split("\n");
	assert.deepEqual(lines, [
		"  <bash>",
		`    task_aaaabbbb-1111-2222-3333-444455556666 12-08 08:57 cargo build --release`,
		`    task_eeeeffff-1111-2222-3333-444455556666 12-08 09:03 python capture.py`,
		"  </bash>",
	]);
});

test("renderRunningTasks: subagent 组 [label] profile；混合时 bash 在前", () => {
	const out = renderRunningTasks(
		[shellRow("task_mix1", startAtOf(2026, 12, 8, 9, 0), "cargo test")],
		[{ taskId: "sub:sub-2.jsonl", childId: "sub-2", label: "调研", profile: "report.rs 变更影响面", startedAt: startAtOf(2026, 12, 8, 8, 59) }],
	);
	const lines = out.split("\n");
	assert.equal(lines[0], "  <bash>");
	assert.equal(lines[2], "  </bash>");
	assert.equal(lines[3], "  <subagent>");
	assert.equal(lines[4], "    sub-2 12-08 08:59 [调研] report.rs 变更影响面");
	assert.equal(lines[5], "  </subagent>");
	assert.equal(lines.length, 6);
});

test("renderRunningTasks: subagent 兜底链——label 空则 profile，再空则 subagent；childId 缺失回退 taskId", () => {
	const base = startAtOf(2026, 12, 8, 10, 0);
	const out = renderRunningTasks([], [
		{ taskId: "sub:a.jsonl", label: "L1", profile: "P1", startedAt: base },
		{ taskId: "sub:b.jsonl", profile: "P2", startedAt: base },
		{ taskId: "sub:c.jsonl", label: "", profile: "", startedAt: base },
		{ taskId: "sub:d.jsonl", childId: "sub-9", startedAt: base },
	]);
	const lines = out.split("\n");
	assert.equal(lines[0], "  <subagent>");
	// 四条 fallback 各自成行（同 startedAt 稳定排序保输入序），按成员断言
	assert.ok(lines.includes("    sub-9 12-08 10:00 subagent"));
	assert.ok(lines.includes("    sub:a.jsonl 12-08 10:00 [L1] P1"));
	assert.ok(lines.includes("    sub:b.jsonl 12-08 10:00 P2"));
	assert.ok(lines.includes("    sub:c.jsonl 12-08 10:00 subagent"));
	assert.equal(lines.length, 6);
});

test("renderRunningTasks: 空组整体省略——只有 subagent 时不出现 <bash>", () => {
	const out = renderRunningTasks([], [{ taskId: "sub:x.jsonl", childId: "sub-1", startedAt: 1 }]);
	assert.ok(out.includes("  <subagent>"));
	assert.ok(!out.includes("bash"));
});

test("renderRunningTasks: 摘要截 50 字（超长取前 47 + …）与单行化", () => {
	const long = "x".repeat(60);
	assert.equal(clipSummary(long), "x".repeat(47) + "…");
	assert.equal(clipSummary("a\n\tb   c"), "a b c");
	const out = renderRunningTasks([shellRow("task_t", 1, long)], []);
	assert.ok(out.includes(`${"x".repeat(47)}…`));
});

test("formatStartAt: 本地往返 MM-DD HH:MM；非法回退", () => {
	assert.equal(formatStartAt(startAtOf(2026, 12, 8, 8, 57)), "12-08 08:57");
	assert.ok(/^\d{2}-\d{2} \d{2}:\d{2}$/.test(formatStartAt(Date.now())));
	assert.equal(formatStartAt(Number.NaN), "??-?? ??:??");
	assert.equal(formatStartAt(0), "??-?? ??:??");
});

test("renderRunningTasks: 同输入恒同输出（零 patch 幂等的前提）", () => {
	const subs: Parameters<typeof renderRunningTasks>[1] = [
		{ taskId: "sub:x.jsonl", childId: "sub-1", label: "L", startedAt: 5 },
	];
	const shells = [shellRow("task_t", 2, "cmd")];
	assert.equal(renderRunningTasks(shells, subs), renderRunningTasks(shells, subs));
});

// ---------------------------------------------------------------------------
// 台账折叠
// ---------------------------------------------------------------------------

test("foldSubagentRows: started=running；settled 后消失；resume（settled 再 started）回 running 且用新 childId", () => {
	const started = { type: "started", taskId: "sub:s.jsonl", carrier: "subagent", childId: "sub-1", label: "L", startedAt: 10 };
	const resumed = { type: "started", taskId: "sub:s.jsonl", carrier: "subagent", childId: "sub-2", startedAt: 30 };
	const settled = { type: "settled", taskId: "sub:s.jsonl", carrier: "subagent", status: "completed" };

	assert.deepEqual(foldSubagentRows([started]), [{ taskId: "sub:s.jsonl", childId: "sub-1", label: "L", profile: undefined, startedAt: 10 }]);
	assert.deepEqual(foldSubagentRows([started, settled]), []);
	assert.deepEqual(foldSubagentRows([started, settled, resumed]), [{ taskId: "sub:s.jsonl", childId: "sub-2", label: undefined, profile: undefined, startedAt: 30 }]);
});

test("foldSubagentRows: shell 行（无 carrier）与 updated 行忽略；多任务互不干扰", () => {
	const rows = [
		{ type: "started", taskId: "task_shell1", command: "x", startedAt: 1 },
		{ type: "started", taskId: "sub:a.jsonl", carrier: "subagent", childId: "sub-1", startedAt: 2 },
		{ type: "updated", taskId: "sub:a.jsonl", outputBytes: 5, truncated: false },
		{ type: "started", taskId: "sub:b.jsonl", carrier: "subagent", childId: "sub-2", startedAt: 3 },
		{ type: "settled", taskId: "task_shell1", status: "completed" },
	];
	assert.deepEqual(foldSubagentRows(rows), [
		{ taskId: "sub:a.jsonl", childId: "sub-1", label: undefined, profile: undefined, startedAt: 2 },
		{ taskId: "sub:b.jsonl", childId: "sub-2", label: undefined, profile: undefined, startedAt: 3 },
	]);
});

// ---------------------------------------------------------------------------
// stat 门控投影
// ---------------------------------------------------------------------------

test("readSubagentRunningRows: 无台账空数组；appendRaw 后可见；stat 未变走缓存（同对象）；变化后重读", () => {
	const tmp = makeTmpDir();
	try {
		const sessionFile = join(tmp.dir, "s.jsonl");
		assert.deepEqual(readSubagentRunningRows(sessionFile), []);
		assert.deepEqual(readSubagentRunningRows(undefined), []);

		const ledger = new TaskLedger(ledgerPathForSession(sessionFile));
		ledger.appendRaw({
			type: "started",
			taskId: "sub:a.jsonl",
			carrier: "subagent",
			command: "",
			cwd: "",
			shell: "",
			startedAt: 42,
			outputPath: "",
			childId: "sub-1",
			label: "调研",
		});
		const rows = readSubagentRunningRows(sessionFile);
		assert.equal(rows.length, 1);
		assert.equal(rows[0].childId, "sub-1");
		assert.equal(rows[0].label, "调研");
		assert.equal(rows[0].startedAt, 42);

		// stat 未变 → 缓存命中（同对象引用，稳态每 turn 只付一次 statSync）
		assert.equal(readSubagentRunningRows(sessionFile), rows);

		ledger.appendRaw({
			type: "settled",
			taskId: "sub:a.jsonl",
			carrier: "subagent",
			status: "completed",
			outputBytes: 0,
		});
		assert.deepEqual(readSubagentRunningRows(sessionFile), []);
	} finally {
		tmp.cleanup();
	}
});

test("readSubagentRunningRows: 半行坏 JSON 跳过不炸", () => {
	const tmp = makeTmpDir();
	try {
		const sessionFile = join(tmp.dir, "s2.jsonl");
		const ledger = new TaskLedger(ledgerPathForSession(sessionFile));
		ledger.appendRaw({
			type: "started",
			taskId: "sub:b.jsonl",
			carrier: "subagent",
			command: "",
			cwd: "",
			shell: "",
			startedAt: 7,
			outputPath: "",
			childId: "sub-3",
		});
		// 追加半行（模拟崩溃残留）
		const path = ledgerPathForSession(sessionFile);
		writeFileSync(path, readFileSync(path, "utf8") + '{"type":"start","task');
		const rows = readSubagentRunningRows(sessionFile);
		assert.equal(rows.length, 1);
		assert.equal(rows[0].childId, "sub-3");
	} finally {
		tmp.cleanup();
	}
});

// ---------------------------------------------------------------------------
// before_agent_start 接线
// ---------------------------------------------------------------------------

function mountHooks(): Map<string, (...args: unknown[]) => unknown> {
	const hooks = new Map<string, (...args: unknown[]) => unknown>();
	pfTaskrunner({
		registerTool: () => {},
		on: (event: string, handler: (...args: unknown[]) => unknown) => {
			hooks.set(event, handler);
		},
		registerCommand: () => {},
		sendMessage: () => {},
		appendEntry: () => {},
	} as never);
	return hooks;
}

test("before_agent_start: 节恒写非空文本；空态 (none)；registry 行与台账行都可见", async () => {
	const tmp = makeTmpDir();
	try {
		const hooks = mountHooks();
		const handler = hooks.get("before_agent_start");
		assert.ok(handler, "before_agent_start 钩子必须注册");

		const sessionFile = join(tmp.dir, "w.jsonl");
		new TaskLedger(ledgerPathForSession(sessionFile)).appendRaw({
			type: "started",
			taskId: "sub:w.jsonl",
			carrier: "subagent",
			command: "",
			cwd: "",
			shell: "",
			startedAt: startAtOf(2026, 12, 8, 8, 59),
			outputPath: "",
			childId: "sub-2",
			label: "调研",
			profile: "report.rs 变更影响面",
		});

		const sections: Record<string, string> = {};
		const ctx = { sessionManager: { sessionFile } };
		handler({ type: "before_agent_start", systemPromptOptions: { sections } }, ctx);

		const text = sections[RUNNING_TASKS_SECTION_KEY];
		assert.ok(text, "节必须存在（pi 丢弃空串节，恒写非空文本）");
		assert.ok(text.includes("  <subagent>"), "台账 subagent 行入节");
		assert.ok(text.includes("sub-2 12-08 08:59 [调研] report.rs 变更影响面"));

		// registry 行（shell）也入节——诊断缝直接 create（不 spawn 真进程）
		taskrunnerDiagnostics.runner.registry.create({
			taskId: "task_wire1-aaaa",
			command: "cargo build --release",
			cwd: "",
			shell: "bash",
			startedAt: startAtOf(2026, 12, 8, 8, 57),
			outputPath: "",
		});
		const sections2: Record<string, string> = {};
		handler({ type: "before_agent_start", systemPromptOptions: { sections: sections2 } }, ctx);
		const text2 = sections2[RUNNING_TASKS_SECTION_KEY];
		assert.ok(text2.includes("task_wire1-aaaa 12-08 08:57 cargo build --release"));
		assert.ok(text2.indexOf("  <bash>") < text2.indexOf("  <subagent>"), "bash 组在前（startedAt 升序由组内排序保证，组间固定 bash→subagent）");

		// 同快照恒同输出（零 churn）
		const sections3: Record<string, string> = {};
		handler({ type: "before_agent_start", systemPromptOptions: { sections: sections3 } }, ctx);
		assert.equal(sections3[RUNNING_TASKS_SECTION_KEY], text2);
	} finally {
		tmp.cleanup();
	}
});

test("before_agent_start: 无会话文件时空态；求值抛错不阻塞轮启动", () => {
	const hooks = mountHooks();
	const handler = hooks.get("before_agent_start")!;
	const sections: Record<string, string> = {};
	const ctx = { sessionManager: {} };
	handler({ type: "before_agent_start", systemPromptOptions: { sections } }, ctx);
	assert.equal(sections[RUNNING_TASKS_SECTION_KEY], "(none)");

	// sessionManager 缺失/异常 → ctx.sessionManager.sessionFile 取值抛错也只 fail-soft
	const broken: Record<string, string> = {};
	handler(
		{ type: "before_agent_start", systemPromptOptions: { sections: broken } },
		{ get sessionManager(): never { throw new Error("boom"); } } as never,
	);
	assert.equal(broken[RUNNING_TASKS_SECTION_KEY], undefined);
});

test("evalRunningTasksSection: bash + 台账 subagent 混合投影", () => {
	const tmp = makeTmpDir();
	try {
		const sessionFile = join(tmp.dir, "e.jsonl");
		new TaskLedger(ledgerPathForSession(sessionFile)).appendRaw({
			type: "started",
			taskId: "sub:e.jsonl",
			carrier: "subagent",
			command: "",
			cwd: "",
			shell: "",
			startedAt: startAtOf(2026, 12, 8, 9, 10),
			outputPath: "",
			childId: "sub-5",
		});
		const out = evalRunningTasksSection(
			[shellRow("task_eval-1", startAtOf(2026, 12, 8, 9, 0), "python capture.py --pages 200")],
			sessionFile,
		);
		assert.ok(out.includes("task_eval-1 12-08 09:00 python capture.py --pages 200"));
		assert.ok(out.includes("sub-5 12-08 09:10 subagent"));
	} finally {
		tmp.cleanup();
	}
});
