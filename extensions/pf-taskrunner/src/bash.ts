/**
 * shell 进程生命周期（095-1 §4.2）—— `spawn(detached, windowsHide)` 直写输出
 * 文件，终态靠 child `exit` 事件（**无轮询**）。
 *
 * 两个自限（T0 spike 实测，写死在这里别当不变量）：
 * 1. 子进程是 pi 的子进程：Windows 没有进程组级联，pi 被 SIGKILL 时这些 shell
 *    不会收尾 → detached + pid 进台账 + PF 侧探活三件套缺一不可；
 * 2. 崩溃不发 `session_shutdown`，所以这里的所有收尾都只能覆盖「正常退出」。
 */

import { spawn, type ChildProcess } from "node:child_process";
import { closeSync, openSync } from "node:fs";

import { shellArgs } from "./shell.ts";

export interface ShellSpawnOptions {
	cwd: string;
	outputPath: string;
	shell: string;
	env?: NodeJS.ProcessEnv;
}

export interface ShellHandle {
	child: ChildProcess;
	pid: number;
	shell: string;
}

/**
 * stdout/stderr 共用一个 fd 直写文件：永不进内存缓冲、天然保留交错顺序。
 * `detached: true` 让子进程脱离 pi 的进程组/控制台生命周期（Windows 上同时配
 * `windowsHide` 避免弹黑窗）。
 */
export function spawnShell(command: string, options: ShellSpawnOptions): ShellHandle {
	const fd = openSync(options.outputPath, "a");
	try {
		const child = spawn(options.shell, shellArgs(options.shell, command), {
			cwd: options.cwd,
			env: { ...process.env, ...options.env },
			detached: true,
			windowsHide: true,
			stdio: ["ignore", fd, fd],
		});
		if (child.pid === undefined) {
			throw new Error(`failed to spawn shell: ${options.shell}`);
		}
		return { child, pid: child.pid, shell: options.shell };
	} finally {
		// 子进程已 dup 一份；父侧这个 fd 必须关，否则文件句柄泄漏
		closeSync(fd);
	}
}

/** 单调钟毫秒（只看差值，不受系统改时间影响；durationMs 只结算一次）。 */
export function monotonicMs(): number {
	return Number(process.hrtime.bigint() / 1_000_000n);
}

/**
 * 杀整棵进程树。
 *
 * Windows：`taskkill /T /F`——`child.kill()` 只杀 cmd/bash 壳，真正的构建进程
 * 会留在后台（这正是 095-1 要处理的孤儿问题）。POSIX：detached 让子进程成为
 * 进程组组长，`kill(-pid)` 才能连带孙进程。
 */
export function terminateTree(pid: number, options: { graceMs?: number } = {}): void {
	if (!pid || pid <= 0) return;
	if (process.platform === "win32") {
		try {
			const killer = spawn("taskkill", ["/pid", String(pid), "/T", "/F"], {
				windowsHide: true,
				stdio: "ignore",
				detached: true,
			});
			killer.unref();
		} catch {
			/* 进程已经没了：目标达成 */
		}
		return;
	}
	const grace = options.graceMs ?? 5000;
	try {
		process.kill(-pid, "SIGTERM");
	} catch {
		return;
	}
	const timer = setTimeout(() => {
		try {
			process.kill(-pid, "SIGKILL");
		} catch {
			/* 已退：正常 */
		}
	}, grace);
	timer.unref();
}
