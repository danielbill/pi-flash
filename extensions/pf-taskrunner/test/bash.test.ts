import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { outputBytes, readReceiptTail, readTail } from "../src/output.ts";
import { spawnShell, terminateTree, type ShellHandle } from "../src/bash.ts";
import { resolveShell } from "../src/shell.ts";
import { makeTmpDir, nodeDelayedEcho, nodeEcho, nodeFail, waitFor } from "./helpers.ts";

test("spawnShell 直写输出文件，exit 事件带回码", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "a.out");
		// 默认用 resolveShell()（生产同款解析）：Windows 上钉到 Git bash——数值 fd
		// 陷阱正是 Git bash + libuv 组合才触发，测 PATH 上的 WSL bash 会漏网
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		const handle: ShellHandle = spawnShell(nodeEcho("hello-async"), { cwd: dir, outputPath: out, shell });
		const code = await new Promise<number | null>((resolve) => handle.child.on("exit", (c) => resolve(c)));
		assert.equal(code, 0);
		assert.ok(existsSync(out));
		assert.match(readTail(out).text, /hello-async/);
	} finally {
		cleanup();
	}
});

test("失败命令的退出码原样上报（判 failed 的依据）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "b.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		const handle = spawnShell(nodeFail("boom"), { cwd: dir, outputPath: out, shell });
		const code = await new Promise<number | null>((resolve) => handle.child.on("exit", (c) => resolve(c)));
		assert.equal(code, 3);
		assert.match(readTail(out).text, /boom/);
	} finally {
		cleanup();
	}
});

test("readTail 只回尾巴，按字节截断后从换行起解码", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "c.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		// 三行中文：确保按字节截断不会把多字节字符劈开
		const handle = spawnShell(`node -e "console.log('第一行'); console.log('第二行'); console.log('第三行')"`, {
			cwd: dir,
			outputPath: out,
			shell,
		});
		await new Promise<void>((resolve) => handle.child.on("exit", () => resolve()));
		const small = readTail(out, 8);
		assert.equal(small.truncated, true);
		assert.ok(!small.text.includes("\uFFFD"), "不得出现替换字符（半个字符）");
		assert.ok(small.text.length > 0);
		assert.equal(readTail(out, 4096).truncated, false);
	} finally {
		cleanup();
	}
});

test("readReceiptTail：最多回末 N 行（唤醒回执直接带输出尾巴），缺失文件返回 null", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "tail.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		const handle = spawnShell(`node -e "for (let i = 1; i <= 60; i++) console.log('line-' + i)"`, {
			cwd: dir,
			outputPath: out,
			shell,
		});
		await new Promise<void>((resolve) => handle.child.on("exit", () => resolve()));
		const tail = readReceiptTail(out);
		assert.ok(tail);
		const lines = tail.split("\n");
		assert.equal(lines.length, 50);
		assert.equal(lines[0], "line-11");
		assert.equal(lines[49], "line-60");
		assert.equal(readReceiptTail(join(dir, "missing.out")), null);
	} finally {
		cleanup();
	}
});

test("outputBytes 对缺失文件返回 0（任务刚 spawn 时文件可能还没建）", () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		assert.equal(outputBytes(join(dir, "missing.out")), 0);
	} finally {
		cleanup();
	}
});

test("运行中字节数持续增长（updated 行数据源）", async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "d.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		const handle = spawnShell(nodeDelayedEcho("later", 200), { cwd: dir, outputPath: out, shell });
		await waitFor(() => outputBytes(out) > 0, 10_000);
		// 退出事件可能在 waitFor 轮询期间就已发出：先查 exitCode 再挂监听，否则等一个永不再来的事件
		await new Promise<void>((resolve) => {
			if (handle.child.exitCode !== null) resolve();
			else handle.child.once("exit", () => resolve());
		});
	} finally {
		cleanup();
	}
});

/** 等 child exit（可能已经退了：别等一个永不再来的事件）。 */
async function exited(handle: ShellHandle): Promise<void> {
	if (handle.child.exitCode !== null || handle.child.signalCode !== null) return;
	await new Promise<void>((resolve) => handle.child.once("exit", () => resolve()));
}

test("GBK 输出落盘即 UTF-8（输出文件是唯一缓冲，前台回灌 / 台账 tail / 模型 read 都读它）", { skip: process.platform !== "win32", timeout: 20_000 }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "e.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		// node 直接写 GBK 字节（d6d0 cec4 = 中文）：bash / cmd.exe 两种方言都能跑
		const handle = spawnShell(`node -e "process.stdout.write(Buffer.from('d6d0cec40a','hex'))"`, {
			cwd: dir,
			outputPath: out,
			shell,
			fallbackEncoding: "gbk",
		});
		await exited(handle);
		await handle.closed;
		assert.equal(readFileSync(out, "utf8"), "中文\n");
	} finally {
		cleanup();
	}
});

test("无结尾换行的最后一行完整落盘：解码器收口在 sink 关闭之前", { timeout: 20_000 }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "f.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		const handle = spawnShell(`node -e "process.stdout.write('第一行\\n末行没有换行')"`, { cwd: dir, outputPath: out, shell });
		await exited(handle);
		await handle.closed;
		assert.equal(readFileSync(out, "utf8"), "第一行\n末行没有换行");
	} finally {
		cleanup();
	}
});

test("进程被杀后输出文件照常收口", { timeout: 20_000 }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "g.out");
		const shell = process.env.PF_TASKRUNNER_TEST_SHELL ?? resolveShell();
		const handle = spawnShell(`node -e "process.stdout.write('abc'); setTimeout(() => {}, 30000)"`, { cwd: dir, outputPath: out, shell });
		await waitFor(() => outputBytes(out) >= 3);
		// 杀整棵树（生产 stop 同款）：只杀 shell 会把 node 留成孤儿，测试尾大不掉
		terminateTree(handle.pid);
		await exited(handle);
		await handle.closed;
		assert.equal(readFileSync(out, "utf8"), "abc");
	} finally {
		cleanup();
	}
});

test("shell 不存在：spawnShell 同步抛错，不留未处理的 error 事件", { timeout: 20_000 }, async () => {
	const { dir, cleanup } = makeTmpDir();
	try {
		const out = join(dir, "h.out");
		assert.throws(() => spawnShell(nodeEcho("x"), { cwd: dir, outputPath: out, shell: join(dir, "no-such-shell.exe") }));
		// error 事件在这之后才到；没接住的话测试进程会在这里炸
		await new Promise((resolve) => setTimeout(resolve, 200));
	} finally {
		cleanup();
	}
});
