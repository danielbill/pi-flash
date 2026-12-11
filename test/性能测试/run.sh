#!/bin/bash
# test/性能测试 run.sh：bash 优化基线一把跑（常驻项入口）。
#
# 用法：
#   bash "test/性能测试/run.sh" [--since=YYYY-MM] [--sessions=<dir>]
#
# 顺序：五个会话画像（各扫一遍本机历史会话，秒级）→ 冷启动基准（约 1~2
# 分钟，起真进程）。全程只读，只输出聚合数字；参数原样透传给各脚本。
# 判读口径与历史基线见同目录 case.md。
set -u

DIR="$(cd "$(dirname "$0")" && { pwd -W 2>/dev/null || pwd; })"
command -v node >/dev/null 2>&1 || { echo "FATAL: node 不可用"; exit 2; }

for s in profile-bash batch-bound codemode-adoption output-tokens polling bench-spawn; do
  echo "===== $s ====="
  node "$DIR/$s.mjs" "$@" || echo "[warn] $s 失败（继续）"
done
