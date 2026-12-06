/**
 * 子代理行共用一张台账（095-1 决策 #22）：写手行为、replay 保 carrier、
 * runner 只恢复 shell 行。
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { TaskLedger, type LedgerRow } from "../src/ledger.ts";
import { TaskRunner } from "../src/runner.ts";
import { makeTmpDir } from "./helpers.ts";

function rowsOf(file: string): LedgerRow[] {
	return readFileSync(file, "utf8")
		.split(/\r?\n/)
		.filter(Boolean)
		.map((line) => JSON.parse(line) as LedgerRow);
}

const subStarted = (taskId = "sub:c1.jsonl"): Parameters<TaskLedger["appendRaw"]>[0] => ({
	type: "started",
	taskId,
	carrier: "subagent",
	command: "",
	cwd: "",
	shell: "",
	pid: 4321,
	startedAt: 1000,
	outputPath: "",
	childId: "sub-1",
	childSessionFile: "/s/c1.jsonl",
	label: "调研",
	depth: 1,
});

const subSettled = (taskId = "sub:c1.jsonl", status = "completed"): Parameters<TaskLedger["appendRaw"]>[0] => ({
	type: "settled",
	taskId,
	carrier: "subagent",
	status: status as "completed",
	stopReason: "completed",
	durationMs: 4200,
	outputBytes: 0,
});

test("subagent started 行：appendRaw 落行，字段原样、seq 续号", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "p.tasks.jsonl");
		const ledger = new TaskLedger(file);
		// 先落一条 shell 行再落子代理行：seq 必须连续不断号
		ledger.appendStarted({
			taskId: "task_a",
			carrier: "shell",
			status: "running",
			command: "cargo build",
			cwd: "D:/x",
			shell: "/bin/bash",
			startedAt: 900,
			outputPath: "/s/task_a.out",
			outputBytes: 0,
			notified: false,
		});
		ledger.appendRaw(subStarted());
		const rows = rowsOf(file);
		assert.equal(rows.length, 2);
		const sub = rows[1] as Extract<LedgerRow, { type: "started" }>;
		assert.equal(sub.carrier, "subagent");
		assert.equal(sub.childId, "sub-1");
		assert.equal(sub.childSessionFile, "/s/c1.jsonl");
		assert.equal(sub.seq, 2);
	} finally {
		cleanup();
	}
});

test("replay：混合流水里子代理快照保 carrier=subagent", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "p.tasks.jsonl");
		const ledger = new TaskLedger(file);
		ledger.appendRaw(subStarted());
		const replayed = new TaskLedger(file).replay();
		assert.equal(replayed.length, 1);
		assert.equal(replayed[0]?.carrier, "subagent");
	} finally {
		cleanup();
	}
});

test("轮转剪掉 started 后的孤立 settled 行：最小史实仍标 carrier=subagent", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "p.tasks.jsonl");
		const ledger = new TaskLedger(file);
		ledger.appendRaw(subSettled()); // 没有 started（rotate 后的形态）
		const replayed = new TaskLedger(file).replay();
		assert.equal(replayed.length, 1);
		assert.equal(replayed[0]?.carrier, "subagent");
		assert.equal(replayed[0]?.status, "completed");
	} finally {
		cleanup();
	}
});

test("rotate：running 的子代理组恒保留，settled 的子代理组按 cap 裁剪", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "p.tasks.jsonl");
		const ledger = new TaskLedger(file, { cap: 1 });
		// 组1：已 settled 的子代理（最老，可裁）
		ledger.appendRaw(subStarted("sub:old.jsonl"));
		ledger.appendRaw(subSettled("sub:old.jsonl"));
		// 组2：settled 的 shell（次老）
		ledger.appendStarted({
			taskId: "task_b",
			carrier: "shell",
			status: "running",
			command: "echo hi",
			cwd: "D:/x",
			shell: "/bin/bash",
			startedAt: 1100,
			outputPath: "/s/task_b.out",
			outputBytes: 0,
			notified: false,
		});
		ledger.appendSettled({
			taskId: "task_b",
			carrier: "shell",
			status: "completed",
			command: "echo hi",
			cwd: "D:/x",
			shell: "/bin/bash",
			startedAt: 1100,
			outputPath: "/s/task_b.out",
			outputBytes: 0,
			notified: false,
		});
		// 组3：running 的子代理（未终态，恒保留）
		ledger.appendRaw(subStarted("sub:live.jsonl"));
		ledger.rotate();
		const ids = rowsOf(file).map((r) => r.taskId);
		assert.equal(ids.includes("sub:live.jsonl"), true, "running 子代理组必须保留");
		assert.equal(ids.includes("task_b"), true, "最近 settled 组保留");
		assert.equal(ids.includes("sub:old.jsonl"), false, "最老 settled 子代理组被裁");
	} finally {
		cleanup();
	}
});

test("runner.ensureSession 只把 shell 行恢复进 registry（子代理行不进 query_async_bash_task）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const session = join(dir, "p.jsonl");
		const file = join(dir, "p.tasks.jsonl");
		const ledger = new TaskLedger(file);
		ledger.appendStarted({
			taskId: "task_a",
			carrier: "shell",
			status: "running",
			command: "cargo build",
			cwd: "D:/x",
			shell: "/bin/bash",
			startedAt: 900,
			outputPath: "/s/task_a.out",
			outputBytes: 0,
			notified: false,
		});
		ledger.appendRaw(subStarted());
		const runner = new TaskRunner();
		runner.ensureSession(session);
		assert.equal(runner.registry.size, 1, "只有 shell 行进 registry");
		assert.equal(runner.registry.get("task_a")?.command, "cargo build");
		assert.equal(runner.registry.get("sub:c1.jsonl"), undefined);
	} finally {
		cleanup();
	}
});
