/**
 * 空转刻度守卫（noop-wait）——2026-12-07 真机回归后的重设计（095-1 §4.5）。
 *
 * 病根（session 01a24f51 全程实录）：glm-5.3-flash 把 cargo test 转后台后，
 * 用 `echo wait-for-tests`、`echo .` 连发空转刻度「等通知」——**连用户两次
 * steer（"Wait for notification"、"你别没事echo"）都只能压一轮**。提示词层
 * 教学（回执出路 + background_wait 节）对弱模型已证不足，必须机械反馈。
 *
 * 与 2026-12-06 被删的旧「裸 echo 闸」的三点本质区别（旧闸的删闸理由全部失效）：
 * 1. 旧闸「无 running 上下文就放行」是启发式；**bash 接管后执行权在扩展手里，
 *    running 任务数是 executor 自己的 registry 真值**，不再是猜；
 * 2. 旧闸是**无条件拦**（模型第一次 echo 就吃闭门羹，Goodhart 教门在哪里）；
 *    新闸是**先教后拦**——前两次只在 echo 结果上追加教学注（零伤害，真误判
 *    也不丢输出），第三次连续空转才拦。拦的是 demonstrated abuse（模型已经
 *    连续三次证明自己在刷刻度），不是词法预防；
 * 3. 旧闸的「无界枚举」担忧还在，但方向反转：枚举漏掉的变异（模型换 `:`、
 *    `hostname`）只是拿不到反馈=回归现状，**永远不会比现状更差**；而拦错
 *    真工作的风险被形状限定压到最低——只认「输出完全由参数决定」的命令
 *    （echo/printf 常量、true、pwd、date……），`ls`/`grep`/`cat` 这类
 *    产生外部状态信息的命令永远不算刻度。
 *
 * 自限（照抄时别当沙箱）：只认**单条**简单命令（`echo a; ls` 混了真工作不算）；
 * **前导 `cd <path>` / `pushd <path>` 先剥掉再判**（2026-12-13 会话 01a26e78：
 * 模型的每条命令都带 `cd D:/ai_workspace/pi-flash && ` 前缀，不剥则
 * `cd … && echo .` 恒为“两条” → 一个刻度都不记 → 闸从未咬合）；
 * 重定向剥掉后判定（`echo x > file` 有副作用，理论上算刻度——等待语境下
 * 这是罕见的 marker-file 技巧，误注无害、误拦在第三次才发生）；非 Bash
 * 方言放行；>10,000 字符放行。
 */

import { NOOP_TICK_BLOCK_AT } from "./constants.ts";
import {
	splitTopLevel,
	stripLeadingDirChanges,
	stripRedirections,
	tokenize,
	unquote,
} from "./sleep-guard.ts";

/** 超长命令不再尝试切分（与 sleep 闸同款阈值）：整条原文不判。 */
const MAX_PARSED_LENGTH = 10_000;

/**
 * 「无信息增益」命令首词集合：输出完全由参数/内部状态决定，跑得再快也
 * 不会从外部世界带回任何新状态——等待语境下它们唯一的用途就是刷刻度。
 * `sleep`（任意时长）也在内：<25s 的 sleep 是 sleep 闸放行的残余，
 * 同样是「假装等」；≥25s 根本到不了这里（sleep 闸先拦）。
 * `ls`/`grep`/`cat`/`git status` 等产生外部状态信息的命令**刻意不在内**。
 */
const NOOP_HEADS = new Set([
	"echo",
	"printf",
	"true",
	"false",
	":",
	"pwd",
	"date",
	"hostname",
	"whoami",
	"sleep",
	// `exit 0`：2026-12-15 会话 01a27bd0 实录——模型用它当填空，不在表里于是
	// 干净放行 **且把连续刻度台账清零**（下一轮从 tick 1 重数）。
	"exit",
]);

export interface NoopTickOptions {
	/** 命令将跑在 bash 系方言上；false（cmd/PowerShell）= 不判。 */
	posixShell: boolean;
}

/**
 * 轮询判定：命令里出现了某个**正在运行的任务**的 taskId——就是在读它的
 * 输出文件当填空（`tail -3 <task.out>` / `cat …` / `grep …`）。
 *
 * 2026-12-15 会话 01a27bd0 教训：这类命令以前被当成「不是刻度」，**把连续
 * 刻度台账清零**（7 次刻度只拦到 2 次，其余全被 tail/git status/exit 0
 * 打断梯子）。读一个还没结算的任务的输出是轮询不是工作：它既拿不到完整
 * 结果（管道还缓冲着），真正的结果要等结算唤醒。
 *
 * 只认 taskId（唯一、路径怎么写都命中）；非 Bash 方言/空/超长放行。纯函数。
 */
export function classifyRunningOutputPoll(
	command: string,
	running: ReadonlyArray<{ taskId: string }>,
	opts: NoopTickOptions,
): string | null {
	if (!opts.posixShell) return null;
	if (typeof command !== "string") return null;
	const trimmed = command.trim();
	if (trimmed === "" || trimmed.length > MAX_PARSED_LENGTH) return null;
	const hay = trimmed.toLowerCase();
	for (const task of running) {
		const id = task.taskId ?? "";
		if (id && hay.includes(id.toLowerCase())) return id;
	}
	return null;
}

/** 判定一条 bash 命令是否是「空转刻度」。返回刻度描述（原命令）或 `null`。纯函数。 */
export function classifyNoopTick(command: string, opts: NoopTickOptions): string | null {
	if (!opts.posixShell) return null;
	if (typeof command !== "string") return null;
	const trimmed = command.trim();
	if (trimmed === "" || trimmed.length > MAX_PARSED_LENGTH) return null;

	const elements = stripLeadingDirChanges(splitTopLevel(trimmed));
	// 只认单条简单命令：`echo a; ls` / `echo a && grep …` 混着真工作，不算刻度
	if (elements.length !== 1) return null;
	const tokens = stripRedirections(tokenize(elements[0] as string));
	if (tokens.length === 0) return null;
	const head = unquote(tokens[0] as string).toLowerCase();
	if (!NOOP_HEADS.has(head)) return null;
	// `sleep` 只认纯数字时长（`sleep 25s`/`sleep .5` 与 sleep 闸同口径放行）
	if (head === "sleep") {
		const raw = tokens[1] === undefined ? "" : unquote(tokens[1] as string);
		if (!/^(\d+(?:\.\d*)?)$/.test(raw)) return null;
	}
	return trimmed;
}

export interface NoopTickVerdict {
	/** 本会话连续刻度数（含本次）。 */
	count: number;
	/** 达到拦截阈值。 */
	blocked: boolean;
	/** 近几次刻度（拦截文案里点名）。 */
	history: string[];
}

/**
 * 连续刻度台账：按会话键（v1 单 pi 进程只挂一个焦点会话，统一用 ""）记
 * 「连续」空转——任何非刻度命令、后台任务结算（等待结束/状态变了）都会清零。
 * 刻度计数在 tool_call 钩子里记账（单点记账，bash-override 注解只读不记，
 * 避免同一条命令记两次）。
 */
export class NoopTickTracker {
	#state = new Map<string, { count: number; history: string[] }>();

	record(key: string, command: string, blockAt: number = NOOP_TICK_BLOCK_AT): NoopTickVerdict {
		const prev = this.#state.get(key) ?? { count: 0, history: [] };
		const count = prev.count + 1;
		const history = [...prev.history, command].slice(-5);
		this.#state.set(key, { count, history });
		return { count, blocked: count >= blockAt, history };
	}

	/** 当前刻度读数（注解文案用；只读不记）。 */
	peek(key: string): NoopTickVerdict {
		const { count, history } = this.#state.get(key) ?? { count: 0, history: [] };
		return { count, blocked: count >= NOOP_TICK_BLOCK_AT, history };
	}

	/** 非刻度命令经过 → 清零（「连续」的语义）。 */
	reset(key: string): void {
		this.#state.delete(key);
	}

	/** 后台任务结算 → 全清（等待语境变化，旧刻度不再连续）。 */
	resetAll(): void {
		this.#state.clear();
	}
}

/** 运行中任务的一行摘要（注解/拦截文案里点名模型在等什么）。
 * 已自动延长的任务带一句指向（095-2 决策 #21 护栏 4）：闸开启时模型最需要
 * 知道的就是「这个任务已经延过时了，等它」而不是干别的。 */
export function runningTasksSummary(
	running: Array<{ taskId: string; command: string; startedAt: number; timeoutMs?: number; capMs?: number }>,
	now: number,
): string {
	if (running.length === 0) return "";
	return running
		.slice(0, 3)
		.map((t) => {
			const extended = t.capMs !== undefined && t.timeoutMs !== undefined && t.capMs > t.timeoutMs;
			const mark = extended ? ", auto-extended — let it finish" : "";
			return `${shortId(t.taskId)} ${shortCommand(t.command)} (${fmtElapsed(now - t.startedAt)}${mark})`;
		})
		.join("; ");
}

function shortId(taskId: string): string {
	// 现行格式 task-<rand6>-<秒级时间戳>：短 id 只留随机段；旧 UUID 格式（存量台账
	// 重放）仍截前 8 位十六进制。
	const m = /^task-([0-9a-z]{6})-[0-9]{12}$/.exec(taskId);
	if (m) return `task-${m[1]}`;
	const legacy = /^task_([0-9a-f]{8})/.exec(taskId);
	return legacy ? `task_${legacy[1]}` : taskId;
}

function shortCommand(command: string): string {
	const oneLine = command.replace(/\s+/g, " ").trim();
	return oneLine.length > 60 ? `${oneLine.slice(0, 57)}…` : oneLine;
}

function fmtElapsed(ms: number): string {
	const s = Math.max(0, Math.round(ms / 1000));
	if (s < 60) return `${s}s`;
	return `${Math.floor(s / 60)}m${s % 60}s`;
}

/** 刻度注解（第 1–2 次）：追加到 echo 的真实输出后面，不拦不丢信息。 */
export function noopTickNote(
	command: string,
	count: number,
	runningDesc: string,
	blockAt: number = NOOP_TICK_BLOCK_AT,
): string {
	return (
		`Note: \`${command}\` returned instantly and told you nothing — no-op tick ${count} while background tasks still run (${runningDesc}). ` +
		`A no-op cannot pass time: the completion notice only arrives after you END YOUR TURN. ` +
		`Do real work now, or end the turn and wait. Ticks repeat to ${blockAt}+ are blocked.`
	);
}

/** 轮询注解（第 1–2 次）：读在跑任务输出时追加的教学注（措辞与 noopTickNote 平行）。 */
export function pollTickNote(
	command: string,
	taskId: string,
	count: number,
	runningDesc: string,
	blockAt: number = NOOP_TICK_BLOCK_AT,
): string {
	return (
		`Note: \`${command}\` is a poll — reading the live output of running task ${shortId(taskId)} is not work; poll tick ${count} while background tasks still run (${runningDesc}). ` +
		`The output is incomplete until the task settles, and the completion notice only arrives after you END YOUR TURN. ` +
		`Do real work now, or end the turn and wait. Ticks repeat to ${blockAt}+ are blocked.`
	);
}

/** 拦截文案（第 3 次起）：zcode 式教学拒绝，点名历史刻度与正确出路。 */
export function noopBlockReason(
	command: string,
	verdict: NoopTickVerdict,
	runningDesc: string,
	kind: "no-op" | "poll" = "no-op",
): string {
	const ticks = verdict.history.map((c) => `\`${c}\``).join(", ");
	const what = kind === "poll" ? "poll" : "no-op";
	const why =
		kind === "poll"
			? `Polls cannot wait — the output stays incomplete until the task settles and the notification only arrives after you end your turn. `
			: `No-ops cannot wait — each returns instantly and the notification only arrives after you end your turn. `;
	return (
		`Blocked: \`${command}\` is your ${verdict.count}${ordinal(verdict.count)} consecutive ${what} while background tasks are still running (${runningDesc}). ` +
		`Your recent ${kind === "poll" ? "polls" : "no-ops"}: ${ticks}. ` + why +
		`End your turn now and do real work, or just wait; the wake cannot be missed.`
	);
}

function ordinal(n: number): string {
	const rem10 = n % 10;
	const rem100 = n % 100;
	if (rem10 === 1 && rem100 !== 11) return "st";
	if (rem10 === 2 && rem100 !== 12) return "nd";
	if (rem10 === 3 && rem100 !== 13) return "rd";
	return "th";
}
