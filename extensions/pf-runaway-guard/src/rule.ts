/**
 * 护栏规则扩展点——pf-runaway-guard 的宿主契约。
 *
 * 插件定位：**Agent 输出护栏**（不是一次性的空白复读补丁）。宿主
 * （src/index.ts）统一负责：逐 delta 采样 → 依次问规则 → 命中即
 * `ctx.abort()` → 通知人 → `agent_settled` 时告知模型重做（有上限）。
 * 规则只做一件事：看客观信号，回答"这一段输出是不是坏了"。
 *
 * 以后 Agent 输出的各类失控/错误（乱码、重复调用、越界……）都写成
 * 一条 [`GuardRule`] 加进 `src/rules.ts` 的 `DEFAULT_RULES`。
 */

/** 规则命中：宿主据此拼文案、掐流、重试。 */
export interface GuardHit {
	/** 机器可读的规则类别名（如 "whitespace" / "size"）。 */
	readonly rule: string;
	/** 短标签，通知文案用（如 "空白复读" / "超限"）。 */
	readonly label: string;
	/** 事实描述，重试文案用（如 "累计 1.1 KB，最近一段空白占比 100%"）。 */
	readonly detail: string;
}

/** 一次采样的全部事实（宿主按 contentIndex 分账，规则不持状态）。 */
export interface GuardSample {
	readonly contentIndex: number;
	readonly toolName: string;
	/** 当前工具调用累计字符数（宿主已把本次 delta 算进去）。 */
	readonly bytes: number;
	/** 最近 tailWindow 个字符（宿主维护的滑动窗口）。 */
	readonly tail: string;
	/** 本次增量。 */
	readonly delta: string;
}

export interface GuardRule {
	readonly name: string;
	/** 每个 toolcall_delta 调一次；命中返回 hit，未命中返回 null。 */
	check(sample: GuardSample): GuardHit | null;
}
