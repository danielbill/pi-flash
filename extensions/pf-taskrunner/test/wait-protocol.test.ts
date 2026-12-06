import assert from "node:assert/strict";
import { test } from "node:test";

import pfTaskrunner from "../src/index.ts";
import { WAIT_SECTION_TAG, WAIT_SECTION_TEXT } from "../src/wait-protocol.ts";

/** 最小 fake pi：只捕 hooks（注册工具/命令用空壳兜住主入口全量接线）。 */
function mountMinimal() {
	const hooks = new Map<string, (event: never) => unknown>();
	pfTaskrunner({
		registerTool: () => {},
		registerCommand: () => {},
		appendEntry: () => {},
		sendMessage: () => {},
		on: (event: string, handler: (event: never) => unknown) => {
			hooks.set(event, handler);
		},
	} as never);
	return hooks;
}

test("等待协议全局节：文案点名结束回合/挂起等闹钟/击杀上限/无操作原语/until-loop", () => {
	assert.match(WAIT_SECTION_TEXT, /notification is guaranteed/);
	assert.match(WAIT_SECTION_TEXT, /arrives as a new turn/);
	assert.match(WAIT_SECTION_TEXT, /suspend-with-alarm/);
	assert.match(WAIT_SECTION_TEXT, /correct way to wait/);
	assert.match(WAIT_SECTION_TEXT, /duration cap, not a sleep duration/);
	assert.match(WAIT_SECTION_TEXT, /bare echo, true, pwd, date/);
	assert.match(WAIT_SECTION_TEXT, /until-loop/);
	assert.match(WAIT_SECTION_TEXT, /never predict or fabricate/);
});

test("扩展入口注册 before_agent_start，幂等注入 sections（走 diffing，不碰 forceSystemPrompt）", () => {
	const hooks = mountMinimal();
	const handler = hooks.get("before_agent_start");
	assert.ok(handler, "before_agent_start 未注册");

	const event = { systemPromptOptions: { sections: {} as Record<string, string> } } as never;
	handler(event);
	const sections = (event as { systemPromptOptions: { sections: Record<string, string> } }).systemPromptOptions
		.sections;
	assert.equal(sections[WAIT_SECTION_TAG], WAIT_SECTION_TEXT, "协议节未注入");
	assert.equal(Object.keys(sections).length, 1, "只注入自己的节，不动别人的");

	// 幂等：同值重设，pi diff 不产出 patch
	handler(event);
	assert.equal(sections[WAIT_SECTION_TAG], WAIT_SECTION_TEXT);

	// sections 缺失时自建（??= 兜底），不炸其它字段
	const event2 = { systemPromptOptions: { cwd: "/x" } } as never;
	handler(event2);
	assert.equal(
		(event2 as { systemPromptOptions: { sections: Record<string, string>; cwd: string } }).systemPromptOptions
			.sections[WAIT_SECTION_TAG],
		WAIT_SECTION_TEXT,
	);
	assert.equal(
		(event2 as { systemPromptOptions: { cwd: string } }).systemPromptOptions.cwd,
		"/x",
		"不碰同结构其它字段",
	);
});
