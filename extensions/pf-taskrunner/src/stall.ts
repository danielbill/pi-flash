/**
 * Stall 看门狗（纯逻辑，零 I/O；runner 的 #tick 每 2s 喂一次）。
 *
 * pi-flash-6bxp / ctkv / 1ut0 一鱼三吃的那个实现：run_async 的结算由 child
 * exit 事件驱动，命令永不退出（管道里 grep 等 EOF、测试 exe 孤儿占管道）且
 * timeoutMs 未武装时任务会无限 running——这是事故里唯一没有信号的状态。
 * 看门狗补的就是这个信号：**outputBytes 持续 N 分钟零增长 → 注入一条 advisory**
 * （走 onSettled 同款三件套渠道，见 index.ts notifyStall），让「编译中 / 块缓冲 /
 * 真挂死」三种无法区分的静止至少变成「可感知、可裁决」。
 *
 * 语义边界（写给未来的自己）：
 * - fire **不代表挂死**：静默编译、管道块缓冲（grep/tail/sort）长这个样子，
 *   文案必须传达「informational」，引导结束回合继续等或一次核验后 stop_task，
 *   严禁把模型推向 echo 空转（1ut0 的病根）。
 * - 任何字节增长即重置（notifies 归零、窗口重开）：持续产出的任务永不打扰。
 * - 通知指数退避封顶：防「挂死一小时 = 12 条同文广告」。
 * - 纯函数不读时钟，`nowMono` 由调用方传（单调钟）——时间行为全部单测钉死。
 */

import { STALL_BACKOFF_CAP_EXP, STALL_NOTIFY_BACKOFF, STALL_NOTIFY_MS } from "./constants.ts";

export interface StallOptions {
	/** 零增长判 stall 的窗口（默认 STALL_NOTIFY_MS；测试注入小值）。 */
	thresholdMs?: number;
	/** 通知间隔退避倍数（默认 STALL_NOTIFY_BACKOFF）。 */
	backoff?: number;
}

export interface StallState {
	/** 最近一次字节增长的单调时刻。 */
	lastGrowthMono: number;
	/** 上次喂进来的字节数（判增长用）。 */
	lastBytes: number;
	/** 已发通知数（退避指数）。 */
	notifies: number;
	/** 下次允许 fire 的单调时刻。 */
	nextAtMono: number;
}

export interface StallDecision {
	/** 本次喂入是否出现字节增长（true 时必然不 fire 且状态已重置）。 */
	grew: boolean;
	/** 本 tick 是否该发通知。 */
	fire: boolean;
	/** 距上次增长的静默时长 ms（fire 与否都给，文案用）。 */
	stalledMs: number;
	/** 写回的新状态。 */
	next: StallState;
}

export function stallThreshold(opts: StallOptions = {}): number {
	return opts.thresholdMs ?? STALL_NOTIFY_MS;
}

export function stallBackoff(opts: StallOptions = {}): number {
	return opts.backoff ?? STALL_NOTIFY_BACKOFF;
}

/** 任务启动（或看门狗状态缺失）时建初始状态：从现在起算第一扇窗。 */
export function initStall(bytes: number, nowMono: number, opts: StallOptions = {}): StallState {
	const threshold = stallThreshold(opts);
	return { lastGrowthMono: nowMono, lastBytes: bytes, notifies: 0, nextAtMono: nowMono + threshold };
}

/** 每个 tick 喂一次：新字节数 + 当前单调时刻 → 是否 fire + 下一状态。 */
export function evalStall(
	state: StallState,
	bytes: number,
	nowMono: number,
	opts: StallOptions = {},
): StallDecision {
	const threshold = stallThreshold(opts);
	const backoff = stallBackoff(opts);
	if (bytes > state.lastBytes) {
		// 有增长：窗口重开、退避归零。
		return { grew: true, fire: false, stalledMs: 0, next: initStall(bytes, nowMono, opts) };
	}
	const stalledMs = Math.max(0, nowMono - state.lastGrowthMono);
	const fire = nowMono >= state.nextAtMono;
	if (!fire) {
		return { grew: false, fire: false, stalledMs, next: state };
	}
	// 指数退避：间隔 = threshold × backoff^min(notifies+1, cap)。
	const exp = Math.min(state.notifies + 1, STALL_BACKOFF_CAP_EXP);
	const next: StallState = {
		...state,
		lastBytes: bytes,
		notifies: state.notifies + 1,
		nextAtMono: nowMono + threshold * Math.pow(backoff, exp),
	};
	return { grew: false, fire: true, stalledMs, next };
}
