/**
 * 前台长 sleep 守卫（095-1 §4.5，照 zcode `bash-semantics.ts:335-385` 原样）。
 *
 * 病根：pi 的 `bash` 是同步阻塞的，模型想让「等外部状态」不占 turn 就只能写
 * `sleep 130 && grep ...`——白占时间片、看不到中途变化、被插话就全废。
 * 正确出口是 `run_async`（终态事件 → 095-0 Wake 主动开轮），但只给出口不够，
 * 最贵的错落点必须挡住：**第一个顶层元素是 `sleep N`（N ≥ 25s）的前台命令**
 * 直接不给启动，报错里给正确写法。
 *
 * 照抄的四条绕过路径（缺一条守卫就形同虚设）：
 * 1. `sleep 30 &` / `sleep 30 > /dev/null` / `# note\nsleep 30` 都算（顶层分隔符
 *    展开、简单命令去重定向、注释先剥）；
 * 2. 数值归一：`sleep 0025` / `sleep 25.0` = 25；`sleep 25s` / `sleep .5` /
 *    `/bin/sleep 30` / `timeout 40 sleep 30` 放行（只认裸 `sleep` 首词 + 纯数字）；
 * 3. 只看**第一个**顶层元素：`echo a; sleep 30` 放行；
 * 4. 非 Bash 方言（cmd/PowerShell）放行——`until` 循环在那里根本不可用，
 *    拦了也给不出替代做法。
 *
 * 自限（这不是沙箱）：<25s 放行；`FOO=1 sleep 30` 放行（首词是赋值）；子 shell /
 * `{…}` / 控制结构不匹配；>10,000 字符或解析失败按整条原文判。
 */

import { FOREGROUND_SLEEP_MIN_SECONDS } from "./constants.ts";

/** 超长命令不再尝试切分（zcode 同款阈值）：按整条原文匹配。 */
const MAX_PARSED_LENGTH = 10_000;

export interface SleepGuardOptions {
	/** 命令将跑在 bash 系方言上；false（cmd/PowerShell）= 放行。 */
	posixShell: boolean;
	/** 替代做法可用性：`run_async` 不可用时不能拦（zcode 的「后台不可用」放行）。 */
	backgroundAvailable?: boolean;
}

export interface SleepGuardVerdict {
	seconds: number;
	/** `standalone sleep 30` 或 `sleep 30 followed by: echo done`（zcode 同格式）。 */
	description: string;
	/** 回给模型的完整拒绝文字（含正确写法）。 */
	reason: string;
}

const ADVICE =
	"To wait for a condition, call run_async with an until-loop (e.g. run_async(\"until <check>; do sleep 2; done\")); you are notified when it exits. " +
	"To wait for a command you started, call run_async directly. " +
	"Do not chain shorter sleeps to work around this block.";

export interface ForegroundTimeoutVerdict {
	/** 超限的显式 timeout 值（秒）。 */
	seconds: number;
	/** 回给模型的完整拒绝文字（含正确写法）。 */
	reason: string;
}

/**
 * 前台显式超时钳制（sleep-guard 的姊妹闸，095-1 §4.5 同一条病根）：`bash`
 * 带显式 `timeout` 且超过前台阈值时直接拒绝——模型给 `cargo test` 配
 * `timeout:1200` 同步干等，是 sleep 轮询之外另一半最贵的错落点。
 *
 * 自限：缺省 timeout 不拦——快命令都不传，无法预知时长，拦了误伤不可接受；
 * 非数字/≤0 交 pi 原生报错（`Invalid timeout: ...`），不重复校验；只判数值
 * 本身（与 shell 方言无关），命令内容归 sleep-guard 管，两闸互不越界。
 * 阈值与 sleep-guard 同源（`FOREGROUND_SLEEP_MIN_SECONDS`）。
 */
export function evaluateForegroundTimeout(timeout: unknown): ForegroundTimeoutVerdict | null {
	if (typeof timeout !== "number" || !Number.isFinite(timeout) || timeout <= 0) return null;
	if (timeout <= FOREGROUND_SLEEP_MIN_SECONDS) return null;
	return {
		seconds: timeout,
		reason:
			`Blocked: explicit bash timeout of ${timeout}s exceeds the ${FOREGROUND_SLEEP_MIN_SECONDS}s foreground limit. ` +
			"Long or unpredictable-duration tasks must run via run_async (in the background; you are notified when it exits); " +
			"if the command is genuinely quick, run it without an explicit timeout.",
	};
}

/**
 * 空转闸（echo 毛病，sleep/timeout 两闸之后的行为级第三闸）。
 *
 * 病史：sleep 闸拦 `sleep N≥25`、timeout 闸拦显式 timeout≥25 之后，真机上模型
 * 退守边界改用 `bash echo wait-captureN` + `timeout: 15` 空转循环等 run_async
 * 通知——echo 瞬回、timeout 是击杀上限不是等待时长，「等待」实际只是模型推理
 * 延迟在烧 turn。词法闸每堵一个洞都在教模型闸门边界（Goodhart），病根已从
 * 「命令文本」升级到「行为」：瞬时无副作用原语在等待语境里空转。
 *
 * 触发条件（全部满足才拦，零误伤优先）：
 * 1. bash 方言（cmd/PowerShell 放行，同 sleep 闸）；
 * 2. 等待语境：有 running 后台任务，**或**本次调用带显式 timeout——后者是
 *    模型把 timeout 当等待时长的最直白供词；两者皆无的裸 echo 多半是测工具；
 * 3. 命令是**单个**顶层元素（`|`/`;`/`&&` 都会被切分成多元素——有结构副作用）；
 * 4. 首词恰为裸 `echo`（unquote 后），无重定向（重定向 = 真实写入）、
 *    无命令替换 `$(`/反引号（可能带副作用）。
 *
 * 自限：`echo > f`、`echo | tee`、`cd x && echo`、`echo $(date)`、`/bin/echo`、
 * `2>&1` fd 复制、`true`/`pwd` 等其他原语 v1 一律放行——靠教学报错把替代原语
 * 一并点名来防扩散，不靠词法无限加关键词。
 */
export interface NoopWaitOptions {
	/** 命令将跑在 bash 系方言上；false（cmd/PowerShell）= 放行。 */
	posixShell: boolean;
	/** 有 run_async 任务在跑（等待语境信号一）。 */
	hasRunningTask: boolean;
}

export interface NoopWaitVerdict {
	/** `bare echo (no-op)` 或 `bare echo with timeout 15s (no-op pseudo-sleep)`。 */
	description: string;
	/** 回给模型的完整拒绝文字（含正确写法）。 */
	reason: string;
}

const NOOP_ADVICE =
	"To wait for a run_async task, end your turn — the completion notification is guaranteed to wake you (steered into the current run while streaming, or as a fresh turn when idle). " +
	"Do real work, or end the turn and let the wake arrive. " +
	"Do not substitute other no-op commands (true, pwd, date, short sleeps) to pass time.";

export function evaluateNoopWait(
	command: string,
	timeout: unknown,
	opts: NoopWaitOptions,
): NoopWaitVerdict | null {
	if (!opts.posixShell) return null;
	// timeout 合法性归 timeout 闸/pi 原生校验；这里只把「带显式数值 timeout」当供词信号。
	const explicitTimeout = typeof timeout === "number" && Number.isFinite(timeout) && timeout > 0;
	if (!opts.hasRunningTask && !explicitTimeout) return null;
	if (typeof command !== "string" || command.trim() === "") return null;
	if (command.length > MAX_PARSED_LENGTH) return null;

	const elements = splitTopLevel(command);
	if (elements.length !== 1) return null;
	const tokens = tokenize(elements[0] as string);
	if (unquote(tokens[0] ?? "") !== "echo") return null;
	// 去重定向后词数变少 = 带重定向 = 真实写入，放行。
	if (stripRedirections(tokens).length !== tokens.length) return null;
	const args = tokens.slice(1).map(unquote).join(" ");
	if (args.includes("$(") || args.includes("`")) return null;

	const description = explicitTimeout
		? `bare echo with timeout ${timeout}s (no-op pseudo-sleep)`
		: "bare echo (no-op)";
	return {
		description,
		reason: `Blocked: ${description} — echo returns instantly and waits for nothing; the bash timeout parameter is a kill-cap, not a sleep duration. ${NOOP_ADVICE}`,
	};
}

/**
 * 判定一条 `bash` 命令是否该被拦。返回 `null` = 放行。
 *
 * 纯函数（不读 env/fs），方便把每条绕过路径钉进单测；shell 方言由调用方算。
 */
export function evaluateForegroundSleep(
	command: string,
	opts: SleepGuardOptions,
): SleepGuardVerdict | null {
	if (!opts.posixShell) return null;
	if (opts.backgroundAvailable === false) return null;
	if (typeof command !== "string" || command.trim() === "") return null;

	const elements =
		command.length > MAX_PARSED_LENGTH ? [command] : splitTopLevel(command);
	const first = elements.find((el) => el.trim() !== "");
	if (!first) return null;

	const parsed = parseSleepElement(first);
	if (!parsed) return null;
	if (parsed.seconds < FOREGROUND_SLEEP_MIN_SECONDS) return null;

	const rest = parsed.rest.length
		? parsed.rest.join(" ")
		: elements
				.slice(elements.indexOf(first) + 1)
				.map((el) => el.trim())
				.filter(Boolean)
				.join("; ");
	const description = rest
		? `sleep ${parsed.seconds} followed by: ${rest}`
		: `standalone sleep ${parsed.seconds}`;
	return {
		seconds: parsed.seconds,
		description,
		reason: `Blocked: ${description}. ${ADVICE}`,
	};
}

/** 顶层切分：`;` `\n` `&` `&&` `||` `|` `|&`；引号与 `()`/`{}` 内部不切。 */
export function splitTopLevel(command: string): string[] {
	const elements: string[] = [];
	let buf = "";
	let depth = 0;
	let quote: '"' | "'" | null = null;
	let atWordStart = true;
	let i = 0;
	const push = () => {
		const trim = buf.trim();
		if (trim) elements.push(trim);
		buf = "";
	};
	while (i < command.length) {
		const ch = command[i] as string;
		if (quote) {
			buf += ch;
			if (ch === "\\" && quote === '"' && i + 1 < command.length) {
				buf += command[i + 1];
				i += 2;
				continue;
			}
			if (ch === quote) quote = null;
			i++;
			continue;
		}
		if (ch === "\\" && i + 1 < command.length) {
			buf += ch + command[i + 1];
			i += 2;
			atWordStart = false;
			continue;
		}
		if (ch === '"' || ch === "'") {
			quote = ch;
			buf += ch;
			i++;
			atWordStart = false;
			continue;
		}
		// 注释只在词首开始（`echo foo#bar` 不算注释），吃到行尾
		if (ch === "#" && atWordStart) {
			while (i < command.length && command[i] !== "\n") i++;
			continue;
		}
		if (ch === "(" || ch === "{") {
			depth++;
			buf += ch;
			i++;
			atWordStart = false;
			continue;
		}
		if (ch === ")" || ch === "}") {
			depth = Math.max(0, depth - 1);
			buf += ch;
			i++;
			atWordStart = false;
			continue;
		}
		if (depth === 0 && (ch === ";" || ch === "\n" || ch === "&" || ch === "|")) {
			push();
			if ((ch === "&" || ch === "|") && command[i + 1] === ch) i++;
			else if (ch === "|" && command[i + 1] === "&") i++;
			atWordStart = true;
			i++;
			continue;
		}
		buf += ch;
		atWordStart = /\s/.test(ch);
		i++;
	}
	push();
	return elements;
}

interface ParsedSleep {
	seconds: number;
	/** `sleep N` 之后的剩余词（同一元素内）+ 后续顶层元素的粗拼。 */
	rest: string[];
}

/** 简单命令判定：去重定向 → 首词必须恰为 `sleep`，次词必须纯数字。 */
function parseSleepElement(element: string): ParsedSleep | null {
	const tokens = stripRedirections(tokenize(element));
	if (tokens.length < 2) return null;
	const head = unquote(tokens[0] as string);
	if (head !== "sleep") return null;
	const raw = unquote(tokens[1] as string);
	// 只认 `\d+(\.\d*)?`：`25s`/`.5`/`-1`/`0x19` 一律放行（zcode 原样）
	const m = /^(\d+(?:\.\d*)?)$/.exec(raw);
	if (!m) return null;
	const seconds = Number(m[1]);
	if (!Number.isFinite(seconds)) return null;
	return { seconds, rest: tokens.slice(2).map(unquote) };
}

/** 词法：保留引号内的空格，其余按空白切（足够喂给 `sleep N` 判定）。 */
function tokenize(element: string): string[] {
	const out: string[] = [];
	let buf = "";
	let quote: '"' | "'" | null = null;
	let i = 0;
	const push = () => {
		if (buf) out.push(buf);
		buf = "";
	};
	while (i < element.length) {
		const ch = element[i] as string;
		if (quote) {
			buf += ch;
			if (ch === "\\" && quote === '"' && i + 1 < element.length) {
				buf += element[i + 1];
				i += 2;
				continue;
			}
			if (ch === quote) quote = null;
			i++;
			continue;
		}
		if (ch === "\\" && i + 1 < element.length) {
			buf += ch + element[i + 1];
			i += 2;
			continue;
		}
		if (ch === '"' || ch === "'") {
			quote = ch;
			buf += ch;
			i++;
			continue;
		}
		if (/\s/.test(ch)) {
			push();
			i++;
			continue;
		}
		buf += ch;
		i++;
	}
	push();
	return out;
}

/** 去重定向：`> f`、`2>f`、`&> f`、`2>&1`、`< f`、`<<EOF` 都不影响「命令是什么」。 */
function stripRedirections(tokens: string[]): string[] {
	const out: string[] = [];
	let i = 0;
	while (i < tokens.length) {
		const t = tokens[i] as string;
		// 自包含的 fd 复制/关闭：2>&1、>&2、<&0、2>&-
		if (/^\d*(>>?|<<?)&\d*-?$/.test(t) || /^\d*<&\d+-?$/.test(t)) {
			i++;
			continue;
		}
		// `&>` / `&>>` 后跟目标
		if (/^&>>?$/.test(t)) {
			i += 2;
			continue;
		}
		// `>` / `2>` / `>>` / `<` 等：吞掉操作符 + 目标词
		if (/^\d*(>>?|<<?)$/.test(t)) {
			i += tokens[i + 1] === undefined ? 1 : 2;
			continue;
		}
		// 贴在一起的 `>/dev/null`、`2>err`、`<<<x`
		if (/^\d*(>>?|<<?).+/.test(t) && !/^\d*(>>?|<<?)&/.test(t)) {
			i++;
			continue;
		}
		out.push(t);
		i++;
	}
	return out;
}

function unquote(token: string): string {
	if (token.length >= 2) {
		const first = token[0];
		const last = token[token.length - 1];
		if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
			return token.slice(1, -1);
		}
	}
	return token;
}
