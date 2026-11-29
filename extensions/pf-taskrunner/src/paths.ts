/**
 * 台账/输出落点规则 —— **与 `crates/pi-link/src/paths.rs` 必须逐字同规则**。
 *
 * 会话文件 `…/<主名>.jsonl` 旁：
 *   - 台账 `…/<主名>.tasks.jsonl`
 *   - 输出 `…/<主名>.tasks/<taskId>.out`
 *
 * 放会话旁边而不是 PF 自己的目录：台账归属会话，删会话随目录走；PF 侧只读
 * 同一份文件，不复制、不搬家（095-1 §5「会话旁路」）。
 */

import { basename, dirname, join } from "node:path";

import { LEDGER_SUFFIX, OUTPUT_DIR_SUFFIX } from "./constants.ts";

/** `.jsonl` 只剥一层，其余原样保留（pi 会话文件名含时区与 uuid）。 */
export function sessionStem(sessionFile: string): string {
	const name = basename(sessionFile);
	return name.replace(/\.jsonl$/i, "");
}

export function ledgerPathForSession(sessionFile: string): string {
	return join(dirname(sessionFile), sessionStem(sessionFile) + LEDGER_SUFFIX);
}

export function outputDirForSession(sessionFile: string): string {
	return join(dirname(sessionFile), sessionStem(sessionFile) + OUTPUT_DIR_SUFFIX);
}

export function outputPathForTask(sessionFile: string, taskId: string): string {
	return join(outputDirForSession(sessionFile), `${taskId}.out`);
}
