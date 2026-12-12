# 083 项目搜索：计数 / 序号 / 文件树 / 命中高亮对齐 Zed（回归用例）

> 2026-12-12；用户报障（083-B「结果内直接编辑」提交 547385dc 之后）：
> ① 同一关键词 Zed 找到 101 处、PF 只报 86（**计数口径错**：PF 按命中**行**，
> Zed 按命中**出现**——同一个词一行出现两次算两处）；
> ② 「`1/86` 的 1 不是统计结果，是 index」——Zed 里点后面的结果条目，前面的
> 1 会跟着变（当前在第几个结果上），PF 点了不动；
> ③ PF 点结果条目，上面的 1 不变，左侧文件树也不定位到对应文件；
> ④ 结果里**命中词没有高亮**（Zed 有灰底方框）。

## 根因

| 现象 | 根因 | 落点 |
|---|---|---|
| 计数 86 ≠ 101 | `search_push_hit` 每个命中**行** `matches += 1`；Zed `ProjectSearch` 按 `Match` 出现数计 | `search/actions.rs` → 用 `hit.spans.len()`（行内出现个数）累加，`ResultLine.ordinal` = 本行**第一个**出现的序号，行内第 k 个 = `ordinal + k` |
| index 不随点击变 | 段输入件只有 `InputEvent::{Change,Focus,Blur}`（无 SelectionChanged），点击只落光标、没人把光标翻成活跃命中 | `search/nav.rs::search_segment_cursor`（光标字节偏移 → 行 → `nearest_span` → 序号）+ `results.rs` 段外层 `on_mouse_down` → `cx.defer` 后读 |
| 文件树不跟随 | 打开文件才走 `sync_tree_to_file`（`activate_panel_tab`）；点结果正文既不开文件也不同步树 | 同上：点击/键盘 step 都调 `sync_search_file` → `sync_tree_to_file`（展开祖先 + 选中 + 滚动） |
| 命中词无高亮 | `InputState` 的文本绘制只调 `LineLayout::paint`（字形）；`TextRun.background_color` 走 `ShapedLine::paint_background` **另一条路**，`StyledText` 自己会调、input 从来没调 → 带底色的 run 全隐形 | vendor `input/line_layout.rs::paint_backgrounds` + `element.rs` 绘制前调用（见 `docs/agents/gpui.md`） |

附带对齐：组头点击原本固定开到文件第 1 行，改为开到该块**首个命中行**并把活跃
序号转到那个出现（Zed `OpenExcerpts` 的头行语义）；`ReplaceNext` 的「活跃命中
所在文件」判定从 `line.ordinal == active` 改为 `line_occurrences(line).contains(active)`
（一行多处命中时不再找不到）。

## 单测（`cargo test -p app search::`）

| 用例 | 断言 |
|---|---|
| `nav::tests::line_occurrences_counts_spans_not_lines` | 一行两个 span = 占两个序号（`o..o+2`）；上下文行 `0..0`；漂移删空 span 仍占一个 |
| `nav::tests::nearest_span_prefers_containing_then_distance` | 光标在命中内 → 该命中；两命中之间取更近；空 span 兜底第 0 个 |

## 自动化（pif-ui，需授权后跑）

```bash
bash test/083-项目搜索/run.sh
```

夹具 = `fixture-occurrences.txt`（`zqxjk` 出现 6 处、命中 3 行：3 / 1 / 2），
搜索域根 = 本目录（扫描快、结果确定）：

1. `matches == 6`（旧口径会得 3），逐行 `occurrences == [3,1,2]`，行序号 `[0,3,4]`；
2. `search.step` 后 `active == 1`（同一行的第 2 个出现）；
3. 同一步之后 `files` 面里有 `selected` 且指向 fixture（文件树跟随）。

### 半自动 / 人工（鼠标坐标依赖排版，不进脚本）
```bash
# 1) 起实例 + 打开搜索面板（同 run.sh 前半），点结果正文第 4 行
PUI=target/debug/pif-ui.exe
$PUI exec input.mouse --arg action=click --arg x=60 --arg y=<该行中线>
$PUI snapshot search          # active 应变到被点那一行的首个出现序号；计数分子跟着变
$PUI snapshot files           # 该文件在树里 selected=true
$PUI shot tmp/083-highlight.png   # 命中区间应有中性底色（bg_selected），活跃命中 = accent 混色
```

## 附：结果内编辑落盘（083-B 二次回归，2026-12-12 用户报「改内容无法保存」）

两处独立故障，都表现为**静默失败**（不报错、无提示）：

| 根因 | 修法 |
|---|---|
| 段输入件的 `cx.subscribe(&ed, ..)` 写成 `let _ = ...`——`Subscription` Drop 即退订，订阅当帧就死了：打字不发 `Change`、失焦不发 `Blur` ⇒ 补丁队列永远空 | 改 `.detach()`（见 `docs/agents/gpui.md`「订阅」） |
| 写盘后 `ft.disk_sig = sig_now` 用的是**写前**签名 ⇒ watcher 下一条事件判成外部改动（冲突横幅/重载），且下次编辑撞「脏/冲突跳过」 | 写后重取 `file_sig(&abs)`，与 `replace.rs:142` 同口径 |

人工验证（起隔离实例，搜索→点进结果正文→改一个字符）：

```bash
PUI=target/debug/pif-ui.exe
$PUI exec search.query --arg text=<唯一词>
$PUI exec input.mouse --arg action=click --arg x=200 --arg y=<某结果行>
$PUI exec input.keys --arg keys=<a-z>     # 打字
sleep 1                                    # 防抖 250ms
git diff --stat                            # 磁盘必须变；且之后不该弹冲突横幅
$PUI snapshot search                       # notice 为空（有「N 处未落盘」= flush 被跳过）
```
