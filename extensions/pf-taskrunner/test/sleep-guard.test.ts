import assert from "node:assert/strict";
import { test } from "node:test";

import { FOREGROUND_SLEEP_MIN_SECONDS } from "../src/constants.ts";
import { evaluateForegroundSleep, evaluateForegroundTimeout, evaluateNoopWait, splitTopLevel } from "../src/sleep-guard.ts";

const block = (command: string) =>
	evaluateForegroundSleep(command, { posixShell: true });
const allow = (command: string) =>
	evaluateForegroundSleep(command, { posixShell: true }) === null;

test("阈值：25 拦住，24.9 放行，常量与 run_async 描述同源", () => {
	assert.equal(FOREGROUND_SLEEP_MIN_SECONDS, 25);
	assert.equal(block("sleep 25")?.seconds, 25);
	assert.equal(block("sleep 300")?.seconds, 300);
	assert.ok(allow("sleep 24,9".replace(",", "."))); // 24.9
	assert.ok(allow("sleep 24"));
	assert.ok(allow("sleep 0.5"));
	assert.ok(allow("sleep .5"));
});

test("描述格式照 zcode：standalone / followed by", () => {
	assert.equal(block("sleep 30")?.description, "standalone sleep 30");
	assert.equal(
		block("sleep 30 && echo done")?.description,
		"sleep 30 followed by: echo done",
	);
	assert.equal(
		block("sleep 30; echo done")?.description,
		"sleep 30 followed by: echo done",
	);
	assert.match(block("sleep 30")?.reason ?? "", /^Blocked: standalone sleep 30\./);
	assert.match(block("sleep 30")?.reason ?? "", /run_async with an until-loop/);
	assert.match(
		block("sleep 30")?.reason ?? "",
		/Do not chain shorter sleeps to work around this block\./,
	);
});

test("四条绕过路径：后台符/重定向/注释/数值归一都按 sleep 判", () => {
	assert.ok(block("sleep 30 &"));
	assert.ok(block("sleep 30 > /dev/null"));
	assert.ok(block("sleep 30 >/dev/null 2>&1"));
	assert.ok(block("# note\nsleep 30"));
	assert.ok(block("sleep 0025"));
	assert.ok(block("sleep 25.0"));
	assert.ok(block("  sleep 30  "));
});

test("自限：只查第一个顶层元素、非裸 sleep 一律放行", () => {
	assert.ok(allow("echo a; sleep 30"));
	assert.ok(allow("cd /tmp\nsleep 30"));
	assert.ok(allow("FOO=1 sleep 30"));
	assert.ok(allow("/bin/sleep 30"));
	assert.ok(allow("timeout 40 sleep 30"));
	assert.ok(allow("time sleep 30"));
	assert.ok(allow("echo sleep 30"));
	assert.ok(allow("sleep 25s"));
	assert.ok(allow("sleep -1"));
	assert.ok(allow("sleep 30s && echo x"));
});

test("引号/子 shell/控制结构按原文判（不就范成字符串启发式）", () => {
	assert.ok(allow("(sleep 30)"));
	assert.ok(allow("{ sleep 30; }"));
	assert.ok(allow("if true; then sleep 30; fi"));
	// 引号包裹的首词仍是 sleep：unquote 后按 sleep 判（与 zcode 词法一致）
	assert.ok(block("\"sleep\" 30"));
	assert.equal(block("\"sleep\" 30")?.seconds, 30);
});

test("非 Bash 方言放行（until 循环不可用，拦了给不出替代）+ 后台不可用放行", () => {
	assert.equal(
		evaluateForegroundSleep("sleep 300", { posixShell: false }),
		null,
	);
	assert.equal(
		evaluateForegroundSleep("sleep 300", {
			posixShell: true,
			backgroundAvailable: false,
		}),
		null,
	);
});

test("超长命令按整条原文判（不再切分）", () => {
	const padded = `true; echo ${"x".repeat(10_001)}; sleep 30`;
	// 首元素是 true → 放行；切分与不切分结论一致
	assert.ok(allow(padded));
	const direct = `${" ".repeat(10_001)}sleep 30`;
	assert.equal(block(direct)?.seconds, 30);
});

test("空命令/纯注释放行", () => {
	assert.ok(allow(""));
	assert.ok(allow("   "));
	assert.ok(allow("# just a comment"));
	assert.ok(allow("# a\n# b\n"));
});

test("timeout 闸：显式 >25 拦，25/缺省/非法值放行（非法值交 pi 原生报错）", () => {
	assert.equal(evaluateForegroundTimeout(26)?.seconds, 26);
	assert.equal(evaluateForegroundTimeout(1200)?.seconds, 1200);
	assert.equal(evaluateForegroundTimeout(25), null);
	assert.equal(evaluateForegroundTimeout(24.9), null);
	assert.equal(evaluateForegroundTimeout(undefined), null);
	assert.equal(evaluateForegroundTimeout("1200"), null); // 非数字：交 pi 原生报 Invalid timeout
	assert.equal(evaluateForegroundTimeout(0), null);
	assert.equal(evaluateForegroundTimeout(-5), null);
	assert.equal(evaluateForegroundTimeout(Number.NaN), null);
	assert.equal(evaluateForegroundTimeout(Number.POSITIVE_INFINITY), null);
});

test("timeout 闸文案：带阈值、给出路（run_async / 快命令不带显式 timeout）", () => {
	const reason = evaluateForegroundTimeout(1200)?.reason ?? "";
	assert.match(reason, /timeout of 1200s exceeds the 25s foreground limit/);
	assert.match(reason, /run_async/);
	assert.match(reason, /without an explicit timeout/);
});

test("splitTopLevel：保留引号内分隔符，深度内不切", () => {
	assert.deepEqual(splitTopLevel("a; b && c | d"), ["a", "b", "c", "d"]);
	assert.deepEqual(splitTopLevel("echo 'a;b'; sleep 1"), ["echo 'a;b'", "sleep 1"]);
	assert.deepEqual(splitTopLevel("echo \"a && b\" && sleep 1"), [
		'echo "a && b"',
		"sleep 1",
	]);
	assert.deepEqual(splitTopLevel("(a; b); c"), ["(a; b)", "c"]);
});

// ---- 空转闸（echo 毛病）：等待语境里的裸 echo，行为级第三闸 ----

const noopBlock = (command: string, timeout?: unknown, hasRunningTask = true) =>
	evaluateNoopWait(command, timeout, { posixShell: true, hasRunningTask });
const noopAllow = (command: string, timeout?: unknown, hasRunningTask = true) =>
	noopBlock(command, timeout, hasRunningTask) === null;

test("空转闸：等待语境里的裸 echo 拦，报错点名结束回合 + 禁替代原语", () => {
	// 真机原样：run_async 运行中 + timeout:15（模型把 timeout 当等待时长）
	const blocked = noopBlock("echo wait-capture3", 15, true);
	assert.match(blocked?.description ?? "", /bare echo with timeout 15s/);
	assert.match(blocked?.reason ?? "", /returns instantly and waits for nothing/);
	assert.match(blocked?.reason ?? "", /kill-cap, not a sleep/);
	assert.match(blocked?.reason ?? "", /end your turn/);
	assert.match(blocked?.reason ?? "", /true, pwd, date, short sleeps/);
	// 信号二：无 running 任务但带显式 timeout，同一供词照拦
	assert.match(noopBlock("echo hi", 15, false)?.reason ?? "", /bare echo/);
	// 无 timeout 参数
	assert.equal(noopBlock("echo hi", undefined, true)?.description, "bare echo (no-op)");
});

test("空转闸：无等待语境（无 running、无 timeout）放行——测工具的裸 echo 不误伤", () => {
	assert.ok(noopAllow("echo hi", undefined, false));
	assert.ok(noopAllow("echo probe", 0, false)); // ≤0 不是合法 timeout，不算供词
	assert.ok(noopAllow("echo hi", "15", false)); // 字符串 timeout 交 pi 原生报错，不当信号
	assert.ok(noopAllow("", undefined, true));
});

test("空转闸：有真实副作用的 echo 放行（重定向 / 管道 / 多元素 / 命令替换）", () => {
	assert.ok(noopAllow("echo a > f.txt", 15, true));
	assert.ok(noopAllow("echo a >> f.txt", undefined, true));
	assert.ok(noopAllow("echo a 2>/dev/null", undefined, true)); // 自限：fd 重定向不细判
	assert.ok(noopAllow("echo a 2>&1", undefined, true));
	assert.ok(noopAllow("echo hi | tee x", 15, true)); // 管道 = 多顶层元素
	assert.ok(noopAllow("cd x && echo hi", 15, true));
	assert.ok(noopAllow("echo a; echo b", 15, true));
	assert.ok(noopAllow("echo $(date)", 15, true)); // 自限：命令替换可能有副作用
	assert.ok(noopAllow("echo `date`", 15, true));
});

test("空转闸：只认裸 echo 首词；引号包裹照拦；其他原语 v1 不拦", () => {
	assert.ok(noopBlock('"echo" hi', undefined, true));
	assert.ok(noopBlock("'echo' hi", undefined, true));
	assert.ok(noopBlock("echo", undefined, true));
	assert.ok(noopBlock("echo -n hi", undefined, true));
	assert.ok(noopBlock("echo $HOME", undefined, true)); // 变量展开仍是无副作用打印
	assert.ok(noopAllow("/bin/echo hi", undefined, true)); // 路径 echo 放行（自限，同 sleep 只认裸词）
	assert.ok(noopAllow("true", 15, true)); // 其他 no-op 原语靠教学文案点名，不加关键词
	assert.ok(noopAllow("printf hi", 15, true));
});

test("空转闸：非 bash 方言放行", () => {
	assert.equal(evaluateNoopWait("echo hi", 15, { posixShell: false, hasRunningTask: true }), null);
});
