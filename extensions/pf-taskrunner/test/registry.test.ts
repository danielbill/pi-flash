import assert from "node:assert/strict";
import { test } from "node:test";

import { TaskRegistry } from "../src/registry.ts";
import { isTerminalStatus } from "../src/types.ts";

function create(registry: TaskRegistry, taskId: string, startedAt = 1000) {
	return registry.create({
		taskId,
		command: "echo hi",
		cwd: "/tmp",
		shell: "/bin/bash",
		startedAt,
		outputPath: `/tmp/${taskId}.out`,
	});
}

test("create 落 running 快照，pid 可选", () => {
	const registry = new TaskRegistry();
	const snap = create(registry, "task_1");
	assert.equal(snap.status, "running");
	assert.equal(snap.carrier, "shell");
	assert.equal(snap.notified, false);
	assert.equal(registry.runningCount(), 1);
	assert.equal(registry.size, 1);
});

test("终态冻结：第一次 settle 生效，第二次不清值也不改状态", () => {
	const registry = new TaskRegistry();
	create(registry, "task_1");
	const first = registry.settle("task_1", { status: "completed", exitCode: 0, durationMs: 120, endedAt: 5000 });
	assert.equal(first.changed, true);
	assert.equal(first.snapshot?.status, "completed");
	assert.equal(first.snapshot?.exitCode, 0);

	const second = registry.settle("task_1", { status: "killed", exitCode: null, signal: "SIGKILL", durationMs: 999 });
	assert.equal(second.changed, false);
	assert.equal(second.snapshot?.status, "completed");
	assert.equal(second.snapshot?.exitCode, 0);
	assert.equal(second.snapshot?.signal, undefined);
	assert.equal(second.snapshot?.durationMs, 120);
});

test("未知 taskId 的 settle 是 no-op", () => {
	const registry = new TaskRegistry();
	const res = registry.settle("nope", { status: "failed" });
	assert.equal(res.changed, false);
	assert.equal(res.snapshot, undefined);
});

test("notified CAS：只有第一个 claim 成功，release 后可再 claim", () => {
	const registry = new TaskRegistry();
	create(registry, "task_1");
	assert.equal(registry.claimNotify("task_1"), true);
	assert.equal(registry.claimNotify("task_1"), false);
	registry.releaseNotify("task_1");
	assert.equal(registry.claimNotify("task_1"), true);
	assert.equal(registry.claimNotify("nope"), false);
});

test("touchOutput 只在运行中更新，终态后冻结", () => {
	const registry = new TaskRegistry();
	create(registry, "task_1");
	registry.touchOutput("task_1", 100);
	registry.touchOutput("task_1", 40); // 不回退
	assert.equal(registry.get("task_1")?.outputBytes, 100);
	registry.settle("task_1", { status: "completed" });
	registry.touchOutput("task_1", 500);
	assert.equal(registry.get("task_1")?.outputBytes, 100);
});

test("all 过滤：状态数组、includeTerminal、limit、倒序", () => {
	const registry = new TaskRegistry();
	create(registry, "task_1", 1000);
	create(registry, "task_2", 2000);
	create(registry, "task_3", 3000);
	registry.settle("task_2", { status: "failed" });

	assert.deepEqual(
		registry.all().map((t) => t.taskId),
		["task_3", "task_2", "task_1"],
	);
	assert.deepEqual(
		registry.all({ includeTerminal: false }).map((t) => t.taskId),
		["task_3", "task_1"],
	);
	assert.deepEqual(
		registry.all({ status: ["failed", "running"], limit: 2 }).map((t) => t.taskId),
		["task_3", "task_2"],
	);
});

test("六态判定：running 非终态，lost 是终态", () => {
	assert.equal(isTerminalStatus("running"), false);
	for (const status of ["completed", "failed", "cancelled", "killed", "stopped", "lost"] as const) {
		assert.equal(isTerminalStatus(status), true, status);
	}
});

test("restore 覆盖同 id 快照（台账重放路径）", () => {
	const registry = new TaskRegistry();
	create(registry, "task_1");
	registry.restore({
		taskId: "task_1",
		carrier: "shell",
		status: "completed",
		command: "echo hi",
		cwd: "/tmp",
		shell: "/bin/bash",
		startedAt: 1000,
		outputPath: "/tmp/task_1.out",
		outputBytes: 12,
		notified: false,
	});
	assert.equal(registry.get("task_1")?.status, "completed");
	assert.equal(registry.size, 1);
});
