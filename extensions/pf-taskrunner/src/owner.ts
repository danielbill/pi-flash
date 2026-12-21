/**
 * 本 pi 进程的身份（台账 `owner` 字段）：pid + 进程启动时刻。启动时刻挡 PID
 * 复用——重启后的 pi 可能拿到同一个 pid，却绝不是同一个进程。
 * `process.uptime()` 是单调钟，不受系统改时间影响；转成 wall clock 落盘。
 *
 * 用途（2026-12-21 会话 01a296d4）：台账 running 行带 owner 且不是本进程 →
 * 重放时直接判 lost。不探活 pid：Windows 取进程创建时刻要走 PowerShell
 * （~1s/行），而且 pid 复用挡不住；owner 身份是零成本的事实。
 */

let cached: string | null = null;

export function processOwner(): string {
	if (cached) return cached;
	const bootMs = Date.now() - Math.round(process.uptime() * 1000);
	cached = `${process.pid}:${bootMs}`;
	return cached;
}
