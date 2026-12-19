/**
 * 「收尾 / 结束回合」系统提示节（2026-12-16 用户拍板：把 2026-12-07 删掉的
 * 等待协议节加回，文案对齐 zcode）。
 *
 * zcode 系统提示里有 `# Finishing work` 一节（"Ending your turn means your work
 * stops there until asked to continue…"），pi 的默认系统提示没有；同一个
 * GLM-5.3-Flash 在 zcode 里等待期自己发纯文本收尾（model-io 实录），在 pi 里
 * 却连发空转。A/B 删节那轮只证明了旧节「教学台词」无增量，真正缺的是这层
 * 收尾语义——所以这节**照 zcode 原文对齐**，再补上 pi 后台任务的挂起语义。
 *
 * 注入点仍是 `before_agent_start` 的 `systemPromptOptions.sections`（pi 自带
 * 跨 turn diff，同文本重设幂等零成本；不走 systemPrompt 整段替换路径，防
 * 缓存打爆）。节名 `finishing_work` 固定，文案要动就会产生一次 system
 * sections patch。
 */

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

/** sections 的键（XML 包裹的节名）。固定不变，pi 靠它做跨 turn diff。 */
export const FINISHING_WORK_SECTION_KEY = "finishing_work";

/** 节正文（模型可读，英文与 pi 系统提示词同语）。 */
export const FINISHING_WORK_SECTION_TEXT = [
	// zcode 原文（# Finishing work）对齐；末两段是 pi 后台任务挂起语义。
	"Ending your turn means your work stops there until asked to continue, and you should not stop unless needed. Please avoid stopping while work the user asked for is still owed. Status notes are welcome, and so are your recommendations on open decisions, but do not stop unnecessarily and carry on with whatever does not depend on the user's answer. If you notice yourself inviting the user to redirect you or offering to wait, instead proceed on the next part of the task. You may meet ordinary obstacles like errors, timeouts, locked files, empty results or failing tools. Diagnose them first, and when they are not real blockers, work through them with the access you have (wait and retry, fix the request, use another tool or source) rather than stopping or checking in. If someone clearly decided something is a hard blocker, such as a file marked not to be touched, access that was intentionally withheld, or a safety guardrail, leave it alone, say plainly what you found, and look for another way to finish the task. Stopping before the task is complete can rarely be merited, i.e. when the task can't move forward without user input, or where the blocker is deliberate and should not be worked past. This does not override the need for confirmation on risky or destructive actions.",
	"Work that runs in the background (a bash command the harness moved to the background, a background subagent) is different: ending your turn while it runs is a suspend-with-alarm, not an abandonment — the completion notification is guaranteed and arrives as a new turn; there is nothing you can call to pass the time. One look at a running task's output to judge whether it is stuck is fine (for example after its timeout estimate expires), but don't poll it repeatedly — end your turn and wait for the notification instead of faking a wait with long sleeps or instant no-op commands (bare echo, true, short sleeps); those are blocked while background tasks run. A bash command past its foreground budget is moved to the background and hands the turn back to you with a task id; the timeout parameter is the task's duration estimate, not a sleep duration. If the user asks about pending background work before its notification arrives, say it is still running — never predict or fabricate results.",
].join(" ");

/** 注册 before_agent_start 钩子，把收尾节挂进系统提示词结构化选项。 */
export function attachFinishingWork(pi: ExtensionAPI): void {
	pi.on("before_agent_start", (event) => {
		const sections = (event.systemPromptOptions.sections ??= {});
		sections[FINISHING_WORK_SECTION_KEY] = FINISHING_WORK_SECTION_TEXT;
	});
}
