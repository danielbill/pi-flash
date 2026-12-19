import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import {
	createForegroundOperations,
	detachReceipt,
	resolveForegroundBudgetMs,
	withToAsyncTimer,
} from "../src/bash-override.ts";
import { TaskRunner } from "../src/runner.ts";
import { isTerminalStatus } from "../src/types.ts";
import { makeTmpDir, nodeDelayedEcho, nodeEcho, nodeFail, waitFor } from "./helpers.ts";

function runnerFor(dir: string): TaskRunner {
	const runner = new TaskRunner();
	runner.ensureSession(join(dir, "sess.jsonl"));
	return runner;
}

test("预算内完成：退出码透传、输出实时回灌，且不发结算唤醒", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 20_000,
			pollMs: 20,
		});
		const chunks: string[] = [];
		const result = await ops.exec(nodeEcho("fast-ok"), dir, {
			onData: (buf) => chunks.push(buf.toString("utf8")),
		});
		assert.equal(result.exitCode, 0);
		assert.equal(ops.state.detachedTaskId, null, "预算内不得转后台");
		assert.ok(chunks.join("").includes("fast-ok"), `输出应回灌给内置累积器，实际：${chunks.join("")}`);
		const snap = runner.get(ops.state.lastTaskId ?? "");
		assert.equal(snap?.status, "completed");
		// 前台接管的静默位：结果已内联交付，不 claim 通知（否则每条快命令多烧一个 turn）
		assert.equal(snap?.notified, false);
	} finally {
		cleanup();
	}
});

test("超预算：不杀进程，返回转后台标记，结算时照常唤醒", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 400,
			pollMs: 20,
		});
		const started = Date.now();
		const result = await ops.exec(nodeDelayedEcho("late", 1500), dir, { onData: () => {} });
		const waited = Date.now() - started;
		assert.equal(result.exitCode, 0);
		assert.ok(waited < 1200, `应在预算附近返回，实际等了 ${waited}ms`);
		const taskId = ops.state.detachedTaskId;
		assert.ok(taskId, "预算耗尽必须给出 taskId");
		assert.equal(runner.get(taskId)?.status, "running", "转后台后进程必须还活着");
		// 转后台前已 arm：结算时不能再被静默位吞掉
		await waitFor(() => {
			const now = runner.get(taskId);
			return !!now && isTerminalStatus(now.status);
		});
		assert.equal(runner.get(taskId)?.status, "completed");
		assert.equal(runner.get(taskId)?.notified, true, "转后台的任务必须发唤醒");
	} finally {
		cleanup();
	}
});

test("abort 不丢活：转后台继续跑", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 20_000,
			pollMs: 20,
		});
		const controller = new AbortController();
		setTimeout(() => controller.abort(), 100);
		const result = await ops.exec(nodeDelayedEcho("after-abort", 1200), dir, {
			onData: () => {},
			signal: controller.signal,
		});
		assert.equal(result.exitCode, 0);
		const taskId = ops.state.detachedTaskId;
		assert.ok(taskId, "abort 后应转后台");
		assert.equal(runner.get(taskId)?.status, "running", "abort 中止的是等待，不是命令");
		runner.stop(taskId);
	} finally {
		cleanup();
	}
});

test("非零退出码透传给内置结果组装", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 20_000,
			pollMs: 20,
		});
		const result = await ops.exec(nodeFail("boom"), dir, { onData: () => {} });
		assert.equal(result.exitCode, 3);
		assert.equal(ops.state.detachedTaskId, null);
	} finally {
		cleanup();
	}
});

test("runner 不可用（无 session 文件）时回落 fallback", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = new TaskRunner(); // 未 ensureSession → start 抛错
		let fallbackCalls = 0;
		const ops = createForegroundOperations({
			runner,
			sessionFile: undefined,
			budgetMs: 20_000,
			fallback: async () => {
				fallbackCalls += 1;
				return { exitCode: 7 };
			},
		});
		const result = await ops.exec("echo hi", dir, { onData: () => {} });
		assert.equal(result.exitCode, 7);
		assert.equal(fallbackCalls, 1);
		assert.equal(ops.state.detachedTaskId, null);
	} finally {
		cleanup();
	}
});

test("转后台回执：id/输出路径/完成通知带末 50 行/已产出尾巴，不再诱导 read interim", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({ runner, sessionFile: join(dir, "sess.jsonl"), budgetMs: 300, pollMs: 20 });
		await ops.exec(nodeDelayedEcho("tail-marker", 5_000), dir, { onData: () => {} });
		assert.ok(ops.state.detachedTaskId);
		const receipt = detachReceipt(runner, ops.state);
		assert.ok(receipt);
		const text = receipt.content.map((c) => c.text).join("\n");
		assert.match(text, new RegExp(`^Command running in background with ID: ${ops.state.detachedTaskId}\\. Output is being written to: `));
		assert.match(text, /You will be notified when it completes, with the last 50 lines of output\./);
		assert.doesNotMatch(text, /To check interim output|use the read tool on that file path/);
		assert.doesNotMatch(text, /end your turn now/);
		assert.doesNotMatch(text, /never in a poll loop/);
		// 尾巴可选：前 300ms 无输出时不出 already produced 段（不硬造空段）
		assert.doesNotMatch(text, /already produced \(first 0s\):\s*$/);
		runner.stop(ops.state.detachedTaskId!);
	} finally {
		cleanup();
	}
});

test("面板净：预算内完成的 foreground bash 不落台账、不留输出文件；转后台才入账", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ledger = join(dir, "sess.tasks.jsonl");
		const ops = createForegroundOperations({ runner, sessionFile: join(dir, "sess.jsonl"), pollMs: 20 });
		const snapInline = await ops.exec(nodeEcho("quiet"), dir, { onData: () => {} });
		assert.equal(ops.state.detachedTaskId, null);
		const ledgerText = existsSync(ledger) ? readFileSync(ledger, "utf8") : "";
		assert.ok(!ledgerText.includes(ops.state.lastTaskId!), "快命令不得落台账（否则面板被 foreground bash 洗掉）");
		assert.equal(existsSync(runner.get(ops.state.lastTaskId!)!.outputPath), false, "输出文件应随结算删除");

		const detaching = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 300,
			pollMs: 20,
		});
		await detaching.exec(nodeDelayedEcho("slow", 3_000), dir, { onData: () => {} });
		assert.ok(detaching.state.detachedTaskId);
		assert.ok(
			(readFileSync(ledger, "utf8").match(new RegExp(`"started"[^\\n]*${detaching.state.detachedTaskId}`, "g")) ?? []).length >
				0 || readFileSync(ledger, "utf8").includes(detaching.state.detachedTaskId!),
			"转后台必须入账（面板可见、可恢复）",
		);
		runner.stop(detaching.state.detachedTaskId!);
		assert.equal(snapInline.exitCode, 0);
	} finally {
		cleanup();
	}
});

test("声明 timeout 只是总上限：前台仍等满预算，到点才转后台（真机 grep/sed timeout:15 回归）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 500,
			pollMs: 20,
		});
		const started = Date.now();
		const result = await ops.exec(nodeDelayedEcho("late", 3_000), dir, { onData: () => {}, timeout: 240 });
		const elapsed = Date.now() - started;
		assert.equal(result.exitCode, 0);
		assert.ok(ops.state.detachedTaskId, "超预算后必须已转后台");
		assert.equal(ops.state.lastForegroundSeconds, 1, "前台真的等过预算（不再 0s 直接丢后台）");
		assert.equal(ops.state.lastTimeoutMs, 240_000);
		assert.ok(elapsed >= 450 && elapsed < 2_500, `应等满预算才返回，实测 ${elapsed}ms`);
		runner.stop(ops.state.detachedTaskId!);
	} finally {
		cleanup();
	}
});

test("快命令 + 习惯性 timeout:15：内联返回，不误丢后台", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({ runner, sessionFile: join(dir, "sess.jsonl"), pollMs: 20 });
		const chunks: string[] = [];
		const result = await ops.exec(nodeEcho("grep-hit"), dir, {
			onData: (buf) => chunks.push(buf.toString("utf8")),
			timeout: 15,
		});
		assert.equal(result.exitCode, 0);
		assert.equal(ops.state.detachedTaskId, null, "timeout:15 不得把快命令丢后台");
		assert.ok(chunks.join("").includes("grep-hit"));
	} finally {
		cleanup();
	}
});

test("声明 timeout: 3600 → 一小时照给（默认 600s 不是锅盖，2026-12-09 拍板）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 300,
			pollMs: 20,
		});
		await ops.exec(nodeDelayedEcho("cap-hour", 3_000), dir, { onData: () => {}, timeout: 3_600 });
		assert.equal(ops.state.lastTimeoutMs, 3_600_000, "声明在上限内：原值透传，不被默认 600s 钳");
		assert.ok(ops.state.detachedTaskId, "超预算 → 转后台");
		runner.stop(ops.state.detachedTaskId!);
	} finally {
		cleanup();
	}
});

test("声明 timeout 超 7200s 绝对锅盖：钳到 MAX_TASK_TIMEOUT_MS", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 300,
			pollMs: 20,
		});
		await ops.exec(nodeDelayedEcho("cap-2h", 3_000), dir, { onData: () => {}, timeout: 8_000 });
		assert.equal(ops.state.lastTimeoutMs, 7_200_000, "绝对上限 7200s（2026-12-09 拍板）");
		assert.ok(ops.state.detachedTaskId, "超预算 → 转后台");
		runner.stop(ops.state.detachedTaskId!);
	} finally {
		cleanup();
	}
});

test("声明 timeout 在上限内：原值透传，不误钳", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const runner = runnerFor(dir);
		const ops = createForegroundOperations({
			runner,
			sessionFile: join(dir, "sess.jsonl"),
			budgetMs: 300,
			pollMs: 20,
		});
		await ops.exec(nodeDelayedEcho("cap-ok", 3_000), dir, { onData: () => {}, timeout: 30 });
		assert.equal(ops.state.lastTimeoutMs, 30_000);
		assert.ok(ops.state.detachedTaskId);
		runner.stop(ops.state.detachedTaskId!);
	} finally {
		cleanup();
	}
});

test("to_async_timer：两档——0 直接异步，缺省/非法/非 0 一律默认 15s，注入优先", () => {
	assert.equal(resolveForegroundBudgetMs({}), 15_000);
	assert.equal(resolveForegroundBudgetMs({ to_async_timer: 0 }), 0, "0 = 派发即转后台");
	assert.equal(resolveForegroundBudgetMs({ to_async_timer: 15 }), 15_000, "非 0 档回默认");
	assert.equal(resolveForegroundBudgetMs({ to_async_timer: 3 }), 15_000, "没有连续区间");
	assert.equal(resolveForegroundBudgetMs({ to_async_timer: "0" }), 15_000, "非数字不走 0 档");
	assert.equal(resolveForegroundBudgetMs({ to_async_timer: 0 }, 3_000), 3_000, "显式注入（env/测试）优先");
});

test("to_async_timer：参数表带 schema（minimum 0），默认参数原样保留", () => {
	const merged = withToAsyncTimer({
		type: "object",
		properties: { command: { type: "string" } },
		required: ["command"],
	}) as { properties: Record<string, { minimum?: number; maximum?: number }>; required: string[] };
	assert.ok(merged.properties.command, "内置参数不能被覆盖掉");
	assert.equal(merged.properties.to_async_timer.minimum, 0);
	assert.deepEqual(merged.required, ["command"], "required 不动");
});
