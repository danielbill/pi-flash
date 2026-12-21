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

test("未传 timeoutMs → 默认硬上限兜底（pi-flash-6bxp：任务必然结算）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = new TaskRunner({ defaultTimeoutMs: 400 });
		runner.ensureSession(join(dir, "sess.jsonl"));
		const snap = runner.start({ command: nodeDelayedEcho("late", 30_000), cwd: dir });
		assert.equal(snap.status, "running");
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "killed", "显式传 150ms 的用例证明机制；这里证明未传时走默认值");
		assert.equal(done?.notified, true, "超时结算同样走通知链");
	} finally {
		cleanup();
	}
});

test("显式 timeoutMs 优先于默认值（传大值不被默认覆盖）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = new TaskRunner({ defaultTimeoutMs: 100 });
		runner.ensureSession(join(dir, "sess.jsonl"));
		const snap = runner.start({ command: nodeEcho("quick"), cwd: dir, timeoutMs: 60_000 });
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		assert.equal(runner.get(snap.taskId)?.status, "completed", "默认值 100ms 没有杀掉它——显式值优先");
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

		// 手工造两条「别人家 pi 进程遗留 running」的 started 行：一条带 owner（新版
		// 写手），一条不带（旧台账）。本进程重放时：带 owner 且不是自己 → lost 并补
		// settled 收口行；不带 owner → 保持 running 交给 PF 探活（向后兼容）。
		const now = Date.now();
		first.ledger?.appendStarted({
			taskId: "task_orphan",
			carrier: "shell",
			status: "running",
			command: "sleep 999",
			cwd: dir,
			shell: "bash",
			pid: 999_999,
			startedAt: now,
			outputPath: join(dir, "orphan.out"),
			owner: "424242:1",
			outputBytes: 0,
			notified: false,
		});
		first.ledger?.appendStarted({
			taskId: "task_legacy",
			carrier: "shell",
			status: "running",
			command: "sleep 999",
			cwd: dir,
			shell: "bash",
			pid: 999_998,
			startedAt: now,
			outputPath: join(dir, "legacy.out"),
			outputBytes: 0,
			notified: false,
		});

		const second = new TaskRunner();
		second.ensureSession(join(dir, "sess.jsonl"));
		assert.equal(second.get(snap.taskId)?.status, "completed", "历史终态从台账重建");
		assert.equal(second.get("task_orphan")?.status, "lost", "别人家进程的 running 行重放即 lost");
		assert.equal(second.registry.running().some((t) => t.taskId === "task_orphan"), false, "lost 不进 running 集合");
		assert.equal(second.get("task_legacy")?.status, "running", "无 owner 的旧台账行保持 running，交给 PF 探活");
		assert.equal(second.registry.size, 3);
		// lost 补了 settled 收口行：再重放一次也是终态，不再反复判
		const third = new TaskRunner();
		third.ensureSession(join(dir, "sess.jsonl"));
		assert.equal(third.get("task_orphan")?.status, "lost");
	} finally {
		cleanup();
	}
});

test("双实例同开一个会话（2026-12-21 会话 01a296d4）：B 重放 A 在跑的任务即 lost，A 结算后 B 不残留幽灵", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		// 同进程内模拟两个 pi 进程：A 起任务，B 以不同 owner 打开同一会话
		const a = runnerFor(dir);
		const snap = a.start({ command: nodeDelayedEcho("late", 1500), cwd: dir });
		assert.ok(snap.owner, "新任务带 owner 身份");

		// A 的任务还在跑时，B（另一个 pi 进程）打开同一会话：重放台账
		const b = new TaskRunner({ owner: "424242:1" });
		b.ensureSession(join(dir, "sess.jsonl"));
		assert.equal(b.get(snap.taskId)?.status, "lost", "B 看到的 A 家任务 = lost，不是 running");
		assert.equal(b.registry.runningCount(), 0, "B 的 <running_tasks> 不会列出它");

		// A 侧照常收 exit 结算；B 那份不依赖 A 的 exit 事件
		await waitFor(() => {
			const now = a.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		});
		assert.equal(a.get(snap.taskId)?.status, "completed", "A 自己的任务正常结算");
		assert.equal(b.get(snap.taskId)?.status, "lost", "B 侧仍是 lost（终态冻结，不被 A 的 settled 改写）");

		// A 结算后落了 completed 行，但 B 的 lost 行在前：再开一个 C，重放以最后一条为准
		const c = new TaskRunner();
		c.ensureSession(join(dir, "sess.jsonl"));
		assert.ok(isTerminalStatus(c.get(snap.taskId)?.status), "C 重放：A 的任务已是终态");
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

test("软预估：声明 200ms、锅盖 600ms → 到点只延长一次并唤醒，任务活到自然结束", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const extended: Array<{ taskId: string; capMs?: number }> = [];
		const runner = new TaskRunner({
			defaultTimeoutMs: 600,
			extensionGraceMs: 0,
			onExtended: (snap) => extended.push({ taskId: snap.taskId, capMs: snap.capMs }),
		});
		runner.ensureSession(join(dir, "sess.jsonl"));
		// 400ms 命令：200ms 处延长一次，600ms 硬顶前自然完成
		const snap = runner.start({ command: nodeDelayedEcho("mid", 400), cwd: dir, timeoutMs: 200 });
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "completed", "低估不再杀任务");
		assert.equal(done?.capMs, 600, "硬顶 = max(锅盖, 声明)");
		assert.equal(done?.timeoutMs, 200, "声明值原样保留，供结算文案做预估对照");
		assert.equal(extended.length, 1, "延长只发生一次");
		assert.equal(extended[0]?.taskId, snap.taskId);
		assert.equal(extended[0]?.capMs, 600);
	} finally {
		cleanup();
	}
});

test("软预估：延长后仍超硬顶 → 到点被杀，capMs 记硬顶（不循环延长）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		let extendedCount = 0;
		const runner = new TaskRunner({
			defaultTimeoutMs: 600,
			extensionGraceMs: 0,
			onExtended: () => (extendedCount += 1),
		});
		runner.ensureSession(join(dir, "sess.jsonl"));
		const snap = runner.start({ command: nodeDelayedEcho("never", 5_000), cwd: dir, timeoutMs: 200 });
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "killed", "硬顶到点照杀");
		assert.equal(done?.signal, "SIGKILL");
		assert.equal(done?.capMs, 600);
		assert.equal(extendedCount, 1, "只延一次：第二次到点直接杀");
	} finally {
		cleanup();
	}
});

test("软预估：声明值不低于锅盖 → 只延不缩，自己就是硬顶（不延长、不唤醒）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		let extendedCount = 0;
		const runner = new TaskRunner({
			defaultTimeoutMs: 200,
			extensionGraceMs: 0,
			onExtended: () => (extendedCount += 1),
		});
		runner.ensureSession(join(dir, "sess.jsonl"));
		const snap = runner.start({ command: nodeDelayedEcho("never", 5_000), cwd: dir, timeoutMs: 800 });
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "killed");
		assert.equal(done?.capMs, undefined, "没延长就不该盖 cap 戳");
		assert.equal(extendedCount, 0, "声明 800ms 不能被‘延’成 200ms");
	} finally {
		cleanup();
	}
});

test("防抖：宽限内 exit → 按正常完成结算，不发延长唤醒（2026-12-13 拍板）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		let extendedCount = 0;
		const runner = new TaskRunner({
			defaultTimeoutMs: 600,
			// 宽限窗要留足裕量：全量并行跑测试时 spawn+定时器抖动可把 250ms 命令
			// 的退出推到 450ms 之后（真延长 → capMs 盖戳 → 本测试误报），
			// 300ms 窗口实测两次误报；1500ms 后 jitter 需 >1.4s 才破。happy path
			// 不变慢：退出即结算，宽限 timer 随结算取消。
			extensionGraceMs: 1500,
			onExtended: () => (extendedCount += 1),
		});
		runner.ensureSession(join(dir, "sess.jsonl"));
		// 命令 250ms 退出，预估 150ms、宽限 1500ms：实跑落在宽限窗口 [150, 1650)
		// 内——旧逻辑必发延长唤醒，新逻辑防抖吃掉这条纯噪音。
		const snap = runner.start({
			command: nodeDelayedEcho("grace", 250),
			cwd: dir,
			timeoutMs: 150,
		});
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "completed", "宽限内退出 = 正常完成，不是 killed");
		assert.equal(done?.capMs, undefined, "没真延长就不该盖 cap 戳");
		assert.equal(extendedCount, 0, "防抖吃掉了纯噪音延长唤醒");
	} finally {
		cleanup();
	}
});

test("防抖：宽限结束仍活着 → 真延长且恰一次，硬顶预算扣除宽限", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const extended: Array<{ taskId: string; capMs?: number }> = [];
		const runner = new TaskRunner({
			defaultTimeoutMs: 1_000,
			extensionGraceMs: 300,
			onExtended: (s) => extended.push({ taskId: s.taskId, capMs: s.capMs }),
		});
		runner.ensureSession(join(dir, "sess.jsonl"));
		// 预估 200ms，命令跑 700ms：200ms 到点 → 宽限 300ms 后仍活着 → 延长到
		// 硬顶 1s（剩余 1s − 200ms − 300ms = 500ms），700ms 处自然完成。
		const snap = runner.start({
			command: nodeDelayedEcho("survivor", 700),
			cwd: dir,
			timeoutMs: 200,
		});
		await waitFor(() => {
			const now = runner.get(snap.taskId);
			return !!now && isTerminalStatus(now.status);
		}, 10_000);
		const done = runner.get(snap.taskId);
		assert.equal(done?.status, "completed", "宽限后延长，任务活到自然结束");
		assert.equal(done?.capMs, 1_000);
		assert.equal(extended.length, 1, "宽限后只延一次");
		assert.equal(extended[0]?.taskId, snap.taskId);
		assert.equal(extended[0]?.capMs, 1_000);
	} finally {
		cleanup();
	}
});
