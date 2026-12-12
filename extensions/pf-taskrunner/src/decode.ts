/**
 * 输出转码 —— 子进程字节流在**落盘前**转成 UTF-8（修中文 Windows 的 GBK 乱码）。
 *
 * 为什么需要：Windows 上不少命令写的是系统代码页（中文系统 = GBK）而不是 UTF-8
 * ——tasklist / reg / netstat 这类控制台工具、powershell、grep/cat 读 GBK 旧文件。
 * 输出文件是唯一缓冲（095-1 §4.2），三处消费都按 UTF-8 解：前台回灌的
 * `StringDecoder`（bash-override.ts）、台账 `readTail`、模型事后 `read`。不在入口
 * 转就会在三处同时变成替换字符（2026-12 本机基线：0.84% 的 bash 结果受影响）。
 *
 * 规则——**按行判定**：
 *   1. 一段先整体验 UTF-8（`Buffer.isUtf8`）：合法就原样字节透传，零解码零拷贝
 *      ——绝大多数输出走这条；
 *   2. 不合法才逐行（记录 = 以 `\n` 或 `\r` 结尾）：该行合法 UTF-8 → 原样；像二进制
 *      （含 NUL / 控制字符多）→ 原样，消费侧照旧有损解码（与修前一致）；其余 →
 *      回退编码（`resolveFallbackEncoding`）。
 *
 * 为什么按行而不是整流切一次：同一个输出里 UTF-8 行和系统编码的行会混排（脚本先
 * print 再调系统工具），按行各判各的。且 GBK 双字节有一部分恰好是合法 UTF-8
 * （解成西里尔/希伯来字母），按字节在「首个非法字节」处切会留下几个怪字母，
 * 整行重解才干净。
 *
 * 流式约束（输出是边跑边看的，不能憋到行结束）：
 *   - 半行开头的纯 ASCII 立即放行（各编码下 ASCII 同形）；只有非 ASCII 起始的
 *     那一截才等行结束；
 *   - `\r` 也算行结束：进度条靠 `\r` 原地刷新，等 `\n` 会憋到命令结束才出。
 *
 * 已知修不到：一行里的系统编码字节恰好全是「合法 UTF-8 形状」时无非法字节可依据，
 * 保持原样（本机历史会话里这种情况为 0）。
 */

import { isUtf8 } from "node:buffer";
import { Transform, type TransformCallback } from "node:stream";

/** 半行攒到这里还没等到行结束符，就在 ASCII 字节后强制切一刀（长单行不能一直攒）。 */
export const MAX_LINE_BYTES = 256 * 1024;
/** 硬上限：既无行结束符、又没有任何 ASCII 字节的超长行，攒到这里后本行余下部分原样透传。 */
export const HARD_CAP_BYTES = 4 * 1024 * 1024;

const LF = 0x0a;
const CR = 0x0d;
const EMPTY: Buffer = Buffer.alloc(0);
/** 常见控制字符：Tab / 换行 / 回车 / 退格 / 换页 / ESC（ANSI 颜色）——文本输出里正常出现。 */
const COMMON_CONTROL = new Set([0x08, 0x09, 0x0a, 0x0c, 0x0d, 0x1b]);

/** 最后一个行结束符（`\n` 或 `\r`）的下标；没有返回 -1。 */
const lastTerminator = (buf: Buffer): number => Math.max(buf.lastIndexOf(LF), buf.lastIndexOf(CR));

/**
 * 二进制判定：含 NUL，或 >5% 的「非常见」控制字符。
 * GBK / Shift-JIS / Big5 / EUC-KR 的双字节里都没有 <0x40 的字节，系统编码的文本行
 * 不会被误判；随机字节里非常见控制字符约占 10%。
 */
function looksBinary(record: Buffer): boolean {
	let control = 0;
	for (const byte of record) {
		if (byte === 0) return true;
		if (byte < 0x20 && !COMMON_CONTROL.has(byte)) control += 1;
	}
	return control * 20 > record.length;
}

let cachedLocale: string | undefined;

/** `Intl` 的默认区域——Node 里取不到系统代码页，只能从这里推断。 */
function defaultLocale(): string {
	cachedLocale ??= new Intl.DateTimeFormat().resolvedOptions().locale;
	return cachedLocale;
}

/**
 * 回退编码：子进程写了非 UTF-8 时按什么解。
 * - `PF_TASKRUNNER_FALLBACK_ENCODING` 覆写优先（排障用，取值须是 TextDecoder 认的
 *   标签，如 gbk / big5；设成 utf-8 等于关闭回退）；
 * - 非 Windows 不回退；
 * - 其余按区域推断，只认有把握的几种（中文简体 gbk / 中文繁体 big5 / 日 / 韩），
 *   表外区域不猜——宁可保持现状，也不把随机字节硬解成西文。
 */
export function resolveFallbackEncoding(
	env: NodeJS.ProcessEnv = process.env,
	platform: NodeJS.Platform = process.platform,
	locale: string = defaultLocale(),
): string | null {
	const override = env.PF_TASKRUNNER_FALLBACK_ENCODING?.trim();
	if (override) return override;
	if (platform !== "win32") return null;
	let maximized: Intl.Locale;
	try {
		maximized = new Intl.Locale(locale).maximize();
	} catch {
		return null;
	}
	if (maximized.language === "zh") return maximized.script === "Hant" ? "big5" : "gbk";
	if (maximized.language === "ja") return "shift_jis";
	if (maximized.language === "ko") return "euc-kr";
	return null;
}

/** 标签不认识（环境变量写错）就当没有回退：行为退回修前，不抛。 */
function newTextDecoder(label: string): TextDecoder | null {
	try {
		return new TextDecoder(label);
	} catch {
		return null;
	}
}

export class OutputDecoder {
	readonly #fallback: TextDecoder | null;
	#pending: Buffer = EMPTY;
	/** `#pending` 从该下标起确认没有 ASCII 字节（切点扫描的记忆：每个字节最多看一次）。 */
	#noAsciiFrom = 0;
	/** 透传态：本行余下字节原样放行，直到下一个行结束符。 */
	#opaque = false;

	constructor(fallbackLabel?: string | null) {
		this.#fallback = fallbackLabel ? newTextDecoder(fallbackLabel) : null;
	}

	/** 喂一块原始字节，返回现在可以落盘的 UTF-8 字节（可能为空）。 */
	push(chunk: Buffer): Buffer {
		this.#pending = this.#pending.length === 0 ? chunk : Buffer.concat([this.#pending, chunk]);
		const parts: Buffer[] = [];
		for (;;) {
			if (this.#opaque) {
				// 透传态：到下一个行结束符（含）为止原样放行，之后回到正常判定
				const end = lastTerminator(this.#pending);
				const cut = end < 0 ? this.#pending.length : end + 1;
				parts.push(this.#pending.subarray(0, cut));
				this.#take(cut);
				this.#opaque = false;
				if (this.#pending.length === 0) break;
				continue;
			}
			const cut = this.#cutPoint();
			if (cut === 0) break;
			if (cut < 0) continue; // 刚切进透传态：下一轮原样放行
			parts.push(this.#decode(this.#pending.subarray(0, cut)));
			this.#take(cut);
		}
		return parts.length === 0 ? EMPTY : parts.length === 1 ? parts[0] : Buffer.concat(parts);
	}

	/** 流结束：把攒着的半行按同一规则解完。 */
	flush(): Buffer {
		const pending = this.#pending;
		const opaque = this.#opaque;
		this.#pending = EMPTY;
		this.#opaque = false;
		this.#noAsciiFrom = 0;
		if (pending.length === 0) return EMPTY;
		return opaque ? pending : this.#decode(pending);
	}

	/** 放行前 n 字节，剩余部分重新从头判定。 */
	#take(n: number): void {
		this.#pending = this.#pending.subarray(n);
		this.#noAsciiFrom = 0;
	}

	/** 现在能放行的字节数：>0 放行这么多；0 继续攒；-1 转透传态。 */
	#cutPoint(): number {
		const pending = this.#pending;
		const end = lastTerminator(pending);
		if (end >= 0) return end + 1;
		// 半行开头的纯 ASCII 立即放行：各编码下 ASCII 同形，不必等行结束
		let ascii = 0;
		while (ascii < pending.length && pending[ascii]! < 0x80) ascii += 1;
		if (ascii > 0) return ascii;
		if (pending.length <= MAX_LINE_BYTES) return 0;
		// 超长：切在最后一个 ASCII 字节之后——UTF-8 序列和系统编码的双字节内部都没有 ASCII
		for (let i = pending.length - 1; i >= this.#noAsciiFrom; i -= 1) {
			if (pending[i]! < 0x80) return i + 1;
		}
		this.#noAsciiFrom = pending.length;
		if (pending.length <= HARD_CAP_BYTES) return 0;
		this.#opaque = true;
		return -1;
	}

	/** 一段完整记录（或强制切出的段）：合法 UTF-8 原样；否则逐记录判定。 */
	#decode(segment: Buffer): Buffer {
		if (isUtf8(segment)) return segment;
		const parts: Buffer[] = [];
		let start = 0;
		while (start < segment.length) {
			let end = start;
			while (end < segment.length && segment[end] !== LF && segment[end] !== CR) end += 1;
			if (end < segment.length) end += 1;
			parts.push(this.#decodeRecord(segment.subarray(start, end)));
			start = end;
		}
		return Buffer.concat(parts);
	}

	#decodeRecord(record: Buffer): Buffer {
		if (isUtf8(record)) return record;
		if (this.#fallback && !looksBinary(record)) return Buffer.from(this.#fallback.decode(record), "utf8");
		return record;
	}
}

/**
 * 接在子进程管道和输出文件之间的转码流（stdout / stderr 各一根）。
 * 解码器自身出错不丢输出：那一块原样放行（退回修前行为）。
 */
export function createTranscoder(decoder: OutputDecoder): Transform {
	return new Transform({
		transform(chunk: Buffer, _encoding: BufferEncoding, callback: TransformCallback) {
			let out: Buffer = chunk;
			try {
				out = decoder.push(chunk);
			} catch {
				/* 原样放行 */
			}
			callback(null, out.length === 0 ? undefined : out);
		},
		flush(callback: TransformCallback) {
			let out: Buffer = EMPTY;
			try {
				out = decoder.flush();
			} catch {
				/* 同上 */
			}
			callback(null, out.length === 0 ? undefined : out);
		},
	});
}
