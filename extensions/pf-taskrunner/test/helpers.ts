import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export function makeTmpDir(): { dir: string; cleanup: () => void } {
	const dir = mkdtempSync(join(tmpdir(), "pf-taskrunner-"));
	return {
		dir,
		cleanup: () => {
			try {
				rmSync(dir, { recursive: true, force: true });
			} catch {
				/* Windows 句柄未及时释放时留在 temp 里，不影响断言 */
			}
		},
	};
}

export async function waitFor(predicate: () => boolean, timeoutMs = 10_000, stepMs = 25): Promise<void> {
	const deadline = Date.now() + timeoutMs;
	while (Date.now() < deadline) {
		if (predicate()) return;
		await new Promise((resolve) => setTimeout(resolve, stepMs));
	}
	throw new Error(`waitFor timed out after ${timeoutMs}ms`);
}

/** node 表达式命令：bash / cmd.exe 两种方言都能跑，测试不绑死 shell。 */
export function nodeEcho(text: string): string {
	return `node -e "console.log('${text}')"`;
}

export function nodeDelayedEcho(text: string, delayMs: number): string {
	return `node -e "setTimeout(() => console.log('${text}'), ${delayMs})"`;
}

export function nodeFail(message: string): string {
	return `node -e "console.error('${message}'); process.exit(3)"`;
}
