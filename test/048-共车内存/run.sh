#!/bin/bash
# test/048-共车内存：048 会话共享 node 子进程的 app 层验收台架（pif-ui 数据面）。
#
# 2026-12-03 口径修正：`multiplex_pool` 已默认**开**（此前默认关 → 「全量切换✅」
# 写在文档里、用户机器上从没生效；10 会话 10 node 的 O(N) 底价照旧）。于是：
#   - T0 新增：缺省旗标必须共车（P4 真落地锚）；
#   - T2/T10-solo 的 solo 基线改显式回滚旗标 `PI_FLASH_MULTIPLEX_POOL=0`（不再靠缺省）。
#
# 设计文档 docs/模块设计/048-会话共享node子进程.md；SDK 层（信封/单飞/竞态）
# 已由 pi-link tests/live_multiplex_probe.rs 覆盖——本台架补 app 层与量化对账。
#
# 用例（T5 需 SLOW=1，默认跳过）：
#   T0 缺省共车 —— 不设 env（缺省旗标）：3 会话 1 pid 1 node、零 solo spawn。
#   T1 共车铁证 —— pool=1 开 3 个夹具会话（跨 2 个 cwd）：
#                  ext-ui.log 全部 pooled spawn ok 同 pid；solo 标记 `=== spawn`
#                  零条；node 子进程数=1；runtimes=3。附共车侧内存采样。
#   T2 solo 对照 —— 回滚旗标 =0：3 会话 3 进程 3 pid、
#                  无 [multiplex-pool] 行；记录各会话 active_msgs 基线 +
#                  solo 侧内存采样（T3/T4 的对照与 A/B 数字源）。
#   T3 历史完整 —— pool 实例：各会话 active_msgs 与 solo 基线相等（投影
#                  不缩水=①②回归锚）；real 会话 footer ext_status 非空且
#                  两模式相等（=③回归锚，无 real 夹具时降级记录）；日志有
#                  pool-ev: ui method=（SetStatus 投递=3.3.2 this 绑定修复
#                  锚）；重启实例后重开全组计数复原、pid 仍单一。
#   T4 崩溃演练 —— pool 实例杀 node：三会话广播断线（has_process=false）；
#                  开新会话 = 池清表回 Idle 后干净重建（新 pid≠旧）；
#                  死会话不自愈（与 solo 等价，重连=用户动作）。
#   T10 十会话量化 —— 同一 10 会话：pool（缺省旗标）vs solo（=0），内存中位对账。
#   T5 retire   —— SLOW（~4min）：失焦空闲退役平移：单会话退、进程留
#                  （N=1 不杀）；N=0 整进程杀（node 子进程消失）。
#                  （048-T5 修了「状态类扩展推送每 ~60s touch → 退役永不触发」后重跑）
#
# 运行：
#   bash test/048-共车内存/run.sh          # T1..T4
#   SLOW=1 bash test/048-共车内存/run.sh   # +T5
#
# 口径：夹具由 fixture.mjs 生成（4 个合成会话 + 从 ~/.pi/agent/sessions 拷
# 1 个真实会话）；隔离 PI_FLASH_DIR；内存 = PowerShell WorkingSet64
# （宿主 + 按 ParentProcessId 圈定的 node 子进程），×5 取中位；debug 构建
# 绝对值偏大（047 同口径），量化断言看方向与 pid 数，绝对值进 case.md 对账。
set -u

ROOT="$(cd "$(dirname "$0")/../.." && { pwd -W 2>/dev/null || pwd; })"
EXE="$ROOT/target/debug/pi-flash.exe"
PUI="$ROOT/target/debug/pif-ui.exe"
FIXGEN="$ROOT/test/048-共车内存/fixture.mjs"
OUTBASE="$ROOT/tmp/mem-048"
FIXROOT="$OUTBASE/fixture"

[ -x "$EXE" ] || { echo "FATAL: $EXE 不存在，先 cargo build"; exit 2; }
[ -x "$PUI" ] || { echo "FATAL: $PUI 不存在，先 cargo build"; exit 2; }
command -v node >/dev/null 2>&1 || { echo "FATAL: node 不可用"; exit 2; }

# ---------------------------------------------------------------- fixture --
rm -f "$OUTBASE/pool_counts.txt" "$OUTBASE/pool_ext_status.txt" "$OUTBASE/solo_ext_status.txt"
if [ -z "$(ls "$FIXROOT"/sessions/*/a-small.jsonl 2>/dev/null | head -1)" ]; then
  rm -rf "$FIXROOT"
  mkdir -p "$FIXROOT"
  node "$FIXGEN" "$FIXROOT" || { echo "FATAL: 夹具生成失败"; exit 2; }
fi
FIXSESSIONS="$FIXROOT/sessions"
f_in_root() { # f_in_root <name> → 会话文件 Windows 全路径（不存在 = 空）
  ls "$FIXSESSIONS"/*/"$1.jsonl" 2>/dev/null | head -1
}
A_SMALL=$(f_in_root a-small)
A_MID=$(f_in_root a-mid)
B_SMALL=$(f_in_root b-small)
TINY=$(f_in_root tiny)
REAL=$(f_in_root real)
[ -n "$A_SMALL" ] && [ -n "$A_MID" ] && [ -n "$B_SMALL" ] && [ -n "$TINY" ] || { echo "FATAL: 夹具会话缺失"; exit 2; }
HAVE_REAL=0; [ -n "$REAL" ] && HAVE_REAL=1

# ---------------------------------------------------------------- helpers --
PASS=0; FAIL=0
RESULTS=()
MEMLINES=()
expect() { # expect <用例> <说明> <退出码>
  if [ "$3" -eq 0 ]; then
    PASS=$((PASS+1)); RESULTS+=("PASS   $1  $2")
  else
    FAIL=$((FAIL+1)); RESULTS+=("FAIL   $1  $2")
  fi
  return 0
}

CUR=""; CUR_OUT=""; CUR_PFDATA=""; CUR_WIRE=""; CUR_APP_PID=""; CUR_ENV=""; CUR_APPWIN=""
P() { PI_FLASH_DIR="$CUR_PFDATA" "$PUI" "$@"; }

jcheck() { # jcheck <surface> <js 表达式（d = 快照 JSON）> → 0=真
  P snapshot "$1" 2>/dev/null | node -e 'let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>{try{const d=JSON.parse(raw);process.exit(eval("("+process.argv[1]+")")?0:1)}catch(e){process.exit(1)}})' "$2"
}
jread() { # jread <surface> <js 表达式（返回值打印）>
  P snapshot "$1" 2>/dev/null | node -e 'let raw="";process.stdin.on("data",c=>raw+=c).on("end",()=>{try{const d=JSON.parse(raw);console.log(eval("("+process.argv[1]+")"))}catch(e){console.log("")}})' "$2"
}

start_app() { # start_app（CUR_ENV/CUR_OUT/CUR_PFDATA/CUR_WIRE 由调用方先设好）
  rm -rf "$CUR_OUT" 2>/dev/null
  mkdir -p "$CUR_PFDATA" || return 1
  # shellcheck disable=SC2086
  env $CUR_ENV \
      PI_CODING_AGENT_SESSION_DIR="$FIXSESSIONS" \
      PI_FLASH_DIR="$CUR_PFDATA" PI_FLASH_AUTOMATION=auto \
      PI_FLASH_RPC_LOG="$CUR_WIRE" \
      "$EXE" > "$CUR_OUT/app.log" 2>&1 &
  CUR_APP_PID=$!
  local ok=0 i
  for i in $(seq 1 80); do ls "$CUR_PFDATA"/automation/*.json >/dev/null 2>&1 && ok=1 && break; sleep 0.25; done
  [ "$ok" = 1 ] || { echo "  [boot] automation 登记未出现"; return 1; }
  CUR_APPWIN=$(basename "$CUR_PFDATA"/automation/*.json | head -1 | sed 's/\.json//')
  P wait --path app.booted --truthy --timeout 60 >/dev/null || { echo "  [boot] app.booted 超时"; return 1; }
  return 0
}

quit_app() {
  [ -n "$CUR_APP_PID" ] || return 0
  P exec app.quit >/dev/null 2>&1
  sleep 0.5
  kill "$CUR_APP_PID" >/dev/null 2>&1
  wait "$CUR_APP_PID" 2>/dev/null
  CUR_APP_PID=""; CUR_APPWIN=""
}

# active_msgs 收敛语义（探针实测）：open 后先尾窗回灌（~8 条）→ 全量投影
# 换入终值（~2-10s 视会话体量，时长不稳定，等稳启发式会锁尾窗）。合成会话
# 终值是定常 = 主链 user+assistant 条数（5 拍律：main*0.4）：a-small=120、
# a-mid=320、b-small=120、tiny=16——直接等期望值，不猜时机。
open_and_expect() { # open_and_expect <file> <期望终值>
  MSYS2_ARG_CONV_EXCL='*' P exec session.open --arg path="$1" >/dev/null 2>&1 || return 1
  local want="$2" i v=""
  for i in $(seq 1 60); do
    v=$(jread sessions 'd.mem.active_msgs||0')
    [ "$v" = "$want" ] && { echo "$v"; return 0; }
    sleep 1.5
  done
  echo "$v"; return 1
}

switch_and_expect() { # switch_and_expect <key> <期望终值>
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$1" >/dev/null 2>&1 || { echo "-1"; return 1; }
  local want="$2" i v=""
  for i in $(seq 1 60); do
    v=$(jread sessions 'd.mem.active_msgs||0')
    [ "$v" = "$want" ] && { echo "$v"; return 0; }
    sleep 1.5
  done
  echo "$v"; return 1
}

open_real() { # open_real <file> —— real 无期望常量（源会话持续增长）：≥100 后两次相等确认
  MSYS2_ARG_CONV_EXCL='*' P exec session.open --arg path="$1" >/dev/null 2>&1 || return 1
  local i v="" a b
  for i in $(seq 1 60); do
    v=$(jread sessions 'd.mem.active_msgs||0')
    if [ "$v" -ge 100 ] 2>/dev/null; then
      sleep 1.5; a=$(jread sessions 'd.mem.active_msgs||0'); sleep 1.5; b=$(jread sessions 'd.mem.active_msgs||0')
      [ "$a" = "$b" ] && { echo "$a"; return 0; }
    fi
    sleep 1.5
  done
  echo "$v"; return 1
}

session_key() { # session_key <文件名> → 池键（= sessions[].path 原样，分隔符混合不能改写）
  jread sessions "d.sessions.find(s=>s.path.endsWith(\"$1\")).path"
}

pooled_pids() { # ext-ui.log 里 pooled spawn ok 的去重 pid 清单
  grep -o 'pooled spawn ok pid=[0-9]*' "$CUR_PFDATA/logs/ext-ui.log" 2>/dev/null | sed 's/.*pid=//' | sort -u
}
# wire 日志里两种 spawn 线都打 `=== spawn` 行：pool 路径带 multiplex 标记
# （script=multiplex.mjs），solo 路径没有——按标记区分，不能按行数清零
mux_spawns() { grep -c '=== spawn.*multiplex' "$CUR_WIRE" 2>/dev/null || true; }
solo_spawns() { grep '=== spawn' "$CUR_WIRE" 2>/dev/null | grep -vc multiplex || true; }
pooled_lines() { grep -c '\[multiplex-pool\]' "$CUR_PFDATA/logs/ext-ui.log" 2>/dev/null || true; }

node_stats_once() { # node_stats_once <app_pid> → "app_mb node_mb node_n"
  powershell -NoProfile -Command "
\$app = Get-Process -Id $1 -ErrorAction SilentlyContinue
if (-not \$app) { Write-Output '-1 -1 -1'; exit }
\$tot = 0; \$n = 0
\$kids = Get-CimInstance Win32_Process -Filter \"ParentProcessId=$1 AND Name='node.exe'\" -ErrorAction SilentlyContinue
foreach (\$k in \$kids) {
  \$p = Get-Process -Id \$k.ProcessId -ErrorAction SilentlyContinue
  if (\$p) { \$tot += \$p.WorkingSet64; \$n++ }
}
Write-Output (([math]::Round(\$app.WorkingSet64/1MB,1)).ToString() + ' ' + ([math]::Round(\$tot/1MB,1)).ToString() + ' ' + \$n)
" 2>/dev/null | tr -d '\r' | tail -1
}

sample_mem() { # sample_mem <label> —— ×5 采样取中位（app_ws node_ws node_n），记 MEMLINES
  local label="$1" i app node n appS nodeS nS
  appS=""; nodeS=""; nS=0
  for i in 1 2 3 4 5; do
    read -r app node n <<< "$(node_stats_once "$CUR_APPWIN")"
    [ -z "$app" ] && { sleep 0.4; continue; }
    appS="$appS $app"; nodeS="$nodeS $node"; [ "$n" -gt "$nS" ] 2>/dev/null && nS=$n
    sleep 0.4
  done
  local am nm
  am=$(printf '%s\n' $appS | sort -n | sed -n 3p)
  nm=$(printf '%s\n' $nodeS | sort -n | sed -n 3p)
  MEMLINES+=("MEM label=$label app_ws_mb=$am node_ws_mb=$nm node_n=$nS")
  echo "$am $nm $nS"
}

# ------------------------------------------------------------------ T0 --
case_t0() { # 缺省旗标（不设 env、干净 dev-flags）= 共车：048 全量切换真的落地
  local rc=0
  CUR_OUT="$OUTBASE/T0"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV=""
  LOG="$CUR_PFDATA/logs/ext-ui.log"
  start_app || return 1
  local c_a c_m c_b
  c_a=$(open_and_expect "$A_SMALL" 120) || rc=1
  c_m=$(open_and_expect "$A_MID" 320) || rc=1
  c_b=$(open_and_expect "$B_SMALL" 120) || rc=1
  sleep 1
  local npids nmux nsolo nnodes
  npids=$(pooled_pids | wc -l | tr -d ' ')
  nmux=$(mux_spawns); nsolo=$(solo_spawns)
  nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
  echo "  [t0] 缺省旗标 distinct_pid=$npids mux_spawn=$nmux solo_spawn=$nsolo node_n=$nnodes 计数 a=$c_a m=$c_m b=$c_b"
  [ "$npids" = "1" ] || rc=1
  [ "${nmux:-0}" -ge 1 ] 2>/dev/null || rc=1
  [ "${nsolo:-0}" = "0" ] || rc=1
  [ "$nnodes" = "1" ] || rc=1
  local m0; m0=$(sample_mem T0-default)
  quit_app
  return $rc
}

# ------------------------------------------------------------------ T1+T3 --
case_t13() { # pool=1：共车铁证 + 历史完整 + footer + 重启复原
  local rc=0
  CUR_OUT="$OUTBASE/T13"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV="PI_FLASH_MULTIPLEX_POOL=1"
  LOG="$CUR_PFDATA/logs/ext-ui.log"
  start_app || return 1

  # --- T1：三会话跨两 cwd ---
  # sessions 面按当前项目过滤：b-small（cwdB）一开，cwdA 会话就从列表消失——
  # 池键必须在每个会话收敛后立刻解析
  local c_a c_b c_m key_a key_m key_b key_r
  c_a=$(open_and_expect "$A_SMALL" 120) || rc=1
  key_a=$(session_key a-small.jsonl)
  c_m=$(open_and_expect "$A_MID" 320) || rc=1
  key_m=$(session_key a-mid.jsonl)
  c_b=$(open_and_expect "$B_SMALL" 120) || rc=1
  key_b=$(session_key b-small.jsonl)
  echo "  [t13] 装载计数 a-small=$c_a a-mid=$c_m b-small=$c_b"
  [ "$c_a" = "120" ] && [ "$c_m" = "320" ] && [ "$c_b" = "120" ] || rc=1
  [ -n "$key_a" ] && [ -n "$key_m" ] && [ -n "$key_b" ] || { echo "  [t13] 池键解析为空 a=${key_a:0:30} m=${key_m:0:30} b=${key_b:0:30}"; quit_app; return 1; }
  sleep 1   # 末会话 spawn ok 日志落盘余量
  local npids nlines nmux nsolo nnodes runtkeys
  npids=$(pooled_pids | wc -l | tr -d ' ')
  nlines=$(grep -c 'pooled spawn ok' "$LOG" 2>/dev/null || true)
  nmux=$(mux_spawns)
  nsolo=$(solo_spawns)
  nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
  runtkeys=$(jread sessions 'd.runtimes.length')
  echo "  [t13] pooled_ok=$nlines distinct_pid=$npids mux_spawn=$nmux solo_spawn=$nsolo node_n=$nnodes rtkeys=$runtkeys"
  [ "${nlines:-0}" -ge 3 ] 2>/dev/null || rc=1
  [ "$npids" = "1" ] || rc=1
  [ "$nmux" -ge 1 ] 2>/dev/null || rc=1
  [ "$nsolo" = "0" ] || rc=1
  [ "$nnodes" = "1" ] || rc=1
  [ "$runtkeys" -ge 3 ] 2>/dev/null || rc=1
  local m13; m13=$(sample_mem T13-pool)
  echo "  [t13] pool 内存采样: $m13"

  # --- T3：历史完整（与 solo 基线对照） + footer + 重启 ---
  # 切走再切回：投影不串味、计数稳定（P2c deferred 队列的 app 层回归）
  local ra rm_ rb
  ra=$(switch_and_expect "$key_m" 320); rm_=$(switch_and_expect "$key_a" 120)
  [ "$ra" = "320" ] || rc=1
  [ "$rm_" = "120" ] || rc=1
  rb=$(switch_and_expect "$key_b" 120)
  [ "$rb" = "120" ] || rc=1
  echo "  [t13] 切换往返计数 a=$rm_ m=$ra b=$rb"

  # real 会话：footer ext_status（3.3.2 修复锚）+ SetStatus 投递日志。
  # 条目有呈现时限——文件抓取必须在 open 后同延迟（+1s）做，晚了只剩常驻条
  if [ "$HAVE_REAL" = "1" ]; then
    c_r=$(open_real "$REAL") || rc=1
    key_r=$(session_key real.jsonl)
    sleep 1   # get_state/footer 状态条目落位
    local ext_n plev
    ext_n=$(jread session 'd.exists&&d.ext_status?d.ext_status.length:-1')
    plev=$(grep -c 'pool-ev: ui method=' "$LOG" 2>/dev/null || true)
    jread session '(d.ext_status||[]).map(x=>x.join("|")).join(";;")' > "$OUTBASE/pool_ext_status.txt" 2>/dev/null
    echo "  [t13] real 装载=$c_r footer 条目=$ext_n pool-ev 行=$plev"
    [ "$ext_n" -ge 1 ] 2>/dev/null || rc=1
    [ "$plev" -ge 1 ] 2>/dev/null || rc=1
  else
    echo "  [t13] 无 real 夹具，footer 断言跳过（降级）"
    c_r=""; ext_n=""
  fi

  # 重启复原（验收③：重开后历史完整）
  quit_app
  start_app || return 1
  local r2a r2m r2b npids2
  r2a=$(open_and_expect "$A_SMALL" 120) || rc=1
  r2m=$(open_and_expect "$A_MID" 320) || rc=1
  r2b=$(open_and_expect "$B_SMALL" 120) || rc=1
  sleep 1
  npids2=$(pooled_pids | wc -l | tr -d ' ')
  echo "  [t13] 重启后计数 a=$r2a m=$r2m b=$r2b distinct_pid=$npids2"
  [ "$r2a" = "$c_a" ] || rc=1
  [ "$r2m" = "$c_m" ] || rc=1
  [ "$r2b" = "$c_b" ] || rc=1
  [ "$npids2" = "1" ] || rc=1
  if [ "$HAVE_REAL" = "1" ]; then
    local r2r ext2
    r2r=$(open_real "$REAL") || rc=1
    sleep 1
    ext2=$(jread session 'd.exists&&d.ext_status?d.ext_status.length:-1')
    echo "  [t13] 重启后 real=$r2r footer=$ext2"
    [ "$r2r" = "$c_r" ] || rc=1
    [ "$ext2" = "$ext_n" ] || rc=1
  fi

  # 内存采样（重启后共车稳态，留 A/B 用）
  local m13b; m13b=$(sample_mem T13-pool-restart)

  # solo 基线存档给 T2 对照（同夹具同构建）
  printf '%s\n%s\n%s\n' "$c_a" "$c_m" "$c_b" > "$OUTBASE/pool_counts.txt"
  quit_app
  return $rc
}

# ------------------------------------------------------------------ T2 --
case_t2() { # solo 回滚对照（PI_FLASH_MULTIPLEX_POOL=0）：3 会话 3 进程 + 基线计数 + 内存采样
  local rc=0
  CUR_OUT="$OUTBASE/T2"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV="PI_FLASH_MULTIPLEX_POOL=0"
  start_app || return 1
  local c_a c_m c_b
  c_a=$(open_and_expect "$A_SMALL" 120) || rc=1
  c_m=$(open_and_expect "$A_MID" 320) || rc=1
  c_b=$(open_and_expect "$B_SMALL" 120) || rc=1
  sleep 1
  local nspawn nmux nlines nnodes
  nspawn=$(solo_spawns)
  nmux=$(mux_spawns)
  nlines=$(pooled_lines)
  nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
  echo "  [t2] solo_spawn=$nspawn mux_spawn=$nmux pool_lines=$nlines node_n=$nnodes 计数 a=$c_a m=$c_m b=$c_b"
  [ "$nspawn" -ge 3 ] 2>/dev/null || rc=1
  [ "${nmux:-0}" = "0" ] || rc=1
  [ "$nlines" = "0" ] || rc=1
  [ "$nnodes" = "3" ] || rc=1
  # 计数与 pool 实例逐会话相等（同构建同夹具 → 投影确定性）
  if [ -f "$OUTBASE/pool_counts.txt" ]; then
    local pa pm pb
    pa=$(sed -n 1p "$OUTBASE/pool_counts.txt"); pm=$(sed -n 2p "$OUTBASE/pool_counts.txt"); pb=$(sed -n 3p "$OUTBASE/pool_counts.txt")
    [ "$c_a" = "$pa" ] && [ "$c_m" = "$pm" ] && [ "$c_b" = "$pb" ] || { echo "  [t2] 计数与 pool 不等 a:$c_a/$pa m:$c_m/$pm b:$c_b/$pb"; rc=1; }
  else
    echo "  [t2] 无 pool 基线（T13 未先跑？），计数对照跳过"
    rc=1
  fi
  local m2; m2=$(sample_mem T2-solo)
  echo "  [t2] solo 内存采样: $m2"
  # real 会话 footer：solo 侧基线（open 后 +1s 同协议抓取），与 pool 侧逐条相等（③两模式一致性）
  if [ "$HAVE_REAL" = "1" ]; then
    open_real "$REAL" >/dev/null 2>&1
    sleep 1
    jread session '(d.ext_status||[]).map(x=>x.join("|")).join(";;")' > "$OUTBASE/solo_ext_status.txt" 2>/dev/null
    if [ -f "$OUTBASE/pool_ext_status.txt" ]; then
      # usage 条带相对时间（↻ 4h6m）+ 滑窗配额百分比（98%），都随 wall-clock
      # 老化——两实例运行差几分钟就翻转；归一化后比（验收③比内容一致不是时钟）
      norm() { sed -E 's/↻ [0-9]+[a-z]+([0-9]+[a-z]+)?/↻ T/g; s/[0-9]+%/%/g' "$1"; }
      if ! diff -q <(norm "$OUTBASE/pool_ext_status.txt") <(norm "$OUTBASE/solo_ext_status.txt") >/dev/null 2>&1; then
        echo "  [t2] footer 条目两模式不等："
        echo "    pool: $(cat "$OUTBASE/pool_ext_status.txt")"
        echo "    solo: $(cat "$OUTBASE/solo_ext_status.txt")"
        rc=1
      else
        echo "  [t2] footer 条目两模式相等 ✓ ($(cat "$OUTBASE/solo_ext_status.txt" | head -c 120)…)"
      fi
    fi
  fi
  quit_app
  return $rc
}

# ------------------------------------------------------------------ T4 --
case_t4() { # 崩溃演练：杀 node → 整组广播断线 → 池清表回 Idle 干净重建
  local rc=0
  CUR_OUT="$OUTBASE/T4"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV="PI_FLASH_MULTIPLEX_POOL=1"
  LOG="$CUR_PFDATA/logs/ext-ui.log"
  start_app || return 1
  # sessions 面按当前项目过滤：每个会话收敛后立刻解析池键（同 T13）
  local key_a key_m key_b hp
  open_and_expect "$A_SMALL" 120 >/dev/null || rc=1
  key_a=$(session_key a-small.jsonl)
  open_and_expect "$A_MID" 320 >/dev/null || rc=1
  key_m=$(session_key a-mid.jsonl)
  open_and_expect "$B_SMALL" 120 >/dev/null || rc=1
  key_b=$(session_key b-small.jsonl)
  [ -n "$key_a" ] && [ -n "$key_m" ] && [ -n "$key_b" ] || { echo "  [t4] 池键解析为空"; quit_app; return 1; }
  sleep 1
  local old_pid npids_before
  old_pid=$(pooled_pids | head -1)
  npids_before=$(pooled_pids | wc -l | tr -d ' ')
  [ "$npids_before" = "1" ] && [ -n "$old_pid" ] || { echo "  [t4] 前置不成立 pid=$old_pid"; quit_app; return 1; }
  MSYS2_ARG_CONV_EXCL='*' taskkill /PID "$old_pid" /F >/dev/null 2>&1
  # 杀失败不能静默继续（首轮 //PID 被 ARG_CONV_EXCL 原样传给 taskkill，
  # 参数无效静默失败，后面全错）——验证进程真的没了再往下走
  local dead=0 i
  for i in $(seq 1 20); do
    sleep 0.5
    powershell -NoProfile -Command "if (Get-Process -Id $old_pid -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }" >/dev/null 2>&1 && { dead=1; break; }
  done
  [ "$dead" = "1" ] || { echo "  [t4] taskkill 未生效 pid=$old_pid 仍在"; quit_app; return 1; }
  echo "  [t4] 强杀 node pid=$old_pid ✓"
  sleep 3   # EOF 泵死亡轮落位
  # 整组广播：三会话 has_process=false（pump 死亡轮清 agent.session）
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$key_a" >/dev/null 2>&1; sleep 0.5
  hp=$(jread session 'd.exists&&!d.has_process')
  [ "$hp" = "true" ] || { echo "  [t4] a-small 未断线"; rc=1; }
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$key_m" >/dev/null 2>&1; sleep 0.5
  hp=$(jread session 'd.exists&&!d.has_process')
  [ "$hp" = "true" ] || { echo "  [t4] a-mid 未断线"; rc=1; }
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$key_b" >/dev/null 2>&1; sleep 0.5
  hp=$(jread session 'd.exists&&!d.has_process')
  [ "$hp" = "true" ] || { echo "  [t4] b-small 未断线"; rc=1; }
  # 池清表回 Idle：开新会话 = 干净重建（新 pid ≠ 旧 pid）
  local c_t new_pid npids_after
  c_t=$(open_and_expect "$TINY" 16) || rc=1
  sleep 1
  new_pid=$(pooled_pids | grep -v "^${old_pid}$" | head -1)
  npids_after=$(pooled_pids | wc -l | tr -d ' ')
  echo "  [t4] tiny 装载=$c_t 新pid=$new_pid 全程distinct=$npids_after"
  [ -n "$new_pid" ] || rc=1
  [ "$npids_after" = "2" ] || rc=1
  # 死会话不自愈（重连=用户动作，与 solo 等价；这里只验它不会假装活着）
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$key_a" >/dev/null 2>&1; sleep 0.5
  hp=$(jread session 'd.exists&&!d.has_process')
  [ "$hp" = "true" ] || { echo "  [t4] a-small 死会话意外复活"; rc=1; }
  local m4; m4=$(sample_mem T4-post-crash)
  quit_app
  return $rc
}

# ------------------------------------------------------------------ T5 --
case_t5() { # SLOW：retire 平移——单退留车、N=0 杀进程（~4min）
  local rc=0
  CUR_OUT="$OUTBASE/T5"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV="PI_FLASH_MULTIPLEX_POOL=1"
  LOG="$CUR_PFDATA/logs/ext-ui.log"
  start_app || return 1
  open_and_expect "$A_SMALL" 120 >/dev/null || rc=1
  open_and_expect "$A_MID" 320 >/dev/null || rc=1
  local key_a key_m pid0 amid_loaded
  key_a=$(session_key a-small.jsonl)
  key_m=$(session_key a-mid.jsonl)
  [ -n "$key_a" ] && [ -n "$key_m" ] || { echo "  [t5] 池键解析为空"; quit_app; return 1; }
  pid0=$(pooled_pids | head -1)
  # a-mid 失焦（活跃切回 a-small），等退役窗 60s + tick 30s
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$key_a" >/dev/null 2>&1
  echo "  [t5] 等 a-mid 失焦退役（~100s）..."
  local gone=0 i
  for i in $(seq 1 40); do
    sleep 5
    amid_loaded=$(jread sessions 'd.sessions.find(s=>s.path.endsWith("a-mid.jsonl")).loaded')
    [ "$amid_loaded" = "false" ] && { gone=1; break; }
  done
  [ "$gone" = "1" ] || { echo "  [t5] a-mid 未退役（loaded=$amid_loaded）"; quit_app; return 1; }
  local nnodes pid1
  nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
  pid1=$(pooled_pids | head -1)
  echo "  [t5] a-mid 退役后 loaded=false node_n=$nnodes pid=$pid1"
  [ "$nnodes" = "1" ] || rc=1     # N=1 不杀进程
  [ "$pid1" = "$pid0" ] || rc=1
  # 再激活 a-mid：spawn 分叉复接（同进程新实例）
  local c_re
  c_re=$(open_and_expect "$A_MID" 320) || rc=1
  echo "  [t5] a-mid 复接装载=$c_re"
  # a-small 失焦 → 退 → N=0 整进程杀
  MSYS2_ARG_CONV_EXCL='*' P exec session.switch --arg key="$key_m" >/dev/null 2>&1
  echo "  [t5] 等 a-small 退役 + N=0 杀进程（~100s）..."
  gone=0
  for i in $(seq 1 40); do
    sleep 5
    nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
    if [ "$nnodes" = "0" ] 2>/dev/null; then gone=1; break; fi
  done
  [ "$gone" = "1" ] || { echo "  [t5] N=0 后 node 进程未消失（node_n=$nnodes）"; rc=1; }
  echo "  [t5] N=0 node 进程已杀 ✓"
  local left
  left=$(jread sessions 'd.sessions.filter(x=>x.loaded).length')
  [ "$left" = "0" ] || { echo "  [t5] N=0 后仍有 loaded=$left"; rc=1; }
  quit_app
  return $rc
}

# ------------------------------------------------------------------ T10 --
case_t10() { # 十会话规模量化：共车 1 node vs 独立 10 node（用户指定的大池口径）
  local rc=0 i nm
  local files=()
  for i in $(seq 1 10); do files+=("s$(printf '%02d' "$i").jsonl"); done

  # --- pool 侧：10 会话共车 ---
  CUR_OUT="$OUTBASE/T10-pool"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV="PI_FLASH_MULTIPLEX_POOL=1"
  LOG="$CUR_PFDATA/logs/ext-ui.log"
  start_app || return 1
  local c
  for f in "${files[@]}"; do
    c=$(open_and_expect "$(f_in_root "$f")" 120) || rc=1
    [ "$c" = "120" ] || echo "  [t10-pool] $f 计数=$c（期望 120）"
  done
  sleep 1
  local nmux nsolo nnodes pids
  nmux=$(mux_spawns); nsolo=$(solo_spawns)
  nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
  pids=$(pooled_pids | wc -l | tr -d ' ')
  echo "  [t10-pool] mux_spawn=$nmux solo_spawn=$nsolo node_n=$nnodes distinct_pid=$pids"
  [ "${nmux:-0}" -ge 1 ] 2>/dev/null || rc=1
  [ "${nsolo:-0}" = "0" ] || rc=1
  [ "$nnodes" = "1" ] || rc=1
  [ "$pids" = "1" ] || rc=1
  local mp; mp=$(sample_mem T10-pool)
  echo "  [t10-pool] 内存采样: $mp"
  quit_app

  # --- solo 侧：同 10 会话独立（回滚旗标 =0，缺省已共车）---
  CUR_OUT="$OUTBASE/T10-solo"; CUR_PFDATA="$CUR_OUT/pfdata"; CUR_WIRE="$CUR_OUT/wire.log"
  CUR_ENV="PI_FLASH_MULTIPLEX_POOL=0"
  LOG="$CUR_PFDATA/logs/ext-ui.log"
  start_app || return 1
  for f in "${files[@]}"; do
    c=$(open_and_expect "$(f_in_root "$f")" 120) || rc=1
    [ "$c" = "120" ] || echo "  [t10-solo] $f 计数=$c（期望 120）"
  done
  sleep 1
  nmux=$(mux_spawns); nsolo=$(solo_spawns)
  nnodes=$(node_stats_once "$CUR_APPWIN" | awk '{print $3}')
  echo "  [t10-solo] solo_spawn=$nsolo mux_spawn=$nmux node_n=$nnodes"
  [ "${nsolo:-0}" -ge 10 ] 2>/dev/null || rc=1
  [ "${nmux:-0}" = "0" ] || rc=1
  [ "$nnodes" = "10" ] || rc=1
  local ms; ms=$(sample_mem T10-solo)
  echo "  [t10-solo] 内存采样: $ms"
  quit_app

  # 对账：node 侧差额直接打在结果里（省了多少、几份底座）
  local pn=$(echo "$mp" | awk '{print $2}')
  local sn=$(echo "$ms" | awk '{print $2}')
  if [ -n "$pn" ] && [ -n "$sn" ]; then
    awk -v p="$pn" -v s="$sn" 'BEGIN {
      d=s-p; pct=(s>0)?(d/s*100):0;
      printf "  [t10] node 侧：solo %.1f MB - pool %.1f MB = 省 %.1f MB (%.0f%%) ≈ 9 份 V8 底座\n", s, p, d, pct
    }'
  fi
  return $rc
}

# ------------------------------------------------------------------ main --
desc_of() {
  case "$1" in
    T0)  echo "缺省旗标 = 共车（P4 全量切换落地）：3 会话 1 pid 1 node，零 solo spawn" ;;
    T13) echo "pool=1 共车铁证（同 pid/零 solo spawn/1 node/跨 cwd）+ 历史完整 + footer + 重启复原" ;;
    T2)  echo "solo 回滚对照（旗标=0）：3 会话 3 进程 3 pid、零 pool 行、计数=pool、采样" ;;
    T4)  echo "崩溃演练：整组广播断线、池清表回 Idle 新 pid 重建、死会话不自愈" ;;
    T10) echo "十会话规模量化：共车 1 node vs 独立 10 node（内存对账）" ;;
    T5)  echo "retire 平移：单退留车 N=1、N=0 整进程杀" ;;
  esac
}

CASES="${*:-T0 T13 T2 T4 T10}"
[ "${SLOW:-0}" = "1" ] && CASES="$CASES T5"
mkdir -p "$OUTBASE"
for C in $CASES; do
  CUR="$C"
  echo "== $C =="
  "case_$(printf '%s' "$C" | tr 'A-Z' 'a-z')"
  rc_of=$?
  expect "$C" "$(desc_of "$C")" "$rc_of"
done

echo
echo "==================== test/048-共车内存 结果 ===================="
for r in "${RESULTS[@]}"; do echo "  $r"; done
echo "----------------------------------------------------------"
for m in "${MEMLINES[@]}"; do echo "  $m"; done
echo "----------------------------------------------------------"
echo "  PASS=$PASS FAIL=$FAIL"
[ "$FAIL" -eq 0 ] || exit 1
exit 0
