#!/usr/bin/env bash
# 080 T5：发版提速件的单测——不联网、不编译、不跑发版。
# 覆盖两处：
#   scripts/gate.sh      —— CI 确认的判定 + 本地兜底的并行/汇总（gh / cargo / node 用 PATH 桩替身）
#   scripts/release.sh   —— copy_tree / warm_tree / 体积统计 / 验收包就绪段（从脚本里原样抽出后
#                           单测，做法见 docs/agents/engineering.md「发版脚本」节）
# 夹具落系统临时目录；验收段的提示音经 powershell 桩吞掉（回收站操作仍走真 powershell）。
# 用法：bash "test/080-模块化载荷更新/T5-发版提速/t5_release_hot_path.sh"      # --keep 留夹具现场
set -uo pipefail
ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$ROOT"

PASS=0; FAIL=0
ok()  { PASS=$((PASS + 1)); echo "  ✓ $1"; }
ko()  { FAIL=$((FAIL + 1)); echo "  ✗ $1"; }
# assert <名称> <条件命令…>：条件命令退出 0 记通过
assert() { local name=$1; shift; if "$@"; then ok "$name"; else ko "$name"; fi; }
has()    { grep -qF -- "$2" <<< "$1"; }
nothas() { ! grep -qF -- "$2" <<< "$1"; }
rc_is()  { [[ $rc -eq $1 ]]; }
eq()     { [[ $1 == "$2" ]]; }
exists() { [[ -e $1 ]]; }
missing() { [[ ! -e $1 ]]; }

FX=$(mktemp -d); BIN="$FX/bin"; mkdir -p "$BIN"
cleanup() { [[ "${1:-}" == "--keep" ]] && { echo "夹具保留：$FX"; return; }; rm -rf "$FX"; }

# ---- 桩替身 -----------------------------------------------------------------
cat > "$BIN/gh" <<'EOF'
#!/usr/bin/env bash
# 只认 gate.sh 那一条 `gh run list`，按 GH_MODE 回放
case "${GH_MODE:-}" in
  success)   printf 'push\tcompleted\tsuccess\thttps://example.invalid/runs/1\n' ;;
  cancelled) printf 'push\tcompleted\tcancelled\thttps://example.invalid/runs/2\n' ;;
  running)   printf 'push\tin_progress\t-\thttps://example.invalid/runs/3\n' ;;
  error)     echo "gh: network unreachable" >&2; exit 1 ;;
  *)         ;;   # 查不到：空输出、退出 0
esac
EOF
cat > "$BIN/cargo" <<'EOF'
#!/usr/bin/env bash
# 兜底必须限并行度（-j 2），桩顺手把它钉住
[[ "$1 $2 $3 $4" == "test --quiet -j 2" ]] || { echo "stub cargo: unexpected args $*" >&2; exit 2; }
[[ -z "${FAKE_CARGO_OUT:-}" ]] || cat "$FAKE_CARGO_OUT"
exit "${FAKE_CARGO_RC:-0}"
EOF
cat > "$BIN/node" <<'EOF'
#!/usr/bin/env bash
[[ "$1" == "npm/test/e2e.js" ]] || { echo "stub node: unexpected args $*" >&2; exit 2; }
echo "e2e stub line"
exit "${FAKE_NODE_RC:-0}"
EOF
WIN="$(cygpath -u "${SYSTEMROOT:-/c/Windows}")/System32"
PS_REAL="$WIN/WindowsPowerShell/v1.0/powershell.exe"
cat > "$BIN/powershell" <<EOF
#!/usr/bin/env bash
case "\$*" in *beep*) exit 0 ;; esac
exec "$PS_REAL" "\$@"
EOF
chmod +x "$BIN"/*
TAR="$WIN/tar.exe"

# run_gate：按调用处的前缀环境变量（GH_MODE / FAKE_*）跑 gate.sh，结果落 out / rc
run_gate() {
  out=$( ( export GH_MODE="${GH_MODE:-}" FAKE_CARGO_OUT="${FAKE_CARGO_OUT:-}" \
                 FAKE_CARGO_RC="${FAKE_CARGO_RC:-}" FAKE_NODE_RC="${FAKE_NODE_RC:-}"
           PATH="$BIN:$PATH" PF_GATE_SHA=abc1234 scripts/gate.sh ) 2>&1 ); rc=$?
}

# =============================================================================
echo "== 1. gate.sh：CI 确认的判定 =="
GH_MODE=success run_gate
assert "CI 绿 → 秒过（exit 0）" rc_is 0
assert "  报出提交与通过原因" has "$out" "门禁通过：CI 在 abc1234 上已绿"
assert "  不进本地兜底" nothas "$out" "本地兜底"

GH_MODE=running run_gate
assert "CI 还在跑 → 走本地兜底并通过（桩全绿，exit 0）" rc_is 0
assert "  回显 CI 状态行" has "$out" "in_progress"

GH_MODE=cancelled run_gate
assert "CI 被取消 → 本地兜底（exit 0）" rc_is 0
assert "  回显 cancelled" has "$out" "cancelled"

GH_MODE=error run_gate
assert "gh 报错 → 本地兜底（exit 0）" rc_is 0
assert "  说明 gh 查不到并指明 stderr 落点" has "$out" "tmp/gate-ci.err"

echo "== 2. gate.sh：本地兜底的汇总 =="
printf '   Compiling app\ntest result: ok. 10 passed; 0 failed; 0 ignored\ntest result: ok. 3 passed; 0 failed; 0 ignored\n' > "$FX/good.log"
printf 'test result: FAILED. 1 passed; 1 failed\nfailures:\n    tests::x\n' > "$FX/failed.log"
GH_MODE=none FAKE_CARGO_OUT="$FX/good.log" run_gate
assert "无 CI 记录 + 兜底全绿 → exit 0" rc_is 0
assert "  cargo 报 ok 组数" has "$out" "2 组 ok"
assert "  e2e 一行 ✓" has "$out" "✓ node npm/test/e2e.js exit=0"
assert "  静态守卫真跑过" has "$out" "✓ scripts/check_arch.sh --static exit=0"

GH_MODE=none FAKE_CARGO_OUT="$FX/failed.log" run_gate
assert "cargo 退出 0 但日志有 FAILED → 仍判红（exit 1）" rc_is 1
assert "  印出失败段" has "$out" "tests::x"

GH_MODE=none FAKE_CARGO_RC=101 run_gate
assert "cargo 非零退出 → exit 1" rc_is 1
assert "  回显 cargo 退出码" has "$out" "exit=101"

GH_MODE=none FAKE_NODE_RC=1 run_gate
assert "e2e 失败 → exit 1" rc_is 1
assert "  e2e 整份日志回显" has "$out" "e2e stub line"

printf '   Compiling app\ntest "vendor_x" ...\nmemory allocation of 2097152 bytes failed\nerror: could not compile `app` (test "vendor_x")\n' > "$FX/oom.log"
GH_MODE=none FAKE_CARGO_OUT="$FX/oom.log" FAKE_CARGO_RC=101 run_gate
assert "cargo 因内存不足失败 → exit 1" rc_is 1
assert "  明确提示是内存不够而不是代码问题" has "$out" "这是内存不够，不是代码问题"

# =============================================================================
echo "== 3. release.sh：copy_tree（robocopy 拷树） =="
awk '/^copy_tree\(\) \{/ { p = 1 } p { print } p && /^\}/ { exit }' scripts/release.sh > "$FX/copy_tree.sh"
source "$FX/copy_tree.sh"
SRC="$FX/src/pkg"; mkdir -p "$SRC/a/b" "$SRC/empty"
for i in $(seq 1 40); do
  printf 'file %d\n' "$i" > "$SRC/a/f$i.txt"; printf 'deep %d\n' "$i" > "$SRC/a/b/g$i.txt"
done
out=$(copy_tree "$SRC" "$FX/dst/pkg" 2>&1); rc=$?
assert "拷贝成功（exit 0、无输出）" rc_is 0
assert "  robocopy 静默" eq "$out" ""
assert "  文件数一致（80）" eq "$(find "$FX/dst/pkg" -type f | wc -l)" "80"
assert "  内容逐字节一致" diff -r "$SRC" "$FX/dst/pkg"
assert "  空目录也拷（/E）" exists "$FX/dst/pkg/empty"
out=$( (copy_tree "$FX/does-not-exist" "$FX/dst/none") 2>&1 ); rc=$?
assert "源不存在 → exit 1" rc_is 1
assert "  报错正文指明 robocopy" has "$out" "robocopy 失败"

echo "== 3b. release.sh：warm_tree（拷后预热） =="
awk '/^warm_tree\(\) \{/ { p = 1 } p { print } p && /^\}/ { exit }' scripts/release.sh > "$FX/warm_tree.sh"
source "$FX/warm_tree.sh"
out=$(warm_tree "$FX/dst/pkg" 2>&1); rc=$?
assert "预热成功（exit 0、无输出）" rc_is 0
assert "  静默" eq "$out" ""
assert "  文件数不变（80）" eq "$(find "$FX/dst/pkg" -type f | wc -l)" "80"
assert "  内容不变" diff -r "$SRC" "$FX/dst/pkg"
out=$(warm_tree "$FX/does-not-exist" 2>&1); rc=$?
assert "目录不存在 → 非零退出（调用方只告警不中止）" rc_is 1

echo "== 4. release.sh：体积统计（node 遍历） =="
SIZE="$FX/size"; mkdir -p "$SIZE/dist/pi-flash/b" "$SIZE/dist/pi-flash/d"
head -c 1572864 /dev/zero > "$SIZE/dist/pi-flash/a.bin"      # 1.5 MiB
head -c 786432  /dev/zero > "$SIZE/dist/pi-flash/b/c.bin"    # 0.75 MiB
sed -n "/^TREE_REPORT=\$(node -e '/,/' dist\/pi-flash 2>\/dev\/null) || TREE_REPORT=\"\"/p" scripts/release.sh > "$FX/tree.sh"
( cd "$SIZE" && source "$FX/tree.sh" && printf '%s\n' "$TREE_REPORT" ) > "$FX/tree.out" 2> "$FX/tree.err"
assert "抽出的统计段在夹具上跑通" diff "$FX/tree.err" /dev/null
assert "  首行 = 总量整 MiB（2.25 → 2）" eq "$(head -n 1 "$FX/tree.out")" "2"
expected=$'2\ta.bin\n1\tb\n0\td'
assert "  明细按体积降序、向上取整" eq "$(tail -n +2 "$FX/tree.out")" "$expected"

# =============================================================================
echo "== 5. release.sh：验收包就绪段 =="
sed -n '/^# ACCEPT_BEGIN/,/^# ACCEPT_END/p' scripts/release.sh > "$FX/accept-block.sh"
PKG="$FX/ziproot/pi-flash"; mkdir -p "$PKG" "$FX/dist"
echo "i am the exe" > "$PKG/pi-flash.exe"; echo "说明" > "$PKG/启动说明.txt"; echo "shim" > "$PKG/pi.exe"
( cd "$FX/ziproot" && "$TAR" -a --options zip:hdrcharset=UTF-8 -cf "$FX/dist/pi-flash-9.9.9-win32-x64.zip" pi-flash )
ROOT="$FX" VERSION=9.9.9 ZIP_NAME=pi-flash-9.9.9-win32-x64.zip
source "$FX/accept-block.sh"
accept() { ( export PATH="$BIN:$PATH" ACCEPT_DIR="$1"; accept_prepare ); }

out=$(accept "$FX/no-such-dir" 2>&1); rc=$?
assert "验收目录不存在 → exit 1" rc_is 1
assert "  提示可用 PF_ACCEPT_DIR 指定" has "$out" "验收目录不存在"

DL="$FX/下载"; mkdir -p "$DL/pi-flash/stale"; echo old > "$DL/pi-flash/pi-flash.exe"
out=$(accept "$DL" 2>&1); rc=$?
assert "旧目录在 → 送回收站后解压新包（exit 0）" rc_is 0
assert "  旧内容已清" missing "$DL/pi-flash/stale"
assert "  包内文件就位" eq "$(cat "$DL/pi-flash/pi-flash.exe")" "i am the exe"
assert "  非 ASCII 条目名落盘正确" exists "$DL/pi-flash/启动说明.txt"
assert "  中文路径可用" has "$out" "✓ 验收包已解压到"

cp "$(command -v node)" "$DL/pi-flash/node.exe"
"$DL/pi-flash/node.exe" -e "setTimeout(() => {}, 60000)" & BUSY=$!
sleep 2
out=$(accept "$DL" 2>&1); rc=$?
assert "目录下有进程在跑 → 探锁拦下（exit 1）" rc_is 1
assert "  指出被占用的 exe" has "$out" "node.exe 被占用"
assert "  旧目录原样保留（没去删）" eq "$(cat "$DL/pi-flash/pi-flash.exe")" "i am the exe"
kill "$BUSY" 2>/dev/null; wait "$BUSY" 2>/dev/null
sleep 1
out=$(accept "$DL" 2>&1); rc=$?
assert "进程关掉后 → 正常替换（exit 0）" rc_is 0

echo
echo "T5: $PASS 通过, $FAIL 失败"
cleanup "${1:-}"
[[ $FAIL -eq 0 ]]
