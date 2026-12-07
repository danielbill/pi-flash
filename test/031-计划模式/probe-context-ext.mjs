// 探针伴生扩展：context 钩子里统计 pf-plan-context / pf-preset-context 条数，
// 经 appendEntry("pf-probe-ctx") 落盘——驱动侧 get_entries 断言「历史提醒不进
// 上下文」。本扩展挂在 plan_mode / gate **之后**（-e 顺序）→ 看到的是它们过滤后
// 的消息列表。
export default function probeContextExt(pi) {
	let n = 0;
	pi.on("context", async (event) => {
		const msgs = event.messages ?? [];
		const plan = msgs.filter((m) => m.customType === "pf-plan-context").length;
		const preset = msgs.filter((m) => m.customType === "pf-preset-context").length;
		const users = msgs.filter((m) => m.role === "user").length;
		n += 1;
		pi.appendEntry("pf-probe-ctx", { n, plan, preset, users });
		return;
	});
}
