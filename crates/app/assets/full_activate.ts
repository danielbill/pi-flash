import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

/** 档位 → 允许声明的工具（034 档位表）。present_plan 不在表里：它是计划
 * 模式（菜单第四项，与三档正交）的叠加态，勾了才追加。 */
const PRESETS: Record<string, string[]> = {
	"read-only": ["read", "grep", "find", "ls"],
	default: ["read", "bash", "edit", "write"],
};
const PLAN_TOOL = "present_plan";
const ENTRY_TYPE = "pf-tools-preset";
const STATUS_KEY = "pf-tools-preset";
const CONTEXT_TYPE = "pf-preset-context";

/** 档位显示名（注入文案用；与 PF 菜单档名同口径） */
const LABELS: Record<string, string> = {
	"read-only": "Read-only",
	default: "Default",
	custom: "Full+",
};

type Preset = { preset: string; restore: string[] | null };

/**
 * 工具档位闸门（034 R7，2026-12-07 架构重做）。
 *
 * 三档单一 spawn 形状；档位是**会话状态**，存 pi custom entry
 * `pf-tools-preset`（机制同 plan_mode.ts 的 `pf-plan-mode`：每会话文件
 * 独立、共车天然隔离、冷启动自动恢复）。本扩展在 session_start 与每轮
 * before_agent_start 把 active 集对齐到档位表——进程不重启、会话不
 * resume、树不分叉。
 *
 * - read-only / default：active = 档位表（+ 计划态的 present_plan）。
 *   表外一律不声明（MCP、子代理、压缩、插件工具——对模型不可见不可调）。
 *   进入时把当前 active 集存为 `restore`（pi 官方 examples/extensions/preset.ts
 *   同法：进预设存原状、退预设还原）。
 * - custom（全量+）：`setActiveTools(restore)` 还原进限制档之前的集（含
 *   注册即激活的插件/MCP 工具）；restore 为 null（从未进过限制档）则不干预。
 *
 * 通道契约（PF 消费）：
 * - PF→ext：`"/pf-preset <key>"`——切档，立即对齐 + 广播 + 置首轮告知。
 * - ext→PF：`ctx.ui.setStatus("pf-tools-preset", key)` 广播当前档位。
 * - ext→model：切档后首轮 `before_agent_start` 注入两行告知（customType
 *   `pf-preset-context`，display:false；`context` 钩子过滤历史不累积）。
 *   冷启动/切会话不算切换，不注入。PF 侧三个消息 ingest 点按 customType 跳过渲染。
 *
 * 为什么每轮都压：MCP 连接期逐个 registerTool 会把新 direct 工具激活进
 * active；/tree、tool_search 载入、扩展自管 setActiveTools 都会改写它。
 */
export default function (pi: ExtensionAPI) {
	let state: Preset = { preset: "custom", restore: null };
	/** 切档后首轮注入的档位告知（用户定稿两行；不切不注入，注入一次即清） */
	let pendingNotice: string | null = null;

	function broadcast(ctx: ExtensionContext): void {
		try {
			ctx.ui.setStatus(STATUS_KEY, state.preset);
		} catch {
			// 广播失败不阻断本地状态（PF 侧下次 session_start 广播会补齐）
		}
	}

	function persist(ctx: ExtensionContext): void {
		// 走 ctx.sessionManager 直写：命令 handler 里 pi.appendEntry 的 runtime
		// action 未绑定会抛错（RPC 模式实测，plan_mode.ts 前科），语义等价。
		try {
			ctx.sessionManager.appendCustomEntry(ENTRY_TYPE, state);
		} catch {
			// 落盘失败只影响跨重启恢复；本轮 active 集已对齐
		}
	}

	function allowed(): string[] | null {
		return PRESETS[state.preset] ?? null;
	}

	function applyPreset(): void {
		const allowedNow = allowed();
		if (!allowedNow) return; // custom：不干预（每轮还原会把新注册的插件/MCP 工具压掉）
		const active = pi.getActiveTools();
		const next = [...allowedNow];
		if (active.includes(PLAN_TOOL)) next.push(PLAN_TOOL);
		if (next.length === active.length && next.every((n, i) => n === active[i])) return;
		pi.setActiveTools(next);
	}

	pi.on("session_start", (_event: unknown, ctx: ExtensionContext) => {
		state = { preset: "custom", restore: null };
		try {
			const entries = ctx.sessionManager.getEntries() as Array<{
				type: string;
				customType?: string;
				data?: Preset;
			}>;
			const last = entries
				.filter((e) => e.type === "custom" && e.customType === ENTRY_TYPE)
				.pop();
			if (last?.data && typeof last.data.preset === "string") {
				state = {
					preset: last.data.preset,
					restore: Array.isArray(last.data.restore) ? last.data.restore : null,
				};
			}
		} catch {
			// 读不到条目按全量+ 处理
		}
		applyPreset();
		// custom 冷启动必须还原：transcript 恢复的 active 可能是上个进程的
		// 限制档集（_restoreToolsFromTranscript 取最后 system 消息的 tools），
		// 不还原就卡只读。运行期 custom 不干预（见 applyPreset）。
		if (!allowed() && state.restore) pi.setActiveTools(state.restore);
		broadcast(ctx);
	});

	pi.on("before_agent_start", (event: { messageType?: string }) => {
		applyPreset();
		// 切档告知（bd pi-flash-gbl4）：档位是会话状态，模型只能从工具声明
		// 差异间接推断——切档后首轮明说一句。工具列表不重复列（工具声明
		// 本就在上下文里）。只注入一次，不累积。
		if (pendingNotice && event.messageType === "user") {
			const content = pendingNotice;
			pendingNotice = null;
			return { message: { customType: CONTEXT_TYPE, display: false, content } };
		}
		return;
	});

	// ---- 历史告知不进上下文（plan_mode.ts 同款清理）----
	pi.on("context", async (event: { messages: unknown[] }) => {
		return {
			messages: event.messages.filter(
				(m) => (m as { customType?: string }).customType !== CONTEXT_TYPE,
			),
		};
	});

	pi.registerCommand("pf-preset", {
		description: "Set PF tool preset (read-only | default | custom)",
		handler: async (args, ctx) => {
			const key = (args ?? "").trim().toLowerCase();
			if (!PRESETS[key] && key !== "custom") {
				ctx.ui.notify(`pf-preset: unknown preset "${key}"`);
				return;
			}
			if (key === state.preset) {
				// 同档重申：仍压一遍 + 广播（调用方可当 before_agent_start 的等价物）
				applyPreset();
				broadcast(ctx);
				return;
			}
			// custom→限制档：存当前 active 作为退出时的还原点（pi 官方 preset.ts 同法）
			if (PRESETS[key] && !allowed()) state.restore = pi.getActiveTools();
			state.preset = key;
			persist(ctx);
			pendingNotice = `Toolset switched.\nCurrent preset: ${LABELS[key] ?? key}.`;
			if (!allowed()) {
				// 限制档→custom：还原进限制档之前的集（含注册即激活的插件/MCP 工具）；
				// restore 为 null = 从未进过限制档，不干预
				if (state.restore) pi.setActiveTools(state.restore);
			} else {
				applyPreset();
			}
			broadcast(ctx);
		},
	});
}
