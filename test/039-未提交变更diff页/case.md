# 039 未提交变更 diff 页：用例台账（一期）

Zed `Uncommitted Changes`（ProjectDiff）同位简版，走「快照渲染」路线：
后台 `git diff HEAD -- .` → `parse_unified` 单列模型 → vlist 等高行渲染。
调研结论与路线取舍见 `docs/调研/zed未提交变更diff页移植调研.md`（本地不入库）。

一期范围（2026-12-29 用户定案）：
- 入口唯一 = 文件树「只看变更」点文件条目（`open_git_diff_tab`）；
- checkbox / Stage All / Unstage All = 真实 git 暂存区；文件树勾选提交域
  （`commit_pick`）保留不动，两套并存，以最后操作为准；
- Commit = `git commit -m` 提交暂存区，不自动 push（自动推是文件树
  「提交&推送」链专属）；
- 渲染 = 红绿底白字，无语法高亮、无行内折叠 hunk。

## 单测矩阵（随码固化，cargo test -p app git_diff）

| 用例 | 落点（parse.rs 测试名） | 断言要点 |
|---|---|---|
| unified patch 单列流解析 | `parse_single_column_stream` | 删行/增行各占一行、@@ 带保留、行号推进、文件顺序 |
| 空输入 | `parse_empty_input` | 空仓 → 零文件不 panic |
| untracked 合成 | `synth_untracked_full_added` | 全 + 行、new_no 从 1、二进制（NUL）壳 |
| quoted path 反转义 | `quoted_path_unescape` | `"a b\\"c"` → a b"c |
| 行表与 ListState 同步（含换根清空） | `flatten_rows_keeps_list_in_sync` / `flatten_rows_after_root_clear_drops_stale_items`（mod.rs） | `item_count()` 恒等于展平行数；清空后 0 残留（2026-12-09 切项目内存 4G 回归） |

## 手工验收清单（pif-ui 或实机）

| # | 操作 | 预期 |
|---|---|---|
| 1 | 文件树只看变更 → 点文件条目 | 打开「未提交变更」tab，定位到该文件头 |
| 2 | 点文件头 | 折叠/展开该文件块（chevron 转向） |
| 3 | 点文件头 checkbox | 真实 git stage/unstage（`git status` 验证），统计与 staged 态刷新 |
| 4 | 工具条 Stage All / Unstage All | 全部暂存 / 全部取消（`git diff HEAD` 重算） |
| 5 | 工具条 Commit → 输入信息回车 | `git log -1` 出新提交；输入框清空；toast「已提交」 |
| 6 | Commit 空信息回车 | toast「提交信息不能为空」 |
| 7 | Esc（录入行聚焦时） | 收起录入行 |
| 8 | 工具条 ↑ / ↓ | 滚动定位上/下一条 @@ 带 |
| 9 | 删除文件条目 | 全 − 行；无 Open File 按钮 |
| 10 | 新建文件未 add | 合成全 + 行（untracked 特判） |
| 11 | 外部改动文件（fs 事件） | fs 泵联动刷新（tab 开着才重算） |
| 12 | 标签页 | 单例（再点另一文件 → 定位跳转不新开 tab） |
| 13 | 大 diff 项目（story-factory 46 万行）开 diff → 切别的项目再开，循环 ≥3 轮 | 每轮 `snapshot git` 的 `diff.list_items == diff.rows`（无残留）；私有内存不台阶增长（修复前每轮 +1.8G，`tmp/memtest/cycle.sh` 范式） |
| 14 | 无项目态启动 → `exec git.refresh` → 开有变更的项目（ghzw）→ 再 `exec git.refresh` | `snapshot git` files 非空（在途标志不卡死；修复前 files 持续 `[]`）；开 diff 后 `diff.list_items == diff.rows` |

## 已知边界（二期候选）

- 语法高亮 × 红绿底（syntect 剥 +/- 前缀组合）；
- 行内折叠 hunk（Zed expand N lines）；
- staged/unstaged 视图切换（`git diff --cached`）。
