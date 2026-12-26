/**
 * 失控判定——纯函数，不碰 pi，单测在此钉死。
 *
 * ## 判什么
 *
 * 模型在工具参数流里退化成复读（2026-12-21 bash：`    \n` 打了 13 万遍；
 * 2026-12-26 edit：裸换行打了 98 万遍，25 分钟）。两次都是 glm-5.3-flash，
 * 两次都在"写完一大段、要开下一段"的衔接处掉线——空白是 JSON 里唯一
 * "写多少个都合法"的字符，模型一旦吐出一个，再吐一个永远是最安全的
 * 选择，上下文自我强化，爬不出来。
 *
 * 这里**只看客观信号**（字节量、窗口空白占比），不看模型、不看工具、
 * 不看内容——聪明模型永远碰不到阈值，对它们零影响；阈值是"任何模型
 * 写正经参数都不可能碰到"的量级。
 *
 * ## 空白怎么数
 *
 * ASCII 空白（空格 / \t / \r / \n）各算 1；JSON 转义 `\n` `\t` `\r`
 * 两个字符算 2（模型在 JSON 字符串里"换行"就这两种写法，两次事故
 * 各占一种）；`\\` 是字面反斜杠，跳过不计，防止把 `"\\n"`（字面 `\` + `n`）
 * 误当转义。
 */

export interface Thresholds {
	/** 尾部窗口大小（UTF-16 code units）。窗口满了才判软阈值。 */
	readonly tailWindow: number;
	/** 软阈值：尾部窗口空白占比 ≥ 此值判失控。 */
	readonly tailWsRatio: number;
	/** 软阈值门槛：累计 ≥ 此字节数才开始看窗口（短参数不判）。 */
	readonly softTotal: number;
	/** 硬阈值：累计 ≥ 此字节数不看内容直接判失控。 */
	readonly hardTotal: number;
	/** 同一轮里连续失控最多重试几次；超过只停不重试。 */
	readonly maxRetries: number;
}

/**
 * 默认阈值。
 *
 * - 窗口 1K、占比 98%：1K 空白 = 一千多个空行，正常参数里不存在
 *   （缩进 / 空行最多几十个字符）；正经 Markdown / 代码在 1K 窗口里
 *   空白占比通常 < 40%，98% 意味着 1K 里非空白字符 ≤ 20 个——只可能
 *   是复读。
 * - 软门槛 1K（与窗口对齐）：尾巴一满就判，不再等更多垃圾。
 * - 硬阈值 1M：兜底"复读但不是空白"（如重复一段文字），1M 是任何
 *   正经工具参数的 10 倍以上。
 * - 重试 2 次：采样有随机性，同请求重发大概率不掉同一个坑；两次都
 *   掉 = 不是偶然，停下载手。
 */
export const DEFAULT_THRESHOLDS: Thresholds = {
	tailWindow: 1024,
	tailWsRatio: 0.98,
	softTotal: 1024,
	hardTotal: 1024 * 1024,
	maxRetries: 2,
};

const WS_CHARS = new Set([" ", "\t", "\r", "\n"]);
const ESCAPE_LETTERS = new Set(["n", "t", "r"]);

/** 一段文本里的空白数（规则见文件头）。O(n) 单遍扫描。 */
export function countWhitespace(s: string): number {
	let n = 0;
	for (let i = 0; i < s.length; i++) {
		const c = s[i]!;
		if (WS_CHARS.has(c)) {
			n += 1;
			continue;
		}
		if (c === "\\") {
			const next = s[i + 1];
			if (next !== undefined && ESCAPE_LETTERS.has(next)) {
				n += 2;
				i += 1;
			} else if (next === "\\") {
				// 字面反斜杠：两个字符都跳过，后面的 n 不再当转义
				i += 1;
			}
		}
	}
	return n;
}

/** 单个工具调用的累计器（按 contentIndex 一个）。 */
export interface Tracker {
	/** 累计字符数。 */
	bytes: number;
	/** 最近 tailWindow 个字符。 */
	tail: string;
}

export function createTracker(): Tracker {
	return { bytes: 0, tail: "" };
}

/** 喂一个 delta。O(delta)——尾部窗口的裁剪量 ≤ delta 长度。 */
export function feed(t: Tracker, delta: string, tailWindow: number): void {
	t.bytes += delta.length;
	const combined = t.tail + delta;
	t.tail = combined.length > tailWindow ? combined.slice(combined.length - tailWindow) : combined;
}

export type Verdict =
	| { readonly kind: "whitespace"; readonly bytes: number; readonly tailWsRatio: number }
	| { readonly kind: "size"; readonly bytes: number };

/**
 * 判定。先硬后软：硬阈值不看内容；软阈值要累计过门槛且窗口已满。
 * 不失控返回 null。
 */
export function verdict(t: Tracker, cfg: Thresholds): Verdict | null {
	if (t.bytes >= cfg.hardTotal) {
		return { kind: "size", bytes: t.bytes };
	}
	if (t.bytes >= cfg.softTotal && t.tail.length >= cfg.tailWindow) {
		const ws = countWhitespace(t.tail);
		const ratio = ws / t.tail.length;
		if (ratio >= cfg.tailWsRatio) {
			return { kind: "whitespace", bytes: t.bytes, tailWsRatio: ratio };
		}
	}
	return null;
}

/** 给人看的字节量："18.4 KB" / "1.0 MB"。 */
export function fmtBytes(n: number): string {
	if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
	if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
	return `${n} B`;
}
