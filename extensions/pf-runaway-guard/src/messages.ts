/**
 * pf-runaway-guard 的用户/模型可见文案——唯一出口，不许在逻辑里写死。
 *
 * zh-CN 为源（同 PF i18n 习惯），en 备齐。语言取 `PI_FLASH_LANG`
 * （PF 起 pi 时带出；CLI 直跑缺省 zh-CN）。规则名、工具名等机器值不进这里。
 */

export type Lang = "zh-CN" | "en";

export function currentLang(): Lang {
	return process.env.PI_FLASH_LANG === "en" ? "en" : "zh-CN";
}

/** 文案键表。{var} 为插值占位。 */
const T = {
	retryPrefix: {
		"zh-CN": "[runaway-guard] 上一个工具调用{tool}的参数输出失控：{what}，已被自动中止。\n请重新执行这一步。",
		en: "[runaway-guard] The previous tool call{tool} produced a runaway argument stream: {what}. It was aborted automatically.\nPlease retry this step.",
	},
	retryCount: { "zh-CN": "（第 {n}/{max} 次重试）", en: " (retry {n}/{max})" },
	retryLast: { "zh-CN": "（第 {n}/{max} 次重试，再失控将停止）", en: " (retry {n}/{max}; will stop if it runs away again)" },
	notify: { "zh-CN": "runaway-guard: 已中止——{tool} 参数{what}，累计 {detail}", en: "runaway-guard: aborted — {tool} args {what}, {detail} total" },
	whatWs: { "zh-CN": "空白复读", en: "whitespace runaway" },
	whatSize: { "zh-CN": "超限", en: "oversized" },
	wsDetail: { "zh-CN": "累计 {bytes}，最近一段空白占比 {ratio}%", en: "{bytes} total, {ratio}% whitespace in the recent tail" },
	sizeDetail: { "zh-CN": "累计 {bytes}", en: "{bytes} total" },
	stopped: {
		"zh-CN": "runaway-guard: 连续 {n} 次失控，已停止——请检查模型或手动重试",
		en: "runaway-guard: {n} runaways in a row, stopped — check the model or retry manually",
	},
	toolCall: { "zh-CN": "工具调用", en: "tool call" },
} as const;

export type MsgKey = keyof typeof T;

/** 取文案并插值；变量缺失原样留空。 */
export function msg(key: MsgKey, vars: Record<string, string> = {}, lang: Lang = currentLang()): string {
	let s: string = T[key][lang];
	for (const [k, v] of Object.entries(vars)) s = s.replaceAll(`{${k}}`, v);
	return s;
}
