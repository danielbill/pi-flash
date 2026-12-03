import assert from "node:assert/strict";
import { test } from "node:test";

import { STALL_BACKOFF_CAP_EXP, STALL_NOTIFY_BACKOFF, STALL_NOTIFY_MS } from "../src/constants.ts";
import { evalStall, initStall, stallBackoff, stallThreshold } from "../src/stall.ts";

// 纯逻辑钉时间行为：nowMono 由测试给，不依赖真实时钟/2s tick。

test("默认阈值与退避读 constants（勿散改：文案与阈值同源）", () => {
	assert.equal(stallThreshold({}), STALL_NOTIFY_MS);
	assert.equal(stallBackoff({}), STALL_NOTIFY_BACKOFF);
	assert.equal(stallThreshold({ thresholdMs: 123 }), 123);
});

test("零增长未到阈值：不 fire，状态原样", () => {
	const st = initStall(0, 1_000, { thresholdMs: 300 });
	const d = evalStall(st, 0, 1_200, { thresholdMs: 300 });
	assert.equal(d.fire, false);
	assert.equal(d.grew, false);
	assert.equal(d.stalledMs, 200);
	assert.equal(d.next, st, "未 fire 时返回同一状态对象");
});

test("到阈值即 fire：stalledMs 从上次增长起算，下一扇窗按指数退避拉宽", () => {
	const st = initStall(0, 1_000, { thresholdMs: 300, backoff: 2 });
	const d1 = evalStall(st, 0, 1_350, { thresholdMs: 300, backoff: 2 });
	assert.equal(d1.fire, true);
	assert.equal(d1.stalledMs, 350);
	assert.equal(d1.next.notifies, 1);
	assert.equal(d1.next.nextAtMono, 1_350 + 300 * 2, "第 1 次退避：threshold × backoff^1");

	const d2 = evalStall(d1.next, 0, 1_360, { thresholdMs: 300, backoff: 2 });
	assert.equal(d2.fire, false, "退避窗内不重复叫");
	const d3 = evalStall(d2.next, 0, 1_360 + 300 * 4, { thresholdMs: 300, backoff: 2 });
	assert.equal(d3.fire, true);
	assert.equal(d3.next.notifies, 2);
	assert.equal(d3.next.nextAtMono, 1_360 + 300 * 4 + 300 * 4, "第 2 次退避：threshold × backoff^2");
});

test("退避指数封顶：间隔不会涨成天文数字", () => {
	let st = initStall(0, 0, { thresholdMs: 100, backoff: 2 });
	let now = 0;
	for (let i = 0; i < STALL_BACKOFF_CAP_EXP + 3; i++) {
		now += 10 * 60_000; // 每次跳 10 分钟，必过窗
		const d = evalStall(st, 0, now, { thresholdMs: 100, backoff: 2 });
		assert.equal(d.fire, true);
		st = d.next;
	}
	const lastGap = st.nextAtMono - now;
	const capGap = 100 * Math.pow(2, STALL_BACKOFF_CAP_EXP);
	assert.equal(lastGap, capGap, "封顶后间隔恒为 threshold × backoff^cap");
});

test("任何字节增长即重置：窗口重开、退避归零、永不 fire", () => {
	let st = initStall(0, 0, { thresholdMs: 300, backoff: 2 });
	const fired = evalStall(st, 0, 400, { thresholdMs: 300, backoff: 2 });
	assert.equal(fired.fire, true);
	st = fired.next; // notifies = 1
	const grew = evalStall(st, 10, 500, { thresholdMs: 300, backoff: 2 });
	assert.equal(grew.fire, false);
	assert.equal(grew.grew, true);
	assert.equal(grew.next.notifies, 0, "退避归零");
	assert.equal(grew.next.nextAtMono, 500 + 300, "窗口从增长时刻重开");
	const quiet = evalStall(grew.next, 10, 700, { thresholdMs: 300, backoff: 2 });
	assert.equal(quiet.fire, false, "重开后的新窗未满不叫");
});

test("bytes 回退（文件被清理等）不算增长，也不误 fire 成两份状态", () => {
	const st = initStall(100, 0, { thresholdMs: 300 });
	const d = evalStall(st, 50, 400, { thresholdMs: 300 });
	assert.equal(d.grew, false);
	assert.equal(d.fire, true, "距上次增长已过窗：照常叫（lastGrowth 未动）");
	assert.equal(d.next.lastBytes, 50, "状态跟走实际字节数");
});
