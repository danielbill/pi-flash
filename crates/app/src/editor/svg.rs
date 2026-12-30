//! 027 SVG 预览（对齐 Zed `crates/svg_preview`）：svg 是文本，默认开源码 tab
//! （zed `is_image_file` 显式排除 svg），预览是独立动作——Zed 开一个
//! 「Preview {file}」只读 pane 项，订阅 BufferEvent::Edited/Saved 刷新；
//! PF 落到既有的 kind 双态模型（同 md/csv，023 注册表 `SvgKind`）：eye /
//! 右键「预览」切到预览态，内容版本号 `FileTab.rev` 变动即重栅格化
//! （源码态改完再切回预览必是新图；磁盘重载 / 全项目替换同样命中）。
//!
//! 管线 = mermaid 同款（`markdown::render::mermaid`）：后台线程 usvg 解析
//! （系统字体库与 mermaid 共享一份 `usvg_options`，`<text>` 按字体家族
//! 解析）+ resvg 栅格化 → premultiplied RGBA 换序 BGRA → `gpui::RenderImage`
//! （零解码，img() 直绘，不进 loading_assets）。UI 线程只查槽位 + 占位，
//! 渲染热路径零同步重活（铁律）。
//!
//! 状态机：`FileTab.svg` 持 [`SvgView`]，渲染帧发现 `raster_key !=
//! (rev, DPI)` → 后台栅格化 → [`Chat::deliver_svg_raster`] 回填（旧位图
//! `drop_image` 释放 GPU 纹理——RenderImage 不进 loading_assets，
//! asset_evict 管不到）；关 tab 时 [`SvgView::drop_raster`] 同样释放。

use std::path::Path;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Context, RenderImage, WeakEntity, Window, div, img, relative, rgb};

use super::markdown::render::mermaid::usvg_options;
use super::table::TextInput;
use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::content::empty_hint;
use crate::i18n::{tf, tr};

/// 单边像素封顶（zed svg_renderer `rasterize_tree` MAX_SIZE 同值：超大
/// pixmap 的纹理分配会 panic，zed #56466）
const MAX_SIDE_PX: f32 = 8192.;
/// 单张位图总像素封顶（mermaid 同值 ≈64MB BGRA）：超出按比例降采样
const MAX_RASTER_PX: f32 = 16_000_000.;

/// 栅格化键：内容版本 `FileTab.rev` + 窗口 DPI 档（×100 取整；DPI 变即
/// 重栅格化，位图按新 DPI 出像素）
type RasterKey = (u64, i64);

fn raster_key(rev: u64, scale_factor: f32) -> RasterKey {
    (rev, (scale_factor * 100.).round() as i64)
}

/// SVG 预览状态（挂在 `FileTab.svg`；一套文件一份，切 tab 保留）。
#[derive(Default)]
pub(crate) struct SvgView {
    /// 已出位图对应的键
    raster_key: Option<RasterKey>,
    /// 在飞渲染对应的键（防同版本重复发起）
    in_flight: Option<RasterKey>,
    /// 最近一次结果：Ok = 自然逻辑尺寸 + 位图；Err = usvg/resvg 错误文本
    /// （Zed `current_svg: Option<Result<Arc<RenderImage>, SharedString>>`
    /// 同构）
    raster: Option<Result<SvgRaster, String>>,
}

/// 一次栅格化产物。
pub(crate) struct SvgRaster {
    /// SVG 自然逻辑尺寸（usvg 解析后的 width×height：width/height 属性 →
    /// viewBox → 内容包围盒（usvg 0.45 `calculate_svg_bbox`），与 Zed
    /// 同口径——Zed 也走 usvg 解析）
    natural: (f32, f32),
    image: Arc<RenderImage>,
}

impl SvgView {
    /// tab 关闭时释放位图纹理（UI 线程调）。
    pub(crate) fn drop_raster(self, cx: &mut gpui::App) {
        if let Some(Ok(r)) = self.raster {
            let _ = cx.drop_image(r.image, None);
        }
    }
}

/// 主体渲染（SvgKind 预览态 `render_body` 入口）。
pub(crate) fn render_svg_body(
    chat: &mut Chat,
    weak: &WeakEntity<Chat>,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    // 1) 状态槽 + 是否需要（重新）栅格化
    // 槽位懒建（同 table 的 get_or_insert_with）：FileTab.svg 初值 None，
    // 第一次进预览态才落 SvgView；此前用 as_mut() 槽位 None 直接早退 → 整片空白
    let (key, need) = match chat.ws.file_cache.get_mut(path) {
        Some(ft) => {
            let key = raster_key(ft.rev, window.scale_factor());
            let sv = ft.svg.get_or_insert_with(SvgView::default);
            let need = sv.raster_key != Some(key) && sv.in_flight != Some(key);
            if need {
                sv.in_flight = Some(key);
            }
            (key, need)
        }
        None => return div().into_any_element(),
    };
    // 2) 栅格化输入：脏缓冲走编辑器 Rope 克隆（O(log n)，物化挪到后台线程
    // 做），否则磁盘缓存串一次克隆
    if need {
        let dirty = chat.ws.file_cache.get(path).is_some_and(|ft| ft.dirty);
        let input = match chat.ws.file_cache.get(path) {
            Some(ft) if dirty => match ft.editor.as_ref() {
                Some(ed) => TextInput::Rope(ed.read(cx).text().clone()),
                None => TextInput::Owned(ft.content.clone()),
            },
            Some(ft) => TextInput::Owned(ft.content.clone()),
            None => return div().into_any_element(),
        };
        let scale = window.scale_factor();
        let weak_raster = weak.clone();
        let raster_path = path.to_path_buf();
        cx.spawn(async move |_this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { rasterize(&input.into_string(), scale) })
                .await;
            weak_raster
                .update(cx, |chat, cx| {
                    chat.deliver_svg_raster(&raster_path, key, result, cx)
                })
                .ok();
        })
        .detach();
    }
    // 3) 渲染：Zed SvgPreviewView 三态同构——有图居中显示（自然逻辑尺寸，
    // 大图钳进视口）/ 错误文本 / 「正在渲染…」占位（Zed None = "No SVG file
    // selected"，PF 预览态恒有文件，占位即渲染中）
    let t = T();
    let raster = chat
        .ws
        .file_cache
        .get(path)
        .and_then(|ft| ft.svg.as_ref())
        .and_then(|sv| sv.raster.as_ref());
    match raster {
        Some(Ok(r)) => {
            let (nw, nh) = r.natural;
            div()
                .id("fv-svg")
                .flex_1()
                .min_h_0()
                // Zed：纯编辑区底色居中（图片查看器的棋盘格衬底不搬——
                // svg 预览看的是图形本身）
                .flex()
                .justify_center()
                .items_center()
                .p(gpui::px(20.))
                .bg(rgb(t.bg))
                .child(
                    img(r.image.clone())
                        // vendored gpui 的 RenderImage.scale_factor 是
                        // pub(crate)（Zed HEAD 靠它让 2× 位图按逻辑尺寸显示），
                        // PF 改走显式逻辑尺寸：位图按 DPI 出像素，盒子钉自然
                        // 逻辑尺寸，GPU 缩回逻辑尺寸 → HiDPI 仍清晰
                        .w(gpui::px(nw))
                        .h(gpui::px(nh))
                        // 大图钳进视口（图片查看器同款双向钳制）：布局盒被
                        // 钳后 img 的 Contain 绘制保纵横比、居中留白
                        .max_w_full()
                        .max_h(relative(1.0)),
                )
                .into_any_element()
        }
        Some(Err(e)) => empty_hint(&tf("file_view.svg_render_failed", &[("e", e.clone())]), t),
        None => empty_hint(tr("file_view.rendering"), t),
    }
}

/// 栅格化全管线（后台线程跑）：usvg 解析 → 按 DPI 出像素（单边/总像素封顶
/// 降采样）→ resvg → BGRA `RenderImage`。Err = 错误文本（Zed `Err(e.to_string())`）。
pub(crate) fn rasterize(svg_text: &str, scale_factor: f32) -> Result<SvgRaster, String> {
    let tree = usvg::Tree::from_str(svg_text, usvg_options()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let (nw, nh) = (size.width(), size.height());
    if !(nw.is_finite() && nh.is_finite() && nw > 0. && nh > 0.) {
        return Err(format!("invalid size {nw}x{nh}"));
    }
    // 设备栅格缩放 = 窗口 DPI；封顶：单边 ≤ MAX_SIDE_PX、总像素 ≤ MAX_RASTER_PX
    let mut s = scale_factor.max(0.5);
    let cap = (MAX_SIDE_PX / (nw * s))
        .min(MAX_SIDE_PX / (nh * s))
        .min((MAX_RASTER_PX / (nw * nh * s * s)).sqrt())
        .min(1.);
    s *= cap;
    let w = ((nw * s).ceil() as u32).max(1);
    let h = ((nh * s).ceil() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or("pixmap allocation failed")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(s, s),
        &mut pixmap.as_mut(),
    );
    // resvg 产出 premultiplied RGBA；gpui 位图帧按 BGRA 消费（img.rs SVG
    // 解码路径同款换序）
    let mut buf = pixmap.take();
    for px_ in buf.chunks_exact_mut(4) {
        px_.swap(0, 2);
    }
    let buffer = image::ImageBuffer::from_raw(w, h, buf).ok_or("pixmap buffer length mismatch")?;
    Ok(SvgRaster {
        natural: (nw, nh),
        image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
    })
}

impl Chat {
    /// 后台栅格化完成回填。过期结果（渲染期间内容版本又变了 / tab 已关）
    /// 丢弃并立刻释放纹理，下一渲染帧按新键重新发起。
    pub(crate) fn deliver_svg_raster(
        &mut self,
        path: &Path,
        key: RasterKey,
        result: Result<SvgRaster, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(ft) = self.ws.file_cache.get_mut(path) else {
            if let Ok(r) = result {
                let _ = cx.drop_image(r.image, None);
            }
            return;
        };
        let Some(sv) = ft.svg.as_mut() else {
            if let Ok(r) = result {
                let _ = cx.drop_image(r.image, None);
            }
            return;
        };
        if sv.in_flight == Some(key) {
            sv.in_flight = None;
        }
        if ft.rev != key.0 {
            if let Ok(r) = result {
                let _ = cx.drop_image(r.image, None);
            }
            cx.notify();
            return;
        }
        sv.raster_key = Some(key);
        let old = sv.raster.replace(result);
        if let Some(Ok(old)) = old {
            let _ = cx.drop_image(old.image, None);
        }
        cx.notify();
    }

    /// 自动化观测面（pif-ui `files` 快照）：`rev` / `ready`（当前版本已出
    /// 结果，图或错都算；`raster_rev` 从 0 起数，`--truthy` 判不了 0，等待用
    /// `ready`）/ `raster_rev` / `in_flight` / `natural`（[w,h]）/ `error`；
    /// 非 svg 预览态为 null。
    pub(crate) fn svg_snapshot(&self, path: &Path) -> Option<serde_json::Value> {
        let ft = self.ws.file_cache.get(path)?;
        let sv = ft.svg.as_ref()?;
        Some(serde_json::json!({
            "rev": ft.rev,
            "ready": sv.raster_key.is_some(),
            "raster_rev": sv.raster_key.map(|k| k.0),
            "in_flight": sv.in_flight.map(|k| k.0),
            "natural": sv.raster.as_ref().and_then(|r| r.as_ref().ok()).map(|r| serde_json::json!([r.natural.0, r.natural.1])),
            "error": sv.raster.as_ref().and_then(|r| r.as_ref().err()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 橙色 #ff8000（R≠B，能验出 BGRA 换序）：含 "# 得用 r## "…"##
    const ORANGE_RECT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4"><rect width="8" height="4" fill="#ff8000"/></svg>"##;

    /// 自然尺寸：width/height 属性优先；位图按 DPI 出像素；首像素验证
    /// RGBA→BGRA 换序（gpui 位图帧按 BGRA 消费）
    #[test]
    fn rasterize_natural_size_and_dpi_pixels() {
        let r = rasterize(ORANGE_RECT, 2.0).expect("renders");
        assert_eq!(r.natural, (8., 4.));
        assert_eq!((r.image.size(0).width.0, r.image.size(0).height.0), (16, 8));
        let px = r.image.as_bytes(0).expect("frame bytes");
        // resvg RGBA [255,128,0,255] → swap 0↔2 → [B=0, G=128, R=255, A=255]
        assert_eq!(&px[..4], &[0, 128, 255, 255]);
    }

    /// 无 width/height 时取 viewBox；viewBox 也没有退内容包围盒（usvg 0.45
    /// `calculate_svg_bbox`，Zed 同口径）
    #[test]
    fn rasterize_size_fallbacks() {
        let vb = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 20"><rect width="30" height="20"/></svg>"#;
        assert_eq!(rasterize(vb, 1.0).expect("renders").natural, (30., 20.));
        let bare =
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#;
        assert_eq!(rasterize(bare, 1.0).expect("renders").natural, (10., 10.));
    }

    /// 非法 SVG → Err 文本（Zed `Err(e.to_string())` 同构），不 panic
    #[test]
    fn rasterize_invalid_is_err() {
        assert!(rasterize("<svg><rect", 1.0).is_err());
        assert!(rasterize("not svg at all", 1.0).is_err());
        assert!(rasterize("", 1.0).is_err());
    }

    /// 封顶：超大 SVG 单边不超 8192（纹理分配 panic 护栏）
    #[test]
    fn rasterize_caps_side_pixels() {
        let big = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="10000"><rect width="20000" height="10000"/></svg>"#;
        let r = rasterize(big, 2.0).expect("renders");
        let s = r.image.size(0);
        assert!(s.width.0 <= 8192 && s.height.0 <= 8192, "{:?}", s);
        // 自然逻辑尺寸不受封顶影响（显示盒子仍是自然尺寸再钳进视口）
        assert_eq!(r.natural, (20000., 10000.));
    }

    #[test]
    fn raster_key_rounds_dpi() {
        assert_eq!(raster_key(3, 1.0), (3, 100));
        assert_eq!(raster_key(3, 1.25), (3, 125));
        assert_eq!(raster_key(4, 1.5), (4, 150));
        assert_ne!(raster_key(3, 1.0), raster_key(3, 2.0));
    }
}
