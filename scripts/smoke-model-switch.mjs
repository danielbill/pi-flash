// 冒烟：真 pi 进程 + model_switch.ts 扩展，验证 /pf-model-switch 端到端。
// 用法（仓库根）：node scripts/smoke-model-switch.mjs [provider] [modelId]
//
// 背景：2026-12-25 真机冒烟抓到 `ctx.setModel is not a function`——setModel 在
// pi 根对象（ExtensionActions）上，不在 handler 的 ctx 上；单测字符串契约测不出。
// 以后升级 vendor/pi 或改 model_switch.ts，跑一次这个（pi-link 升级复核清单项）。
//
// 注意（pi 1.11.0 RPC）：没有 ready 消息；广播 = extension_ui_request/setStatus，
// 先于 prompt 回执到达；回执 data.disposition="handled"。
// 只读冒烟：refresh(allowNetwork:false) 只重读本地，不写任何用户文件。
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import path from "node:path";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const PI = path.join(REPO, "vendor/pi/node_modules/@earendil-works/pi-coding-agent");
const EXT = path.join(REPO, "crates/app/src/session/model_switch.ts");
const [provider = "zai", model = "glm-5.3-flash"] = process.argv.slice(2);

const child = spawn(process.execPath, [path.join(PI, "dist/cli.js"), "--mode", "rpc", "-e", EXT], {
	cwd: REPO,
});
const rl = createInterface({ input: child.stdout });
const t0 = Date.now();
const ts = () => `+${((Date.now() - t0) / 1000).toFixed(2)}s`;
const send = (o) => child.stdin.write(JSON.stringify(o) + "\n");
const NOISE = new Set(["usage", "mcp", "pi-channels", "antiloop"]);
let phase = 0, done = false, okCount = 0, failCount = 0;

const finish = (code) => {
	if (done) return;
	done = true;
	console.log(`\n[exit ${code}] ok=${okCount} fail=${failCount}`);
	child.kill();
	setTimeout(() => process.exit(code), 300);
};
setTimeout(() => { console.log("[timeout] 40s"); finish(3); }, 40_000);

// 断言：广播形状 + 期望结果
const expectOutcome = (label, text, wantOk, wantReason) => {
	let o; try { o = JSON.parse(text); } catch { failCount++; console.log(`  ❌ ${label}: 广播不是 JSON: ${text.slice(0, 200)}`); return; }
	const good = o.v === 1 && o.ok === wantOk && (wantReason === undefined ? o.reason === undefined : o.reason === wantReason)
		&& o.provider === provider;
	if (good) { okCount++; console.log(`  ✅ ${label}: ${text.slice(0, 160)}`); }
	else { failCount++; console.log(`  ❌ ${label}: 期望 ok=${wantOk} reason=${wantReason}，实得 ${text.slice(0, 200)}`); }
};

rl.on("line", (l) => {
	let m; try { m = JSON.parse(l); } catch { return; }
	if (m.type === "extension_ui_request" && m.method === "setStatus") {
		if (m.statusKey === "pf-model-switch") {
			console.log(ts(), "pf-model-switch 广播");
			// 按到达顺序对应三条命令
			if (phase === 1) expectOutcome("存在的模型", m.statusText, true);
			else if (phase === 2) expectOutcome("不存在的模型", m.statusText, false, "not-found");
			else if (phase === 3) expectOutcome("用法错误", m.statusText, false, "error");
		} else if (!NOISE.has(m.statusKey)) {
			console.log(ts(), "其他广播:", m.statusKey);
		}
		return;
	}
	if (m.type === "response" && m.id === "s") {
		console.log(ts(), "new_session ok:", m.success);
		// ① 存在的模型 → ok:true
		phase = 1;
		send({ id: "c1", type: "prompt", message: `/pf-model-switch ${provider} ${model}` });
		setTimeout(() => {
			// ② 不存在的模型 → not-found
			phase = 2;
			send({ id: "c2", type: "prompt", message: `/pf-model-switch ${provider} no-such-model-xyz` });
		}, 2000);
		setTimeout(() => {
			// ③ 用法错误（缺 modelId）→ error
			phase = 3;
			send({ id: "c3", type: "prompt", message: `/pf-model-switch ${provider}` });
		}, 4000);
		setTimeout(() => finish(failCount ? 1 : 0), 6000);
		return;
	}
	if (m.type === "response" && m.id?.startsWith("c")) {
		console.log(ts(), `${m.id} 回执: success=${m.success} disposition=${m.data?.disposition}${m.error ? " error=" + m.error : ""}`);
		if (m.data?.disposition !== "handled") failCount++;
	}
});
child.stderr.on("data", (d) => {
	const s = d.toString();
	if (/pf-model-switch|model_switch|TypeError|ReferenceError/.test(s)) console.log("[stderr]", s.trim().slice(0, 400));
});
child.on("exit", (code) => { console.log("pi 退出 code=", code); if (!done) process.exit(4); });
send({ id: "s", type: "new_session" });
