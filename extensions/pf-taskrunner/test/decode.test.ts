import assert from "node:assert/strict";
import { test } from "node:test";
import { Writable } from "node:stream";
import { pipeline } from "node:stream/promises";

import {
	HARD_CAP_BYTES,
	MAX_LINE_BYTES,
	OutputDecoder,
	createTranscoder,
	resolveFallbackEncoding,
} from "../src/decode.ts";

/**
 * GBK 字节夹具：Node 没有 GBK 编码器，用解码器自己反查——全表扫一遍建
 * 「字 → 双字节」映射，测试按字取字节，不手抄十六进制。
 */
let gbkPairs: Map<string, number> | undefined;
function gbk(text: string): Buffer {
	if (!gbkPairs) {
		gbkPairs = new Map();
		const decoder = new TextDecoder("gbk");
		for (let lead = 0x81; lead <= 0xfe; lead += 1) {
			for (let trail = 0x40; trail <= 0xfe; trail += 1) {
				const char = decoder.decode(Buffer.from([lead, trail]));
				if (char.length === 1 && char !== "\uFFFD" && !gbkPairs.has(char)) {
					gbkPairs.set(char, (lead << 8) | trail);
				}
			}
		}
	}
	const bytes: number[] = [];
	for (const char of text) {
		const code = char.codePointAt(0)!;
		if (code < 0x80) bytes.push(code);
		else {
			const pair = gbkPairs.get(char);
			assert.ok(pair !== undefined, `夹具缺字: ${char}`);
			bytes.push(pair! >> 8, pair! & 0xff);
		}
	}
	return Buffer.from(bytes);
}

/** 若干块依次喂进解码器，返回落盘字节。 */
function decode(chunks: Buffer[], fallbackLabel: string | null = "gbk"): Buffer {
	const decoder = new OutputDecoder(fallbackLabel);
	const parts = chunks.map((chunk) => decoder.push(chunk));
	parts.push(decoder.flush());
	return Buffer.concat(parts);
}

/** 按固定大小切块（模拟管道分块）。 */
function split(buf: Buffer, size: number): Buffer[] {
	const chunks: Buffer[] = [];
	for (let i = 0; i < buf.length; i += size) chunks.push(buf.subarray(i, i + size));
	return chunks;
}

test("合法 UTF-8 原样透传：BOM / CJK / emoji / ANSI / 制表回车一个字节都不动", () => {
	const text = Buffer.concat([
		Buffer.from([0xef, 0xbb, 0xbf]),
		Buffer.from("中文\n"),
		Buffer.from("😀 tab\t cr\r esc \x1b[31m红\x1b[0m\n"),
	]);
	assert.deepEqual(decode([text]), text);
	assert.deepEqual(decode(split(text, 1)), text);
});

test("GBK 行按回退编码解：tasklist 表头的真实字节", () => {
	// 2026-12 实测 `tasklist` 首行：\r\n + GBK「映像名称」+ 两个空格 + \r\n
	const line = Buffer.from("0d0a d3b3 cff1 c3fb b3c6 2020 0d0a".replaceAll(" ", ""), "hex");
	assert.equal(decode([line]).toString("utf8"), "\r\n映像名称  \r\n");
});

test("混排：UTF-8 行与 GBK 行各判各的", () => {
	const utf8Line = Buffer.from("中文内容测试\n");
	assert.equal(
		decode([Buffer.concat([utf8Line, gbk("中文内容测试\n"), utf8Line])]).toString("utf8"),
		"中文内容测试\n中文内容测试\n中文内容测试\n",
	);
});

test("逐字节喂：UTF-8 多字节与 GBK 双字节跨块都不劈开", () => {
	assert.deepEqual(decode(split(gbk("中文\n"), 1)), Buffer.from("中文\n"));
	assert.deepEqual(decode(split(gbk("中文\n"), 3)), Buffer.from("中文\n"));
});

test("没有回退编码时保持修前行为：原始字节原样放行，由消费侧有损解码", () => {
	const raw = gbk("中文\n");
	assert.deepEqual(decode([raw], null), raw);
});

test("回退标签写错不抛：等于没有回退", () => {
	const raw = gbk("中文\n");
	assert.deepEqual(decode([raw], "no-such-encoding"), raw);
});

test("二进制原样透传：含 NUL、控制字符多的块不被硬解成 GBK", () => {
	const withNul = Buffer.concat([gbk("中"), Buffer.from([0x00]), Buffer.from("\n")]);
	assert.deepEqual(decode([withNul]), withNul);
	const controlHeavy = Buffer.from([0xd6, 0xd0, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0a]);
	assert.deepEqual(decode([controlHeavy]), controlHeavy);
});

test("半行开头的纯 ASCII 立即放行；非 ASCII 起始的一截才等行结束", () => {
	const decoder = new OutputDecoder("gbk");
	assert.equal(decoder.push(Buffer.from("ab")).toString(), "ab");
	assert.equal(decoder.push(gbk("中").subarray(0, 1)).length, 0);
	assert.equal(decoder.push(Buffer.concat([gbk("中").subarray(1), Buffer.from("\n")])).toString("utf8"), "中\n");
});

test("\\r 也算行结束：进度条不憋到命令结束", () => {
	const decoder = new OutputDecoder("gbk");
	assert.equal(decoder.push(Buffer.from("10%\r")).toString(), "10%\r");
	assert.equal(decoder.push(Buffer.concat([gbk("完成"), Buffer.from("\r")])).toString("utf8"), "完成\r");
});

test("流结束：无结尾换行的半行照常解出", () => {
	const decoder = new OutputDecoder("gbk");
	assert.equal(decoder.push(gbk("中")).length, 0);
	assert.equal(decoder.flush().toString("utf8"), "中");
	assert.equal(decoder.flush().length, 0);
});

test("超长无换行：过上限后在 ASCII 字节后切，双字节 / 四字节序列都不劈开", () => {
	// 「中x」× 10 万 = 30 万字节 > MAX_LINE_BYTES；GBK 与 ASCII 交错，按 64KB 分块喂
	const unit = Buffer.concat([gbk("中"), Buffer.from("x")]);
	const repeats = Math.ceil(MAX_LINE_BYTES / unit.length) + 10_000;
	const line = Buffer.concat(Array.from({ length: repeats }, () => unit));
	assert.ok(line.length > MAX_LINE_BYTES);
	assert.equal(decode(split(line, 65_536)).toString("utf8"), "中x".repeat(repeats));

	// UTF-8 四字节（emoji）同理
	const emojiUnit = Buffer.from("😀y");
	const emojiLine = Buffer.concat(Array.from({ length: repeats }, () => emojiUnit));
	assert.deepEqual(decode(split(emojiLine, 65_536)), emojiLine);

	// 长串非 ASCII 里稀疏夹一个 ASCII：切点落在那个 ASCII 之后
	const sparseUnit = Buffer.concat([gbk("中".repeat(2000)), Buffer.from("x")]);
	const sparse = Buffer.concat(Array.from({ length: 200 }, () => sparseUnit));
	assert.equal(decode(split(sparse, 65_536)).toString("utf8"), `${"中".repeat(2000)}x`.repeat(200));
});

test("既无行结束符又无 ASCII 的超长行：到硬上限后原样透传，遇行结束符恢复判定", () => {
	// 「中」× (硬上限/2 + 1000) ≈ 4.2MB：攒到硬上限也找不到切点，本行余下原样放行
	const body = gbk("中".repeat(HARD_CAP_BYTES / 2 + 1000));
	const tail = Buffer.concat([Buffer.from("\n"), gbk("文"), Buffer.from("\n")]);
	const out = decode([body, tail]);
	assert.deepEqual(out.subarray(0, body.length), body);
	assert.equal(out.subarray(body.length).toString("utf8"), "\n文\n");
});

test("createTranscoder：解码结果交给下游，流结束时的半行不丢", async () => {
	const cases: Array<[Buffer[], string]> = [
		[[gbk("中"), gbk("文\n")], "中文\n"],
		[[gbk("中文")], "中文"],
		[[Buffer.from("")], ""],
	];
	for (const [chunks, expected] of cases) {
		const got: Buffer[] = [];
		const sink = new Writable({
			write(chunk, _encoding, callback) {
				got.push(chunk);
				callback();
			},
		});
		await pipeline(chunks, createTranscoder(new OutputDecoder("gbk")), sink);
		assert.equal(Buffer.concat(got).toString("utf8"), expected);
	}
});

test("回退编码：环境变量覆写 > 平台 > 区域推断；非 Windows 不回退；表外区域不猜", () => {
	const env = { PF_TASKRUNNER_FALLBACK_ENCODING: "big5" };
	assert.equal(resolveFallbackEncoding(env, "linux", "en-US"), "big5");
	assert.equal(resolveFallbackEncoding({}, "linux", "zh-CN"), null);
	assert.equal(resolveFallbackEncoding({}, "win32", "zh-CN"), "gbk");
	assert.equal(resolveFallbackEncoding({}, "win32", "zh-SG"), "gbk");
	assert.equal(resolveFallbackEncoding({}, "win32", "zh-TW"), "big5");
	assert.equal(resolveFallbackEncoding({}, "win32", "zh-Hant-HK"), "big5");
	assert.equal(resolveFallbackEncoding({}, "win32", "ja-JP"), "shift_jis");
	assert.equal(resolveFallbackEncoding({}, "win32", "ko-KR"), "euc-kr");
	assert.equal(resolveFallbackEncoding({}, "win32", "en-US"), null);
});
