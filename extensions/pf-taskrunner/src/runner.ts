/**
 * TaskRunner —— 把 registry / ledger / shell 生命周期粘成一个可测对象。
 *
 * index.ts 只做 pi 接口适配（registerTool + 会话钩子），业务全在这里，单测
 * 直接 new TaskRunner() 就能跑真进程（不 mock spawn）。
 *
 * **通知归 pi**：结算后先写台账 + claim，再由 `index.ts` 注入的 `onSettled`
 * 发一条 pi 原生 custom message（`triggerTurn`/`steer`，同 subagent 渠道）。
 * 台账仍是视图/恢复的事实源；扩展不直接碰 PF（095-1 §3）。
 */

import { mkdirSync } from "node:fs";
import { dirname } from "node:path";
import { randomUUID } from "node:crypto";
import type { ChildProcess } from "node:child_process";

import { monotonicMs, spawnShell, terminateTree } from "./bash.ts";
import { STALL_NOTIFY_BACKOFF, STALL_NOTIFY_MS, UPDATED_MIN_INTERVAL_MS } from "./constants.ts";
import { TaskLedger } from "./ledger.ts";
import { outputBytes, readTail } from "./output.ts";
import { ledgerPathForSession, outputPathForTask } from "./paths.ts";
import { TaskRegistry, type TaskFilter } from "./registry.ts";
import { resolveShell } from "./shell.ts";
import { evalStall, initStall, type StallOptions, type StallState } from "./stall.ts";
import { isTerminalStatus, type TaskSnapshot, type TerminalStatus } from "./types.ts";

export interface StartOptions {
	command: string;
	description?: string;
	cwd: string;
	sessionFile?: string;
	timeoutMs?: number;
	/** 测试注入 shell（默认按 pi 口径解析）。 */
	shell?: string;
}

type Intent = "stop" | "timeout";

/** Stall 看门狗发出的 advisory（6bxp/ctkv/1ut0 兜底信号；语义见 stall.ts）。 */
export interface StallNotice {
	taskId: string;
	command: string;
	description?: string;
	outputPath: string;
	/** 距上次字节增长的静默时长。 */
	stalledMs: number;
	/** 任务启动至今的总时长。 */
	elapsedMs: number;
	/** fire 时刻的累计输出字节（0 = 从未产出，文案分流用）。 */
	outputBytes: number;
	/** 第几条 stall 通知（0 起）。 */
	notifies: number;
}

export class TaskRunner {
	readonly registry = new TaskRegistry();
	#ledger: TaskLedger | null = null;
	#sessionFile: string | null = null;
	#children = new Map<string, ChildProcess>();
	#startedMono = new Map<string, number>();
	#intents = new Map<string, Intent>();
	#tickers = new Map<string, NodeJS.Timeout>();
	#timeouts = new Map<string, NodeJS.Timeout>();
	#stalls = new Map<string, StallState>();
	#onSettled?: (snap: TaskSnapshot) => void;
	#onStall?: (notice: StallNotice) => void;
	#stallOpts: StallOptions;

	/** 测试注入（构造期禁副作用：pi 扩展顶层不能写盘）。 */
	constructor(
		options: {
			ledger?: TaskLedger;
			onSettled?: (snap: TaskSnapshot) => void;
			onStall?: (notice: StallNotice) => void;
			/** Stall 窗口（默认 STALL_NOTIFY_MS；测试注入小值）。 */
			stallMs?: number;
			/** Stall 退避倍数（默认 STALL_NOTIFY_BACKOFF）。 */
			stallBackoff?: number;
		} = {},
	) {
		this.#ledger = options.ledger ?? null;
		this.#onSettled = options.onSettled;
		this.#onStall = options.onStall;
		this.#stallOpts = { thresholdMs: options.stallMs, backoff: options.stallBackoff };
	}

	get sessionFile(): string | null {
		return this.#sessionFile;
	}

	get ledger(): TaskLedger | null {
		return this.#ledger;
	}

	get ledgerPath(): string | null {
		return this.#ledger?.file ?? null;
	}

	/**
	 * 绑定会话（幂等）：打开台账 + 重放历史。
	 *
	 * 重放只填 registry 当投影，**不重建通知链**——上一轮已经通知过的任务不该在
	 * 新进程里再叫一次（台账先行、通知可丢，095-1 §5）。
	 */
	ensureSession(sessionFile: string | undefined): void {
		if (!sessionFile || this.#sessionFile === sessionFile) return;
		this.#sessionFile = sessionFile;
		if (!this.#ledger) this.#ledger = new TaskLedger(ledgerPathForSession(sessionFile));
		this.#ledger.load();
		for (const snap of this.#ledger.replay()) {
			// carrier 过滤（决策 #22）：同一张流水上还有子代理行（taskId = sub:*），
			// 它们归 pf-subagents 记账，不进 shell registry ——否则模型 query_tasks
			// 会看到一堆空命令幽灵任务。
			if (snap.carrier !== "shell") continue;
			// 重放出来的 running 是「上一进程留下的待裁决」：保持 running，等 PF 探活
			// 判 lost。扩展自己不判——它没有可信的 pid 存活视图。
			this.registry.restore(snap);
		}
	}

	start(options: StartOptions): TaskSnapshot {
		this.ensureSession(options.sessionFile);
		if (!this.#sessionFile) {
			throw new Error("task ledger unavailable: no pi session file yet");
		}
		const command = options.command.trim();
		if (!command) throw new Error("command is required");
		const taskId = `task_${randomUUID()}`;
		const outputPath = outputPathForTask(this.#sessionFile, taskId);
		mkdirSync(dirname(outputPath), { recursive: true });
		const shell = options.shell ?? resolveShell();
		const handle = spawnShell(command, { cwd: options.cwd, outputPath, shell });
		const snap = this.registry.create({
			taskId,
			command,
			description: options.description,
			cwd: options.cwd,
			shell,
			pid: handle.pid,
			outputPath,
		});
		this.#children.set(taskId, handle.child);
		this.#startedMono.set(taskId, monotonicMs());
		this.#ledger?.appendStarted(snap);

		handle.child.on("exit", (code, signal) => this.#onExit(taskId, code, signal));
		handle.child.on("error", () => this.#finish(taskId, "failed", { exitCode: null, signal: null }));

		const ticker = setInterval(() => this.#tick(taskId), UPDATED_MIN_INTERVAL_MS);
		ticker.unref?.();
		this.#tickers.set(taskId, ticker);
		// Stall 看门狗状态：从启动时刻起算第一扇窗（重放恢复的 running 不建——
		// 它们的 ticker 随旧进程死了，本进程没有可驱动的 tick；PF 探活管裁决）。
		this.#stalls.set(taskId, initStall(0, monotonicMs(), this.#stallOpts));

		const timeoutMs = options.timeoutMs;
		if (timeoutMs !== undefined && timeoutMs > 0) {
			const timer = setTimeout(() => {
				this.#intents.set(taskId, "timeout");
				this.#finish(taskId, "killed", { exitCode: null, signal: "SIGKILL" });
				terminateTree(snap.pid ?? 0);
			}, timeoutMs);
			timer.unref?.();
			this.#timeouts.set(taskId, timer);
		}
		return snap;
	}

	/** 运行中每 2s 落一条 updated（签名去重 + 最小间隔由 ledger 管）；同 tick 喂 stall 看门狗。 */
	#tick(taskId: string): void {
		const snap = this.registry.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return;
		this.registry.touchOutput(taskId, outputBytes(snap.outputPath));
		const tail = this.#tailSnippet(snap.outputPath);
		this.#ledger?.appendUpdated(snap, { tail, truncated: snap.outputBytes > 0 });
		const stall = this.#stalls.get(taskId);
		if (!stall) return;
		const now = monotonicMs();
		const decision = evalStall(stall, snap.outputBytes, now, this.#stallOpts);
		this.#stalls.set(taskId, decision.next);
		if (!decision.fire) return;
		const started = this.#startedMono.get(taskId);
		try {
			this.#onStall?.({
				taskId,
				command: snap.command,
				description: snap.description,
				outputPath: snap.outputPath,
				stalledMs: decision.stalledMs,
				elapsedMs: started === undefined ? decision.stalledMs : Math.max(0, now - started),
				outputBytes: snap.outputBytes,
				notifies: decision.next.notifies - 1,
			});
		} catch {
			// 通知尽力而为：看门狗失败不碰任务本体
		}
	}

	#tailSnippet(path: string): string | undefined {
		try {
			const read = readTail(path, 4096);
			return read.text ? read.text.slice(-160) : undefined;
		} catch {
			return undefined;
		}
	}

	#onExit(taskId: string, code: number | null, signal: NodeJS.Signals | null): void {
		const intent = this.#intents.get(taskId);
		let status: TerminalStatus;
		if (intent === "stop") status = "stopped";
		else if (intent === "timeout") status = "killed";
		else if (signal) status = "killed";
		else status = code === 0 ? "completed" : "failed";
		this.#finish(taskId, status, { exitCode: code, signal });
	}

	/** 结算一次：registry 冻结 → 台账 → claim → 清定时器。终态已存在则整体 no-op。 */
	#finish(
		taskId: string,
		status: TerminalStatus,
		extra: { exitCode?: number | null; signal?: string | null } = {},
	): void {
		const snap = this.registry.get(taskId);
		if (!snap) return;
		const bytes = outputBytes(snap.outputPath);
		if (!isTerminalStatus(snap.status)) this.registry.touchOutput(taskId, bytes);
		const started = this.#startedMono.get(taskId);
		const durationMs = started === undefined ? undefined : Math.max(0, Math.round(monotonicMs() - started));
		const { snapshot, changed } = this.registry.settle(taskId, {
			status,
			endedAt: Date.now(),
			durationMs,
			exitCode: extra.exitCode,
			signal: extra.signal,
		});
		if (!changed || !snapshot) return;
		this.#clearTimers(taskId);
		this.#ledger?.appendSettled(snapshot);
		const claimed = this.registry.claimNotify(taskId);
		this.#children.delete(taskId);
		if (claimed) {
			try {
				this.#onSettled?.(snapshot);
			} catch {
				// 通知尽力而为：台账已落，面板仍能看到终态。
			}
		}
	}

	#clearTimers(taskId: string): void {
		const ticker = this.#tickers.get(taskId);
		if (ticker) clearInterval(ticker);
		const timeout = this.#timeouts.get(taskId);
		if (timeout) clearTimeout(timeout);
		this.#tickers.delete(taskId);
		this.#timeouts.delete(taskId);
		// 终态后看门狗退役：迟到的 exit/error 不该再触发 advisory。
		this.#stalls.delete(taskId);
	}

	query(filter: TaskFilter = {}): TaskSnapshot[] {
		return this.registry.all(filter);
	}

	get(taskId: string): TaskSnapshot | undefined {
		return this.registry.get(taskId);
	}

	/** 先标终态再 abort（CAS 防 race：自然 exit 先到则本次 stop 变 no-op）。 */
	stop(taskId: string): TaskSnapshot {
		const snap = this.registry.get(taskId);
		if (!snap) throw new Error(`unknown taskId: ${taskId}`);
		if (isTerminalStatus(snap.status)) return snap;
		this.#intents.set(taskId, "stop");
		this.#finish(taskId, "stopped", { exitCode: null, signal: null });
		terminateTree(snap.pid ?? 0);
		return this.registry.get(taskId) ?? snap;
	}

	/** 退出全杀（095-1 §7 正常退出档）；返回结算数量。崩溃路径不覆盖。 */
	stopAll(): number {
		let n = 0;
		for (const snap of this.registry.all({ includeTerminal: false })) {
			try {
				this.stop(snap.taskId);
				n += 1;
			} catch {
				/* 单个失败不阻塞其余收尾 */
			}
		}
		return n;
	}

	/** 供测试/诊断：当前跟踪的子进程数。 */
	get childCount(): number {
		return this.#children.size;
	}
}