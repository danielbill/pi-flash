/**
 * 空转识别（noop-wait）——2026-12-16 第五次回归后的定稿：**不教学，直接停模型**。
 *
 * 病史（每次修的都只是诱因，真正没治的是模型自己的空转采样）：
 * - 2026-12-07 首次设「先教后拦」：前 2 次刻度只追加教学注，第 3 次才拦；
 *   对应会话 01a24f51 的 echo 连发。
 * - 2026-12-13 cd 前缀盲区（会话 01a26e78：`cd … && echo .` 恒为两条 → 零刻度）。
 * - 2026-12-15 轮询/exit 破坏梯子（会话 01a27bd0：tail 在跑任务输出被当「真工作」
 *   清零台账，15 次刻度只拦到 2 次）。
 * - 2026-12-16 用户拍板（zcode 实录对照：同模型在 zcode 里没有空转闸也从不空转）：
 *   教学注与长拦截文案本身就是等待期上下文噪声；空转（无信息增益命令、或读在跑
 *   任务输出）一旦命中就 `block + terminate` 立刻停止本回合，不再先教两次。
 * - 2026-12-19 用户拍板查看间隔锁（决策 #29）：同一运行中任务首次查看放行
 *   （正常诊断/用户要求），之后 1 分钟内再查 block+terminate，满 1 分钟放行；
 *   间隔不外露给模型（禁用文案不写秒数）。
 *
 * 闸只负责「停」：读 / 停 / 写等真工作（产生外部状态信息）永不判空转；
 * 无等待语境（没有 running 后台任务）的 echo 等是正常输出/脚本片段，不判。
 *
 * 自限（照抄时别当沙箱）：只认**单条**简单命令（`echo a; ls` 混了真工作不算）；
 * **前导 `cd <path>` / `pushd <path>` 先剥掉再判**；重定向剥掉后判定；
 * 非 Bash 方言放行；>10,000 字符放行。
 */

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
	// `exit 0`：2026-12-15 会话 01a27bd0 实录——模型用它当填空。
	"exit",
]);

export interface NoopTickOptions {
	/** 命令将跑在 bash 系方言上；false（cmd/PowerShell）= 不判。 */
	posixShell: boolean;
}

/**
 * 轮询判定：命令里出现了某个**正在运行的任务**的 taskId——就是在读它的
 * 输出文件当填空（`tail -3 <task.out>` / `cat …` / `grep …`）。
 * 读一个还没结算的任务的输出是轮询不是工作：它既拿不到完整结果
 * （管道还缓冲着），真正的结果要等结算唤醒。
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

/**
 * read 工具的轮询判定：读的路径指向某个**正在运行的任务**的输出文件
 * （路径含 taskId —— 2026-12-18 会话 01a28b35 实录：bash 闸拦得住，read
 * 是盲区，3 次泄漏）。与 bash 轮询同一理由：管道还缓冲着，读不到完整
 * 结果，真正的结果要等结算唤醒；读在跑任务的 .out 是轮询不是工作。
 * 只认 taskId 子串（分隔符/大小写/绝对相对路径怎么写都命中）。纯函数。
 */
export function classifyRunningOutputRead(
	path: string,
	running: ReadonlyArray<{ taskId: string }>,
): string | null {
	if (typeof path !== "string") return null;
	const trimmed = path.trim();
	if (trimmed === "") return null;
	const hay = trimmed.toLowerCase();
	for (const task of running) {
		const id = task.taskId ?? "";
		if (id && hay.includes(id.toLowerCase())) return id;
	}
	return null;
}

/** 判定一条 bash 命令是否是「空转」。返回命中命令原文（trim 后）或 `null`。纯函数。 */
export function classifyNoopTick(command: string, opts: NoopTickOptions): string | null {
	if (!opts.posixShell) return null;
	if (typeof command !== "string") return null;
	const trimmed = command.trim();
	if (trimmed === "" || trimmed.length > MAX_PARSED_LENGTH) return null;

	const elements = stripLeadingDirChanges(splitTopLevel(trimmed));
	// 只认单条简单命令：`echo a; ls` / `echo a && grep …` 混着真工作，不算空转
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

/** 命中空转时的拦截理由：只陈述「禁止什么」，不教学不解释（2026-12-16 用户拍板）；
 *  轮询为 2026-12-19 用户拍板的简句出路（不暴露间隔）。
 *  效果同计划被否：告知理由后直接停机，模型不再有任何输出。 */
export function noopStopReason(kind: "no-op" | "poll" = "no-op"): string {
	return kind === "poll"
		? "Blocked: do not check a running task's output frequently — do real work or just wait."
		: "Blocked: no-op command is not allowed.";
}
