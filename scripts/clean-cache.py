#!/usr/bin/env python3
"""clean-cache.py —— 磁盘垃圾回收（target 过期产物 + tmp 一次性试验目录
+ 外部项目 target + dist 旧发布包）。

起因（2026-10-20）：D 盘 86% 满，`target/` 14.4G + `tmp/` 5.8G 全是可再生成物，
每次都要 agent 手工 du 一遍再逐个判断。本脚本把那次判断固化成规则。

## 规则（全部幂等、可重复跑）

**A. cargo 过期产物（`target/<profile>/deps`）**
  cargo 从不清旧哈希：同一个 crate 换 feature/源码状态就多一份
  `<crate>-<16位hash>.<ext>`，旧的那份再也不会被用到，但 exe+pdb 动辄 200MB。
  - 默认（安全档）：**只动 `exe pdb`**，同组留 1 份。这两类是**最终产物**：
    一个 bin 同时只跑一份哈希，旧哈希的铁定是废弃构建（探针/测试 bin 秒级
    重建），删了不影响下次 `cargo build`。
  - `--aggressive`（激进档，可选）：`rlib rmeta lib dll exp` → 留 `--keep-libs`
    份（默认 2）。注意：这些对每个 crate 是**多 bin 共用**的（同一个
    `libgpui_component-<hash>.dll` 服务 pi-flash 和 pif-ui），mtime 分不出
    活/死，激进档**可能让下次构建重编几个 crate**（实测 
    gpui/gpui-component 家族重编约 2~3 分钟）——不会坏，只是慢。
  - 只删 **mtime 早于 `--min-age-days`** 的（默认 3 天），正在进行中的构建不会被碰。
  - `.d` 依赖清单文件太小，不参与。

**B. incremental 目录（`target/<profile>/incremental/<session>`）**
  cargo 的增量编译会话按哈希建子目录，旧会话永不回收（`tmp/target-ui` 里
  1.6G 全是这个）。子目录整棵早于 `--min-age-days` 就删。

**C. tmp/ 一次性试验目录**
  `tmp/` 已 gitignore，是纯草稿场：UI 自动化实例（`ui-test-*` `ui-think*`）、
  解包基线、老二进制、一次性脚本。规则 = **早于 `--tmp-age-days`（默认 3 天）
  且不在白名单**的条目整棵删。
  白名单：`屏幕截图/`（AGENTS 约定截图目录）、`sound/`（sound.rs 注释引用的
  试听稿）、`release-notes-*.md`、任意 `*.md`。

**D. 其它 cargo target 目录** —— `target-check/`、`tmp/target-ui/` 这类
  独立 CARGO_TARGET_DIR，整棵早于 `--min-age-days` 就删（下次自动重建）。

**E. target/ 下的非标准 profile** —— `target/check/`、`target/doc/` 这类
  带 CACHEDIR.TAG 的旁支 profile（debug/release 之外），早于 `--min-age-days`
  就整棵删（2026-11-30 实测 target/check 积了 1.7G 一个月没人管）。

**F. 外部项目 cargo target** —— `--ext-roots`（默认 `D:/github`、
  `D:/ai_workspace`，对应全局 AGENTS 的 &gh / &aiws）下 1~2 层深度内的
  `<project>/target`，带 CAGEDIR.TAG 且整棵早于 `--ext-age-days`
  （默认 7 天，比主仓保守）就删。2026-11-30 清掉 eg_probe 1.3G +
  pi-flash-plugins/inner 1.0G。只认 CACHEDIR.TAG，手工建的同名目录绝不碰；
  本仓自己的 target 不在扫描范围。判龄用子树最新 mtime（防「深处还在
  构建、根目录 mtime 停在老日期」误删活跃 target）。

**G. dist/ 旧发布包** —— 发版产物（gitignored，可由 release.sh 重建），
  按 mtime 留最近 `--dist-keep` 个（默认 3），更旧且早于 `--dist-age-days`
  （默认 7 天）的删。`--trash` 时 dist 与 tmp 一样走回收站。

**H. 换工具链孤儿（`target/<profile>/{deps,.fingerprint,build}`）**
  cargo 把编译每个单元的 rustc 版本哈希记在该单元的指纹 JSON 里
  （`.fingerprint/<crate>-<hash>/*.json` 的 `"rustc": <u64>`）。换过
  rust-toolchain.toml（或默认链）之后，旧值的单元永远失配，cargo 却从不清理
  （2026-12-25 1.90 → 1.95 实录：debug 13.2G + release 6.1G 的死产物，A 档
  按 mtime/份数判不出——旧 rlib 可能不到 3 天、也可能同组只有一份）。
  判据不靠 mtime：指纹哈希 ≠ 当前值 = 铁定死，连同 deps 里同 `<crate>-<hash>`
  的全家、`build/<crate>-<hash>/` 整目录一起删。「当前值」不是猜的：从 rlib/
  rmeta 元数据头内嵌的 `rustc X.Y.Z (短哈希 日期)` 版本串与仓库根 `rustc -vV`
  对上的单元反查，两个独立来源互为佐证；没有指纹的 rlib 直接按内嵌版本串判，
  只有 exe 的单元与没有指纹的 build 目录按可执行文件里的 `/rustc/<hash>/` 路径判，
  三者都读不到就不动（记入「未判定」）。**换过工具链后跑一次。**

判龄口径：D/E/F 用「目录 + 三层子孙的最新 mtime」（`fresh_mtime`），
构建进行中必有深层新文件，不会命中；A 按文件自身 mtime。

## 安全阀

- **默认真删**；只打印将删什么、能省多少用 `--dry-run`。
- 删除清单逐条写入 `target/clean-cache.log`（dry-run 写 `.dry.log`）。
- `--trash`：tmp 部分改走回收站（PowerShell Shell.Application），防手滑；
  注意回收站仍在同一块盘上，**不清空回收站不返还空间**。
- H 另有年龄阀：最近 `--orphan-min-age-min` 分钟（默认 10）内改动过的单元不碰——
  死产物再新也不会自己长出来，刚被写过说明有人正拿另一个工具链在同一个
  target 里干活；`--no-orphans` 整条规则关掉。

## 用法

```bash
python scripts/clean-cache.py                  # 真清（安全档，含外部 target + dist）
python scripts/clean-cache.py --dry-run        # 体检：看看能省多少
python scripts/clean-cache.py --tmp-only       # 只清 tmp（最安全）
python scripts/clean-cache.py --target-only    # 只清 target（不含 dist/外部）
python scripts/clean-cache.py --aggressive     # 连过期 rlib/rmeta 一起清
python scripts/clean-cache.py --target-only    # 换过 rust-toolchain.toml 后跑：清 H 的孤儿
python scripts/clean-cache.py --min-age-days 7 --tmp-age-days 7
python scripts/clean-cache.py --no-ext --no-dist   # 只管本仓 target + tmp
python scripts/clean-cache.py --ext-roots "D:/github"   # 换外部扫描根
python scripts/clean-cache.py --dist-keep 5        # dist 多留几个
```

删完如果下次构建明显变慢，说明删到了活产物（cargo 会自己重编，不会坏），
把 `--min-age-days` / `--keep` 调大即可。
"""

from __future__ import annotations

import argparse
import glob
import mmap
import os
import re
import shutil
import subprocess
import sys
import time
from collections import defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGET = os.path.join(ROOT, "target")
TMP = os.path.join(ROOT, "tmp")
DIST = os.path.join(ROOT, "dist")

# profile 目录名（cargo 标准三档 + 自定义 target 目录用的 debug/release）
PROFILES = ("debug", "release")

# 同 crate 同扩展名分组；lib 前缀也算一组
FAMILY_RE = re.compile(r"^(lib)?(.+)-([0-9a-f]{16})\.([A-Za-z0-9_]+)$")

# 扩展名 → 保留份数。安全档只管「最终产物」(exe/pdb)；其余（rlib/rmeta/lib/dll/exp）
# 是 crate 级、多 bin 共用的中间产物，活/死分不清，只在 --aggressive 下清。
KEEP_SAFE = {"exe": 1, "pdb": 1}
KEEP_LIB = {"rlib": 2, "rmeta": 2, "lib": 2, "dll": 2, "exp": 2}   # 值被 --keep-libs 覆盖
SKIP_EXT = {"d"}                        # 依赖清单，体积可忽略

# E/F：只认 cargo 生成的 CACHEDIR.TAG，手工建的同名目录绝不碰
CACHEDIR_TAG = "CACHEDIR.TAG"

# F：外部项目候选根（全局 AGENTS 约定 &gh / &aiws），--ext-roots 可覆盖
EXT_ROOTS = ("D:/github", "D:/ai_workspace")

# E：target/ 下这些名字永不参与（tmp 是手工目录，无 CACHEDIR.TAG 也跳过）
PROFILE_DIR_SKIP = set(PROFILES) | {"tmp"}

# tmp/ 白名单（名字精确匹配 或 前缀匹配 或 后缀匹配）
TMP_KEEP_NAMES = {"屏幕截图", "sound", ".gitkeep", "desktop.ini"}
TMP_KEEP_PREFIX = ("release-notes",)
TMP_KEEP_SUFFIX = (".md",)

DAY = 86400


# ---------------------------------------------------------------- 体积统计

def path_size(p: str) -> int:
    if os.path.islink(p) or os.path.isfile(p):
        try:
            return os.path.getsize(p)
        except OSError:
            return 0
    total = 0
    for dirpath, _dirnames, filenames in os.walk(p):
        for f in filenames:
            try:
                total += os.path.getsize(os.path.join(dirpath, f))
            except OSError:
                pass
    return total


def mtime(p: str) -> float:
    try:
        return os.path.getmtime(p)
    except OSError:
        return time.time()


def fresh_mtime(p: str, depth: int = 3) -> float:
    """p 及其 depth 层子孙里的最新 mtime。

    目录自身 mtime 只在直接子项增删时才变：构建正在往 deps 深处写新文件时，
    target 根目录的 mtime 可能仍停在几周前——只看根 mtime 会误删活跃 target。
    """
    newest = mtime(p)
    if depth <= 0:
        return newest
    try:
        with os.scandir(p) as it:
            for e in it:
                try:
                    newest = max(newest, e.stat().st_mtime)
                    if e.is_dir(follow_symlinks=False):
                        newest = max(newest, fresh_mtime(e.path, depth - 1))
                except OSError:
                    pass
    except OSError:
        pass
    return newest


def human(n: float) -> str:
    for unit in ("B", "K", "M", "G", "T"):
        if abs(n) < 1024 or unit == "T":
            return f"{n:.1f}{unit}".replace(".0" + unit, unit)
        n /= 1024
    return f"{n:.1f}T"


def free_space(path: str) -> int:
    try:
        return shutil.disk_usage(path).free
    except OSError:
        return 0


# ---------------------------------------------------------------- 回收站

def send_to_recycle_bin(paths: list[str]) -> None:
    """走 PowerShell Shell.Application 把条目挪进回收站（Windows only）。"""
    if not paths:
        return
    if sys.platform != "win32":
        print("  ! --trash 仅 Windows 有效，回退为直接删除")
        for p in paths:
            remove(p)
        return
    quoted = ",".join("'" + p.replace("'", "''") + "'" for p in paths)
    ps = (
        "$si = New-Object -ComObject Shell.Application;"
        f"foreach ($p in @({quoted})) {{"
        "  $i = Split-Path $p -Leaf; $d = Split-Path $p -Parent;"
        "  $f = $si.Namespace($d).ParseName($i);"
        "  if ($f) { $f.InvokeVerb('delete') }"
        "}"
    )
    subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", ps],
        check=False, capture_output=True,
    )


# ---------------------------------------------------------------- 删除执行

class Cleaner:
    def __init__(self, apply: bool, log) -> None:
        self.apply = apply
        self.log = log
        self.items: list[tuple[str, int, str]] = []   # (path, size, why)
        self._seen: set[str] = set()                  # 多条规则命中同一路径只记一次

    def plan(self, path: str, why: str) -> None:
        if path in self._seen:
            return
        size = path_size(path)
        if size <= 0:
            return
        self._seen.add(path)
        self.items.append((path, size, why))
        self.log.write(("DEL " if self.apply else "DRY ") + f"{path}\t{size}\t{why}\n")


def remove(p: str) -> None:
    try:
        if os.path.isdir(p) and not os.path.islink(p):
            shutil.rmtree(p, ignore_errors=True)
        else:
            os.unlink(p)
    except OSError as e:
        print(f"  ! 删不掉 {p}: {e}")


# ---------------------------------------------------------------- A + B：target

def scan_target(cl: Cleaner, target_dir: str, min_age_days: float,
                aggressive: bool, keep_libs: int) -> None:
    if not os.path.isdir(target_dir):
        return
    cutoff = time.time() - min_age_days * DAY
    keep_map = dict(KEEP_SAFE)
    if aggressive:
        keep_map.update({k: keep_libs for k in KEEP_LIB})
    for prof in PROFILES:
        deps = os.path.join(target_dir, prof, "deps")
        if not os.path.isdir(deps):
            continue
        families: dict[tuple[str, str, str], list[str]] = defaultdict(list)
        for name in os.listdir(deps):
            m = FAMILY_RE.match(name)
            if not m:
                continue
            ext = m.group(4)
            if ext in SKIP_EXT or ext not in keep_map:
                continue
            p = os.path.join(deps, name)
            if os.path.isfile(p):
                families[((m.group(1) or ""), m.group(2), ext)].append(p)
        for key, paths in families.items():
            keep = keep_map[key[2]]
            if len(paths) <= keep:
                continue
            paths.sort(key=mtime)                     # 最旧在前
            for p in paths[:-keep]:
                if mtime(p) < cutoff:                 # 只动"老"的
                    cl.plan(p, f"{prof}/deps 过期哈希 ({key[1]}.{key[2]})")

        inc = os.path.join(target_dir, prof, "incremental")
        if os.path.isdir(inc):
            for name in os.listdir(inc):
                p = os.path.join(inc, name)
                if os.path.isdir(p) and fresh_mtime(p, 2) < cutoff:
                    cl.plan(p, f"{prof}/incremental 旧会话")


def scan_profile_dirs(cl: Cleaner, target_dir: str, min_age_days: float) -> None:
    """E：target/check、target/doc 这类旁支 profile（带 CAGEDIR.TAG 才认）。"""
    if not os.path.isdir(target_dir):
        return
    cutoff = time.time() - min_age_days * DAY
    for name in sorted(os.listdir(target_dir)):
        if name in PROFILE_DIR_SKIP:
            continue
        p = os.path.join(target_dir, name)
        if not os.path.isdir(p):
            continue
        if not os.path.isfile(os.path.join(p, CACHEDIR_TAG)):
            continue
        if fresh_mtime(p) < cutoff:
            cl.plan(p, f"旁支 profile {name}（cargo 自动重建）")


def scan_external_targets(cl: Cleaner, roots: list[str],
                          ext_age_days: float) -> None:
    """F：外部项目的 <project>/target（1~2 层深度，带 CACHEDIR.TAG 才认）。"""
    cutoff = time.time() - ext_age_days * DAY
    my_target = os.path.abspath(TARGET)
    root_prefix = os.path.abspath(ROOT) + os.sep
    seen: set[str] = set()
    for root in roots:
        root = root.strip()
        if not root or not os.path.isdir(root):
            continue
        pats = (os.path.join(glob.escape(root), "*", "target"),
                os.path.join(glob.escape(root), "*", "*", "target"))
        for pat in pats:
            for t in sorted(glob.glob(pat)):
                t = os.path.abspath(t)
                if t in seen or t == my_target:
                    continue
                seen.add(t)
                if t.startswith(root_prefix):
                    continue                     # 本仓自己的（含 tmp/target-ui），D 规则管辖
                if not os.path.isfile(os.path.join(t, CACHEDIR_TAG)):
                    continue
                if fresh_mtime(t) < cutoff:
                    rel = os.path.relpath(t, ROOT).replace("\\", "/")
                    cl.plan(t, f"外部项目 target（{rel}，下次构建重建）")


def scan_dist(cl: Cleaner, dist_dir: str, keep: int, age_days: float) -> None:
    """G：dist/ 发版产物，留最近 keep 个，更旧且过 age 的删。"""
    if not os.path.isdir(dist_dir):
        return
    cutoff = time.time() - age_days * DAY
    entries = [os.path.join(dist_dir, n) for n in sorted(os.listdir(dist_dir))]
    entries.sort(key=mtime, reverse=True)          # 新 → 旧
    for p in entries[keep:]:
        if mtime(p) < cutoff:
            cl.plan(p, "dist 旧发布包（release.sh 可重建）")


def scan_stray_targets(cl: Cleaner, min_age_days: float) -> None:
    """target-check/、tmp/target-ui/ 这类旁挂 CARGO_TARGET_DIR。"""
    cutoff = time.time() - min_age_days * DAY
    cands = [os.path.join(ROOT, "target-check"), os.path.join(TMP, "target-ui"),
             os.path.join(ROOT, "target-auto")]
    for p in cands:
        if os.path.isdir(p) and fresh_mtime(p) < cutoff:
            cl.plan(p, "旁挂 cargo target 目录（下次自动重建）")


# ---------------------------------------------------------------- H：换工具链孤儿

# 指纹目录 / build 目录 / deps 文件名共用的单元哈希：.fingerprint/<crate>-<hash>/、
# build/<crate>-<hash>/、deps/[lib]<crate>-<hash>.<ext>。bin/测试单元的两侧前缀不同
# （指纹 app-<hash>，产物 pi_flash-<hash>.exe），所以归组按哈希、不按名字。
UNIT_RE = re.compile(r"^(.+)-([0-9a-f]{16})$")
LIB_TAG_RE = re.compile(rb"rustc (\d+\.\d+\.\d+) \(([0-9a-f]{9}) ")     # rlib/rmeta 元数据头
EXE_TAG_RE = re.compile(rb"/rustc/([0-9a-f]{9})[0-9a-f]{31}[/\\]")   # std 重映射的 panic 路径（1.90 分隔符是 \）
FP_RUSTC_RE = re.compile(rb'"rustc":(\d{1,20})')                        # 指纹 JSON 的首字段
SCRIPT_EXE_RE = re.compile(r"^(build_script_build|build-script-build)(-[0-9a-f]{16})?\.exe$")


def active_rustc():
    """当前工具链的 (版本号, 提交短哈希)：在仓库根跑 rustc -vV，认 rust-toolchain.toml。"""
    try:
        r = subprocess.run(["rustc", "-vV"], cwd=ROOT, capture_output=True,
                           text=True, timeout=30, check=False)
    except (OSError, subprocess.TimeoutExpired):
        return None
    ver = re.search(r"^release: (\S+)$", r.stdout, re.M)
    h = re.search(r"^commit-hash: ([0-9a-f]{9})", r.stdout, re.M)
    return (ver.group(1), h.group(1)) if ver and h else None


def _search_file(path: str, pattern) -> "tuple[str, ...] | None":
    """mmap 搜索并当场取出各捕获组（rlib 可达上百 MB，不整读）；空文件 / 读不了返回 None。
    Match 不能带出 with：它引用着缓冲区，mmap 就关不掉（BufferError）。"""
    try:
        with open(path, "rb") as f:
            with mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as mm:
                mv = memoryview(mm)
                try:
                    m = pattern.search(mv)
                    return tuple(bytes(g).decode() for g in m.groups()) if m else None
                finally:
                    mv.release()
    except (OSError, ValueError):
        return None


def lib_tag(path: str):
    """rlib/rmeta 里嵌的编译器 (版本号, 短哈希)。"""
    g = _search_file(path, LIB_TAG_RE)
    return (g[0], g[1]) if g else None


def exe_tag(path: str):
    """可执行文件里 /rustc/<提交哈希>/ 路径的 9 位短哈希。"""
    g = _search_file(path, EXE_TAG_RE)
    return g[0] if g else None


def fp_rustc(unit_fp: str) -> set[int]:
    """指纹目录下各 *.json 记的 rustc 版本哈希集合（空 = 没有 JSON 或都没记）。"""
    vals: set[int] = set()
    try:
        with os.scandir(unit_fp) as it:
            for e in it:
                if not (e.is_file() and e.name.endswith(".json")):
                    continue
                try:
                    with open(e.path, "rb") as f:
                        m = FP_RUSTC_RE.search(f.read(8192))
                except OSError:
                    continue
                if m:
                    vals.add(int(m.group(1)))
    except OSError:
        pass
    return vals


def _dirs_by_hash(parent: str) -> dict[str, str]:
    """<crate>-<hash> 形式的子目录 → {hash: 路径}。"""
    out: dict[str, str] = {}
    try:
        with os.scandir(parent) as it:
            for e in it:
                m = UNIT_RE.match(e.name) if e.is_dir(follow_symlinks=False) else None
                if m:
                    out[m.group(2)] = e.path
    except OSError:
        pass
    return out


def scan_toolchain_orphans(cl: Cleaner, target_dir: str, min_age_min: float) -> None:
    """H：换工具链后永远失配的单元——deps 全家 + .fingerprint/<unit>/ + build/<unit>/。"""
    active = active_rustc()
    if active is None:
        print("  ! 取不到当前 rustc 版本（rustc -vV 失败），跳过换工具链孤儿")
        return
    fresh = time.time() - min_age_min * 60

    def files_by_hash(deps: str) -> dict[str, list[str]]:
        groups: dict[str, list[str]] = defaultdict(list)
        for name in os.listdir(deps):
            m = FAMILY_RE.match(name)
            if m:
                groups[m.group(3)].append(os.path.join(deps, name))
        return groups

    layout: dict[str, dict] = {}
    lib_orphan: dict[str, set[str]] = {}
    cur_u64: set[int] = set()          # 当前工具链在指纹里的哈希（两个 profile 共用）
    # 第一遍：rlib/rmeta 按内嵌版本串分类；内嵌串 == 当前 rustc 的单元，其指纹哈希就是当前值
    for prof in PROFILES:
        deps = os.path.join(target_dir, prof, "deps")
        if not os.path.isdir(deps):
            continue
        fp = os.path.join(target_dir, prof, ".fingerprint")
        layout[prof] = {"files": files_by_hash(deps), "fp": _dirs_by_hash(fp),
                        "build": _dirs_by_hash(os.path.join(target_dir, prof, "build"))}
        dead: set[str] = set()
        for h, paths in layout[prof]["files"].items():
            libs = [p for p in paths if p.endswith((".rlib", ".rmeta"))]
            exes = [p for p in paths if p.endswith(".exe")]
            probe = libs or exes
            if not probe or max(mtime(p) for p in probe) >= fresh:
                continue                     # 年龄阀：刚被写过的不碰
            # 先看 rlib/rmeta 的版本串；没有库只有 exe（测试/探针二进制的遗留）看 exe 里的路径
            tag = next((t for t in map(lib_tag, libs) if t), None)
            if tag is not None:
                is_cur = tag == active
            else:
                tag = next((t for t in map(exe_tag, exes) if t), None)
                if tag is None:
                    continue
                is_cur = tag == active[1]
            if is_cur:
                vals = fp_rustc(layout[prof]["fp"].get(h, ""))
                if len(vals) == 1:
                    cur_u64 |= vals
            else:
                dead.add(h)
        lib_orphan[prof] = dead
    if len(cur_u64) > 1:
        print(f"  ! 当前 rustc {active[0]} 的单元在指纹里对应多个哈希 {sorted(cur_u64)}，"
              f"指纹判据作废，只按 rlib 内嵌版本串判")
        cur_u64 = set()
    elif not cur_u64:
        print("  ! 没找到当前 rustc 编出的 rlib，指纹判据不可用，只按 rlib 内嵌版本串判")

    why = f"换工具链孤儿（当前 rustc {active[0]}）"
    undecided = 0
    for prof, lay in layout.items():
        orphans = set(lib_orphan[prof])
        # 指纹哈希不是当前值的单元 = 铁定死（含 exe / build-script / run 等没有 rlib 的单元）
        for h, fp_dir in lay["fp"].items():
            vals = fp_rustc(fp_dir)
            if cur_u64 and vals and not (vals & cur_u64):
                orphans.add(h)
        for h in sorted(orphans):
            paths = lay["files"].get(h, [])
            extra = [d for d in (lay["fp"].get(h), lay["build"].get(h)) if d]
            if any(mtime(p) >= fresh for p in paths) or any(fresh_mtime(d, 2) >= fresh for d in extra):
                continue                     # 年龄阀：这一单元刚被写过，整组不动
            for p in paths + extra:
                cl.plan(p, f"{prof}/{why}")
        # 没有指纹的 build 目录：按 build-script exe 里的 rustc 路径判
        for h, bdir in lay["build"].items():
            if h in orphans or h in lay["fp"]:
                continue
            tag = None
            try:
                with os.scandir(bdir) as it:
                    for f in it:
                        if f.is_file() and SCRIPT_EXE_RE.match(f.name):
                            tag = exe_tag(f.path)
                            break
            except OSError:
                pass
            if tag is None:
                undecided += 1
            elif tag != active[1] and fresh_mtime(bdir, 2) < fresh:
                cl.plan(bdir, f"{prof}/{why}")
    if undecided:
        print(f"  ! {undecided} 个 build 目录既无指纹也读不到 rustc 版本，未动")


# ---------------------------------------------------------------- C：tmp

def tmp_keep(name: str) -> bool:
    if name in TMP_KEEP_NAMES:
        return True
    if name.startswith(TMP_KEEP_PREFIX):
        return True
    if name.endswith(TMP_KEEP_SUFFIX):
        return True
    return False


def scan_tmp(cl: Cleaner, tmp_dir: str, age_days: float) -> None:
    if not os.path.isdir(tmp_dir):
        return
    cutoff = time.time() - age_days * DAY
    for name in sorted(os.listdir(tmp_dir)):
        if tmp_keep(name):
            continue
        p = os.path.join(tmp_dir, name)
        if mtime(p) < cutoff:
            cl.plan(p, "tmp 一次性草稿")


# ---------------------------------------------------------------- main

def main() -> int:
    ap = argparse.ArgumentParser(
        description="清理 target 过期产物与 tmp 一次性草稿（默认真删，--dry-run 只体检）",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__.split("## 用法")[-1],
    )
    ap.add_argument("--apply", action="store_true", default=True,
                    help="真删（默认行为；保留该参数仅为兼容旧用法）")
    ap.add_argument("--dry-run", action="store_true",
                    help="只体检不删（覆盖默认的 apply 行为）")
    ap.add_argument("--min-age-days", type=float, default=3.0,
                    help="target 产物的最小年龄（天），默认 3")
    ap.add_argument("--tmp-age-days", type=float, default=3.0,
                    help="tmp 条目的最小年龄（天），默认 3")
    ap.add_argument("--target-only", action="store_true", help="只清 target")
    ap.add_argument("--tmp-only", action="store_true", help="只清 tmp")
    ap.add_argument("--no-stray", action="store_true",
                    help="不动 target-check / tmp/target-ui 这类旁挂 target 目录")
    ap.add_argument("--no-ext", action="store_true",
                    help="跳过外部项目 target 扫描（--target-only 下本就不扫）")
    ap.add_argument("--ext-roots", default=",".join(EXT_ROOTS),
                    help="外部 target 候选根，逗号分隔（默认 github + ai_workspace）")
    ap.add_argument("--ext-age-days", type=float, default=7.0,
                    help="外部 target 整棵的最小年龄（天），默认 7")
    ap.add_argument("--no-dist", action="store_true", help="跳过 dist 旧发布包")
    ap.add_argument("--dist-keep", type=int, default=3,
                    help="dist 保留最近几个发布包，默认 3")
    ap.add_argument("--dist-age-days", type=float, default=7.0,
                    help="dist 旧包的最小年龄（天），默认 7")
    ap.add_argument("--aggressive", action="store_true",
                    help="连过期的 rlib/rmeta/lib/dll/exp 也清（下次构建可能重编几个 crate）")
    ap.add_argument("--keep-libs", type=int, default=2,
                    help="--aggressive 下每个 crate 保留几份中间产物，默认 2")
    ap.add_argument("--no-orphans", action="store_true",
                    help="跳过换工具链孤儿（H：指纹里 rustc 版本 ≠ 当前工具链的单元）")
    ap.add_argument("--orphan-min-age-min", type=float, default=10.0,
                    help="H：单元最近 N 分钟内被写过就不动，默认 10")
    ap.add_argument("--trash", action="store_true",
                    help="tmp 部分走回收站（同盘仍占空间，需清空回收站才返还）")
    args = ap.parse_args()

    if args.target_only and args.tmp_only:
        ap.error("--target-only 与 --tmp-only 不能同时给")
    if args.dry_run:
        args.apply = False
    do_target = not args.tmp_only
    do_tmp = not args.target_only
    # dist 不属于 target/tmp 任一「only」域：--target-only/--tmp-only 都不带 dist
    do_dist = not (args.target_only or args.tmp_only or args.no_dist)

    os.makedirs(TARGET, exist_ok=True)
    log_path = os.path.join(TARGET, "clean-cache.log" if args.apply else "clean-cache.dry.log")
    free_before = free_space(ROOT)

    with open(log_path, "a", encoding="utf-8") as log:
        log.write(f"\n=== {time.strftime('%Y-%m-%d %H:%M:%S')} "
                  f"{'APPLY' if args.apply else 'DRY-RUN'} "
                  f"{'AGGRESSIVE' if args.aggressive else 'safe'} ===\n")

        target_cl = Cleaner(args.apply, log)
        tmp_cl = Cleaner(args.apply, log)
        dist_cl = Cleaner(args.apply, log)

        if do_target:
            if not args.no_orphans:
                scan_toolchain_orphans(target_cl, TARGET, args.orphan_min_age_min)
            scan_target(target_cl, TARGET, args.min_age_days,
                        args.aggressive, args.keep_libs)
            if not args.no_stray:
                scan_stray_targets(target_cl, args.min_age_days)
            scan_profile_dirs(target_cl, TARGET, args.min_age_days)
            if not args.no_ext and not args.target_only:
                scan_external_targets(
                    target_cl, args.ext_roots.split(","), args.ext_age_days)
        if do_tmp:
            scan_tmp(tmp_cl, TMP, args.tmp_age_days)
        if do_dist:
            scan_dist(dist_cl, DIST, args.dist_keep, args.dist_age_days)

    # ---- 报告
    def section(title: str, cl: Cleaner) -> int:
        if not cl.items:
            print(f"{title}: 干净，无需处理")
            return 0
        total = sum(s for _p, s, _w in cl.items)
        biggest = sorted(cl.items, key=lambda t: -t[1])[:5]
        print(f"{title}: {len(cl.items)} 项 / {human(total)}")
        for p, s, why in biggest:
            rel = os.path.relpath(p, ROOT).replace("\\", "/")
            print(f"    {human(s):>8}  {rel}   ({why})")
        if len(cl.items) > len(biggest):
            print(f"    …… 其余 {len(cl.items) - len(biggest)} 项见日志")
        return total

    print(f"\npi-flash 磁盘回收  [{os.path.basename(log_path)}]")
    print("-" * 62)
    total = 0
    if do_target:
        total += section("target 过期产物", target_cl)
    if do_tmp:
        total += section("tmp 草稿", tmp_cl)
    if do_dist:
        total += section("dist 旧发布包", dist_cl)
    print("-" * 62)

    if not args.apply:
        print(f"预计可回收 {human(total)}  → 加 --dry-run 才是体检模式；去掉即真清（本次未删）")
    else:
        if args.trash:
            send_to_recycle_bin(
                [p for p, _s, _w in (tmp_cl.items + dist_cl.items)])
            for p, _s, _w in target_cl.items:
                remove(p)
        else:
            for p, _s, _w in target_cl.items + tmp_cl.items + dist_cl.items:
                remove(p)
        free_after = free_space(ROOT)
        print(f"已回收 {human(total)}；可用空间 {human(free_before)} → {human(free_after)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
