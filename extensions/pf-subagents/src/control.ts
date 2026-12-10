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
import { lineageKey, phaseOf, type LineageIndex, type LineagePhase } from "./lineage.ts";
import type { SubagentManager } from "./manager.ts";
import { toolFailure, type ToolResultLike } from "./tool.ts";

const messageOf = (error: unknown): string => (error instanceof Error ? error.message : String(error));

/**
 * `list` shows at most this many agents — the same bound as pf-taskrunner's
 * `query_async_bash_task` (`MAX_QUERY_ROWS`). The answer used to grow with the
 * session's history: one row per run, forever. It is a diagnostic snapshot, the
 * transcript cards and the child session files keep the rest.
 */
export const LIST_MAX_ROWS = 20;

/** One row = one agent (one child session file), not one run. */
export interface SubagentListRow {
	/** Id of the agent's newest run — the one `send_message` / `interrupt` address. */
	childId: string;
	/** The name given at the agent's first labelled run; a resume inherits it. */
	label?: string;
	profile?: string;
	phase: LineagePhase;
	/** Stop reason of the newest run, once it ended. */
	stopReason?: string;
	/** How many times the agent ran (spawn + every resume). */
	runs: number;
	/** The agent's own session file — the `resume` handle. */
	sessionFile?: string;
	provider?: string;
	depth?: number;
}

const isRunning = (row: SubagentListRow): boolean => row.phase === "provisioning" || row.phase === "active";

/**
 * `list`: snapshot of the caller's agents — a diagnostic, never a polling API.
 *
 * Rows are grouped by agent (lineage.ts): a child that was interrupted and
 * resumed is one row whose id and state are the resumed run's, not a dead record
 * plus an anonymous one. Agents from earlier processes come from the lineage
 * index (seeded from the transcript at session_start); runs of this process take
 * their phase from the manager, which normalises settled records. Running agents
 * first, then newest first, capped at [`LIST_MAX_ROWS`].
 */
export function runList(manager: SubagentManager, parentId: string, lineage?: LineageIndex): ToolResultLike {
	const descriptors = new Map(manager.list(parentId).map((d) => [d.childId, d]));
	const rows: SubagentListRow[] = [];
	const covered = new Set<string>();
	// 谱系里已有的会话文件：这些子代理的每一次运行都并进了各自那一行，
	// 不能再按「未被覆盖的运行」单独出一行（被打断的 sub-1 + 续跑的 sub-2）
	const coveredFiles = new Set<string>();
	if (lineage && (lineage.sessionFile === undefined || lineage.sessionFile === parentId)) {
		for (const agent of lineage.entries()) {
			coveredFiles.add(lineageKey(agent.sessionFile));
			const newest = agent.runs[agent.runs.length - 1];
			if (!newest) continue;
			const live = descriptors.get(newest);
			if (live) covered.add(newest);
			rows.push({
				childId: newest,
				label: agent.label,
				profile: agent.profile,
				// 本进程的运行以 manager 快照为准（已结算的会被归一成终态）
				phase: live ? live.phase : phaseOf(agent.stopReason),
				stopReason: live ? live.stopReason : agent.stopReason,
				runs: agent.runs.length,
				sessionFile: agent.sessionFile,
				...(live ? { provider: live.provider, depth: live.depth } : {}),
			});
		}
	}
	// Children without a lineage row: no session file (draft / external backend),
	// or no index at all — one row per run, newest first (manager order is oldest first).
	for (const d of [...descriptors.values()].reverse()) {
		if (covered.has(d.childId) || (d.sessionFile && coveredFiles.has(lineageKey(d.sessionFile)))) continue;
		rows.push({
			childId: d.childId,
			label: d.label,
			profile: d.profile,
			phase: d.phase,
			stopReason: d.stopReason,
			runs: 1,
			...(d.sessionFile ? { sessionFile: d.sessionFile } : {}),
			provider: d.provider,
			depth: d.depth,
		});
	}
	const running = rows.filter(isRunning);
	const finished = rows.length - running.length;
	const shown = [...running, ...rows.filter((row) => !isRunning(row))].slice(0, LIST_MAX_ROWS);
	const omitted = rows.length - shown.length;
	const children = shown.map(({ childId, label, profile, phase, stopReason, runs, sessionFile, provider, depth }) => ({
		childId,
		...(label ? { label } : {}),
		...(profile ? { profile } : {}),
		phase,
		...(stopReason ? { stopReason } : {}),
		runs,
		...(sessionFile ? { sessionFile } : {}),
		...(provider ? { provider } : {}),
		...(depth !== undefined ? { depth } : {}),
	}));
	return {
		content: [
			{
				type: "text",
				text:
					`${running.length} running / ${finished} finished — snapshot only, do not poll: finished children notify you on their own. ` +
					"One row per agent (runs = how many times it ran); `childId` is its latest run, `sessionFile` its resume handle.",
			},
			{ type: "text", text: JSON.stringify(children) },
			...(omitted > 0
				? [
						{
							type: "text" as const,
							text: `(+${omitted} earlier agents omitted: the newest ${LIST_MAX_ROWS} are shown)`,
						},
					]
				: []),
		],
		structuredContent: { action: "list", children, omitted },
		details: { action: "list", children, omitted },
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
