import assert from "node:assert/strict";
import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { TaskLedger, type LedgerRow } from "../src/ledger.ts";
import { TaskRegistry } from "../src/registry.ts";
import { isTerminalStatus, type TaskSnapshot } from "../src/types.ts";
import { makeTmpDir } from "./helpers.ts";

function snapOf(registry: TaskRegistry, taskId: string): TaskSnapshot {
	const existing = registry.get(taskId);
	if (existing) return existing;
	return registry.create({
		taskId,
		command: `echo ${taskId}`,
		cwd: "/tmp",
		shell: "/bin/bash",
		startedAt: 1000,
		outputPath: `/tmp/${taskId}.out`,
	});
}

function rowsOf(file: string): LedgerRow[] {
	return readFileSync(file, "utf8")
		.split(/\r?\n/)
		.filter(Boolean)
		.map((line) => JSON.parse(line) as LedgerRow);
}

test("started → replay 恢复 running 快照（命令/pid/输出路径都在）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "s.tasks.jsonl");
		const ledger = new TaskLedger(file);
		const registry = new TaskRegistry();
		const snap = registry.create({
			taskId: "task_1",
			command: "cargo build",
			description: "build",
			cwd: "D:/x",
			shell: "/bin/bash",
			pid: 4242,
			startedAt: 1000,
			outputPath: join(dir, "task_1.out"),
		});
		ledger.appendStarted(snap);
		const replayed = new TaskLedger(file).replay();
		assert.equal(replayed.length, 1);
		assert.equal(replayed[0]?.status, "running");
		assert.equal(replayed[0]?.command, "cargo build");
		assert.equal(replayed[0]?.pid, 4242);
		assert.equal(replayed[0]?.description, "build");
	} finally {
		cleanup();
	}
});

test("updated 双重节流：同签名不发、间隔未到不发、force 强制、签名变了才发", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "s.tasks.jsonl");
		let now = 10_000;
		const ledger = new TaskLedger(file, { now: () => now, minUpdatedIntervalMs: 2000 });
		const registry = new TaskRegistry();
		const snap = snapOf(registry, "task_1");
		ledger.appendStarted(snap);

		registry.touchOutput("task_1", 100);
		assert.equal(ledger.appendUpdated(snap), true, "首个 updated 必须落");
		assert.equal(ledger.appendUpdated(snap), false, "同签名 + 同间隔内 → 不发");

		now += 5000;
		assert.equal(ledger.appendUpdated(snap), false, "签名没变，过了间隔也不发");
		registry.touchOutput("task_1", 200);
		assert.equal(ledger.appendUpdated(snap), true, "签名变了且过间隔 → 发");

		assert.equal(ledger.appendUpdated(snap, { force: true }), true, "force 无视节流");
		registry.settle("task_1", { status: "completed" });
		assert.equal(ledger.appendUpdated(snap), false, "终态后不再写 updated");
	} finally {
		cleanup();
	}
});

test("settled 收口：replay 得到终态与结算字段，且 updated 不会把终态拉回 running", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "s.tasks.jsonl");
		const ledger = new TaskLedger(file);
		const registry = new TaskRegistry();
		const snap = snapOf(registry, "task_1");
		ledger.appendStarted(snap);
		registry.touchOutput("task_1", 512);
		ledger.appendUpdated(snap, { force: true });
		registry.settle("task_1", { status: "failed", exitCode: 3, durationMs: 900, endedAt: 1900 });
		ledger.appendSettled(snap);

		const [row] = new TaskLedger(file).replay();
		assert.ok(row);
		assert.equal(row.status, "failed");
		assert.equal(row.exitCode, 3);
		assert.equal(row.durationMs, 900);
		assert.equal(row.outputBytes, 512);
		assert.equal(isTerminalStatus(row.status), true);
	} finally {
		cleanup();
	}
});

test("appendSettled 拒绝非终态（结算顺序护栏）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const ledger = new TaskLedger(join(dir, "s.tasks.jsonl"));
		const registry = new TaskRegistry();
		const snap = snapOf(registry, "task_1");
		assert.throws(() => ledger.appendSettled(snap), /terminal status/);
	} finally {
		cleanup();
	}
});

test("轮转按任务分组裁剪：保留最近 cap 组的完整行（started 不丢）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "s.tasks.jsonl");
		const ledger = new TaskLedger(file, { cap: 2 });
		for (let i = 1; i <= 4; i += 1) {
			const registry = new TaskRegistry();
			const snap = registry.create({
				taskId: `task_${i}`,
				command: `echo ${i}`,
				cwd: "/tmp",
				shell: "/bin/bash",
				startedAt: i * 1000,
				outputPath: `/tmp/task_${i}.out`,
			});
			ledger.appendStarted(snap);
			registry.settle(snap.taskId, { status: "completed" });
			ledger.appendSettled(snap);
		}
		const rows = rowsOf(file);
		const tasks = [...new Set(rows.map((r) => r.taskId))];
		assert.deepEqual(tasks.sort(), ["task_3", "task_4"], "只留最近 2 个任务组");
		for (const taskId of tasks) {
			assert.equal(
				rows.filter((r) => r.taskId === taskId && r.type === "started").length,
				1,
				`${taskId} 的 started 行必须跟着搬`,
			);
		}
	} finally {
		cleanup();
	}
});

test("坏行（崩溃写了半条 JSON）跳过，不影响其余行", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "s.tasks.jsonl");
		const ledger = new TaskLedger(file);
		const registry = new TaskRegistry();
		ledger.appendStarted(snapOf(registry, "task_1"));
		appendFileSync(file, '{"ts":1,"seq":99,"type":"started","taskId":"task_2"\n', "utf8");
		const replayed = new TaskLedger(file).replay();
		assert.deepEqual(replayed.map((s) => s.taskId), ["task_1"]);
	} finally {
		cleanup();
	}
});

test("seq 跨实例续号：新进程接着旧文件往后写", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const file = join(dir, "s.tasks.jsonl");
		const first = new TaskLedger(file);
		first.appendStarted(snapOf(new TaskRegistry(), "task_1"));
		const second = new TaskLedger(file);
		second.appendStarted(snapOf(new TaskRegistry(), "task_2"));
		const seqs = rowsOf(file).map((r) => r.seq);
		assert.deepEqual(seqs, [1, 2]);
	} finally {
		cleanup();
	}
});
