/**
 * 095-1-T0 探针：pi 扩展能力边界实测（结论表见 docs/agents/pi-rpc.md「扩展能力边界」）。
 *
 * 只读探针：不注册工具、不发消息，只把「加载期 / 会话启动 / 退出」三处观测写进日志，
 * 用来证明第 2、3、4 项能力真实可跑（第 1、5 项由生产代码 pf-subagents 与 transcript 实证）。
 *
 * 复跑命令见同目录 spike.md。
 */
import { spawn } from "node:child_process";
import { appendFileSync } from "node:fs";

const LOG = process.env.PF_PROBE_LOG ?? "tmp/probe-ext.log";
const log = (line: string) => appendFileSync(LOG, `${line}\n`);

export default function probe(pi: any) {
	// 第 2 项：node 内建模块在 `-e` 载入的扩展里可用
	log(`load: spawn=${typeof spawn}`);

	pi.on("session_start", (event: any, ctx: any) => {
		// 第 3 项：会话文件路径 / 目录 / cwd / sessionId
		const sm = ctx.sessionManager;
		log(
			`session_start reason=${event.reason} sessionFile=${sm.getSessionFile()} sessionDir=${sm.getSessionDir()} cwd=${sm.getCwd()} sessionId=${sm.getSessionId()}`,
		);
	});

	// 第 4 项：优雅退出（SIGTERM / stdin EOF / Ctrl+C）都会发这个事件；
	// SIGKILL 不会——那正是台账 running 条目靠 pid 探活判 lost 的原因。
	pi.on("session_shutdown", (event: any) => log(`session_shutdown reason=${event.reason}`));
}
