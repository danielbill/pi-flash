# 027 SVG 预览 UI 用例

对应模块：027-SVG预览（`docs/模块设计/027-SVG预览.md`）

## 运行

```bash
cargo build
bash test/027-SVG预览/run.sh
```

隔离实例（`PI_FLASH_DIR=tmp/ui-test-027-$$/inst`），夹具拷到 `tmp/ui-test-027-$$/ws`
（编辑用例不碰仓库夹具），全程 pif-ui 自动化无真实输入。

## 用例

| # | 场景 | 断言 |
|---|---|---|
| 1 | 打开 `circle.svg` | 默认**源码态** `md_source=true`（zed is_image_file 排除 svg）；`has_editor=true`；`svg=null`（未进过预览态） |
| 2 | `file.view_mode mode=preview` | 后台栅格化 `svg.ready=true`（`raster_rev` 从 0 起数，`--truthy` 判不了 0）；`md_source=false`；`natural=[64,32]`（width/height 属性）；`error=null`；截屏 `$DIR/svg-preview.png` |
| 3 | 切源码 → `file.set_text` 改成 128×64 → 切回预览 | `rev` 键变化触发重栅格化：`natural=[128,64]`、`raster_rev` = 新 rev |
| 4 | 打开 `broken.svg` → 预览 | 非法 XML 不崩：`svg.error` 非空（usvg 错误文本）、`ready=true`（错误也是一次结果）、`natural=null` |
| 5 | 打开 `viewbox.svg` → 预览 | 无 width/height 取 viewBox：`natural=[30,20]` |

## 单测

`cargo test -p app --bin pi-flash editor::svg`
（自然尺寸/DPI 像素/首像素 BGRA 色序、viewBox 与内容包围盒回落、非法 SVG → Err、单边封顶、栅格化键）
+ `cargo test -p app --bin pi-flash editor::kind`（`svg_preview_kind_shape`）
