import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
	ACTION_PARAMETERS,
	DEFAULT_RESUME_PROMPT,
	DISPATCH_ACTIONS,
	isDispatchAction,
	SUBAGENT_ACTIONS,
	SUBAGENT_PARAMETERS,
	type SubagentAction,
	type SubagentArgs,
	subagentParameters,
	toDispatchInput,
} from "../src/tool.ts";

type Schema = {
	type: string;
	additionalProperties: boolean;
	required: string[];
	properties: Record<string, { enum?: string[] } & Record<string, unknown>>;
	allOf: Array<{
		if: { properties: { action: { const: string } }; required: string[] };
		then: { required: string[]; properties: Record<string, false> };
	}>;
};
const schema = SUBAGENT_PARAMETERS as unknown as Schema;

/** Every parameter field of every action — the universe the branches partition. */
const ALL_FIELDS = [...new Set(SUBAGENT_ACTIONS.flatMap((action) => [...ACTION_PARAMETERS[action].required, ...ACTION_PARAMETERS[action].optional]))].sort();

describe("subagent parameters contract", () => {
	it("is one flat object with a single required discriminator", () => {
		assert.deepEqual(schema.required, ["action"]);
		assert.equal(schema.additionalProperties, false);
		assert.deepEqual(schema.properties.action.enum, [...SUBAGENT_ACTIONS]);
		// 扁平：字段直接挂在 properties 下，没有任何嵌套对象
		assert.deepEqual(Object.keys(schema.properties).sort(), ["action", ...ALL_FIELDS].sort());
		for (const field of Object.values(schema.properties)) {
			assert.notEqual(field.type, "object", "parameters must stay flat");
		}
	});

	it("gives every field to exactly one action family", () => {
		const owners = new Map<string, number>();
		for (const action of SUBAGENT_ACTIONS) {
			for (const field of [...ACTION_PARAMETERS[action].required, ...ACTION_PARAMETERS[action].optional]) {
				owners.set(field, (owners.get(field) ?? 0) + 1);
			}
		}
		// 共享字段只有三处：blocking（spawn / resume）、message（resume / send_message）、
		// childId（send_message / interrupt）
		const shared = [...owners].filter(([, count]) => count > 1).map(([field]) => field).sort();
		assert.deepEqual(shared, ["blocking", "childId", "message"]);
		assert.equal(owners.size, ALL_FIELDS.length);
	});

	it("derives one if/then branch per action that requires its fields and forbids the rest", () => {
		assert.deepEqual(
			schema.allOf.map((branch) => branch.if.properties.action.const),
			[...SUBAGENT_ACTIONS],
		);
		for (const branch of schema.allOf) {
			const action = branch.if.properties.action.const as SubagentAction;
			assert.deepEqual(branch.if.required, ["action"], "the `if` must not fire on a missing action");
			const spec = ACTION_PARAMETERS[action];
			assert.deepEqual(branch.then.required, spec.required, `${action}: required`);
			const allowed = new Set([...spec.required, ...spec.optional]);
			const forbidden = Object.keys(branch.then.properties).sort();
			assert.deepEqual(forbidden, ALL_FIELDS.filter((field) => !allowed.has(field)), `${action}: forbidden`);
			for (const value of Object.values(branch.then.properties)) assert.equal(value, false);
		}
		// list 是无参动作：除 action 外全部禁止
		assert.deepEqual(schema.allOf.find((branch) => branch.if.properties.action.const === "list")!.then, {
			required: [],
			properties: Object.fromEntries(ALL_FIELDS.map((field) => [field, false])),
		});
	});

	it("separates dispatch actions from control actions", () => {
		assert.deepEqual([...DISPATCH_ACTIONS], ["spawn", "resume"]);
		assert.equal(isDispatchAction("spawn"), true);
		assert.equal(isDispatchAction("resume"), true);
		assert.equal(isDispatchAction("list"), false);
		assert.equal(isDispatchAction("send_message"), false);
		assert.equal(isDispatchAction("interrupt"), false);
		assert.equal(isDispatchAction(undefined), false);
		assert.equal(isDispatchAction("agent"), false);
	});

	it("subagentParameters() returns a fresh object each call", () => {
		assert.deepEqual(subagentParameters(), subagentParameters());
		assert.notEqual(subagentParameters(), subagentParameters());
	});

	it("toDispatchInput maps spawn fields 1:1 and resume onto the engine's resumeFrom/prompt", () => {
		const spawn: Extract<SubagentArgs, { action: "spawn" }> = {
			action: "spawn",
			prompt: "scan",
			profile: "explorer",
			model: "openai/gpt-5",
			cwd: "/repo",
			label: "Scan",
			maxloop: 12,
			blocking: true,
		};
		assert.deepEqual(toDispatchInput(spawn), {
			prompt: "scan",
			profile: "explorer",
			model: "openai/gpt-5",
			cwd: "/repo",
			label: "Scan",
			maxloop: 12,
			blocking: true,
		});
		const resume: Extract<SubagentArgs, { action: "resume" }> = {
			action: "resume",
			sessionFile: "/sessions/a.jsonl",
			message: "keep digging",
		};
		assert.deepEqual(toDispatchInput(resume), { prompt: "keep digging", resumeFrom: "/sessions/a.jsonl", blocking: undefined });
	});
});

// 行为校验用的是 pi 真实的参数校验器（pi-agent-core 的 validateToolArguments →
// pi-schema compile）。它只能从 node 解析得到——vendor 目录装了（npm ci）或祖先
// node_modules 里有才跑，否则整组跳过而不是假装通过。
type SchemaLib = { compile: (schema: unknown) => { errors: (value: unknown) => Array<{ path: string; keyword: string; message: string }> } };
const schemaLib = (await import("@earendil-works/pi-schema").catch(() => undefined)) as SchemaLib | undefined;

describe("subagent parameters under pi-schema", { skip: schemaLib ? false : "pi-schema is not resolvable from this checkout" }, () => {
	const errors = (value: unknown) =>
		schemaLib!.compile(schema)
			.errors(value)
			.map((error) => `${error.path}: ${error.keyword} ${error.message}`);

	it("accepts a well-formed call of every action", () => {
		assert.deepEqual(errors({ action: "spawn", prompt: "x" }), []);
		assert.deepEqual(errors({ action: "spawn", prompt: "x", profile: "p", model: "m", cwd: "/r", label: "L", maxloop: 3, blocking: true }), []);
		assert.deepEqual(errors({ action: "resume", sessionFile: "a.jsonl", message: "go" }), []);
		assert.deepEqual(errors({ action: "list" }), []);
		assert.deepEqual(errors({ action: "send_message", childId: "sub-1", message: "go" }), []);
		assert.deepEqual(errors({ action: "interrupt", childId: "sub-1" }), []);
	});

	it("rejects a missing action, an unknown action and a typo'd field by name", () => {
		assert.deepEqual(errors({}), ["/action: required missing"]);
		assert.deepEqual(errors({ prompt: "x" }), ["/action: required missing"]);
		assert.deepEqual(errors({ action: "nope" }), ['/action: enum expected one of ["spawn","resume","list","send_message","interrupt"]']);
		assert.deepEqual(errors({ action: "send_message", childid: "sub-1", message: "x" }), [
			"/childid: additionalProperties unknown field",
			"/childId: required missing",
		]);
	});

	it("rejects a call that misses a required field of its action", () => {
		assert.deepEqual(errors({ action: "spawn" }), ["/prompt: required missing"]);
		assert.deepEqual(errors({ action: "resume" }), ["/sessionFile: required missing"]);
		assert.deepEqual(errors({ action: "send_message", childId: "sub-1" }), ["/message: required missing"]);
		assert.deepEqual(errors({ action: "interrupt" }), ["/childId: required missing"]);
	});

	it("resume needs only the session file; no message means the fixed continue prompt", () => {
		// 044-5 §3：续跑不必让模型再手写一句「请继续」
		assert.deepEqual(errors({ action: "resume", sessionFile: "a.jsonl" }), []);
		assert.equal(DEFAULT_RESUME_PROMPT.length > 0, true);
		assert.equal(toDispatchInput({ action: "resume", sessionFile: "a.jsonl" }).prompt, DEFAULT_RESUME_PROMPT);
		assert.equal(toDispatchInput({ action: "resume", sessionFile: "a.jsonl", message: "  " }).prompt, DEFAULT_RESUME_PROMPT);
		assert.equal(toDispatchInput({ action: "resume", sessionFile: "a.jsonl", message: "go on" }).prompt, "go on");
	});

	it("rejects a field that belongs to another action", () => {
		assert.deepEqual(errors({ action: "spawn", prompt: "x", childId: "sub-1" }), ["/childId: false no value is allowed here"]);
		assert.deepEqual(errors({ action: "resume", sessionFile: "a.jsonl", message: "go", profile: "p" }), ["/profile: false no value is allowed here"]);
		assert.deepEqual(errors({ action: "list", childId: "sub-1" }), ["/childId: false no value is allowed here"]);
		assert.deepEqual(errors({ action: "interrupt", childId: "sub-1", message: "go" }), ["/message: false no value is allowed here"]);
	});

	it("rejects a wrong-typed field", () => {
		assert.deepEqual(errors({ action: "spawn", prompt: "x", maxloop: "3" }), ["/maxloop: type expected integer, got string"]);
		assert.deepEqual(errors({ action: "spawn", prompt: 42 }), ["/prompt: type expected string, got integer"]);
	});
});
