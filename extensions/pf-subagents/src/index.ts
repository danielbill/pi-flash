/**
 * pf-subagents — extension entry.
 *
 * Wires the dsh-subagent call mechanics (manager, registry, capacity, descriptor,
 * local providers) onto pi. Nothing here re-implements pi's own primitives:
 * the child is a real pi session, the result is a real tool result, and usage is
 * accounted by pi's nested-call bookkeeping.
 *
 * M1 scope: local `spawn` and `fork` providers, dispatch-and-return delivery, depth guard,
 * orphan reconciliation. Codemode fan-out and worktrees come later (see 045).
 */

import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

import type { ChildSession, ResolvedComposition, SessionFactory, SessionFactoryOptions } from "./backends/local.ts";
import { LocalProvider } from "./backends/local.ts";
import { COMPLETION_TYPE, composeCompletion, orphanCompletionMessage, SETTLED_ENTRY_TYPE, settledEntry } from "./completion.ts";
import { SubagentError, SubagentErrorCode } from "./errors.ts";
import { LineageIndex } from "./lineage.ts";
import {
	RUNNING_TASKS_CHANGE_EVENT,
	SubagentLedger,
	type SubagentLedgerChange,
} from "./ledger.ts";
import { SubagentManager } from "./manager.ts";
import {
	TOOL_TIER_WHITELISTS,
	defaultProfilePaths,
	listProfilesSync,
	loadProfile,
	resolveProfileCwd,
} from "./profile.ts";
import {
	applyModuleConfig,
	boundFromScalar,
	FALLBACK_MODULE_CONFIG,
	loadModuleConfig,
	readSubagentsProjection,
	type ModuleConfig,
	type ModuleConfigReadResult,
	type ModuleConfigSyncResult,
} from "./module-config.ts";
import { runInterrupt, runList, runSend } from "./control.ts";
import {
	isDispatchAction,
	runDelegation,
	SUBAGENT_ACTIONS,
	SUBAGENT_PARAMETERS,
	type SubagentArgs,
	subagentDescription,
	toDispatchInput,
} from "./tool.ts";
import type { StopReason } from "./types.ts";

// 044-0 模块设置：容量/深度/轮数/默认模型全部来自 `<profiles dir>/config.json`
// （见 module-config.ts）。代码不写死天花板——上下界与值同源，改文件即生效。
const TOOL_NAME = "subagent";
/** 派发工具名（四工具时代）；合并前的转录里派发结果挂在它名下，扫描仍要认。 */
const LEGACY_TOOL_NAME = "agent";

/**
 * 一条 toolResult 消息是否派发结果（spawn / resume 的回执或终态）。toolResult
 * 只有 toolName + details、没有调用参数：统一工具按 `details.action` 判，旧名
 * 只做派发，结果一律算。
 */
function isDispatchResult(toolName: string | undefined, details: unknown): boolean {
	if (toolName === LEGACY_TOOL_NAME) return true;
	return toolName === TOOL_NAME && isDispatchAction((details as { action?: unknown } | undefined)?.action);
}

/**
 * 一条 assistant toolCall 块是否派发调用（spawn / resume）：谱系索引靠它从
 * 调用参数里取 label / profile / model。旧名一律算；统一工具看 args.action。
 */
function isDispatchCall(toolName: unknown, args: unknown): boolean {
	if (toolName === LEGACY_TOOL_NAME) return true;
	return toolName === TOOL_NAME && isDispatchAction((args as { action?: unknown } | undefined)?.action);
}
/// Must match `SUBAGENT_CHILD_MARKER` in `pi-link/src/sessions.rs`: the side-bar
/// filter keys on this custom entry, never on `parentSession`.
const CHILD_MARKER_TYPE = "subagent/child";

/** Session file -> delegation depth, so a child that reloads this extension still knows its depth. */
const childDepths = new Map<string, number>();

/**
 * Sync the module settings (capacity / maxDepth) from the subagent module
 * config (`<profiles dir>/config.json`).
 *
 * env 只在 pi 进程 spawn 那一刻定格（进程级快照），PF 会话常驻——用户改设置
 * 后不重启 app 就永远命中旧值（真机 2026-11-06：设 3 照跑 4 并发）。所以这里
 * **每次委派入口实时重读** config.json：改完即生效，无需重启。上下界也来自
 * 同一份文件（见 module-config.ts），代码不再写死天花板。读失败（缺文件/坏
 * JSON）退回 FALLBACK_MODULE_CONFIG，不阻断委派。
 */
/**
 * Sync the module settings from the projection → legacy fallback chain
 * （001-2 §4，顺序固定）：
 *
 * 1. 投影 `ext-context.json` 读到且 version 匹配 → capacity / maxDepth /
 *    enabled 以投影为准（maxTurns / model 沿用 legacy：它们是文件政策，
 *    不在 PF 设置里）；
 * 2. 投影在但坏档 / 版本不匹配 → **保持现值**（绝不覆盖正在跑的上限），
 *    problem 上报；
 * 3. 投影缺失（首启 / 非 PF 宿主）→ legacy `agents/config.json`；
 * 4. 再无 → 扩展内置 FALLBACK。
 *
 * env 只在 pi 进程 spawn 那一刻定格，PF 会话常驻——每次委派入口实时重读，
 * 改完即生效，无需重启。
 */
export function syncModuleConfig(
	manager: SubagentManager,
	profilesDir: string = defaultProfilePaths(process.cwd()).globalDir,
	dataDir: string | undefined = pfDataDir(),
): ModuleConfigSyncResult {
	const projection = readSubagentsProjection(dataDir);
	if (projection.state === "invalid") {
		return {
			config: FALLBACK_MODULE_CONFIG,
			path: projection.path,
			problem: `ext-context.json: ${projection.problem}（保持现值，未覆盖在跑上限）`,
		};
	}
	const legacy = loadModuleConfig(profilesDir);
	if (projection.state === "ok") {
		const config: ModuleConfig = {
			capacity: boundFromScalar(projection.value.capacity, legacy.config.capacity),
			maxDepth: boundFromScalar(projection.value.max_depth, legacy.config.maxDepth),
			maxTurns: legacy.config.maxTurns,
		};
		applyModuleConfig(manager, config);
		return { config, path: projection.path, problem: legacy.problem, enabled: projection.value.enabled };
	}
	// 无投影：legacy 链（缺/坏 = FALLBACK + problem）
	if (!legacy.problem) applyModuleConfig(manager, legacy.config);
	return { ...legacy, enabled: undefined };
}

/**
 * Build a child-session factory over the pi SDK.
 *
 * The SDK is imported lazily: this module must stay loadable (and testable)
 * without the package resolving, and a missing SDK is reported as a stable code
 * instead of a module-resolution stack trace.
 */
function createSessionFactory(ctx: ExtensionContext, parentSessionFile: string | undefined): SessionFactory {
	return async (options: SessionFactoryOptions): Promise<ChildSession> => {
		const sdk = await importSdk();
		const model = await resolveModel(sdk, ctx, options.model);
		const parent = ctx.sessionManager as unknown as {
			getSessionDir?: () => string | undefined;
			getSessionFile?: () => string | undefined;
		};
		const parentFile = parentSessionFile ?? parent.getSessionFile?.();
		// Cold resume (044-5 §4.6): open the child's own session instead of creating
		// one. The header, cwd and parent link are already in that file, so the
		// child comes back with its whole history — dsh parity (`coldResume`).
		const resumeFile = options.resumeSessionFile;
		// Children live beside the parent so hosts can find and open them, and the
		// header records the parent link (045: parentSession).
		const sessionManager = resumeFile
			? sdk.SessionManager.open(resumeFile, parent.getSessionDir?.())
			: sdk.SessionManager.create(options.cwd, parent.getSessionDir?.(), {
					parentSession: parentFile,
				});
		// A resumed session keeps the cwd it was started in: the transcript's tool
		// results are relative to it, and switching cwd mid-conversation would make
		// old references dangle.
		const cwd = resumeFile
			? ((sessionManager as { getCwd?: () => string }).getCwd?.() ?? options.cwd)
			: options.cwd;
		// Marker extension: the child stamps its own file with a `subagent/child`
		// custom entry at session_start. Session-file filtering (pi-link/sessions.rs)
		// keys on THIS marker, never on `parentSession` — pi-native forks carry that
		// header too and must keep their sidebar rows.
		// agentDir is mandatory for DefaultResourceLoader (resolvePath chokes on
		// undefined on Windows); reuse the parent's own agent dir.
		const loader = new sdk.DefaultResourceLoader({
			cwd,
			agentDir: sdk.getAgentDir(),
			// Persona from the profile. `systemPrompt` fully replaces pi's default; the
			// body (`appendSystemPrompt`) adds to it. Both were previously parsed but
			// never reaching the loader — M4.3 fixes that.
			...(options.systemPrompt ? { systemPrompt: options.systemPrompt } : {}),
			...(options.appendSystemPrompt ? { appendSystemPrompt: [options.appendSystemPrompt] } : {}),
			// `injectAgentsMd: false` suppresses project context files (AGENTS.md) —
			// dsh's agent-instructions loader has no off switch, we do (044 §3).
			...(options.injectAgentsMd === false ? { noContextFiles: true } : {}),
			// full+ 档的 pi-ext 选择（044-0）：清单即 -e，挂进 loader。
			...(options.extensions?.length ? { additionalExtensionPaths: options.extensions } : {}),
			// skills 定制（044-0 三态）：键缺省 = 发现集原样（继承）；空清单 =
			// 关闭（过滤后一个不留）；有清单 = 按名字过滤。三者靠 `!== undefined`
			// 区分——`?.length` 会把「关闭」误判成「继承」。
			// （skillsOverride 在 discovery 之后、装配之前生效。）
			...(options.skills !== undefined
				? {
						skillsOverride: (base: { skills: Array<{ name?: string; id?: string }>; diagnostics: unknown[] }) => ({
							skills: base.skills.filter((s) => {
								const id = s.name ?? s.id ?? "";
								return options.skills!.includes(id);
							}),
							diagnostics: base.diagnostics,
						}),
					}
				: {}),
			extensionFactories: [
				// 冷恢复不装标记扩展：会话文件里已经有一条 `subagent/child`，重复
				// append 会把侧栏过滤与深度恢复的输入变脏（044-5 §4.6）。
				...(resumeFile
					? []
					: [
							{
								name: "subagent-child-marker",
								hidden: true,
								factory: (childPi: { on(event: string, handler: () => void): void; appendEntry(type: string, data?: unknown): void }) => {
									childPi.on("session_start", () => {
										try {
											childPi.appendEntry(CHILD_MARKER_TYPE, {
												provider: options.providerName,
												depth: options.depth,
											});
										} catch {
											// Missing marker degrades to "child shows in the list"; never fatal.
										}
									});
								},
							},
						]),
				// 045 M2.5：子会话是“一等公民 pi session”——codemode / tool_search /
				// MCP 显式装配（SDK 会话默认不加载内建扩展，pi-web 就栽在这里）。
				// 官方姿势见 examples/sdk/14-codemode-mcp.ts。
				sdk.createCodemodeExtension?.({ mode: "on" }),
				sdk.createToolSearchExtension?.(),
				// full+ 档的 mcp 服务选择（044-0）：有清单 = 自带 loadConfig 按
				// 名字过滤（global + 可信项目两份 mcp.json 读后筛）；缺省 = 默认装配。
				options.mcpServers?.length
					? sdk.createMcpExtension?.({
							loadConfig: (ctx: { cwd: string; isProjectTrusted?: () => boolean }) => {
								const agentDir = sdk.getAgentDir();
								const servers: Array<Record<string, unknown>> = [];
								const errors: string[] = [];
								const read = (file: string, scope: string) => {
									try {
										const raw = JSON.parse(readFileSync(file, "utf8"));
										const map = raw?.mcpServers;
										if (map && typeof map === "object") {
											for (const [name, config] of Object.entries(map)) {
												servers.push({ name, config, source: file, scope });
											}
										}
									} catch (e) {
										if ((e as NodeJS.ErrnoException).code !== "ENOENT") {
											errors.push(`${file}: ${(e as Error).message}`);
										}
									}
								};
								read(join(agentDir, "mcp.json"), "global");
								const trusted = ctx.isProjectTrusted?.() ?? true;
								if (trusted) read(join(ctx.cwd, ".pi", "mcp.json"), "project");
								return {
									servers: servers.filter((s) => options.mcpServers!.includes(String(s.name))),
									errors,
								};
							},
						})
					: sdk.createMcpExtension?.(),
			].filter((f): f is NonNullable<typeof f> => Boolean(f)),
		});
		await loader.reload();
		// codemode / tool_search 注册为 inactive；用 defaultTools 的 `+name`
		// 追加语义激活。与 profile 白名单（createAgentSession 的 tools 参数）
		// 相互独立：白名单裁模型面工具，codemode 是子会话基础设施。
		const settingsManager = sdk.SettingsManager.create(cwd, sdk.getAgentDir());
		settingsManager.applyOverrides?.({ defaultTools: ["+codemode", "+tool_search"] });
		const { session } = await sdk.createAgentSession({
			cwd,
			model,
			sessionManager,
			settingsManager,
			resourceLoader: loader,
			// 思考强度（2026-11-07 子代理表单）：profile 有 `thinking` 才下发，
			// 缺省 = auto = 落 pi 自己的默认档
			...(options.thinkingLevel ? { thinkingLevel: options.thinkingLevel } : {}),
			// chat-only 档（044-0 六档）：noTools all = 一个工具都不开
			...(options.noTools ? { noTools: "all" } : {}),
			...(options.tools && options.tools.length > 0 ? { tools: options.tools } : {}),
		});
		// SDK sessions don't auto-bind the extension runtime: without this the
		// marker's session_start never fires and MCP never connects.
		await (session as unknown as { bindExtensions(bindings: unknown): Promise<void> }).bindExtensions({});
		const sessionFile = session.sessionFile;
		if (sessionFile) {
			childDepths.set(sessionFile, currentDepthOf(ctx) + 1);
		}
		return {
			prompt: (text: string) => session.prompt(text),
			lastAssistantText: () => session.getLastAssistantText(),
			usage: () => {
				// Child token usage = its final assistant message's usage.
				const messages = (session as unknown as { messages?: Array<{ role?: string; usage?: unknown }> }).messages ?? [];
				for (let i = messages.length - 1; i >= 0; i -= 1) {
					if (messages[i].role === "assistant") {
						return messages[i].usage as Record<string, unknown> | undefined;
					}
				}
				return undefined;
			},
			abort: () => session.abort(),
			// Turn-limit plumbing (M4.1): the backend steers a wrap-up at the budget
			// and aborts when the child ignores it. Both go through the real session.
			steer: (text: string) => session.steer(text),
			subscribe: (listener: (event: unknown) => void) => session.subscribe(listener as never),
			dispose: () => session.dispose(),
			sessionFile: sessionFile ?? parentFile,
		};
	};
}

interface SdkLike {
	createAgentSession(options: Record<string, unknown>): Promise<{ session: AgentSessionLike }>;
	getAgentDir(): string;
	SessionManager: {
		create(
			cwd: string,
			sessionDir?: string,
			options?: { id?: string; parentSession?: string },
		): unknown;
		/** Cold resume: open an existing session file (cwd comes from its header). */
		open(path: string, sessionDir?: string, cwdOverride?: string): unknown;
	};
	DefaultResourceLoader: new (options?: {
		cwd?: string;
		agentDir?: string;
		extensionFactories?: unknown[];
		[key: string]: unknown;
	}) => { reload(): Promise<void> };
	SettingsManager: {
		create(cwd?: string, agentDir?: string): {
			applyOverrides?(overrides: Record<string, unknown>): void;
		};
	};
	createCodemodeExtension?(options?: Record<string, unknown>): unknown;
	createToolSearchExtension?(): unknown;
	createMcpExtension?(options?: Record<string, unknown>): unknown;
}

interface AgentSessionLike {
	prompt(text: string): Promise<void>;
	getLastAssistantText(): string | undefined;
	abort(): Promise<void>;
	steer(text: string): Promise<"queued" | "handled">;
	subscribe(listener: (event: unknown) => void): () => void;
	dispose(): void;
	sessionFile?: string;
}

async function importSdk(): Promise<SdkLike> {
	try {
		return (await import("@earendil-works/pi-coding-agent")) as unknown as SdkLike;
	} catch (error) {
		throw new SubagentError(
			SubagentErrorCode.BACKEND_UNSUPPORTED,
			"cannot load @earendil-works/pi-coding-agent to create a child session",
			{ cause: error },
		);
	}
}

async function resolveModel(sdk: SdkLike, ctx: ExtensionContext, requested?: string): Promise<unknown> {
	if (!requested) return ctx.model;
	const separator = requested.indexOf("/");
	if (separator <= 0) {
		throw new SubagentError(SubagentErrorCode.PROFILE_INVALID, `model must be provider/model, got ${requested}`);
	}
	const provider = requested.slice(0, separator);
	const id = requested.slice(separator + 1);
	const registry = ctx.modelRegistry as unknown as { find?: (provider: string, id: string) => unknown };
	const model = registry.find?.(provider, id);
	if (!model) {
		throw new SubagentError(SubagentErrorCode.BACKEND_UNSUPPORTED, `model not available: ${requested}`);
	}
	void sdk;
	return model;
}

export function currentDepthOf(ctx: ExtensionContext): number {
	const file = (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
	if (!file) return 0;
	return childDepths.get(file) ?? 0;
}

/**
 * 台账行落盘 → 戳扩展总线（尽力而为）：旧宿主没有总线、或扩展正在卸载
 * （pi 的 emit 带活跃断言）都不阻断记账——那种情况 pf-taskrunner 退回
 * 仅轮首求值。
 */
function emitRunningTasksChange(pi: ExtensionAPI, change: SubagentLedgerChange): void {
	try {
		(pi as unknown as { events?: { emit(channel: string, data: unknown): void } }).events?.emit(
			RUNNING_TASKS_CHANGE_EVENT,
			change,
		);
	} catch {
		// 通知可丢：台账已落，轮首 / 开机对账兜底
	}
}

/**
 * One background dispatch (delivery: parent) whose toolResult was only an ack.
 * `session_file` is carried through so the reconciled card still clicks
 * through to the child transcript.
 */
export interface DispatchAck {
	childId: string;
	sessionFile?: string;
}

/** Everything one pass over the session branch yields. */
export interface BranchScan {
	/** This session's transcript file (depth cache key). */
	file: string | undefined;
	/** Delegation depth from the `subagent/child` marker (child sessions only). */
	depth: number | undefined;
	/** Terminal records already on disk, keyed by child (see `childKey`). */
	settled: Set<string>;
	/** Child ids whose terminal record carried no session file (id-only fallback). */
	settledWithoutFile: Set<string>;
	/** Acks that never reached a terminal state, in transcript order. */
	acks: DispatchAck[];
	/** Largest `sub-N` the branch ever used: the manager's next id is `sub-(N+1)`, so
	 * a reopened session never hands out an id its own transcript already holds
	 * (two `sub-2` cards is how the settle / open-wrong-session bugs started). */
	maxChildSeq: number;
	/** One logical agent per child session file, seeded from the branch (see lineage.ts). */
	lineages: LineageIndex;
}

/**
 * Identity of one child across process restarts.
 *
 * `childId` ALONE IS NOT UNIQUE: the manager numbers children from `sub-1` on
 * every process start, so a transcript that survived a restart holds two `sub-1`s.
 * The child session file is the one field both the ack and the terminal record
 * carry, so the pair is the real key. (Real case, 2026-11-15: batches one and two
 * both had `sub-1..sub-3`; keying on the id alone would let batch one's settled
 * `sub-3` mask batch two's orphaned `sub-3`.)
 */
function childKey(childId: string, sessionFile: string | undefined): string {
	return sessionFile ? `${childId}\u0000${sessionFile}` : childId;
}

/**
 * Tool statuses that mean the result *is* the terminal state.
 * Mirrors `agent_details_terminal` in `crates/app/src/session/messages/model.rs:
 * a background dispatch's ack (`started`/`running`) is not terminal by design,
 * otherwise the card flashes red between the two channels.
 */
const TERMINAL_STATUS = new Set(["failed", "completed", "done", "aborted", "error"]);

function isTerminalDetails(details: Record<string, unknown>): boolean {
	if ("stop_reason" in details || "error_code" in details) return true;
	const status = details.status;
	return typeof status === "string" && TERMINAL_STATUS.has(status);
}

/**
 * Single pass over the branch for the session-start jobs: child depth restore,
 * dispatch bookkeeping (settled ids + non-terminal acks), id high-water mark and
 * the lineage index.
 *
 * Why one pass: `getBranch()` is cheap to call but returns the whole transcript,
 * and `restoreChildDepth` already walked it. The ledger above is memory-only, so
 * EVERY reopen has to re-derive it from the transcript — one O(n) sweep over
 * already-parsed entries is the whole cost (microseconds for a 500 kB session,
 * and it happens once per open, never per event).
 *
 * `lineages` is rebound and reseeded in place: `session_start` passes the
 * extension's shared index, tests get a fresh one.
 */
export function scanSessionBranch(ctx: ExtensionContext, lineages: LineageIndex = new LineageIndex()): BranchScan {
	const file = (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile;
	lineages.bind(file);
	const scan: BranchScan = {
		file,
		depth: undefined,
		settled: new Set(),
		settledWithoutFile: new Set(),
		acks: [],
		maxChildSeq: 0,
		lineages,
	};
	const entries = (ctx.sessionManager as unknown as { getBranch?: () => unknown[] }).getBranch?.() ?? [];
	// childId -> ack; deduped so a transcript that (somehow) repeats a result
	// still reconciles each child once.
	const ackByChild = new Map<string, DispatchAck>();
	// toolCallId -> the identity the delegating call named. toolResult messages
	// carry `toolCallId` + details but never the args, so this is the only way a
	// run learns its profile (a resume inherits it from the run before).
	const calls = new Map<string, { label?: string; profile?: string; model?: string; sessionFile?: string }>();
	const text = (value: unknown): string | undefined => (typeof value === "string" && value.length > 0 ? value : undefined);
	const noteId = (childId: string): void => {
		const match = /^sub-(\d+)$/.exec(childId);
		if (match) scan.maxChildSeq = Math.max(scan.maxChildSeq, Number(match[1]));
	};
	/** A result that *is* a terminal state names its stop reason; a bare failure is `error`. */
	const stopOf = (details: Record<string, unknown>): StopReason | undefined => {
		if (typeof details.stop_reason === "string") return details.stop_reason as StopReason;
		if ("error_code" in details) return "error";
		// Older results carry only a terminal `status` word.
		const status = details.status;
		if (status === "aborted") return "aborted";
		if (status === "completed" || status === "done") return "completed";
		if (status === "failed" || status === "error") return "error";
		return undefined;
	};
	const noteTerminal = (childId: string, sessionFile: string | undefined, stopReason: StopReason | undefined): void => {
		noteId(childId);
		if (stopReason) lineages.settle(childId, sessionFile, stopReason);
	};
	for (const entry of entries) {
		const record = entry as {
			type?: string;
			customType?: string;
			data?: unknown;
			details?: unknown;
			message?: {
				role?: string;
				toolName?: string;
				toolCallId?: string;
				details?: unknown;
				content?: unknown;
			};
		};
		if (record.type === "custom") {
			if (record.customType === CHILD_MARKER_TYPE) {
				const data = record.data as { depth?: unknown } | undefined;
				if (typeof data?.depth === "number") scan.depth = data.depth;
				continue;
			}
			if (record.customType === SETTLED_ENTRY_TYPE) {
				const data = record.data as { childId?: unknown; stopReason?: unknown; session_file?: unknown } | undefined;
				if (typeof data?.childId === "string") {
					const sf = typeof data.session_file === "string" ? data.session_file : undefined;
					if (sf) scan.settled.add(childKey(data.childId, sf));
					else scan.settledWithoutFile.add(data.childId);
					noteTerminal(data.childId, sf, typeof data.stopReason === "string" ? (data.stopReason as StopReason) : undefined);
				}
			}
			continue;
		}
		// A completion message is the durable terminal record: it is also the only
		// one a reopened session can see (custom entries never reach the message
		// snapshot), so it doubles as the idempotency marker for reconciliation.
		if (record.type === "custom_message") {
			if (record.customType === COMPLETION_TYPE) {
				const data = record.details as { childId?: unknown; stopReason?: unknown; session_file?: unknown } | undefined;
				if (typeof data?.childId === "string") {
					const sf = typeof data.session_file === "string" ? data.session_file : undefined;
					if (sf) scan.settled.add(childKey(data.childId, sf));
					else scan.settledWithoutFile.add(data.childId);
					noteTerminal(data.childId, sf, typeof data.stopReason === "string" ? (data.stopReason as StopReason) : undefined);
				}
			}
			continue;
		}
		if (record.type !== "message") continue;
		const message = record.message;
		if (!message) continue;
		// The delegating call itself: label / profile / model, and for a resume the
		// agent it continues. Joined to the result by toolCallId below.
		if (message.role === "assistant") {
			if (!Array.isArray(message.content)) continue;
			for (const block of message.content) {
				const call = block as { type?: string; id?: unknown; name?: unknown; arguments?: Record<string, unknown> } | null;
				if (!call || call.type !== "toolCall" || typeof call.id !== "string") continue;
				// 转录里 arguments 已是对象；个别回放形状仍是 JSON 串
				const raw = call.arguments;
				const args =
					typeof raw === "string"
						? (() => {
								try {
									return JSON.parse(raw) as Record<string, unknown>;
								} catch {
									return undefined;
								}
							})()
							: raw;
				if (!args || !isDispatchCall(call.name, args)) continue;
				calls.set(call.id, {
					label: text(args["label"]),
					profile: text(args["profile"]),
					model: text(args["model"]),
					sessionFile: text(args["sessionFile"]),
				});
			}
			continue;
		}
		if (message.role !== "toolResult" || !isDispatchResult(message.toolName, message.details)) continue;
		const details = message.details as Record<string, unknown> | undefined;
		if (!details) continue;
		const childId = details.child_id;
		if (typeof childId !== "string" || childId.length === 0) continue;
		noteId(childId);
		const stop = stopOf(details);
		// The agent's file: the result's own path, else the one a resume named.
		const file = text(details.session_file) ?? calls.get(message.toolCallId ?? "")?.sessionFile;
		if (file) {
			const call = calls.get(message.toolCallId ?? "");
			lineages.record({
				sessionFile: file,
				childId,
				label: text(details.label) ?? call?.label,
				// codemode 嵌套派发在转录里没有自己的 toolCall 块：profile 只能来自 ack
				profile: text(details.profile) ?? call?.profile,
				model: call?.model,
			});
			if (stop) lineages.settle(childId, file, stop);
		}
		if (isTerminalDetails(details)) {
			// A real result supersedes any earlier ack for the same child.
			ackByChild.delete(childId);
			continue;
		}
		ackByChild.set(childId, {
			childId,
			...(typeof details.session_file === "string" ? { sessionFile: details.session_file } : {}),
		});
	}
	scan.acks = [...ackByChild.values()];
	return scan;
}

/**
 * Orphans: children stuck on an ack that this process does not know.
 *
 * Three gates, each load-bearing:
 * 1. `settled` — idempotency. Without it every reopen appends another notice and
 *    the transcript grows without bound (the 2026-11-07 209 MB incident was
 *    per-progress `appendEntry`; this is per-orphan, but once is still the right
 *    number). Keyed by child+session file, because ids repeat across restarts.
 * 2. `isLive` — the manager is the only truthful liveness source. A child that
 *    is genuinely running keeps its record, so switching views and back inside
 *    one process must NOT be reported as interrupted.
 * 3. acks only — a toolResult carrying `stop_reason`/`error_code` already is the
 *    terminal state; settling it again would be noise.
 */
export function orphanChildren(scan: BranchScan, isLive: (childId: string) => boolean): DispatchAck[] {
	return scan.acks.filter(
		(ack) =>
			!scan.settled.has(childKey(ack.childId, ack.sessionFile)) &&
			!scan.settledWithoutFile.has(ack.childId) &&
			!isLive(ack.childId),
	);
}

/**
 * Restore this session's delegation depth from its own `subagent/child` marker.
 *
 * dsh reads depth from the agent header (`depth.ts`: absence = top-level depth
 * zero); our equivalent header is the marker persisted in the session file. The
 * in-memory map alone is enough while the child lives in this process, but a
 * child session the host reopens would otherwise look like a root.
 *
 * Returns the same single-pass scan `session_start` uses for orphan
 * reconciliation, so reopening a session costs one sweep, not two.
 */
export function restoreChildDepth(ctx: ExtensionContext, lineages?: LineageIndex): BranchScan {
	const scan = scanSessionBranch(ctx, lineages);
	if (scan.file && scan.depth !== undefined) childDepths.set(scan.file, scan.depth);
	return scan;
}

export default function piSubagents(pi: ExtensionAPI): void {
	// Parent-delivery completion hook (every delegation by default): routed to the live
	// session's ui.notify; rebound on every session_start.
	let notifyParent: (message: string) => void = () => {};
	// Parent-delivery result: background children settle after the spawning turn,
	// so the outcome is only a toast unless it is also pushed into the session.
	// `deliverParent` injects it as a custom message the model can read.
	let deliverParent: (content: string, details: Record<string, unknown>) => void = () => {};

	const initialConfig = loadModuleConfig(defaultProfilePaths(process.cwd()).globalDir).config;
	// 会话台账适配器（决策 #22）：与 manager 同生命周期；session_start 重绑
	// 当前会话文件，started/settled 钩子由 manager 在生命周期里回调。
	// 落行即戳 pf-taskrunner 重算 `<running_tasks>` 快照（扩展总线，按会话
	// 隔离）：子代理的派发/结算与 bash 任务同频成为变化点，最后一个子代理
	// 结束时的 N→0 由那边发空壳清除信号——2026-12-13 真机：子代理行只有轮首
	// 一个求值点，面板快照在任务结束后永久滞留。
	const subLedger = new SubagentLedger({
		onChange: (change) => emitRunningTasksChange(pi, change),
	});
	// 谱系索引（lineage.ts）：一个子会话文件 = 一个逻辑代理。session_start 从
	// 转录重建，之后的派发实时写入；resume 靠它继承 label / profile / model，
	// list 靠它把多次运行并成一行。
	const lineage = new LineageIndex();
	const manager = new SubagentManager({
		capacity: initialConfig.capacity.default,
		maxDepth: initialConfig.maxDepth.default,
		ledger: subLedger,
		onCompleted: (result) => {
			lineage.settle(result.childId, result.session_file, result.stopReason);
			const completion = composeCompletion(result);
			// 卡片自更新（044-0 B4）：终态先落成会话**自定义条目**——pi 当帧广播
			// `entry_appended`，不受父会话转向（steer）排队影响；宿主据此即时把
			// 派发卡片切到终态，无需等父 agent 下一轮把 completion 消息读进会话。
			try {
				const settled = settledEntry(result);
				pi.appendEntry(settled.customType, settled.data);
			} catch {
				// 条目只是宿主显示通道；失败仍有 completion 消息与 toast 兜底。
			}
			notifyParent(completion.toast);
			deliverParent(completion.content, completion.details);
		},
	});

	const makeFactory = (ctx: ExtensionContext): SessionFactory =>
		createSessionFactory(ctx, (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile);

	const spawnProvider = (ctx: ExtensionContext) =>
		new LocalProvider({
			name: "spawn",
			factory: makeFactory(ctx),
			inheritsParentContext: false,
			resolveComposition: (request) => resolveComposition(ctx, request.profile, request.model),
		});

	const forkProvider = (ctx: ExtensionContext) =>
		new LocalProvider({
			name: "fork",
			factory: makeFactory(ctx),
			inheritsParentContext: true,
			resolveComposition: (request) => resolveComposition(ctx, request.profile, request.model),
		});

	// 模型靠这段描述知道有哪些子代理可点名——不列出来，内置永远
	// 没人用（文件系统之外它看不见任何清单）。注册期同步扫盘；PF 每
	// 会话独立 spawn pi（cwd = 项目根），新建 profile 下次会话可见。
	// 清单带 frontmatter 摘要，模型按意图挑；点名句柄 = `name`（显示名，
	// 全局唯一），id 是不可见句柄不出现在清单里。
	const profiles = listProfilesSync(defaultProfilePaths(process.cwd()));
	// 模型靠这段描述知道有哪些子代理可点名——不列出来，内置永远
	// 没人用（文件系统之外它看不见任何清单）。注册期同步扫盘；PF 每
	// 会话独立 spawn pi（cwd = 项目根），新建 profile 下次会话可见。
	// 清单带 frontmatter 摘要，模型按意图挑；点名句柄 = `name`（显示名，
	// 全局唯一），id 是不可见句柄不出现在清单里。
	pi.registerTool({
		name: TOOL_NAME,
		label: "Subagent",
		description: subagentDescription({
			inheritsParentContext: false,
			allowedProfiles: profiles.map((p) => p.name),
			profileSummaries: profiles,
			// B3①：容量上限进描述——模型按它节流，被拒也知道是等槽位重派
			// 而不是放弃。
			capacity: manager.capacity,
		}),
		// promptSnippet 进系统提示词的常驻工具清单（`- subagent: …` 行）——这行
		// 是模型决定"要不要用这个工具"的第一触点，必须带政策不能只带机制
		//（实测纯机械说明 = 模型从不主动委派，见 buglist 第五批）
		promptSnippet:
			"Manage child agents (spawn / resume / list / send_message / interrupt); delegate self-contained research or multi-step tasks and continue your own work while they run",
		// dsh 对齐三件套之二（容量池早已移植，见 capacity.ts）：
		// ① isConcurrencySafe:true 的 pi 等价物——同帧多条委派真并行执行；
		// ② 系统提示词注入（dsh tool-subagent 末尾 section，pi 原生通道
		//    promptGuidelines → Rules 节）。
		promptGuidelines: [
			// dsh 原文（tool 名换成我们的 subagent）
			"Start independent delegations with `subagent` (action spawn) together in one assistant message and continue useful work while they run.",
			// PF 追加：点名前也该主动派——自包含子任务不占主线
			"Prefer `subagent` spawn for self-contained subtasks (research, code search, multi-step checks) instead of doing them inline.",
		],
		// ③ 同帧并行执行标记
		executionMode: "parallel",
		// 扁平 action + 按动作必填（契约表见 tool.ts ACTION_PARAMETERS）：校验层
		// 强制每个 action 的字段集——缺字段 / 带错字段按字段名报错，action 缺失
		// 或拼错直接拒。execute 拿到的一定是对应 action 的完整参数，switch 没有
		// 默认分支，没有静默回落。
		parameters: SUBAGENT_PARAMETERS as unknown as never,
		// 045 M2.1：声明后 codemode 脚本拿 structuredContent（而非文本），
		// fan-out 结果可直接编程聚合。`action` 回显让脚本按动作分支。
		outputSchema: {
			type: "object",
			properties: {
				action: { type: "string", enum: [...SUBAGENT_ACTIONS] },
				childId: { type: "string" },
				text: { type: "string" },
				status: { type: "string", description: "started | running | completed | error" },
				stopReason: { type: "string" },
				usage: { type: "object" },
				durationMs: { type: "number" },
				errorCode: { type: "string" },
				message: { type: "string", description: "failure text; set together with errorCode" },
				children: { type: "array", items: { type: "object" }, description: "list: snapshot rows" },
				delivered: { type: "boolean", description: "send_message: the child accepted the message" },
				outcome: { type: "string", description: "interrupt: what the manager did" },
			},
			required: ["action"],
		} as unknown as never,
		exposure: "direct",
		namespace: {
			name: "subagents",
			description: "Delegate work to child agents",
			instructions:
				"Each child runs in its own pi session. Ask for independent work in parallel by issuing several spawn calls in one turn.",
		},
		async execute(
			toolCallId: string,
			params: Record<string, unknown>,
			_signal: AbortSignal | undefined,
			onUpdate: ((partial: unknown) => void) | undefined,
			ctx: ExtensionContext,
		) {
			const parentId = (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile ?? "draft";
			const args = params as unknown as SubagentArgs;
			switch (args.action) {
				case "list":
					return runList(manager, parentId, lineage) as never;
				case "send_message":
					return (await runSend(manager, args.childId, args.message)) as never;
				case "interrupt":
					return (await runInterrupt(manager, args.childId)) as never;
				case "spawn":
				case "resume": {
					// 模块设置实时同步（容量/深度/开关，见 syncModuleConfig）；
					// 开关关着直接拒绝（001-1 §5：运行中 pi 进程的工具清单要到下次
					// spawn 才变，投影 enabled 让当轮委派即停）。只挡派发：控制动作
					// 不受开关影响——关掉模块时在跑的子代理还得能查、能停。
					const synced = syncModuleConfig(manager, undefined, pfDataDir());
					if (synced.enabled === false) {
						throw new SubagentError(
							SubagentErrorCode.MODULE_DISABLED,
							"子代理模块已在 PF 设置中停用（subagents.enabled=false）",
						);
					}
					const result = await runDelegation(
						{ manager, providerName: "spawn", inheritsParentContext: false, lineage },
						toDispatchInput(args),
						{
							parentId,
							parentSessionFile: (ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile,
							depth: currentDepthOf(ctx),
							cwd: ctx.cwd,
							signal: ctx.signal,
							parentToolCallId: toolCallId,
							// 继承来的 profile 只在仍可解析时才沿用（改名/删除后退回默认组合，续跑不因此失败）
							profileExists: (key) =>
								listProfilesSync(defaultProfilePaths(ctx.cwd)).some((p) => p.name === key || p.id === key),
						},
						onUpdate ? (partial) => onUpdate(partial as never) : undefined,
					);
					return result as never;
				}
			}
		},
	});

	// 044【停止】的用户入口（与 pf-taskrunner `pf-task-stop` 同机制）：
	// PF 功能栏子代理行的停止钮发 `/pf-subagent-stop <childId>` → 与模型
	// 调 `subagent({ action: "interrupt" })` 完全同一条路径（manager.interruptChild）。
	pi.registerCommand("pf-subagent-stop", {
		description: "中断一个子代理（PF 功能栏停止按钮）",
		handler: async (args) => {
			const childId = args.trim();
			if (!childId) return;
			try {
				await manager.interruptChild(childId);
			} catch {
				// 已结算/未知：面板按账本收敛
			}
		},
	});

	pi.on("session_start", async (_event, ctx) => {
		// A child session reopened by the host has no in-memory depth yet.
		// The scan also feeds orphan reconciliation below — one sweep for both.
		const scan = restoreChildDepth(ctx, lineage);
		// childId 会话内单调（E1）：下一个号从转录已用过的最大号往后排，重开的
		// 会话里历史与本轮不再重号（settle 撞行 / 点标题开错会话的根因）。
		manager.reserveSequence(scan.maxChildSeq);

		// 台账跟随本会话（决策 #22）：后续本会话的派发/结算都落 `<本会话>.tasks.jsonl`。
		subLedger.ensureSession((ctx.sessionManager as unknown as { sessionFile?: string }).sessionFile);
		// 台账遗留的 running 行在此收口（进程死时 settled 没写出来 / 续跑结算被
		// 旧幂等门吞掉）：此刻 manager 不认识任何子代理，还在 started 的行必然已死。
		subLedger.closeStaleRuns();

		// 孤儿对账（2026-11-15）：后台派发的终态只走 `subagent-settled` 条目，
		// 而子代理活在宿主进程里——进程随应用关闭/侧车重启而死时，那条条目
		// 永远写不出来，卡片就只能永续重放 ack 里的 `status: started`（真机：
		// 第二批 sub-3/sub-5 停在 13:56，重开后转个不停）。
		// manager 是本进程的唯一活性源：它不认识的 child_id = 那个子代理已经
		// 不在了，补一条终态把卡片收尾；已 settled 的 / 还活着的都不动。
		for (const orphan of orphanChildren(
			scan,
			(childId) => manager.descriptorOf(childId) !== undefined,
		)) {
			// 台账补账（决策 #22）：宿主进程死时 settled 行写不出来，台账里留的
			// running 由这里收口；幂等门在适配器里，重开不重复落。先于卡片消息：
			// 即使 appendEntry 失败，台账至少已诚实。
			subLedger.settled({
				childId: orphan.childId,
				childSessionFile: orphan.sessionFile,
				stopReason: "aborted",
			});
			// 谱系同步收口：list 里这个代理是「已中断」，不是未知。
			lineage.settle(orphan.childId, orphan.sessionFile, "aborted");
			try {
				const message = orphanCompletionMessage(orphan.childId, orphan.sessionFile);
				// 不带 triggerTurn：空闲会话只落盘不唤醒模型（pi `_appendCustomMessage`）——
				// 否则每次开这个会话都会因为一条历史子代理的中断通知白烧一轮。
				pi.sendMessage(message, {});
			} catch {
				// Best-effort: a failed append leaves the card spinning until the
				// next reopen tries again. Never blocks session start.
			}
		}

		// Re-register providers for this session's context (the factory closes over it).
		manager.registry.unregister("spawn");
		manager.registry.unregister("fork");
		manager.registry.register(spawnProvider(ctx));
		manager.registry.register(forkProvider(ctx));

		notifyParent = (message, level = "info") => {
			try {
				void ctx.ui.notify(message, level);
			} catch {
				// Notifications are best-effort (headless/JSON modes have no UI).
			}
		};

		// dsh parity (044-5 §4): an idle parent is woken into a new turn; a streaming
		// parent gets the notice steered into the current turn instead of queued.
		deliverParent = (content, details) => {
			try {
				pi.sendMessage(
					{ customType: COMPLETION_TYPE, content, display: true, details },
					ctx.isIdle() ? { triggerTurn: true } : { deliverAs: "steer" },
				);
			} catch {
				// Delivery is best-effort: closed/headless sessions keep the toast only.
			}
		};
	});

	pi.on("session_shutdown", async () => {
		await manager.shutdown("session shutdown");
	});
}

/**
 * Resolve the profile's contribution to one child's setup.
 *
 * The `tools` tier becomes an allowlist here (M4.5): `inherit` stays `undefined`
 * so the child keeps the delegator's own assembly, while the three concrete
 * tiers expand to whitelists. `model` passed by the delegator wins over the
 * profile's.
 */
/** PF data directory from the host-provided env. 001-2 §5：白名单主键 =
 * `PI_FLASH_DIR`（PF 数据目录直给）；`PI_FLASH_APP_SETTINGS`（旧版宿主给的
 * 设置文件绝对路径，取 dirname）保留**读取兼容一版**。都缺 = 非 PF 宿主，
 * 走 legacy 链。 */
function pfDataDir(): string | undefined {
	const dir = process.env.PI_FLASH_DIR;
	if (dir) return dir;
	const settings = process.env.PI_FLASH_APP_SETTINGS;
	if (!settings) return undefined;
	const i = Math.max(settings.lastIndexOf("/"), settings.lastIndexOf("\\"));
	return i > 0 ? settings.slice(0, i) : undefined;
}

async function resolveComposition(
	ctx: ExtensionContext,
	// 点名句柄：模型传 `name`（显示名），旧转录/手写文档也可能直接传 id ——
	// loadProfile 两者都解析
	profileKey: string | undefined,
	model: string | undefined,
): Promise<ResolvedComposition> {
	// 每次组合都重读：模型兜底与轮数预算同属 module config
	const config = loadModuleConfig(defaultProfilePaths(ctx.cwd).globalDir).config;
	// 模块级默认模型已废除（2026-11-10）：不点名 profile = 继承父会话模型
	if (!profileKey) return { model };
	const profile = await loadProfile(profileKey, defaultProfilePaths(ctx.cwd));
	const tier = profile.tools && profile.tools !== "inherit" ? profile.tools : undefined;
	return {
		systemPrompt: profile.systemPrompt,
		appendSystemPrompt: profile.appendSystemPrompt,
		// chat-only 档不发白名单（发 noTools 全关）；其余档位发对应清单
		tools: tier && tier !== "chat-only" ? [...TOOL_TIER_WHITELISTS[tier]] : undefined,
		noTools: tier === "chat-only" ? true : undefined,
		thinkingLevel: profile.thinking,
		model: model ?? profile.model,
		// `cwd: pf-data` → PF 数据目录（表单两档之一）；缺省 = 继承委派者。
		// 必须在委派前解析成绝对路径，子会话构造不吃原始 token。
		cwd: resolveProfileCwd(profile.cwd, pfDataDir()),
		injectAgentsMd: profile.injectAgentsMd,
		maxTurns: profile.maxTurns ?? config.maxTurns,
		extensions: profile.extensions,
		mcpServers: profile.mcpServers,
		skills: profile.skills,
	};
}
