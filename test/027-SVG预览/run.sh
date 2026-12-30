#!/usr/bin/env bash
# 027 SVG 预览（对齐 Zed svg_preview）UI 自动化：
#   1) svg 打开默认源码态（md_source=true，zed is_image_file 排除 svg），未进预览态 svg=null
#   2) file.view_mode mode=preview：后台栅格化 → svg.natural=[64,32]（width/height 属性）
#   3) 切源码 → file.set_text 改成 128×64 → 切回预览：rev 键变化重栅格化 natural=[128,64]
#   4) 非法 SVG（broken.svg）预览：不崩，svg.error 非空
#   5) 无 width/height 取 viewBox（viewbox.svg）：natural=[30,20]
# 用法：先 cargo build（需 target/debug/{pi-flash.exe,pif-ui.exe}），再 bash 本脚本。
# 隔离实例：PI_FLASH_DIR 落 tmp/ui-test-027-$$；夹具拷贝到 tmp 工作目录（不碰仓库夹具）。
set -euo pipefail

ROOT="D:/ai_workspace/pi-flash"
BIN="$ROOT/target/debug"
CASE="$ROOT/test/027-SVG预览"
DIR="$ROOT/tmp/ui-test-027-$$"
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

# ---- 1：svg 默认源码态 ----
"$PUI" exec file.open --arg "path=$DIR/ws/circle.svg" >/dev/null
"$PUI" wait --surface files --path 'file_tabs[0].has_editor' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][0]
assert t["md_source"] is True, ("svg 默认应是源码态（zed 同款）", t)
assert t["has_editor"] is True and t["binary"] is False, t
assert t["svg"] is None, ("未进预览态不该有 svg 状态", t)
' || die "svg 打开默认源码态失败"
echo "ok 1 svg 打开默认源码态（编辑器就位，未栅格化）"

# ---- 2：切预览 → 后台栅格化 ----
"$PUI" exec file.view_mode --arg "path=$DIR/ws/circle.svg" --arg mode=preview >/dev/null
# rev 从 0 起数，raster_rev=0 时 --truthy 判假：等 ready（当前版本已出结果）
"$PUI" wait --surface files --path 'file_tabs[0].svg.ready' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][0]
assert t["md_source"] is False, t
s=t["svg"]
assert s["ready"] is True, s
assert s["error"] is None, ("渲染不该报错", s)
assert s["natural"]==[64,32], ("width/height 属性 = 自然尺寸", s)
assert s["in_flight"] is None, ("已出图不该还在飞", s)
assert s["raster_rev"]==s["rev"], ("首帧栅格化应命中当前版本", s)
' || die "svg 预览栅格化失败"
"$PUI" shot "$DIR/svg-preview.png" >/dev/null 2>&1 || true
echo "ok 2 预览态栅格化：natural=[64,32] 无错误"

# ---- 3：切源码 → 改尺寸 → 切回预览：rev 键变化重栅格化 ----
"$PUI" exec file.view_mode --arg "path=$DIR/ws/circle.svg" --arg mode=source >/dev/null
"$PUI" wait --surface files --path 'file_tabs[0].md_source' --eq true --timeout 5 >/dev/null
DIR="$DIR" python - <<'EOF'
import json, os
d = os.environ["DIR"]
text = ('<svg xmlns="http://www.w3.org/2000/svg" width="128" height="64" viewBox="0 0 128 64">\n'
        '  <rect width="128" height="64" fill="#1e6fd9"/>\n'
        '</svg>\n')
open(os.path.join(d, "set_text.json"), "w", encoding="utf-8").write(
    json.dumps({"path": d + "/ws/circle.svg", "text": text})
)
EOF
"$PUI" exec file.set_text --params-file "$DIR/set_text.json" >/dev/null
"$PUI" exec file.view_mode --arg "path=$DIR/ws/circle.svg" --arg mode=preview >/dev/null
# 旧位图（64×32）在新图到达前兑底：等 natural 含 128.0 才算重栅格化落地
"$PUI" wait --surface files --path 'file_tabs[0].svg.natural' --contains 128.0 --timeout 15 >/dev/null
snap | python -c '
import json,sys
t=json.load(sys.stdin)["file_tabs"][0]
s=t["svg"]
assert s["natural"]==[128,64], ("改动后应按新 rev 重栅格化", s)
assert s["raster_rev"]==s["rev"] and s["rev"]>=1 and s["ready"] is True, s
assert s["error"] is None, s
assert t["dirty"] is True, t
' || die "编辑后重栅格化失败"
"$PUI" shot "$DIR/svg-preview-edited.png" >/dev/null 2>&1 || true
echo "ok 3 源码改动 → 切回预览：natural=[128,64]（rev 键重栅格化）"

# ---- 4：非法 SVG 预览：不崩，错误态 ----
"$PUI" exec file.open --arg "path=$DIR/ws/broken.svg" >/dev/null
"$PUI" exec file.view_mode --arg "path=$DIR/ws/broken.svg" --arg mode=preview >/dev/null
"$PUI" wait --surface files --path 'file_tabs[1].svg.error' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
tabs=json.load(sys.stdin)["file_tabs"]
t=[x for x in tabs if x["file"].endswith("broken.svg")][0]
s=t["svg"]
assert t["md_source"] is False, t
assert s["natural"] is None and s["error"], ("非法 SVG 应落错误态", s)
assert s["ready"] is True, ("错误也是一次结果，记键防重复发起", s)
' || die "非法 SVG 错误态失败"
"$PUI" shot "$DIR/svg-broken.png" >/dev/null 2>&1 || true
echo "ok 4 非法 SVG：错误文本展示、不崩、不重复发起"

# ---- 5：无 width/height 取 viewBox ----
"$PUI" exec file.open --arg "path=$DIR/ws/viewbox.svg" >/dev/null
"$PUI" exec file.view_mode --arg "path=$DIR/ws/viewbox.svg" --arg mode=preview >/dev/null
"$PUI" wait --surface files --path 'file_tabs[2].svg.ready' --truthy --timeout 15 >/dev/null
snap | python -c '
import json,sys
tabs=json.load(sys.stdin)["file_tabs"]
t=[x for x in tabs if x["file"].endswith("viewbox.svg")][0]
s=t["svg"]
assert s["error"] is None, s
assert s["natural"]==[30,20], ("viewBox 回落", s)
' || die "viewBox 尺寸回落失败"
echo "ok 5 无 width/height 取 viewBox：natural=[30,20]"

echo "ALL PASS test/027-SVG预览"
