/**
 * 任务状态与快照类型。
 *
 * 六态终态与 095-0-B 的统一枚举同源（completed/failed/cancelled/killed/
 * stopped/lost）：`lost` 只由 PF 侧孤儿裁决写入台账，扩展进程内永远不会自己
 * 产出——扩展死了就没有进程能给自己判 lost。
 */

export const TERMINAL_STATUSES = [
	"completed",
	"failed",
	"cancelled",
	"killed",
	"stopped",
	"lost",
] as const;

export type TerminalStatus = (typeof TERMINAL_STATUSES)[number];
export type TaskStatus = "running" | TerminalStatus;

/** 载体：shell 命令（095-1）或子代理派发（决策 #10 修订：同一张台账流水，
 * carrier 区分；缺省 = shell，向后兼容旧文件与旧读方）。 */
export type TaskCarrier = "shell" | "subagent";

export interface TaskSnapshot {
	taskId: string;
	carrier: TaskCarrier;
	status: TaskStatus;
	command: string;
	description?: string;
	cwd: string;
	/** 实际执行命令的 shell 绝对路径，排障时一眼看清方言（bash / cmd.exe）。 */
	shell: string;
	pid?: number;
	startedAt: number;
	endedAt?: number;
	/** 单调钟结算一次；运行中不存（PF UI 用 now−startedAt 本地渲染）。 */
	durationMs?: number;
	exitCode?: number | null;
	signal?: string | null;
	/** 模型显式声明的总时长（`timeout` 参数 clamp 后）——**预估**，不是硬上限：
	 *  到点先自动延长一次（见 `capMs`），只有撞硬顶才杀。缺省不记：未声明的
	 *  任务不存在「预估低」这回事。 */
	timeoutMs?: number;
	/** 实际生效的硬顶（2026-12-13 软预估）：模型声明值 < 默认锅盖时 = 默认
	 *  锅盖，否则 = 声明值。**只在延长后写入**，杀于硬顶时结算文案点名它；
	 *  快照行首时钟也用它（`[127/600s]`，而不是 `[127/120s]` 这种超了却没死） */
	capMs?: number;
	outputPath: string;
	/** 归属的 pi 进程身份（owner.ts）：另一个 pi 进程重放到本行时据此判 lost
	 *  （2026-12-21）；缺省 = 旧台账行，交给 PF 探活。 */
	owner?: string;
	outputBytes: number;
	/** 通知已认领（CAS）；结算后由 index.ts 发 pi 原生 custom message，v1 仅内存位。 */
	notified: boolean;
}

export function isTerminalStatus(status: TaskStatus): status is TerminalStatus {
	return (TERMINAL_STATUSES as readonly string[]).includes(status);
}
