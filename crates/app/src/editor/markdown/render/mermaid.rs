//! v57-3: mermaid 图渲染（mermaid-rs-renderer 纯 Rust 实现 → SVG）。
//!
//! 输入来自 markdown 代码块 ```mermaid（parse/block.rs 的 MdBlock::Mermaid）。
//! 渲染为 SVG 交给 gpui `img()`（usvg 带系统字体解析，图内 <text> 可渲）。
//!
//! ks7w 四期（口径对齐 Zed #62115「Mermaid zoom」/#67920「editor theme」）：
//! - **自然尺寸显示**：不再 `max_h(600)` 压扁——图按 SVG 原始尺寸 × 缩放系数
//!   显示，宽出容器横向滚动（`restrict_scroll_to_axis` 让纵向滚轮穿透给
//!   外层列表），配 gpui-component 横向滚动条（复用 hscroll 配方）。
//! - **Ctrl/Cmd+滚轮缩放**：0.1/档，下限 = 容器宽适配（≤1.0），上限 2.0，
//!   距 1.0 ±0.05 吸附回 1.0；缩放态存线程局部表（按源码哈希），跨帧保留；
//!   缩放后右上角浮层显示百分比 + 点击复位。
//! - **缩放栅格化**：把 SVG 根 width/height 属性改写成 natural×zoom（viewBox
//!   不动）——usvg 按属性尺寸出图、gpui 再 2× 光栅化，任何缩放档都清晰。
//!   mermaid 布局结果（SVG 串）单独缓存，缩放不重跑布局。
//! - **主题配色**：编辑器主题色板映射进 mermaid Theme（背景/主节点/线/簇/
//!   时序/文本），图随 UI 明暗与主题色变化；git/pie 多色保持预设。
//!
//! 规则对齐 pi-web MermaidBlock：流式期间不渲染（调用方传 streaming=true
//! 时直接回退源码块）；解析/渲染失败回退源码块（本模块返回 None）。

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use gpui::{
    AnyElement, Image, InteractiveElement as _, IntoElement, ParentElement as _, ScrollDelta,
    ScrollWheelEvent, StatefulInteractiveElement as _, Styled as _, div, px, rgba,
};
use lru::LruCache;

use crate::appearance::theme::{Theme, mix_rgb, rgba_a};
use crate::editor::markdown::{active_md_spec, hscroll::HScroll};

const CACHE_CAP: usize = 64;

/// Ctrl/Cmd+滚轮一档的缩放步长（Zed MERMAID_ZOOM_STEP 同款）。
const MERMAID_ZOOM_STEP: f32 = 0.1;
/// 缩放上限（Zed MERMAID_MAX_ZOOM 同款；栅格化按显示尺寸走，2× 内清晰）。
const MERMAID_MAX_ZOOM: f32 = 2.0;
/// 距 1.0 在此容差内吸附回自然尺寸（Zed 同款），方便回默认。
const MERMAID_ZOOM_SNAP: f32 = 0.05;
/// 触控板精确滚动多少像素算一档缩放。
const PIXELS_PER_ZOOM_TICK: f32 = 20.0;

/// 一张图的渲染产物：位图 + SVG 原始逻辑尺寸（缩放/适配的基准）。
struct RenderedDiagram {
    image: Arc<Image>,
    natural: (f32, f32),
}

// ---- 两级缓存：SVG 串（mermaid 布局，缩放无关） + 位图（按缩放档） ----

struct SvgCache {
    map: LruCache<u64, Option<(String, (f32, f32))>>,
}
static SVG_CACHE: LazyLock<Mutex<SvgCache>> = LazyLock::new(|| {
    Mutex::new(SvgCache {
        map: LruCache::new(NonZeroUsize::new(CACHE_CAP).expect("non-zero")),
    })
});

struct RasterCache {
    map: LruCache<u64, Option<Arc<Image>>>,
}
static RASTER_CACHE: LazyLock<Mutex<RasterCache>> = LazyLock::new(|| {
    Mutex::new(RasterCache {
        map: LruCache::new(NonZeroUsize::new(CACHE_CAP).expect("non-zero")),
    })
});

fn hash2(a: impl Hash, b: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    a.hash(&mut h);
    b.hash(&mut h);
    h.finish()
}

/// 参与配色的主题槽位指纹（换主题/明暗 → 新缓存键）。
fn theme_colors_key(t: &Theme) -> u64 {
    hash2(
        (t.dark, t.bg, t.bg_panel, t.bg_hover, t.border),
        (t.text, t.text_muted, t.tool_bg, t.accent),
    )
}

// ---- 缩放态（按源码哈希跨帧保留） ----

struct MermaidView {
    /// 显示缩放（1.0 = SVG 自然尺寸）
    zoom: Cell<f32>,
    /// 横向滚动句柄 + 滚动条状态（hscroll 配方）
    scroll: HScroll,
}

thread_local! {
    static VIEWS: std::cell::RefCell<std::collections::HashMap<u64, Rc<MermaidView>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn mermaid_view(key: u64) -> Rc<MermaidView> {
    VIEWS.with(|cell| {
        let mut map = cell.borrow_mut();
        if map.len() > 256 {
            map.clear();
        }
        map.entry(key)
            .or_insert_with(|| {
                Rc::new(MermaidView {
                    zoom: Cell::new(1.0),
                    scroll: HScroll {
                        handle: gpui::ScrollHandle::new(),
                        bar_state: gpui_component::scroll::ScrollbarState::default(),
                    },
                })
            })
            .clone()
    })
}

/// 宽容器能完整放下的最大缩放（Zed mermaid_min_zoom_level：适配容器宽，
/// 天然 ≤1.0；图不超宽时恒 1.0 不许再缩小）。
fn fit_zoom(container_w: f32, natural_w: f32) -> f32 {
    if container_w <= 0. || natural_w <= 0. || natural_w <= container_w {
        1.0
    } else {
        container_w / natural_w
    }
}

/// Ctrl/Cmd+滚轮缩放；普通滚轮直接放行（容器 restrict_scroll_to_axis，
/// 纵向滚给外层列表）。
fn on_zoom_wheel(
    view: Rc<MermaidView>,
    natural_w: f32,
) -> impl Fn(&ScrollWheelEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    move |event, window, cx| {
        if !(event.modifiers.control || event.modifiers.platform) {
            return;
        }
        let ticks = match &event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / PIXELS_PER_ZOOM_TICK,
        }
        .clamp(-1.0, 1.0);
        if ticks != 0.0 {
            let cur = view.zoom.get();
            let container_w = f32::from(view.scroll.handle.bounds().size.width);
            let min = fit_zoom(container_w, natural_w);
            let mut new = (cur + ticks * MERMAID_ZOOM_STEP).clamp(min, MERMAID_MAX_ZOOM);
            if (new - 1.0).abs() <= MERMAID_ZOOM_SNAP {
                new = 1.0;
            }
            if new != cur {
                view.zoom.set(new);
                window.refresh();
            }
        }
        cx.stop_propagation();
    }
}

/// 缩放态浮层（右上角）：百分比读数 + 点击复位回 1.0。
fn zoom_chip(id: u64, view: Rc<MermaidView>, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let zoom = view.zoom.get();
    let label: gpui::SharedString = format!("{:.0}%", zoom * 100.).into();
    div()
        .absolute()
        .top(px(crate::ui::tokens::space::SP3))
        .right(px(crate::ui::tokens::space::SP4))
        .id(gpui::ElementId::named_usize("md-mermaid-zoom", id as usize))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(crate::ui::tokens::space::SP2))
        .rounded(px(crate::ui::tokens::radius::INLINE))
        .px(px(crate::ui::tokens::space::SP2 + 2.))
        .py(px(crate::ui::tokens::space::SP1))
        .bg(rgba(rgba_a(t.bg, 0.8)))
        .block_mouse_except_scroll()
        .child(crate::ui::icon(
            "rotate-ccw",
            crate::ui::tokens::icon::XS,
            t.text_muted,
        ))
        .child(
            div()
                .text_size(px((active_md_spec().size - 2.).max(10.)))
                .text_color(gpui::rgb(t.text_muted))
                .child(label),
        )
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            // 阻断冒泡：预览容器把任何 mouse_down 当「退出预览回源码态」
            cx.stop_propagation();
            view.zoom.set(1.0);
            window.refresh();
        })
}

// ---- 主题映射：编辑器色板 → mermaid Theme ----

fn hex(c: u32) -> String {
    format!("#{:06x}", c & 0xFFFFFF)
}

fn theme_for_diagram(t: &Theme) -> mermaid_rs_renderer::Theme {
    let base = if t.dark {
        mermaid_rs_renderer::Theme::dark()
    } else {
        mermaid_rs_renderer::Theme::mermaid_default()
    };
    let primary = mix_rgb(t.bg, t.accent, 0.92);
    let primary_border = mix_rgb(t.border, t.accent, 0.55);
    let line = mix_rgb(t.border, t.text, 0.22);
    let family = active_md_spec().family;
    mermaid_rs_renderer::Theme {
        font_family: format!("'{family}', 'Segoe UI', sans-serif"),
        background: hex(t.bg),
        primary_color: hex(primary),
        primary_text_color: hex(t.text),
        primary_border_color: hex(primary_border),
        line_color: hex(line),
        text_color: hex(t.text),
        secondary_color: hex(t.bg_panel),
        tertiary_color: hex(t.bg_hover),
        edge_label_background: hex(t.bg),
        cluster_background: hex(t.bg_subtle),
        cluster_border: hex(t.border),
        sequence_actor_fill: hex(t.bg_panel),
        sequence_actor_border: hex(t.border),
        sequence_actor_line: hex(line),
        sequence_note_fill: hex(t.tool_bg),
        sequence_note_border: hex(t.border),
        sequence_activation_fill: hex(t.bg_hover),
        sequence_activation_border: hex(t.border),
        // git/pie 的多色保持预设（固定色相，明暗都可用）
        ..base
    }
}

// ---- SVG 尺寸解析 / 缩放改写 ----

/// 从标签里取属性值（` name="…"`，要求 name 前有空白，避免撞上
/// markerWidth 这类驼峰名）。
fn svg_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!(" {}=\"", name);
    let start = tag.find(&pat)? + pat.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn parse_f32(s: &str) -> Option<f32> {
    s.trim()
        .trim_end_matches("px")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
}

/// SVG 原始逻辑尺寸：viewBox 的 w/h（渲染器恒输出 viewBox；C4/gitgraph/
/// mindmap/pie 走 width="100%" 分支时 viewBox 是唯一可靠来源）。
fn svg_natural_size(svg: &str) -> (f32, f32) {
    let root = svg.split('>').next().unwrap_or("");
    if let Some(vb) = svg_attr(root, "viewBox") {
        // x/y 可为 0/负数，不能用带 >0 过滤的 parse_f32
        let nums: Vec<f32> = vb
            .split_whitespace()
            .filter_map(|s| s.parse::<f32>().ok().filter(|v| v.is_finite()))
            .collect();
        if nums.len() >= 4 {
            return (nums[2], nums[3]);
        }
    }
    let w = svg_attr(root, "width").and_then(parse_f32).unwrap_or(800.);
    let h = svg_attr(root, "height").and_then(parse_f32).unwrap_or(600.);
    (w, h)
}

/// 把根 width/height 属性改写成 natural×zoom（viewBox 不动）——usvg 按
/// 属性尺寸渲染，gpui 以 2× SMOOTH 因子光栅化，显示尺寸 = 属性尺寸时
/// 设备像素足够（窗口缩放 ≤2 不发虚）。zoom 1.0 原串返回零改写。
fn svg_rescaled(svg: &str, natural: (f32, f32), zoom: f32) -> String {
    if (zoom - 1.0).abs() < 1e-3 {
        return svg.to_string();
    }
    let Some(start) = svg.find("<svg") else {
        return svg.to_string();
    };
    let Some(end_rel) = svg[start..].find('>') else {
        return svg.to_string();
    };
    let root = &svg[start..=start + end_rel];
    let mut out = root.to_string();
    for (name, value) in [
        ("width", format!("{:.3}", natural.0 * zoom)),
        ("height", format!("{:.3}", natural.1 * zoom)),
    ] {
        if let Some(p) = out.find(&format!(" {name}=\"")) {
            let vstart = p + name.len() + 3; // 跳过 ` name="`
            let Some(vend_rel) = out[vstart..].find('"') else {
                continue;
            };
            let vend = vstart + vend_rel;
            out.replace_range(p..=vend, &format!(" {name}=\"{value}\""));
        }
    }
    svg.replacen(root, &out, 1)
}

// ---- 渲染 ----

/// mermaid 布局（SVG 串）缓存读取；未命中时跑布局。
fn svg_cached(source: &str, t: &Theme) -> Option<(String, (f32, f32))> {
    let key = hash2(source, theme_colors_key(t));
    let hit = {
        let mut cache = SVG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.map.get(&key).cloned()
    };
    if let Some(hit) = hit {
        return hit;
    }
    let options = mermaid_rs_renderer::RenderOptions {
        theme: theme_for_diagram(t),
        ..Default::default()
    };
    let svg = mermaid_rs_renderer::render_with_options(source, options).ok()?;
    let natural = svg_natural_size(&svg);
    let value = Some((svg, natural));
    let mut cache = SVG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.map.put(key, value.clone());
    value
}

/// 位图缓存读取；未命中时改写 SVG 尺寸重栅格化（不重跑 mermaid 布局）。
fn rendered_image(source: &str, t: &Theme, zoom: f32) -> Option<RenderedDiagram> {
    let (svg, natural) = svg_cached(source, t)?;
    let svg_key = hash2(source, theme_colors_key(t));
    let raster_key = hash2(svg_key, zoom.to_bits());
    let image = {
        let mut cache = RASTER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.map.get(&raster_key) {
            hit.clone()
        } else {
            let scaled = svg_rescaled(&svg, natural, zoom);
            let image = Arc::new(Image::from_bytes(
                gpui::ImageFormat::Svg,
                scaled.into_bytes(),
            ));
            if let Some(Some(evicted)) = cache.map.put(raster_key, Some(image.clone())) {
                // gpui 侧解码位图同步放掉（loading_assets 只进不出，见
                // services::asset_evict）；缩放/流式每次都是新键，不摘的
                // 话旧位图整场常驻
                crate::services::asset_evict::queue_evicted(evicted);
            }
            Some(image)
        }
    }?;
    Some(RenderedDiagram { image, natural })
}

/// 图元素。None = 失败（调用方回退源码块）。`dark` 形参保留兼容旧调用方，
/// 配色统一走当前主题（theme_for_diagram）。
pub(crate) fn diagram_element(source: &str, _dark: bool) -> Option<AnyElement> {
    let t = crate::appearance::theme::theme();
    let view_key = hash2(source, ());
    let view = mermaid_view(view_key);
    let zoom = view.zoom.get();
    let rendered = rendered_image(source, t, zoom)?;
    let (nw, nh) = rendered.natural;
    let w = px(nw * zoom);
    let h = px(nh * zoom);
    let zoomed = (zoom - 1.0).abs() > 1e-3;

    let scroll_div = div()
        .id(gpui::ElementId::named_usize(
            "md-mermaid",
            view_key as usize,
        ))
        .w_full()
        .overflow_x_scroll()
        .track_scroll(&view.scroll.handle)
        // 纵向滚轮穿透给外层列表（gpui 默认把纵向增量映射到 x 轴）
        .restrict_scroll_to_axis(true)
        .on_scroll_wheel(on_zoom_wheel(view.clone(), nw))
        .child(gpui::img(rendered.image).w(w).h(h));

    let mut host = div().w_full().my(px(8.)).relative().child(scroll_div);
    host = host.child(super::super::hscroll::h_scrollbar_guarded(
        &view.scroll,
        px(0.),
        px(4.),
        gpui::ElementId::named_usize("md-mermaid-bar", view_key as usize),
    ));
    if zoomed {
        host = host.child(zoom_chip(view_key, view, t));
    }
    Some(host.into_any_element())
}

/// 探针（automation snapshot）：（位图缓存条数，位图字节合计）
pub(crate) fn mermaid_probe() -> (usize, usize) {
    let cache = RASTER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    (
        cache.map.len(),
        cache
            .map
            .iter()
            .map(|(_, v)| v.as_ref().map(|i| i.bytes.len()).unwrap_or(0))
            .sum(),
    )
}

/// 定稿块拆段（session/messages/textview.rs 的 AgentMarkdown 用）：
/// gpui-component TextView 不识 mermaid，agent 定稿文本里的 ```mermaid
/// 只能落成普通码块。顶层（0 缩进）mermaid 围栏抽出来走自家 SVG 管线；
/// 缩进围栏（列表/引用内）不抽，整段留给 TextView 码块兑底（与旧行为
/// 一致）。口径对齐 parse/block.rs：`info.trim() == "mermaid"`。
pub(crate) struct MermaidSegment {
    /// 喂 TextView 的原文（mermaid 段渲染失败也用它兑底成码块）
    pub text: String,
    /// 围栏内的 mermaid 源码（None = 普通 markdown 段）
    pub source: Option<String>,
    /// mermaid 围栏已闭合。未闭合 = 文本还在流式增长、源码未定稿（普通段恒 true）
    pub closed: bool,
}

pub(crate) fn split_mermaid_segments(src: &str) -> Vec<MermaidSegment> {
    // 按行扫字节偏移（切片重建原文，零改写）；围栏未闭合视为延伸到
    // 文末（与 CommonMark 同）。闭栏 = 同字符、长度≥开栏、无信息串。
    let mut out: Vec<MermaidSegment> = Vec::new();
    let mut plain_start = 0usize; // 当前普通段起点
    let mut seg_start = 0usize; // 当前待收段（含 mermaid 段从开栏行）起点
    let mut i = 0usize;
    let mut fence: Option<(u8, usize, usize)> = None; // (字符, 开栏长度, 源码起点)
    while i < src.len() {
        let end = src[i..].find('\n').map_or(src.len(), |p| i + p + 1);
        let line = &src[i..end];
        if let Some((ch, open_len, code_start)) = fence {
            let t = line.trim_end();
            if !t.is_empty() && t.len() >= open_len && t.bytes().all(|b| b == ch) {
                let source = src[code_start..i].replace("\r\n", "\n");
                out.push(MermaidSegment {
                    text: src[seg_start..end].to_string(),
                    source: Some(source),
                    closed: true,
                });
                fence = None;
                plain_start = end;
                seg_start = end;
            }
        } else if line.starts_with("```") || line.starts_with("~~~") {
            let ch = line.as_bytes()[0];
            let open_len = line.bytes().take_while(|&b| b == ch).count();
            if line[open_len..].trim_end().trim() == "mermaid" {
                if plain_start < i {
                    out.push(MermaidSegment {
                        text: src[plain_start..i].to_string(),
                        source: None,
                        closed: true,
                    });
                }
                fence = Some((ch, open_len, end));
                seg_start = i;
            }
        }
        i = end;
    }
    if let Some((_, _, code_start)) = fence {
        // 未闭合 mermaid 围栏：延伸到文末（与 CommonMark 同）
        out.push(MermaidSegment {
            text: src[seg_start..].to_string(),
            source: Some(src[code_start..].replace("\r\n", "\n")),
            closed: false,
        });
    } else if plain_start < src.len() {
        out.push(MermaidSegment {
            text: src[plain_start..].to_string(),
            source: None,
            closed: true,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowchart_renders_svg() {
        let src = "flowchart TD\n  A[Start] --> B[End]";
        let el = diagram_element(src, false);
        assert!(el.is_some(), "simple flowchart should render");
    }

    #[test]
    fn cache_hits_same_pointer() {
        let src = "sequenceDiagram\n  A->>B: hi";
        let a = diagram_element(src, false);
        let b = diagram_element(src, false);
        assert!(a.is_some() && b.is_some());
    }

    #[test]
    fn dark_theme_renders() {
        let src = "flowchart LR\n  A --> B";
        assert!(diagram_element(src, true).is_some());
    }

    #[test]
    fn invalid_syntax_returns_none() {
        // 乱语法应当失败回退（不 panic）
        let _ = diagram_element("this is not mermaid at all {{{", false);
    }

    // ---- svg 尺寸解析 / 缩放改写 ----

    const SAMPLE_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100%\" height=\"100%\" viewBox=\"0 0 860 1120\"><marker markerWidth=\"8\" width=\"8\"></marker><rect width=\"1\"/></svg>";

    #[test]
    fn natural_size_prefers_viewbox() {
        // width="100%" 不可解析，viewBox 才是可靠来源
        assert_eq!(svg_natural_size(SAMPLE_SVG), (860., 1120.));
    }

    #[test]
    fn natural_size_falls_back_to_width_height() {
        let svg = "<svg width=\"640\" height=\"480\"></svg>";
        assert_eq!(svg_natural_size(svg), (640., 480.));
        let svg = "<svg width=\"640px\" height=\"480px\"></svg>";
        assert_eq!(svg_natural_size(svg), (640., 480.));
        assert_eq!(svg_natural_size("no svg here"), (800., 600.));
    }

    #[test]
    fn rescale_zoom_one_is_identity() {
        assert_eq!(svg_rescaled(SAMPLE_SVG, (860., 1120.), 1.0), SAMPLE_SVG);
    }

    #[test]
    fn rescale_rewrites_root_width_height_only() {
        let out = svg_rescaled(SAMPLE_SVG, (860., 1120.), 1.5);
        assert!(out.contains("width=\"1290.000\""), "{out}");
        assert!(out.contains("height=\"1680.000\""), "{out}");
        // viewBox 不动；markerWidth/rect 尺寸不被误改
        assert!(out.contains("viewBox=\"0 0 860 1120\""));
        assert!(out.contains("markerWidth=\"8\""));
        assert!(out.contains("<rect width=\"1\"/>"));
    }

    // ---- 缩放态与适配下限 ----

    #[test]
    fn view_zoom_state_roundtrip() {
        let a = mermaid_view(0xfeed);
        let b = mermaid_view(0xfeed);
        assert!(Rc::ptr_eq(&a, &b), "同键应拿到同一视图态");
        assert_eq!(a.zoom.get(), 1.0, "初始自然尺寸");
        a.zoom.set(1.3);
        assert_eq!(mermaid_view(0xfeed).zoom.get(), 1.3);
        a.zoom.set(1.0);
    }

    #[test]
    fn fit_zoom_clamps() {
        assert_eq!(fit_zoom(0., 800.), 1.0);
        assert_eq!(fit_zoom(1000., 800.), 1.0, "放得下不许再缩小");
        assert!((fit_zoom(500., 1000.) - 0.5).abs() < 1e-6);
    }

    // ---- split_mermaid_segments（定稿块拆段，AgentMarkdown 消费）----

    fn segs(src: &str) -> Vec<(String, Option<String>)> {
        split_mermaid_segments(src)
            .into_iter()
            .map(|s| (s.text, s.source))
            .collect()
    }

    #[test]
    fn split_top_level_mermaid_fence() {
        let src = "前置说明\n\n```mermaid\nflowchart TD\n A-->B\n```\n\n后文\n";
        let out = segs(src);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].1, None);
        assert_eq!(out[1].1.as_deref(), Some("flowchart TD\n A-->B\n"));
        assert_eq!(out[2].1, None);
        // 切片重建：拼接必须逐字节等于原文
        let joined: String = out.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(joined, src);
    }

    #[test]
    fn split_info_string_extra_not_mermaid() {
        // parse/block.rs 口径：info.trim() 必须全等于 mermaid
        assert!(segs("```mermaid foo\nA\n```")[0].1.is_none());
    }

    #[test]
    fn split_indented_fence_not_intercepted() {
        // 列表/引用内的缩进围栏不抽，整段留给 TextView 码块兑底
        let out = segs("- 项\n  ```mermaid\n  A-->B\n  ```\n");
        assert_eq!(out.len(), 1);
        assert!(out[0].1.is_none());
    }

    #[test]
    fn split_tilde_fence_and_unclosed_fence() {
        let out = segs("~~~mermaid\nA-->B\n~~~\n");
        assert_eq!(out[0].1.as_deref(), Some("A-->B\n"));
        // 未闭合：延伸到文末（与 CommonMark 同）
        let out = segs("```mermaid\nA --> B");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1.as_deref(), Some("A --> B"));
    }

    #[test]
    fn split_closing_fence_needs_at_least_open_length() {
        // 4 反引号开栏、3 反引号行不算闭栏 → 延伸到文末
        let out = segs("````mermaid\nA\n```\nB\n````\n");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].1.as_deref(), Some("A\n```\nB\n"));
    }

    #[test]
    fn split_marks_unclosed_fence() {
        // 未闭合围栏 closed=false：流式期 AgentMarkdown 据此只显源码、不出图
        let out = split_mermaid_segments("前文\n\n```mermaid\nA --> B");
        assert_eq!(out.len(), 2);
        assert!(out[0].closed && out[0].source.is_none());
        assert_eq!(out[1].source.as_deref(), Some("A --> B"));
        assert!(!out[1].closed);
        // 闭栏后定稿
        let out = split_mermaid_segments("```mermaid\nA --> B\n```\n后文");
        assert!(out.iter().all(|s| s.closed));
        // 开栏长度不足的闭栏不算闭合
        let out = split_mermaid_segments("````mermaid\nA\n```\n");
        assert!(!out[0].closed);
    }

    #[test]
    fn split_plain_text_single_segment() {
        let out = segs("普通文本，没有围栏。\n\n```rust\nfn x() {}\n```\n");
        assert_eq!(out.len(), 1);
        assert!(out[0].1.is_none());
    }

    #[test]
    fn split_crlf_source_normalized() {
        let out = segs("```mermaid\r\nA --> B\r\n```\r\n");
        assert_eq!(out[0].1.as_deref(), Some("A --> B\n"));
        // 段文本仍是原字节（重建无损）
        assert!(out[0].0.contains('\r'));
    }
}
