/**
 * 模型上下文 dump（095-2 决策 #17，2026-12-12 用户令：「面板上不是 agent 看到的
 * 信息都去掉」）。
 *
 * **数据面 = `context_with_system` 钩子**：runner.js 的请求期变换分两相——
 * `context` 处理器（keep-latest 滤旧在此发生）跑完后，`context_with_system`
 * 拿到的 `messages` 就是发给 provider 的最终集合，且 `role:"custom"` 与
 * `customType` 原样保留（wire 层 convertToLlm 才把 custom 折成 user、
 * customType 丢失——所以 `before_provider_request` 太晚，分不出哪条是定制消息）。
 *
 * 面板只关心 custom 条目：每次请求把 **custom 消息全量**（序号 = 在最终集合
 * 里的位置、customType、display、内容全文）原子覆盖写一个 JSON；永远只有
 * 最新一份 = 零历史堆积（落盘流水口径的脏根因）。env `PI_FLASH_CONTEXT_DIR`
 * 未设则不写（独立跑 pi 零影响）。
 */

import { mkdirSync, renameSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";

/** dump 文件里单条定制消息（PF pi-link `ContextViewEntry` 同构）。 */
export interface ContextViewEntry {
	/** 在模型最终消息集合里的下标（system 算 0） */
	idx: number;
	customType: string;
	display: boolean;
	content: string;
}

/** dump 文件帧头 + 条目（PF pi-link `ContextView` 同构）。 */
export interface ContextView {
	ts: string;
	total: number;
	customCount: number;
	entries: ContextViewEntry[];
}

/**
 * 从 `context_with_system` 事件消息集提取定制条目。纯函数：非法输入回
 * `null`（调用方据此跳过写盘，不覆盖上一份好数据）。
 */
export function extractContextView(messages: unknown, now = new Date()): ContextView | null {
	if (!Array.isArray(messages)) return null;
	const entries: ContextViewEntry[] = [];
	for (let i = 0; i < messages.length; i++) {
		const m = messages[i] as { role?: unknown; customType?: unknown; display?: unknown; content?: unknown } | null;
		if (!m || typeof m !== "object" || m.role !== "custom") continue;
		const customType = typeof m.customType === "string" ? m.customType : "(unknown)";
		const content =
			typeof m.content === "string"
				? m.content
				: Array.isArray(m.content)
					? m.content
							.map((part) => (part && typeof part === "object" && typeof (part as { text?: unknown }).text === "string" ? (part as { text: string }).text : ""))
							.join("")
					: "";
		entries.push({ idx: i, customType, display: m.display !== false, content });
	}
	return {
		ts: now.toISOString(),
		total: messages.length,
		customCount: entries.length,
		entries,
	};
}

/** 会话文件 → dump 文件名（同目录下的 `.jsonl` 同名换 `.json`）。 */
export function contextViewPath(dir: string, sessionFile: string): string {
	const base = basename(sessionFile).replace(/\.jsonl$/i, "");
	return join(dir, `${base}.json`);
}

/**
 * 原子覆盖写（tmp + rename）：面板按 mtime 门控重读，读到半截文件不可能。
 * 任何失败静默（dump 是诊断面，不阻塞请求）。
 */
export function writeContextView(dir: string, sessionFile: string | undefined, view: ContextView): void {
	if (!sessionFile) return;
	try {
		const path = contextViewPath(dir, sessionFile);
		mkdirSync(dirname(path), { recursive: true });
		const tmp = `${path}.tmp`;
		writeFileSync(tmp, JSON.stringify(view), "utf8");
		renameSync(tmp, path);
	} catch {
		// 诊断面：写不进就算了
	}
}
