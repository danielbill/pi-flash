/**
 * SubagentManager — the activation lifecycle.
 *
 * Ported from dsh-subagent (`subagent/src/manager.ts`, 1493 lines) down to the
 * invariants that matter, with cordis/preset/browser-control surfaces dropped:
 *
 * - **Reserve, then publish.** Identity and a capacity slot are taken before the
 *   backend runs; `start()` resolves only after the child accepted the task, so a
 *   returned activation is always cancellable.
 * - **Settle after cleanup.** The result resolves after the handle is disposed and
 *   the slot returned. A child still shutting down keeps counting against quota.
 * - **Close admission on settle.** Late input after settlement starts is rejected
 *   rather than silently dropped; releasing the handle prevents late work from
 *   entering a released child.
 * - **Depth is a policy, capacity is a resource.** They are checked separately and
 *   never converted into one another.
 */

import { Capacity, type SlotRelease } from "./capacity.ts";
import { createDescriptor, type SubagentDescriptor } from "./descriptor.ts";
import { asSubagentError, SubagentError, SubagentErrorCode } from "./errors.ts";
import type { SubagentSettleInfo, SubagentStartInfo } from "./ledger.ts";
import { ProviderRegistry } from "./registry.ts";
import { resumeCall } from "./tool.ts";
import type { Activation, ChildHandle, Delivery, Provider, SubagentRequest, SubagentResult } from "./types.ts";

/**
 * 台账钩子（095-1 决策 #22）：manager 不知台账形状，宿主入口注入。started
 * 在 accept 成功后落行；settled 在结算/启动失败/关停时落行——三条路全收敛，
 * 台账里不会留下永不终态的 running。
 */
export interface SubagentLedgerHooks {
	started(info: SubagentStartInfo): void;
	settled(info: SubagentSettleInfo): void;
}

export interface ManagerOptions {
	/** Per-lineage online quota (one pool per root). Default 8, matching dsh-subagent. */
	capacity?: number;
	/** Maximum delegation depth. Default 1: children cannot delegate. */
	maxDepth?: number;
	/** Clock, injectable for tests. */
	now?: () => Date;
	/** Parent-delivery completion hook; caller delivery never fires it. */
	onCompleted?: (result: SubagentResult) => void;
	/** 会话台账钩子（决策 #22）；缺省 = 不记账（纯内存账本照旧）。 */
	ledger?: SubagentLedgerHooks;
}

type ActivationState = "starting" | "active" | "settling" | "settled" | "failed";

interface ActivationRecord {
	childId: string;
	parentId: string;
	providerName: string;
	depth: number;
	delivery: Delivery;
	handle?: ChildHandle;
	slot: SlotRelease;
	state: ActivationState;
	/** Admission switch; false once settlement starts. */
	admissionOpen: boolean;
	settled?: Promise<SubagentResult>;
	/** Unsubscribe for the per-turn stats watcher, wired at active. */
	unwatch?: () => void;
	descriptor: SubagentDescriptor;
}

export class SubagentManager {
	readonly registry = new ProviderRegistry();
	#capacity: Capacity;
	#maxDepth: number;
	#now: () => Date;
	#onCompleted?: ManagerOptions["onCompleted"];
	#ledger?: ManagerOptions["ledger"];
	#records = new Map<string, ActivationRecord>();
	#childrenByParent = new Map<string, Set<string>>();
	#sequence = 0;

	constructor(options: ManagerOptions = {}) {
		this.#capacity = new Capacity(options.capacity ?? 8);
		this.#maxDepth = options.maxDepth ?? 1;
	this.#now = options.now ?? (() => new Date());
	this.#onCompleted = options.onCompleted;
	this.#ledger = options.ledger;
	}

	get capacity(): number {
		return this.#capacity.limit;
	}

	set capacity(limit: number) {
		this.#capacity.setLimit(limit);
	}

	get maxDepth(): number {
		return this.#maxDepth;
	}

	set maxDepth(limit: number) {
		if (!Number.isSafeInteger(limit) || limit < 0) {
			throw new RangeError(`maxDepth must be a non-negative safe integer, got ${limit}`);
		}
		this.#maxDepth = limit;
	}

	/**
	 * Raise the id counter to at least `max`: `session_start` seeds it with the
	 * largest `sub-N` the transcript already holds, so a reopened session never
	 * numbers a new run like one of its own history. Only ever moves up — live
	 * children of this process keep their unique ids across a rebind.
	 */
	reserveSequence(max: number): void {
		if (Number.isSafeInteger(max) && max > this.#sequence) this.#sequence = max;
	}

	/** Live (unsettled) children of a parent, in start order. */
	childrenOf(parentId: string): string[] {
		return [...(this.#childrenByParent.get(parentId) ?? [])];
	}

	descriptors(): SubagentDescriptor[] {
		return [...this.#records.values()].map((record) => record.descriptor);
	}

	/**
	 * Session files owned by children that have not settled yet.
	 *
	 * Cold resume (044-5 §4.6) opens an existing session file writable, so two
	 * writers on one file would interleave a transcript. The tool rejects such a
	 * request instead of corrupting the child's history.
	 */
	liveSessionFiles(): Set<string> {
		const files = new Set<string>();
		for (const record of this.#records.values()) {
			if (record.state === "settled" || record.state === "failed") continue;
			const file = record.descriptor.sessionFile;
			if (file) files.add(file);
		}
		return files;
	}

	/**
	 * Start one activation.
	 *
	 * Rejections (never a half-published activation): `DEPTH_LIMIT`,
	 * `PROVIDER_UNKNOWN`, `BACKEND_UNSUPPORTED`, `CAPACITY_REACHED`,
	 * `DUPLICATE_CHILD`, `START_REJECTED`, `ABORTED`.
	 */
	async start(request: Omit<SubagentRequest, "childId">): Promise<Activation> {
		if (!Number.isSafeInteger(request.depth) || request.depth < 1) {
			throw new SubagentError(SubagentErrorCode.DEPTH_LIMIT, `invalid delegation depth: ${request.depth}`);
		}
		if (request.depth > this.#maxDepth) {
			throw new SubagentError(
				SubagentErrorCode.DEPTH_LIMIT,
				`delegation depth ${request.depth} exceeds limit ${this.#maxDepth}`,
			);
		}
		if (request.signal?.aborted) {
			throw new SubagentError(SubagentErrorCode.ABORTED, "delegation aborted before start");
		}

		// Capability negotiation happens before any resource is taken.
		const provider = this.registry.resolve(request.provider, { ...request, childId: "" });

		const childId = this.#nextChildId();
		if (this.#records.has(childId)) {
			throw new SubagentError(SubagentErrorCode.DUPLICATE_CHILD, `child id already in use: ${childId}`);
		}
		let slot: SlotRelease;
		try {
			slot = this.#capacity.acquire(request.parentId);
		} catch (error) {
			// 满即拒的委派不建 record（被拒的不进 childrenOf、不占容量），
			// id 照常消耗：重试会拿到下一个序号。落盘可见性归宿主的转录卡
			// （descriptor 持久化已删，pi-flash-9eck）。
			throw error;
		}
		const record: ActivationRecord = {
			childId,
			parentId: request.parentId,
			providerName: provider.name,
			depth: request.depth,
			delivery: request.delivery,
			slot,
			state: "starting",
			admissionOpen: false,
			descriptor: createDescriptor({
				childId,
				provider: provider.name,
				parentToolCallId: request.parentToolCallId,
				cwd: request.cwd ?? process.cwd(),
				depth: request.depth,
				label: request.label,
				profile: request.profile,
				model: request.model,
				now: this.#now(),
			}),
		};
		this.#records.set(childId, record);
		this.#trackChild(record);

		try {
			const handle = await this.#prepare(provider, { ...request, childId });
			record.handle = handle;
			// B2（044）：子会话文件 prepare 返回即存在，此处就回写——#activationOf
			// 把这个路径透给 tool.ts，派发的 started/running details 就带上
			// session_file，卡片在运行中即可点击打开（原先只在 #settle 回写，
			// in-flight 行全程点不开）；accept 失败的 failed descriptor 同样带上。
			record.descriptor.sessionFile = handle.session_file() ?? record.descriptor.sessionFile;
			await handle.accept(request.prompt, { signal: request.signal });
			record.state = "active";
			record.admissionOpen = true;
			// 台账 started（决策 #22）：accept 成功才算真开工；此后任何退出路径
			//（#settle / 启动失败 / 关停）都会落 settled，running 不会永续。
			// pid = 宿主 pi 进程：子代理活在宿主进程里（本地后端），PF 孤儿探针
			// 靠它探活——没有 pid 的行会被视为已死、秒标 Lost（topbar 永不亮的真因）。
			this.#ledger?.started({
				childId,
				sessionFile: record.handle?.session_file(),
				label: request.label,
				profile: request.profile,
				depth: request.depth,
				model: request.model,
				pid: process.pid,
			});
			record.descriptor = { ...record.descriptor, phase: "active", updatedAt: this.#now().toISOString() };
			// Live stats stay in memory only (pi-flash-9eck)：descriptor 不再
			// 持久化（逐条 appendEntry 曾把父会话灌到 209MB，2026-11-07 用户
			// 定夺先收窄、后全删）。内存 record.descriptor 照常每条更新：
			// `children` 工具（list_children）的实时统计仍读得到。watcher 随
			// settlement 退场（record.unwatch in #settle）；终态守卫保留——
			// caller delivery parks in `settling` for the child's whole run (B1)。
			record.unwatch = handle.watch?.((progress) => {
				if (record.state === "settled" || record.state === "failed") return;
				record.descriptor = {
					...record.descriptor,
					...(progress.usage ? { usage: progress.usage } : {}),
					stats: progress.stats,
					updatedAt: this.#now().toISOString(),
				};
			});
			// v2 后台交付没有等待者——结算必须自驱：子代理当前一轮跑完即触发
			// settle（dispose → 槽位归还 → 终态 descriptor → onCompleted 通知宿主）。
			// 运行期间 admission 保持开放（send/interrupt 照常），结算只在真跑完后
			// 才关准入。缺这个钩子的后端退化为“可结算即结算”。真机 2026-11-07：
			// 无人 await 时槽位永不归还——5 个 background 子代理跑完后，第 6 个
			// 委派永远 CAPACITY_REACHED，完成通知也从未发出，descriptor 永远 active。
			if (request.delivery === "parent") {
				if (handle.onRunDone) handle.onRunDone(() => void this.#settle(record));
				else void this.#settle(record);
			}
		} catch (error) {
			record.state = "failed";
			record.admissionOpen = false;
			// 启动失败也要收台账：started 已落行时补一条 failed，不留幽灵 running。
			if (record.handle?.session_file()) {
				this.#ledger?.settled({
					childId,
					childSessionFile: record.handle.session_file(),
					stopReason: "error",
					errorCode: asSubagentError(error, SubagentErrorCode.START_REJECTED).code,
				});
			}
			// Release anything that did start; a failed start owns nothing afterwards.
			try {
				await record.handle?.dispose();
			} catch {
				// A dispose failure must not mask the start failure.
			}
			record.slot.release();
			this.#untrackChild(record);
			const failure = asSubagentError(error, SubagentErrorCode.START_REJECTED);
			record.descriptor = {
				...record.descriptor,
				phase: "failed",
				errorCode: failure.code,
				stopReason: "error",
				updatedAt: this.#now().toISOString(),
			};
			throw failure;
		}

		return this.#activationOf(record);
	}

	#prepare(provider: Provider, request: SubagentRequest & { childId: string }): Promise<ChildHandle> {
		return provider.prepare(request).then(
			(handle) => {
				if (handle.id !== request.childId) {
					throw new SubagentError(
						SubagentErrorCode.START_REJECTED,
						`provider ${provider.name} returned child ${handle.id}, expected ${request.childId}`,
					);
				}
				return handle;
			},
			(error: unknown) => {
				throw asSubagentError(error, SubagentErrorCode.START_REJECTED);
			},
		);
	}

	#activationOf(record: ActivationRecord): Activation {
		const manager = this;
		const started = Promise.resolve();
		return {
			childId: record.childId,
			delivery: record.delivery,
			// 活取 descriptor 的快照：prepare 之后（start 返回前）就已经有值，
			// #settle 还会再回写一次；两者都落在同一个字段上。
			get sessionFile() {
				return record.descriptor.sessionFile;
			},
			started,
			wait: () => manager.#settle(record),
			send: async (message: string) => {
				if (!record.admissionOpen) {
					// 结算后的子代理只能冷恢复：把入口直接写进错误里，否则模型会
					// 以为「续聊」这条路断了，转头重派一个（044-5 §4.6）。
					const file = record.descriptor.sessionFile;
					const hint = record.state === "settled" && file
						? `settled; continue it with ${resumeCall(file)}`
						: record.state === "settled"
							? "settled"
							: "not accepting input";
					throw new SubagentError(SubagentErrorCode.ADMISSION_CLOSED, `child ${record.childId} is ${hint}`);
				}
				try {
					await record.handle?.send(message);
				} catch (error) {
					throw asSubagentError(error, SubagentErrorCode.ADMISSION_CLOSED);
				}
			},
			interrupt: async () => {
				try {
					await record.handle?.interrupt();
				} catch (error) {
					throw asSubagentError(error, SubagentErrorCode.ABORTED);
				}
			},
			dispose: async () => {
				record.admissionOpen = false;
				return await manager.#settle(record);
			},
		};
	}

	/**
	 * Settlement: result -> cleanup -> quota -> notification.
	 * Idempotent; returns the same promise for repeated calls.
	 */
	#settle(record: ActivationRecord): Promise<SubagentResult> {
		if (record.settled) return record.settled;
		record.state = "settling";
		record.admissionOpen = false;

		record.settled = (async () => {
			let result: SubagentResult;
			try {
				result = await record.handle!.result();
			} catch (error) {
				// result() itself does not throw for run failures, but a hostile
				// backend still lands here: runtime layer, not admission.
				const failure = asSubagentError(error, SubagentErrorCode.PROVIDER_ERROR);
				result = {
					childId: record.childId,
					text: "",
					stopReason: "error",
					errorCode: failure.code,
				};
			}
			try {
				await record.handle!.dispose();
			} catch (error) {
				const failure = asSubagentError(error, SubagentErrorCode.START_REJECTED);
				result = { ...result, stopReason: "error", errorCode: result.errorCode ?? failure.code };
			}
			record.slot.release();
			record.state = "settled";
			record.unwatch?.();
			record.unwatch = undefined;
			this.#untrackChild(record);
			// 回写子会话文件路径：宿主“打开子会话”跳转的数据源（044）。
			record.descriptor.sessionFile = record.handle?.session_file() ?? record.descriptor.sessionFile;
			result.session_file = record.descriptor.sessionFile;
			// 台账 settled（决策 #22）：正常结算/中断/轮次用尽/关停全走这里；
			// 幂等门在适配器里（尾部已有终态则不写）。
			this.#ledger?.settled({
				childId: record.childId,
				childSessionFile: result.session_file,
				stopReason: result.stopReason,
				durationMs: result.durationMs,
				errorCode: result.errorCode,
			});
			record.descriptor = {
				...record.descriptor,
				phase:
					result.stopReason === "completed"
						? "completed"
						: result.stopReason === "aborted"
							? "interrupted"
							: "failed",
				stopReason: result.stopReason,
				// A blown turn budget is a distinct terminal state, not a generic
				// failure: the card shows "轮次用尽" rather than a bare error code.
				errorCode: result.stopReason === "max_turns" ? "MAX_TURNS" : result.errorCode,
				// 子代理 token 用量回写内存（children 工具/result payload 可读）
				...(result.usage ? { usage: result.usage } : {}),
				// 活动计数回写内存（044-0 行二：轮次/发言数/工具调用次数）；终态优先
				// result.stats，缺了保运行期 watcher 已写入的最新值。
				...(result.stats ? { stats: result.stats } : {}),
				updatedAt: this.#now().toISOString(),
			};
			if (record.delivery === "parent") {
				this.#onCompleted?.(result);
			}
			return result;
		})();
		return record.settled;
	}

	/**
	 * Descriptors of one parent's children — the full history (live, settled,
	 * failed), start order. This is the parent's catalog: settled children stay
	 * listed (dsh 的 subagentCatalog 语义), unlike `childrenOf` which tracks
	 * only in-flight ownership.
	 */
	list(parentId: string): SubagentDescriptor[] {
		return [...this.#records.values()]
			.filter((record) => record.parentId === parentId)
			.map((record) => {
				const descriptor = { ...record.descriptor };
				// 结算只改内存 descriptor，宿主读到的是拷贝；留下 "active" 的快照会让
				// subagent list 报「还在跑」——模型据此去 sleep 轮询。已经 settled 的
				// 记录一律归一成终态，快照与真实状态永不分叉。
				if (record.state === "settled" && descriptor.phase === "active") {
					descriptor.phase =
						descriptor.stopReason === "completed"
							? "completed"
							: descriptor.stopReason === "aborted"
								? "interrupted"
								: "failed";
				}
				return descriptor;
			});
	}

	/** Find a live activation by child id. */
	activation(childId: string): Activation | undefined {
		const record = this.#records.get(childId);
		return record ? this.#activationOf(record) : undefined;
	}

	/** Descriptor snapshot for one child. */
	descriptorOf(childId: string): SubagentDescriptor | undefined {
		const record = this.#records.get(childId);
		return record ? { ...record.descriptor } : undefined;
	}

	/**
	 * Three-layer interrupt (dsh semantics): a settled child is a no-op, a live
	 * child's current turn stops while its queue and descendants are kept, and
	 * a missing child is a stable error. Never throws for already-settled ids.
	 */
	async interruptChild(childId: string): Promise<"interrupted" | "noop"> {
		const record = this.#records.get(childId);
		if (!record) {
			throw new SubagentError(SubagentErrorCode.PROVIDER_UNKNOWN, `unknown child: ${childId}`);
		}
		if (record.state === "settled" || record.state === "settling" || !record.admissionOpen) {
			return "noop";
		}
		await this.activation(childId)!.interrupt();
		return "interrupted";
	}

	/** Abort every live activation, then wait for all of them to finish cleanup. */
	async shutdown(reason: string): Promise<void> {
		const live = [...this.#records.values()].filter((record) => record.state === "active" || record.state === "starting");
		await Promise.allSettled(
			live.map(async (record) => {
				record.admissionOpen = false;
				try {
					await record.handle?.interrupt();
				} catch {
					// Interrupt is best-effort during shutdown.
				}
				await this.#settle(record);
			}),
		);
		void reason;
	}

	#trackChild(record: ActivationRecord): void {
		const set = this.#childrenByParent.get(record.parentId) ?? new Set<string>();
		set.add(record.childId);
		this.#childrenByParent.set(record.parentId, set);
	}

	#untrackChild(record: ActivationRecord): void {
		const set = this.#childrenByParent.get(record.parentId);
		if (!set) return;
		set.delete(record.childId);
		if (set.size === 0) this.#childrenByParent.delete(record.parentId);
	}

	#nextChildId(): string {
		this.#sequence += 1;
		return `sub-${this.#sequence}`;
	}
}
