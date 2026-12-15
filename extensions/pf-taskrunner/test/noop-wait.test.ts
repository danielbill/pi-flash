import assert from "node:assert/strict";
import { test } from "node:test";

import { NOOP_TICK_BLOCK_AT } from "../src/constants.ts";
import {
	classifyNoopTick,
	classifyRunningOutputPoll,
	noopBlockReason,
	noopTickNote,
	NoopTickTracker,
	pollTickNote,
	runningTasksSummary,
} from "../src/noop-wait.ts";

const tick = (command: string) => classifyNoopTick(command, { posixShell: true });
const notTick = (command: string) => classifyNoopTick(command, { posixShell: true }) === null;

test("常量：第 3 次连续刻度拦（先教后拦）", () => {
	assert.equal(NOOP_TICK_BLOCK_AT, 3);
});

test("分类：echo 变体全是刻度（真机 01a24f51 实录形态）", () => {
	assert.equal(tick("echo"), "echo");
	assert.equal(tick("echo ."), "echo .");
	assert.equal(tick("echo wait-for-tests"), "echo wait-for-tests");
	assert.equal(tick("echo 'waiting for tests'"), "echo 'waiting for tests'");
	assert.equal(tick(`echo "x"`), `echo "x"`);
});

test("分类：其余无信息增益原语", () => {
	assert.ok(tick("printf x"));
	assert.ok(tick("true"));
	assert.ok(tick("false"));
	assert.ok(tick(":"));
	assert.ok(tick("pwd"));
	assert.ok(tick("date"));
	assert.ok(tick("hostname"));
	assert.ok(tick("whoami"));
	assert.ok(tick("sleep 3"), "<25s 的 sleep 是 sleep 闸放行的残余，也是刻度");
	assert.ok(tick("sleep 24.9"));
	assert.ok(tick("exit 0"), "exit 0：会话 01a27bd0 实录的钻空（不在表里→放行且清台账）");
	assert.ok(tick("exit"));
	assert.ok(tick("cd /tmp && exit 0"), "剥前导 cd 后仍认 exit");
	assert.ok(tick("echo . > /dev/null"), "重定向剥掉后判定（自限：有副作用的 echo 理论上算）");
	assert.ok(tick("  echo .  "), "首尾空白归一");
	assert.ok(tick("# waiting\necho ."), "注释先剥");
});

test("分类：产生外部状态信息的命令永不判刻度", () => {
	assert.ok(notTick("ls"));
	assert.ok(notTick("grep -rn foo src/"));
	assert.ok(notTick("cat out.txt"));
	assert.ok(notTick("git status --porcelain"));
	assert.ok(notTick("cargo test"));
	assert.ok(notTick("echo a; ls"), "混了真工作的多元素命令不算");
	assert.ok(notTick("echo a && grep x f"));
});

test("分类：前导 cd 前缀剥掉后判本体（会话 01a26e78 教训）", () => {
	const P = "cd D:/ai_workspace/pi-flash";
	// 本仓模型的 bash 调用几乎全带 cd 前缀：旧实现要求「恰好一条简单命令」，
	// `cd … && echo .` 恒为两条 → 零刻度 → 闸从未咬合（实测 10 次全漏）。
	assert.equal(tick(`${P} && echo ok`), `${P} && echo ok`);
	assert.equal(tick(`${P} && echo .`), `${P} && echo .`);
	assert.equal(tick(`${P}; echo .`), `${P}; echo .`);
	assert.ok(tick(`${P} && true`));
	assert.ok(tick(`${P} && sleep 20`), "<25s 的 sleep 仍是刻度（≥25s 归 sleep 闸）");
	// 剥完仍是真工作：不误判
	assert.ok(notTick(`${P} && ls`));
	assert.ok(notTick(`${P} && echo a; ls`), "剥前缀后仍是多元素：混真工作不算");
	assert.ok(notTick("cd"), "裸 cd 本体不是刻度");
	// 非 cd 的前导元素不剥（`echo a; sleep 20` 仍按旧的「第一个元素」口径放行）
	assert.ok(notTick("echo a; sleep 20"));
});

test("分类：边界放行（自限）", () => {
	assert.ok(notTick("sleep 25s"), "带单位不认（与 sleep 闸同口径）");
	assert.ok(notTick("sleep .5"), "`.5` 不认");
	assert.ok(notTick("/bin/echo x"), "路径前缀不认");
	assert.ok(tick("ECHO x"), "首词大小写归一：bash 里瞬时报错同样是空转");
});

test("分类：非 Bash 方言 / 空命令 / 超长命令放行", () => {
	assert.equal(classifyNoopTick("echo .", { posixShell: false }), null);
	assert.equal(tick(""), null);
	assert.equal(tick("   "), null);
	assert.equal(tick("# only a comment"), null);
	assert.equal(tick("echo " + "x".repeat(10_001)), null);
});

test("台账：第 1–2 次放行、第 3 次拦、非刻度清零、历史封顶", () => {
	const tracker = new NoopTickTracker();
	const v1 = tracker.record("", "echo a");
	assert.deepEqual({ count: v1.count, blocked: v1.blocked }, { count: 1, blocked: false });
	const v2 = tracker.record("", "echo .");
	assert.deepEqual({ count: v2.count, blocked: v2.blocked }, { count: 2, blocked: false });
	const v3 = tracker.record("", "true");
	assert.equal(v3.blocked, true);
	assert.equal(v3.count, 3);
	assert.deepEqual(v3.history, ["echo a", "echo .", "true"]);

	tracker.reset(""); // 非刻度命令经过
	const v4 = tracker.record("", "pwd");
	assert.deepEqual({ count: v4.count, blocked: v4.blocked }, { count: 1, blocked: false });

	for (let i = 0; i < 10; i++) tracker.record("", "echo .");
	assert.equal(tracker.record("", "echo .").history.length <= 5, true, "历史封顶，拦文案不点名无限长");

	tracker.resetAll(); // 任务结算
	assert.equal(tracker.peek("").count, 0);
});

test("文案：注解点名命令/次数/running/出路，拦截点名历史", () => {
	const note = noopTickNote("echo .", 2, "task_abcd1234 cargo test (1m21s)");
	assert.match(note, /`echo \.`/);
	assert.match(note, /tick 2/);
	assert.match(note, /cargo test \(1m21s\)/);
	assert.match(note, /END YOUR TURN/);
	assert.match(note, /blocked/);

	const tracker = new NoopTickTracker();
	tracker.record("", "echo wait-for-tests");
	tracker.record("", "echo .");
	const v = tracker.record("", "echo .");
	const reason = noopBlockReason("echo .", v, "task_abcd1234 cargo test (2m01s)");
	assert.match(reason, /^Blocked: `echo \.` is your 3rd consecutive no-op/);
	assert.match(reason, /echo wait-for-tests/);
	assert.match(reason, /End your turn now/);
});

test("轮询分类：带在跑任务 taskId 的命令算轮询，不带/无任务不算（会话 01a27bd0）", () => {
	const running = [
		{ taskId: "task-j4bfql-261216070339" },
		{ taskId: "task-tyfstk-261216070405" },
	];
	const opts = { posixShell: true };
	const poll = (command: string) => classifyRunningOutputPoll(command, running, opts);
	assert.equal(
		poll(`tail -3 "C:\\Users\\x\\sess.tasks\\task-j4bfql-261216070339.out"`),
		"task-j4bfql-261216070339",
	);
	assert.equal(poll("cat task-tyfstk-261216070405.out"), "task-tyfstk-261216070405");
	assert.equal(poll("cd D:/ai_workspace/pi-flash && tail -2 TASK-J4BFQL-261216070339.out"), "task-j4bfql-261216070339", "大小写归一");
	assert.equal(poll("tail -3 out.log"), null, "不带 taskId 不算轮询");
	assert.equal(poll("ls"), null);
	assert.equal(poll("echo task-j4bfql-261216070339"), "task-j4bfql-261216070339", "带 taskId 即归类（空转另外自己归 no-op）");
	assert.equal(classifyRunningOutputPoll("cat task-j4bfql-261216070339.out", running, { posixShell: false }), null, "非 Bash 方言放行");
	assert.equal(classifyRunningOutputPoll("", running, opts), null);
});

test("文案：轮询注解/拦截点名 task 与 poll（与 no-op 词面区分）", () => {
	const note = pollTickNote("tail -3 …task-j4bfql.out", "task-j4bfql-261216070339", 1, "task-j4bfql cargo check (1m1s)");
	assert.match(note, /is a poll/);
	assert.match(note, /running task task-j4bfql/);
	assert.match(note, /poll tick 1/);
	assert.match(note, /END YOUR TURN/);
	const tracker = new NoopTickTracker();
	tracker.record("", "echo a");
	tracker.record("", "echo b");
	const v = tracker.record("", "tail -3 …task-j4bfql.out");
	const reason = noopBlockReason("tail -3 …task-j4bfql.out", v, "task-j4bfql cargo check (1m1s)", "poll");
	assert.match(reason, /^Blocked: `tail -3 …task-j4bfql\.out` is your 3rd consecutive poll/);
	assert.match(reason, /Polls cannot wait/);
	assert.match(reason, /End your turn now/);
});

test("running 摘要：短 id + 单行命令 + 时长", () => {
	const now = 1_000_000;
	const summary = runningTasksSummary(
		[
			{ taskId: "task-b1ofuk-261210223728", command: "cargo test\n--release", startedAt: now - 81_000 },
			{ taskId: "task_abcd1234-0000", command: "cargo build", startedAt: now - 40_000 },
			{ taskId: "task_efef5678-1111", command: "x".repeat(80), startedAt: now - 5_000 },
		],
		now,
	);
	assert.match(summary, /task-b1ofuk cargo test --release \(1m21s\)/, "新格式短 id 只留随机段");
	assert.match(summary, /task_abcd1234 cargo build \(40s\)/, "旧 UUID 格式重放仍截短");
	assert.match(summary, /task_efef5678/);
	assert.ok(summary.includes("…"), "长命令截断");
	// 现行无时间戳格式（task-<rand6>）本身即短 id，原样透传
	const bare = runningTasksSummary([{ taskId: "task-b2ofuk", command: "echo hi", startedAt: now - 2_000 }], now);
	assert.match(bare, /task-b2ofuk echo hi \(2s\)/, "现行无时间戳格式原样透传");
	assert.equal(runningTasksSummary([], now), "");
	// 已自动延长的任务带指向（决策 #21 护栏 4）：闸开启时模型最该知道「已延过时，等它」
	const extended = runningTasksSummary(
		[
			{
				taskId: "task-abc123-261213195431",
				command: "bash scripts/check_arch.sh",
				startedAt: now - 130_000,
				timeoutMs: 120_000,
				capMs: 600_000,
			},
		],
		now,
	);
	assert.match(extended, /\(2m10s, auto-extended — let it finish\)/);
	// 未延长的不带这句（避免每条任务都变成提醒）
	const plain = runningTasksSummary(
		[{ taskId: "task-plain", command: "cargo build", startedAt: now - 5_000, timeoutMs: 600_000 }],
		now,
	);
	assert.doesNotMatch(plain, /auto-extended/);
});
