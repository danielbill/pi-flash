/**
 * 等待协议全局节（095-1 §4.5 第四层引导；2026-12-06 zcode 对齐·档1）。
 *
 * 三道闸只管「拦住已发生的伪等待」，这里把 zcode 的第 4 层补齐：在
 * `before_agent_start` 里向 `systemPromptOptions.sections` 注入一节
 * 「后台等待协议」，让模型从第 1 个 turn 就知道——结束回合=挂起等闹钟
 * （唤醒必达），timeout 是击杀上限不是等待时长，无操作原语等不到任何东西。
 * pi 对 sections 自带 diffing（同值重复注入不产出 patch），所以每个 turn
 * 重设同一文本是零成本幂等操作；刻意不走 `systemPrompt` 返回路径——那会
 * 整段替换提示词打爆缓存（docs/extensions.md「Prefer changing sections」）。
 *
 * 顺带记录两个已落地的决策：① zcode 式「timeout 改写/摘除」仍不采纳（pi 原无
 * 默认击杀上限，摘掉会让挂死命令永久挂起）——现在由 `bash-override.ts` 接管
 * 执行权从根上解决；② 本节文案里的「后台出口」已从 run_async 改为 bash 接管
 * （run_async 工具已删除，后台化是 harness 的内部行为）。
 */

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

/** sections 的键（XML 包裹的节名）。固定不变，pi 靠它做跨 turn diff。 */
export const WAIT_SECTION_TAG = "background_wait";

/** 节正文（模型可读，英文与 pi 系统提示词同语）。改动会触发一次 patch，别频繁动。 */
export const WAIT_SECTION_TEXT = [
	"Background work (a bash command the harness moved to the background, background subagents) wakes you on completion; the notification is guaranteed and arrives as a new turn (steered into the current turn while you are still streaming).",
	"You never wait for a command yourself: bash returns the result when it is quick, and past its foreground budget the harness moves it to the background and hands the turn back to you with a task id.",
	"Ending your turn while background work runs is a suspend-with-alarm, not an abandonment — it is the correct way to wait.",
	"Never fake a wait in the foreground: long standalone sleeps are blocked, and instant no-op commands (bare echo, true, pwd, date) wait for nothing; the bash timeout parameter is a duration cap, not a sleep duration.",
	"No-op ticks while background tasks run gain nothing and are tracked: the first two echo the teaching note inline, and from the third consecutive tick the command is blocked — the only way to wait is ending your turn.",
	"To wait on a condition, use an until-loop in bash (e.g. `until <check>; do sleep 2; done`) — the harness backgrounds it for you. Do not substitute other no-op commands to pass time.",
	"If the user asks about pending background work before its notification arrives, say it is still running — never predict or fabricate results.",
].join(" ");

/** 注册 before_agent_start 钩子，把协议节挂进系统提示词结构化选项。 */
export function attachWaitProtocol(pi: ExtensionAPI): void {
	pi.on("before_agent_start", (event) => {
		const sections = (event.systemPromptOptions.sections ??= {});
		sections[WAIT_SECTION_TAG] = WAIT_SECTION_TEXT;
	});
}
