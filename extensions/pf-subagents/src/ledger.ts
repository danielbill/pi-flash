/**
 * 子代理 → 会话台账的薄适配（095-1 决策 #22，修订决策 #10「另册」）。
 *
 * 同一张 `<会话>.tasks.jsonl`，`carrier:"subagent"` 区分；写手 = pf-taskrunner
 * 的 TaskLedger（两扩展恒同包，release step 0.5 双向清点保证同装；相对导入
 * 是唯一许可的耦合面，不碰它的节流/轮转/重放内部）。
 *
 * 本文件只负责四件事：
 *   1. taskId 确定性：`sub:<子会话文件名>` —— childId 每次进程重启从 sub-1
 *      重编号（index.ts childKey 注释），不能当跨重启 key；resume 同一子会话
 *      文件 = 同一行（续跑在终态之后再落一条 started，结算照常收口）。
 *   2. stopReason → 六态映射（stopReason 原样随行，PF 需要细分时读它）。
 *   3. 孤儿补账幂等：该 taskId **最后一条**行已是终态则不写（session_start
 *      的 orphanChildren 每次打开都会重推，不设防会反复 append）。只看最后
 *      一条而不是「出现过 settled」：resume 沿用同一子会话文件 = 同一
 *      taskId，「中断 → 续跑 → 完成」是 settled 之后再 started，其结算必须
 *      落行——按「出现过」判会把续跑的结算吞掉，台账永远停在 running
 *      （2026-12-10 真机：topbar 常驻 1 个不存在的在跑子代理）。
 *   4. 落行通知：每真写出一行回调 `onChange`（宿主入口转 emit 到
 *      `RUNNING_TASKS_CHANGE_EVENT`）——pf-taskrunner 据此重算
 *      `<running_tasks>` 快照，子代理起止与 bash 任务同频。
 *
 * 台账对子代理的定位是**活性索引**（psp/topbar 跨会话计数 + 崩溃收敛），
 * 面板历史仍走内存账本 + transcript——行保持薄：只记起止，不落 prompt/正文，
 * 不写 updated（209MB 事故的教训，pi-flash-9eck）。
 */

import { basename } from "node:path";
import { closeSync, openSync, readFileSync, readSync, statSync } from "node:fs";

import { TaskLedger } from "../../pf-taskrunner/src/ledger.ts";
import { ledgerPathForSession } from "../../pf-taskrunner/src/paths.ts";
import type { TerminalStatus } from "../../pf-taskrunner/src/types.ts";
import type { StopReason, SubagentResult } from "./types.ts";

/**
 * 台账变更通知的扩展总线频道（pf-taskrunner 定义，同包相对导入——与上面
 * TaskLedger 同一个许可耦合面）。本适配器每**真落**一条行就 emit 一次，
 * pf-taskrunner 订阅后重算 `<running_tasks>` 快照：子代理的起止由此与 bash
 * 任务同频成为变化点（2026-12-13 修「最后一个子代理结束后面板快照滞留」）。
 */
export { RUNNING_TASKS_CHANGE_EVENT } from "../../pf-taskrunner/src/running-section.ts";

/** 子代理行的台账 key：确定性、resume 稳定（`sub:` 前缀 = 非模型可查询任务）。 */
export function subagentTaskId(childSessionFile: string): string {
	return `sub:${basename(childSessionFile)}`;
}

/** stopReason → 统一六态（PF `TaskStatus::from_wire` 同字面）。 */
function statusOf(stop: StopReason): TerminalStatus {
	switch (stop) {
		case "completed":
			return "completed";
		case "aborted":
		case "max_turns":
			return "cancelled";
		default:
			return "failed";
	}
}

/** 一条 started 行的载荷（全部可选字段都会原样落行，供 PF 投影/排障）。 */
export interface SubagentStartInfo {
	childId: string;
	/** 子会话文件；缺省（draft/外置后端）= 不落盘，PF 无台账行。 */
	sessionFile?: string;
	label?: string;
	profile?: string;
	depth?: number;
	model?: string;
	pid?: number;
}

/** 一条 settled 行的载荷（孤儿补账也走这里）。 */
export interface SubagentSettleInfo {
	childId: string;
	childSessionFile?: string;
	stopReason: StopReason;
	durationMs?: number;
	errorCode?: string;
}

/** 台账真落一行后的变更通知载荷（宿主入口拿去 emit 到 RUNNING_TASKS_CHANGE_EVENT）。 */
export interface SubagentLedgerChange {
	type: "started" | "settled";
	taskId: string;
}

export class SubagentLedger {
	#ledger: TaskLedger | undefined;
	#sessionFile: string | undefined;
	#onChange?: (change: SubagentLedgerChange) => void;

	/** `onChange`：started/settled **真写出**一行后回调（幂等门挡下的不回调）。 */
	constructor(options: { onChange?: (change: SubagentLedgerChange) => void } = {}) {
		this.#onChange = options.onChange;
	}

	/** 跟随宿主会话文件重绑（session_start / 派发前均可调；同文件幂等）。 */
	ensureSession(sessionFile: string | undefined): void {
		if (!sessionFile || this.#sessionFile === sessionFile) return;
		this.#sessionFile = sessionFile;
		this.#ledger = new TaskLedger(ledgerPathForSession(sessionFile));
	}

	/** 派发成功（prepare 完成、子会话文件已知）后落 started。无文件 = 静默跳过。 */
	started(info: SubagentStartInfo): void {
		const ledger = this.#ledger;
		if (!info.sessionFile || !ledger) return;
		// 依赖 session_start 已 ensureSession 绑定宿主会话；未绑（理论不可达：
		// 委派发生在会话内，session_start 先行）= 静默跳过，不另建台账
		const taskId = subagentTaskId(info.sessionFile);
		ledger.appendRaw({
			type: "started",
			taskId,
			carrier: "subagent",
			command: "",
			cwd: "",
			shell: "",
			pid: info.pid,
			startedAt: Date.now(),
			outputPath: "",
			childId: info.childId,
			childSessionFile: info.sessionFile,
			label: info.label,
			profile: info.profile,
			depth: info.depth,
			model: info.model,
		});
		this.#notify({ type: "started", taskId });
	}

	/**
	 * 通知尽力而为：回调抛错不能反噬记账——`started` 的调用方（manager.start）
	 * 把 try 块里的任何异常都当启动失败处理，通知不是记账的一部分。
	 */
	#notify(change: SubagentLedgerChange): void {
		try {
			this.#onChange?.(change);
		} catch {
			// 通知可丢：行已落，pf-taskrunner 轮首 / 开机对账兜底
		}
	}

	/**
	 * 结算（正常 settle / 孤儿补账同一条路）。幂等：该 taskId 在台账尾部的
	 * 最后一条行已是终态则不重复落（rotate 可能已剪 started，孤行 settled 仍
	 * 算终态）；终态之后又有 started（resume 续跑）则照常落。
	 */
	settled(info: SubagentSettleInfo): void {
		if (!info.childSessionFile) return;
		const ledger = this.#ledger;
		if (!ledger) return;
		const taskId = subagentTaskId(info.childSessionFile);
		if (lastRowIsTerminal(ledger.file, taskId)) return;
		ledger.appendRaw({
			type: "settled",
			taskId,
			carrier: "subagent",
			status: statusOf(info.stopReason),
			stopReason: info.stopReason,
			durationMs: info.durationMs,
			outputBytes: 0,
		});
		this.#notify({ type: "settled", taskId });
	}

	/**
	 * 会话打开时收口遗留的 running 行。manager 是本进程唯一活性源，
	 * session_start 时它还不认识任何子代理——本会话台账里最后一条仍是
	 * started 的子代理行，那个子代理必然已经不在了（宿主进程死时 settled
	 * 没写出来；或旧版幂等门把 resume 续跑的结算吞掉，2026-12-10 真机
	 * topbar 常驻 1 个不存在的在跑子代理）。只补台账，不动 transcript
	 * （卡片的收尾走孤儿对账）；只认 carrier=subagent 的行，shell 任务行
	 * 归 pf-taskrunner / PF 孤儿探针管。
	 */
	closeStaleRuns(): void {
		if (!this.#ledger) return;
		for (const taskId of staleSubagentTaskIds(this.#ledger.file)) {
			// 同一条结算路（幂等门同源）：taskId = `sub:<文件名>`，反推文件名即可
			this.settled({
				childId: "",
				childSessionFile: taskId.slice("sub:".length),
				stopReason: "aborted",
			});
		}
	}

	/** 从 SubagentResult 结算（manager onCompleted）。 */
	settledFromResult(result: SubagentResult): void {
		this.settled({
			childId: result.childId,
			childSessionFile: result.session_file,
			stopReason: result.stopReason,
			durationMs: result.durationMs,
			errorCode: result.errorCode,
		});
	}
}

/** 尾部扫描：该 taskId 的最后一条行是否 settled（终态幂等门，见文件头 3）。 */
function lastRowIsTerminal(file: string, taskId: string): boolean {
	let text: string;
	try {
		text = readTailSync(file, 64 * 1024);
	} catch {
		return false;
	}
	let terminal = false;
	for (const line of text.split(/\r?\n/)) {
		const trimmed = line.trim();
		if (!trimmed) continue;
		try {
			const row = JSON.parse(trimmed) as { taskId?: unknown; type?: unknown };
			if (row.taskId !== taskId) continue;
			terminal = row.type === "settled";
		} catch {
			// 半行坏数据跳过（写手 parseRows 同款容忍）
		}
	}
	return terminal;
}

/** 尾部扫描：最后一条行仍是 started 的子代理 taskId（carrier=subagent）。 */
function staleSubagentTaskIds(file: string): string[] {
	let text: string;
	try {
		text = readTailSync(file, 64 * 1024);
	} catch {
		return [];
	}
	const settled = new Map<string, boolean>();
	for (const line of text.split(/\r?\n/)) {
		const trimmed = line.trim();
		if (!trimmed) continue;
		try {
			const row = JSON.parse(trimmed) as {
				taskId?: unknown;
				type?: unknown;
				carrier?: unknown;
			};
			if (typeof row.taskId !== "string" || row.carrier !== "subagent") continue;
			if (row.type === "started" || row.type === "settled") {
				settled.set(row.taskId, row.type === "settled");
			}
		} catch {
			// 半行坏数据跳过
		}
	}
	return [...settled].filter(([, done]) => !done).map(([taskId]) => taskId);
}

/** 只读尾部（对齐 PF 侧读盘自限：台账恒 KB 级，异常灌大也不全读）。 */
function readTailSync(file: string, bytes: number): string {
	const size = statSync(file).size;
	if (size <= bytes) return readFileSync(file, "utf8");
	const fd = openSync(file, "r");
	try {
		const buf = Buffer.alloc(bytes);
		const read = readSync(fd, buf, 0, bytes, size - bytes);
		return buf.subarray(0, read).toString("utf8");
	} finally {
		closeSync(fd);
	}
}
