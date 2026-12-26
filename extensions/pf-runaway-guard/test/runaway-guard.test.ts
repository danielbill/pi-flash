import assert from "node:assert/strict";
import { test } from "node:test";

import { DEFAULT_THRESHOLDS, countWhitespace, createTracker, feed, fmtBytes, verdict } from "../src/detect.ts";
import pfRunawayGuard, { notifyText, retryMessage } from "../src/index.ts";
import type { GuardRule, GuardSample } from "../src/rule.ts";
import { DEFAULT_RULES } from "../src/rules.ts";
import type { ExtensionContext } from "@earendil-works/pi-coding-agent";

// ---------------------------------------------------------------------------
// countWhitespace
// ---------------------------------------------------------------------------

test("countWhitespace: ASCII 空白各算 1", () => {
	assert.equal(countWhitespace(" \t\r\n"), 4);
	assert.equal(countWhitespace("abc"), 0);
	assert.equal(countWhitespace(""), 0);
});

test("countWhitespace: JSON 转义 \\n \\t \\r 两字符算 2（12-21 bash 事故的写法）", () => {
	assert.equal(countWhitespace("\\n"), 2);
	assert.equal(countWhitespace("\\t"), 2);
	assert.equal(countWhitespace("\\r"), 2);
	assert.equal(countWhitespace("    \\n"), 6, "4 空格 + \\n = 6");
});

test("countWhitespace: 裸换行算 1（12-26 edit 事故的写法）", () => {
	assert.equal(countWhitespace("\n        \n\n\n"), 12);
});

test("countWhitespace: `\\\\` 是字面反斜杠，不能把后面的 n 当转义", () => {
	assert.equal(countWhitespace("\\\\n"), 0, "\\\\ + n 是字面 \\ 和字母 n，零空白");
	assert.equal(countWhitespace("\\\\n\\\\n"), 0);
	assert.equal(countWhitespace("x\\\\\\ny"), 2, "x \\\\ \\n y：只有 \\n 算 2");
});

test("countWhitespace: 孤立反斜杠不计", () => {
	assert.equal(countWhitespace("\\"), 0);
	assert.equal(countWhitespace("a\\"), 0);
	assert.equal(countWhitespace("\\u4e2d"), 0, "\\u 转义不是空白");
});

// ---------------------------------------------------------------------------
// feed / verdict
// ---------------------------------------------------------------------------

/** 喂一整段（按 step 切成小 delta，模拟流式）。 */
function feedAll(t: ReturnType<typeof createTracker>, text: string, step = 7): void {
	for (let i = 0; i < text.length; i += step) feed(t, text.slice(i, i + step), DEFAULT_THRESHOLDS.tailWindow);
}

test("verdict: 累计不过软门槛一律 null（哪怕全是空白）", () => {
	const t = createTracker();
	feedAll(t, "\\n".repeat(400)); // 800 字节 < 1K
	assert.equal(verdict(t, DEFAULT_THRESHOLDS), null);
});

test("verdict: 过软门槛但窗口空白占比不够 → null（正经中文 Markdown）", () => {
	const para = "## 二、行业大盘：周期拐点已确认\\n\\n**全球与中国的位置**：\\n- 2025 年全球机床产值 761 亿欧元，同比 -2.8%\\n- 中国一枝独秀\\n\\n";
	const t = createTracker();
	feedAll(t, para.repeat(300)); // ~70 字 × 300 ≈ 21K，过门槛
	assert.ok(t.bytes >= DEFAULT_THRESHOLDS.softTotal);
	const ws = countWhitespace(t.tail) / t.tail.length;
	assert.ok(ws < 0.5, `正经 Markdown 窗口空白占比应远低于阈值，实际 ${ws}`);
	assert.equal(verdict(t, DEFAULT_THRESHOLDS), null);
});

test("verdict: 过软门槛、窗口空白占比不够 → null（英文代码）", () => {
	const code = "function foo(a, b) {\\n  const x = a + b;\\n  return x * 2;\\n}\\n\\nfoo(1, 2);\\n";
	const t = createTracker();
	feedAll(t, code.repeat(60));
	assert.equal(verdict(t, DEFAULT_THRESHOLDS), null);
});

test("verdict: 12-21 bash 事故原文模式 → whitespace", () => {
	// rg -n "    \n    \n    \n ... 原文 780KB，这里取 20K 足以命中
	const t = createTracker();
	feedAll(t, '{"command":"rg -n "' + "    \\n".repeat(3400));
	const v = verdict(t, DEFAULT_THRESHOLDS);
	assert.ok(v?.kind === "whitespace", JSON.stringify(v));
	assert.ok(v.tailWsRatio === 1, `应 100% 空白，实际 ${v.tailWsRatio}`);
});

test("verdict: 12-26 edit 事故原文模式 → whitespace", () => {
	const head = '{"edits":[{"newText": "## 二、行业大盘\\n\\n**全球**：\\n- 数据 A\\n- 数据 B", "oldText": "旧文"}, {"';
	const t = createTracker();
	feedAll(t, head + "\n        \n".repeat(2400));
	const v = verdict(t, DEFAULT_THRESHOLDS);
	assert.ok(v?.kind === "whitespace", JSON.stringify(v));
	assert.ok(v.tailWsRatio >= 0.99, `实际 ${v.tailWsRatio}`);
});

test("verdict: 前面正经、尾巴崩掉——窗口只看尾巴，命中", () => {
	const legit = "正文内容一些一些一些\\n".repeat(600); // ~11K 正经
	const t = createTracker();
	feedAll(t, legit);
	assert.equal(verdict(t, DEFAULT_THRESHOLDS), null, "11K 正经内容不判");
	feedAll(t, "\\n".repeat(6000)); // +12K 空白，累计 23K 过门槛，窗口全空白
	assert.ok(verdict(t, DEFAULT_THRESHOLDS)?.kind === "whitespace");
});

test("verdict: 硬阈值不看内容", () => {
	const t = createTracker();
	feedAll(t, "x".repeat(DEFAULT_THRESHOLDS.hardTotal + 10), 64 * 1024);
	const v = verdict(t, DEFAULT_THRESHOLDS);
	assert.ok(v?.kind === "size", JSON.stringify(v));
});

test("verdict: 硬阈值优先于软阈值", () => {
	const t = createTracker();
	feedAll(t, "\\n".repeat(DEFAULT_THRESHOLDS.hardTotal / 2 + 10), 64 * 1024);
	assert.ok(verdict(t, DEFAULT_THRESHOLDS)?.kind === "size");
});

test("feed: 尾部窗口只保留最后 tailWindow 个字符", () => {
	const t = createTracker();
	feedAll(t, "abcdefg".repeat(1000)); // 7000 字符
	assert.equal(t.bytes, 7000);
	assert.equal(t.tail.length, DEFAULT_THRESHOLDS.tailWindow);
	assert.ok(t.tail.endsWith("abcdefg"));
});

test("feed: 单个 delta 比窗口大也能正确裁剪", () => {
	const t = createTracker();
	feed(t, "a".repeat(5000), DEFAULT_THRESHOLDS.tailWindow);
	assert.equal(t.tail.length, DEFAULT_THRESHOLDS.tailWindow);
	assert.equal(t.bytes, 5000);
});

test("verdict: 窗口没满不判（软门槛低于窗口时）", () => {
	const cfg = { ...DEFAULT_THRESHOLDS, softTotal: 100, tailWindow: 4096 };
	const t = createTracker();
	feedAll(t, "\\n".repeat(1000)); // 2000 字节，过 softTotal=100 但窗口 4096 没满
	assert.equal(verdict(t, cfg), null);
});

test("fmtBytes", () => {
	assert.equal(fmtBytes(512), "512 B");
	assert.equal(fmtBytes(18 * 1024 + 400), "18.4 KB");
	assert.equal(fmtBytes(1024 * 1024 + 50000), "1.0 MB");
});

// ---------------------------------------------------------------------------
// 文案
// ---------------------------------------------------------------------------

test("retryMessage: whitespace 事实齐全、带次数", () => {
	const m = retryMessage(
		{ hit: { rule: "whitespace", label: "空白复读", detail: "累计 18.4 KB，最近一段空白占比 100%" }, toolName: "edit" },
		1,
		2,
	);
	assert.ok(m.includes("[runaway-guard]"));
	assert.ok(m.includes("edit"));
	assert.ok(m.includes("18.4 KB"));
	assert.ok(m.includes("100%"));
	assert.ok(m.includes("请重新执行这一步"));
	assert.ok(m.includes("第 1/2 次重试"));
	assert.ok(!m.includes("再失控将停止"), "第 1 次还有余量，不该说停止");
	const last = retryMessage({ hit: { rule: "size", label: "超限", detail: "累计 1.0 MB" }, toolName: "" }, 2, 2);
	assert.ok(last.includes("第 2/2 次重试，再失控将停止"));
	assert.ok(last.includes("1.0 MB"));
	assert.ok(!last.includes("（）"), "没有工具名时不留空括号");
});

test("notifyText", () => {
	assert.equal(
		notifyText({ hit: { rule: "whitespace", label: "空白复读", detail: "累计 2.0 KB" }, toolName: "bash" }),
		"runaway-guard: 已中止——bash 参数空白复读，累计 2.0 KB",
	);
	assert.equal(
		notifyText({ hit: { rule: "size", label: "超限", detail: "累计 1.0 MB" }, toolName: "" }),
		"runaway-guard: 已中止——工具调用 参数超限，累计 1.0 MB",
	);
});

// ---------------------------------------------------------------------------
// 扩展钩子：用假 pi 走完整流程
// ---------------------------------------------------------------------------

interface FakePi {
	hooks: Map<string, (event: unknown, ctx: ExtensionContext) => unknown>;
	sent: string[];
	notices: string[];
	aborts: number;
}

function mountFakePi(rules?: readonly GuardRule[]): FakePi {
	const fake: FakePi = { hooks: new Map(), sent: [], notices: [], aborts: 0 };
	const ctx = {
		abort: () => {
			fake.aborts += 1;
		},
		ui: {
			notify: (text: string, _level: string) => {
				fake.notices.push(text);
			},
		},
	} as unknown as ExtensionContext;
	const pi = {
		on: (event: string, handler: (event: unknown, ctx: ExtensionContext) => unknown) => {
			fake.hooks.set(event, handler);
		},
		sendUserMessage: (text: string) => {
			fake.sent.push(text);
		},
	} as unknown as Parameters<typeof pfRunawayGuard>[0];
	pfRunawayGuard(pi, rules);
	fake.hooks.set("__ctx", () => ctx); // 把 ctx 塞给测试
	return fake;
}

function ctxOf(fake: FakePi): ExtensionContext {
	return (fake.hooks.get("__ctx")! as () => ExtensionContext)();
}

async function fire(fake: FakePi, event: string, payload: unknown): Promise<void> {
	const h = fake.hooks.get(event);
	assert.ok(h, `钩子 ${event} 未注册`);
	await h(payload, ctxOf(fake));
}

const delta = (contentIndex: number, text: string, name = "edit") => ({
	message: { role: "assistant" },
	assistantMessageEvent: {
		type: "toolcall_delta",
		contentIndex,
		delta: text,
		partial: { content: Array.from({ length: contentIndex + 1 }, (_, i) => ({ type: "toolCall", name: i === contentIndex ? name : `t${i}` })) },
	},
});

test("钩子：流式复读 → 恰好 abort 一次 + 通知 → settled 投递重试", async () => {
	const fake = mountFakePi();
	assert.deepEqual([...fake.hooks.keys()].filter((k) => !k.startsWith("__")).sort(), ["agent_settled", "message_start", "message_update"]);
	await fire(fake, "message_start", { message: { role: "assistant" } });
	// 1K 门槛：先喂 1000 字节不该 abort（窗口 1024 未满）
	for (let i = 0; i < 10; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	assert.equal(fake.aborts, 0, "1K 以前不该 abort");
	assert.equal(fake.notices.length, 0);
	// 再喂 100 → 过门槛 + 窗口满 → abort
	await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	assert.equal(fake.aborts, 1);
	assert.equal(fake.notices.length, 1);
	assert.ok(fake.notices[0]!.includes("edit"));
	assert.ok(fake.notices[0]!.includes("空白复读"), fake.notices[0]);
	assert.ok(fake.notices[0]!.includes("1.1 KB"), fake.notices[0]);
	assert.equal(fake.sent.length, 0, "settled 之前不发消息");
	// abort 后漏进来的 delta 不再二次 abort
	for (let i = 0; i < 50; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	assert.equal(fake.aborts, 1, "cut 置位后不再 abort");
	// settled(aborted) → 投递重试
	await fire(fake, "agent_settled", { aborted: true });
	assert.equal(fake.sent.length, 1);
	assert.ok(fake.sent[0]!.includes("[runaway-guard]"));
	assert.ok(fake.sent[0]!.includes("第 1/2 次重试"));
	assert.ok(fake.sent[0]!.includes("100%"), "空白占比进重试文案");
});

test("护栏扩展点：DEFAULT_RULES 首条为参数流失控，直接 check 给出空白/超限 hit", () => {
	const rule = DEFAULT_RULES.find((r) => r.name === "runaway");
	assert.ok(rule, "默认规则清单应含 runaway");
	const base = { contentIndex: 0, toolName: "edit", delta: "" };
	assert.equal(rule.check({ ...base, bytes: 10, tail: "x".repeat(10) }), null);
	assert.deepEqual(rule.check({ ...base, bytes: 1200, tail: "\\n".repeat(600) }), {
		rule: "whitespace",
		label: "空白复读",
		detail: "累计 1.2 KB，最近一段空白占比 100%",
	});
	assert.deepEqual(rule.check({ ...base, bytes: DEFAULT_THRESHOLDS.hardTotal, tail: "x".repeat(10) }), {
		rule: "size",
		label: "超限",
		detail: "累计 1.0 MB",
	});
});

test("护栏扩展点：自定义规则接入，命中即 abort → 通知 → 重试", async () => {
	const seen: GuardSample[] = [];
	const echoRule: GuardRule = {
		name: "echo",
		check(s) {
			seen.push(s);
			return s.delta.includes("BAD") ? { rule: "echo", label: "脏字", detail: `在 ${s.bytes} 处命中` } : null;
		},
	};
	const fake = mountFakePi([echoRule]);
	await fire(fake, "message_start", { message: { role: "assistant" } });
	await fire(fake, "message_update", delta(0, "正常参数", "bash"));
	assert.equal(fake.aborts, 0);
	assert.equal(seen.length, 1);
	assert.equal(seen[0]!.bytes, 4, "宿主把累计器喂给规则");
	assert.equal(seen[0]!.toolName, "bash");
	await fire(fake, "message_update", delta(0, "...BAD...", "bash"));
	assert.equal(fake.aborts, 1);
	assert.equal(fake.notices.length, 1);
	assert.ok(fake.notices[0]!.includes("脏字"), fake.notices[0]);
	await fire(fake, "agent_settled", { aborted: true });
	assert.equal(fake.sent.length, 1);
	assert.ok(fake.sent[0]!.includes("在 13 处命中"), fake.sent[0]);
});

test("钩子：多个工具调用按 contentIndex 各自累计，互不串账", async () => {
	const fake = mountFakePi();
	await fire(fake, "message_start", { message: { role: "assistant" } });
	for (let i = 0; i < 180; i++) await fire(fake, "message_update", delta(0, "x".repeat(50))); // 9K 非空白
	for (let i = 0; i < 180; i++) await fire(fake, "message_update", delta(1, "y".repeat(50))); // 9K 非空白
	assert.equal(fake.aborts, 0, "合计 18K 但各自 9K 不过门槛");
	for (let i = 0; i < 200; i++) await fire(fake, "message_update", delta(1, "\\n".repeat(50)));
	assert.equal(fake.aborts, 1);
	assert.ok(fake.notices[0]!.includes("edit"));
});

test("钩子：用户手动 Esc（aborted 但本扩展没掐）不投递重试", async () => {
	const fake = mountFakePi();
	await fire(fake, "message_start", { message: { role: "assistant" } });
	await fire(fake, "message_update", delta(0, "正常参数"));
	await fire(fake, "agent_settled", { aborted: true });
	assert.equal(fake.sent.length, 0);
	assert.equal(fake.notices.length, 0);
});

test("钩子：干净收场归零连续计数", async () => {
	const fake = mountFakePi();
	await fire(fake, "message_start", { message: { role: "assistant" } });
	for (let i = 0; i < 200; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	await fire(fake, "agent_settled", { aborted: true });
	assert.equal(fake.sent.length, 1);
	// 干净一轮
	await fire(fake, "message_start", { message: { role: "assistant" } });
	await fire(fake, "message_update", delta(0, "正常"));
	await fire(fake, "agent_settled", { aborted: false });
	// 再失控：仍是第 1 次重试
	await fire(fake, "message_start", { message: { role: "assistant" } });
	for (let i = 0; i < 200; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	await fire(fake, "agent_settled", { aborted: true });
	assert.equal(fake.sent.length, 2);
	assert.ok(fake.sent[1]!.includes("第 1/2 次重试"), "干净一轮后计数归零");
});

test("钩子：连续失控超过 maxRetries → 只停不重试，通知人", async () => {
	const fake = mountFakePi();
	const episode = async () => {
		await fire(fake, "message_start", { message: { role: "assistant" } });
		for (let i = 0; i < 200; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
		await fire(fake, "agent_settled", { aborted: true });
	};
	await episode();
	assert.equal(fake.sent.length, 1, "第 1 次：重试");
	await episode();
	assert.equal(fake.sent.length, 2, "第 2 次：重试（最后一次）");
	assert.ok(fake.sent[1]!.includes("再失控将停止"));
	await episode();
	assert.equal(fake.sent.length, 2, "第 3 次：不再重试");
	assert.ok(fake.notices.at(-1)!.includes("连续 3 次失控"), fake.notices.at(-1));
	// 计数已归零：下一轮又是第 1 次
	await episode();
	assert.equal(fake.sent.length, 3);
	assert.ok(fake.sent[2]!.includes("第 1/2 次重试"));
});

test("钩子：非 assistant 的 message_start 不清累计器；非 toolcall_delta 忽略", async () => {
	const fake = mountFakePi();
	await fire(fake, "message_start", { message: { role: "assistant" } });
	for (let i = 0; i < 170; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	await fire(fake, "message_start", { message: { role: "toolResult" } }); // 不该清
	await fire(fake, "message_update", {
		message: { role: "assistant" },
		assistantMessageEvent: { type: "text_delta", contentIndex: 1, delta: "hello", partial: { content: [] } },
	});
	for (let i = 0; i < 10; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	assert.equal(fake.aborts, 1, "toolResult 的 message_start 不清账，累计过门槛后命中");
});

test("钩子：ctx.abort 抛错也不能炸出钩子", async () => {
	const fake = mountFakePi();
	const ctx = ctxOf(fake);
	(ctx as unknown as { abort: () => void }).abort = () => {
		throw new Error("boom");
	};
	await fire(fake, "message_start", { message: { role: "assistant" } });
	for (let i = 0; i < 200; i++) await fire(fake, "message_update", delta(0, "\\n".repeat(50)));
	assert.equal(fake.notices.length, 1, "abort 抛错后仍通知");
	await fire(fake, "agent_settled", { aborted: true });
	assert.equal(fake.sent.length, 1, "pending 仍在，照常投递");
});
