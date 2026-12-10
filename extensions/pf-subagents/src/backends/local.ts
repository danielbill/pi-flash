/**
 * Local child sessions, expressed against a narrow interface.
 *
 * The backend does not import the pi SDK directly: it receives a `SessionFactory`.
 * That keeps the mechanics testable with a scripted session (the only fake in the
 * suite) and lets the extension entry decide how a real session is created.
 */

import { statSync } from "node:fs";
import { extname } from "node:path";

import type { ChildHandle, ChildProgress, ChildSessionStats, Provider, ProviderCapabilities, SubagentRequest, SubagentResult, SubagentUsage } from "../types.ts";
import { asSubagentError, SubagentError, SubagentErrorCode } from "../errors.ts";
import { DEFAULT_MAX_TURNS } from "../profile.ts";

/** The slice of an `AgentSession` a subagent needs. */
export interface ChildSession {
	/** Run one prompt; resolves when the run finishes. */
	prompt(text: string): Promise<void>;
	/** Latest assistant text, used as the child's answer. */
	lastAssistantText(): string | undefined;
	/** Token usage of the child's last run (assistant message usage). */
	usage?(): SubagentUsage | undefined;
	/** Stop the current run, keeping queued work. */
	abort(): Promise<void>;
	/** Queue a steering message into the running turn; `undefined` when unsupported. */
	steer?(text: string): Promise<"queued" | "handled" | undefined> | "queued" | "handled" | undefined;
	/** Release the session. Idempotent. */
	dispose(): void;
	/** Persisted session file, when the child is durable. */
	sessionFile?: string;
	/** Subscribe to session events for progress reporting. */
	subscribe?(listener: (event: unknown) => void): () => void;
}

export interface SessionFactoryOptions {
	cwd: string;
	model?: string;
	/** Replacement persona from the profile; wins over {@link appendSystemPrompt}. */
	systemPrompt?: string;
	/** Prompt text appended to the child's default system prompt, from the profile. */
	appendSystemPrompt?: string;
	/** Tool tier resolved to an allowlist; `undefined` means inherit the delegator's. */
	tools?: string[];
	/** Thinking level from the profile (2026-11-07); `undefined` = auto = no override. */
	thinkingLevel?: string;
	/** Whether the child loads the project AGENTS.md; `false` suppresses context files. */
	injectAgentsMd?: boolean;
	/** Turn budget for the soft limit; `undefined` means no budget. */
	maxTurns?: number;
	/** Session file of the parent, recorded in the child header for fork children. */
	parentSession?: string;
	/**
	 * Cold resume: open this child session instead of creating a new one. The
	 * backend then skips first-start bookkeeping (no second child marker) — the
	 * session already carries its own.
	 */
	resumeSessionFile?: string;
	/** True when the child must start from the parent's completed history. */
	inheritParentContext?: boolean;
	/** Stamped into the child's marker entry (side-bar filtering keys on it). */
	providerName?: string;
	/** Delegation depth, recorded in the marker entry. */
	depth?: number;
	/** chat-only tier: start the child with no tools at all (044-0 六档). */
	noTools?: boolean;
	/** pi-extension paths to mount in the child (full+ 档的 pi-ext 选择). */
	extensions?: string[];
	/** MCP server names the child may use (full+ 档；空/缺省 = 全部按默认装配). */
	mcpServers?: string[];
	/** Skill ids to inject (044-0 三态): absent = the loader's own discovery,
	 * empty list = no skills (关闭), non-empty = exactly those ids. */
	skills?: string[];
}

export type SessionFactory = (options: SessionFactoryOptions) => Promise<ChildSession>;

export interface LocalProviderOptions {
	name: string;
	factory: SessionFactory;
	/** Whether children start from the parent's completed history. */
	inheritsParentContext: boolean;
	/** Numeric depth limit honoured by this backend. */
	depthLimit?: number;
	/** Whether children accept further messages. */
	continuable?: boolean;
	/** Resolve per-child composition (profile) before the session is created. */
	resolveComposition?: (request: SubagentRequest) => Promise<ResolvedComposition>;
}

/** Everything the profile contributes to one child's setup. */
export interface ResolvedComposition {
	systemPrompt?: string;
	appendSystemPrompt?: string;
	tools?: string[];
	/** Thinking level from the profile; `undefined` = auto = no override. */
	thinkingLevel?: string;
	model?: string;
	/** Absolute working directory resolved from the profile (`cwd: pf-data`). */
	cwd?: string;
	injectAgentsMd?: boolean;
	maxTurns?: number;
	/** chat-only tier (044-0 六档): the child starts with no tools. */
	noTools?: boolean;
	extensions?: string[];
	mcpServers?: string[];
	skills?: string[];
}

/** Steering message injected at the turn budget; the child should wrap up now. */
export const TURN_LIMIT_STEER =
	"You have reached this task's turn budget. Do not start new work or new tool calls. " +
	"Summarise what you have established so far and give your final answer now.";

/** One `message_end` event as far as the turn limiter cares. */
interface MessageEndEvent {
	type?: string;
	message?: { role?: string; content?: unknown[]; usage?: unknown };
}

/** pi Usage 的逐字段累加视图（044-0 面板 token 列 + 卡片 total_tokens/cost）：
 * `total` = ΣtotalTokens（面板优先读它），`totalTokens`/`cost` 透传给卡片 details。 */
type UsageSum = SubagentUsage & {
	totalTokens?: number;
	cost?: { input?: number; output?: number; cacheRead?: number; cacheWrite?: number; total?: number };
};

/** Turns already taken, and whether a wrap-up steer is still owed. */
class TurnBudget {
	#limit: number;
	#turns = 0;
	#steered = false;
	#exceeded = false;
	#onSteer: () => void;
	#onExceed: () => void;

	constructor(limit: number, onSteer: () => void, onExceed: () => void) {
		this.#limit = limit;
		this.#onSteer = onSteer;
		this.#onExceed = onExceed;
	}

	/** Record one completed assistant turn; fires the soft limit at the right moment. */
	assistantTurn(message: { content?: unknown[] } | undefined): void {
		if (this.#exceeded) return;
		this.#turns += 1;
		if (!this.#steered && this.#turns >= this.#limit) {
			// Budget reached: ask for a wrap-up instead of cutting the child off.
			this.#steered = true;
			this.#onSteer();
			return;
		}
		// The wrap-up turn itself counts; a further turn means the steer was ignored.
		if (this.#steered && this.#turns > this.#limit) {
			const content = message?.content ?? [];
			const stillWorking = content.some((block) => (block as { type?: string })?.type === "toolCall");
			if (stillWorking) {
				this.#exceeded = true;
				this.#onExceed();
			}
		}
	}

	/** Whether the budget was blown past despite the wrap-up steer. */
	get exceeded(): boolean {
		return this.#exceeded;
	}
}

/** Child handle over one real session. */
class LocalChild implements ChildHandle {
	readonly id: string;
	#session: ChildSession;
	#run: Promise<void> | undefined;
	#failure: unknown;
	#disposed = false;
	#started_at: number | undefined;
	#budget: TurnBudget | undefined;
	#unsubscribe: (() => void) | undefined;
	#stats: ChildSessionStats = { turns: 0, agentMessages: 0, toolCalls: 0 };
	/** Cumulative token usage across the child's assistant turns (B1: 面板运行
	 * 中就要出 token；settle 的 result.usage 也走这份累计，同口径). */
	#usage: UsageSum | undefined;
	/** The last run ended aborted（interrupt/abort，pi-flash 通知链缺陷修复）。
	 * 真源 = 会话自己的 `agent_settled {aborted}` 事件；`interrupt()` 同步置位
	 * 兜底不发事件的会话（scripted/异常后端）；新一轮开始即清零——停因永远
	 * 只描述**最后一**段 run。 */
	#aborted = false;
	#watchers: Array<(progress: ChildProgress) => void> = [];
	/** Background-delivery completion hook, armed by the manager (onRunDone). */
	#onRunDone: (() => void) | undefined;

	constructor(id: string, session: ChildSession, maxTurns?: number) {
		this.id = id;
		this.#session = session;
		if (maxTurns !== undefined) {
			this.#budget = new TurnBudget(
				maxTurns,
				() => {
					void session.steer?.(TURN_LIMIT_STEER);
				},
				() => {
					void session.abort();
				},
			);
		}
		// Subscribed whenever the session can observe events — the budget needs
		// turns, and the panel stats (044-0 行二) need them even without one.
		if (session.subscribe) {
			this.#unsubscribe = session.subscribe((event) => this.#onEvent(event));
		}
	}

	#onEvent(event: unknown): void {
		const record = event as MessageEndEvent & { aborted?: boolean };
		// 停因追踪：agent_start 开新 run（旧停因作废），agent_settled 带
		// `aborted`（agent-session.js _emitAgentSettled 在 prompt() resolve **前**
		// 同步派发，settle 读标志零竞态）。
		if (record?.type === "agent_start") {
			this.#aborted = false;
			return;
		}
		if (record?.type === "agent_settled") {
			this.#aborted = record.aborted === true;
			return;
		}
		if (record?.type !== "message_end") return;
		if (record.message?.role !== "assistant") return;
		this.#budget?.assistantTurn(record.message);
		this.#accumulate(record.message);
	}

	/** Fold one assistant message into the activity counters + usage total
	 * (044-0 面板行二). */
	#accumulate(message: { content?: unknown[]; usage?: unknown } | undefined): void {
		const content = message?.content ?? [];
		this.#stats = {
			turns: this.#stats.turns + 1,
			agentMessages:
				this.#stats.agentMessages +
				(content.some((b) => (b as { type?: string; text?: string })?.type === "text" && (b as { text?: string }).text?.trim())
					? 1
					: 0),
			toolCalls: this.#stats.toolCalls + content.filter((b) => (b as { type?: string })?.type === "toolCall").length,
		};
		this.#foldUsage(message?.usage);
		const progress: ChildProgress = { stats: { ...this.#stats } };
		if (this.#usage) progress.usage = { ...this.#usage };
		for (const watcher of this.#watchers) watcher(progress);
	}

	/** Sum one assistant message's usage into the running total. Messages
	 * without usage (older providers) leave the accumulator untouched. */
	#foldUsage(raw: unknown): void {
		const usage = raw as UsageSum | undefined;
		if (!usage || typeof usage !== "object") return;
		const prior = this.#usage;
		const totalTokens = usage.totalTokens;
		if (typeof totalTokens !== "number") {
			// Nothing dependable to sum: keep whatever earlier turns accumulated.
			return;
		}
		const cost = (usage.cost ?? {}) as NonNullable<UsageSum["cost"]>;
		this.#usage = {
			input: (prior?.input ?? 0) + (usage.input ?? 0),
			output: (prior?.output ?? 0) + (usage.output ?? 0),
			cacheRead: (prior?.cacheRead ?? 0) + (usage.cacheRead ?? 0),
			cacheWrite: (prior?.cacheWrite ?? 0) + (usage.cacheWrite ?? 0),
			total: (prior?.total ?? 0) + totalTokens,
			totalTokens: (prior?.totalTokens ?? 0) + totalTokens,
			cost: {
				input: (prior?.cost?.input ?? 0) + (cost.input ?? 0),
				output: (prior?.cost?.output ?? 0) + (cost.output ?? 0),
				cacheRead: (prior?.cost?.cacheRead ?? 0) + (cost.cacheRead ?? 0),
				cacheWrite: (prior?.cost?.cacheWrite ?? 0) + (cost.cacheWrite ?? 0),
				total: (prior?.cost?.total ?? 0) + (cost.total ?? 0),
			},
		};
	}

	/** Live activity counters (044-0 面板行二). */
	stats(): ChildSessionStats {
		return { ...this.#stats };
	}

	/** Observe the counters; one call per assistant turn. */
	watch(listener: (progress: ChildProgress) => void): () => void {
		this.#watchers.push(listener);
		return () => {
			this.#watchers = this.#watchers.filter((w) => w !== listener);
		};
	}

	/** Fire once when the current run resolves (background delivery's settle
	 * trigger). The run promise never rejects (catch folded into #failure), so
	 * resolution alone is the signal. */
	onRunDone(callback: () => void): void {
		this.#onRunDone = callback;
	}

	get sessionFile(): string | undefined {
		return this.#session.sessionFile;
	}

	async accept(prompt: string): Promise<void> {
		// Admission means "the child took the task", not "the child finished it".
		this.#aborted = false;
		this.#run = this.#session.prompt(prompt).catch((error: unknown) => {
			this.#failure = error;
		});
		void this.#run.then(
			() => this.#onRunDone?.(),
			() => {},
		);
		// Let a synchronous rejection surface before we call the child accepted.
		await Promise.resolve();
		if (this.#failure) throw asSubagentError(this.#failure, SubagentErrorCode.START_REJECTED);
	}

	async send(message: string): Promise<void> {
		if (this.#disposed) throw new SubagentError(SubagentErrorCode.ADMISSION_CLOSED, "child disposed");
		// 新 run 抹掉上一段的停因：stop_reason 只描述最后一段 run。
		this.#aborted = false;
		this.#run = this.#session.prompt(message).catch((error: unknown) => {
			this.#failure = error;
		});
		void this.#run.then(
			() => this.#onRunDone?.(),
			() => {},
		);
		await Promise.resolve();
		// An immediate follow-up rejection is a model-layer failure (044-0 运行
		// 层归一 PROVIDER_ERROR), not an admission failure of the initial task.
		if (this.#failure) throw asSubagentError(this.#failure, SubagentErrorCode.PROVIDER_ERROR);
	}

	async interrupt(): Promise<void> {
		// 先置位再 abort：不回事件的会话（scripted 后端）也有兜底真值；真会话
		// 随后的 agent_settled{aborted:true} 与之一致。
		this.#aborted = true;
		await this.#session.abort();
	}

	session_file(): string | undefined {
		return this.#session.sessionFile;
	}

	async result(): Promise<SubagentResult> {
		if (this.#run) await this.#run;
		// 累计 usage（每轮 message_end 求和）与运行期面板同口径；会话一路没报
		// usage 时退回最后一条 assistant 消息的（老语义兜底）。
		const usage = this.#usage ? { ...this.#usage } : this.#session.usage?.();
		const stats = this.stats();
		const durationMs = this.#started_at !== undefined ? Date.now() - this.#started_at : undefined;
		if (this.#failure) {
			// A run that failed mid-flight is the provider's fault (429/5xx/timeout/
			// stream drop), not an admission failure — 044-0 错误管理二分。
			const failure = asSubagentError(this.#failure, SubagentErrorCode.PROVIDER_ERROR);
			return { childId: this.id, text: "", stopReason: "error", errorCode: failure.code, usage, stats, durationMs };
		}
		// A blown budget reports itself even when the run ended without throwing:
		// the abort surfaced as a normal settle, but the work did not complete.
		if (this.#budget?.exceeded) {
			return {
				childId: this.id,
				text: this.#session.lastAssistantText() ?? "",
				stopReason: "max_turns",
				usage,
				stats,
				durationMs,
			};
		}
		// An interrupted run resolves WITHOUT throwing (pi aborts the stream, the
		// prompt promise settles normally) — the old code fell through to
		// "completed" here, so a panel stop was reported as a normal finish and
		// nobody could tell "really done" from "cut off" (通知链缺陷, 2026-11-30).
		if (this.#aborted) {
			return {
				childId: this.id,
				text: this.#session.lastAssistantText() ?? "",
				stopReason: "aborted",
				usage,
				stats,
				durationMs,
			};
		}
		return {
			childId: this.id,
			text: this.#session.lastAssistantText() ?? "",
			stopReason: "completed",
			usage,
			stats,
			durationMs,
		};
	}

	async dispose(): Promise<void> {
		if (this.#disposed) return;
		this.#disposed = true;
		this.#unsubscribe?.();
		this.#session.dispose();
	}
}

/** Provider over local pi sessions: `spawn` (fresh) or `fork` (inherits completed history). */
export class LocalProvider implements Provider {
	readonly name: string;
	readonly capabilities: ProviderCapabilities;
	#options: LocalProviderOptions;
	readonly sessions = new Map<string, LocalChild>();

	constructor(options: LocalProviderOptions) {
		this.name = options.name;
		this.#options = options;
		this.capabilities = {
			continuable: options.continuable ?? true,
			inheritsParentContext: options.inheritsParentContext,
			depthLimit: options.depthLimit ?? 1,
			modelOptions: true,
			worktree: false,
		};
	}

	async prepare(request: SubagentRequest): Promise<ChildHandle> {
		const childId = request.childId;
		if (!childId) throw new SubagentError(SubagentErrorCode.START_REJECTED, "manager did not reserve a child id");
		// Cold resume: reject before any resource is taken, so a bad path never
		// spends a capacity slot (044-5 §4.6, dsh `NOT_RESUMABLE`).
		if (request.resumeFrom !== undefined) {
			if (!this.capabilities.continuable) {
				throw new SubagentError(
					SubagentErrorCode.NOT_RESUMABLE,
					`provider ${this.name} cannot resume sessions`,
				);
			}
			assertResumable(request.resumeFrom);
		}
		const composition = this.#options.resolveComposition
			? await this.#options.resolveComposition(request)
			: {};
		// The delegator's per-call `maxloop` wins over the profile's `maxTurns`;
		// `0` is the "unlimited" tier, so it never falls through to the default.
		const requested = request.maxTurns ?? composition.maxTurns ?? DEFAULT_MAX_TURNS;
		// Only a positive budget arms the limiter; `0` means no budget at all.
		const maxTurns = requested > 0 ? requested : undefined;
		let session: ChildSession;
		try {
			session = await this.#options.factory({
				// 调用级 cwd 优先（委派者显式指定），其次 profile 的 cwd，最后父进程
				cwd: request.cwd ?? composition.cwd ?? process.cwd(),
				...(request.resumeFrom ? { resumeSessionFile: request.resumeFrom } : {}),
				model: composition.model ?? request.model,
				systemPrompt: composition.systemPrompt,
				appendSystemPrompt: composition.appendSystemPrompt,
				tools: composition.tools,
				thinkingLevel: composition.thinkingLevel,
				injectAgentsMd: composition.injectAgentsMd,
				maxTurns,
				inheritParentContext: this.#options.inheritsParentContext,
				providerName: this.#options.name,
				depth: request.depth,
				noTools: composition.noTools,
				extensions: composition.extensions,
				mcpServers: composition.mcpServers,
				skills: composition.skills,
			});
		} catch (error) {
			throw asSubagentError(error, SubagentErrorCode.START_REJECTED);
		}
		const child = new LocalChild(childId, session, maxTurns);
		this.sessions.set(childId, child);
		return child;
	}
}

/**
 * Cold resume targets: an existing plain session file (`.jsonl`). Anything else
 * is a caller mistake, not a provider failure — the code stays `NOT_RESUMABLE`
 * so hosts and scripts can act on it (dsh parity).
 */
export function assertResumable(path: string): void {
	const target = path.trim();
	if (!target) {
		throw new SubagentError(SubagentErrorCode.NOT_RESUMABLE, "sessionFile must be a session file path");
	}
	if (extname(target).toLowerCase() !== ".jsonl") {
		throw new SubagentError(SubagentErrorCode.NOT_RESUMABLE, `sessionFile is not a session file: ${path}`);
	}
	let stat: ReturnType<typeof statSync>;
	try {
		stat = statSync(target);
	} catch {
		throw new SubagentError(SubagentErrorCode.NOT_RESUMABLE, `sessionFile does not exist: ${path}`);
	}
	if (!stat.isFile()) {
		throw new SubagentError(SubagentErrorCode.NOT_RESUMABLE, `sessionFile is not a file: ${path}`);
	}
}
