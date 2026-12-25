/**
 * PF 模型就地切换扩展（随包分发：机制同 tasks/session_type.ts——dev 直读
 * 本文件、release 落盘 ~/.pi-flash）。
 *
 * 解决的问题（2026-12-25 会话 01a2a7fe 真机）：用户切模型时，长驻 pi 进程
 * 启动时读的 models.dev 目录快照里没有这个新模型，rpc `set_model` 回
 * "Model not found"。PF 原先的兜底是**重绑进程**（close-wait 关旧实例 →
 * 以 --model 重建）——跑着的后台任务被 `session_shutdown(quit)` 的
 * `stopAll()` 一并杀掉，且按设计不发完成通知，agent 挂着死等 13 分钟。
 *
 * 修法：拒绝后不重绑，发 `/pf-model-switch <provider> <id>` 走本扩展——
 * 同进程内「重读本地目录 → 再切」，任务不受影响。
 *
 * 为什么走扩展命令：RPC 没有「刷新目录」命令（rpc-mode.js 全量 case 清单）；
 * 扩展命令经 `prompt("/…")` 触发时 pi 在进入 agent 轮之前同步执行
 * （agent-session.js `// Extension command executed, no prompt to send`），
 * 不进转录、不起 turn、流式期间也能执行。
 *
 * 回传：ctx.ui.setStatus(STATUS_KEY, JSON) 广播（plan_mode.ts 同款契约）。
 * PF 侧按 pending_model 对账后摘掉这条状态（response.rs set_model 臂）。
 *
 * 刷新只重读本地（allowNetwork:false）：不联网、瞬时完成；手选模型已在
 * 本地目录缓存里（菜单就是从它渲染的），只是老进程没重读。
 */

import type { ExtensionAPI, Model } from "@earendil-works/pi-coding-agent";

/** ext→PF 状态广播键（PF 侧 crates/app/src/session/runtime/model_switch.rs 同名常量） */
export const STATUS_KEY = "pf-model-switch";

/** 命令行格式：`/pf-model-switch <provider> <modelId>`（模型 id 可能含 `/`，按首个空格切） */
export const COMMAND = "pf-model-switch";

type SwitchOutcome =
	| { v: 1; ok: true; provider: string; model: string }
	| { v: 1; ok: false; provider: string; model: string; reason: "not-found" | "no-auth" | "error"; detail?: string };

function broadcast(ui: { setStatus(key: string, value: string): void }, outcome: SwitchOutcome): void {
	try {
		ui.setStatus(STATUS_KEY, JSON.stringify(outcome));
	} catch {
		// 广播尽力而为：失败时 PF 侧按超时退回原路径（报错/重绑）
	}
}

/** 在可用目录里找模型；找到返回 Model，没找到返回 undefined。 */
function findModel(models: Model<any>[], provider: string, id: string): Model<any> | undefined {
	return models.find((m) => m.provider === provider && m.id === id);
}

export default function modelSwitchExtension(pi: ExtensionAPI): void {
	pi.registerCommand(COMMAND, {
		description: "重读本进程的模型目录并就地切换（PF 模型选择器在 set_model 被拒时调用）",
		handler: async (args, ctx) => {
			const rest = args.trim();
			const sp = rest.indexOf(" ");
			const provider = sp === -1 ? rest : rest.slice(0, sp);
			const model = sp === -1 ? "" : rest.slice(sp + 1).trim();
			if (!provider || !model) {
				broadcast(ctx.ui, { v: 1, ok: false, provider, model, reason: "error", detail: "用法: /pf-model-switch <provider> <modelId>" });
				return;
			}
			let target: Model<any> | undefined;
			try {
				// 同进程重读本地目录（models.json + 缓存）。这一步是整个扩展
				// 存在的理由：老进程的快照在 spawn 时定型，此后永不重读。
				await ctx.modelRegistry.refresh({ allowNetwork: false });
				target = findModel(ctx.modelRegistry.getAvailable(), provider, model);
			} catch (e) {
				broadcast(ctx.ui, { v: 1, ok: false, provider, model, reason: "error", detail: String((e as Error)?.message ?? e) });
				return;
			}
			if (!target) {
				// 刷新后仍不在目录：真的没有这个模型（拼写错/已下架/被会话作用域挡住）
				broadcast(ctx.ui, { v: 1, ok: false, provider, model, reason: "not-found" });
				return;
			}
			try {
				// setModel 在扩展 API 根对象上（ExtensionActions），不在 handler 的
				// ctx 上（ExtensionContextActions 没有；2026-12-25 真机冒烟抓到
				// `ctx.setModel is not a function`，单测字符串契约测不出）
				const switched = await pi.setModel(target);
				// pi.setModel 返回 false = 该商没有可用凭据（pi 侧 checkAuth 未过）
				broadcast(ctx.ui, { v: 1, ok: switched, provider, model, ...(switched ? {} : { reason: "no-auth" as const }) });
			} catch (e) {
				broadcast(ctx.ui, { v: 1, ok: false, provider, model, reason: "error", detail: String((e as Error)?.message ?? e) });
			}
		},
	});
}
