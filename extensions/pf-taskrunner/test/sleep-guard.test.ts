import assert from "node:assert/strict";
import { test } from "node:test";

import { FOREGROUND_SLEEP_MIN_SECONDS } from "../src/constants.ts";
import { FOREGROUND_BUDGET_SECONDS, TO_ASYNC_TIMER_IMMEDIATE_SECONDS } from "../src/constants.ts";
import { evaluateForegroundSleep, splitTopLevel } from "../src/sleep-guard.ts";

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
	assert.match(block("sleep 30")?.reason ?? "", /use an until-loop in bash/);
	assert.match(
		block("sleep 30")?.reason ?? "",
		/Do not chain shorter sleeps to work around this block\./,
	);
});

test("建议文案分叉：已有后台任务在跑就只教「结束回合」，不再教 until-loop（会话 01a27bd0 教训）", () => {
	// 旧文案无条件地教 until-loop：模型 4 秒后照做，起了一个后台「监听器」任务
	// 盯刚转后台的编译，多占一个任务 + 多一条唤醒 + 自责 3 次 tail 轮询。
	const withRunning = evaluateForegroundSleep("sleep 60 && cat out.txt", {
		posixShell: true,
		runningBackgroundTasks: true,
	});
	assert.ok(withRunning);
	assert.match(withRunning.reason, /^Blocked: sleep 60 followed by: cat out\.txt\./);
	assert.match(withRunning.reason, /A background task is already running/);
	assert.match(withRunning.reason, /end your turn now/);
	assert.doesNotMatch(withRunning.reason, /until-loop/, "有任务在跑时不得再教 until-loop");
	assert.match(withRunning.reason, /Do not chain shorter sleeps to work around this block\./);
	// 无后台任务：保留 until-loop 建议（等外部条件的合法写法）
	const noRunning = evaluateForegroundSleep("sleep 60", { posixShell: true });
	assert.match(noRunning?.reason ?? "", /use an until-loop in bash/);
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

test("前导 cd 前缀：剥掉后按本体判（会话 01a26e78 教训）", () => {
	const P = "cd D:/ai_workspace/pi-flash";
	// 本仓模型的 bash 调用几乎全带 cd 前缀：不剥则闸恒不咬合（旧行为=MISS）
	assert.ok(block(`${P} && sleep 45`));
	assert.ok(block(`${P}; sleep 30`));
	assert.ok(block(`cd /tmp\nsleep 30`));
	assert.equal(block(`${P} && sleep 45`)?.seconds, 45);
	// 剥完首元素仍是真工作：放行（不误伤长命令）
	assert.ok(allow(`${P} && npm install && sleep 30`));
	assert.ok(allow(`${P} && ls && sleep 30`));
	// 阈值以下与裸命令同判
	assert.ok(allow(`${P} && sleep 5`));
});

test("自限：剥前导 cd 后只查第一个顶层元素、非裸 sleep 一律放行", () => {
	assert.ok(allow("echo a; sleep 30"));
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

test("闸门面：只剩 sleep 一道硬闸；预算闸、空转闸不得复活", async () => {
	// 2026-12-06 终版：参数级闸全部删除。预算闸只能拦「声明」，模型不写
	// timeout 就绕过（真机那个 `bash capture.py` 就没写），现在由
	// bash-override 接管执行权、到预算真转后台。
	const mod = await import("../src/sleep-guard.ts");
	assert.equal("evaluateForegroundSleep" in mod, true);
	assert.equal("evaluateForegroundBudget" in mod, false, "预算闸应已删除（接管取代拦截）");
	assert.equal("evaluateForegroundTimeout" in mod, false);
	assert.equal("evaluateNoopWait" in mod, false, "空转闸不应复活（无界枚举 + 可绕）");
	// 阻塞预算默认 15s（2026-12-06 用户两轮拍板：两档制，0 = 直接异步），
	// 只用作等待上限；120s 是 zcode 自己的 bash timeout 缺省值，不再当阻塞窗口用
	assert.equal(FOREGROUND_BUDGET_SECONDS, 15);
	assert.equal(TO_ASYNC_TIMER_IMMEDIATE_SECONDS, 0);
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
