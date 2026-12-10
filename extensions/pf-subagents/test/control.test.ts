import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { runInterrupt, runList, runSend } from "../src/control.ts";
import { SubagentManager } from "../src/manager.ts";
import type { ToolResultLike } from "../src/tool.ts";
import { baseRequest, ScriptedProvider } from "./helpers.ts";

const setup = () => {
	const manager = new SubagentManager();
	const provider = new ScriptedProvider("scripted", { sessionFile: "/sessions/sub-1.jsonl" });
	manager.registry.register(provider);
	return { manager, provider };
};
const detailsOf = (result: ToolResultLike) => result.details as Record<string, unknown>;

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
		const rows = detailsOf(result)["children"] as Array<Record<string, unknown>>;
		assert.deepEqual(
			rows.map((row) => row["childId"]),
			["sub-1", "sub-2"],
		);
		assert.deepEqual(
			rows.map((row) => row["label"]),
			["one", "two"],
		);
		assert.deepEqual(result.structuredContent, { action: "list", children: rows });
		assert.match(result.content[0].text, /do not poll/i);
	});

	it("list only shows the calling parent's children", async () => {
		const { manager } = setup();
		await manager.start(baseRequest({ delivery: "parent" }));
		assert.deepEqual(detailsOf(runList(manager, "someone-else"))["children"], []);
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
