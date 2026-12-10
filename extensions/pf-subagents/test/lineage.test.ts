import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { LineageIndex } from "../src/lineage.ts";
import { scanSessionBranch } from "../src/index.ts";

/**
 * 身份两层（044-5 §3）：childId = 一次运行，子会话文件 = 一个代理（谱系）。
 * 续跑换 run 不换 agent——索引把多次运行并成一个，状态只跟最新一次。
 */

const fakeContext = (entries: unknown[], sessionFile: string | undefined = "/parent.jsonl") =>
	({ sessionManager: { sessionFile, getBranch: () => entries } }) as never;

/** 模型发起的一次派发调用（assistant 消息里的 toolCall 块）。 */
const call = (toolCallId: string, args: Record<string, unknown>, name = "subagent") => ({
	type: "message",
	message: { role: "assistant", content: [{ type: "toolCall", id: toolCallId, name, arguments: args }] },
});

/** 该调用的 toolResult（ack 或终态）。 */
const result = (toolCallId: string, details: Record<string, unknown>, name = "subagent") => ({
	type: "message",
	message: { role: "toolResult", toolCallId, toolName: name, details, isError: false },
});

const settledEntry = (childId: string, stopReason: string, sessionFile: string) => ({
	type: "custom",
	customType: "subagent-settled",
	data: { childId, stopReason, session_file: sessionFile },
});

const completionMessage = (childId: string, stopReason: string, sessionFile: string) => ({
	type: "custom_message",
	customType: "subagent-completion",
	content: "…",
	details: { childId, stopReason, session_file: sessionFile },
});

describe("LineageIndex", () => {
	it("keeps one agent per session file and orders agents by their newest run", () => {
		const index = new LineageIndex();
		index.bind("/parent.jsonl");
		index.record({ sessionFile: "/c/a.jsonl", childId: "sub-1", label: "A", profile: "p" });
		index.record({ sessionFile: "/c/b.jsonl", childId: "sub-2", label: "B" });
		// a 续跑：同一个代理再来一次运行，排到最前
		const agent = index.record({ sessionFile: "/c/a.jsonl", childId: "sub-3" });
		assert.deepEqual(agent?.runs, ["sub-1", "sub-3"]);
		assert.deepEqual(
			index.entries().map((l) => l.label),
			["A", "B"],
		);
		// 名字 / profile 取第一次非空的（spawn 给的），后续运行不覆盖
		assert.equal(agent?.label, "A");
		assert.equal(agent?.profile, "p");
	});

	it("matches the file case-insensitively on Windows-style paths", { skip: process.platform !== "win32" }, () => {
		const index = new LineageIndex();
		index.record({ sessionFile: "C:\\Sessions\\A.jsonl", childId: "sub-1", label: "A" });
		assert.equal(index.get("c:/sessions/a.jsonl")?.label, "A");
	});

	it("lets only the newest run's terminal state become the agent's", () => {
		const index = new LineageIndex();
		index.record({ sessionFile: "/c/a.jsonl", childId: "sub-1" });
		index.settle("sub-1", "/c/a.jsonl", "aborted");
		assert.equal(index.get("/c/a.jsonl")?.stopReason, "aborted");
		// 续跑后旧运行的收尾通知才到（interrupt 还在解绕）：不能把新运行结算掉
		index.record({ sessionFile: "/c/a.jsonl", childId: "sub-4" });
		index.settle("sub-1", "/c/a.jsonl", "aborted");
		assert.equal(index.get("/c/a.jsonl")?.stopReason, undefined);
		index.settle("sub-4", "/c/a.jsonl", "completed");
		assert.equal(index.get("/c/a.jsonl")?.stopReason, "completed");
	});

	it("creates the agent from a terminal record that has no ack", () => {
		const index = new LineageIndex();
		index.settle("sub-2", "/c/late.jsonl", "completed");
		assert.deepEqual(index.get("/c/late.jsonl"), {
			sessionFile: "/c/late.jsonl",
			label: undefined,
			profile: undefined,
			model: undefined,
			runs: ["sub-2"],
			stopReason: "completed",
			order: 1,
		});
	});

	it("ignores runs of another session once bound", () => {
		const index = new LineageIndex();
		index.bind("/parent.jsonl");
		index.record({ sessionFile: "/c/a.jsonl", childId: "sub-1", parentId: "/other.jsonl" });
		assert.equal(index.entries().length, 0);
		// 未绑定（测试 / 宿主没给会话文件）：来者不拒
		const loose = new LineageIndex();
		loose.record({ sessionFile: "/c/a.jsonl", childId: "sub-1", parentId: "/other.jsonl" });
		assert.equal(loose.entries().length, 1);
	});

	it("rebind drops the previous session's agents", () => {
		const index = new LineageIndex();
		index.bind("/p1.jsonl");
		index.record({ sessionFile: "/c/a.jsonl", childId: "sub-1" });
		index.bind("/p2.jsonl");
		assert.equal(index.entries().length, 0);
	});
});

describe("scanSessionBranch: id high-water mark + lineage", () => {
	const entries = [
		call("c1", { action: "spawn", prompt: "survey", label: "AI新闻调研", profile: "研究员", model: "m/x" }),
		result("c1", { action: "spawn", child_id: "sub-1", session_file: "/c/1.jsonl", status: "started", label: "AI新闻调研" }),
		settledEntry("sub-1", "aborted", "/c/1.jsonl"),
		call("c2", { action: "resume", sessionFile: "/c/1.jsonl", message: "go on" }),
		result("c2", { action: "resume", child_id: "sub-2", session_file: "/c/1.jsonl", status: "started", label: "AI新闻调研" }),
		call("c3", { action: "spawn", prompt: "rust", label: "Rust生态调研" }),
		result("c3", { action: "spawn", child_id: "sub-5", session_file: "/c/5.jsonl", status: "started", label: "Rust生态调研" }),
		completionMessage("sub-5", "completed", "/c/5.jsonl"),
		// 控制调用不是派发：不进索引
		call("c4", { action: "list" }),
		result("c4", { action: "list", children: [] }),
	];

	it("reports the largest sub-N the branch used", () => {
		const scan = scanSessionBranch(fakeContext(entries));
		assert.equal(scan.maxChildSeq, 5);
		assert.equal(scanSessionBranch(fakeContext([])).maxChildSeq, 0);
	});

	it("joins call args to results: label / profile / model survive a resume", () => {
		const scan = scanSessionBranch(fakeContext(entries));
		const agent = scan.lineages.get("/c/1.jsonl");
		assert.deepEqual(agent?.runs, ["sub-1", "sub-2"]);
		assert.equal(agent?.label, "AI新闻调研");
		assert.equal(agent?.profile, "研究员");
		assert.equal(agent?.model, "m/x");
		// 续跑还在跑：上次运行的中止不是代理的状态
		assert.equal(agent?.stopReason, undefined);
	});

	it("keeps a settled agent from an earlier process with its terminal state", () => {
		const scan = scanSessionBranch(fakeContext(entries));
		const rust = scan.lineages.get("/c/5.jsonl");
		assert.deepEqual(rust?.runs, ["sub-5"]);
		assert.equal(rust?.label, "Rust生态调研");
		assert.equal(rust?.stopReason, "completed");
		// 最新运行在前的顺序
		assert.deepEqual(
			scan.lineages.entries().map((l) => l.label),
			["Rust生态调研", "AI新闻调研"],
		);
	});

	it("reads the terminal state of a caller-delivery result", () => {
		const scan = scanSessionBranch(
			fakeContext([
				call("c1", { action: "spawn", prompt: "x" }),
				result("c1", { action: "spawn", child_id: "sub-1", session_file: "/c/1.jsonl", stop_reason: "max_turns" }),
			]),
		);
		assert.equal(scan.lineages.get("/c/1.jsonl")?.stopReason, "max_turns");
	});

	it("recognises the legacy agent tool's calls", () => {
		const scan = scanSessionBranch(
			fakeContext([
				call("c1", { prompt: "x", label: "old" }, "agent"),
				result("c1", { child_id: "sub-9", session_file: "/c/9.jsonl", status: "started", delivery: "parent" }, "agent"),
			]),
		);
		assert.equal(scan.maxChildSeq, 9);
		assert.equal(scan.lineages.get("/c/9.jsonl")?.label, "old");
	});
});
