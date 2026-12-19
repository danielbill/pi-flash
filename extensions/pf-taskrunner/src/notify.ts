/**
 * 结算 / 自动延长两类**唤醒**消息的正文（纯函数，2026-12-13 从 index.ts 提出）。
 *
 * 提出来的理由：这两段是全模块最需要逐字审的地方（模型读的是它们，不是代码），
 * 但原来只能靠「真等 10 分钟被杀」才能验——提成纯函数后可以逐条钉死。
 *
 * 判据统一（095-2 决策 #19/#21）：**有可执行的下一步才唤醒**。
 * - 结算：读输出文件 / 改 timeout 重跑；
 * - 延长：唯一出口是「结束回合继续等」或「stop」——所以文案必须把 stop 的
 *   反面（不要 stop 后重跑）与最省力选项（结束回合）都写出来。
 */

import { RECEIPT_TAIL_LINES } from "./constants.ts";
import { fmtDuration } from "./tools.ts";
import type { TaskSnapshot } from "./types.ts";

/** 结算正文：终态 + 耗时 + （撞上限时的）硬顶点明 + （估低时的）预估对照。
 * `tail`（`readReceiptTail` 读的末 50 行）直接附在回执里：模型不用再发
 * read / sleep+tail 去偷看输出（2026-12-19 用户提议）。 */
export function completionContent(snap: TaskSnapshot, tail?: string | null): string {
	const exit = snap.exitCode === undefined || snap.exitCode === null ? "" : ` exit=${snap.exitCode}`;
	const dur = snap.durationMs === undefined ? "" : ` ${(snap.durationMs / 1000).toFixed(1)}s`;
	const out = snap.outputPath ? `\nOutput: ${snap.outputPath}` : "";
	// 撞上硬顶必须点明：只说 killed 的话模型不知道改什么，会拿同一个 timeout 再
	// 试一遍（会话 01a26f10：check_arch.sh 同一 120s 连试两次，白烧 4 分钟）。
	// 2026-12-13 软预估后硬顶可能是**自动延长**来的：那时要同时报预估与硬顶，
	// 否则模型会以为自己设的就是 10 分钟。未声明 timeout 而走默认锅盖的不解释
	// ——那不是模型算错。
	const capMs = snap.capMs ?? snap.timeoutMs;
	const capNote =
		snap.status === "killed" && snap.signal === "SIGKILL" && snap.timeoutMs !== undefined && capMs !== undefined
			? capMs > snap.timeoutMs
				? ` It hit the ${fmtDuration(capMs)} hard cap (auto-extended once from your ${fmtDuration(snap.timeoutMs)} estimate); give it a larger timeout if it needs more time.`
				: ` It hit its ${fmtDuration(capMs)} timeout cap; rerun with a larger timeout if it needs more time.`
			: "";
	// 预估 vs 实际（免费教学，不额外唤醒）：只在真的越过预估时点一句。
	// 排除 killed（已有硬顶点明）与 stopped（那是模型自己的分诊决策，不是
	// 估低——2026-12-14 会话 01a272be：izo1rv 主动 stop 后收到“估低了”，
	// 教训发错了对象）。
	const estimateNote =
		(snap.status === "completed" || snap.status === "failed") &&
		snap.timeoutMs !== undefined &&
		snap.durationMs !== undefined &&
		snap.durationMs > snap.timeoutMs
			? ` Your ${fmtDuration(snap.timeoutMs)} timeout estimate was short (it ran ${fmtDuration(snap.durationMs)}); budget more next time.`
			: "";
	// 【实验 2026-12-11】「bash_bg_task for status」摘掉：工具已无 list。原句：
	// `Read the output file above for the tail; bash_bg_task for status.`
	// 2026-12-19：尾巴直接进回执，有 tail 就不再叫模型 read 一遍。
	const tailBlock = tail ? `\nLast ${RECEIPT_TAIL_LINES} lines of output:\n${tail}` : snap.outputPath ? "\nRead the output file above for the tail." : "";
	return `Background task ${snap.taskId} ${snap.status}${exit}${dur}.${capNote}${estimateNote}${out}${tailBlock}`;
}

/**
 * 预估到点自动延长的唤醒文案（095-2 决策 #21，2026-12-13 二改）。
 *
 * 四条护栏全在这一段里：
 * 1. 「结束回合」是最省力选项——明写「Nothing to answer here」；
 * 2. 只禁「因为估算过期就 stop+重派」（原始会话的行为正是杀→重派，白烧已跑的
 *    几分钟）——**不再绝对禁止**：真卡死时 stop 是正确动作。用户 2026-12-13
 *    追问「那如果是卡住了呢」，绝对禁令会把“慢”与“死”一起锁死；
 * 3. 给出卡死的**判据**（网络等待 / 文件锁 / 死循环）与封顶重跑写法
 *    （`timeout 60 <cmd>`）——让它有地方下手，而不是只剩 echo；
 * 4. 带硬顶与已跑时长——模型能自己算出还剩多少，不用去翻旧回执。
 *
 * 为何不报「已产出 N 字节」：管道缓冲下它恒定（会话 01a26f10 从头到尾 38 B），
 * 不是活性信号（决策 #20）——卡死判据只能靠“这条命令在等什么”。
 */
export function extensionContent(snap: TaskSnapshot, now: number = Date.now(), tail?: string | null): string {
	const declared = snap.timeoutMs ?? snap.capMs;
	const cap = snap.capMs ?? snap.timeoutMs;
	const elapsed = Math.max(0, now - snap.startedAt);
	const out = snap.outputPath ? `\nOutput: ${snap.outputPath}` : "";
	// 超时唤醒正是要判断「卡死还是继续等」：把当前输出尾巴直接送到眼前，
	// 不必为看一眼而发 tail/cat 轮询。
	const tailBlock = tail ? `\nLast ${RECEIPT_TAIL_LINES} lines of output so far:\n${tail}` : "";
	return (
		`Background task ${snap.taskId} is still running: your ${fmtDuration(declared)} timeout estimate expired, so it was auto-extended once to a ${fmtDuration(cap)} hard cap (${fmtDuration(elapsed)} elapsed).` +
		` That expiry only means the estimate was low — do not stop it just for that; it will very likely finish before the cap.` +
		` If you think it is genuinely stuck (a network wait, a file lock, an endless loop), stop it with bash_bg_task stop and rerun it bounded (e.g. \`timeout 60 <cmd>\`); otherwise end your turn — nothing to answer here, you will be woken when it settles.${out}${tailBlock}`
	);
}
