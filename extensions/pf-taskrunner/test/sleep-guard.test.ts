import assert from "node:assert/strict";
import { test } from "node:test";

import { FOREGROUND_SLEEP_MIN_SECONDS } from "../src/constants.ts";
import { evaluateForegroundSleep, evaluateForegroundTimeout, splitTopLevel } from "../src/sleep-guard.ts";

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
