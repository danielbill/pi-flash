/**
 * Control actions of the `subagent` tool: `list`, `send_message`, `interrupt`.
 *
 * They never admit a child, so they skip the module switch (a disabled module
 * stops new dispatch only; a running child must stay steerable and stoppable)
 * and return no dispatch fields. Every result carries `details.action`: that is
 * what lets the host keep these calls off the subagent ledger and render them
 * as plain tool cards, and lets the transcript scan tell them from dispatch
 * acks (toolResult messages carry `toolName` + `details`, never the args).
 *
 * Payload conventions follow the dispatch half: `structuredContent` camelCase
 * for code-mode scripts, `details` snake_case for the host.
 */

import { SubagentError, SubagentErrorCode } from "./errors.ts";
import type { SubagentManager } from "./manager.ts";
import { toolFailure, type ToolResultLike } from "./tool.ts";

const messageOf = (error: unknown): string => (error instanceof Error ? error.message : String(error));

/** `list`: snapshot of the caller's children — a diagnostic, never a polling API. */
export function runList(manager: SubagentManager, parentId: string): ToolResultLike {
	const children = manager.list(parentId).map((d) => ({
		childId: d.childId,
		phase: d.phase,
		label: d.label,
		provider: d.provider,
		depth: d.depth,
		profile: d.profile,
		stopReason: d.stopReason,
	}));
	return {
		content: [
			{ type: "text", text: "Snapshot only — do not poll: finished children notify you on their own." },
			{ type: "text", text: JSON.stringify(children) },
		],
		structuredContent: { action: "list", children },
		details: { action: "list", children },
	};
}

/** `send_message`: follow-up to a running or parked child. */
export async function runSend(manager: SubagentManager, childId: string, message: string): Promise<ToolResultLike> {
	const activation = manager.activation(childId);
	if (!activation) {
		return toolFailure("send_message", SubagentErrorCode.PROVIDER_UNKNOWN, `unknown child ${childId}`);
	}
	try {
		await activation.send(message);
		return {
			content: [{ type: "text", text: `delivered to ${childId}` }],
			structuredContent: { action: "send_message", childId, delivered: true },
			details: { action: "send_message", child_id: childId, delivered: true },
		};
	} catch (error) {
		// 结算后的子代理不再接单：manager 抛 ADMISSION_CLOSED（文案指向 resume 入口）
		const code = SubagentError.is(error) ? error.code : SubagentErrorCode.ADMISSION_CLOSED;
		return toolFailure("send_message", code, messageOf(error));
	}
}

/** `interrupt`: stop a child's current turn; settled children are a no-op. */
export async function runInterrupt(manager: SubagentManager, childId: string): Promise<ToolResultLike> {
	try {
		const outcome = await manager.interruptChild(childId);
		return {
			content: [{ type: "text", text: `${childId}: ${outcome}` }],
			structuredContent: { action: "interrupt", childId, outcome },
			details: { action: "interrupt", child_id: childId, outcome },
		};
	} catch (error) {
		const code = SubagentError.is(error) ? error.code : SubagentErrorCode.PROVIDER_UNKNOWN;
		return toolFailure("interrupt", code, messageOf(error));
	}
}
