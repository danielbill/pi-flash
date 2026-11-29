/**
 * shell 解析 —— **照 pi 自己的口径解析**，不另发明一套。
 *
 * pi 内建 bash 工具的解析顺序（`vendor/pi/.../docs/shell-aliases.md`、`windows.md`）：
 *   1. 用户配置的 shell 路径
 *   2. Windows：`%ProgramFiles%\Git\bin\bash.exe` → `%ProgramFiles(x86)%\Git\bin\bash.exe`
 *      → `git.exe` 同级的 bash → PATH 上的 `bash.exe`
 *   3. Unix：`/bin/bash` → PATH `bash` → `sh`
 *
 * 为什么必须与 pi 一致：run_async 的命令来自模型，模型写的是 **bash 语法**
 * （`until …; do sleep 2; done`）。若这里落到 cmd.exe，同样的命令在 bash 工具
 * 里能跑、在 run_async 里语法错，模型会以为是任务系统坏了。
 *
 * 覆写：`PF_TASKRUNNER_SHELL`（绝对路径或 PATH 上的名字），排障用。
 */

import { existsSync } from "node:fs";
import { delimiter, join } from "node:path";

let cached: string | undefined;

function firstExisting(paths: string[]): string | undefined {
	for (const p of paths) {
		if (p && existsSync(p)) return p;
	}
	return undefined;
}

function onPath(names: string[]): string | undefined {
	const dirs = (process.env.PATH ?? "").split(delimiter).filter(Boolean);
	for (const name of names) {
		const hit = firstExisting(dirs.map((d) => join(d, name)));
		if (hit) return hit;
	}
	return undefined;
}

function windowsBash(): string | undefined {
	const pf = process.env.ProgramFiles ?? "C:\\Program Files";
	const pf86 = process.env["ProgramFiles(x86)"] ?? "C:\\Program Files (x86)";
	const pinned = firstExisting([join(pf, "Git", "bin", "bash.exe"), join(pf86, "Git", "bin", "bash.exe")]);
	if (pinned) return pinned;
	// git.exe 同级的 bash（Git for Windows 便携安装/自定义盘符）
	const git = onPath(["git.exe", "git"]);
	if (git) {
		const dir = git.slice(0, Math.max(git.lastIndexOf("\\"), git.lastIndexOf("/")));
		const sibling = firstExisting([join(dir, "bash.exe"), join(dir, "..", "bin", "bash.exe")]);
		if (sibling) return sibling;
	}
	return onPath(["bash.exe", "bash"]);
}

/** 解析一次，进程内缓存（spawn 频率 = 任务级，不算热路径，但别每次扫盘）。 */
export function resolveShell(): string {
	if (cached) return cached;
	const override = process.env.PF_TASKRUNNER_SHELL?.trim();
	if (override) {
		cached = override;
		return cached;
	}
	if (process.platform === "win32") {
		cached = windowsBash() ?? process.env.ComSpec ?? "cmd.exe";
		return cached;
	}
	cached = firstExisting(["/bin/bash", "/usr/bin/bash"]) ?? onPath(["bash"]) ?? "/bin/sh";
	return cached;
}

/** 仅测试用：清掉进程级缓存。 */
export function resetShellCache(): void {
	cached = undefined;
}

/** `bash -c <cmd>` / `cmd.exe /d /s /c <cmd>`。 */
export function shellArgs(shell: string, command: string): string[] {
	const base = shell.toLowerCase();
	if (base.endsWith("cmd.exe") || base.endsWith("cmd")) return ["/d", "/s", "/c", command];
	if (base.endsWith("powershell.exe") || base.endsWith("pwsh.exe") || base.endsWith("powershell") || base.endsWith("pwsh")) {
		return ["-NoProfile", "-Command", command];
	}
	return ["-c", command];
}

/** 命令是否跑在 bash 系方言上（`until`/`&&` 语义可用）。T2 的 sleep 守卫读它当放行条件。 */
export function isPosixShell(shell: string): boolean {
	const base = shell.toLowerCase();
	return !(base.endsWith("cmd.exe") || base.endsWith("cmd") || base.includes("powershell") || base.endsWith("pwsh"));
}
