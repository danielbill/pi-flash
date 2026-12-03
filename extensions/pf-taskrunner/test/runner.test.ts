import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { TaskRunner } from "../src/runner.ts";
import { isTerminalStatus } from "../src/types.ts";
import { makeTmpDir, nodeDelayedEcho, nodeEcho, nodeFail, waitFor } from "./helpers.ts";

function runnerFor(dir: string): TaskRunner {
	const runner = new TaskRunner();
	runner.ensureSession(join(dir, "sess.jsonl"));
	return runner;
}

test("start 立即返回 running，exit 后自动结算为 completed 并落台账", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const snap = runner.start({ command: nodeEcho("done"), cwd: dir });
		assert.equal(snap.status, "running", "run_async 必须立即返回，不等命令结束");
		assert.ok(snap.pid && snap.pid > 0);
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		});
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "completed");
		assert.equal(done?.exitCode, 0);
		assert.ok((done?.durationMs ?? -1) >= 0, "durationMs 由单调钟结算一次");
		assert.ok((done?.outputBytes ?? 0) > 0);
		assert.equal(done?.notified, true, "结算后 claim 通知位");

		const replayed = runner.ledger?.replay() ?? [];
		assert.equal(replayed.length, 1);
		assert.equal(replayed[0]?.status, "completed");
		assert.equal(runner.childCount, 0, "结算后不再跟踪子进程");
	} finally {
		cleanup();
	}
});

test("非零退出 → failed，退出码与 stderr 都进台账/输出", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const snap = runner.start({ command: nodeFail("nope"), cwd: dir });
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		});
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "failed");
		assert.equal(done?.exitCode, 3);
		assert.ok(done?.outputPath && readFileSync(done.outputPath, "utf8").includes("nope"));
	} finally {
		cleanup();
	}
});

test("stop 先标终态再杀：状态立即为 stopped，且不会被子进程自然退出改写", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const snap = runner.start({ command: nodeDelayedEcho("slow", 30_000), cwd: dir });
		assert.equal(runner.get(snap.taskId)?.status, "running");
		const stopped = runner.stop(snap.taskId);
		assert.equal(stopped.status, "stopped");
		await new Promise((resolve) => setTimeout(resolve, 300));
		assert.equal(runner.get(snap.taskId)?.status, "stopped");
		assert.equal(runner.childCount, 0);
		// 幂等：再 stop 一次不抛
		assert.equal(runner.stop(snap.taskId).status, "stopped");
	} finally {
		cleanup();
	}
});

test("timeoutMs 到点 → killed（先结算再 kill，杀死意图写进状态）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const snap = runner.start({ command: nodeDelayedEcho("late", 30_000), cwd: dir, timeoutMs: 150 });
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		assert.equal(runner.get(snap.taskId)?.status, "killed");
	} finally {
		cleanup();
	}
});

test("stopAll 杀掉所有运行中任务（正常退出档：退出全杀）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const a = runner.start({ command: nodeDelayedEcho("a", 30_000), cwd: dir });
		const b = runner.start({ command: nodeDelayedEcho("b", 30_000), cwd: dir });
		assert.equal(runner.registry.runningCount(), 2);
		assert.equal(runner.stopAll(), 2);
		assert.equal(runner.registry.runningCount(), 0);
		assert.equal(runner.get(a.taskId)?.status, "stopped");
		assert.equal(runner.get(b.taskId)?.status, "stopped");
	} finally {
		cleanup();
	}
});

test("新进程重放台账：历史终态回到 registry，运行的保持 running 待 PF 裁决", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const first = runnerFor(dir);
		const snap = first.start({ command: nodeEcho("x"), cwd: dir });
		await waitFor(() => {
			const now = first.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		});

		// 手工造一条「上一进程遗留 running」的 started 行
		first.ledger?.appendStarted({
			taskId: "task_orphan",
			carrier: "shell",
			status: "running",
			command: "sleep 999",
			cwd: dir,
			shell: "bash",
			pid: 999_999,
			startedAt: Date.now(),
			outputPath: join(dir, "orphan.out"),
			outputBytes: 0,
			notified: false,
		});

		const second = new TaskRunner();
		second.ensureSession(join(dir, "sess.jsonl"));
		assert.equal(second.get(snap.taskId)?.status, "completed", "历史终态从台账重建");
		assert.equal(second.get("task_orphan")?.status, "running", "遗留 running 不自己判 lost");
		assert.equal(second.registry.size, 2);
	} finally {
		cleanup();
	}
});

test("没有会话文件时拒绝启动（台账无处落 = 不能装作成功）", () => {
	const runner = new TaskRunner();
	assert.throws(() => runner.start({ command: "echo hi", cwd: process.cwd() }), /no pi session file/);
});

test("空命令拒绝", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		assert.throws(() => runner.start({ command: "   ", cwd: dir }), /command is required/);
	} finally {
		cleanup();
	}
});

test("未知 stop 抛错（工具层转 isError）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		assert.throws(() => runner.stop("nope"), /unknown taskId/);
	} finally {
		cleanup();
	}
});

test("stall 看门狗：静默任务按窗叫 advisory（0B、指数退避），结算后不再叫（6bxp/ctkv/1ut0 兕底）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const notices: Array<{ taskId: string; stalledMs: number; outputBytes: number; notifies: number }> = [];
		const runner = new TaskRunner({
			stallMs: 200,
			stallBackoff: 2,
			onStall: (n) => notices.push({ taskId: n.taskId, stalledMs: n.stalledMs, outputBytes: n.outputBytes, notifies: n.notifies }),
		});
		runner.ensureSession(join(dir, "sess.jsonl"));
		// 永不产出（20s 后才 echo，早于 tick 看到字节）：0B 静默形态
		const snap = runner.start({ command: nodeDelayedEcho("slow", 20_000), cwd: dir });
		await waitFor(() => notices.length >= 2, 12_000, 50);
		assert.equal(notices[0]?.taskId, snap.taskId);
		assert.equal(notices[0]?.outputBytes, 0, "0B 静默：块缓冲/编译中的不可辨形态");
		assert.equal(notices[0]?.notifies, 0);
		assert.ok((notices[0]?.stalledMs ?? 0) >= 200, "stalledMs 从启动起算且过窗");
		assert.equal(notices[1]?.notifies, 1, "第二条是退避后的下一扇");
		assert.ok((notices[1]?.stalledMs ?? 0) > (notices[0]?.stalledMs ?? 0), "静默时长单调变长");

		runner.stop(snap.taskId); // 终态 → 看门狗退役
		const after = notices.length;
		await new Promise((resolve) => setTimeout(resolve, 2_600)); // 跨一个完整 tick 周期
		assert.equal(notices.length, after, "终态后不再叫");
	} finally {
		cleanup();
	}
});

test("持续产出的任务永不触发 stall（增长即重置）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		let fires = 0;
		const runner = new TaskRunner({ stallMs: 200, stallBackoff: 2, onStall: () => (fires += 1) });
		runner.ensureSession(join(dir, "sess.jsonl"));
		// 每 150ms 产出一行：持续增长形态（helpers 无此件，node 表达式 bash/cmd 同跑）
		const snap = runner.start({ command: `node -e "setInterval(() => console.log('tick'), 150)"`, cwd: dir });
		await new Promise((resolve) => setTimeout(resolve, 4_600)); // 跨 ≥2 个 tick，全部应判「有增长」
		assert.equal(fires, 0, "有产出就不打扰");
		runner.stop(snap.taskId);
		assert.ok(runner.get(snap.taskId));
	} finally {
		cleanup();
	}
});
