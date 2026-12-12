#!/usr/bin/env bash
# 083 项目搜索：计数/序号口径（按命中**出现**，不按行）+ 导航序号联动 +
# 文件树跟随 + 命中高亮回归。
#
# 用法：bash test/083-项目搜索/run.sh
# 前提：cargo build 已产出 target/debug/{pi-flash.exe,pif-ui.exe}。
# 说明：本脚本会起一个隔离实例（PI_FLASH_DIR 落 tmp/），收尾自动退出；
#      属 UI 自动化，按仓库纪律需用户授权后再跑。
# 覆盖不到的：点击结果正文（鼠标坐标依赖排版，见 case.md「人工/半自动」）。
set -euo pipefail

ROOT="D:/ai_workspace/pi-flash"
BIN="$ROOT/target/debug"
CASE_ROOT="$ROOT/test/083-项目搜索"     # 搜索域根 = 只有 fixture，扫描快、结果确定
DIR="$ROOT/tmp/ui-test-083-$$"
TOKEN=zqxjk                             # 只出现在 fixture 里
mkdir -p "$DIR"

export PI_FLASH_DIR="$DIR"
PI_FLASH_AUTOMATION=auto "$BIN/pi-flash.exe" >"$DIR/app.log" 2>&1 &
APP_PID=$!
trap 'kill $APP_PID 2>/dev/null || true' EXIT

PUI="$BIN/pif-ui.exe"
die() { echo "FAIL: $*" >&2; "$PUI" snapshot search >&2 || true; exit 1; }

"$PUI" wait --path app.booted --truthy --timeout 30 >/dev/null
"$PUI" exec project.new_session_in --arg "cwd=$CASE_ROOT" >/dev/null
"$PUI" exec search.open >/dev/null
"$PUI" exec search.query --arg "text=$TOKEN" >/dev/null
"$PUI" wait --path search.phase --eq done --timeout 30 >/dev/null

# ---- 断言 1：计数按命中出现（fixture 共 6 处：3 + 1 + 2，命中行只有 3 行）----
"$PUI" snapshot search | python -c '
import json,sys
s=json.load(sys.stdin)
assert s["matches"]==6, ("matches 应为出现次数 6（旧口径按行 = 3）", s["matches"])
blocks=[b for b in s["blocks"] if b["path"].endswith("fixture-occurrences.txt")]
assert blocks, "fixture 未出现在结果里"
occ=[l["occurrences"] for b in blocks for l in b["lines"] if l["hit"]]
assert occ==[3,1,2], ("逐行出现数应为 [3,1,2]", occ)
ords=[l["ordinal"] for b in blocks for l in b["lines"] if l["hit"]]
assert ords==[0,3,4], ("行的首出现序号应为 [0,3,4]（行内第 k 个 = ordinal+k）", ords)
assert s["active"]==0, ("完成后活跃序号应停在 0（计数显示 1/N）", s["active"])
' || die "计数口径不是「出现」"
echo "ok 计数 = 出现 6 处（命中 3 行），行序号 0/3/4"

# ---- 断言 2：下一步 = 同一行的第 2 个出现（序号 1），不是跳到下一行 ----
"$PUI" exec search.step --arg forward=true >/dev/null
"$PUI" wait --path search.active --eq 1 --timeout 5 >/dev/null || die "导航单位不是出现"
echo "ok 导航单位 = 出现（0 → 1，同一行内第二处）"

# ---- 断言 3：导航让文件树选中结果文件（Zed project panel 跟随活跃命中）----
"$PUI" snapshot files | python -c '
import json,sys
f=json.load(sys.stdin)
sel=[r["path"] for r in f["rows"] if r.get("selected")]
assert any(p.replace("\\","/").endswith("fixture-occurrences.txt") for p in sel), ("文件树未选中结果文件", sel)
' || die "文件树未跟随活跃命中"
echo "ok 文件树跟随活跃命中"

"$PUI" exec app.quit >/dev/null || true
echo "ALL OK"
