# 021 文件树与 cwd 解绑 v1：用例台账（pi-flash-uud3）

2026-12-02 拍板：文件树根（`ws.tree_root`）与工作区 cwd（`ws.cwd`）拆为两个
独立状态。设计细则见 `docs/模块设计/021-目录文件树.md`「树根与 cwd 解绑」节。
实现落点：`session_ops.rs` switch_tree_root / align_tree_to_cwd、
`tree_state.rs`（sync_tree_to_file / tree_proj_menu_pick / reveal 等 8 处）、
`git_panel.rs`（git 面随树根）、树域消费方（tree_menu / file_actions* /
lists / tree_action_bar / file_tree_pins）。

## 语义规则（总结）

1. **只有切会话 / 切项目重置 cwd**（写入点仍是三处：switch_project /
   启动恢复 / open_session 跨项目）。
2. 树标题下拉切项目 = 纯换树根：不切 cwd、不恢复该项目最近会话。
3. 编辑器切 tab：文件属其它项目 → 只换树根并定位；当前项目 ≡ 活跃会话
   项目的不变量原样保留（2026-10-18 发错项目事故的护栏）。
4. 同项目切会话但树漂在别的项目 → align_tree_to_cwd 拽回会话目录。
5. git 面 / 提交区 / 树右键操作全部随树根；@插入相对路径仍以 cwd 为基准。

## 手测矩阵（pif-ui 可自动化，断言 `snapshot app` 的 tree_root / cwd）

| # | 操作 | cwd | tree_root | 活跃会话 |
|---|---|---|---|---|
| 1 | 点项目 A 的会话 | A | A | A 会话 |
| 2 | 树下拉切项目 B | A | B | A 会话（不动） |
| 3 | B 下打开文件 tab（sync_tree_to_file） | A | B | A 会话 |
| 4 | 树下拉切回 A | A | A | A 会话 |
| 5 | 切到项目 C 的会话 | C | C | C 会话 |
| 6 | 树漂到 B 后，点项目 C 另一会话（同项目） | C | C（拽回） | C 新会话 |
| 7 | B 纯浏览后重启 | A | A（恢复态=会话项目） | A 最近会话 |
| 8 | B 纯浏览（无会话）后重启 | — | 树下拉仍含 B（注册表已 touch） | — |
| 9 | 树在 B 时变更面提交 | A 不受影响 | 提交落在 B 仓库 | — |
| 10 | B 下文件树 @到会话输入框 | 路径相对 A 的 cwd（跨项目自然落绝对路径） | — | — |
| 11 | 树在 B 时 psp 项目行「＋」开新会话 | 落 B（显式切项目入口不变） | B | 新草稿 |
| 12 | 树在 B 时树上新建目录/文件 | A | B | 创建成功（旧拿 cwd 判越界会误报「路径越出项目根」，2026-12-05 修复） |

## 回归断言要点

- 发消息落点：树在 B、会话在 A 时，composer 发消息仍进 A 项目（cwd）——
  2026-10-18 事故的复发条件「cwd 动了会话没动」在新语义下不存在。
- 启动恢复：remount_workspace 强制 tree_root=cwd，树状态按该根的 `__tree`
  归档恢复（上次浏览 B 的展开集不串回 A）。
- git 换入守卫：`git_files_root` + `tree_root` 双比对，切根瞬间的陈旧
  git 数据直接作废。
- fs watcher：attach_fs_watch 随 switch_tree_root 重挂到新根；
  retain_file_watches 的「工作区内」判据随新根覆盖面走。
