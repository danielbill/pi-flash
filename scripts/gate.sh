#!/usr/bin/env bash
# scripts/gate.sh — 发版门禁（RELEASE.md §2）：确认当前提交的 CI，不绿才本地兜底。
#
# 用法：
#   scripts/gate.sh                      # 查 HEAD 上 ci.yml 的结论，绿即过（秒级）
#   PF_GATE_LOCAL=1 scripts/gate.sh      # 不查 CI，直接走本地兜底
#   PF_GATE_SHA=<sha> scripts/gate.sh    # 查指定提交而非 HEAD（自测用）
#   PF_GATE_JOBS=<n>                     # 兜底里 cargo test 的并行度（默认 2，见文件头）
#
# 为什么是「确认」不是「重跑」：ci.yml 每次 push 都在 Windows runner 上跑全量（check_arch
# 完整版 = dev 构建 + 全工作区测试、pi-link 测试、e2e），发版时的 HEAD 早已有结论；pre-push
# 钩子每次推送另跑过 check_arch §1-§4。此前发版前在本地把这整套再串行跑一遍
# （cargo check → cargo test -p pi-link → e2e → check_arch），0.10.7 实录 15 分钟——
# 同一份代码的第三遍检查。
#
# 本地兜底（CI 红 / 被取消 / 还没跑完 / gh 查不到时自动走）= 同一套检查去掉重复：
#   cargo test --quiet -j 2（全工作区，含 pi-link；cargo check 与 check_arch §5 的 dev 构建
#   都是它的子集）∥ node npm/test/e2e.js ∥ scripts/check_arch.sh --static，三者并行；
#   cargo 限 2 路是为了不把内存吃穿（见下），冷测试产物约 6–10 分钟。
# 日志纪律同 docs/agents/engineering.md「发版脚本」节：全量输出落 tmp/gate-*.log，逐项
# 回显 exit 码，不接 `| tail`（管道后退出码是 tail 的）。

set -uo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)
mkdir -p "$ROOT/tmp"
[[ $# -eq 0 ]] || { echo "用法: scripts/gate.sh（开关走环境变量 PF_GATE_LOCAL / PF_GATE_SHA，见文件头）"; exit 1; }
SHA=${PF_GATE_SHA:-$(git rev-parse HEAD 2>/dev/null)} || { echo "✗ 取不到 HEAD（不在 git 仓库里？）"; exit 1; }

# --- 1. 确认 CI -------------------------------------------------------------
if [[ -z "${PF_GATE_LOCAL:-}" ]]; then
  # 每行：event<TAB>status<TAB>conclusion<TAB>url；--jq 是 gh 自带的，不依赖本机 jq
  RUNS=$(gh run list --workflow=ci.yml --commit "$SHA" --limit 10 \
           --json status,conclusion,event,url \
           --jq '.[] | "\(.event)\t\(.status)\t\(.conclusion // "-")\t\(.url)"' \
         2> "$ROOT/tmp/gate-ci.err") || RUNS=""
  if [[ -n "$RUNS" ]] && grep -q $'\tcompleted\tsuccess\t' <<< "$RUNS"; then
    echo "✓ 门禁通过：CI 在 ${SHA:0:8} 上已绿（check_arch 完整版 + pi-link 测试 + e2e）"
    grep $'\tcompleted\tsuccess\t' <<< "$RUNS" | head -1 | cut -f4 | sed 's/^/    /'
    exit 0
  fi
  echo "    CI 未能确认（${SHA:0:8}），改走本地兜底："
  if [[ -z "$RUNS" ]]; then
    echo "      gh 查不到该提交的 ci.yml 运行（没推送 / 网络不通 / 未登录），stderr 见 tmp/gate-ci.err"
  else
    sed 's/^/      /' <<< "$RUNS"
  fi
fi

# --- 2. 本地兜底 -----------------------------------------------------------
echo "==> 本地兜底：cargo test --quiet -j ${PF_GATE_JOBS:-2} ∥ e2e ∥ check_arch --static（全量日志 tmp/gate-*.log）"
GATE_T0=$SECONDS
# -j 2：cargo 默认按逻辑核数并行（本机 16），全工作区测试构建里几个 60MB 级测试二进制同时
# 链接会把提交内存吃穿（2026-12-22 实录：15GB 内存、空闲提交 10GB 时 rustc 报
# `memory allocation of 2097152 bytes failed`）。PF_GATE_JOBS 可调。
( cargo test --quiet -j "${PF_GATE_JOBS:-2}" > "$ROOT/tmp/gate-cargo-test.log" 2>&1; echo $? > "$ROOT/tmp/gate-cargo-test.rc" ) &
( node npm/test/e2e.js                > "$ROOT/tmp/gate-e2e.log"       2>&1; echo $? > "$ROOT/tmp/gate-e2e.rc" ) &
( bash scripts/check_arch.sh --static > "$ROOT/tmp/gate-arch.log"      2>&1; echo $? > "$ROOT/tmp/gate-arch.rc" ) &
wait

FAIL=0
# gate_rc <日志>：取同名 .rc；取不到按失败算（宁可红）
gate_rc() { cat "${1%.log}.rc" 2>/dev/null || echo 1; }
# gate_item <名称> <日志>：失败时整份日志回显（小日志，不截）
gate_item() {
  local rc
  rc=$(gate_rc "$2")
  if [[ "$rc" == 0 ]]; then
    echo "    ✓ $1 exit=0"
  else
    FAIL=1
    echo "    ✗ $1 exit=$rc —— 全量日志："
    sed 's/^/        /' "$2"
  fi
}

CT_LOG="$ROOT/tmp/gate-cargo-test.log"
rc=$(gate_rc "$CT_LOG")
# 退出码为 0 时再核一遍结果行：编译损坏 / FAILED 不改退出码的情形（check_arch 同款保险）
if [[ "$rc" == 0 ]] && ! grep -Eq 'test result: FAILED|^error(\[E|:)' "$CT_LOG"; then
  echo "    ✓ cargo test --quiet（全工作区）exit=0：$(grep -c 'test result: ok' "$CT_LOG") 组 ok"
else
  FAIL=1
  echo "    ✗ cargo test --quiet exit=$rc —— 失败段（全量日志 $CT_LOG）："
  if grep -q 'memory allocation of [0-9]* bytes failed' "$CT_LOG"; then
    echo "        ↑ 这是内存不够，不是代码问题：关掉些占内存的程序再跑，或再调低 PF_GATE_JOBS"
  fi
  if grep -Eq '^failures:|^error(\[E|:)' "$CT_LOG"; then
    awk '/^failures:|^error(\[E|:)/ { p = 1 } p' "$CT_LOG" | sed 's/^/        /'
  else
    tail -60 "$CT_LOG" | sed 's/^/        /'
  fi
fi
gate_item "node npm/test/e2e.js" "$ROOT/tmp/gate-e2e.log"
gate_item "scripts/check_arch.sh --static" "$ROOT/tmp/gate-arch.log"
echo "    [perf] 本地兜底耗时 $((SECONDS - GATE_T0))s"

if [[ "$FAIL" -ne 0 ]]; then
  echo "✗ 门禁未过（本地兜底）"
  exit 1
fi
echo "✓ 门禁通过（本地兜底）"
