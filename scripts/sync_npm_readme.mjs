#!/usr/bin/env node
// npm/README.md 生成器：仓库根 README.md 是唯一事实源，npm 包页跟着它走。
//
// 背景：npmjs.com 包页的 Readme = 发布进 tarball 的 npm/README.md（npm 不读仓库根
// README，package.json 也没有 readme 字段）。两份 README 曾各写各的、漂移十天
// （0.9.6 包页还是 11-27 的安装说明，根 README 已有演示/功能/截图）。
//
// 做法：根 README 逐字取用 → 相对图片/链接改写成绝对 URL（npm 页上相对路径会断）
// → 末尾追加 npm 专属段（scripts/npm-readme-appendix.md：卸载回滚/镜像变量/常见
// 问题，根 README 不承载的 npm 用户向内容）→ 写 npm/README.md。
//
// 图片与文档链接钉版本 tag（v<npm/package.json 的 version>）而不是 main：npm 页按
// 版本存档，图也该是那个版本的图——日后 main 换图，不影响历史版本页。
//
// 用法：node scripts/sync_npm_readme.mjs           # 生成并写 npm/README.md
//       node scripts/sync_npm_readme.mjs --check    # 只比对不写：已同步 exit 0，漂移 exit 1
//       选项：--ref=<git ref>        覆写图片/链接的 git ref（默认 v<version>）
//             --repo=<owner>/<name>  覆写仓库坐标（默认从 git remote origin 解析）
// 失败（根 README/专属段缺失）exit 1；相对路径在仓内找不到 = 原样保留并告警
// （那种链接在 GitHub 上同样是断的，不在这里拦）。
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const SRC = join(ROOT, "README.md");
const APPENDIX = join(ROOT, "scripts", "npm-readme-appendix.md");
const OUT = join(ROOT, "npm", "README.md");
const GITHUB = "https://github.com";
const RAW = "https://raw.githubusercontent.com";

let check = false;
let refArg = null;
let repoArg = null;
for (const arg of process.argv.slice(2)) {
  if (arg === "--check") check = true;
  else if (arg.startsWith("--ref=")) refArg = arg.slice("--ref=".length);
  else if (arg.startsWith("--repo=")) repoArg = arg.slice("--repo=".length);
  else {
    console.error("用法: node scripts/sync_npm_readme.mjs [--check] [--ref=<git ref>] [--repo=<owner>/<name>]");
    process.exit(2);
  }
}

for (const f of [SRC, APPENDIX]) {
  if (!existsSync(f)) {
    console.error(`✗ 缺文件: ${f}`);
    process.exit(1);
  }
}

// 仓库坐标：同 ship.sh 的口径——从 origin 任意形式（https / scp 别名 / ssh URL）提取 owner/repo
let repo = repoArg;
if (!repo) {
  const remote = execFileSync("git", ["remote", "get-url", "origin"], { cwd: ROOT, encoding: "utf8" }).trim();
  repo = /([^/:]+)\/([^/:]+?)(?:\.git)?\/?$/.exec(remote)?.slice(1).join("/") ?? null;
  if (!repo) {
    console.error(`✗ 无法从 origin 提取 owner/repo：${remote}（可用 --repo=<owner>/<name> 覆写）`);
    process.exit(1);
  }
}
// 图片/链接钉版本 tag：版本取 npm 薄壳的（release.sh 第 1 步已同步成发版版本）
const ref = refArg ?? `v${JSON.parse(readFileSync(join(ROOT, "npm", "package.json"), "utf8")).version}`;

// 每个路径段单独编码：中文文件名（定时任务.png / pf-插件.png）在 URL 里必须百分号编码，
// 分隔符 / 保留
const encodePath = (p) => p.split("/").map(encodeURIComponent).join("/");

const source = readFileSync(SRC, "utf8").replace(/\r\n/g, "\n");
const warnings = [];
let images = 0;
let links = 0;

// Markdown 链接/图片目的地：`[文](dest "title")` / `![alt](dest)`；dest = 路径[#锚点]
const rewritten = source.replace(
  /(!?)\[([^\]]*)\]\(([^)\s]+)(\s+"[^"]*")?\)/g,
  (whole, bang, text, dest, title = "") => {
    if (/^(?:[a-z][a-z0-9+.-]*:|#|\/)/i.test(dest)) return whole; // 绝对 URL / 纯锚点 / 站根相对
    const [pathPart, ...frag] = dest.split("#");
    const rel = pathPart.replace(/^\.\//, "");
    if (!existsSync(join(ROOT, decodeURIComponent(rel)))) {
      warnings.push(`仓内找不到，原样保留：${dest}`);
      return whole;
    }
    const fragPart = frag.length ? `#${frag.join("#")}` : "";
    if (bang) images += 1;
    else links += 1;
    const url = bang
      ? `${RAW}/${repo}/${ref}/${encodePath(rel)}`
      : `${GITHUB}/${repo}/blob/${ref}/${encodePath(rel)}`;
    return `${bang}[${text}](${url}${fragPart}${title})`;
  },
);

// HTML 标签里的相对 src/href 不在改写范围（根 README 现在没有）：出现即告警，别静默发出去
for (const m of rewritten.matchAll(/<(?:img|a)\b[^>]*\b(?:src|href)="([^"]+)"/g)) {
  if (!/^(?:[a-z][a-z0-9+.-]*:|#|\/)/i.test(m[1])) warnings.push(`HTML 标签内相对路径未改写：${m[1]}`);
}

const appendix = readFileSync(APPENDIX, "utf8").replace(/\r\n/g, "\n");
if (!/^## /m.test(appendix)) {
  console.error(`✗ 专属段须以二级标题开头：${APPENDIX}`);
  process.exit(1);
}
const generated = `${rewritten.trimEnd()}\n\n---\n\n${appendix.trim()}\n`;

if (check) {
  const current = existsSync(OUT) ? readFileSync(OUT, "utf8").replace(/\r\n/g, "\n") : "";
  if (current === generated) {
    console.log(`npm/README.md 与根 README 同步（ref=${ref}）`);
  } else {
    console.error("✗ npm/README.md 与根 README 不同步：跑 node scripts/sync_npm_readme.mjs 重新生成");
    process.exit(1);
  }
} else {
  writeFileSync(OUT, generated);
  console.log(
    `npm/README.md 已生成（${repo}@${ref}）：根 README ${source.trimEnd().split("\n").length} 行` +
      ` + npm 专属段 ${appendix.trim().split("\n").length} 行；改写图片 ${images} 处、链接 ${links} 处`,
  );
}
for (const w of warnings) console.error(`    ⚠ ${w}`);
