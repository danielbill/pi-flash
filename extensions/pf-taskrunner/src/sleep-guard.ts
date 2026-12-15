/**
 * 前台长 sleep 守卫（095-1 §4.5，照 zcode `bash-semantics.ts:335-385` 原样）。
 *
 * 病根：模型想让「等外部状态」不占 turn 就会写 `sleep 130 && grep ...`——白占
 * 时间片、看不到中途变化、被插话就全废；现在 bash 接管后超过预算（默认 10s）的命令会被
 * 自动转后台并唤醒。最贵的错落点仍要挡住：**第一个顶层元素是 `sleep N`
 * （N ≥ 25s）的前台命令** 直接不给启动，报错里给正确写法。
 *
 * 照抄的四条绕过路径（缺一条守卫就形同虚设）：
 * 1. `sleep 30 &` / `sleep 30 > /dev/null` / `# note\nsleep 30` 都算（顶层分隔符
 *    展开、简单命令去重定向、注释先剥）；
 * 2. 数值归一：`sleep 0025` / `sleep 25.0` = 25；`sleep 25s` / `sleep .5` /
 *    `/bin/sleep 30` / `timeout 40 sleep 30` 放行（只认裸 `sleep` 首词 + 纯数字）；
 * 3. 只看**第一个**顶层元素：`echo a; sleep 30` 放行；
 * 4. 非 Bash 方言（cmd/PowerShell）放行——`until` 循环在那里根本不可用，
 *    拦了也给不出替代做法。
 * 5. **前导 `cd <path>` 剥掉再判**（2026-12-13 会话 01a26e78 教训）：本仓
 *    模型的 bash 调用几乎全带 `cd D:/ai_workspace/pi-flash && ` 前缀，
 *    只认「第一个元素」等于只认 `cd`，闸从未咬合（`cd X && sleep 45` 实测
 *    放行）。剥前导目录切换 = 解析归位，不是新语义。
 *
 * 6. **建议文案分叉：已有后台任务在跑时不再教 until-loop**（2026-12-15 会话
 *    01a27bd0 教训）：旧文案照 ZCode 抄了「To wait for a condition, use an
 *    until-loop in bash」——模型 4 秒后原样照做，起了一个后台 until 循环
 *    「监听器」盯着刚转后台的编译任务（多占一个任务、多一条完成唤醒、还给
 *    自己找了 3 次 tail 轮询的可盯目标），之后 60 秒空转 15 次。等的是
 *    **一个已在跑的后台任务**时正确做法是什么都不做：结束回合，结算会
 *    唤醒它。until-loop 只在没有后台任务、等外部条件时才教。
 *
 * 自限（这不是沙箱）：<25s 放行；`FOO=1 sleep 30` 放行（首词是赋值）；子 shell /
 * `{…}` / 控制结构不匹配；>10,000 字符或解析失败按整条原文判。
 *
 * 这是 tool_call 钩子的**唯一**一道硬闸（2026-12-06 与 zcode 完全对齐）。
 * 曾经还有两道都删了，删图与本钱教训见 index.ts tool_call 处注释：
 * 「显式 timeout>25 也拦」误把 zcode 只用于 sleep 的 25s 套到 timeout 参数，
 * 「裸 echo 空转」是无界枚举的可绕词法闸。等待的治理在机械层（bash 自动
 * 后台化 + noop 刻度守卫），不在拦命令；提示词层教学（原 wait-protocol.ts
 * 的 background_wait 节）2026-12-07 经 A/B 证实无增量，组件已删。
 */

import { FOREGROUND_SLEEP_MIN_SECONDS } from "./constants.ts";

/** 超长命令不再尝试切分（zcode 同款阈值）：按整条原文匹配。 */
const MAX_PARSED_LENGTH = 10_000;

export interface SleepGuardOptions {
	/** 命令将跑在 bash 系方言上；false（cmd/PowerShell）= 放行。 */
	posixShell: boolean;
	/** 替代做法可用性：bash 接管不可用（应急开关关掉）时不能拦（zcode 的「后台不可用」放行）。 */
	backgroundAvailable?: boolean;
	/** 是否已有后台任务在跑（registry 真值）。为 true 时建议文案换成「结束回合，结算会唤醒你」，
	 *  **不再教 until-loop**：那会造出第二个后台任务当「监听器」，把等待变成更多空转
	 *  （2026-12-15 会话 01a27bd0）。 */
	runningBackgroundTasks?: boolean;
}

export interface SleepGuardVerdict {
	seconds: number;
	/** `standalone sleep 30` 或 `sleep 30 followed by: echo done`（zcode 同格式）。 */
	description: string;
	/** 回给模型的完整拒绝文字（含正确写法）。 */
	reason: string;
}

const ADVICE_NO_RUNNING_TASK =
	"To wait for a condition, use an until-loop in bash (e.g. bash(\"until <check>; do sleep 2; done\")) — a command that outlives the foreground budget keeps running in the background and wakes you on exit. " +
	"Do not chain shorter sleeps to work around this block.";

const ADVICE_RUNNING_TASK =
	"A background task is already running — do not wait for it and do not spawn a watcher: end your turn now and you will be woken when it settles. " +
	"Do not chain shorter sleeps to work around this block.";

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
	const first = stripLeadingDirChanges(elements).find((el) => el.trim() !== "");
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
		reason: `Blocked: ${description}. ${opts.runningBackgroundTasks ? ADVICE_RUNNING_TASK : ADVICE_NO_RUNNING_TASK}`,
	};
}

/**
 * 剥掉前导的目录切换元素（`cd <path>` / `pushd <path>`）。
 *
 * 本仓模型的 bash 调用几乎全是 `cd <repo> && <真命令>`（AGENTS.md 的写法
 * 习惯）：不剥这一层，只看「第一个顶层元素」的两道闸（sleep 闸 + noop 刻度
 * 闸）都只会看到 `cd`，等于全盲——会话 01a26e78 里 10 次 `cd … && echo .`
 * 一个刻度都没记、`cd … && sleep 45` 直接放行（2026-12-13 实测）。
 *
 * 只剥**简单** `cd`/`pushd`（≤2 词）；含重定向之外的子 shell、控制结构、
 * 赋值前缀一律不剥。全部是 `cd` 时保留最后一条（本体就是它）。
 */
export function stripLeadingDirChanges(elements: string[]): string[] {
	let i = 0;
	while (i < elements.length - 1 && isDirChangeElement(elements[i] as string)) i++;
	return elements.slice(i);
}

/** `cd`/`pushd` 简单命令判定（去重定向 → 首词恰为 cd/pushd 且 ≤2 词）。 */
function isDirChangeElement(element: string): boolean {
	const tokens = stripRedirections(tokenize(element));
	if (tokens.length === 0) return false;
	const head = unquote(tokens[0] as string).toLowerCase();
	if (head !== "cd" && head !== "pushd") return false;
	return tokens.length <= 2;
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

/** 词法：保留引号内的空格，其余按空白切（足够喂给 `sleep N` 判定）。noop-wait 复用。 */
export function tokenize(element: string): string[] {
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

/** 去重定向：`> f`、`2>f`、`&> f`、`2>&1`、`< f`、`<<EOF` 都不影响「命令是什么」。noop-wait 复用。 */
export function stripRedirections(tokens: string[]): string[] {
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

export function unquote(token: string): string {
	if (token.length >= 2) {
		const first = token[0];
		const last = token[token.length - 1];
		if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
			return token.slice(1, -1);
		}
	}
	return token;
}
