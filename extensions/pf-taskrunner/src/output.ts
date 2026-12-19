/**
 * 输出文件读写 —— **产出永不进内存缓冲**（095-1 §4.2 `persistOutput: "always"`
 * 精神）。registry 只存 path / bytes / tail 引用；模型看内容用自带 `read` 工具
 * 读文件，readTail 只服务台账 tail 摘要。
 */

import { closeSync, openSync, readSync, statSync } from "node:fs";

import { OUTPUT_TAIL_MAX_BYTES, RECEIPT_TAIL_LINES, RECEIPT_TAIL_MAX_BYTES } from "./constants.ts";

/** 打开输出文件并返回供 `stdio` 复用的 fd；调用方 close 后子进程仍持有副本。 */
export function openOutputFile(path: string): number {
	return openSync(path, "a");
}

export function closeQuietly(fd: number | undefined): void {
	if (fd === undefined) return;
	try {
		closeSync(fd);
	} catch {
		/* 已关/已失效：无意义 */
	}
}

/** 当前字节数；文件缺失（还没写）按 0。 */
export function outputBytes(path: string): number {
	try {
		return statSync(path).size;
	} catch {
		return 0;
	}
}

export interface TailRead {
	text: string;
	bytes: number;
	/** 只回了尾巴（前面被截） */
	truncated: boolean;
}

/** 跳到首个完整 UTF-8 字符的起始字节（续字节 0x80–0xBF 不能单独解码）。 */
function utf8Boundary(buf: Buffer, from: number): number {
	let i = from;
	while (i < buf.length && (buf[i]! & 0xc0) === 0x80) i += 1;
	return i;
}

/**
 * 读文件尾巴，最多 `maxBytes` 字节。
 *
 * 两条边界处理：
 * - 从**下一个换行**起解码，避免把一行劈成两半（cargo 输出单行很长时尤其明显）；
 * - 如果这个窗口里连一行完整内容都没有（小 `tailBytes` 撞上长行 + 结尾换行），
 *   就 doubling 窗口直到拿到非空文本或碰到文件头——宁可多回一点，也别回空。
 */
export function readTail(path: string, maxBytes = OUTPUT_TAIL_MAX_BYTES): TailRead {
	const cap = Math.max(0, Math.min(maxBytes, OUTPUT_TAIL_MAX_BYTES));
	let size = 0;
	try {
		size = statSync(path).size;
	} catch {
		return { text: "", bytes: 0, truncated: false };
	}
	if (size === 0) return { text: "", bytes: 0, truncated: false };
	const fd = openSync(path, "r");
	try {
		let window = Math.max(1, Math.min(cap, size));
		for (;;) {
			const start = Math.max(0, size - window);
			const buf = Buffer.allocUnsafe(size - start);
			const read = readSync(fd, buf, 0, buf.length, start);
			let slice = buf.subarray(0, read);
			if (start > 0) {
				const nl = slice.indexOf(0x0a);
				slice = nl >= 0 ? slice.subarray(nl + 1) : slice.subarray(utf8Boundary(slice, 0));
			}
			const text = slice.toString("utf8");
			const exhausted = start === 0 || window >= size || window > cap * 8;
			if (text.length > 0 || exhausted) {
				return { text, bytes: size, truncated: start > 0 };
			}
			window = Math.min(size, window * 2);
		}
	} finally {
		closeSync(fd);
	}
}

/** 唤醒消息里直接附带的输出尾巴：最多最后 `maxLines` 行（字节上也封顶）。
 * 文件缺失/空输出返回 null；`readTail` 从换行起解码，保证不会劈开多字节字符。
 * 被字节上限截断时首行前加 `…`，提示这不是完整一行。 */
export function readReceiptTail(
	path: string,
	maxLines = RECEIPT_TAIL_LINES,
	maxBytes = RECEIPT_TAIL_MAX_BYTES,
): string | null {
	const tail = readTail(path, maxBytes);
	if (tail.text.length === 0) return null;
	const lines = tail.text.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n");
	const kept = lines.slice(-maxLines);
	const text = kept.join("\n");
	return tail.truncated ? `…${text}` : text;
}

export interface DeltaRead {
	/** 从 `offset` 开始新写入的原始字节（可能空）。 */
	buffer: Buffer;
	/** 下次读的起点（总等于本次 end，即使 buffer 为空）。 */
	next: number;
}

/**
 * 按字节偏移读增量 —— 前台 bash 接管时把子进程输出实时喂回内置累积器用
 * （`bash-override.ts`）。
 *
 * 只读不删、单次最多 `maxBytes`：调用方（150ms 定时器）追不上时宁可晚一拍，
 * 也不把大产出拉进内存。UTF-8 跨块边界交给调用方的 `StringDecoder` 处理，
 * 这里只回原始字节（切在多字节字符中间是正常的）。
 */
export function readDelta(path: string, offset: number, maxBytes = 256 * 1024): DeltaRead {
	let size = 0;
	try {
		size = statSync(path).size;
	} catch {
		return { buffer: Buffer.alloc(0), next: offset };
	}
	if (size <= offset || maxBytes <= 0) return { buffer: Buffer.alloc(0), next: Math.max(offset, size) };
	const start = Math.max(0, offset);
	const len = Math.min(size - start, maxBytes);
	const fd = openSync(path, "r");
	try {
		const buf = Buffer.allocUnsafe(len);
		const read = readSync(fd, buf, 0, len, start);
		return { buffer: buf.subarray(0, read), next: start + read };
	} finally {
		closeSync(fd);
	}
}
