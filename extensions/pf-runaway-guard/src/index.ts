/**
 * pf-runaway-guard —— 工具参数流失控刹车。
 *
 * ## 定位
 *
 * 本插件是 Agent 输出类问题的唯一护栏插件：以后所有「拦截 Agent 输出出错」的
 * 能力都写在这个插件里，不再一条一条另起新插件。
 *
 * ## 为什么需要
 *
 * 模型（两次都是 glm-5.3-flash）在工具参数流里退化成空白复读：一次 bash
 * `    \n` 13 万遍（6 分钟人工停），一次 edit 裸换行 98 万遍（25 分钟）。
 * 整条链路没有一个环节拦它：服务商输出上限没触发；pi-antiloop 只在回合
 * 边界生效、只防"反复调同一个工具"，不防"一次调用写个没完"；PF 看门狗
 * 只测"静默"不测"洪流"。
 *
 * ## 怎么做（与 antiloop 同构：掐断 → 告知模型 → 让它重试）
 *
 * 1. `message_update` 逐 delta 累计（按 contentIndex），`verdict` 命中即
 *    `ctx.abort()`——流被掐，pi 把这条 assistant 消息标 aborted 落盘。
 * 2. `agent_settled`（abort 后仍会触发，此时 agent 空闲）：若是本扩展掐的，
 *    `pi.sendUserMessage()` 告知模型"上一个调用失控，请重做"，起下一轮。
 *    pi 构建 provider 请求时**整条跳过 aborted 消息**（transformMessages），
 *    模型不会看到自己那坨垃圾，上下文干净。
 * 3. 连续失控计数：干净一轮归零；超过 maxRetries 只停不重试，告知人。
 *
 * 用户手动 Esc 触发的 abort 不是本扩展掐的（pending 为空），不干预。
 */

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { DEFAULT_THRESHOLDS, createTracker, feed, fmtBytes, verdict, type Tracker, type Verdict } from "./detect.ts";
import { currentLang, msg, type Lang } from "./messages.ts";

interface Pending {
	readonly what: Verdict;
	readonly toolName: string;
}

interface State {
	/** 本条 assistant 消息里每个工具调用的累计器；message_start(assistant) 清空。 */
	perCall: Map<number, Tracker>;
	/** 已掐断、等 agent_settled 投递重试；null = 本轮没掐。 */
	pending: Pending | null;
	/** 连续失控次数（干净一轮归零）。 */
	retries: number;
	/** 掐断后同一条流可能还有几个 delta 漏进来：置位后不再判、不再 abort。 */
	cut: boolean;
}

/** 给模型的重试消息：只陈述事实，不给建议（不固化针对模型的提示）。文案见 messages.ts。 */
export function retryMessage(p: Pending, attempt: number, maxRetries: number, lang?: Lang): string {
	const L = lang ?? currentLang();
	const vars = { n: String(attempt), max: String(maxRetries) };
	const what =
		p.what.kind === "whitespace"
			? msg("wsDetail", { bytes: fmtBytes(p.what.bytes), ratio: String(Math.round(p.what.tailWsRatio * 100)) }, L)
			: msg("sizeDetail", { bytes: fmtBytes(p.what.bytes) }, L);
	const tool = p.toolName ? (L === "en" ? ` (${p.toolName})` : `（${p.toolName}）`) : "";
	return msg("retryPrefix", { tool, what }, L) + msg(attempt < maxRetries ? "retryCount" : "retryLast", vars, L);
}

/** 给人的通知文案。 */
export function notifyText(p: Pending, lang?: Lang): string {
	const L = lang ?? currentLang();
	const what = p.what.kind === "whitespace" ? msg("whatWs", {}, L) : msg("whatSize", {}, L);
	return msg("notify", { tool: p.toolName || msg("toolCall", {}, L), what, detail: fmtBytes(p.what.bytes) }, L);
}

export default function pfRunawayGuard(pi: ExtensionAPI): void {
	const cfg = DEFAULT_THRESHOLDS;
	const st: State = { perCall: new Map(), pending: null, retries: 0, cut: false };

	pi.on("message_start", async (event) => {
		if (event.message.role !== "assistant") return;
		st.perCall.clear();
		st.cut = false;
	});

	pi.on("message_update", async (event, ctx) => {
		if (st.cut) return;
		const ev = event.assistantMessageEvent as { type: string; contentIndex?: number; delta?: string; partial?: { content?: Array<{ name?: string }> } };
		if (ev.type !== "toolcall_delta" || typeof ev.contentIndex !== "number" || !ev.delta) return;
		let t = st.perCall.get(ev.contentIndex);
		if (!t) {
			t = createTracker();
			st.perCall.set(ev.contentIndex, t);
		}
		feed(t, ev.delta, cfg.tailWindow);
		const v = verdict(t, cfg);
		if (!v) return;
		st.cut = true;
		const toolName = ev.partial?.content?.[ev.contentIndex]?.name ?? "";
		st.pending = { what: v, toolName };
		try {
			ctx.abort();
		} catch {
			// abort 绝不能从钩子里抛出去（同 antiloop hardStop）
		}
		ctx.ui.notify(notifyText(st.pending), "error");
	});

	pi.on("agent_settled", async (event, ctx) => {
		const p = st.pending;
		st.pending = null;
		st.cut = false;
		if (!event.aborted) {
			// 干净收场：连续计数归零
			st.retries = 0;
			return;
		}
		if (!p) return; // 用户手动 Esc：不干预
		if (st.retries >= cfg.maxRetries) {
			st.retries = 0;
			ctx.ui.notify(msg("stopped", { n: String(cfg.maxRetries + 1) }), "error");
			return;
		}
		st.retries += 1;
		pi.sendUserMessage(retryMessage(p, st.retries, cfg.maxRetries));
	});
}
