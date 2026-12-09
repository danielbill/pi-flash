import type { SubagentResult } from "./types.ts";

/**
 * customType of the message injected into the parent session when a
 * parent-delivery (background) child settles. Parent models only see tool
 * results for `delivery: "result"`; background runs settle after the spawning
 * turn ended, so the outcome has to enter the conversation as its own message.
 */
export const COMPLETION_TYPE = "subagent-completion";

/**
 * customType of the durable session **entry** appended the instant a
 * background child settles.
 *
 * 卡片自更新：custom entry 不是消息，不参与父会话的消息顺序，所以 pi 会在
 * `appendEntry` 当帧广播 `entry_appended`——而 completion **消息**在父会话流式
 * 期间只能被 `steer` 排到父轮当前工具调用结束（模型自己 sleep 轮询时可达
 * 数分钟），卡片于是长期停在「运行中」。宿主用这条条目把派发卡片当帧切到
 * 终态，completion 消息仍只负责模型可见的正文。
 */
export const SETTLED_ENTRY_TYPE = "subagent-settled";

/** Toast keeps to one line-ish preview; the message carries the full report. */
const TOAST_CHARS = 400;

/**
 * Reports beyond this also name the child session file. The body is never
 * truncated (dsh parity): the model decides what to read, compaction is the
 * safety net.
 */
const SESSION_HINT_CHARS = 128 * 1024;

export interface CompletionMessage {
	/** Short UI toast text (host notification strip). */
	toast: string;
	/** Toast severity（pi `ui.notify` 级别）：完成=info，中止/超轮=warning，错误=error。
	 * 2026-12 用户报：失败子代理也弹 info，PF 渲成成功框（青 check）提示出错。 */
	level: "info" | "warning" | "error";
	/** Message body delivered to the parent session. */
	content: string;
	/** Structured payload for host renderers. */
	details: Record<string, unknown>;
}

function title(result: SubagentResult): string {
	return result.stopReason === "completed"
		? "子代理完成"
		: `子代理结束（${result.errorCode ?? result.stopReason}）`;
}

/** toast 级别跟 stopReason 走：error=error；aborted（用户停）/max_turns（没跑完）
 *  =warning；completed=info。 */
function notifyLevel(result: SubagentResult): CompletionMessage["level"] {
	switch (result.stopReason) {
		case "completed":
			return "info";
		case "error":
			return "error";
		default:
			return "warning";
	}
}

function clip(text: string, max: number): string {
	return text.length > max ? `${text.slice(0, max)}…` : text;
}

/**
 * One line per stopReason, mirroring dsh `settlementSummary`
 * (`packages/subagent/subagent/src/continuation-messages.ts:104-130`).
 * pf children always accept follow-up messages (`subagent` action=send), so a
 * completed run also says it will do no further work.
 */
function settlementSummary(result: SubagentResult): string {
	const head = `Background subagent ${result.childId}`;
	switch (result.stopReason) {
		case "completed":
			return `${head} finished. Its closing message follows. It will do no further work unless you send it more.`;
		case "aborted":
			return `${head} was stopped before it finished. Its closing message follows.${resumeHint(result)}`;
		case "max_turns":
			// 轮次用尽的子代理把整份调研留在了会话文件里：明确给模型续跑入口，
			// 否则下一轮只会重新派一个、白烧一遍 token（044-5 §4.6）。
			return `${head} ran out of turn budget before it finished. Its closing message follows.${resumeHint(result)}`;
		default:
			return `${head} failed before it finished. (${result.errorCode ?? result.stopReason}) Its closing message follows.`;
	}
}

/**
 * 可续跑提示：有会话文件才给，路径原样回引，模型不必再翻卡片。
 * 只挂在中途结束的两种停因上——正常完成不需要续跑建议。
 */
function resumeHint(result: SubagentResult): string {
	if (!result.session_file) return "";
	return ` Resume it with \`subagent({ action: "spawn", resumeFrom: "${result.session_file}" })\` to continue with its full history instead of redoing the work.`;
}

/** `Structured result: {...}` tail — the machine-readable half of the notice. */
function structuredResult(result: SubagentResult): string {
	const payload: Record<string, unknown> = {
		childId: result.childId,
		stopReason: result.stopReason,
	};
	if (result.durationMs !== undefined) payload.durationMs = result.durationMs;
	if (result.session_file) payload.sessionFile = result.session_file;
	if (result.errorCode) payload.errorCode = result.errorCode;
	return JSON.stringify(payload);
}

/**
 * Terminal fields both host channels carry: the completion message's
 * `details` and the settled entry's `data` are the same flat object, so the
 * host patches cards from either source with one code path.
 */
export function completionDetails(result: SubagentResult): Record<string, unknown> {
	const details: Record<string, unknown> = {
		childId: result.childId,
		stopReason: result.stopReason,
	};
	if (result.errorCode) details.errorCode = result.errorCode;
	if (result.session_file) details.session_file = result.session_file;
	if (result.durationMs !== undefined) details.durationMs = result.durationMs;
	return details;
}

/** Payload of the settled entry (see [`SETTLED_ENTRY_TYPE`]). */
export function settledEntry(result: SubagentResult): {
	customType: string;
	data: Record<string, unknown>;
} {
	return { customType: SETTLED_ENTRY_TYPE, data: completionDetails(result) };
}

/**
 * Durable completion message for a child that died without settling.
 *
 * Two facts force this channel rather than a `subagent-settled` entry:
 * 1. `pi.appendEntry()` writes a **custom entry**, and pi keeps custom entries out
 *    of the `get_messages` snapshot (`sessionEntryToContextMessages` returns `[]`
 *    for `type: "custom"`) — a reopened session would never see it, so the card
 *    would keep replaying the ack and spin.
 * 2. A **custom message** IS in the snapshot, and the host folds every
 *    `subagent-completion` message into its card at load
 *    (`apply_completion_messages`, `crates/app/src/session/messages/model.rs`).
 *
 * Delivered with no `triggerTurn`: an idle session stores the message without
 * starting a run, so reopening a session never burns a turn on an old notice.
 * `stopReason: "aborted"` is the truthful terminal state (the child was stopped
 * before it finished) and lands on the host's warn tone, not a red error.
 * `reason` is ignored by the host (`settled_patch_fields` reads only
 * childId/stopReason/errorCode/session_file) and lets a transcript tell a user
 * abort from a process death.
 */
export function orphanCompletionMessage(
	childId: string,
	sessionFile: string | undefined,
): { customType: string; content: string; display: true; details: Record<string, unknown> } {
	const details: Record<string, unknown> = {
		childId,
		stopReason: "aborted",
		reason: "orphaned-at-reopen",
	};
	if (sessionFile) details.session_file = sessionFile;
	const resume = sessionFile
		? ` Resume it with \`subagent({ action: "spawn", resumeFrom: "${sessionFile}" })\` to continue with its full history instead of redoing the work.`
		: "";
	return {
		customType: COMPLETION_TYPE,
		content: `Background subagent ${childId} was stopped before it finished — the host process exited while it was still running, so no result was ever recorded.${resume}`,
		display: true,
		details,
	};
}

/** Builds the toast + parent-session message for one settled child. */
export function composeCompletion(result: SubagentResult): CompletionMessage {
	const details = completionDetails(result);

	const parts = [
		settlementSummary(result),
		"Its closing message:",
		result.text,
		`Structured result: ${structuredResult(result)}`,
	];
	if (result.text.length > SESSION_HINT_CHARS && result.session_file) {
		parts.push(`The full report is in the child session: ${result.session_file}`);
	}

	return {
		toast: `${title(result)} ${result.childId}: ${clip(result.text, TOAST_CHARS)}`,
		level: notifyLevel(result),
		content: parts.join("\n"),
		details,
	};
}
