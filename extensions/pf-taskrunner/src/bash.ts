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
import { closeSync, createWriteStream, openSync } from "node:fs";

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
 * stdout/stderr 落盘策略按平台分流（095-1 §4.2）：
 * - POSIX：fd 直写文件——永不进内存缓冲、天然保留交错顺序；
 * - Windows：**数值 fd 进 stdio 不可用**（libuv 只保证 0/1/2 索引；2025-11-29
 *   实测 Git bash + `openSync` fd：`sleep 30 && echo` 能跑满 30s 但 0B 落盘、
 *   exit=1——子进程拿到坏句柄，所有写 stdout 的命令 EBADF）。改用 pipe 由父侧
 *   泵入同一文件；代价是 stdout/stderr 交错顺序不再严格（两根独立管道）。
 * `detached: true` 让子进程脱离 pi 的进程组/控制台生命周期（Windows 上同时配
 * `windowsHide` 避免弹黑窗）。
 */
export function spawnShell(command: string, options: ShellSpawnOptions): ShellHandle {
	const child = process.platform === "win32"
		? spawnWithPipedOutput(command, options)
		: spawnWithDirectFd(command, options);
	if (child.pid === undefined) {
		throw new Error(`failed to spawn shell: ${options.shell}`);
	}
	return { child, pid: child.pid, shell: options.shell };
}

function spawnWithDirectFd(command: string, options: ShellSpawnOptions): ChildProcess {
	const fd = openSync(options.outputPath, "a");
	try {
		return spawn(options.shell, shellArgs(options.shell, command), {
			cwd: options.cwd,
			env: { ...process.env, ...options.env },
			detached: true,
			windowsHide: true,
			stdio: ["ignore", fd, fd],
		});
	} finally {
		// 子进程已 dup 一份；父侧这个 fd 必须关，否则文件句柄泄漏
		closeSync(fd);
	}
}

function spawnWithPipedOutput(command: string, options: ShellSpawnOptions): ChildProcess {
	const sink = createWriteStream(options.outputPath, { flags: "a" });
	// 写盘失败无能为力（任务照常结算），但绝不能让 unhandled error 打崩 pi
	sink.on("error", () => {});
	const child = spawn(options.shell, shellArgs(options.shell, command), {
		cwd: options.cwd,
		env: { ...process.env, ...options.env },
		detached: true,
		windowsHide: true,
		stdio: ["ignore", "pipe", "pipe"],
	});
	// 两根管都枯了再收口 sink（exit 之后 close 才到）
	let open = 0;
	const settle = () => {
		open -= 1;
		if (open <= 0) sink.end();
	};
	if (child.stdout) {
		open += 1;
		child.stdout.pipe(sink, { end: false });
		child.stdout.once("close", settle);
	}
	if (child.stderr) {
		open += 1;
		child.stderr.pipe(sink, { end: false });
		child.stderr.once("close", settle);
	}
	child.once("error", () => {
		open = 0;
		sink.end();
	});
	return child;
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
