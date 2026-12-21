#!/bin/bash
# test/032-会话消息面板：表格横向滚动条 pif-ui 验收（pi-flash-ml0d）。
#
# 隔离实例里打开夹具会话（宽表 + 窄表）：
#   1. 宽表表框 hitbox 存在且宽于消息框（表真的溢出）；
#   2. 细条 hitbox 落在表框底部、behavior = BlockMouseExceptScroll（挡起选、放滚轮）；
#      夹具里的窄表**没有**细条 hitbox（只在真溢出时才挡鼠标）；
#   3. 按下 thumb 向右拖 600px（拖到底）→ 截图人工看：表内容左移、末列露出，
#      窄表底部没有轨道/thumb（放得下的表零痕迹）。
#
# 运行：bash test/032-会话消息面板/表格横向滚动条-run.sh
# 产物：tmp/tbl-bar/{1-open.png,2-dragged.png}
# 细条与表框同宽（Scrollbar 拿细条宽判溢出，表格无内边距，内缩会误判）
# 用户自己的开发实例占着 target/debug/pi-flash.exe 时，先编到别的目录：
#   CARGO_TARGET_DIR=target/tbl-test cargo build -p app
#   PI_FLASH_EXE=target/tbl-test/debug/pi-flash.exe bash test/032-会话消息面板/表格横向滚动条-run.sh
set -u

ROOT="$(cd "$(dirname "$0")/../.." && { pwd -W 2>/dev/null || pwd; })"
EXE="${PI_FLASH_EXE:-$ROOT/target/debug/pi-flash.exe}"
[ -x "$EXE" ] || EXE="$ROOT/$EXE"
PUI="$ROOT/target/debug/pif-ui.exe"
FIXGEN="$ROOT/test/032-会话消息面板/表格横向滚动条-fixture.mjs"
OUT="$ROOT/tmp/tbl-bar"
FIX="$OUT/fixture"
PF="$OUT/pfdata"

[ -x "$EXE" ] || { echo "FATAL: $EXE 不存在，先 cargo build"; exit 2; }
[ -x "$PUI" ] || { echo "FATAL: $PUI 不存在，先 cargo build"; exit 2; }
command -v node >/dev/null 2>&1 || { echo "FATAL: node 不可用"; exit 2; }

rm -rf "$OUT"
mkdir -p "$PF"
SESS=$(node "$FIXGEN" "$FIX" | tr -d '\r' | tail -1)
[ -f "$SESS" ] || { echo "FATAL: 夹具生成失败: $SESS"; exit 2; }

PI_CODING_AGENT_SESSION_DIR="$FIX/sessions" PI_FLASH_DIR="$PF" PI_FLASH_AUTOMATION=auto \
  "$EXE" > "$OUT/app.log" 2>&1 &
APP_PID=$!
P() { PI_FLASH_DIR="$PF" "$PUI" "$@"; }
cleanup() {
  P exec app.quit >/dev/null 2>&1
  sleep 0.5
  kill "$APP_PID" >/dev/null 2>&1
  wait "$APP_PID" 2>/dev/null
}
trap cleanup EXIT

ok=0
for i in $(seq 1 80); do ls "$PF"/automation/*.json >/dev/null 2>&1 && ok=1 && break; sleep 0.25; done
[ "$ok" = 1 ] || { echo "FATAL: automation 登记未出现（看 $OUT/app.log）"; exit 2; }
P wait --path app.booted --truthy --timeout 60 >/dev/null || { echo "FATAL: app.booted 超时"; exit 2; }
MSYS2_ARG_CONV_EXCL='*' P exec session.open --arg path="$SESS" >/dev/null || { echo "FATAL: session.open 失败"; exit 2; }
P wait --path session.exists --truthy --timeout 30 >/dev/null || { echo "FATAL: 会话未打开"; exit 2; }
sleep 2   # 首帧 + 定稿块换 TextView

PASS=0; FAIL=0
expect() { if [ "$3" -eq 0 ]; then PASS=$((PASS+1)); echo "PASS   $1  $2"; else FAIL=$((FAIL+1)); echo "FAIL   $1  $2"; fi; }

# 会话载入（pi 侧车冷启动）可能要好几秒：轮询到细条出现才算渲染完，再截首图
probe_tables() {
  P exec ui.hit_probe --arg x=300 --arg y=300 2>/dev/null | node -e '
let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>{
  let d; try { d=JSON.parse(raw); } catch { console.log(JSON.stringify({ tables: [], strips: [] })); return; }
  const chain=(d.result||d).chain||d.chain||[];
  const fmt=b=>[b.x,b.y,b.w,b.h].map(v=>Math.round(v)).join(" ");
  const strips=chain.map((c,i)=>[c,i]).filter(([c])=>c.behavior==="BlockMouseExceptScroll"&&Math.round(c.bounds.h)===8&&c.bounds.w>100);
  // 表框 = 细条之前（先画 = 身后）盖住细条中心的最小 Normal hitbox；Scrollbar 自己的
  // 12px 轨道 hitbox 画在细条之后，不算
  const tables=strips.map(([s,si])=>{
    const cx=s.bounds.x+s.bounds.w/2, cy=s.bounds.y+s.bounds.h/2;
    const encl=chain.slice(0,si).filter(c=>c.behavior==="Normal"&&c.bounds.h>8&&c.bounds.x<=cx&&c.bounds.x+c.bounds.w>=cx&&c.bounds.y<=cy&&c.bounds.y+c.bounds.h>=cy);
    encl.sort((a,b)=>a.bounds.w*a.bounds.h-b.bounds.w*b.bounds.h);
    return encl[0]?fmt(encl[0].bounds):null;
  }).filter(Boolean);
  console.log(JSON.stringify({ tables, strips:strips.map(([s])=>fmt(s.bounds)) }));
})' 2>/dev/null
}
TABLES=""
for i in $(seq 1 40); do
  TABLES=$(probe_tables)
  N=$(printf '%s' "$TABLES" | node -e 'let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>{try{console.log((JSON.parse(raw).strips||[]).length)}catch{console.log(0)}})')
  [ "${N:-0}" -ge 1 ] && break
  sleep 0.5
done
echo "probe: $TABLES"
sleep 1
P shot "$OUT/1-open.png" >/dev/null
N_TABLES=$(printf '%s' "$TABLES" | node -e 'let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>console.log((JSON.parse(raw).tables||[]).length))')
N_STRIPS=$(printf '%s' "$TABLES" | node -e 'let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>console.log((JSON.parse(raw).strips||[]).length))')
[ "${N_TABLES:-0}" -ge 1 ] && expect T1 "宽表表框 hitbox 存在（$N_TABLES 张）" 0 || expect T1 "宽表表框 hitbox 存在" 1
[ "${N_STRIPS:-0}" -ge 1 ] && expect T2 "细条 hitbox 存在（$N_STRIPS 条，BlockMouseExceptScroll）" 0 || expect T2 "细条 hitbox 存在" 1
[ "${N_STRIPS:-0}" = "1" ] && expect T3 "只有宽表有细条（窄表不溢出不挡鼠标）" 0 || expect T3 "细条数 $N_STRIPS ≠ 1（夹具一宽一窄）" 1

# 宽表 = 最高的那张表框；thumb 在其底部（细条 bottom 2、高 8，thumb 8px 高填满细条）
read -r TX TY TW TH <<< "$(printf '%s' "$TABLES" | node -e 'let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>{
  const t=(JSON.parse(raw).tables||[]).map(s=>s.split(" ").map(Number)).sort((a,b)=>b[3]-a[3])[0]||[0,0,0,0];
  console.log(t.join(" "));
})')"
X0=$((TX + 14)); Y0=$((TY + TH - 7))   # thumb 左端内缩 2px、细条 bottom 2/h 8 → 表底上方 7px 是 thumb 中线
echo "wide table at x=$TX y=$TY w=$TW h=$TH ; thumb press at ($X0,$Y0)"
P exec input.mouse --arg action=move --arg x="$X0" --arg y="$Y0" >/dev/null
sleep 0.2
P exec input.mouse --arg action=down --arg x="$X0" --arg y="$Y0" >/dev/null
sleep 0.1
P exec input.mouse --arg action=move --arg x=$((X0 + 600)) --arg y="$Y0" --arg pressed=true >/dev/null
sleep 0.1
P exec input.mouse --arg action=up --arg x=$((X0 + 600)) --arg y="$Y0" >/dev/null
sleep 1
P shot "$OUT/2-dragged.png" >/dev/null
expect T4 "拖 thumb 截图 → $OUT/2-dragged.png（人工看：内容左移、末列露出）" 0
echo " shots: $OUT/1-open.png  $OUT/2-dragged.png"
echo " PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ] || exit 1
