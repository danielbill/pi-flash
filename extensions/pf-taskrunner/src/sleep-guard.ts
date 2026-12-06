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
 *
 * 这是 tool_call 钩子的**唯一**一道硬闸（2026-12-06 与 zcode 完全对齐）。
 * 曾经还有两道都删了，删图与本钱教训见 index.ts tool_call 处注释：
 * 「显式 timeout>25 也拦」误把 zcode 只用于 sleep 的 25s 套到 timeout 参数，
 * 「裸 echo 空转」是无界枚举的可绕词法闸。等待的治理在提示词层
 * （wait-protocol.ts 的 background_wait 节）+ run_async 出口，不在拦命令。
 */

import { FOREGROUND_SLEEP_MIN_SECONDS, FOREGROUND_TIMEOUT_BUDGET_SECONDS } from "./constants.ts";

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

/**
 * 前台阻塞预算闸（zcode `auto_on_timeout` 在 pi 上的等价物，与 sleep 闸并列为
 * 唯一两道硬闸）。
 *
 * 病根：pi 的 `bash` 没有「超过预算就转后台」——`timeout` 参数是**击杀上限**，
 * 到点进程被杀、干活全白（zcode 到点是转后台继续跑）。模型给一个截图脚本配
 * `timeout: 240` 就是拿 turn 换 4 分钟阻塞，还赌它 4 分钟内能完（真机实录：
 * water-world capture.py 240s）。所以声明超预算的后台化候选必须在派发前拒。
 *
 * 阈值取 zcode 的真实预算 `DEFAULT_BASH_TIMEOUT_MS`（120s）——**不是** sleep 闸的
 * 25s（25s 在 zcode 只用于拦 `sleep` 命令；把它套到 `timeout` 参数上是我此前的
 * 误读，既误伤 `cargo test`+`timeout:120` 这类正当用法，又制造了「退守写
 * timeout:15」的 Goodhart 边界）。
 *
 * 自限：缺省 timeout 不拦（快命令都不传，无法预知时长）；非数字/≤0 交 pi 原生
 * 报错；≤120s 不拦（zcode 默认预算内的前台阻塞是正当的）。
 */
export interface ForegroundBudgetVerdict {
	/** 超预算的显式 timeout 值（秒）。 */
	seconds: number;
	/** 回给模型的完整拒绝文字（含正确写法）。 */
	reason: string;
}

export function evaluateForegroundBudget(timeout: unknown): ForegroundBudgetVerdict | null {
	if (typeof timeout !== "number" || !Number.isFinite(timeout) || timeout <= 0) return null;
	// 有意的宽限：恰好等于预算的不拦（与 zcode 一致，120s 是允许值）。
	if (timeout <= FOREGROUND_TIMEOUT_BUDGET_SECONDS) return null;
	return {
		seconds: timeout,
		reason:
			`Blocked: this foreground \`bash\` call declares a ${timeout}s timeout, over the ${FOREGROUND_TIMEOUT_BUDGET_SECONDS}s foreground budget. ` +
			"The bash timeout parameter is a kill-cap, not a patience setting: the turn blocks for up to that long and then the process is killed, work lost. " +
			"Run long or unpredictable-duration work with run_async instead (it survives across turns, and you are notified when it exits): " +
			'run_async({ command: "<the same command>", description: "<what it does>" }).',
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
