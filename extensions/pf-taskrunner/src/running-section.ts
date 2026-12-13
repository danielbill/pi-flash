/**
 * `<running_tasks>` 状态消息（095-2）——运行中任务的模型侧任务感知上下文。
 *
 * **频道（2026-12-12 用户令：节 → custom 消息）**：原为系统提示词动态节
 * （sections diff patch）。探针实测 + 注意力分析推翻：节 patch 折进系统提示词
 * 区域，模型把它当环境背景（与 `<cwd>` 同权重），改用 role:"custom" 消息
 * ——请求尾部紧贴用户消息，注意力高位；教训同源：plan_mode.ts 的提醒文本
 * 此前从未到达模型（见该文件 context 钩子注）。
 *
 * **变更驱动**：集合变化（任务起/止）或已跑时长的秒数变了才注入一条 display:false
 * 消息，内容与转录在册快照一致则静默。求值点两类，bash 任务与子代理行
 * **同频**：
 * - 变化点主动：bash 派发/转后台/结算（TaskRunner 钩子）；子代理行落台账
 *   （pf-subagents 经 `RUNNING_TASKS_CHANGE_EVENT` 戳一下）——**非唤醒**通道；
 * - 轮首 / 开机兜底：before_agent_start、session_start 对账。
 * 频率 = 任务起止次数 + 每任务运行期间的回合数，transcript 堆积有界——
 * context 钩子 keep-latest，模型上下文恒只一条（095-2 §5 辨析同款例外）。
 * 集合 N→0 时发 content 空壳：PF 面板收到即撤下旧快照，模型侧由 context
 * 钩子滤掉（清空不注入模型）。
 *
 * 三条纪律（095-2 §2，改代码前先读）：
 * 1. **数据非教学**：只写事实行（id / 已跑 / cap / 摘要），零指令性文案——
 *    消息让模型“看见状态”，不是命令它做任何事（095-1 删 background_wait 节
 *    的教训划界：那次删的是教学，本模块是数据）；
 * 2. **事实字段零 churn**：id、命令摘要、cap 恒不变；**已跑时长用精确值**
 *    （`[1m45s/2m]`，2026-12-13 用户定案：分桶 `(<1m, cap 2m)` 读不懂）——
 *    同一时刻多次渲染恒同输出，跨回合会变（代价见下）；
 * 3. **渲染为纯函数**：`renderRunningTasks(shellRows, subRows, now)` 无 IO、
 *    不读时钟（`now` 由调用方取 `Date.now()` 传入），同参恒同输出。
 *
 * **为什么快照要带时钟**（会话 01a26f10 真机）：模型把
 * `… check_arch.sh 2>&1 | tail -8` 丢后台，19 秒后 read 它的 .out 文件只看
 * 到 2 行（脚本输出被它自己写的 `tail` 缓冲住），判定“没动静”，于是把同一个
 * 脚本**又派了一遍**——两个 120s 任务并行撞 cap 被杀，白烧 125s 墙钟。
 * 旧快照只有 id + 命令，「在动」与「死了」对模型不可区分；而它能用来判断的
 * 静态可比量只有「跑了多久 vs 上限多久」。两个数直接写成 `已跑/cap`（不再是
 * 分桶 + `cap` 字样）：`2m` 这种比例写法模型天然会读，也不用记 jargon。
 * **不渲染 outputBytes**：管道缓冲下它恒定（本次会话从头到尾 38 B），
 * 既不是活性信号又每轮都变。
 *
 * **代价（已知并接受）**：精确到秒 = 任务运行期间的每个回合都 diff 出一版快照，
 * transcript 逐回合多一行。不是空转——写盘不唤醒（决策 #19），context 钩子
 * keep-latest 保证模型上下文恒一条，故 token 面零增量，只占磁盘。分桶只能压
 * 到「每任务 ≤3 行」，但代价是用户读不懂、模型也要做除法，不划算。
 *
 * 落地形状与旧节机制的差异：custom 消息**没有 pi 自动外壳**，本模块自己包
 * `<running_tasks>` 标签（标签名沿用旧节 key，PF 面板桶解析同构）；空集合
 * 不产正文（返回 null）——「没有任务」不进模型，撤下面板旧快照由调用方发
 * content 空壳承担（见 RUNNING_TASKS_CHANGE_EVENT 与 index.ts）。
 */

import { existsSync, readFileSync, statSync } from "node:fs";

import { ledgerPathForSession } from "./paths.ts";
import type { TaskSnapshot } from "./types.ts";

/** 节 key / 消息 XML 外壳标签：合法名（`/^[a-z][a-z0-9_-]*$/`）+ 同名自解释。 */
export const RUNNING_TASKS_SECTION_KEY = "running_tasks";

/** custom 消息通道的 customType（095-2 决策 #14）。 */
export const RUNNING_TASKS_CUSTOM_TYPE = "pf-running-tasks";

/**
 * 台账变更通知的扩展总线频道（2026-12-13）：pf-subagents 每真落一条子代理行
 * （started / settled）就 `pi.events.emit` 一次，pf-taskrunner 订阅后走与 bash
 * 任务**同一条**变化点路径重新求值——此前子代理行只有轮首兜底一个求值点，
 * 派发不推、结算不清，最后一个子代理结束后面板快照永久滞留。总线按会话
 * 隔离（每个 pi 实例一份），子会话不串。载荷只作「戳一下」：快照仍以台账
 * 文件为准（唯一事实源），状态不随事件传。
 */
export const RUNNING_TASKS_CHANGE_EVENT = "pf-taskrunner:running-tasks-change";

/** 台账变更通知载荷（pf-subagents 发，见 SubagentLedger 的 onChange）。 */
export interface RunningTasksChangeEvent {
	type: "started" | "settled";
	taskId: string;
}

/** custom 消息正文归一：string 直取；块数组拼全部 text 块；空 → null。 */
function bodyOf(content: unknown): string | null {
	const text =
		typeof content === "string"
			? content
			: Array.isArray(content)
				? content
						.filter((b) => b && typeof b === "object" && typeof (b as { text?: unknown }).text === "string")
						.map((b) => (b as { text: string }).text)
						.join("")
				: "";
	return text.length === 0 ? null : text;
}

/**
 * 转录在册快照（session_start 播种哨兵用）：leaf 链上**最后一条**
 * `pf-running-tasks` 的正文；没有、或最后一条是空壳 → null。
 *
 * 面板的条目来自转录，所以哨兵（「上次已发」）的真相在转录尾部而不在内存：
 * 上个进程留下的非空快照，这个进程一开机就「在册」——不播种的话轮首求值
 * 遇空集合只会静默，存量会话的滞留快照永远撤不下（2026-12-13 真机）。
 */
export function lastSnapshotInBranch(entries: Array<unknown>): string | null {
	for (let i = entries.length - 1; i >= 0; i--) {
		const entry = entries[i] as { type?: unknown; customType?: unknown; content?: unknown } | null;
		if (!entry || typeof entry !== "object") continue;
		if (entry.type !== "custom_message" || entry.customType !== RUNNING_TASKS_CUSTOM_TYPE) continue;
		return bodyOf(entry.content);
	}
	return null;
}

/** 空态恒定文本（095-2 决策 #5）。 */
const EMPTY_STATE = "(none)";

/** 命令/标签摘要上限：单行化后截断，超长取前 47 + `…`。 */
const SUMMARY_CHARS = 50;

/** subagent 行的节内载荷（台账 started 行的最小投影）。 */
export interface SubagentRunningRow {
	taskId: string;
	childId?: string;
	label?: string;
	profile?: string;
	startedAt: number;
}

// ---------------------------------------------------------------------------
// 渲染（纯函数）
// ---------------------------------------------------------------------------

/** 单行化（连续空白折一个空格）+ 截断（超长取前 47 + `…`）。 */
export function clipSummary(text: string): string {
	const oneLine = text.replace(/\s+/g, " ").trim();
	if (oneLine.length <= SUMMARY_CHARS) return oneLine;
	return `${oneLine.slice(0, SUMMARY_CHARS - 3)}…`;
}

/** subagent 行摘要：`[label] profile`（label 空则 profile，再空则 `subagent`）。 */
function subagentSummary(row: SubagentRunningRow): string {
	const label = row.label?.trim();
	const profile = row.profile?.trim();
	if (label) return clipSummary(profile ? `[${label}] ${profile}` : `[${label}]`);
	if (profile) return clipSummary(profile);
	return "subagent";
}

/** 按 startedAt 升序（先派先显）拷贝排序——防御性：不管调用方什么顺序，
 * 输出顺序恒定（095-2 §4 排序纪律：集合小，排序只为稳定 diff）。 */
function sortedByStart<T extends { startedAt: number }>(rows: T[]): T[] {
	return [...rows].sort((a, b) => a.startedAt - b.startedAt);
}

/**
 * 渲染节**内层内容**（pi 自动包 `<running_tasks>` 外壳）。
 *
 * 空态恒 `(none)`；组 tag 按 carrier 分行包裹、空组整体省略（组级无空态，
 * 095-2 决策 #11）；行内单空格分隔、不做列宽对齐。
 */
/** shell 行的渲染投影：id / 命令 / 起始时刻 + 模型显式声明的 timeout（可缺）。
 * `timeoutMs` 缺省 = 走默认锅盖，只写已跑时长、不写 `/cap`。 */
export type RunningShellRow = Pick<TaskSnapshot, "taskId" | "command" | "startedAt"> & {
	timeoutMs?: number;
};

/** 已跑时长（整数秒，不报毫秒）：`19s` / `1m59s` / `1h05m`。
 * 与 `fmtDuration` 区别：那个要保留小数/毫秒（回执看耗时），这里看“开了多久”，
 * 只到秒就够（也更短）。 */
export function fmtElapsed(ms: number): string {
	const total = Math.max(0, Math.floor(ms / 1000));
	if (total < 60) return `${total}s`;
	const m = Math.floor(total / 60);
	const s = total % 60;
	if (m < 60) return s === 0 ? `${m}m` : `${m}m${s.toString().padStart(2, "0")}s`;
	const h = Math.floor(m / 60);
	const mm = m % 60;
	return mm === 0 ? `${h}h` : `${h}h${mm.toString().padStart(2, "0")}m`;
}

/** 行首时钟：`[已跑/cap]`；未声明 timeout 时只有 `[已跑]`。
 * 2026-12-13 用户定案：`(<1m, cap 2m)` 读不懂，换成 `[1m45s/2m]` 这种比例写法。 */
function fmtClock(startedAt: number, now: number, timeoutMs: number | undefined): string {
	const elapsed = fmtElapsed(now - startedAt);
	return timeoutMs === undefined ? `[${elapsed}]` : `[${elapsed}/${fmtElapsed(timeoutMs)}]`;
}

export function renderRunningTasks(
	shellRows: RunningShellRow[],
	subRows: SubagentRunningRow[],
	now: number,
): string {
	if (shellRows.length === 0 && subRows.length === 0) return EMPTY_STATE;
	const lines: string[] = [];
	const bash = sortedByStart(shellRows);
	if (bash.length > 0) {
		lines.push("  <bash>");
		for (const row of bash) {
			// 全 taskId：`bash_bg_task stop` 是精确匹配，节里的 id 必须可直接用。
			// `[已跑/cap]` = 活性判据（会话 01a26f10：只有 id+命令时模型把"在动"
			// 误判成"死了"，重派同一脚本）
			lines.push(
				`    ${row.taskId} ${fmtClock(row.startedAt, now, row.timeoutMs)} ${clipSummary(row.command)}`,
			);
		}
		lines.push("  </bash>");
	}
	const subs = sortedByStart(subRows);
	if (subs.length > 0) {
		lines.push("  <subagent>");
		for (const row of subs) {
			// childId 可直接 `subagent({action:"interrupt"})`；childId 缺失回退
			// 台账 taskId（`sub:<文件名>`，跨重启稳定但不可直接操作）
			const id = row.childId?.trim() || row.taskId;
			lines.push(`    ${id} ${subagentSummary(row)}`);
		}
		lines.push("  </subagent>");
	}
	return lines.join("\n");
}

// ---------------------------------------------------------------------------
// subagent 运行中行：台账尾部投影（stat 门控缓存）
// ---------------------------------------------------------------------------

/**
 * subagent 行的内存视图从哪来：pf-subagents 经 `TaskLedger.appendRaw` 把
 * carrier:"subagent" 行落进**同一张台账**（决策 #22）；两个扩展是独立模块
 * 实例、内存不共享，台账文件是唯一共享通道——所以投影读文件。
 *
 * IO 预算（对 095-2 §9 的落地修正）：稳态每 turn 只付一次 `statSync`
 * （mtime/size 门控），台账变化才整读 + 折叠（KB 级、≤200 settled 行上限，
 * 亚毫秒）。缓存按 (file, mtimeMs, size) 键控，跨会话换路径自动失效。
 */

/** 折叠台账行：carrier:"subagent" 的 started/settled 按 taskId 折叠，最后一条
 * 行是 started 的 = 运行中。resume 续跑天然支持（settled 后再 started 重新置
 * running，2026-12-10 pf-subagents 孤儿补账同款口径）；updated 行与 shell 行忽略。 */
export function foldSubagentRows(
	rows: Array<Record<string, unknown>>,
): SubagentRunningRow[] {
	const byId = new Map<string, SubagentRunningRow | null>(); // null = 已结算
	for (const row of rows) {
		if (row.carrier !== "subagent" || typeof row.taskId !== "string") continue;
		if (row.type === "started") {
			byId.set(row.taskId, {
				taskId: row.taskId,
				childId: typeof row.childId === "string" ? row.childId : undefined,
				label: typeof row.label === "string" ? row.label : undefined,
				profile: typeof row.profile === "string" ? row.profile : undefined,
				startedAt: typeof row.startedAt === "number" ? row.startedAt : 0,
			});
		} else if (row.type === "settled") {
			byId.set(row.taskId, null);
		}
	}
	return [...byId.values()].filter((r): r is SubagentRunningRow => r !== null);
}

let projectionCache: {
	file: string;
	mtimeMs: number;
	size: number;
	rows: SubagentRunningRow[];
} | null = null;

/** 会话台账 → 运行中 subagent 行（stat 门控；无会话/无台账 = 空数组）。 */
export function readSubagentRunningRows(sessionFile: string | undefined): SubagentRunningRow[] {
	if (!sessionFile) return [];
	const file = ledgerPathForSession(sessionFile);
	if (!existsSync(file)) return [];
	const stat = statSync(file);
	if (
		projectionCache &&
		projectionCache.file === file &&
		projectionCache.mtimeMs === stat.mtimeMs &&
		projectionCache.size === stat.size
	) {
		return projectionCache.rows;
	}
	const rows: Array<Record<string, unknown>> = [];
	for (const line of readFileSync(file, "utf8").split(/\r?\n/)) {
		const trimmed = line.trim();
		if (!trimmed) continue;
		try {
			const row = JSON.parse(trimmed) as unknown;
			if (row && typeof row === "object") rows.push(row as Record<string, unknown>);
		} catch {
			// 半行（崩溃时写了半条 JSON）跳过：与 ledger.parseRows 同款尽力而为
		}
	}
	const folded = foldSubagentRows(rows);
	projectionCache = { file, mtimeMs: stat.mtimeMs, size: stat.size, rows: folded };
	return folded;
}

// ---------------------------------------------------------------------------
// 求值入口（before_agent_start 每轮调用）
// ---------------------------------------------------------------------------

/**
 * 轮首求值（内层内容，旧节机制的纯函数出口，保留供单测与面板对拍）：
 * shell 行来自 executor 内存 registry（零 IO），subagent 行来自台账投影
 * （stat 门控）。
 *
 * 轮首快照语义：轮中转后台的任务本轮不进（派发回执已带全信息），下一轮
 * before_agent_start 集合快照变化自然出现（095-2 决策 #4）。
 */
export function evalRunningTasksSection(
	runningShellRows: RunningShellRow[],
	sessionFile: string | undefined,
	now: number,
): string {
	return renderRunningTasks(runningShellRows, readSubagentRunningRows(sessionFile), now);
}

// ---------------------------------------------------------------------------
// 消息频道（2026-12-12：节 → custom 消息；同日定稿：plan mode 同款策略）
// ---------------------------------------------------------------------------

/**
 * 渲染**完整消息内容**：自己包 `<running_tasks>` 外壳（custom 消息没有 pi
 * 的自动外壳；标签名沿用节 key，PF 面板桶解析同构）。**空集合返回 null
 * （2026-12-12 用户令：清空不注入，连 xml tag 也不注入）**——调用方据此
 * 跳过；非空纯函数同输入恒同输出，是变更驱动「内容不变即静默」的前提。
 */
export function renderRunningTasksMessage(
	shellRows: RunningShellRow[],
	subRows: SubagentRunningRow[],
	now: number,
): string | null {
	if (shellRows.length === 0 && subRows.length === 0) return null;
	return `<running_tasks>\n${renderRunningTasks(shellRows, subRows, now)}\n</running_tasks>`;
}

/**
 * 求值（消息频道）：bash 行来自 executor 内存 registry（零 IO），subagent 行
 * 来自台账投影（stat 门控）。变化点与轮首 / 开机兜底共用这一个数据面。
 * 调用方（index.ts）拿内容与转录在册快照比对，变化才落一条
 * `{customType: RUNNING_TASKS_CUSTOM_TYPE, display: false, content}`；
 * null = 空集合：不进模型上下文（在册有快照时改发空壳清除信号）。历史不
 * 积累由 context 钩子 keep-latest 承担（plan_mode 同款，index.ts）。
 */
export function evalRunningTasksMessage(
	runningShellRows: RunningShellRow[],
	sessionFile: string | undefined,
	now: number,
): string | null {
	return renderRunningTasksMessage(
		runningShellRows,
		readSubagentRunningRows(sessionFile),
		now,
	);
}
