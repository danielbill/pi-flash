#!/usr/bin/env bash
# 026 表格视图（CSV/TSV/PSV/SSV）UI 自动化：
#   1) csv 打开默认表格视图（md_source=false），解析列/行/表头/首行
#   2) file.table_sort asc/desc/none：首行随排序变化（字符串字典序，同 Zed）
#   3) eye 切源码 → file.set_text 改内容 → 切回表格：重解析行数更新 + 排序保持
#   4) 引号转义 + 引内换行（quoted.csv）；tsv 制表符分隔
# 用法：先 cargo build（需 target/debug/{pi-flash.exe,pif-ui.exe}），再 bash 本脚本。
# 隔离实例：PI_FLASH_DIR 落 tmp/ui-test-026-$$；夹具拷贝到 tmp 工作目录（不碰仓库夹具）。
set -euo pipefail

ROOT="D:/ai_workspace/pi-flash"
BIN="$ROOT/target/debug"
CASE="$ROOT/test/026-表格视图"
DIR="$ROOT/tmp/ui-test-026-$$"
mkdir -p "$DIR/inst" "$DIR/ws"
cp "$CASE/fixture/"* "$DIR/ws/"

export PI_FLASH_DIR="$DIR/inst"
PI_FLASH_AUTOMATION=auto "$BIN/pi-flash.exe" >"$DIR/app.log" 2>&1 &
APP_PID=$!
trap 'kill $APP_PID 2>/dev/null || true' EXIT

PUI="$BIN/pif-ui.exe"
snap() { "$PUI" snapshot files; }
die() {
  echo "FAIL: $*" >&2
  snap >&2 || true
  exit 1
}

# app 启动注册实例需要 1-3s：pif-ui 发现不到实例会直接报错，先轮询等登记
for _ in $(seq 1 120); do "$PUI" snapshot app >/dev/null 2>&1 && break; sleep 0.25; done
"$PUI" wait --path app.booted --truthy --timeout 30 >/dev/null
"$PUI" exec project.new_session_in --arg "cwd=$DIR/ws" >/dev/null

# ---- 1：csv 默认表格视图 ----
"$PUI" exec file.open --arg "path=$DIR/ws/sample.csv" >/dev/null
"$PUI" wait --surface files --path 'file_tabs[0].table.parsed' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][0]
assert t["md_source"] is False, ("csv 默认应是表格态", t)
tb=t["table"]
assert tb and tb["cols"]==3 and tb["rows"]==3, tb
assert tb["headers"]==["Name","Age","City"], tb["headers"]
assert tb["first_row"]==["John","30","New York"], tb["first_row"]
assert tb["sort_col"] is None and tb["sort_dir"] is None, tb
' || die "csv 打开默认表格视图失败"
"$PUI" shot "$DIR/table.png" >/dev/null 2>&1 || true
echo "ok 1 打开即表格视图（3 列 3 行，表头 Name/Age/City）"

# ---- 2：排序 asc/desc/none（字符串字典序：25 < 30 < 9，同 Zed）----
"$PUI" exec file.table_sort --arg "path=$DIR/ws/sample.csv" --arg col=1 --arg dir=asc >/dev/null
snap | python -c '
import json,sys
tb=json.load(sys.stdin)["file_tabs"][0]["table"]
assert tb["sort_col"]==1 and tb["sort_dir"]=="asc", tb
assert tb["first_row"][0]=="Jane" and tb["first_row"][1]=="25", tb["first_row"]
assert tb["visible_rows"]==3, tb
' || die "列排序 asc 失败"
"$PUI" shot "$DIR/table-sorted.png" >/dev/null 2>&1 || true
echo "ok 2 表头排序 asc：首行 Jane(25)"

"$PUI" exec file.table_sort --arg "path=$DIR/ws/sample.csv" --arg col=1 --arg dir=desc >/dev/null
snap | python -c '
import json,sys
tb=json.load(sys.stdin)["file_tabs"][0]["table"]
assert tb["sort_dir"]=="desc", tb
assert tb["first_row"][0]=="Bob" and tb["first_row"][1]=="9", tb["first_row"]
' || die "列排序 desc 失败"
echo "ok 3 表头排序 desc：首行 Bob(9)"

"$PUI" exec file.table_sort --arg "path=$DIR/ws/sample.csv" --arg col=1 --arg dir=none >/dev/null
snap | python -c '
import json,sys
tb=json.load(sys.stdin)["file_tabs"][0]["table"]
assert tb["sort_col"] is None and tb["sort_dir"] is None, tb
assert tb["first_row"][0]=="John", tb["first_row"]
' || die "取消排序失败"
echo "ok 4 取消排序回原序：首行 John"

# ---- 3：eye 切源码 → 改内容 → 切回表格：重解析 + 排序保持 ----
"$PUI" exec file.table_sort --arg "path=$DIR/ws/sample.csv" --arg col=1 --arg dir=asc >/dev/null
"$PUI" exec file.view_mode --arg "path=$DIR/ws/sample.csv" --arg mode=source >/dev/null
"$PUI" wait --surface files --path 'file_tabs[0].md_source' --eq true --timeout 5 >/dev/null
DIR="$DIR" python - <<'EOF'
import json, os
d = os.environ["DIR"]
text = "Name,Age,City\nJohn,30,New York\nJane,25,Los Angeles\nBob,9,Berlin\nAnna,40,Paris\n"
open(os.path.join(d, "set_text.json"), "w", encoding="utf-8").write(
    json.dumps({"path": d + "/ws/sample.csv", "text": text})
)
EOF
"$PUI" exec file.set_text --params-file "$DIR/set_text.json" >/dev/null
"$PUI" exec file.view_mode --arg "path=$DIR/ws/sample.csv" --arg mode=preview >/dev/null
"$PUI" wait --surface files --path 'file_tabs[0].table.rows' --eq 4 --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][0]
tb=t["table"]
assert t["md_source"] is False, t
assert tb["rows"]==4 and tb["visible_rows"]==4, tb
assert tb["sort_col"]==1 and tb["sort_dir"]=="asc", ("排序未保持", tb)
assert tb["first_row"][0]=="Jane", tb["first_row"]
' || die "编辑后重解析/排序保持失败"
echo "ok 5 源码态改动 → 切回表格：4 行重解析 + 排序保持（Jane 首行）"

# ---- 4：引号转义 + 引内换行 ----
"$PUI" exec file.open --arg "path=$DIR/ws/quoted.csv" >/dev/null
"$PUI" wait --surface files --path 'file_tabs[1].table.parsed' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][1]
tb=t["table"]
assert tb["cols"]==2 and tb["rows"]==2, tb
assert tb["headers"]==["id","note"], tb["headers"]
assert tb["first_row"]==["1","hello, \"world\""], tb["first_row"]
' || die "引号转义解析失败"
"$PUI" exec file.table_sort --arg "path=$DIR/ws/quoted.csv" --arg col=0 --arg dir=desc >/dev/null
snap | python -c '
import json,sys
tb=json.load(sys.stdin)["file_tabs"][1]["table"]
assert tb["first_row"][0]=="2", tb["first_row"]
assert tb["first_row"][1].splitlines()==["line1","line2"], ("引内换行未保留", tb["first_row"])
' || die "引内换行解析失败"
echo "ok 6 引号转义 / 引内换行（原样保留换行）"

# ---- 5：tsv 制表符分隔 ----
"$PUI" exec file.open --arg "path=$DIR/ws/sample.tsv" >/dev/null
"$PUI" wait --surface files --path 'file_tabs[2].table.parsed' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][2]
tb=t["table"]
assert tb["cols"]==2 and tb["rows"]==2, tb
assert tb["headers"]==["k","v"], tb["headers"]
' || die "tsv 解析失败"
echo "ok 7 tsv 制表符分隔（2 列 2 行）"

echo "ALL PASS test/026-表格视图"
