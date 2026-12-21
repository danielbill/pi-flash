// test/032-会话消息面板 表格横向滚动条验收夹具：一个含宽表 + 窄表的合成会话。
//
// 宽表复刻用户报障（pi-flash-ml0d）：URL 列是不可断长 token，列地板之和超过
// 消息框宽 → 末列「状态/可信度」被顶出视口；表格后空一行再接正文，再放一张
// 放得下的窄表（不溢出应零痕迹）。
//
// 用法：node 表格横向滚动条-fixture.mjs <root>  → <root>/sessions/<slug(cwd)>/tbl-bar.jsonl
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const root = process.argv[2];
if (!root) {
  console.error("usage: node 表格横向滚动条-fixture.mjs <root>");
  process.exit(1);
}
const cwd = join(root, "cwd");
mkdirSync(cwd, { recursive: true });
writeFileSync(join(cwd, "readme.txt"), "032 table scrollbar fixture\n");
const dir = join(root, "sessions", "--" + cwd.replace(/[:/\\]/g, "-") + "--");
mkdirSync(dir, { recursive: true });

const sid = "tbl-bar";
const MODEL = { api: "openai-completions", provider: "zai", model: "glm-5.3-flash", thinkingLevel: "low" };

const wide = [
  "资料抓取完毕，核心来源全部到位。以下是完整考据资料。",
  "",
  "| 编号 | 来源 | URL | 状态/可信度 |",
  "|---|---|---|---|",
  `| S1 | **Web重制版逆向工程文档**（直接反汇编原版二进制，含生成脚本与字节级签名验证） | https://github.com/WispSnow/angel2-web-remake-design-remake-gdd-reference-class-stats-reference-generated-04-units-progression-balance.md | 最高（一手，关键文件逐个核对） |`,
  `| S2 | 新浪博客《天使帝国2各兵种的分析攻略和面谱大全》（2007，步步为营） | https://blog.sina.cn/dpool/blog/s/blog_4e271bf01000bcd.html | 已核（三处互证，比对一致） |`,
  `| S3 | 维基百科站点 | https://zh.wikipedia.org/wiki/天使帝国2 | 镜像替代（本网多次尝试均不可达） |`,
  "",
  "以上共 3 条，机器可读摘要见下方窄表。",
  "",
  "| 项 | 值 |",
  "|---|---|",
  "| 来源数 | 3 |",
  "| 可信度 | 高 |",
].join("\n");

let out = "";
out += JSON.stringify({ type: "session", version: 3, id: sid, cwd }) + "\n";
out += JSON.stringify({ type: "model_change", id: `${sid}-mc`, parentId: null, provider: "zai", modelId: "glm-5.3-flash" }) + "\n";
out += JSON.stringify({ type: "thinking_level_change", id: `${sid}-tl`, parentId: `${sid}-mc`, thinkingLevel: "low" }) + "\n";
out += JSON.stringify({ type: "message", id: `${sid}-u1`, parentId: `${sid}-tl`, message: { role: "user", content: "列一下资料来源" } }) + "\n";
out += JSON.stringify({
  type: "message",
  id: `${sid}-a1`,
  parentId: `${sid}-u1`,
  message: {
    role: "assistant",
    content: [{ type: "text", text: wide }],
    ...MODEL,
    stopReason: "stop",
    usage: { input: 1200, output: 300, cacheRead: 0, cacheWrite: 0, reasoning: 0, totalTokens: 1500, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0, totalFromProvider: false } },
  },
}) + "\n";
const file = join(dir, `${sid}.jsonl`);
writeFileSync(file, out);
console.log(file);
