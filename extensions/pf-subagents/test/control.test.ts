import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

import { LIST_MAX_ROWS, runInterrupt, runList, runSend } from "../src/control.ts";
import { LineageIndex } from "../src/lineage.ts";
import { SubagentManager } from "../src/manager.ts";
import { runDelegation, toDispatchInput, type ToolResultLike } from "../src/tool.ts";
import { baseRequest, filedProvider, ScriptedProvider } from "./helpers.ts";

const setup = () => {
	const manager = new SubagentManager();
	const provider = new ScriptedProvider("scripted", { sessionFile: "/sessions/sub-1.jsonl" });
	manager.registry.register(provider);
	return { manager, provider };
};
const detailsOf = (result: ToolResultLike) => result.details as Record<string, unknown>;
const rowsOf = (result: ToolResultLike) => detailsOf(result)["children"] as Array<Record<string, unknown>>;

// 控制动作的统一约定（宿主侧靠它把控制调用挡在子代理账本之外）：details 一定带
// `action`，且不产生任何派发字段（child_id / status / session_file …）。
const assertControlResult = (result: ToolResultLike, action: string) => {
	assert.equal(detailsOf(result)["action"], action);
	for (const dispatchField of ["status", "session_file", "delivery", "profile", "label"]) {
		assert.equal(dispatchField in detailsOf(result), false, `${action} result must not carry ${dispatchField}`);
	}
};

describe("subagent control actions", () => {
	it("list reports the parent's children as a snapshot", async () => {
		const { manager } = setup();
		await manager.start(baseRequest({ delivery: "parent", label: "one" }));
		await manager.start(baseRequest({ delivery: "parent", label: "two" }));
		const result = runList(manager, "parent-a");
		assertControlResult(result, "list");
		const rows = rowsOf(result);
		// 没有谱系索引 = 一次运行一行，最新在前
		assert.deepEqual(
			rows.map((row) => row["childId"]),
			["sub-2", "sub-1"],
		);
		assert.deepEqual(
			rows.map((row) => row["label"]),
			["two", "one"],
		);
		assert.deepEqual(result.structuredContent, { action: "list", children: rows, omitted: 0 });
		assert.match(result.content[0].text, /do not poll/i);
		assert.match(result.content[0].text, /2 running \/ 0 finished/);
		assert.equal(result.content.length, 2, "nothing omitted: no third line");
	});

	it("list only shows the calling parent's children", async () => {
		const { manager } = setup();
		await manager.start(baseRequest({ delivery: "parent" }));
		assert.deepEqual(rowsOf(runList(manager, "someone-else")), []);
	});

	it("list is capped at LIST_MAX_ROWS and says how many agents it left out", async () => {
		const manager = new SubagentManager({ capacity: 64 });
		const provider = filedProvider("/sessions");
		manager.registry.register(provider);
		for (let i = 0; i < LIST_MAX_ROWS + 5; i += 1) {
			await manager.start(baseRequest({ delivery: "parent", label: `agent ${i + 1}` }));
		}
		const result = runList(manager, "parent-a");
		const rows = rowsOf(result);
		assert.equal(LIST_MAX_ROWS, 20);
		assert.equal(rows.length, LIST_MAX_ROWS);
		// 全在跑：最新的 20 条
		assert.equal(rows[0]["childId"], "sub-25");
		assert.equal(rows[19]["childId"], "sub-6");
		assert.equal(detailsOf(result)["omitted"], 5);
		assert.match(result.content[0].text, /25 running \/ 0 finished/);
		assert.match(result.content[2].text, /^\(\+5 earlier agents omitted/);
	});

	it("send_message delivers to a running child", async () => {
		const { manager, provider } = setup();
		await manager.start(baseRequest({ delivery: "parent" }));
		const result = await runSend(manager, "sub-1", "also check the tests");
		assertControlResult(result, "send_message");
		assert.deepEqual(detailsOf(result), { action: "send_message", child_id: "sub-1", delivered: true });
		assert.deepEqual(result.structuredContent, { action: "send_message", childId: "sub-1", delivered: true });
		assert.deepEqual(provider.children[0].sent, ["also check the tests"]);
		assert.equal(result.isError, undefined);
	});

	it("send_message to a settled child fails ADMISSION_CLOSED and points at resume", async () => {
		const { manager, provider } = setup();
		const activation = await manager.start(baseRequest({ delivery: "parent" }));
		provider.children[0].complete("done");
		await activation.wait();
		const result = await runSend(manager, "sub-1", "one more thing");
		assert.equal(result.isError, true);
		assert.match(result.content[0].text, /^ADMISSION_CLOSED: /);
		assert.match(result.content[0].text, /subagent\(\{ action: "resume", sessionFile:/);
		assert.deepEqual(detailsOf(result), { action: "send_message", error_code: "ADMISSION_CLOSED" });
		assert.deepEqual(provider.children[0].sent, []);
	});

	it("send_message to an unknown child fails PROVIDER_UNKNOWN", async () => {
		const { manager } = setup();
		const result = await runSend(manager, "ghost", "hello");
		assert.equal(result.isError, true);
		assert.match(result.content[0].text, /^PROVIDER_UNKNOWN: unknown child ghost/);
		assert.deepEqual(detailsOf(result), { action: "send_message", error_code: "PROVIDER_UNKNOWN" });
	});

	it("interrupt stops a running child and reports the manager's outcome", async () => {
		const { manager, provider } = setup();
		await manager.start(baseRequest({ delivery: "parent" }));
		const result = await runInterrupt(manager, "sub-1");
		assertControlResult(result, "interrupt");
		assert.deepEqual(detailsOf(result), { action: "interrupt", child_id: "sub-1", outcome: "interrupted" });
		assert.deepEqual(result.structuredContent, { action: "interrupt", childId: "sub-1", outcome: "interrupted" });
		assert.equal(provider.children[0].interrupts, 1);
	});

	it("interrupt on a settled child is a no-op, not an error", async () => {
		const { manager, provider } = setup();
		const activation = await manager.start(baseRequest({ delivery: "parent" }));
		provider.children[0].complete("done");
		await activation.wait();
		const result = await runInterrupt(manager, "sub-1");
		assert.equal(detailsOf(result)["outcome"], "noop");
		assert.equal(result.isError, undefined);
	});

	it("interrupt on an unknown child fails PROVIDER_UNKNOWN", async () => {
		const { manager } = setup();
		const result = await runInterrupt(manager, "ghost");
		assert.equal(result.isError, true);
		assert.match(result.content[0].text, /^PROVIDER_UNKNOWN: /);
		assert.deepEqual(detailsOf(result), { action: "interrupt", error_code: "PROVIDER_UNKNOWN" });
	});
});

// 044-5 §3：list 是操作面，按代理（谱系）一行——被打断的 sub-1 和续跑它的 sub-2
// 是同一个代理的两次运行。转录 / 面板才是历史，在那里两张卡都还在。
describe("subagent list × lineage (one row per agent)", () => {
	const dir = mkdtempSync(join(tmpdir(), "pf-list-"));
	const setupFiled = () => {
		const manager = new SubagentManager();
		const provider = filedProvider(dir);
		manager.registry.register(provider);
		const lineage = new LineageIndex();
		lineage.bind("parent-a");
		const delegate = (args: Parameters<typeof toDispatchInput>[0]) =>
			runDelegation(
				{ manager, providerName: "scripted", inheritsParentContext: false, lineage },
				toDispatchInput(args),
				{ parentId: "parent-a", depth: 0, cwd: "/repo" },
			);
		return { manager, provider, lineage, delegate };
	};

	it("an interrupted child and its resume are one row: the resumed run's id, the original name", async () => {
		const { manager, provider, lineage, delegate } = setupFiled();
		await delegate({ action: "spawn", prompt: "survey", label: "AI新闻调研" });
		const file = join(dir, "sub-1.jsonl");
		provider.children[0].complete("stopped midway", "aborted");
		await manager.activation("sub-1")!.wait();
		// 真文件：`assertResumable` 要求路径存在
		writeFileSync(file, '{"type":"session","id":"s"}\n', "utf8");
		const resumed = await delegate({ action: "resume", sessionFile: file });
		assert.match(resumed.content[0].text, /^resumed subagent sub-2/);
		const result = runList(manager, "parent-a", lineage);
		assertControlResult(result, "list");
		assert.deepEqual(rowsOf(result), [
			{ childId: "sub-2", label: "AI新闻调研", phase: "active", runs: 2, sessionFile: file, provider: "scripted", depth: 1 },
		]);
		assert.match(result.content[0].text, /1 running \/ 0 finished/);
		assert.deepEqual(result.structuredContent, { action: "list", children: rowsOf(result), omitted: 0 });
	});

	it("agents from earlier processes come from the transcript seed with their terminal state", () => {
		const { manager, lineage } = setupFiled();
		lineage.record({ sessionFile: "/old/a.jsonl", childId: "sub-1", label: "旧代理" });
		lineage.settle("sub-1", "/old/a.jsonl", "completed");
		const rows = rowsOf(runList(manager, "parent-a", lineage));
		assert.deepEqual(rows.map((row) => [row["childId"], row["phase"], row["stopReason"], row["runs"]]), [
			["sub-1", "completed", "completed", 1],
		]);
		// 索引只认它绑定的那个会话
		assert.deepEqual(rowsOf(runList(manager, "someone-else", lineage)), []);
	});

	it("running agents come first, the finished ones newest first", async () => {
		const { manager, lineage } = setupFiled();
		await manager.start(baseRequest({ delivery: "parent", label: "旧·在跑" }));
		lineage.record({ sessionFile: join(dir, "sub-1.jsonl"), childId: "sub-1", label: "旧·在跑" });
		lineage.record({ sessionFile: "/old/b.jsonl", childId: "sub-2", label: "新·已完" });
		lineage.settle("sub-2", "/old/b.jsonl", "completed");
		const rows = rowsOf(runList(manager, "parent-a", lineage));
		assert.deepEqual(
			rows.map((row) => row["label"]),
			["旧·在跑", "新·已完"],
		);
		assert.equal(rows.length, 2);
	});
});
