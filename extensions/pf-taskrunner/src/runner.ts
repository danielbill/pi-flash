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
import { randomInt } from "node:crypto";
import type { ChildProcess } from "node:child_process";

import { monotonicMs, spawnShell, terminateTree } from "./bash.ts";
import { EXTENSION_GRACE_MS, UPDATED_MIN_INTERVAL_MS } from "./constants.ts";
import { TaskLedger } from "./ledger.ts";
import { processOwner } from "./owner.ts";
import { outputBytes, readTail } from "./output.ts";
import { ledgerPathForSession, outputPathForTask } from "./paths.ts";
import { TaskRegistry, type TaskFilter } from "./registry.ts";
import { resolveShell } from "./shell.ts";
import { isTerminalStatus, type TaskSnapshot, type TerminalStatus } from "./types.ts";

/** taskId 随机段字母表：6 位 base36（36⁶≈21.8 亿，同秒碰撞可忽略）。 */
const ID_ALPHABET = "0123456789abcdefghijklmnopqrstuvwxyz";

/** 本地时间戳段：yymmddhhmmss——agent/人眼零换算直读（无时区歧义），字典序=时间序。 */
function localStamp(d: Date): string {
	const p = (n: number) => String(n).padStart(2, "0");
	return `${p(d.getFullYear() % 100)}${p(d.getMonth() + 1)}${p(d.getDate())}${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}

/**
 * taskId：`task-<6 位 base36 随机>-<本地 yymmddhhmmss>`（2026-12 起替代旧 UUID 全长式）。
 * 时间戳段与 registry.startedAt 同源（Date.now()），模型见 id 即知开始时刻；
 * 随机段扛同秒并发，文件名/台账/日志全程安全。旧格式仅存量台账重放，不再新造。
 */
function newTaskId(): string {
	let rand = "";
	for (let i = 0; i < 6; i++) rand += ID_ALPHABET[randomInt(36)];
	return `task-${rand}-${localStamp(new Date())}`;
}

export interface StartOptions {
	command: string;
	description?: string;
	cwd: string;
	sessionFile?: string;
	timeoutMs?: number;
	/** 测试注入 shell（默认按 pi 口径解析）。 */
	shell?: string;
	/** 缺省 true。前台 bash 接管（bash-override）传 false：预算内已把结果内联
	 *  交给模型，结算时再发唤醒消息等于每条快命令多烧一个 turn；超预算时调用方
	 *  先 `arm(taskId)` 再返回，后续结算照常唤醒。 */
	notifyOnSettle?: boolean;
	/** 缺省 false（立即入账）。前台 bash 接管传 true：转后台之前不写台账、
	 *  不出现在任务面板（结算后就地删除输出文件），只有真转后台了才入账。 */
	hidden?: boolean;
}

type Intent = "stop" | "timeout";

export class TaskRunner {
	readonly registry = new TaskRegistry();
	#ledger: TaskLedger | null = null;
	#sessionFile: string | null = null;
	#children = new Map<string, ChildProcess>();
	#startedMono = new Map<string, number>();
	#intents = new Map<string, Intent>();
	#tickers = new Map<string, NodeJS.Timeout>();
	#timeouts = new Map<string, NodeJS.Timeout>();
	/** 静默集：前台接管的 running 任务，结算时不发唤醒消息。 */
	#silent = new Set<string>();
	/** 前台接管、尚未转后台的任务：不写台账、不进任务面板（真机：每条 grep 都
	 *  挂一个「foreground bash 已完成」卡片，面板被洗掉）。`arm()` 时才补写
	 *  started 行从此入账。 */
	#hidden = new Set<string>();
	#waiters = new Map<string, Array<(snap: TaskSnapshot) => void>>();
	#onSettled?: (snap: TaskSnapshot) => void;
	#onStarted?: (snap: TaskSnapshot) => void;
	/** 预估到点、已自动延长一次时回调（唤醒一次；095-2 决策 #21）。 */
	#onExtended?: (snap: TaskSnapshot) => void;
	#defaultTimeoutMs: number | null;
	/** 软预估到点的防抖宽限（生产 EXTENSION_GRACE_MS，测试注入 0）。 */
	#extensionGraceMs: number;
	#owner: string;

	/** 测试注入（构造期禁副作用：pi 扩展顶层不能写盘）。 */
	constructor(
		options: {
			ledger?: TaskLedger;
			onSettled?: (snap: TaskSnapshot) => void;
			/** 任务派发后回调（095-2 决策 #16：变化点主动注入快照——轮首求值
			 * 看不到轮内变化，短任务全程无求值点）。 */
			onStarted?: (snap: TaskSnapshot) => void;
			/** 预估到点自动延长后回调（唤醒一次；模型自行决定 stop 还是继续等）。 */
			onExtended?: (snap: TaskSnapshot) => void;
			/** 未传 timeoutMs 时的默认总时长（生产传 DEFAULT_TASK_TIMEOUT_MS；测试注入小值）。 */
			defaultTimeoutMs?: number;
			/** 软预估到点的防抖宽限 ms（缺省 EXTENSION_GRACE_MS = 3s；测试注入 0）。
			 *  宽限内 exit → 正常完成结算，不发延长唤醒；宽限结束仍活着才延长。 */
			extensionGraceMs?: number;
			/** 本进程身份（缺省 processOwner()）。仅测试注入：同进程内模拟「另一个 pi 进程」。 */
			owner?: string;
		} = {},
	) {
		this.#ledger = options.ledger ?? null;
		this.#onSettled = options.onSettled;
		this.#onStarted = options.onStarted;
		this.#onExtended = options.onExtended;
		this.#defaultTimeoutMs = options.defaultTimeoutMs ?? null;
		this.#extensionGraceMs = options.extensionGraceMs ?? EXTENSION_GRACE_MS;
		this.#owner = options.owner ?? processOwner();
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
		const self = this.#owner;
		for (const snap of this.#ledger.replay()) {
			// carrier 过滤（决策 #22）：同一张流水上还有子代理行（taskId = sub:*），
			// 它们归 pf-subagents 记账，不进 shell registry ——否则模型 bash_bg_task
			// 会看到一堆空命令幽灵任务。
			if (snap.carrier !== "shell") continue;
			// 归属裁决（2026-12-21 会话 01a296d4）：running 行带 owner 且不是本进程 →
			// 直接 lost。真机：两个 PF 实例同开一个会话，B 侧 restore 了 A 侧 spawn 的
			// 任务，exit 只送到 A；B 那份副本永远 running，轮首快照把 1789s 的死任务
			// 列给模型，模型去读输出撞闸 terminate 后再无人唤醒（用户手打「继续」）。
			// 不探活 pid：Windows 取进程创建时刻要走 PowerShell（~1s/行），而且 pid
			// 复用挡不住；owner 身份是零成本的事实。无 owner 的旧行保持 running
			// 交给 PF 探活（向后兼容）。
			if (snap.status === "running" && snap.owner !== undefined && snap.owner !== self) {
				snap.status = "lost";
				snap.endedAt = Date.now();
				this.#ledger?.appendSettled(snap);
			}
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
		const taskId = newTaskId();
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
			// 只记显式声明（缺省走默认锅盖）：结算文案只对「撞上自己设的上限」点明。
			timeoutMs: options.timeoutMs,
			owner: this.#owner,
		});
		this.#children.set(taskId, handle.child);
		this.#startedMono.set(taskId, monotonicMs());
		if (options.notifyOnSettle === false) this.#silent.add(taskId);
		if (options.hidden) this.#hidden.add(taskId);
		else this.#ledger?.appendStarted(snap);
		// 变化点注入（0→N）：与 onSettled 对称。hidden（前台接管未转后台）
		// 不算可见变化——arm() 转后台那刻才入面板/入模型视野。
		if (!options.hidden) {
			try {
				this.#onStarted?.(snap);
			} catch {
				// 注入尽力而为：快照下轮轮首兑底
			}
		}

		handle.child.on("exit", (code, signal) => this.#onExit(taskId, code, signal));
		handle.child.on("error", () => this.#finish(taskId, "failed", { exitCode: null, signal: null }));

		const ticker = setInterval(() => this.#tick(taskId), UPDATED_MIN_INTERVAL_MS);
		ticker.unref?.();
		this.#tickers.set(taskId, ticker);

		// 软预估（2026-12-13）：声明值 = 预估，到点只代表「模型估低了」，不是判死。
		// 硬顶 = max(默认锅盖, 声明值)：声明 900s 不会被延成 600s（只延不缩）；
		// 声明 >= 锅盖时 hard == soft，等于不延长（到点直接杀）。
		const softMs = options.timeoutMs ?? this.#defaultTimeoutMs ?? undefined;
		if (softMs !== undefined && softMs > 0) {
			const hardMs = Math.max(softMs, this.#defaultTimeoutMs ?? 0);
			this.#armTimeout(taskId, softMs, hardMs);
		}
		return snap;
	}

	/** 第一段计时：预估到点 → 延长一次（可延）或直接杀（hard == soft）。 */
	#armTimeout(taskId: string, softMs: number, hardMs: number): void {
		const timer = setTimeout(() => this.#onSoftExpiry(taskId, softMs, hardMs), softMs);
		timer.unref?.();
		this.#timeouts.set(taskId, timer);
	}

	/** 预估到点：先过防抖宽限（EXTENSION_GRACE_MS），仍活着才一次性延长到硬顶
	 *  + 唤醒一次（095-2 决策 #21）。
	 *  宽限的理由（2026-12-13 拍板）：退出开销（定时器精度 + 进程退出 + 事件
	 *  传递）是常数级 ~1s，任务几乎总在预估过期后零点几秒才结算——不加宽限的
	 *  话延长唤醒几乎每条短任务都是纯噪音。宽限 timer 放 `#timeouts`：宽限内
	 *  exit → `#finish` → `#clearTimers` 自动清掉，走正常完成结算，无延长唤醒。
	 *  延长点正是唯一的决策点——不叫醒的话，“挂死发现”要待到硬顶才发生，
	 *  而这段时间模型自己没有回合去 stop。 */
	#onSoftExpiry(taskId: string, softMs: number, hardMs: number): void {
		const snap = this.registry.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return;
		if (!(hardMs > softMs)) {
			// 硬杀路径不宽限：「到点必须死」语义不变（防抖只属于延长路径）。
			this.#killOnTimeout(taskId);
			return;
		}
		const graceMs = Math.max(0, this.#extensionGraceMs);
		const timer = setTimeout(() => this.#extendAfterGrace(taskId, softMs, hardMs), graceMs);
		timer.unref?.();
		this.#timeouts.set(taskId, timer);
	}

	/** 宽限到点仍活着：真延长。防抖已过，这里的延长/唤醒是不可撤的。 */
	#extendAfterGrace(taskId: string, softMs: number, hardMs: number): void {
		const snap = this.registry.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return;
		const extended = this.registry.extendTimeout(taskId, hardMs);
		// 宽限也消耗预算：剩余 = 硬顶 − 软预估 − 宽限。为 0 时立即杀（预估烂到
		// 连宽限都不够），与旧行为「第二次到点直接杀」衔接。
		const timer = setTimeout(
			() => this.#killOnTimeout(taskId),
			Math.max(0, hardMs - softMs - this.#extensionGraceMs),
		);
		timer.unref?.();
		this.#timeouts.set(taskId, timer);
		// 延长通知只发一次（#onSoftExpiry 只可能进一次）：不循环延长，否则等于没上限。
		try {
			this.#onExtended?.((extended ?? snap) as TaskSnapshot);
		} catch {
			// 通知尽力而为：硬顶杀时的结算通知仍会到
		}
	}

	/** 硬顶到点：结算为 killed 再杀进程（先结算一步不漏，同旧行为）。 */
	#killOnTimeout(taskId: string): void {
		const snap = this.registry.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return;
		this.#intents.set(taskId, "timeout");
		this.#finish(taskId, "killed", { exitCode: null, signal: "SIGKILL" });
		terminateTree(snap.pid ?? 0);
	}

	/** 运行中每 2s 落一条 updated（签名去重 + 最小间隔由 ledger 管）。 */
	#tick(taskId: string): void {
		const snap = this.registry.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return;
		this.registry.touchOutput(taskId, outputBytes(snap.outputPath));
		if (this.#hidden.has(taskId)) return;
		const tail = this.#tailSnippet(snap.outputPath);
		this.#ledger?.appendUpdated(snap, { tail, truncated: snap.outputBytes > 0 });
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
		// hidden（前台接管且未转后台）：不落 settled 行（压根没写 started）。输出
		// 文件不在这里删——调用方还要 pump 最后一段增量，删文件交给它。
		if (!this.#hidden.delete(taskId)) this.#ledger?.appendSettled(snapshot);
		this.#children.delete(taskId);
		this.#resolveWaiters(taskId, snapshot);
		// 前台接管在预算内已把结果内联交付，不再发唤醒消息（否则每条快命令
		// 都会额外触发一个 turn）；超预算时调用方已 `arm()` 摘除静默位。
		if (this.#silent.delete(taskId)) return;
		const claimed = this.registry.claimNotify(taskId);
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
	}

	query(filter: TaskFilter = {}): TaskSnapshot[] {
		return this.registry.all(filter);
	}

	/** 单任务结算等待（前台 bash 接管用）。已终态立即 resolve。 */
	wait(taskId: string): Promise<TaskSnapshot> {
		const snap = this.registry.get(taskId);
		if (!snap) return Promise.reject(new Error(`unknown taskId: ${taskId}`));
		if (isTerminalStatus(snap.status)) return Promise.resolve(snap);
		return new Promise((resolve) => {
			const list = this.#waiters.get(taskId) ?? [];
			list.push(resolve);
			this.#waiters.set(taskId, list);
		});
	}

	/** 前台预算耗尽→转后台：摘掉静默位，后续结算照常唤醒模型。
	 *  返回 false = 已在终态（调用方应按「正常完成」交付，而非转后台）。 */
	arm(taskId: string): boolean {
		this.#silent.delete(taskId);
		const snap = this.registry.get(taskId);
		if (!snap || isTerminalStatus(snap.status)) return false;
		// 首次转后台才入账：started 行用原 startedAt，面板里能看到真实开始时间。
		if (this.#hidden.delete(taskId)) {
			this.#ledger?.appendStarted(snap);
			// 转后台 = 0→1 可见变化点：同 onStarted 注入快照（095-2 决策 #16）
			try {
				this.#onStarted?.(snap);
			} catch {
				// 注入尽力而为：快照下轮轮首兑底
			}
		}
		return true;
	}

	#resolveWaiters(taskId: string, snapshot: TaskSnapshot): void {
		const list = this.#waiters.get(taskId);
		if (!list) return;
		this.#waiters.delete(taskId);
		for (const resolve of list) {
			try {
				resolve(snapshot);
			} catch {
				/* 单个 waiter 失败不阻塞其余 */
			}
		}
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