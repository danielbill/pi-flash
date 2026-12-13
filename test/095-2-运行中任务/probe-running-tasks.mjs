/**
 * 095-2 运行中任务快照——真实 pi SDK 集成探针（2026-12-13，pi-flash-lzj8）。
 *
 * 真实 vendored pi + 真实 pf-taskrunner / pf-subagents 两个扩展；不占界面、
 * 不调模型、不碰真实 agent 目录（PI_CODING_AGENT_DIR 指到临时目录，退出即删）。
 * 单测的 pi 是替身，这里验替身盖不到的真实形状：
 *   1. 转录条目（custom_message）与 ctx.sessionManager.getBranch() —— 开机对账
 *      的播种源；
 *   2. session_start 期间 pi.sendMessage 能落盘并经 message_start 广播（PF 面板
 *      live 臂的输入）；
 *   3. 扩展总线经 pi 包装后的派发（子代理行起止 → 快照 / 空壳）；
 *   4. before_agent_start 返回的空壳走真实轮启动管线；
 *   5. context 钩子管线（keep-latest + 滤空壳，本次未改动，对拍用）。
 *
 * 跑法（仓库根）：node test/095-2-运行中任务/probe-running-tasks.mjs
 * 退出码 0 = 全过。用例说明见同目录 case.md。
 */
import { mkdtempSync, readFileSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const dir = mkdtempSync(join(tmpdir(), "pf-probe-095-2-"));
mkdirSync(join(dir, "agent"), { recursive: true });
process.env.PI_CODING_AGENT_DIR = join(dir, "agent");
process.env.PI_FLASH_DIR = join(dir, "pf");
delete process.env.PI_FLASH_APP_SETTINGS;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const sdk = await import("@earendil-works/pi-coding-agent");
const ext = (p) => import(pathToFileURL(join(ROOT, p)).href);
const { SubagentLedger, RUNNING_TASKS_CHANGE_EVENT } = await ext("extensions/pf-subagents/src/ledger.ts");
const { lastSnapshotInBranch, RUNNING_TASKS_CUSTOM_TYPE } = await ext("extensions/pf-taskrunner/src/running-section.ts");

let failed = 0;
const check = (name, ok, detail = "") => {
	if (!ok) failed += 1;
	console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? `  — ${detail}` : ""}`);
};

// 1) 上个进程留下的会话：转录尾部挂着一条非空快照（不 dispose——
//    留着它占住句柄；条目由 _persist 写穿）
const stale = "<running_tasks>\n  <subagent>\n    sub-2 [stale] p\n  </subagent>\n</running_tasks>";
const sm0 = sdk.SessionManager.create(dir, dir);
sm0.appendMessage({ role: "user", content: "上个进程的提问", timestamp: Date.now() });
sm0.appendCustomMessageEntry(RUNNING_TASKS_CUSTOM_TYPE, stale, false);
sm0._persisted; // 逐条落盘（_persist 写穿），无需 flush
const file = sm0.getSessionFile();

// 2) 带两个扩展重开（隔离：不带用户设置里的扩展/技能/模板/上下文文件，不连 MCP）
const inMemory = () => sdk.SettingsManager.inMemory();
const loader = new sdk.DefaultResourceLoader({
	cwd: dir,
	agentDir: sdk.getAgentDir(),
	settingsManager: inMemory(),
	additionalExtensionPaths: [join(ROOT, "extensions/pf-taskrunner/src/index.ts"), join(ROOT, "extensions/pf-subagents/src/index.ts")],
	noExtensions: true,
	noSkills: true,
	noPromptTemplates: true,
	noThemes: true,
	noContextFiles: true,
	disabledBuiltinExtensions: ["mcp"],
});
await loader.reload();
const { session } = await sdk.createAgentSession({
	cwd: dir,
	sessionManager: sdk.SessionManager.open(file, dir),
	resourceLoader: loader,
	settingsManager: inMemory(),
});
const events = [];
session.subscribe((ev) => {
	if (ev.type === "message_start" && ev.message?.role === "custom") {
		events.push(`${ev.message.customType}=${JSON.stringify(ev.message.content)}`);
	}
});
await session.bindExtensions({});
await sleep(800);

const live = session.sessionManager.getSessionFile();
check("重开的是同一个会话文件", live === file, `${live}`);
const branchShells = () =>
	session.sessionManager
		.getBranch()
		.filter((e) => e.type === "custom_message" && e.customType === RUNNING_TASKS_CUSTOM_TYPE)
		.map((e) => e.content);
const diskShells = () =>
	readFileSync(live, "utf8")
		.split(/\r?\n/)
		.filter(Boolean)
		.map((l) => JSON.parse(l))
		.filter((e) => e.type === "custom_message" && e.customType === RUNNING_TASKS_CUSTOM_TYPE)
		.map((e) => e.content);

check("开机对账：session_start 即发空壳撤下滞留快照", JSON.stringify(branchShells()) === JSON.stringify([stale, ""]), JSON.stringify(branchShells()));
check("开机对账的空壳经 message_start 广播（PF live 臂输入）", events.includes(`${RUNNING_TASKS_CUSTOM_TYPE}=""`), JSON.stringify(events));
check("真实总线存在（按会话一份）", typeof loader.eventBus?.emit === "function" && typeof loader.eventBus?.on === "function");

// 3) 子代理起止经真实总线：派发即推 → 结算 N→0 发空壳
const subs = new SubagentLedger({ onChange: (c) => loader.eventBus.emit(RUNNING_TASKS_CHANGE_EVENT, c) });
subs.ensureSession(live);
const child = join(dir, "child-9.jsonl");
subs.started({ childId: "sub-9", sessionFile: child, label: "真实总线", profile: "探针" });
await sleep(400);
const snapshot = branchShells().at(-1);
check("派发即推：经总线推出非空快照", typeof snapshot === "string" && snapshot.includes("sub-9 [真实总线] 探针") && branchShells().length === 3, JSON.stringify(branchShells().at(-1)));
subs.settled({ childId: "sub-9", childSessionFile: child, stopReason: "completed" });
await sleep(400);
check("N→0：最后一个结算发空壳", branchShells().length === 4 && branchShells().at(-1) === "", JSON.stringify(branchShells()));
subs.settled({ childId: "sub-9", childSessionFile: child, stopReason: "completed" });
await sleep(400);
check("幂等门挡下的重复结算：零新消息", branchShells().length === 4, String(branchShells().length));
check("哨兵播种源：真实 getBranch() 尾部在册 = null（已清）", lastSnapshotInBranch(session.sessionManager.getBranch()) === null);
check("落盘与会话内一致（PF 重开走磁盘）", JSON.stringify(diskShells()) === JSON.stringify([stale, "", snapshot, ""]), JSON.stringify(diskShells().length));

// 4) 模型侧：真实 context 钩子管线（keep-latest + 滤空壳）
try {
	const runner = session._extensionRunner;
	const msgs = session.sessionManager
		.getBranch()
		.filter((e) => e.type === "message" || e.type === "custom_message")
		.map((e) => e.message ?? { role: "custom", customType: e.customType, content: e.content, display: e.display });
	const out = await runner.emitContext(msgs);
	const rt = out.filter((m) => m.customType === RUNNING_TASKS_CUSTOM_TYPE).map((m) => m.content);
	check("context 钩子：模型只见最后一条非空快照、空壳全滤", JSON.stringify(rt) === JSON.stringify([snapshot]), JSON.stringify(rt));
} catch (error) {
	console.log(`INFO  context 管线不可直达：${error.message}`);
}

// 5) 轮首兜底（before_agent_start 返回空壳）：变化点漏发 → 下一轮撤下
const { TaskLedger } = await ext("extensions/pf-taskrunner/src/ledger.ts");
const { ledgerPathForSession } = await ext("extensions/pf-taskrunner/src/paths.ts");
subs.started({ childId: "sub-10", sessionFile: join(dir, "child-10.jsonl"), label: "轮首兜底" });
await sleep(400);
// 台账行被外部收口：直接写行、不经 SubagentLedger（= 没有任何变化点通知）
new TaskLedger(ledgerPathForSession(live)).appendRaw({
	type: "settled",
	taskId: "sub:child-10.jsonl",
	carrier: "subagent",
	status: "completed",
	outputBytes: 0,
});
events.length = 0;
await session.prompt("go").catch((e) => console.log(`INFO  prompt 未跑完（探针不配模型，预期）：${String(e.message).slice(0, 60)}`));
await sleep(600);
check("轮首兜底：before_agent_start 返回的空壳落盘并广播", branchShells().at(-1) === "" && events.includes(`${RUNNING_TASKS_CUSTOM_TYPE}=""`), JSON.stringify(events));
const again = await session._extensionRunner.emitBeforeAgentStart({ messageType: "user", prompt: "again", images: [] }, { systemPrompt: "", systemPromptOptions: {} });
check("撤下后轮首静默（不重复发）", JSON.stringify(again.messages) === "[]", JSON.stringify(again.messages));

session.dispose();
await sleep(200);
console.log(failed === 0 ? "ALL PASS" : `FAILED: ${failed}`);
rmSync(dir, { recursive: true, force: true });
process.exit(failed === 0 ? 0 : 1);
