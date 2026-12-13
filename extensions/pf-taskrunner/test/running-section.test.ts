/**
 * running-section 单测（095-2 T1；2026-12-12 同步消息频道契约）——钉死四件事：
 * 1. 渲染纯函数：空态 / 组结构 / 排序 / 截断 / 兜底 / 同输入恒同输出（零 churn）；
 * 2. 台账折叠：started/settled/resume 语义，shell 行与 updated 行忽略；
 * 3. stat 门控投影：未变化走缓存（同对象）、台账变化后重读；
 * 4. before_agent_start 接线（消息频道，变更驱动 + plan mode 同款 keep-latest）：
 *    首见/集合变化注入、同快照静默、**开局即空静默**、**非空→空时轮首兜底发
 *    content 空壳**（面板清除信号；模型侧 context 钩子滤掉——清空不注入
 *    模型）、求值抛错 fail-soft；context 钩子只留最后一条快照；
 * 5. 转录在册快照（lastSnapshotInBranch）：哨兵跨进程存续的播种源。
 */

import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { test } from "node:test";

import { join } from "node:path";

import pfTaskrunner, { taskrunnerDiagnostics } from "../src/index.ts";
import { TaskLedger } from "../src/ledger.ts";
import { ledgerPathForSession } from "../src/paths.ts";
import {
	secsOf,
	clipSummary,
	evalRunningTasksSection,
	foldSubagentRows,
	lastSnapshotInBranch,
	readSubagentRunningRows,
	renderRunningTasks,
	RUNNING_TASKS_CUSTOM_TYPE,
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

/** 渲染基准时刻：所有 `render*` 的 `now` 都显式传入（纯函数不读时钟）。 */
const NOW = startAtOf(2026, 12, 8, 9, 10);

// ---------------------------------------------------------------------------
// 渲染纯函数
// ---------------------------------------------------------------------------

test("renderRunningTasks: 空态恒 (none)（注入侧永不为空——外层返回 null，见下）", () => {
	assert.equal(renderRunningTasks([], [], NOW), "(none)");
});

test("renderRunningTasks: bash 组升序、全 taskId、单空格分隔、已跑时钟前缀", () => {
	const late = shellRow("task_eeeeffff-1111-2222-3333-444455556666", startAtOf(2026, 12, 8, 9, 3), "python capture.py");
	const early = shellRow("task_aaaabbbb-1111-2222-3333-444455556666", startAtOf(2026, 12, 8, 8, 57), "cargo build --release");
	const out = renderRunningTasks([late, early], [], NOW);
	const lines = out.split("\n");
	assert.deepEqual(lines, [
		"  <bash>",
		`    task_aaaabbbb-1111-2222-3333-444455556666 [780s] cargo build --release`,
		`    task_eeeeffff-1111-2222-3333-444455556666 [420s] python capture.py`,
		"  </bash>",
	]);
});

test("secsOf: 取整到秒；负数归 0（时钟回拨不泄漏）", () => {
	assert.equal(secsOf(0), 0);
	assert.equal(secsOf(19_000), 19);
	assert.equal(secsOf(19_999), 19);
	assert.equal(secsOf(152_000), 152);
	assert.equal(secsOf(3_600_000), 3600);
	assert.equal(secsOf(-5_000), 0);
});

test("行首时钟：`[已跑/cap]` 秒数同单位；未声明 timeout 时只有 `[已跑s]`", () => {
	// 会话 01a26f10 原景：19s 前刚派，cap 2m —— 这对数字直接告诉模型“才刚开始，别重派”
	const base = NOW - 19_000;
	const explicit = { ...shellRow("task_cap", base, "bash scripts/check_arch.sh"), timeoutMs: 120_000 };
	assert.equal(renderRunningTasks([explicit], [], NOW).split("\n")[1], "    task_cap [19/120s] bash scripts/check_arch.sh");
	// 接近撞 cap：一眼看出快被杀（不需要模型自己做除法）
	const near = { ...shellRow("task_near", NOW - 105_000, "cargo build"), timeoutMs: 120_000 };
	assert.equal(renderRunningTasks([near], [], NOW).split("\n")[1], "    task_near [105/120s] cargo build");
	// 走默认锅盖（未报 timeout）：不写 /cap
	const noCap = renderRunningTasks([shellRow("task_nocap", base, "cargo build")], [], NOW).split("\n")[1];
	assert.equal(noCap, "    task_nocap [19s] cargo build");
	// 自动延长后（capMs > timeoutMs）：分母换成硬顶，不能出现「已跑 > 分母」的怪相
	const extended = {
		...shellRow("task_ext", NOW - 127_000, "bash scripts/check_arch.sh"),
		timeoutMs: 120_000,
		capMs: 600_000,
	};
	assert.equal(renderRunningTasks([extended], [], NOW).split("\n")[1], "    task_ext [127/600s] bash scripts/check_arch.sh");
});

test("同一时刻多次渲染 → 逐字节相同（时钟由调用方传入，纯函数）", () => {
	const row = { ...shellRow("task_same", NOW - 61_000, "cargo build --release"), timeoutMs: 600_000 };
	assert.equal(renderRunningTasks([row], [], NOW), renderRunningTasks([row], [], NOW));
	// 时钡走一秒就变（这是“精确已跑”的本来目的，不是回归）
	assert.notEqual(renderRunningTasks([row], [], NOW), renderRunningTasks([row], [], NOW + 1_000));
});

test("renderRunningTasks: subagent 组 [label] profile；混合时 bash 在前", () => {
	const out = renderRunningTasks(
		[shellRow("task_mix1", startAtOf(2026, 12, 8, 9, 0), "cargo test")],
		[{ taskId: "sub:sub-2.jsonl", childId: "sub-2", label: "调研", profile: "report.rs 变更影响面", startedAt: startAtOf(2026, 12, 8, 8, 59) }],
		NOW,
	);
	const lines = out.split("\n");
	assert.equal(lines[0], "  <bash>");
	assert.equal(lines[2], "  </bash>");
	assert.equal(lines[3], "  <subagent>");
	assert.equal(lines[4], "    sub-2 [调研] report.rs 变更影响面");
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
	], NOW);
	const lines = out.split("\n");
	assert.equal(lines[0], "  <subagent>");
	// 四条 fallback 各自成行（同 startedAt 稳定排序保输入序），按成员断言
	assert.ok(lines.includes("    sub-9 subagent"));
	assert.ok(lines.includes("    sub:a.jsonl [L1] P1"));
	assert.ok(lines.includes("    sub:b.jsonl P2"));
	assert.ok(lines.includes("    sub:c.jsonl subagent"));
	assert.equal(lines.length, 6);
});

test("renderRunningTasks: 空组整体省略——只有 subagent 时不出现 <bash>", () => {
	const out = renderRunningTasks([], [{ taskId: "sub:x.jsonl", childId: "sub-1", startedAt: 1 }], NOW);
	assert.ok(out.includes("  <subagent>"));
	assert.ok(!out.includes("bash"));
});

test("renderRunningTasks: 摘要截 50 字（超长取前 47 + …）与单行化", () => {
	const long = "x".repeat(60);
	assert.equal(clipSummary(long), "x".repeat(47) + "…");
	assert.equal(clipSummary("a\n\tb   c"), "a b c");
	const out = renderRunningTasks([shellRow("task_t", 1, long)], [], 10_000_000);
	assert.ok(out.includes(`${"x".repeat(47)}…`));
});

test("renderRunningTasks: 同输入恒同输出（零 patch 幂等的前提）", () => {
	const subs: Parameters<typeof renderRunningTasks>[1] = [
		{ taskId: "sub:x.jsonl", childId: "sub-1", label: "L", startedAt: 5 },
	];
	const shells = [shellRow("task_t", 2, "cmd")];
	assert.equal(renderRunningTasks(shells, subs, NOW), renderRunningTasks(shells, subs, NOW));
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

interface InjectedMessage {
	message: { customType: string; display: boolean; content: string };
}

test("before_agent_start: 变更驱动消息——开局空不注入、首见注入、同快照静默、清空后轮首发空壳", async () => {
	const tmp = makeTmpDir();
	try {
		const hooks = mountHooks();
		const handler = hooks.get("before_agent_start");
		assert.ok(handler, "before_agent_start 钩子必须注册");

		const sessionFile = join(tmp.dir, "w.jsonl");
		const ctx = { sessionManager: { sessionFile } };
		const call = (): InjectedMessage | undefined =>
			handler({ type: "before_agent_start" }, ctx) as InjectedMessage | undefined;

		// 开局即空（无台账无 registry）：不注入（模型无需知道「没有任务」）
		assert.equal(call(), undefined);

		// 台账 subagent 行出现 → 注入；display:false、customType 对、外壳自包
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
		const first = call();
		assert.ok(first?.message, "集合非空首见必须注入");
		assert.equal(first.message.customType, RUNNING_TASKS_CUSTOM_TYPE);
		assert.equal(first.message.display, false);
		assert.ok(first.message.content.startsWith("<running_tasks>\n  <subagent>"));
		assert.ok(first.message.content.includes("sub-2 [调研] report.rs 变更影响面"));

		// 同快照重复 → 静默（零消息零持久化）
		assert.equal(call(), undefined);

		// registry 行（shell）加入 → 内容变化 → 注入；bash 组在前——诊断缝直接
		// create（不 spawn 真进程）
		taskrunnerDiagnostics.runner.registry.create({
			taskId: "task_wire1-aaaa",
			command: "cargo build --release",
			cwd: "",
			shell: "bash",
			startedAt: startAtOf(2026, 12, 8, 8, 57),
			outputPath: "",
		});
		const second = call();
		assert.ok(second?.message.content.includes("task_wire1-aaaa"));
		assert.ok(second!.message.content.includes("cargo build --release"));
		assert.ok(
			second!.message.content.indexOf("  <bash>") < second!.message.content.indexOf("  <subagent>"),
			"bash 组在前（组间固定 bash→subagent）",
		);
		assert.equal(call(), undefined);

		// 非空 → 空（两任务都收尾，且没有任何变化点通知——本用例不走
		// session_start，pushRunningTasks 从未触发）：轮首兜底发空壳撤下在册
		// 快照（2026-12-13 修「清空静默」：那正是面板条目滞留的根因——
		// 在册快照没人撤；空壳由 context 钩子滤掉，不进模型）。
		taskrunnerDiagnostics.runner.stop("task_wire1-aaaa");
		new TaskLedger(ledgerPathForSession(sessionFile)).appendRaw({
			type: "settled",
			taskId: "sub:w.jsonl",
			carrier: "subagent",
			status: "completed",
			outputBytes: 0,
		});
		const clear = call();
		assert.ok(clear?.message, "在册有快照而实况已空：轮首发空壳清除信号");
		assert.equal(clear.message.customType, RUNNING_TASKS_CUSTOM_TYPE);
		assert.equal(clear.message.display, false);
		assert.equal(clear.message.content, "", "空壳不带 xml tag（清空不注入模型）");
		// 在册已清：此后轮首静默
		assert.equal(call(), undefined, "撤下后轮首静默");
		assert.equal(call(), undefined);
	} finally {
		tmp.cleanup();
	}
});

test("context 钩子: keep-latest——多条 pf-running-tasks 只留最后一条，无则原样透传", async () => {
	const hooks = mountHooks();
	const handler = hooks.get("context");
	assert.ok(handler, "context 钩子必须注册（keep-latest）");
	const rt = RUNNING_TASKS_CUSTOM_TYPE;
	const mk = (i: number, role: string, ct?: string) => ({
		role,
		...(ct ? { customType: ct } : {}),
		content: `m${i}`,
	});
	const msgs = [
		mk(0, "system"),
		mk(1, "custom", rt),
		mk(2, "user"),
		mk(3, "custom", rt),
		mk(4, "custom", "pf-plan-context"),
		mk(5, "custom", rt),
	];
	const out = (await (
		handler as (e: unknown) => Promise<{ messages: unknown[] } | undefined>
	)({ messages: msgs }))!;
	assert.deepEqual(
		out.messages.filter((m: { customType?: string }) => m.customType === rt).length,
		1,
		"只剩最后一条 pf-running-tasks",
	);
	assert.deepEqual(out.messages[3], msgs[5], "留下的是最后一条");
	assert.equal(out.messages.length, 4);
	// 空壳（content 空串）= 面板清除信号，不进模型上下文：滤除后
	// keep-latest 只留最后一条非空。
	const hollow = await (
		handler as (e: unknown) => Promise<{ messages: unknown[] } | undefined>
	)({
		messages: [
			mk(0, "user"),
			{ role: "custom", customType: rt, content: "<tasks>a</tasks>" },
			{ role: "custom", customType: rt, content: "" },
		],
	});
	assert.deepEqual(
		hollow!.messages.filter((m: { customType?: string }) => m.customType === rt).length,
		1,
		"空壳滤除，只留最后一条非空",
	);
	assert.deepEqual(hollow!.messages[1], { role: "custom", customType: rt, content: "<tasks>a</tasks>" });
	// 只剩空壳（无非空快照）：全部滤除，返回空壳后的表（无 running 条目）
	const onlyHollow = await (
		handler as (e: unknown) => Promise<{ messages: unknown[] } | undefined>
	)({ messages: [mk(0, "user"), { role: "custom", customType: rt, content: "" }] });
	assert.deepEqual(onlyHollow!.messages.length, 1, "空壳全滤，仅剩非 running 条目");
	// 无 pf-running-tasks：原样透传（undefined = 不改）
	assert.equal(
		await (handler as (e: unknown) => Promise<unknown>)({
			messages: [mk(0, "user"), mk(1, "assistant")],
		}),
		undefined,
	);
});

test("before_agent_start: 无会话文件开局空态不注入；求值抛错不阻塞轮启动", () => {
	const hooks = mountHooks();
	const handler = hooks.get("before_agent_start")!;
	const ctx = { sessionManager: {} };
	// 开局即空：不注入（消息频道语义；旧节恒写 (none) 已废）
	assert.equal(handler({ type: "before_agent_start" }, ctx), undefined);

	// sessionManager 缺失/异常 → 取值抛错也只 fail-soft（本轮无消息，下轮重试）
	assert.equal(
		handler(
			{ type: "before_agent_start" },
			{ get sessionManager(): never { throw new Error("boom"); } } as never,
		),
		undefined,
	);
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
			NOW,
		);
		assert.ok(out.includes("task_eval-1 [600s] python capture.py --pages 200"));
		assert.ok(out.includes("sub-5 subagent"));
	} finally {
		tmp.cleanup();
	}
});

// ---------------------------------------------------------------------------
// 转录在册快照（哨兵播种）
// ---------------------------------------------------------------------------

const snap = (content: unknown) => ({ type: "custom_message", customType: RUNNING_TASKS_CUSTOM_TYPE, content });

test("lastSnapshotInBranch: 取 leaf 链上最后一条 pf-running-tasks；无 / 空壳 → null", () => {
	assert.equal(lastSnapshotInBranch([]), null);
	assert.equal(
		lastSnapshotInBranch([{ type: "message", message: { role: "user" } }, { type: "custom_message", customType: "pf-plan-context", content: "plan" }]),
		null,
		"其他类型 / 普通消息不算",
	);
	assert.equal(lastSnapshotInBranch([snap("<tasks>a</tasks>"), { type: "message", message: { role: "assistant" } }]), "<tasks>a</tasks>");
	assert.equal(lastSnapshotInBranch([snap("<tasks>a</tasks>"), snap("<tasks>b</tasks>")]), "<tasks>b</tasks>", "最后一条");
	// 最后一条是空壳 = 已清：null（重开不重复发清除信号）
	assert.equal(lastSnapshotInBranch([snap("<tasks>a</tasks>"), snap("")]), null);
	assert.equal(lastSnapshotInBranch([snap([{ type: "text", text: "" }])]), null, "块数组空正文同理");
	assert.equal(lastSnapshotInBranch([snap([{ type: "text", text: "<tasks>" }, { type: "text", text: "c</tasks>" }])]), "<tasks>c</tasks>", "块数组拼 text");
	// 坏条目不炸
	assert.equal(lastSnapshotInBranch([null, 42, snap("<tasks>x</tasks>")]), "<tasks>x</tasks>");
});
