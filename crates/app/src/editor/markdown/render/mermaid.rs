//! v57-3: mermaid 图渲染（mermaid-rs-renderer 纯 Rust 实现）。
//!
//! 输入来自 markdown 代码块 ```mermaid（parse/block.rs 的 MdBlock::Mermaid）。
//!
//! ks7w 四期+五期（口径对齐 Zed #62115「Mermaid zoom」/#67920「editor
//! theme」+ Zed mermaid.rs 的后台渲染结构）：
//! - **后台渲染管线**：mermaid 布局 + usvg 解析 + resvg 栅格化全部在后台
//!   线程（App::spawn → background_executor），产物直接构造
//!   `gpui::RenderImage`（零解码，img() 不走 loading_assets）；UI 线程
//!   只做缓存查表与占位框，大文件首开不再卡主线程数秒。
//! - **自然尺寸 + 缩放**：图按 SVG 原始尺寸 × 缩放显示，宽出容器横向
//!   滚动（`restrict_scroll_to_axis` 让纵向滚轮穿透给外层列表）；栅格
//!   尺寸 = 显示尺寸 × 窗口 DPI（总像素封顶防 VRAM 爆炸）。缩放态存
//!   线程局部表（按源码哈希），换缩放档后台重栅格化期间旧位图按新
//!   尺寸继续显示（Zed fallback 语义）。
//! - **彩色节点**（对齐 Zed accent 轮换）：渲染器把 flowchart/state 节点
//!   fill/stroke 统一 fallback 到 theme.primary_color /
//!   primary_border_color——设成哨兵品红色，SVG 产出后把哨兵（含
//!   adjust_color 派生变体）按出现顺序轮换成色板（fill+stroke 成对），
//!   单色图变彩色；源码 style/classDef 指定的真实颜色不含哨兵，原样保留。
//! - **主题配色**：背景/线/簇/时序槽位映射 PF 主题色板；git/pie 多色
//!   保持预设；主题色指纹进缓存键，换主题重渲。
//! - **Preview/Code 切换 + 复制**（对齐 Zed tab header）：块头 [预览｜源码]
//!   切换 + 复制源码钮；渲染失败回退源码视图。
//!
//! 规则对齐 pi-web MermaidBlock：流式期间不渲染（调用方传 streaming=true
//! 时直接回退源码块）。

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ImageSource, InteractiveElement as _, IntoElement, ParentElement as _, RenderImage,
    RenderOnce, ScrollDelta, Styled as _, div, px, rgba,
};
use lru::LruCache;

use crate::appearance::theme::{Theme, mix_rgb, rgba_a};
use crate::editor::markdown::active_md_spec;
use crate::editor::markdown::hscroll::HScroll;

const CACHE_CAP: usize = 64;

/// Ctrl/Cmd+滚轮一档的缩放步长（Zed MERMAID_ZOOM_STEP 同款）。
const MERMAID_ZOOM_STEP: f32 = 0.1;
/// 缩放上限（Zed MERMAID_MAX_ZOOM 同款）。
const MERMAID_MAX_ZOOM: f32 = 2.0;
/// 距 1.0 在此容差内吸附回自然尺寸（Zed 同款），方便回默认。
const MERMAID_ZOOM_SNAP: f32 = 0.05;
/// 触控板精确滚动多少像素算一档缩放。
const PIXELS_PER_ZOOM_TICK: f32 = 20.0;
/// 单张位图总像素封顶（≈5000×3200×4B=64MB）：超出按比例降采样，防超大图
/// 在高 DPI 下把显存吃穿。
const MAX_RASTER_PX: f32 = 16_000_000.0;
/// 首图渲染中的占位框高度（布局完成后按真实尺寸换装）。
const PLACEHOLDER_H: f32 = 200.0;

/// 节点色哨兵：渲染器把 flowchart/state 节点 fill/stroke 统一 fallback 到
/// theme.primary_color / primary_border_color——设成极罕见的品红色，出图后
/// colorize_svg 按出现顺序轮换成色板（源码 style 指定的真实颜色不含哨兵，
/// 原样保留）。
const SENT_FILL: &str = "#FE01FE";
const SENT_STROKE: &str = "#FE02FE";

/// 节点轮换色板：饱和填充 + 同系描边（对齐 Zed accent 轮换观感），明暗
/// 主题同板可用；标签文字统一深色（Zed 深色 UI 也是深字配饱和底）。
const NODE_FILLS: [&str; 6] = [
    "#6C9FE0", "#D96C6C", "#D9A05B", "#6FBF8A", "#9F8CD9", "#5FB3C4",
];
const NODE_STROKES: [&str; 6] = [
    "#4A7CC0", "#B54F4F", "#B57F3F", "#4F9F6A", "#7C6AB5", "#3F8FA0",
];
const NODE_LABEL: &str = "#16191F";

// ---- 缓存：位图（源码+主题+缩放+DPI 档 → RenderImage；布局不单独缓存，
// pipeline 一体完成） ----

struct RasterCache {
    map: LruCache<u64, Arc<RenderImage>>,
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

/// 存入位图缓存；被挤出的旧位图返回给调用方（UI 线程 drop_image 释放
/// GPU 纹理——RenderImage 不进 loading_assets，asset_evict 管不到）。
fn raster_store(key: u64, image: Arc<RenderImage>) -> Vec<Arc<RenderImage>> {
    let mut cache = RASTER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let mut evicted = Vec::new();
    while cache.map.len() >= CACHE_CAP {
        match cache.map.pop_lru() {
            Some((_, old)) => evicted.push(old),
            None => break,
        }
    }
    cache.map.put(key, image);
    evicted
}

// ---- 每图视图态（按源码哈希跨帧保留；纯渲染函数没有实体，仿 hscroll
// 的线程局部句柄表模式） ----

struct MermaidView {
    /// 显示缩放（1.0 = SVG 自然尺寸）
    zoom: Cell<f32>,
    /// 源码/图切换（Zed Preview|Code tab）
    showing_code: Cell<bool>,
    /// SVG 自然尺寸（后台布局完成后回填；占位期未知）
    natural: Cell<Option<(f32, f32)>>,
    /// 后台渲染任务在跑（防每帧重复 spawn）
    in_flight: Cell<bool>,
    /// 渲染失败（回退源码视图，不再重试）
    failed: Cell<bool>,
    /// 最近一张位图（缩放换档重栅格化期间按新尺寸继续显示）
    last: std::cell::RefCell<Option<Arc<RenderImage>>>,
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
                    showing_code: Cell::new(false),
                    natural: Cell::new(None),
                    in_flight: Cell::new(false),
                    failed: Cell::new(false),
                    last: std::cell::RefCell::new(None),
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
) -> impl Fn(&gpui::ScrollWheelEvent, &mut gpui::Window, &mut gpui::App) + 'static {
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

/// 缩放态指示（块头右侧）：百分比读数 + 点击复位回 1.0。
fn zoom_chip(id: u64, view: Rc<MermaidView>, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let zoom = view.zoom.get();
    let label: gpui::SharedString = format!("{:.0}%", zoom * 100.).into();
    div()
        .id(gpui::ElementId::named_usize("md-mermaid-zoom", id as usize))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(crate::ui::tokens::space::SP2))
        .rounded(px(crate::ui::tokens::radius::INLINE))
        .px(px(crate::ui::tokens::space::SP2 + 2.))
        .py(px(crate::ui::tokens::space::SP1))
        .hover(|s| s.bg(rgba(rgba_a(t.bg_hover, 0.7))))
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            // 阻断冒泡：预览容器把任何 mouse_down 当「退出预览」
            cx.stop_propagation();
            view.zoom.set(1.0);
            window.refresh();
        })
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
    let line = mix_rgb(t.border, t.text, 0.22);
    let family = active_md_spec().family;
    mermaid_rs_renderer::Theme {
        font_family: format!("'{family}', 'Segoe UI', sans-serif"),
        // 主色 = 哨兵：节点 fill/stroke 全部 fallback 到这里，出图后
        // colorize_svg 轮换成彩色色板
        primary_color: SENT_FILL.to_string(),
        primary_border_color: SENT_STROKE.to_string(),
        primary_text_color: NODE_LABEL.to_string(),
        background: hex(t.bg),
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

// ---- SVG 尺寸解析 / 缩放改写 / 哨兵上色 ----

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
/// 属性尺寸建树，resvg 再按窗口 DPI 缩放栅格化。zoom 1.0 原串返回零改写。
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

/// hex 颜色是否近似哨兵（哨兵经渲染器 adjust_color 派生出的子图头/体等
/// 变体也算）：品红相 300°±10°、高饱和高明度。普通主题色/白/灰/黄底均
/// 不落入。
fn near_sentinel(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let v = u32::from_str_radix(hex, 16).unwrap_or(0);
    let (r, g, b) = (
        (v >> 16 & 0xFF) as f32 / 255.,
        (v >> 8 & 0xFF) as f32 / 255.,
        (v & 0xFF) as f32 / 255.,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max < 0.85 || max == 0. || (max - min) / max < 0.72 {
        return false;
    }
    let d = max - min;
    let mut hue = 60.
        * if max == r {
            ((g - b) / d) % 6.
        } else if max == g {
            (b - r) / d + 2.
        } else {
            (r - g) / d + 4.
        };
    if hue < 0. {
        hue += 360.;
    }
    (hue - 300.).abs() < 10.
}

/// 下一个 fill/stroke 颜色属性的值区间（要求属性名前有空白，防撞
/// markerWidth 等驼峰名）；返回 (值起点, 值终点, 是否 fill)。
fn next_color_attr(s: &str) -> Option<(usize, usize, bool)> {
    let fp = s.find(" fill=\"");
    let sp = s.find(" stroke=\"");
    let (p, is_fill, name_len) = match (fp, sp) {
        (Some(a), Some(b)) => {
            if a <= b {
                (a, true, 7)
            } else {
                (b, false, 9)
            }
        }
        (Some(a), None) => (a, true, 7),
        (None, Some(b)) => (b, false, 9),
        (None, None) => return None,
    };
    let vs = p + name_len;
    let ve = vs + s[vs..].find('"')?;
    Some((vs, ve, is_fill))
}

/// 哨兵色 → 彩色色板：逐属性扫描，近哨兵 fill 按文档序轮换，同一标签里
/// 随后的近哨兵 stroke 配同系描边；跨标签（>）重置配对，孤立近哨兵
/// stroke 用下一档描边兜底。普通颜色原样保留。
fn colorize_svg(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len() + 128);
    let mut rest = svg;
    let mut ix = 0usize;
    let mut pair_ix: Option<usize> = None;
    while let Some((vs, ve, is_fill)) = next_color_attr(rest) {
        let seg = &rest[..vs];
        if seg.contains('>') {
            pair_ix = None;
        }
        out.push_str(seg);
        if near_sentinel(&rest[vs..ve]) {
            if is_fill {
                let i = ix % NODE_FILLS.len();
                out.push_str(NODE_FILLS[i]);
                pair_ix = Some(i);
                ix += 1;
            } else {
                let i = pair_ix.unwrap_or(ix) % NODE_STROKES.len();
                out.push_str(NODE_STROKES[i]);
            }
        } else {
            out.push_str(&rest[vs..ve]);
        }
        rest = &rest[ve..];
    }
    out.push_str(rest);
    out
}

// ---- 后台渲染管线 ----

/// usvg 选项：系统字体库（mermaid SVG 内 <text> 按字体家族解析，与 gpui
/// svg_renderer 同配方）。构建一次，全程共享。
fn usvg_options() -> &'static usvg::Options<'static> {
    static OPTS: LazyLock<usvg::Options<'static>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        usvg::Options {
            fontdb: Arc::new(db),
            ..Default::default()
        }
    });
    &OPTS
}

/// 全管线（后台线程跑）：mermaid 布局 → 缩放改写 → 哨兵上色 →
/// usvg/resvg 栅格化 → BGRA RenderImage。None = 解析/渲染失败。
fn pipeline(
    source: &str,
    theme: &mermaid_rs_renderer::Theme,
    zoom: f32,
    window_scale: f32,
) -> Option<((f32, f32), Arc<RenderImage>)> {
    let options = mermaid_rs_renderer::RenderOptions {
        theme: theme.clone(),
        ..Default::default()
    };
    let svg = mermaid_rs_renderer::render_with_options(source, options).ok()?;
    let natural = svg_natural_size(&svg);
    let svg = svg_rescaled(&svg, natural, zoom);
    let svg = colorize_svg(&svg);

    // 设备栅格缩放 = 显示尺寸 × 窗口 DPI；总像素封顶（降采样换内存）
    let mut s = window_scale.max(0.5);
    let (w0, h0) = (natural.0 * zoom, natural.1 * zoom);
    if w0 * h0 * s * s > MAX_RASTER_PX {
        s *= (MAX_RASTER_PX / (w0 * h0 * s * s)).sqrt();
    }
    let tree = usvg::Tree::from_str(&svg, usvg_options()).ok()?;
    let size = tree.size();
    let w = ((size.width() * s).ceil() as u32).max(1);
    let h = ((size.height() * s).ceil() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(s, s),
        &mut pixmap.as_mut(),
    );

    // resvg 产出 premultiplied RGBA；gpui 位图帧按 BGRA 消费（img.rs SVG
    // 解码路径同款换序），构造 RenderImage 零解码直达绘制
    let mut buf = pixmap.take();
    for px_ in buf.chunks_exact_mut(4) {
        px_.swap(0, 2);
    }
    let buffer =
        image::ImageBuffer::from_raw(w, h, buf).expect("pixmap buffer length matches dims");
    Some((
        natural,
        Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
    ))
}

/// 图体元素：查位图缓存（当前缩放/DPI 档）→ 命中显示；未命中用旧位图按
/// 新尺寸兜着（Zed fallback），都没有显示占位框并 spawn 后台渲染。
#[derive(gpui::IntoElement)]
struct MermaidBody {
    view: Rc<MermaidView>,
    source: Arc<str>,
    /// 渲染期快照（后台管线入参；App 线程构建时取，Send）
    theme: Arc<mermaid_rs_renderer::Theme>,
    /// 缓存键的 DPI 无关部分（源码 + 主题色指纹 + zoom）
    key_base: u64,
    zoom: f32,
}

impl MermaidBody {
    fn spawn_job(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        let handle = window.window_handle();
        let ws = window.scale_factor();
        let bg = cx.background_executor().clone();
        let source = self.source.clone();
        let theme = self.theme.clone();
        let zoom = self.zoom;
        let key = hash2(self.key_base, (ws * 100.).round() as i64);
        let view = self.view.clone();
        cx.spawn(async move |cx| {
            let result = bg
                .spawn(async move { pipeline(&source, &theme, zoom, ws) })
                .await;
            let mut evicted = Vec::new();
            match result {
                Some((natural, image)) => {
                    view.natural.set(Some(natural));
                    *view.last.borrow_mut() = Some(image.clone());
                    evicted = raster_store(key, image);
                }
                None => view.failed.set(true),
            }
            view.in_flight.set(false);
            let _ = handle.update(cx, |_, window, cx| {
                for old in evicted {
                    cx.drop_image(old, None);
                }
                window.refresh();
            });
        })
        .detach();
    }
}

impl RenderOnce for MermaidBody {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let key = hash2(self.key_base, (window.scale_factor() * 100.).round() as i64);
        let cached = {
            let mut cache = RASTER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
            cache.map.get(&key).cloned()
        };
        let shown = cached.clone().or_else(|| self.view.last.borrow().clone());
        if cached.is_some() {
            *self.view.last.borrow_mut() = cached;
        }
        if shown.is_none() && !self.view.in_flight.replace(true) {
            self.spawn_job(window, cx);
        }
        match (self.view.natural.get(), shown) {
            (Some((nw, nh)), Some(image)) => gpui::img(ImageSource::Render(image))
                .w(px(nw * self.zoom))
                .h(px(nh * self.zoom))
                .into_any_element(),
            _ => div()
                .w_full()
                .h(px(PLACEHOLDER_H))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px((active_md_spec().size - 1.).max(10.)))
                        .text_color(gpui::rgb(crate::appearance::theme::theme().text_faint))
                        .child(crate::i18n::tr("file_view.rendering")),
                )
                .into_any_element(),
        }
    }
}

/// 图元素（含 Preview/Code 块头）。None 永不返回（失败在后台任务里标记
/// 后回退源码视图）——签名保 Option 以兼容旧调用方。
pub(crate) fn diagram_element(source: &str, _dark: bool) -> Option<AnyElement> {
    let t = crate::appearance::theme::theme();
    let view_key = hash2(source, ());
    let view = mermaid_view(view_key);
    let zoom = view.zoom.get();
    let showing_code = view.showing_code.get() || view.failed.get();
    let zoomed = (zoom - 1.0).abs() > 1e-3;
    let vid = view_key as usize;
    let spec_size = (active_md_spec().size - 2.).max(10.);

    // 块头：[预览｜源码] + （缩放指示）+ 复制源码
    let header = div()
        .flex()
        .items_center()
        .gap(px(crate::ui::tokens::space::SP2))
        .px(px(crate::ui::tokens::space::SP3))
        .py(px(crate::ui::tokens::space::SP2))
        .child(tab_chip(
            "md-mermaid-tab",
            vid * 2,
            crate::i18n::tr("file_view.preview"),
            !showing_code,
            false,
            view.clone(),
            spec_size,
            t,
        ))
        .child(tab_chip(
            "md-mermaid-tab",
            vid * 2 + 1,
            crate::i18n::tr("file_view.code"),
            showing_code,
            true,
            view.clone(),
            spec_size,
            t,
        ))
        .child(div().flex_1().when(zoomed && !showing_code, |el| {
            el.child(zoom_chip(view_key, view.clone(), t))
        }))
        .child(header_copy(vid, source, t));

    let body: AnyElement = if showing_code {
        super::super::code_block::render_code_block_doc("mermaid", source, t)
    } else {
        MermaidBody {
            key_base: hash2(hash2(view_key, theme_colors_key(t)), zoom.to_bits()),
            source: Arc::from(source),
            theme: Arc::new(theme_for_diagram(t)),
            zoom,
            view: view.clone(),
        }
        .into_any_element()
    };

    let mut frame = div()
        .w_full()
        .my(px(8.))
        .relative()
        .rounded(px(crate::ui::tokens::radius::CARD))
        .border_1()
        .border_color(gpui::rgb(t.border))
        .bg(gpui::rgb(t.bg))
        .overflow_hidden()
        .child(header)
        .child(body);
    if !showing_code {
        frame = frame.child(super::super::hscroll::h_scrollbar_guarded(
            &view.scroll,
            px(0.),
            px(4.),
            gpui::ElementId::named_usize("md-mermaid-bar", vid),
        ));
    }
    Some(frame.into_any_element())
}

/// 块头切换 tab（Zed Preview|Code）：激活态 accent 字色 + hover 底。
fn tab_chip(
    name: &'static str,
    ix: usize,
    label: &'static str,
    active: bool,
    to_code: bool,
    view: Rc<MermaidView>,
    text_size: f32,
    t: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::named_usize(name, ix))
        .cursor_pointer()
        .px(px(crate::ui::tokens::space::SP2 + 2.))
        .py(px(crate::ui::tokens::space::SP1))
        .rounded(px(crate::ui::tokens::radius::INLINE))
        .text_size(px(text_size))
        .text_color(if active {
            gpui::rgb(t.accent)
        } else {
            gpui::rgb(t.text_muted)
        })
        .when(active, |el| el.bg(rgba(rgba_a(t.bg_hover, 0.9))))
        .hover(|s| s.bg(rgba(rgba_a(t.bg_hover, 0.7))))
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            if view.showing_code.get() != to_code {
                view.showing_code.set(to_code);
                window.refresh();
            }
        })
        .child(label)
}

/// 块头复制钮：复制 mermaid 源码（Zed copy button 语义；inline 版，代码
/// 块的 code_copy_button 是 absolute 定位配方，不适配 flex 头）。
fn header_copy(id: usize, code: &str, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let code = code.to_string();
    div()
        .id(gpui::ElementId::named_usize("md-mermaid-copy", id))
        .cursor_pointer()
        .rounded(px(crate::ui::tokens::radius::INLINE))
        .p(px(crate::ui::tokens::space::SP2))
        .hover(|s| s.bg(rgba(rgba_a(t.bg_hover, 0.7))))
        .block_mouse_except_scroll()
        .child(crate::ui::icon(
            "copy",
            crate::ui::tokens::icon::SM,
            t.text_muted,
        ))
        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.clone()));
        })
}

/// 探针（automation snapshot）：（位图缓存条数，位图字节合计）
pub(crate) fn mermaid_probe() -> (usize, usize) {
    let cache = RASTER_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    (
        cache.map.len(),
        cache
            .map
            .iter()
            .map(|(_, v)| v.as_bytes(0).map(|b| b.len()).unwrap_or(0))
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

    // ---- 后台管线（真实渲染，锁行为） ----

    #[test]
    fn pipeline_renders_small_flowchart() {
        let theme = theme_for_diagram(crate::appearance::theme::theme());
        let out = pipeline("flowchart TD\n  A[Start] --> B[End]", &theme, 1.0, 1.0);
        let (natural, image) = out.expect("simple flowchart should render");
        assert!(natural.0 > 10. && natural.1 > 10., "natural {natural:?}");
        assert!(image.size(0).width.0 > 10, "raster dims");
    }

    #[test]
    fn pipeline_colorizes_nodes() {
        // 节点 fill 走哨兵 → 色板；背景/文本不走哨兵
        let theme = theme_for_diagram(crate::appearance::theme::theme());
        let options = mermaid_rs_renderer::RenderOptions {
            theme: theme.clone(),
            ..Default::default()
        };
        let svg =
            mermaid_rs_renderer::render_with_options("flowchart TD\n  A --> B --> C", options)
                .expect("layout");
        let colorized = colorize_svg(&svg);
        for fill in NODE_FILLS.iter().take(3) {
            assert!(colorized.contains(*fill), "should contain {fill}");
        }
        assert!(!colorized.contains(SENT_FILL), "sentinel must be replaced");
    }

    #[test]
    fn pipeline_invalid_syntax_is_none() {
        let theme = theme_for_diagram(crate::appearance::theme::theme());
        assert!(pipeline("this is not mermaid at all {{{", &theme, 1.0, 1.0).is_none());
    }

    // ---- 哨兵上色 ----

    #[test]
    fn colorize_cycles_fill_and_stroke_pairs() {
        let svg = format!(
            "<rect fill=\"{SENT_FILL}\" stroke=\"{SENT_STROKE}\"/><rect fill=\"{SENT_FILL}\" stroke=\"{SENT_STROKE}\"/>"
        );
        let out = colorize_svg(&svg);
        assert!(
            out.contains(NODE_FILLS[0]) && out.contains(NODE_STROKES[0]),
            "{out}"
        );
        assert!(
            out.contains(NODE_FILLS[1]) && out.contains(NODE_STROKES[1]),
            "{out}"
        );
        assert!(!out.contains("FE01FE") && !out.contains("FE02FE"), "{out}");
    }

    #[test]
    fn colorize_near_sentinel_derived_variants() {
        // 渲染器 adjust_color 派生（子图头/体）也算哨兵
        let svg = "<rect fill=\"#FA01FA\"/><rect fill=\"#6C9FE0\"/>";
        let out = colorize_svg(svg);
        assert!(out.contains(NODE_FILLS[0]), "{out}");
        assert!(out.contains("#6C9FE0"), "普通颜色必须原样保留 {out}");
    }

    #[test]
    fn colorize_resets_pair_across_tags() {
        // 跨标签（>）后孤立 stroke 不再沿用上一个 fill 的索引
        let svg = format!("<rect fill=\"{SENT_FILL}\"/><g><path stroke=\"{SENT_STROKE}\"/>");
        let out = colorize_svg(&svg);
        assert!(out.contains(NODE_FILLS[0]), "{out}");
        // 孤立 stroke 兑底用下一档（ix 已被前面的 fill 推进）
        assert!(out.contains(NODE_STROKES[1]), "孤立 stroke 兜底轮换 {out}");
    }

    // ---- SVG 尺寸解析 / 缩放改写 ----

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
        let a = mermaid_view(0xfeee);
        let b = mermaid_view(0xfeee);
        assert!(Rc::ptr_eq(&a, &b), "同键应拿到同一视图态");
        assert_eq!(a.zoom.get(), 1.0, "初始自然尺寸");
        assert!(!a.showing_code.get(), "初始图视图");
        a.zoom.set(1.3);
        a.showing_code.set(true);
        assert_eq!(mermaid_view(0xfeee).zoom.get(), 1.3);
        assert!(mermaid_view(0xfeee).showing_code.get());
        a.zoom.set(1.0);
        a.showing_code.set(false);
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
