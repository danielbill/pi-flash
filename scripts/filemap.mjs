#!/usr/bin/env node
// filemap.mjs — AGENTS.md「File Map」改为脚本生成（防漂移、省维护）
//
// 结构（crates/*/src 的目录树）永远来自磁盘，手写的只有「说明」：
//   scripts/filemap-notes.json  路径(相对 crates/) → 一行中文说明
//
// 用法：
//   node scripts/filemap.mjs           # 重新生成 docs/agents/filemap.md
//   node scripts/filemap.mjs --check   # 不写盘：结构变化或说明键成孤儿（目录已不存在）→ 非零退出
//
// 规则：
//   · 目录全列；文件有说明才列；mod.rs 永不列；src 根下的无说明文件照列（入口可见）
//   · 新目录没说明照样出现（裸路径）——说明是增益不是门槛
//   · 结构挪动后旧说明键成孤儿：--check 红灯，提示搬移说明键
import { readdirSync, existsSync, readFileSync, writeFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const ROOT = new URL("..", import.meta.url).pathname.replace(/^\/([A-Z]:)/, "$1").replace(/\\/g, "/");
const NOTES = join(ROOT, "scripts/filemap-notes.json");
const OUT = join(ROOT, "docs/agents/filemap.md");

const notes = JSON.parse(readFileSync(NOTES, "utf8"));

// 走 crates/*/src，产出 [{crate, relPath(相对 crates/，目录带 /), depth, isDir}]
function walk() {
  const entries = [];
  const crates = readdirSync(join(ROOT, "crates")).filter(d =>
    existsSync(join(ROOT, "crates", d, "src")));
  const order = Object.keys(CRATE_NOTES);
  crates.sort((a, b) => {
    const ia = order.indexOf(a), ib = order.indexOf(b);
    return (ia !== -1 || ib !== -1) ? (ia === -1 ? 1 : ib === -1 ? -1 : ia - ib) : a.localeCompare(b);
  });
  for (const crate of crates) {
    const base = join(ROOT, "crates", crate, "src");
    const visit = (dir, depth) => {
      const names = readdirSync(dir).filter(n => n !== "mod.rs").sort((a, b) => {
        const da = statSync(join(dir, a)).isDirectory();
        const db = statSync(join(dir, b)).isDirectory();
        return da !== db ? (da ? -1 : 1) : a.localeCompare(b);
      });
      for (const n of names) {
        const full = join(dir, n);
        const isDir = statSync(full).isDirectory();
        const rel = relative(join(ROOT, "crates"), full).replace(/\\/g, "/") + (isDir ? "/" : "");
        entries.push({ crate, rel, name: n, depth, isDir });
        if (isDir) visit(full, depth + 1);
      }
    };
    visit(base, 0);
  }
  return entries;
}

const CRATE_NOTES = {
  "pi-link": "钉版 pi RPC 协议层（typed bridge，测试在此）",
  "app": "GPUI 界面（组织方式：Chat = 全应用状态实体，直属字段 = 8 簇子结构 pool/composer/layout/psp/ws/dlg/cfg/aux + 直属域字段 plugins/tasks/agent_tasks（095-1）/subagent_list（044）/registry·bus（095-0）；域方法以 impl Chat 块形式住在各领域文件——本仓核心组织方式，详见 ARCHITECTURE.md §3）",
  "pf-context": "001 会话上下文基座",
  "pf-plugin-host": "090-4 wasm 插件宿主",
};

function render(entries) {
  const lines = [
    "# File Map（脚本生成，勿手改）",
    "",
    "结构来自磁盘，说明来自 `scripts/filemap-notes.json`。重新生成：`node scripts/filemap.mjs`；",
    "结构守卫：`node scripts/filemap.mjs --check`（说明键成孤儿/输出过期 → 非零）。",
    "",
  ];
  let cur = null;
  for (const e of entries) {
    if (e.crate !== cur) {
      cur = e.crate;
      lines.push("", `## crates/${cur}/src/ — ${CRATE_NOTES[cur] ?? notes["crate:" + cur] ?? "（缺 crate 说明，补 filemap-notes.json 特殊键 \"crate:<名>\"）"}`);
    }
    const note = notes[e.rel];
    const isRootFile = !e.isDir && e.depth === 0;
    if (!note && !e.isDir && !isRootFile) continue; // 无说明的非根文件不占行
    const indent = "  ".repeat(e.depth + 1);
    lines.push(`${indent}${e.name}${e.isDir ? "/" : ""}${note ? ` — ${note}` : ""}`);
  }
  return lines.join("\n") + "\n";
}

function checkOrphans(entries) {
  const known = new Set(entries.map(e => e.rel));
  const orphans = Object.keys(notes).filter(k => !k.startsWith("crate:") && !known.has(k));
  return orphans;
}

const entries = walk();
const out = render(entries);
const orphans = checkOrphans(entries);

if (process.argv.includes("--check")) {
  const stale = !existsSync(OUT) || readFileSync(OUT, "utf8") !== out;
  if (stale) { console.error("filemap --check：docs/agents/filemap.md 与当前结构不符，跑 node scripts/filemap.mjs"); process.exit(1); }
  if (orphans.length) { console.error("filemap --check：说明键已成孤儿（目录/文件已不存在），搬移或删除：\n  " + orphans.join("\n  ")); process.exit(1); }
  console.log("filemap --check OK");
  process.exit(0);
}

if (orphans.length) console.error("[filemap] 孤儿说明键（本次已忽略，建议清理）:\n  " + orphans.join("\n  "));
writeFileSync(OUT, out);
console.log(`filemap 已生成：docs/agents/filemap.md（${entries.length} 条结构项）`);
