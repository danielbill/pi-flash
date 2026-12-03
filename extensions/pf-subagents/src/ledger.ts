/**
 * 子代理 → 会话台账的薄适配（095-1 决策 #22，修订决策 #10「另册」）。
 *
 * 同一张 `<会话>.tasks.jsonl`，`carrier:"subagent"` 区分；写手 = pf-taskrunner
 * 的 TaskLedger（两扩展恒同包，release step 0.5 双向清点保证同装；相对导入
 * 是唯一许可的耦合面，不碰它的节流/轮转/重放内部）。
 *
 * 本文件只负责三件事：
 *   1. taskId 确定性：`sub:<子会话文件名>` —— childId 每次进程重启从 sub-1
 *      重编号（index.ts childKey 注释），不能当跨重启 key；resume 同一子会话
 *      文件 = 同一行，可精确结算。
 *   2. stopReason → 六态映射（stopReason 原样随行，PF 需要细分时读它）。
 *   3. 孤儿补账幂等：尾部已有该 taskId 终态则不写（session_start 的
 *      orphanChildren 每次打开都会重推，不设防会反复 append）。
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

export class SubagentLedger {
	#ledger: TaskLedger | undefined;
	#sessionFile: string | undefined;

	/** 跟随宿主会话文件重绑（session_start / 派发前均可调；同文件幂等）。 */
	ensureSession(sessionFile: string | undefined): void {
		if (!sessionFile || this.#sessionFile === sessionFile) return;
		this.#sessionFile = sessionFile;
		this.#ledger = new TaskLedger(ledgerPathForSession(sessionFile));
	}

	/** 派发成功（prepare 完成、子会话文件已知）后落 started。无文件 = 静默跳过。 */
	started(info: SubagentStartInfo): void {
		if (!info.sessionFile) return;
		// 依赖 session_start 已 ensureSession 绑定宿主会话；未绑（理论不可达：
		// 委派发生在会话内，session_start 先行）= 静默跳过，不另建台账
		this.#ledger?.appendRaw({
			type: "started",
			taskId: subagentTaskId(info.sessionFile),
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
	}

	/**
	 * 结算（正常 settle / 孤儿补账同一条路）。幂等：该 taskId 在台账尾部已有
	 * 终态行则不重复落（rotate 可能已剪 started，孤行 settled 仍算终态）。
	 */
	settled(info: SubagentSettleInfo): void {
		if (!info.childSessionFile) return;
		const ledger = this.#ledger;
		if (!ledger) return;
		const taskId = subagentTaskId(info.childSessionFile);
		if (hasTerminalRow(ledger.file, taskId)) return;
		ledger.appendRaw({
			type: "settled",
			taskId,
			carrier: "subagent",
			status: statusOf(info.stopReason),
			stopReason: info.stopReason,
			durationMs: info.durationMs,
			outputBytes: 0,
		});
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

/** 尾部扫描：该 taskId 是否已有 settled 行（终态幂等门）。 */
function hasTerminalRow(file: string, taskId: string): boolean {
	let text: string;
	try {
		text = readTailSync(file, 64 * 1024);
	} catch {
		return false;
	}
	for (const line of text.split(/\r?\n/)) {
		const trimmed = line.trim();
		if (!trimmed) continue;
		try {
			const row = JSON.parse(trimmed) as { taskId?: unknown; type?: unknown };
			if (row.taskId === taskId && row.type === "settled") return true;
		} catch {
			// 半行坏数据跳过（写手 parseRows 同款容忍）
		}
	}
	return false;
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
