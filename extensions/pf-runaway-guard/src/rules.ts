/**
 * 护栏规则清单。以后加护栏 = 写一个 GuardRule 追加进 DEFAULT_RULES。
 *
 * 目前第一条（也是唯一一条）：工具参数流失控——空白复读 / 累计超限。
 * 判定数学全在 detect.ts（单测直接钉阈值）。
 */

import { DEFAULT_THRESHOLDS, fmtBytes, verdict, type Thresholds } from "./detect.ts";
import type { GuardRule } from "./rule.ts";

/**
 * 规则：参数流失控。
 * - 空白复读：累计 ≥ softTotal 且尾窗口空白占比 ≥ tailWsRatio；
 * - 超限：累计 ≥ hardTotal（不看内容，兜底非空白复读）。
 */
export function runawayRule(cfg: Thresholds = DEFAULT_THRESHOLDS): GuardRule {
	return {
		name: "runaway",
		check(s) {
			const v = verdict({ bytes: s.bytes, tail: s.tail }, cfg);
			if (!v) return null;
			if (v.kind === "whitespace") {
				return {
					rule: "whitespace",
					label: "空白复读",
					detail: `累计 ${fmtBytes(v.bytes)}，最近一段空白占比 ${Math.round(v.tailWsRatio * 100)}%`,
				};
			}
			return { rule: "size", label: "超限", detail: `累计 ${fmtBytes(v.bytes)}` };
		},
	};
}

/** 默认规则清单（宿主按顺序问，先命中先赢）。 */
export const DEFAULT_RULES: readonly GuardRule[] = [runawayRule()];
