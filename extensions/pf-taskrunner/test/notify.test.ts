import assert from "node:assert/strict";
import { test } from "node:test";

import { completionContent, extensionContent } from "../src/notify.ts";
import type { TaskSnapshot } from "../src/types.ts";

/** 最小快照：只填被测文案读到的字段。 */
function snap(patch: Partial<TaskSnapshot> = {}): TaskSnapshot {
	return {
		taskId: "task-abc123-261213195431",
		carrier: "shell",
		status: "running",
		command: "bash scripts/check_arch.sh",
		cwd: "/repo",
		shell: "bash",
		startedAt: 1_000_000,
		outputPath: "/tmp/out.txt",
		outputBytes: 38,
		notified: false,
		...patch,
	};
}

test("结算文案：撞上声明值（hard == 声明）→ 点明 timeout cap", () => {
	const text = completionContent(
		snap({ status: "killed", signal: "SIGKILL", timeoutMs: 120_000, durationMs: 120_000 }),
	);
	assert.match(text, /killed/);
	assert.match(text, /It hit its 2m00s timeout cap; rerun with a larger timeout/);
	assert.doesNotMatch(text, /hard cap/, "没延长过就不该出现 hard cap 说法");
});

test("结算文案：延长后撞硬顶 → 同时报硬顶与模型自己的预估", () => {
	const text = completionContent(
		snap({ status: "killed", signal: "SIGKILL", timeoutMs: 120_000, capMs: 600_000, durationMs: 600_000 }),
	);
	// 会话 01a26f10：只说 killed 时模型拿同一个 120s 又试一遍
	assert.match(text, /It hit the 10m00s hard cap/);
	assert.match(text, /auto-extended once from your 2m00s estimate/);
});

test("结算文案：未声明 timeout 的 killed 不解释上限（不是模型算错）", () => {
	const text = completionContent(snap({ status: "killed", signal: "SIGKILL", durationMs: 600_000 }));
	assert.match(text, /killed/);
	assert.doesNotMatch(text, /cap/);
});

test("结算文案：预估 vs 实际——只在越过预估时点一句（免费教学）", () => {
	const short = completionContent(
		snap({ status: "completed", exitCode: 0, timeoutMs: 120_000, durationMs: 444_800 }),
	);
	assert.match(short, /Your 2m00s timeout estimate was short \(it ran 7m25s\)/);
	const exact = completionContent(
		snap({ status: "completed", exitCode: 0, timeoutMs: 500_000, durationMs: 3_100 }),
	);
	assert.doesNotMatch(exact, /estimate was short/);
});

test("结算文案：stopped 不报预估对照（分诊性 stop 不是估低，会话 01a272be 教训）", () => {
	// izo1rv 实景：模型调查脚本后主动 stop（130.7s > 声明 120s），报“估低了”
	// 是发错对象——分派变化不该被当成估算课。
	const stopped = completionContent(
		snap({ status: "stopped", timeoutMs: 120_000, durationMs: 130_658 }),
	);
	assert.doesNotMatch(stopped, /estimate was short/);
	// killed 同样不报（硬顶文案已点明，两句叠加是噪音）
	const killed = completionContent(
		snap({ status: "killed", signal: "SIGKILL", timeoutMs: 120_000, durationMs: 120_500 }),
	);
	assert.doesNotMatch(killed, /estimate was short/);
	// failed（真实错误自然结束）保留对照
	const failed = completionContent(
		snap({ status: "failed", exitCode: 1, timeoutMs: 120_000, durationMs: 130_000 }),
	);
	assert.match(failed, /estimate was short/);
});

test("结算文案：带输出尾巴时直接附在回执里；空/缺失不叫模型再读（2026-12-19 用户提议）", () => {
	const withTail = completionContent(snap({ status: "completed", exitCode: 0, durationMs: 1200 }), "line-49\nline-50");
	assert.match(withTail, /Last 50 lines of output:\nline-49\nline-50$/);
	assert.doesNotMatch(withTail, /Read the output file/);
	const noTail = completionContent(snap({ status: "completed", exitCode: 0, durationMs: 1200 }), null);
	assert.doesNotMatch(noTail, /Read the output file/);
	assert.doesNotMatch(noTail, /Last 50 lines of output/);
	assert.match(noTail, /Output: \/tmp\/out\.txt\n\(no output\)$/);
});

test("延长时间唤醒文案：说清已自动延长 + 明禁 stop 重派 + 结束回合是最省力选项", () => {
	const text = extensionContent(
		snap({ timeoutMs: 120_000, capMs: 600_000, startedAt: 1_000_000 }),
		1_000_000 + 120_000,
	);
	assert.match(text, /is still running/);
	assert.match(text, /your 2m00s timeout estimate expired/);
	assert.match(text, /auto-extended once to a 10m00s hard cap/);
	assert.match(text, /2m00s elapsed/);
	// 护栏 2：只禁「因估算过期就 stop 重派」，真卡死时 stop 是正确动作（2026-12-13 二改）
	assert.match(text, /do not stop it just for that/);
	assert.match(text, /If you think it is genuinely stuck \(a network wait, a file lock, an endless loop\), stop it with bash_bg_task stop/);
	assert.match(text, /rerun it bounded \(e\.g\. `timeout 60 <cmd>`\)/);
	// 护栏 1：结束回合是最省力选项
	assert.match(text, /nothing to answer here, you will be woken when it settles/);
	assert.match(text, /Output: \/tmp\/out\.txt\n\(no output so far\)$/);
	const withTail = extensionContent(snap({ timeoutMs: 120_000, capMs: 600_000, startedAt: 1_000_000 }), 1_120_000, "waiting on download");
	assert.match(withTail, /Last 50 lines of output so far:\nwaiting on download$/);
});
