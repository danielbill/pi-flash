/**
 * 内存任务注册表 —— 照抄 zcode `core/src/runtime-task/registry.ts` 的语义
 * （扁平快照 / 六态终态 Set / 终态冻结 / notified CAS claim），去掉本设计不需要
 * 的部分（无 promise waiter 工具、无后台 tracker 的双通道兜底——扩展里 exit
 * 事件直达，轮询纯属浪费）。
 *
 * 三条不变量：
 * 1. **终态冻结**：第一次 settle 生效，之后只补缺失字段（`??` 链），绝不清值；
 * 2. **running → 任意终态**，没有终态之间的迁移（lost 只由 PF 侧裁决写入）；
 * 3. **claim 是 CAS**：claimNotify 成功者才有「通知权」，防双投。
 */

import { isTerminalStatus, type TaskSnapshot, type TerminalStatus, type TaskStatus } from "./types.ts";
import { processOwner } from "./owner.ts";

export interface CreateTaskInput {
	taskId: string;
	command: string;
	description?: string;
	cwd: string;
	shell: string;
	pid?: number;
	startedAt?: number;
	outputPath: string;
	/** 显式声明的总时长上限（见 TaskSnapshot.timeoutMs：缺省不记）。 */
	timeoutMs?: number;
}

export interface SettlePatch {
	status: TerminalStatus;
	endedAt?: number;
	durationMs?: number;
	exitCode?: number | null;
	signal?: string | null;
}

export interface TaskFilter {
	status?: TaskStatus | TaskStatus[];
	includeTerminal?: boolean;
	limit?: number;
}

export class TaskRegistry {
	#tasks = new Map<string, TaskSnapshot>();

	create(input: CreateTaskInput): TaskSnapshot {
		const snap: TaskSnapshot = {
			taskId: input.taskId,
			carrier: "shell",
			status: "running",
			command: input.command,
			description: input.description,
			cwd: input.cwd,
			shell: input.shell,
			timeoutMs: input.timeoutMs,
			pid: input.pid,
			startedAt: input.startedAt ?? Date.now(),
			outputPath: input.outputPath,
			owner: input.owner ?? processOwner(),
			outputBytes: 0,
			notified: false,
		};
		this.#tasks.set(snap.taskId, snap);
		return snap;
	}

	get(taskId: string): TaskSnapshot | undefined {
		return this.#tasks.get(taskId);
	}

	/** 倒序（最近开始在前），过滤后截断。 */
	all(filter: TaskFilter = {}): TaskSnapshot[] {
		const wanted = typeof filter.status === "string" ? [filter.status] : filter.status;
		let rows = [...this.#tasks.values()];
		if (filter.includeTerminal === false) rows = rows.filter((t) => !isTerminalStatus(t.status));
		if (wanted?.length) rows = rows.filter((t) => wanted.includes(t.status));
		rows.sort((a, b) => b.startedAt - a.startedAt);
		return filter.limit !== undefined ? rows.slice(0, Math.max(0, filter.limit)) : rows;
	}

	running(): TaskSnapshot[] {
		return this.all({ status: "running" });
	}

	runningCount(): number {
		let n = 0;
		for (const t of this.#tasks.values()) if (t.status === "running") n += 1;
		return n;
	}

	/** 终态冻结：已结算者原样返回（`changed=false`），不覆盖任何已写字段。 */
	settle(taskId: string, patch: SettlePatch): { snapshot: TaskSnapshot | undefined; changed: boolean } {
		const snap = this.#tasks.get(taskId);
		if (!snap) return { snapshot: undefined, changed: false };
		if (isTerminalStatus(snap.status)) return { snapshot: snap, changed: false };
		snap.status = patch.status;
		snap.endedAt ??= patch.endedAt;
		snap.durationMs ??= patch.durationMs;
		if (patch.exitCode !== undefined) snap.exitCode ??= patch.exitCode;
		if (patch.signal !== undefined) snap.signal ??= patch.signal;
		return { snapshot: snap, changed: true };
	}

	/** 运行中才更新字节数；终态后不再变（终态行里的 outputBytes 是结算快照）。 */
	touchOutput(taskId: string, bytes: number): TaskSnapshot | undefined {
		const snap = this.#tasks.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return snap;
		snap.outputBytes = Math.max(snap.outputBytes, bytes);
		return snap;
	}

	/** 到点自动延长（2026-12-13 软预估）：只抬硬顶 `capMs`，不动任何终态字段。
	 *  返回快照供唤醒文案读（已终态返回原样，旧 max 兼底不降）。 */
	extendTimeout(taskId: string, capMs: number): TaskSnapshot | undefined {
		const snap = this.#tasks.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return snap;
		snap.capMs = Math.max(snap.capMs ?? 0, capMs);
		return snap;
	}

	/** CAS：第一个拿到「通知权」的调用方返回 true，其余 false。 */
	claimNotify(taskId: string): boolean {
		const snap = this.#tasks.get(taskId);
		if (!snap || snap.notified) return false;
		snap.notified = true;
		return true;
	}

	/** 通知投递失败/被丢弃时归还通知权（PF 侧确认消费的 v1 简化位）。 */
	releaseNotify(taskId: string): void {
		const snap = this.#tasks.get(taskId);
		if (snap) snap.notified = false;
	}

	/** 台账重放用：按快照原样灌入（同 id 覆盖），不触发冻结逻辑。 */
	restore(snap: TaskSnapshot): void {
		this.#tasks.set(snap.taskId, { ...snap });
	}

	get size(): number {
		return this.#tasks.size;
	}

	clear(): void {
		this.#tasks.clear();
	}
}
