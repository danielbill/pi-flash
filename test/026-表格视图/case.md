# 026 表格视图 UI 用例

对应模块：026-表格视图（`docs/模块设计/026-表格视图.md`）

## 运行

```bash
cargo build
bash test/026-表格视图/run.sh
```

隔离实例（`PI_FLASH_DIR=tmp/ui-test-026-$$/inst`），夹具拷到 `tmp/ui-test-026-$$/ws`
（编辑用例不碰仓库夹具），全程 pif-ui 自动化无真实输入。

## 用例

| # | 场景 | 断言 |
|---|---|---|
| 1 | 打开 `sample.csv` | 默认表格态 `md_source=false`；`table.cols=3 rows=3 headers=[Name,Age,City] first_row=[John,30,New York]`；截屏 `$DIR/table.png` |
| 2 | `file.table_sort col=1 dir=asc` | `sort_col=1 sort_dir=asc`；`first_row=[Jane,25,...]`（字符串字典序 25<30<9，对齐 Zed） |
| 3 | `file.table_sort col=1 dir=desc` | `first_row=[Bob,9,...]` |
| 4 | `file.table_sort col=1 dir=none` | 排序清空、首行回 John |
| 5 | asc → eye 切源码（`file.view_mode mode=source`，`md_source=true`）→ `file.set_text` 加一行 → 切回表格 | 后台重解析 `rows=4 visible_rows=4`；排序保持 `sort_col=1 sort_dir=asc`，首行仍 Jane |
| 6 | 打开 `quoted.csv` | 引号转义 `""`：首行 `[1, hello, "world"]`；desc 排序后第二行 `note` 保留引内换行 `line1\nline2` |
| 7 | 打开 `sample.tsv` | 制表符分隔：`cols=2 rows=2 headers=[k,v]` |

## 单测

`cargo test -p app --bin pi-flash table::`
（parse 9 例：引号/引内换行/CRLF/空行/补齐/分隔符表；engine 3 例：双坐标/字符串序/稳定序）
