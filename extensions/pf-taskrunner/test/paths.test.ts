import assert from "node:assert/strict";
import { test } from "node:test";
import { join } from "node:path";

import { ledgerPathForSession, outputDirForSession, outputPathForTask, sessionStem } from "../src/paths.ts";

test("sessionStem 剥一层 .jsonl，大小写不敏感", () => {
	assert.equal(sessionStem("2026-11-29T10-00-00_abcd.jsonl"), "2026-11-29T10-00-00_abcd");
	assert.equal(sessionStem("abc.JSONL"), "abc");
	assert.equal(sessionStem("abc.jsonl.bak"), "abc.jsonl.bak");
});

test("台账/输出与 pi-link paths.rs 同规则", () => {
	const dir = join("C:", "Users", "x", ".pi", "agent", "sessions", "--D--ai_workspace-pi-flash--");
	const session = join(dir, "2026-11-29T10-00-00_uuid.jsonl");
	assert.equal(ledgerPathForSession(session), join(dir, "2026-11-29T10-00-00_uuid.tasks.jsonl"));
	assert.equal(outputDirForSession(session), join(dir, "2026-11-29T10-00-00_uuid.tasks"));
	assert.equal(
		outputPathForTask(session, "task_1"),
		join(dir, "2026-11-29T10-00-00_uuid.tasks", "task_1.out"),
	);
});

test("中文目录名原样保留（-e 相对路径陷阱的现场就是中文目录）", () => {
	const session = join("D:", "会话", "测试.jsonl");
	assert.equal(ledgerPathForSession(session), join("D:", "会话", "测试.tasks.jsonl"));
});
