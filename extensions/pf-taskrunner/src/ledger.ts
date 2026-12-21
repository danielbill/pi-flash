/**
 * 台账 `tasks.jsonl`（095-1 §5）—— 会话旁路、append-only、一行一事件。
 *
 * 为什么是台账而不是只有内存：**台账即事件流**。PF 侧 watcher 挂这个文件，
 * 零新增 RPC 协议；扩展崩溃后重启也能靠重放恢复历史终态。
 *
 * 三条纪律：
 * 1. **结算顺序 registry 标终态 → append settled → claim → pi.sendMessage**，台账先行、通知可丢
 *    （反序会产生「模型知道完成、台账没有」的幽灵态）；
 * 2. `updated` 行双重节流（签名去重 + 最小间隔），台账恒 KB 级；
 * 3. settled 行超 cap 轮转，按任务分组搬运（不能只搬 settled 行——那样历史
 *    任务的 started 会先被丢掉，重放出来没有命令）。
 */

import { appendFileSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

import { SETTLED_ROTATE_CAP, UPDATED_MIN_INTERVAL_MS } from "./constants.ts";
import { isTerminalStatus, type TaskSnapshot, type TerminalStatus } from "./types.ts";

export type LedgerRow =
	| {
			ts: number;
			seq: number;
			type: "started";
			taskId: string;
			carrier: TaskCarrier;
			command: string;
			description?: string;
			cwd: string;
			shell: string;
			pid?: number;
			startedAt: number;
			outputPath: string;
			/** 归属的 pi 进程身份（owner.ts）：另一个 pi 进程重放到本行时据此判 lost。 */
			owner?: string;
			/** carrier = "subagent" 专属（决策 #22）：活性索引，不落 prompt 文本。 */
			childId?: string;
			childSessionFile?: string;
			label?: string;
			profile?: string;
			depth?: number;
			model?: string;
	  }
	| {
			ts: number;
			seq: number;
			type: "updated";
			taskId: string;
			outputBytes: number;
			outputTail?: string;
			truncated: boolean;
	  }
	| {
			ts: number;
			seq: number;
			type: "settled";
			taskId: string;
			status: TerminalStatus;
			exitCode?: number | null;
			signal?: string | null;
			durationMs?: number;
			outputBytes: number;
			/** carrier = "subagent" 专属：stopReason 直通（completed/aborted/error/max_turns）。 */
			stopReason?: string;
			/** 轮转剪掉 started 后的最小史实仍能分辨载体（缺省 = shell）。 */
			carrier?: TaskCarrier;
	  };

export interface TaskLedgerOptions {
	/** 测试注入时钟。 */
	now?: () => number;
	/** settled 行轮转阈值。 */
	cap?: number;
	/** 最小 updated 间隔。 */
	minUpdatedIntervalMs?: number;
	/** updated 行携带的尾巴字符数（不落文件路径，只留可读线索）。 */
	tailChars?: number;
}

function parseRows(text: string): LedgerRow[] {
	const rows: LedgerRow[] = [];
	for (const line of text.split(/\r?\n/)) {
		const trimmed = line.trim();
		if (!trimmed) continue;
		try {
			const row = JSON.parse(trimmed) as LedgerRow;
			if (row && typeof row === "object" && typeof row.taskId === "string" && typeof row.seq === "number") {
				rows.push(row);
			}
		} catch {
			// 半行（崩溃时写了半条 JSON）直接跳过：台账是尽力而为的事件流，
			// 不能因为一行坏数据让整个会话的账本失效。
		}
	}
	return rows;
}

export class TaskLedger {
	readonly file: string;
	#now: () => number;
	#cap: number;
	#minInterval: number;
	#tailChars: number;
	#seq = 0;
	#loaded = false;
	#settledRows = 0;
	#lastUpdatedAt = new Map<string, number>();
	#lastUpdatedSig = new Map<string, string>();
	#dirReady = false;

	constructor(file: string, options: TaskLedgerOptions = {}) {
		this.file = file;
		this.#now = options.now ?? Date.now;
		this.#cap = options.cap ?? SETTLED_ROTATE_CAP;
		this.#minInterval = options.minUpdatedIntervalMs ?? UPDATED_MIN_INTERVAL_MS;
		this.#tailChars = options.tailChars ?? 160;
	}

	/** 扫描已有台账（seq 续号 + settled 计数），幂等。 */
	load(): this {
		if (this.#loaded) return this;
		this.#loaded = true;
		if (!existsSync(this.file)) return this;
		const rows = parseRows(readFileSync(this.file, "utf8"));
		for (const row of rows) {
			this.#seq = Math.max(this.#seq, row.seq);
			if (row.type === "settled") this.#settledRows += 1;
		}
		return this;
	}

	/**
	 * 通用 append（决策 #22）：pf-subagents 作为同包写手经此落子代理行，不碰
	 * 节流/轮转/重放内部。载体行必须自带 carrier:"subagent"；seq 由本类续号。
	 */
	appendRaw(row: Omit<LedgerRow, "ts" | "seq">): void {
		this.load();
		this.#write({ ...row, ts: this.#now(), seq: ++this.#seq } as LedgerRow);
		if (row.type === "settled") this.#settledRows += 1;
	}

	appendStarted(snap: TaskSnapshot): void {
		this.load();
		this.#write({
			ts: this.#now(),
			seq: ++this.#seq,
			type: "started",
			taskId: snap.taskId,
			carrier: snap.carrier,
			command: snap.command,
			description: snap.description,
			cwd: snap.cwd,
			shell: snap.shell,
			pid: snap.pid,
			startedAt: snap.startedAt,
			outputPath: snap.outputPath,
			owner: snap.owner,
		});
	}

	/** 返回是否真的落盘（节流挡住 = false）。 */
	appendUpdated(snap: TaskSnapshot, options: { force?: boolean; tail?: string; truncated?: boolean } = {}): boolean {
		if (isTerminalStatus(snap.status)) return false;
		this.load();
		const now = this.#now();
		const sig = `${snap.pid ?? 0}:${snap.outputBytes}`;
		const last = this.#lastUpdatedAt.get(snap.taskId);
		if (!options.force) {
			if (this.#lastUpdatedSig.get(snap.taskId) === sig) return false;
			if (last !== undefined && now - last < this.#minInterval) return false;
		}
		this.#lastUpdatedAt.set(snap.taskId, now);
		this.#lastUpdatedSig.set(snap.taskId, sig);
		const tail = options.tail ? options.tail.slice(-this.#tailChars) : undefined;
		this.#write({
			ts: now,
			seq: ++this.#seq,
			type: "updated",
			taskId: snap.taskId,
			outputBytes: snap.outputBytes,
			outputTail: tail || undefined,
			truncated: options.truncated ?? false,
		});
		return true;
	}

	appendSettled(snap: TaskSnapshot): void {
		if (!isTerminalStatus(snap.status)) {
			throw new Error(`appendSettled requires terminal status, got ${snap.status}`);
		}
		this.load();
		this.#write({
			ts: this.#now(),
			seq: ++this.#seq,
			type: "settled",
			taskId: snap.taskId,
			status: snap.status,
			exitCode: snap.exitCode,
			signal: snap.signal,
			durationMs: snap.durationMs,
			outputBytes: snap.outputBytes,
		});
		this.#settledRows += 1;
		this.#lastUpdatedAt.delete(snap.taskId);
		this.#lastUpdatedSig.delete(snap.taskId);
		if (this.#settledRows > this.#cap) this.rotate();
	}

	/** 全量重放 → 快照列表（started 建、updated 补、settled 收口）。 */
	replay(): TaskSnapshot[] {
		this.load();
		if (!existsSync(this.file)) return [];
		const out = new Map<string, TaskSnapshot>();
		for (const row of parseRows(readFileSync(this.file, "utf8"))) {
			const existing = out.get(row.taskId);
			if (row.type === "started") {
				out.set(row.taskId, {
					taskId: row.taskId,
					carrier: row.carrier ?? "shell",
					status: "running",
					command: row.command,
					description: row.description,
					cwd: row.cwd,
					shell: row.shell,
					pid: row.pid,
					startedAt: row.startedAt,
					outputPath: row.outputPath,
					owner: row.owner,
					outputBytes: 0,
					notified: false,
				});
				continue;
			}
			if (!existing) {
				// 轮转把 started 剪掉的旧终态：留一条最小史实（无命令名），
				// 比丢掉整条历史强；PF 侧读台账只当投影用。
				if (row.type === "settled") {
					out.set(row.taskId, {
						taskId: row.taskId,
						carrier: row.carrier ?? "shell",
						status: row.status,
						command: "",
						cwd: "",
						shell: "",
						startedAt: row.ts,
						outputPath: "",
						outputBytes: row.outputBytes,
						notified: false,
						exitCode: row.exitCode,
						signal: row.signal,
						durationMs: row.durationMs,
						endedAt: row.ts,
					});
				}
				continue;
			}
			if (row.type === "updated") {
				if (!isTerminalStatus(existing.status)) existing.outputBytes = Math.max(existing.outputBytes, row.outputBytes);
				continue;
			}
			existing.status = row.status;
			existing.exitCode = row.exitCode;
			existing.signal = row.signal;
			existing.durationMs = row.durationMs;
			existing.endedAt = row.ts;
			existing.outputBytes = Math.max(existing.outputBytes, row.outputBytes);
		}
		return [...out.values()];
	}

	/**
	 * 轮转：按任务分组裁剪，只丢最老的**已结算任务组**（它们的 started/updated
	 * 一起走），未终态任务与最近 cap 组原样保留。
	 */
	rotate(): void {
		if (!existsSync(this.file)) return;
		const rows = parseRows(readFileSync(this.file, "utf8"));
		const byTask = new Map<string, LedgerRow[]>();
		for (const row of rows) {
			const list = byTask.get(row.taskId);
			if (list) list.push(row);
			else byTask.set(row.taskId, [row]);
		}
		const settledGroups = new Map<string, number>();
		for (const [taskId, list] of byTask) {
			const first = list[0]?.ts ?? 0;
			if (list.some((r) => r.type === "settled")) settledGroups.set(taskId, first);
		}
		const keep = new Set<string>();
		const ordered = [...settledGroups.entries()].sort((a, b) => a[1] - b[1]);
		for (const [taskId] of ordered.slice(-this.#cap)) keep.add(taskId);
		const kept: LedgerRow[] = [];
		for (const row of rows) {
			const group = byTask.get(row.taskId) ?? [];
			const isSettledGroup = group.some((r) => r.type === "settled");
			if (!isSettledGroup || keep.has(row.taskId)) kept.push(row);
		}
		const tmp = `${this.file}.rotate-${process.pid}`;
		writeFileSync(tmp, kept.map((r) => JSON.stringify(r)).join("\n") + (kept.length ? "\n" : ""), "utf8");
		// Windows：目标文件常被 Defender/索引器短暂占用，rename 会抛 EPERM/EACCES/
		// EBUSY——重试几次，别为一次瞬时占用把轮转整场搞挂（真机测试踩过）。
		renameWithRetry(tmp, this.file);
		this.#settledRows = kept.filter((r) => r.type === "settled").length;
	}

	#write(row: LedgerRow): void {
		if (!this.#dirReady) {
			mkdirSync(dirname(this.file), { recursive: true });
			this.#dirReady = true;
		}
		appendFileSync(this.file, JSON.stringify(row) + "\n", "utf8");
	}
}

/**
 * Windows 上 rename 会因文件被 Defender/索引器/编辑器短暂占用抛 EPERM/EACCES/EBUSY。
 * 台账轮转是「写到临时文件再原子替换」，一次瞬时占用不该让整轮失败：退避重试几次。
 */
function renameWithRetry(from: string, to: string, attempts = 5): void {
	for (let i = 0; ; i++) {
		try {
			renameSync(from, to);
			return;
		} catch (error) {
			const code = (error as NodeJS.ErrnoException).code;
			const transient = code === "EPERM" || code === "EACCES" || code === "EBUSY";
			if (!transient || i >= attempts - 1) throw error;
			Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20 * (i + 1));
		}
	}
}
