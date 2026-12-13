/**
 * 子代理 → 会话台账适配（决策 #22）：taskId 确定性、六态映射、幂等门、
 * draft 不落盘、manager 生命周期三条路（开工/结算/启动失败）都收口。
 */

import assert from "node:assert/strict";
import { appendFileSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

import piSubagents from "../src/index.ts";
import {
	RUNNING_TASKS_CHANGE_EVENT,
	SubagentLedger,
	subagentTaskId,
	type SubagentLedgerChange,
} from "../src/ledger.ts";
import { SubagentManager } from "../src/manager.ts";
import type { SubagentResult } from "../src/types.ts";
import { baseRequest, ScriptedProvider } from "./helpers.ts";

function makeTmpDir(): { dir: string; cleanup: () => void } {
	const dir = mkdtempSync(join(tmpdir(), "pf-subagents-ledger-"));
	return {
		dir,
		cleanup: () => {
			try {
				rmSync(dir, { recursive: true, force: true });
			} catch {
				/* Windows 句柄未释放时留在 temp 里，不影响断言 */
			}
		},
	};
}

type Row = Record<string, unknown>;

function rowsOf(file: string): Row[] {
	return readFileSync(file, "utf8")
		.split(/\r?\n/)
		.filter(Boolean)
		.map((line) => JSON.parse(line) as Row);
}

const result = (over: Partial<SubagentResult> = {}): SubagentResult => ({
	childId: "sub-1",
	text: "",
	stopReason: "completed",
	session_file: "/s/c1.jsonl",
	...over,
});

describe("subagentTaskId", () => {
	it("确定性：childId 不进 key，子会话文件名才是身份", () => {
		assert.equal(subagentTaskId("D:/x/sessions/abc.jsonl"), "sub:abc.jsonl");
		// resume 同一文件 = 同一行
		assert.equal(subagentTaskId("/s/c1.jsonl"), subagentTaskId("/s/c1.jsonl"));
	});
});

describe("SubagentLedger", () => {
	it("started：落 carrier=subagent 行，含 childId/depth/label", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			ledger.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl", label: "调研", depth: 1 });
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			assert.equal(rows.length, 1);
			assert.equal(rows[0]?.carrier, "subagent");
			assert.equal(rows[0]?.taskId, "sub:c1.jsonl");
			assert.equal(rows[0]?.childId, "sub-1");
			assert.equal(rows[0]?.depth, 1);
			assert.equal(rows[0]?.type, "started");
		} finally {
			cleanup();
		}
	});

	it("draft（无 sessionFile）不落盘", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const ledger = new SubagentLedger();
			// 未 ensureSession / 无子会话文件：两条路都必须静默跳过
			ledger.started({ childId: "sub-1", sessionFile: undefined });
			ledger.settledFromResult(result());
			assert.equal(subagentTaskId("/s/c1.jsonl"), "sub:c1.jsonl");
			// 目录里没有任何台账文件
			assert.equal(readdirSync(dir).filter((f) => f.endsWith(".tasks.jsonl")).length, 0);
		} finally {
			cleanup();
		}
	});

	it("settledFromResult：六态映射 completed/aborted/max_turns/error", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			ledger.settledFromResult(result({ stopReason: "completed" }));
			ledger.settledFromResult(result({ session_file: "/s/c2.jsonl", stopReason: "aborted" }));
			ledger.settledFromResult(result({ session_file: "/s/c3.jsonl", stopReason: "max_turns" }));
			ledger.settledFromResult(result({ session_file: "/s/c4.jsonl", stopReason: "error", errorCode: "PROVIDER_ERROR" }));
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			assert.deepEqual(
				rows.map((r) => [r.taskId, r.status, r.stopReason]),
				[
					["sub:c1.jsonl", "completed", "completed"],
					["sub:c2.jsonl", "cancelled", "aborted"],
					["sub:c3.jsonl", "cancelled", "max_turns"],
					["sub:c4.jsonl", "failed", "error"],
				],
			);
		} finally {
			cleanup();
		}
	});

	it("幂等：同一 taskId 重复 settled 只落一条终态行", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			ledger.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl" });
			ledger.settledFromResult(result());
			ledger.settledFromResult(result()); // session_start 每次重开都会重推孤儿
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			const settledCount = rows.filter((r) => r.type === "settled").length;
			assert.equal(settledCount, 1);
		} finally {
			cleanup();
		}
	});

	it("resume 续跑：终态之后再 started 的同一 taskId，结算必须落行", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			// 中断：sub-1 开工后被停掉
			ledger.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl", label: "AI新闻调研" });
			ledger.settled({ childId: "sub-1", childSessionFile: "/s/c1.jsonl", stopReason: "aborted" });
			// 续跑：新 childId、同一子会话文件 = 同一 taskId，再开工再完成
			ledger.started({ childId: "sub-2", sessionFile: "/s/c1.jsonl" });
			ledger.settled({ childId: "sub-2", childSessionFile: "/s/c1.jsonl", stopReason: "completed" });
			// 孤儿补账重推（session_start 每次打开都会来一遍）：最后一条已是终态，不重复
			ledger.settled({ childId: "sub-2", childSessionFile: "/s/c1.jsonl", stopReason: "completed" });
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			assert.deepEqual(
				rows.map((r) => [r.type, r.childId ?? null, r.status ?? null]),
				[
					["started", "sub-1", null],
					["settled", null, "cancelled"],
					["started", "sub-2", null],
					["settled", null, "completed"],
				],
				"续跑的结算不能被上一次的终态吞掉（否则台账永远 running）",
			);
		} finally {
			cleanup();
		}
	});

	it("closeStaleRuns：遗留的 running 行收口为 cancelled，shell 行不动，重开幂等", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledgerFile = join(dir, "p.tasks.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			// 上次进程：sub-1 正常收口；sub-2 的 settled 没写出来（宿主进程死了）
			ledger.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl" });
			ledger.settled({ childId: "sub-1", childSessionFile: "/s/c1.jsonl", stopReason: "completed" });
			ledger.started({ childId: "sub-2", sessionFile: "/s/c2.jsonl" });
			// shell 任务行（pf-taskrunner 的载体）不归本适配器管
			appendFileSync(
				ledgerFile,
				JSON.stringify({ ts: 1, type: "started", taskId: "t-shell", carrier: "shell", command: "cargo build" }) + "\n",
			);
			ledger.closeStaleRuns();
			ledger.closeStaleRuns(); // session_start 每次打开都来一遍
			const rows = rowsOf(ledgerFile);
			assert.deepEqual(
				rows.map((r) => [r.type, r.taskId, r.carrier, r.status ?? null]),
				[
					["started", "sub:c1.jsonl", "subagent", null],
					["settled", "sub:c1.jsonl", "subagent", "completed"],
					["started", "sub:c2.jsonl", "subagent", null],
					["started", "t-shell", "shell", null],
					["settled", "sub:c2.jsonl", "subagent", "cancelled"],
				],
			);
		} finally {
			cleanup();
		}
	});

	it("孤儿补账：无 started 行也能落孤立 settled（终态史实）", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			ledger.settled({ childId: "sub-9", childSessionFile: "/s/ghost.jsonl", stopReason: "aborted" });
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			assert.equal(rows.length, 1);
			assert.equal(rows[0]?.carrier, "subagent");
			assert.equal(rows[0]?.status, "cancelled");
		} finally {
			cleanup();
		}
	});
});

describe("manager 台账钩子（三条退出路径全收敛）", () => {
	it("accept 成功 → started；正常结算 → settled", async () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			const manager = new SubagentManager({ ledger });
			const provider = new ScriptedProvider("scripted", { sessionFile: "/s/c1.jsonl" });
			manager.registry.register(provider);
			const activation = await manager.start(baseRequest({ label: "调研" }));
			provider.children[0]?.complete("done");
			await activation.wait();
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			assert.deepEqual(
				rows.map((r) => [r.type, r.carrier, r.taskId]),
				[
					["started", "subagent", "sub:c1.jsonl"],
					["settled", "subagent", "sub:c1.jsonl"],
				],
			);
			assert.equal(rows[0]?.label, "调研");
			// pid = 宿主 pi 进程：PF 孤儿探针靠它探活（无 pid = 秒标 Lost）
			assert.equal(typeof rows[0]?.pid, "number");
			assert.equal((rows[0]?.pid as number) > 0, true);
			assert.equal(rows[1]?.stopReason, "completed");
		} finally {
			cleanup();
		}
	});

	it("accept 失败：无 started（开工后才算），只落 failed settled 墓碑", async () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			const manager = new SubagentManager({ ledger });
			const provider = new ScriptedProvider("scripted", { sessionFile: "/s/c1.jsonl", failAccept: true });
			manager.registry.register(provider);
			await manager.start(baseRequest()).catch(() => {});
			const rows = rowsOf(join(dir, "p.tasks.jsonl"));
			assert.deepEqual(
				rows.map((r) => [r.type, r.status, r.carrier]),
				[["settled", "failed", "subagent"]],
			);
		} finally {
			cleanup();
		}
	});

	it("prepare 失败：没落过 started → 台账零行", async () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger();
			ledger.ensureSession(parent);
			const manager = new SubagentManager({ ledger });
			const provider = new ScriptedProvider("scripted", { failPrepare: true });
			manager.registry.register(provider);
			await manager.start(baseRequest()).catch(() => {});
			assert.throws(() => rowsOf(join(dir, "p.tasks.jsonl")), "台账文件不应存在");
		} finally {
			cleanup();
		}
	});
});

describe("落行通知（onChange → RUNNING_TASKS_CHANGE_EVENT，2026-12-13 滞留修复）", () => {
	it("真落一行才回调；幂等门挡下的重复 settled 不回调；未绑宿主会话不回调", () => {
		const { dir, cleanup } = makeTmpDir();
		try {
			const changes: SubagentLedgerChange[] = [];
			const ledger = new SubagentLedger({ onChange: (change) => changes.push(change) });

			// 未绑宿主会话：不落盘也不通知（通知必须与落行一一对应）
			ledger.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl" });
			ledger.settled({ childId: "sub-1", childSessionFile: "/s/c1.jsonl", stopReason: "completed" });
			assert.deepEqual(changes, []);

			ledger.ensureSession(join(dir, "p.jsonl"));
			ledger.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl", label: "调研" });
			ledger.settled({ childId: "sub-1", childSessionFile: "/s/c1.jsonl", stopReason: "completed" });
			ledger.settled({ childId: "sub-1", childSessionFile: "/s/c1.jsonl", stopReason: "completed" });
			assert.deepEqual(changes, [
				{ type: "started", taskId: "sub:c1.jsonl" },
				{ type: "settled", taskId: "sub:c1.jsonl" },
			]);
			assert.equal(changes[0]?.taskId, subagentTaskId("/s/c1.jsonl"));
		} finally {
			cleanup();
		}
	});

	it("回调抛错不反噬记账：派发照常成功，台账照常有 started 行", async () => {
		// manager.start 把 try 块里的任何异常都当启动失败处理——通知不是记账的一部分。
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			const ledger = new SubagentLedger({
				onChange: () => {
					throw new Error("bus down");
				},
			});
			ledger.ensureSession(parent);
			const manager = new SubagentManager({ ledger });
			const provider = new ScriptedProvider("scripted", { sessionFile: "/s/c1.jsonl" });
			manager.registry.register(provider);

			const activation = await manager.start(baseRequest({ label: "调研" }));
			assert.equal(activation.childId, "sub-1");
			assert.deepEqual(
				rowsOf(join(dir, "p.tasks.jsonl")).map((r) => [r.type, r.taskId]),
				[["started", "sub:c1.jsonl"]],
			);
			provider.children[0]?.complete("done");
			await activation.wait();
			assert.deepEqual(
				rowsOf(join(dir, "p.tasks.jsonl")).map((r) => [r.type, r.taskId]),
				[
					["started", "sub:c1.jsonl"],
					["settled", "sub:c1.jsonl"],
				],
				"结算行的回调抛错同样不吞结算",
			);
		} finally {
			cleanup();
		}
	});

	it("入口接线：session_start 的孤儿补账经 pi.events.emit 戳 pf-taskrunner", async () => {
		// 两扩展内存不共享，总线是唯一的变化点通道——频道名必须与
		// pf-taskrunner 订阅的是同一个常量。
		const { dir, cleanup } = makeTmpDir();
		try {
			const parent = join(dir, "p.jsonl");
			// 上个进程：sub-1 开工后宿主死了，settled 没写出来
			const seed = new SubagentLedger();
			seed.ensureSession(parent);
			seed.started({ childId: "sub-1", sessionFile: "/s/c1.jsonl" });

			const emits: Array<{ channel: string; data: unknown }> = [];
			const hooks = new Map<string, (...args: unknown[]) => unknown>();
			piSubagents({
				registerTool: () => {},
				registerCommand: () => {},
				on: (event: string, handler: (...args: unknown[]) => unknown) => {
					hooks.set(event, handler);
				},
				appendEntry: () => {},
				sendMessage: () => {},
				events: {
					emit: (channel: string, data: unknown) => {
						emits.push({ channel, data });
					},
					on: () => () => {},
				},
			} as never);
			await hooks.get("session_start")?.(
				{ type: "session_start", reason: "startup" },
				{
					cwd: dir,
					sessionManager: { sessionFile: parent, getBranch: () => [] },
					ui: { notify: () => {} },
					isIdle: () => true,
				} as never,
			);

			assert.deepEqual(emits, [
				{ channel: RUNNING_TASKS_CHANGE_EVENT, data: { type: "settled", taskId: "sub:c1.jsonl" } },
			]);
		} finally {
			cleanup();
		}
	});
});
