# 080 T5：发版提速（门禁确认 CI + 组装 robocopy + 验收包自动解压）

规范：`docs/RELEASE.md` §2 门禁 / §3.1 第 2、3、8 步；陷阱记录见
`docs/agents/engineering.md`「发版脚本」节（2026-12-22 两条）。

## 起因

0.10.7 发版计时（按文件时间戳与日志实测）：从跑门禁到发布完成 88 分钟，机器 28 分钟
（门禁 15 + release.sh 11 + ship 2），其余 60 分钟等人工验收。机器时间里约 20 分钟是
可省的重复检查和一次慢拷贝：

| 项 | 改前 | 原因 | 改后 |
|---|---|---|---|
| 发版前门禁 | 15 分钟 | 4 条命令串行；ci.yml 每次 push 已在 Windows runner 跑过同样的检查 | `scripts/gate.sh` 确认 HEAD 的 CI，绿即过 2 秒；不绿才本地兜底约 6–8 分钟 |
| 组装拷贝 vendor/pi（16283 文件） | 5 分 55 秒 | MSYS `cp -r` 逐文件串行，新文件首次打开等杀软 ~22ms | robocopy `/MT:32` 7 秒 + 32 路并发预热 16 秒（21477 文件 8 秒 / 预热 16 秒） |
| dist 体积守卫 | 热 2 秒 / 冷 263 秒 | `du` 逐文件 stat | node 遍历，<1 秒 |
| 验收包解压到下载目录 | agent 手工做 + 一轮对话 | 流程里的一步靠人转手 | release.sh 第 8 步自动解压 + 提示音，15 秒 |

## 做了什么

| 文件 | 改动 |
|---|---|
| `scripts/gate.sh`（新） | 查 HEAD 上 ci.yml 的结论；success 即过。CI 红 / 被取消 / 没跑完 / gh 查不到 → 本地兜底：`cargo test --quiet -j 2` ∥ `node npm/test/e2e.js` ∥ `check_arch.sh --static` 并行，全量日志落 `tmp/gate-*.log`，逐项回显退出码；cargo 报内存不足时明确提示 |
| `scripts/release.sh` | ① `copy_tree()`：robocopy `/E /MT:32` 拷 vendor/pi 与随包扩展（无 robocopy 的宿主回落 `cp -r`）；② `warm_tree()`：拷完 32 路并发把每个文件打开一遍——robocopy 写出的文件还没被杀软扫过，后面单线程的 bsdtar 压缩每个文件首次打开要等 ~16ms（实测不预热 266 秒、预热 16 秒后 23 秒；`cp -r` 没这个问题正是因为它写每个文件时同步被扫，这也是它慢的原因）；③ 体积守卫改 node 遍历（口径 = 文件字节数之和，比 du 的磁盘占用小一份簇余量）；④ release 构建输出过 tee，回显 warning 数（原 check_arch §5 另跑 dev 构建来数）；⑤ `ACCEPT_BEGIN/END` 段：自动把新包解压到 `PF_ACCEPT_DIR`（默认 `D:\下载`），旧目录送回收站，验收实例占用时探锁拦下，失败不中止发版、回显手工命令 |
| `docs/RELEASE.md` | §2 门禁项、§3 耗时预算、§3.1 第 2/3/8 步、§3.2 验收说明、§6 处置两行、§7 速查 |
| `docs/agents/engineering.md` | 「发版脚本」节新增两条陷阱 |

## 自动化

```bash
bash "test/080-模块化载荷更新/T5-发版提速/t5_release_hot_path.sh"     # 47 项，--keep 留夹具现场
```

不联网、不编译、不跑发版：gh / cargo / node 用 PATH 桩替身，release.sh 的三段从脚本里
原样抽出后单测，夹具落系统临时目录。

六组：① gate.sh 的 CI 判定（绿秒过 / 在跑 / 被取消 / gh 报错，各自去向）② gate.sh 的兜底
汇总（全绿、退出 0 但日志有 FAILED 仍判红、非零退出、e2e 失败整份日志回显、内存不足时给出
明确提示、兜底的 cargo 带 `-j 2`）③ `copy_tree`
（文件数、逐字节一致、空目录、源不存在报错）④ `warm_tree`（静默、文件数与内容不变、目录
不存在时非零退出）⑤ 体积统计（总量整 MiB、明细降序向上取整）
⑥ 验收包就绪段（目录不存在、旧目录回收后解压、非 ASCII 条目名与中文路径、进程占用时拦下
不删、进程关掉后正常替换）。

真实规模旁证（2026-12-22，本机）：

- `copy_tree vendor/pi` 8 秒 / 21477 文件；体积统计对 0.10.7 组装树 1 秒（312MB，du 读数 342MB）；
  解压 101MB 整包 15 秒；gate.sh 快路径 2 秒。
- 预热前后对比（同一棵 robocopy 刚拷出的 16367 文件树）：不预热直接压缩 266 秒；预热 16 秒
  后压缩 23 秒；已热的树再预热 1 秒。
- 兜底真跑（`PF_GATE_LOCAL=1 scripts/gate.sh`）：`cargo test -j 2` 27 组 ok + e2e + 静态守卫全绿，
  113 秒（测试产物大部分已编好，不代表冷启动）。此前不限并行度时 rustc 报
  `memory allocation of 2097152 bytes failed`——15GB 内存、空闲提交 10GB 的机器上 16 路并行
  链接把内存吃穿，由此加了 `-j 2`。

整脚效果由下一次真实发版验证，按 `docs/RELEASE.md` §3 的耗时预算核对（机器约 8 分钟）。
