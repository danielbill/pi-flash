import assert from "node:assert/strict";
import { test } from "node:test";

import {
	classifyNoopTick,
	classifyRunningOutputPoll,
	classifyRunningOutputRead,
	noopStopReason,
} from "../src/noop-wait.ts";

const tick = (command: string) => classifyNoopTick(command, { posixShell: true });
const notTick = (command: string) => classifyNoopTick(command, { posixShell: true }) === null;

test("分类：echo 变体全是空转（真机 01a24f51 实录形态）", () => {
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
	assert.ok(tick("sleep 3"), "<25s 的 sleep 是 sleep 闸放行的残余，也是空转");
	assert.ok(tick("sleep 24.9"));
	assert.ok(tick("exit 0"), "exit 0：会话 01a27bd0 实录的钻空");
	assert.ok(tick("exit"));
	assert.ok(tick("cd /tmp && exit 0"), "剥前导 cd 后仍认 exit");
	assert.ok(tick("echo . > /dev/null"), "重定向剥掉后判定（自限：有副作用的 echo 理论上算）");
	assert.ok(tick("  echo .  "), "首尾空白归一");
	assert.ok(tick("# waiting\necho ."), "注释先剥");
});

test("分类：产生外部状态信息的命令永不判空转", () => {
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
	// `cd … && echo .` 恒为两条 → 零空转 → 闸从未咬合（实测 10 次全漏）。
	assert.equal(tick(`${P} && echo ok`), `${P} && echo ok`);
	assert.equal(tick(`${P} && echo .`), `${P} && echo .`);
	assert.equal(tick(`${P}; echo .`), `${P}; echo .`);
	assert.ok(tick(`${P} && true`));
	assert.ok(tick(`${P} && sleep 20`), "<25s 的 sleep 仍是空转（≥25s 归 sleep 闸）");
	// 剥完仍是真工作：不误判
	assert.ok(notTick(`${P} && ls`));
	assert.ok(notTick(`${P} && echo a; ls`), "剥前缀后仍是多元素：混真工作不算");
	assert.ok(notTick("cd"), "裸 cd 本体不是空转");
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

test("read 轮询分类：路径含在跑任务 taskId 算轮询，否则不算（会话 01a28b35 实录）", () => {
	const running = [{ taskId: "task-nupyh4-261219061232" }];
	assert.equal(
		classifyRunningOutputRead(
			"C:\\Users\\x\\sess.tasks\\task-nupyh4-261219061232.out",
			running,
		),
		"task-nupyh4-261219061232",
	);
	assert.equal(
		classifyRunningOutputRead("c:/users/x/sess.tasks/TASK-NUPYH4-261219061232.OUT", running),
		"task-nupyh4-261219061232",
		"大小写归一",
	);
	assert.equal(classifyRunningOutputRead("D:/ai_workspace/pi-flash/src/main.ts", running), null, "普通文件放行");
	assert.equal(classifyRunningOutputRead("", running), null);
	assert.equal(classifyRunningOutputRead("task-nupyh4-261219061232.out", []), null, "无等待语境放行");
});

test("拦截理由：空转只禁；轮询给简短出路且不暴露间隔", () => {
	const noop = noopStopReason("no-op");
	assert.equal(noop, "Blocked: no-op command is not allowed.");
	assert.doesNotMatch(noop, /turn|END|tick|note|Do real work|because|please/i);
	const poll = noopStopReason("poll");
	assert.equal(poll, "Blocked: do not check a running task's output frequently — do real work or just wait.");
	assert.doesNotMatch(poll, /minute|second|\b60\b|tick|note|because|please/i);
});
