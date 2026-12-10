/**
 * The `subagent` tool: one tool, five actions.
 *
 * | action       | owns (★ = required)                                                        |
 * | ------------ | -------------------------------------------------------------------------- |
 * | spawn        | ★prompt  profile? model? cwd? label? maxloop? blocking?                    |
 * | resume       | ★sessionFile  message?  blocking?                                         |
 * | list         | —                                                                          |
 * | send_message | ★childId  ★message                                                         |
 * | interrupt    | ★childId                                                                   |
 *
 * [`ACTION_PARAMETERS`] is the single source of truth: the JSON Schema
 * ([`subagentParameters`]), the description and the `execute` dispatch all
 * derive from it. The schema is flat (`action` first, one level deep) because
 * that is the shape every provider channel passes through unchanged; the
 * per-action contract is enforced by `if/then` branches, so a call that misses
 * a required field or carries another action's field is rejected by argument
 * validation — naming the field — and never reaches `execute`.
 *
 * spawn / resume are **dispatch** calls: they admit a child, and the host puts
 * them on the subagent ledger and renders the subagent card. list / send_message
 * / interrupt are **control** calls: they never change the child set, and every
 * result carries `details.action`, so the host and the transcript scan can tell
 * a control result from a dispatch ack without the call args.
 *
 * Dispatch mechanics (dsh parity, `tool-subagent/src/index.ts`
 * `startActivation({ delivery: 'parent' })`): the call only admits the child and
 * returns its id; the run is owned by the manager and its answer arrives as a
 * settlement message. The parent's turn is therefore never parked by a
 * delegation — whether the parent keeps working or yields to the human is a
 * property of the code, not of the wording.
 *
 * Identity (lineage.ts): a `childId` names one run; the child session file names
 * the agent. A `resume` continues an ended run under a fresh id and inherits the
 * agent's label / profile / model from its previous run, so the host shows one
 * agent whose state simply changes instead of a dead record plus an anonymous one.
 *
 * `delivery: "caller"` survives for programmatic callers that must consume the
 * answer inline (code-mode fan-out reads `structuredContent.text`); it is an
 * explicit `blocking: true` opt-in because it parks the parent turn for the
 * child's whole run.
 *
 * The description is generated from the profile's context inheritance so the model
 * cannot claim to see a conversation the child never received (dsh-subagent does
 * the same with two phrasings).
 */

import { resolve } from "node:path";

import { assertResumable } from "./backends/local.ts";
import { asSubagentError, SubagentError, SubagentErrorCode } from "./errors.ts";
import type { ProfileSummary } from "./profile.ts";
import type { LineageIndex } from "./lineage.ts";
import type { SubagentManager } from "./manager.ts";
import type { Delivery, SubagentResult } from "./types.ts";

export interface DelegationToolOptions {
	manager: SubagentManager;
	providerName: string;
	/** Tool name; must be unique among loaded delegation tools. */
	name?: string;
	/** Default profile id when the model does not choose one. */
	defaultProfile?: string;
	/** Profiles the model may choose. Empty means it cannot override the default. */
	allowedProfiles?: string[];
	/** Whether the backend child starts from the parent's completed history. */
	inheritsParentContext: boolean;
	/** Agent index of the session: a `resume` inherits label / profile / model from
	 * the agent it continues, and every admitted run is recorded into it. */
	lineage?: LineageIndex;
}

export interface DelegationContext {
	parentId: string;
	/** Parent's own session file: resuming it would fork the parent into a child
	 * that writes the parent's transcript, so it is rejected. */
	parentSessionFile?: string;
	/** Depth of the calling agent; the child is one deeper. */
	depth: number;
	cwd: string;
	signal?: AbortSignal;
	parentToolCallId?: string;
	/** Whether an inherited profile can still be resolved (it may have been
	 * renamed or deleted since the first run). Absent = trust the index. */
	profileExists?: (profile: string) => boolean;
}

export interface ToolResultLike {
	content: Array<{ type: "text"; text: string }>;
	structuredContent?: Record<string, unknown>;
	details?: unknown;
	isError?: boolean;
	/** Child-session token usage; pi surfaces it on the tool result (not main-context accounting). */
	usage?: Record<string, unknown>;
}

// ---- Action table -------------------------------------------------------------------

export const SUBAGENT_ACTIONS = ["spawn", "resume", "list", "send_message", "interrupt"] as const;
export type SubagentAction = (typeof SUBAGENT_ACTIONS)[number];
/** Actions that admit a child (and are bookkept / rendered as a delegation by the host). */
export const DISPATCH_ACTIONS: readonly SubagentAction[] = ["spawn", "resume"];

export function isDispatchAction(action: unknown): boolean {
	return DISPATCH_ACTIONS.some((a) => a === action);
}

/** Parameters of the `resume` action, in tool shape. */
export interface ResumeParams {
	/** Session file of the child run to continue (the path the completion notice / card reports). */
	sessionFile: string;
	/** What the child should do next; it keeps its whole history. Omit it to let
	 * it carry on where it stopped (an interrupted or budget-exhausted run). */
	message?: string;
	blocking?: boolean;
}

/** Arguments of one `subagent` call, narrowed by `action`. */
export type SubagentArgs =
	| ({ action: "spawn" } & DispatchInput)
	| ({ action: "resume" } & ResumeParams)
	| { action: "list" }
	| { action: "send_message"; childId: string; message: string }
	| { action: "interrupt"; childId: string };

/** Prompt of a `resume` that names no `message`: the child simply carries on. */
export const DEFAULT_RESUME_PROMPT = "继续未完成的任务：从中断处接着做，已完成的部分不要重做。";

/** Tool arguments of a dispatch action → engine input. `resume` speaks `sessionFile` + `message`; the manager and providers speak `resumeFrom` + `prompt`. */
export function toDispatchInput(args: Extract<SubagentArgs, { action: "spawn" | "resume" }>): DispatchInput {
	if (args.action === "resume") {
		// 空白 message 等同没给：模型常把占位符留在续跑调用里
		const prompt = args.message?.trim() ? args.message : DEFAULT_RESUME_PROMPT;
		return { prompt, resumeFrom: args.sessionFile, blocking: args.blocking };
	}
	return {
		prompt: args.prompt,
		profile: args.profile,
		model: args.model,
		cwd: args.cwd,
		label: args.label,
		maxloop: args.maxloop,
		blocking: args.blocking,
	};
}

/** Parameter definitions. Every description opens with the actions that own it. */
const PARAMETERS = {
	prompt: { type: "string", description: "spawn: the task for the child agent, stated in full." },
	profile: { type: "string", description: "spawn: profile name selecting the child's model, prompt and tools." },
	model: { type: "string", description: "spawn: exact model override, `provider/model`." },
	cwd: { type: "string", description: "spawn: working directory for the child; defaults to the caller's." },
	label: { type: "string", description: "spawn: short (3-5 word) display name for the child." },
	maxloop: {
		type: "integer",
		minimum: 0,
		description:
			"spawn: estimated turns this task needs; the child wraps up at the budget and is cut off if it ignores the wrap-up. " +
			"0 means no budget; omitted defaults to 100.",
	},
	blocking: {
		type: "boolean",
		description:
			"spawn / resume: only for a programmatic caller that must read the answer inline. Parks your turn for the child's whole run, " +
			"so the user cannot reach you until it returns. Leave unset for every interactive delegation.",
	},
	sessionFile: {
		type: "string",
		description:
			"resume: session file of the ended child run to continue (the path the completion notice / card reports). " +
			"The child keeps its whole history, name and profile, so resumed work never has to be redone.",
	},
	childId: { type: "string", description: "send_message / interrupt: child id, e.g. sub-1." },
	message: {
		type: "string",
		description:
			"resume (optional) / send_message (required): what the child should do next. For a resume, omit it to let the ended child " +
			"carry on where it stopped; send it only when the continuation needs new instructions.",
	},
} as const;

type Parameter = keyof typeof PARAMETERS;

/** Which action owns which parameters, and which of them it requires. */
export const ACTION_PARAMETERS: Record<
	SubagentAction,
	{ required: readonly Parameter[]; optional: readonly Parameter[] }
> = {
	spawn: { required: ["prompt"], optional: ["profile", "model", "cwd", "label", "maxloop", "blocking"] },
	resume: { required: ["sessionFile"], optional: ["message", "blocking"] },
	list: { required: [], optional: [] },
	send_message: { required: ["childId", "message"], optional: [] },
	interrupt: { required: ["childId"], optional: [] },
};

/**
 * Flat `action` + per-action contract. Root stays a plain object (every
 * provider channel passes that through); each `allOf` branch applies the
 * owning action's contract once `action` picks it.
 */
export function subagentParameters() {
	const names = Object.keys(PARAMETERS) as Parameter[];
	return {
		type: "object",
		additionalProperties: false,
		properties: {
			action: {
				type: "string",
				enum: [...SUBAGENT_ACTIONS],
				description:
					"What to do: spawn starts a child on a task; resume continues an ended child from its session file; " +
					"list is a diagnostic snapshot; send_message steers a running child; interrupt stops a child's current turn.",
			},
			...PARAMETERS,
		},
		required: ["action"],
		allOf: SUBAGENT_ACTIONS.map((action) => {
			const { required, optional } = ACTION_PARAMETERS[action];
			const owned = new Set<Parameter>([...required, ...optional]);
			return {
				if: { properties: { action: { const: action } }, required: ["action"] },
				then: {
					required: [...required],
					// A parameter owned by another action is rejected by name, so the
					// model learns which field it confused instead of having it dropped.
					properties: Object.fromEntries(names.filter((n) => !owned.has(n)).map((n) => [n, false])),
				},
			};
		}),
	};
}

export const SUBAGENT_PARAMETERS = subagentParameters();

export function subagentDescription(
	options: Pick<DelegationToolOptions, "inheritsParentContext" | "allowedProfiles" | "defaultProfile"> & {
		/** Frontmatter digests for the nameable profiles; when present the
		 * description lists each profile with what it is, so the model can pick
		 * on intent instead of guessing from bare ids. */
		profileSummaries?: ProfileSummary[];
		/** Concurrency cap, injected so the model can pace itself and knows a
		 * CAPACITY_REACHED rejection means "retry after an earlier delegation
		 * settles", not "give up" (044-0 B3①). */
		capacity?: number;
	},
): string {
	const context = options.inheritsParentContext
		? "It does not see the current in-flight turn, only completed history."
		: "It does not see this conversation.";
	const capacity = options.capacity
		? ` At most ${options.capacity} subagents run concurrently in this session; if a call is rejected with CAPACITY_REACHED, re-issue it once an earlier delegation settles — slots free as they finish.`
		: "";
	const summaries = options.profileSummaries;
	const profiles = summaries && summaries.length > 0
		? ` Choose a profile:\n${summaries
				.map((p) =>
					`- ${p.name}${p.description ? `: ${p.description}` : ""}${p.tools ? ` (tools: ${p.tools})` : " (tools: inherit)"}`,
				)
				.join("\n")}`
		: options.allowedProfiles && options.allowedProfiles.length > 0
			? ` Choose a profile from: ${options.allowedProfiles.join(", ")}.`
			: options.defaultProfile
				? ` The profile defaults to ${options.defaultProfile}.`
				: "";
	// 清单之后的政策段另起一行，不粘在最后一个 profile 行的尾巴上
	const policy = [
		`Delegate independent work in parallel by issuing several spawn calls in one turn.${capacity}`,
		// 委派政策（对齐 ZCode task 工具描述的力度——实测只有机械说明时
		// 模型从不主动委派，哪怕系统提示词里有鼓励 bullet；见 buglist 第五批）
		"When to delegate: the task matches one of the profiles above, or answering means sweeping many files or whole directories — research, comparing implementations, locating where something is done, multi-step verification — and you only need the conclusions, not the file dumps. Delegate it and continue the main task; do not repeat the delegated searches yourself. For a single known file, symbol, or value, act directly instead.",
	].join(" ");
	const closing = profiles ? `${profiles}\n${policy}` : policy;
	return [
		"Manage this session's child agents. One call = one `action`:",
		"- spawn: delegate a task to a child agent that works in its own session.",
		"- resume: continue an ended child (one that was stopped or ran out of turns) from its `sessionFile`, with all its history, name and profile instead of starting over; `message` is optional — omit it to let it carry on.",
		"- list: snapshot of this session's agents, one row per agent (id of its latest run, label, profile, state); a diagnostic, not a polling API.",
		"- send_message: a follow-up `message` to a running or parked child (only local children accept input; external engines run once).",
		"- interrupt: stop a child's current turn (queued input and its own children are kept); a settled child is a no-op.",
		`A spawned or resumed child works in its own session. ${context}`,
		// dsh parity (044-5 §4 + tool-subagent/src/index.ts): dispatch never waits.
		// The wording follows the code — the tool really does return a bare id, so
		// no prompt can lure the model into believing it must sit and wait.
		"A spawn or resume call immediately returns the child's id and never parks your turn. The runtime notifies you when it finishes, and the notice includes its final answer.",
		"Right after dispatching, keep working or reply to the user — do not wait for the child and do not poll it (no `sleep`, no repeated `subagent({ action: \"list\" })`): the notice is steered into your turn if you are still working, or starts a new one when you are idle, so the user can talk to you at any time.",
		"The child does not report mid-run; steer it with `send_message` while it runs, or continue its conversation with `resume` after it ends (the notice and the card both carry the session file).",
		closing,
	].join(" ");
}

/** The exact call that continues `sessionFile`, for notices that should hand the model the resume entry. */
export function resumeCall(sessionFile: string): string {
	return `subagent({ action: "resume", sessionFile: "${sessionFile}" })`;
}

// ---- Dispatch: spawn / resume -------------------------------------------------------

/** Engine-level input of a dispatch; the tool's `resume` action maps `sessionFile` → `resumeFrom`, `message` → `prompt`. */
export interface DispatchInput {
	prompt: string;
	profile?: string;
	model?: string;
	cwd?: string;
	label?: string;
	maxloop?: number;
	/** 冷恢复：把这一轮接到既有子会话文件上（044-5 §4.6）。 */
	resumeFrom?: string;
	/** 显式等待模式（code-mode 聚合用）；交互派发一律不传，见文件头。 */
	blocking?: boolean;
}

/** Path identity for the resume guard (case-insensitive on Windows). */
function sameFile(a: string, b: string): boolean {
	const normalize = (p: string) => resolve(p).toLowerCase();
	return normalize(a) === normalize(b);
}

export async function runDelegation(
	options: DelegationToolOptions,
	input: DispatchInput,
	context: DelegationContext,
	on_update?: (partial: ToolResultLike) => void,
): Promise<ToolResultLike> {
	// resume always carries a session file and spawn never does: the action
	// follows from the input, so callers cannot disagree with the details.
	const action: "spawn" | "resume" = input.resumeFrom === undefined ? "spawn" : "resume";
	// B3②：失败即时上屏——先发一条 status=failed 的 onUpdate（compact 卡
	// 立刻变 [失败]+分码），再返回 failure。pi 的 toolResult 要等同帧全部
	// 工具收尾才写转录，没有这条分片时被拒委派在其余子代理运行期间完全
	// 不可见（044-0 真机 B3）。
	const fail = (code: SubagentErrorCode, message: string): ToolResultLike => {
		on_update?.({
			content: [{ type: "text", text: `${code}: ${message}` }],
			structuredContent: { action, errorCode: code, message },
			details: { action, status: "failed", error_code: code, ...(input.label ? { label: input.label } : {}) },
		});
		return toolFailure(action, code, message);
	};
	if (options.allowedProfiles && options.allowedProfiles.length > 0 && input.profile) {
		if (!options.allowedProfiles.includes(input.profile)) {
			return fail(SubagentErrorCode.PROFILE_INVALID, `profile not allowed: ${input.profile}`);
		}
	}
	// `0` is the "unlimited" tier (no budget), so only a negative value is rejected.
	if (input.maxloop !== undefined && (!Number.isSafeInteger(input.maxloop) || input.maxloop < 0)) {
		return fail(SubagentErrorCode.START_REJECTED, `maxloop must be a non-negative integer, got ${input.maxloop}`);
	}
	// 冷恢复的准入检查先于容量：坏路径/父会话/仍在跑的会话都不该花掉一个名额。
	const resumeFrom = typeof input.resumeFrom === "string" && input.resumeFrom.trim() ? input.resumeFrom.trim() : undefined;
	if (action === "resume") {
		if (resumeFrom === undefined) {
			return fail(SubagentErrorCode.NOT_RESUMABLE, "sessionFile must be a non-empty path");
		}
		try {
			assertResumable(resumeFrom);
		} catch (error) {
			const failure = asSubagentError(error, SubagentErrorCode.NOT_RESUMABLE);
			return fail(failure.code, failure.message);
		}
		if (context.parentSessionFile && sameFile(context.parentSessionFile, resumeFrom)) {
			return fail(SubagentErrorCode.NOT_RESUMABLE, "sessionFile must be a child session, not the parent's own session file");
		}
		// 路径比对要归一：manager 记的是 prepare 返回的绝对路径，模型给的可能
		// 是相对路径或大小写不同的写法。
		for (const live of options.manager.liveSessionFiles()) {
			if (sameFile(live, resumeFrom)) {
				return fail(SubagentErrorCode.NOT_RESUMABLE, `that child session is still running: ${resumeFrom}`);
			}
		}
	}
	// 续跑继承身份（lineage.ts）：args 没给的 label / profile / model 取自同一个
	// 子会话文件的上一次运行——resume 的 schema 不收这三个字段，续跑的子代理
	// 本来就该还是原来那个代理。profile 只在仍可解析、仍在允许清单里时沿用
	// （改名/删除过的 profile 不能让续跑死路）；索引里没有（别的会话的文件、
	// 手挑的路径）= 退回现状，行为与继承前一致。
	const prior = action === "resume" && resumeFrom !== undefined ? options.lineage?.get(resumeFrom) : undefined;
	const inheritedProfile = prior?.profile;
	const keepProfile =
		inheritedProfile !== undefined &&
		(context.profileExists === undefined || context.profileExists(inheritedProfile)) &&
		!(options.allowedProfiles && options.allowedProfiles.length > 0 && !options.allowedProfiles.includes(inheritedProfile));
	const identity = {
		label: input.label ?? prior?.label,
		profile: input.profile ?? (keepProfile ? inheritedProfile : undefined),
		model: input.model ?? prior?.model,
	};
	// 谱系字段：第几次运行、接的是哪一次（宿主卡片 / 面板的「续跑」标记源）。
	// 先于入索引算：record 会把本次运行追加进同一个对象。
	const lineageDetails =
		prior && action === "resume"
			? { generation: prior.runs.length + 1, resumed_from: prior.runs[prior.runs.length - 1] }
			: {};
	// 默认派发即返回（dsh 的唯一投递形态）；只有显式 `blocking: true` 才等结果。
	const delivery: Delivery = input.blocking === true ? "caller" : "parent";
	try {
		const activation = await options.manager.start({
			provider: options.providerName,
			parentId: context.parentId,
			parentToolCallId: context.parentToolCallId,
			depth: context.depth + 1,
			prompt: input.prompt,
			profile: identity.profile ?? options.defaultProfile,
			model: identity.model,
			cwd: input.cwd ?? context.cwd,
			label: identity.label,
			resumeFrom,
			delivery,
			maxTurns: input.maxloop,
			signal: context.signal,
		});
		// 准入成功才入索引：被拒的调用不产生代理。运行中它就是该代理的最新一次运行。
		if (activation.sessionFile) {
			options.lineage?.record({
				sessionFile: activation.sessionFile,
				childId: activation.childId,
				label: identity.label,
				profile: identity.profile,
				model: identity.model,
				parentId: context.parentId,
			});
		}
		if (delivery === "parent") {
			return {
				content: [
					{
						type: "text",
						// 派发结果就是反轮询契约的落点：模型在这条消息上最容易"等"
						// （实测它去 bash sleep 30 轮询）。机械说明比提示词有效。
						text:
							`${action === "resume" ? "resumed" : "started"} subagent ${activation.childId} — it runs in the background. ` +
							"Do NOT poll for it (no `sleep`, no repeated `subagent({ action: \"list\" })`): " +
							"its result arrives as a notification on its own.",
					},
				],
				structuredContent: { action, childId: activation.childId, status: "started" },
				// B4（044）：session_file 在 prepare 返回时就存在，派发当帧就带上
				// ——否则派发后的子代理整段运行期卡片点不开（要等 completion
				// 回灌才有路径）。
				details: {
					action,
					child_id: activation.childId,
					delivery,
					status: "started",
					// 续跑继承来的名字 / profile 也在这里（args 里没有）：宿主面板行与
					// 卡片靠它回填，不必再拿 message 前 25 字凑标题。
					...(identity.label ? { label: identity.label } : {}),
					...(identity.profile ? { profile: identity.profile } : {}),
					...(activation.sessionFile ? { session_file: activation.sessionFile } : {}),
					...lineageDetails,
				},
			};
		}
		// 运行中进度（044 卡片状态行数据源）：accept 完成即发一次。
		on_update?.({
			content: [{ type: "text", text: `subagent ${activation.childId} running` }],
			structuredContent: { action, childId: activation.childId, status: "running" },
			details: {
				action,
				child_id: activation.childId,
				status: "running",
				label: identity.label,
				profile: identity.profile,
				...(activation.sessionFile ? { session_file: activation.sessionFile } : {}),
			},
		});
		const result = await activation.wait();
		return success(action, result);
	} catch (error) {
		const failureError = SubagentError.is(error)
			? error
			: new SubagentError(SubagentErrorCode.START_REJECTED, error instanceof Error ? error.message : String(error));
		return fail(failureError.code, failureError.message);
	}
}

function success(action: "spawn" | "resume", result: SubagentResult): ToolResultLike {
	const usage = result.usage as Record<string, unknown> | undefined;
	const cost = usage && (usage["cost"] as Record<string, unknown> | undefined);
	return {
		content: [{ type: "text", text: result.text }],
		structuredContent: {
			action,
			childId: result.childId,
			text: result.text,
			stopReason: result.stopReason,
			usage: result.usage,
			...(result.stats ? { stats: result.stats } : {}),
			durationMs: result.durationMs,
		},
		// 卡片数据源（Rust 侧读 details，snake_case）。
		details: {
			action,
			child_id: result.childId,
			stop_reason: result.stopReason,
			session_file: result.session_file,
			duration_ms: result.durationMs,
			total_tokens: usage?.["totalTokens"],
			cost_total: cost?.["total"],
			// Activity counters (044-0 card/panel row 2), snake_case for the host.
			...(result.stats
				? {
						turns: result.stats.turns,
						agent_messages: result.stats.agentMessages,
						tool_calls: result.stats.toolCalls,
					}
				: {}),
			error_code: result.errorCode,
		},
		isError: result.stopReason === "error",
		...(usage ? { usage } : {}),
	};
}

/** Failure result shared by every action: `code: message` text, stable code in both payload halves. */
export function toolFailure(action: SubagentAction, code: SubagentErrorCode, message: string): ToolResultLike {
	return {
		content: [{ type: "text", text: `${code}: ${message}` }],
		structuredContent: { action, errorCode: code, message },
		// 卡片数据源读 snake_case（Rust tool_card）；camelCase 只进 structuredContent
		details: { action, error_code: code },
		isError: true,
	};
}
