import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, describe, it } from "node:test";

import { LocalProvider } from "../src/backends/local.ts";
import { composeCompletion } from "../src/completion.ts";
import { SubagentErrorCode } from "../src/errors.ts";
import { LineageIndex } from "../src/lineage.ts";
import { SubagentManager } from "../src/manager.ts";
import { DEFAULT_RESUME_PROMPT, runDelegation, subagentDescription, toDispatchInput } from "../src/tool.ts";
import { baseRequest, filedProvider, ScriptedProvider } from "./helpers.ts";

/** 临时目录里的真会话文件：`assertResumable` 要求文件真实存在。 */
const dir = mkdtempSync(join(tmpdir(), "pf-resume-"));
const sessionFile = (name: string): string => {
	const path = join(dir, `${name}.jsonl`);
	writeFileSync(path, '{"type":"session","id":"s"}\n', "utf8");
	return path;
};
after(() => {
	// 临时目录随进程回收；不 rm 以免杀毒/句柄锁让测试假失败。
});

const setup = (options: ConstructorParameters<typeof ScriptedProvider>[1] = {}) => {
	const manager = new SubagentManager();
	const provider = new ScriptedProvider("scripted", options);
	manager.registry.register(provider);
	const context = { parentId: "parent-a", depth: 0, cwd: "/repo" };
	const delegate = (input: Record<string, unknown>, ctx: Partial<typeof context> & { parentSessionFile?: string } = {}) =>
		runDelegation({ manager, providerName: "scripted", inheritsParentContext: false }, input as never, {
			...context,
			...ctx,
		});
	return { manager, provider, delegate };
};

const errorCode = (result: { structuredContent?: unknown }): unknown => {
	const payload = result.structuredContent as Record<string, unknown> | undefined;
	return payload?.["errorCode"] ?? payload?.["code"];
};

describe("cold resume (044-5 §4.4)", () => {
	it("advertises the resume action in the description", () => {
		const description = subagentDescription({ inheritsParentContext: false });
		assert.match(description, /- resume: continue an ended child/);
		assert.match(description, /`sessionFile`/);
	});

	it("hands the session file to the provider instead of starting fresh", async () => {
		const { provider, delegate } = setup();
		const target = sessionFile("child-run-1");
		const result = await delegate({ prompt: "keep digging", resumeFrom: target });
		assert.match(result.content[0].text, /^resumed subagent sub-1/);
		assert.equal(provider.requests[0]?.resumeFrom, target);
	});

	it("rejects a missing file before spending a capacity slot", async () => {
		const { provider, delegate } = setup();
		const result = await delegate({ prompt: "keep digging", resumeFrom: join(dir, "nope.jsonl") });
		assert.equal(result.isError, true);
		assert.equal(errorCode(result), SubagentErrorCode.NOT_RESUMABLE);
		assert.equal(provider.prepareCalls, 0);
	});

	it("rejects a path that is not a session file", async () => {
		const { provider, delegate } = setup();
		const bogus = join(dir, "notes.txt");
		writeFileSync(bogus, "not a session", "utf8");
		const result = await delegate({ prompt: "keep digging", resumeFrom: bogus });
		assert.equal(errorCode(result), SubagentErrorCode.NOT_RESUMABLE);
		assert.equal(provider.prepareCalls, 0);
	});

	it("rejects the parent's own session (a child must not write the parent transcript)", async () => {
		const { provider, delegate } = setup();
		const parentFile = sessionFile("parent");
		const result = await delegate(
			{ prompt: "keep digging", resumeFrom: parentFile },
			{ parentSessionFile: parentFile },
		);
		assert.equal(errorCode(result), SubagentErrorCode.NOT_RESUMABLE);
		assert.equal(provider.prepareCalls, 0);
	});

	it("rejects a child session that is still running", async () => {
		const live = sessionFile("live-child");
		const { delegate } = setup({ sessionFile: live });
		await delegate({ prompt: "long job" });
		const result = await delegate({ prompt: "keep digging", resumeFrom: live });
		assert.equal(errorCode(result), SubagentErrorCode.NOT_RESUMABLE);
	});

	it("passes resumeSessionFile to the session factory (local provider)", async () => {
		const target = sessionFile("factory-resume");
		const seen: Array<Record<string, unknown>> = [];
		const provider = new LocalProvider({
			name: "spawn",
			inheritsParentContext: false,
			factory: async (options) => {
				seen.push(options as unknown as Record<string, unknown>);
				return {
					prompt: async () => {},
					lastAssistantText: () => "",
					abort: async () => {},
					dispose: () => {},
					sessionFile: target,
				};
			},
		});
		const handle = await provider.prepare({ ...baseRequest(), childId: "sub-9", resumeFrom: target });
		assert.equal(seen[0]?.["resumeSessionFile"], target);
		await handle.dispose();
	});

	it("points a late send_message at the resume entry", async () => {
		const file = sessionFile("settled");
		const { manager, provider } = setup({ sessionFile: file });
		const activation = await manager.start(baseRequest());
		provider.children[0].complete("done");
		await activation.wait();
		const error = (await activation.send("more work").catch((e: unknown) => e)) as {
			code?: string;
			message?: string;
		};
		assert.equal(error.code, SubagentErrorCode.ADMISSION_CLOSED);
		assert.match(String(error.message), /subagent\(\{ action: "resume", sessionFile:/);
		assert.ok(String(error.message).includes(file));
	});

	it("tells the parent how to resume a child that ran out of turns", () => {
		const target = sessionFile("maxed-out");
		const completion = composeCompletion({
			childId: "sub-3",
			text: "partial report",
			stopReason: "max_turns",
			session_file: target,
		} as never);
		assert.match(completion.content, /action: "resume", sessionFile:/);
		assert.ok(completion.content.includes(target));
	});
});

// 044-5 §3：childId = 一次运行，子会话文件 = 一个代理。续跑换 run 不换 agent——
// resume 的 schema 不收 label / profile，这三个从谱系（上一轮运行）继承。
describe("resume inherits the agent's identity", () => {
	const setupFiled = (context: { profileExists?: (profile: string) => boolean } = {}) => {
		const manager = new SubagentManager();
		const provider = filedProvider(dir);
		manager.registry.register(provider);
		const lineage = new LineageIndex();
		lineage.bind("parent-a");
		const delegate = (input: Record<string, unknown>) =>
			runDelegation(
				{ manager, providerName: "scripted", inheritsParentContext: false, lineage },
				toDispatchInput(input as never),
				{ parentId: "parent-a", depth: 0, cwd: "/repo", ...context },
			);
		return { manager, provider, lineage, delegate };
	};
	/** spawn → 被打断 → 文件就绪可续跑。 */
	const interrupted = async (
		delegate: (input: Record<string, unknown>) => Promise<Awaited<ReturnType<typeof runDelegation>>>,
		provider: ScriptedProvider,
		manager: SubagentManager,
	) => {
		await delegate({ action: "spawn", prompt: "survey", label: "AI新闻调研", profile: "本地探索者", model: "prov/m-x" });
		provider.children[0].complete("halfway", "aborted");
		await manager.activation("sub-1")!.wait();
		// 真文件：`assertResumable` 要求路径存在
		return sessionFile("sub-1");
	};

	it("takes label / profile / model from the agent's earlier run", async () => {
		const { manager, provider, lineage, delegate } = setupFiled();
		const file = await interrupted(delegate, provider, manager);
		const result = await delegate({ action: "resume", sessionFile: file });
		assert.deepEqual(result.details, {
			action: "resume",
			child_id: "sub-2",
			delivery: "parent",
			status: "started",
			label: "AI新闻调研",
			profile: "本地探索者",
			session_file: file,
			generation: 2,
			resumed_from: "sub-1",
		});
		const request = provider.requests[1]!;
		assert.equal(request.prompt, DEFAULT_RESUME_PROMPT);
		assert.equal(request.label, "AI新闻调研");
		assert.equal(request.profile, "本地探索者");
		assert.equal(request.model, "prov/m-x");
		assert.equal(request.resumeFrom, file);
		assert.equal(manager.descriptorOf("sub-2")?.label, "AI新闻调研");
		assert.deepEqual(lineage.get(file)?.runs, ["sub-1", "sub-2"]);
	});

	it("reads the identity from the transcript seed when the first run was an earlier process", async () => {
		const { provider, lineage, delegate } = setupFiled();
		const file = join(dir, "sub-1.jsonl");
		writeFileSync(file, '{"type":"session","id":"s"}\n', "utf8");
		lineage.record({ sessionFile: file, childId: "sub-1", label: "AI新闻调研", profile: "本地探索者", model: "prov/m-x" });
		lineage.settle("sub-1", file, "aborted");
		const result = await delegate({ action: "resume", sessionFile: file, message: "finish the survey" });
		assert.equal((result.details as Record<string, unknown>)["label"], "AI新闻调研");
		assert.equal(provider.requests[0]?.prompt, "finish the survey");
		assert.equal(provider.requests[0]?.profile, "本地探索者");
	});

	it("an unknown session file falls back to a plain run without an identity", async () => {
		const { provider, delegate } = setupFiled();
		const file = sessionFile("stray");
		const result = await delegate({ action: "resume", sessionFile: file });
		const details = result.details as Record<string, unknown>;
		assert.equal("label" in details, false);
		assert.equal("profile" in details, false);
		assert.equal("generation" in details, false);
		assert.equal(provider.requests[0]?.prompt, DEFAULT_RESUME_PROMPT);
		assert.equal(provider.requests[0]?.profile, undefined);
	});

	it("drops an inherited profile that no longer exists, keeps the name", async () => {
		const { provider, manager, delegate } = setupFiled({ profileExists: () => false });
		const file = await interrupted(delegate, provider, manager);
		const result = await delegate({ action: "resume", sessionFile: file });
		const details = result.details as Record<string, unknown>;
		assert.equal(details["label"], "AI新闻调研");
		assert.equal("profile" in details, false);
		assert.equal(provider.requests[1]?.profile, undefined);
		assert.equal(provider.requests[1]?.model, "prov/m-x");
	});
});
