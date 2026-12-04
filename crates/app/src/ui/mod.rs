//! UI primitives shared across all components (pi-web's icon-level layer:
//! ThinkingIcon / ThemeIcon / spinner etc. + the app-wide TextInput).

pub mod button;
pub mod composer_input;
/// §5.13 分隔线统一实现（两处可拖拽分隔线共用）
pub mod divider;
pub mod dropdown;
/// 页面级组件库（页面只从这里取控件；见 kit/mod.rs 头注释）
pub(crate) mod kit;
pub mod list_handle;
/// 全 app 统一菜单原语（卡座/菜单条/分隔线/浮层收口；090 自 psp_overlays 上移）
pub mod menu;
pub mod overlay;
pub mod popup;
pub mod psp_scrollbar;
pub mod text_input;
pub mod tokens;
pub mod tooltip;
pub mod vlist;

pub use button::{BtnSize, BtnVariant, button, button_base};
pub use composer_input::ComposerInput;
pub use dropdown::{DropdownState, dropdown};
pub use text_input::TextInput;
pub use tooltip::WithTip;
pub use vlist::{VListHeight, vlist};

use gpui::{Animation, AnimationExt, SharedString, Styled, prelude::*};

/// 滚动轴锁定（Zed gpui `restrict_scroll_to_axis()` 的 0.2.2 补齐）。
///
/// gpui 0.2.2 div 的滚轮监听带「轴回退」：纵向滚动容器收到纯横向增量时
/// 会把 delta.x 写进纵向偏移（横向滚轮 = 向下翻页），横向滚动容器反向
/// 同理（纵向滚轮 = 横向平移）。`Style` 自 0.2.x 起有 `restrict_scroll_to_axis`
/// 字段但 Styled 未暴露流式方法（0.3+ 才有），这里直写 base_style 补齐：
/// 单轴滚动容器各自锁轴——纵向容器吃到横向滚轮不再翻页，横向代码块
/// 吃到纵向滚轮穿透给外层列表（Zed crates/markdown 代码块同款）。
pub trait ScrollAxisExt: gpui::InteractiveElement {
    fn restrict_scroll_to_axis(mut self) -> Self {
        self.interactivity().base_style.restrict_scroll_to_axis = Some(true);
        self
    }
}
impl<E: gpui::InteractiveElement> ScrollAxisExt for E {}

/// Embedded-SVG icon (`crates/app/assets/icons/{name}.svg`).
pub fn icon(name: &'static str, size: f32, color: u32) -> gpui::AnyElement {
    gpui::svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .text_color(gpui::rgb(color))
        .size(gpui::px(size))
        .into_any_element()
}

/// icon at RGBA（`0xRRGGBBAA`，alpha 生效）：超大水印等纯装饰用法。
pub fn icon_alpha(name: &'static str, size: f32, rgba: u32) -> gpui::AnyElement {
    gpui::svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .text_color(gpui::rgba(rgba))
        .size(gpui::px(size))
        .into_any_element()
}

/// 完整资产路径版 icon（`icons/file_icons/rust.svg`）：Zed 文件图标主题
/// 表里存的就是这种路径，直取不再拼前缀。
pub fn icon_path(path: &'static str, size: f32, color: u32) -> gpui::AnyElement {
    gpui::svg()
        .path(SharedString::from(path))
        .text_color(gpui::rgb(color))
        .size(gpui::px(size))
        .into_any_element()
}

/// provider id → sprite 符号名（pi-web `ProviderIcon.tsx` 的映射表）。
/// 不在表内的 provider 走首字母方块兜底（与 pi-web 相同）。
fn provider_symbol(id: &str) -> Option<&'static str> {
    Some(match id {
        "anthropic" => "anthropic",
        "openai" | "openai-codex" => "openai",
        "google" | "google-vertex" => "google",
        "ant-ling" => "antgroup",
        "deepseek" => "deepseek",
        "groq" => "groq",
        "mistral" => "mistral",
        "moonshotai" | "moonshotai-cn" | "moonshot" => "moonshot",
        "minimax" | "minimax-cn" => "minimax",
        "fireworks" => "fireworks",
        "huggingface" => "huggingface",
        "cerebras" => "cerebras",
        "openrouter" => "openrouter",
        "xai" | "grok" => "xai",
        "cloudflare-ai-gateway" | "cloudflare-workers-ai" => "cloudflare",
        "vercel-ai-gateway" => "vercel",
        "github-copilot" => "githubcopilot",
        "amazon-bedrock" => "aws",
        "azure-openai-responses" => "azure",
        "kimi-coding" => "kimi",
        "nvidia" => "nvidia",
        "opencode" | "opencode-go" => "opencode",
        "qwen" => "qwen",
        "xiaomi" | "xiaomi-token-plan-ams" | "xiaomi-token-plan-cn" | "xiaomi-token-plan-sgp" => {
            "xiaomimimo"
        }
        "zai" | "zai-coding-cn" => "zai",
        "zhipu" => "zhipu",
        "cohere" => "cohere",
        "perplexity" => "perplexity",
        "together" => "together",
        _ => return None,
    })
}

/// provider id → 显示名（042 上列表/下列表/inputpanel 组头；ModelInfo 只有
/// id，显示名静态表与图标表同处维护、同款兜底——表外回落 id 原样）。
pub fn provider_display_name(id: &str) -> &str {
    match id {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        "openai-codex" => "ChatGPT",
        "google" => "Google",
        "google-vertex" => "Google Vertex",
        "deepseek" => "DeepSeek",
        "openrouter" => "OpenRouter",
        "groq" => "Groq",
        "mistral" => "Mistral",
        "xai" | "grok" => "xAI",
        "moonshotai" | "moonshot" => "Moonshot",
        "moonshotai-cn" => "Moonshot CN",
        "minimax" => "MiniMax",
        "minimax-cn" => "MiniMax CN",
        "kimi-coding" => "Kimi",
        "zai" => "Z.AI",
        "zai-coding-cn" => "Z.AI Coding CN",
        "zhipu" => "Zhipu",
        "qwen" => "Qwen",
        "github-copilot" => "GitHub Copilot",
        "amazon-bedrock" => "Amazon Bedrock",
        "azure-openai-responses" => "Azure OpenAI",
        "vercel-ai-gateway" => "Vercel",
        "cloudflare-ai-gateway" | "cloudflare-workers-ai" => "Cloudflare",
        "cerebras" => "Cerebras",
        "fireworks" => "Fireworks",
        "huggingface" => "Hugging Face",
        "nvidia" | "nvidia-nim" => "NVIDIA",
        "together" => "Together",
        "perplexity" => "Perplexity",
        "cohere" => "Cohere",
        "opencode" => "OpenCode",
        "opencode-go" => "OpenCode Go",
        "ant-ling" => "Ant Ling",
        "xiaomi" => "Xiaomi",
        "meta" => "Meta",
        "typesafe" => "TypeSafe",
        "baseten" => "Baseten",
        _ => id,
    }
}

/// Provider logo（设置-模型页侧栏等处）：已知 provider 渲染对应
/// `icons/provider/*.svg`（gpui 按 alpha 着色，logo 一律单色 tint），
/// 未知 provider 用首字母圆角方块兜底——pi-web `ProviderIcon` 同款。
pub fn provider_icon(id: &str, size: f32, color: u32) -> gpui::AnyElement {
    if let Some(symbol) = provider_symbol(id) {
        return gpui::svg()
            .path(SharedString::from(format!("icons/provider/{symbol}.svg")))
            .text_color(gpui::rgb(color))
            .size(gpui::px(size))
            .flex_shrink_0()
            .into_any_element();
    }
    // 兜底：按 -/_ 切分取前两段首字母（"freeflow" → FF，"amazon-bedrock" → AB）
    let label: String = id
        .split(['-', '_'])
        .filter(|p| !p.is_empty())
        .take(2)
        .filter_map(|p| p.chars().next())
        .flat_map(|c| c.to_uppercase())
        .collect();
    let label = if label.is_empty() {
        "?".to_string()
    } else {
        label
    };
    let t = crate::appearance::theme::theme();
    gpui::div()
        .w(gpui::px(size))
        .h(gpui::px(size))
        .flex_shrink_0()
        .rounded(gpui::px(4.))
        .border_1()
        .border_color(gpui::rgb(t.border))
        .flex()
        .items_center()
        .justify_center()
        .text_size(gpui::px((size * 0.42).max(8.)))
        .text_color(gpui::rgb(color))
        .child(SharedString::from(label))
        .into_any_element()
}

/// icon hover 动效（v55 统一规格）：悬停上抬 1px + 放大 6%，120ms。
/// 仅用于**可交互图标按钮**；静态/状态图标用 icon()。
///
/// 实现（v55.3 定案）：gpui 的 `.hover()` refinement 只影响 paint 样式，
/// 布局属性（mt/w/h）写进去不会重排版（v55.1）、构造期样式切不走（v55.2
/// 未提交即弃）——形变必须自定义 Element：prepaint 建 hitbox 并挂 mouse
/// move 监听（悬停变化时 notify 本视图，与 gpui 自身 hover 同机制），
/// paint 期按 `hitbox.is_hovered` 选 `Transformation`（translate ∘ scale，
/// paint 期矩阵）。零状态，每帧自校正。
pub fn icon_hover(name: &'static str, size: f32, color: u32) -> gpui::AnyElement {
    icon_hover_hc(name, size, color, None)
}

/// 带 hover 变色的 icon_hover：悬停时图标色切 `hover_color`（None = 恒色）。
/// titlebar 关闭钮（红底白 ×，v54 语义）用；普通可交互图标钮走 [`icon_hover`]。
pub fn icon_hover_hc(
    name: &'static str,
    size: f32,
    color: u32,
    hover_color: Option<u32>,
) -> gpui::AnyElement {
    HoverIcon {
        path: SharedString::from(format!("icons/{name}.svg")),
        size,
        color,
        hover_color,
        id: SharedString::from(format!("ih-{name}-{size}")),
    }
    .into_any()
}

struct HoverIcon {
    path: SharedString,
    size: f32,
    color: u32,
    hover_color: Option<u32>,
    id: SharedString,
}

impl gpui::IntoElement for HoverIcon {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for HoverIcon {
    type RequestLayoutState = gpui::LayoutId;
    type PrepaintState = Option<gpui::Hitbox>;

    fn id(&self) -> Option<gpui::ElementId> {
        Some(gpui::ElementId::Name(self.id.clone().into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        // 绘制尺寸 = 布局尺寸 = 名义档位（§3 图标五档）：paint_svg 铺满
        // bounds，曾写 size+2 使 icon_hover 比同名 icon() 大 2px——控制栏
        // 小图标档（16）被画成 18 与大档混淆，图标大小纪律失真，已拔除
        style.size = gpui::Size {
            width: gpui::px(self.size).into(),
            height: gpui::px(self.size).into(),
        };
        let layout_id = window.request_layout(style, None, _cx);
        (layout_id, layout_id)
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let _ = request_layout;
        // hitbox 必须在 prepaint 建（insert_hitbox debug_assert_prepaint）；
        // 悬停监听在 paint 期经 PrepaintState 注册（on_mouse_event 只允许
        // paint 期调用）
        Some(window.insert_hitbox(bounds, gpui::HitboxBehavior::default()))
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) {
        let _ = request_layout;
        let hovered = prepaint.as_ref().is_some_and(|h| h.is_hovered(window));
        // 无条件挂 mousemove 监听（paint 期注册）：悬停中标脏保持续渲染，
        // 离开悬停的那次 move 也经它触发重绘（refresh 幂等合帧，开销即
        // gpui 自身 hover 样式的同款成本）
        if let Some(hitbox) = prepaint.as_ref() {
            let probe = hitbox.clone();
            window.on_mouse_event(move |_: &gpui::MouseMoveEvent, phase, window, _cx| {
                if phase == gpui::DispatchPhase::Capture && probe.is_hovered(window) {
                    window.refresh();
                }
            });
        }
        // 与 Svg::Transformation::into_matrix 同式的矩阵：绕中心 scale，再平移
        let sf = window.scale_factor();
        let c = bounds.center();
        let cx = c.x.to_f64() as f32 * sf;
        let cy = c.y.to_f64() as f32 * sf;
        let (sx, sy) = if hovered { (1.06, 1.06) } else { (1.0, 1.0) };
        let lift = if hovered { -1.0 * sf } else { 0.0 };
        let mut matrix = gpui::TransformationMatrix::unit();
        // 与 Svg Transformation::into_matrix 同式：move origin → scale →
        // move back，再叠加整体上移 lift
        matrix = matrix.translate(gpui::point(
            gpui::ScaledPixels::from(cx + lift),
            gpui::ScaledPixels::from(cy),
        ));
        matrix = matrix.scale(gpui::size(sx, sy));
        matrix = matrix.translate(gpui::point(
            gpui::ScaledPixels::from(-cx),
            gpui::ScaledPixels::from(-cy),
        ));
        let _ = window.paint_svg(
            bounds,
            self.path.clone(),
            matrix,
            // 悬停变色（icon_hover_hc）：与 lift/scale 同一 hitbox 判定，
            // 离开悬停自动回 base 色
            gpui::rgb(if hovered {
                self.hover_color.unwrap_or(self.color)
            } else {
                self.color
            })
            .into(),
            _cx,
        );
    }
}

/// 透明测量元素：prepaint 把子元素布局高度写入 slot。读数天然滞后一帧
/// （本帧 build 时读到的是上一帧 prepaint 写入值），只适合弱实时场景，
/// 如导航刻度条按 composer 高度做垂直偏移（033）。
pub fn measure_height(
    id: impl Into<gpui::ElementId>,
    slot: &std::rc::Rc<std::cell::Cell<f32>>,
    child: impl gpui::IntoElement,
) -> MeasureHeight {
    MeasureHeight {
        id: id.into(),
        slot: slot.clone(),
        child: child.into_any_element(),
    }
}

pub struct MeasureHeight {
    id: gpui::ElementId,
    slot: std::rc::Rc<std::cell::Cell<f32>>,
    child: gpui::AnyElement,
}

impl gpui::IntoElement for MeasureHeight {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for MeasureHeight {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, ()) {
        // 布局完全委托子元素（透明包装），本元素的尺寸即子元素尺寸
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request: &mut (),
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.slot.set(bounds.size.height.to_f64() as f32);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request: &mut (),
        _prepaint: &mut (),
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        self.child.paint(window, cx);
    }
}

/// 3×3 点阵工作指示：一个亮点顺时针沿方形边缘转圈（头后两步渐弱尾迹），
/// 其余点常暗，1.5s 一圈。纯 div 构建，无 SVG 资产。
pub fn working_dots(color: gpui::Rgba) -> gpui::AnyElement {
    gpui::div()
        .flex()
        .flex_wrap()
        .w(gpui::px(13.)) // 3×(3px 点+2px 缝)−2px = 每行恰好 3 点换行
        .gap(gpui::px(2.))
        .with_animation(
            "working-dots",
            Animation::new(std::time::Duration::from_millis(1500))
                .repeat()
                .with_fps(15.),
            move |el, delta| {
                let mut el = el;
                // 3×3 行主序里除中心(4)外的 8 点，顺时针边缘序
                const EDGE: [usize; 8] = [0, 1, 2, 5, 8, 7, 6, 3];
                let head = (delta * 8.0) as usize % 8;
                for i in 0..9usize {
                    let alpha = match EDGE.iter().position(|&e| e == i) {
                        Some(pos) => match (head + 8 - pos) % 8 {
                            0 => 1.0,
                            1 => 0.45,
                            2 => 0.2,
                            _ => 0.15,
                        },
                        None => 0.15, // 中心点常暗
                    };
                    el = el.child(
                        gpui::div()
                            .size(gpui::px(3.))
                            .rounded(gpui::px(0.5))
                            .bg(color)
                            .opacity(alpha),
                    );
                }
                el
            },
        )
        .into_any_element()
}

/// Rotating arc spinner (pi-web RunningSessionIndicator: the loader SVG
/// spun 360°/0.9s, SMIL parity via with_animation).
pub fn spinner(size: f32, color: u32) -> gpui::AnyElement {
    gpui::svg()
        .path(SharedString::from("icons/loader.svg"))
        .text_color(gpui::rgb(color))
        .size(gpui::px(size))
        .with_animation(
            "spin",
            Animation::new(std::time::Duration::from_millis(900))
                .repeat()
                .with_fps(24.),
            |el, delta| {
                el.with_transformation(gpui::Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// 8 针荆棘圈 spinner（ZCode 同款星芒）：spark.svg 8 根放射短针统一
/// 透明度，整体旋转。会话列表运行态用；弧线 spinner（`spinner`）仍服务
/// 其余 15+ 处调用点。
///
/// ## 唯一旋钮 [`SPARK_FPS`]，其余自动推导
///
/// 转速锚**真机验证过的速度档** 200°/s（1800ms/圈；ZCode 参考实现是
/// 360°/s——`TaskListItem.tsx:596`，浏览器合成线程原生刷新率连续扫过，
/// 同速在 16fps 离散采样下实测「反而更快」：步幅 22.5° 读作秒针跳动，
/// 故离散采样不能照抄连续渲染的速度锚，见 `SPARK_SPEED_RATIO`）；
/// 时长 = 360 / 转速 自动得出，换档只改 `SPARK_FPS` 一个常量。
///
/// 三个感受三个旋钮，各管各的（`delta` 取墙钟，速度与帧率解耦）：
/// - **快慢感** = 转速（锚死，不动）
/// - **顿挫感** = 帧间隔是否锁相刷新栅格（DWM 按 vsync 合成，144Hz 格
///   6.944ms）：只允许 144 的整数因子档位——24(6格)/18(8格)/16(9格)/
///   12(12格)；非整除档（30、60、1600ms/30 那次）相位每帧漂移，确定性
///   pulldown 节奏（如 30fps = 34.7ms×4+27.8ms 循环），真机读作周期性打嗝
/// - **跳格感** = 步幅角 = 转速 ÷ 帧率：16fps 为 22.5°/步（钟表棘轮感，
///   超 10° 即明显跳格）、18fps 20°、24fps 15°、48fps 7.5°、72fps 5°；
///   8 针 45° 对称下视觉步数 = 步幅角内可辨姿态数，锐利无模糊 sprite
///   没有电影 180° 快门的帧间桥接，融合阈值远高于 24fps 全屏闪烁
///
/// 历史教训（2026-11-10，全是真机观感反馈，别凭公式改回去）：最初
/// 900ms/24fps「飞快跳格」根因有二——400°/s 对 45° 对称 ⇒ 视觉周期
/// 112.5ms 读作每秒 8.9 格 + 每帧 16.67° 跳格；后调 2400ms「有点慢」→
/// 1800ms/24fps「不快不慢」；1600ms/30fps 按量化节拍理论推的，真机更顿
/// 当场回退（30fps 非 144 因子）。现改锚 ZCode 转速重试帧率档。
pub fn spark_spinner(size: f32, color: u32) -> gpui::AnyElement {
    let duration_ms = 360. / (SPARK_BASE_DEG_PER_SEC * SPARK_SPEED_RATIO) * 1000.;
    gpui::svg()
        .path(SharedString::from("icons/spark.svg"))
        .text_color(gpui::rgb(color))
        .size(gpui::px(size))
        .with_animation(
            "spark-spin",
            Animation::new(std::time::Duration::from_millis(duration_ms as u64))
                .repeat()
                .with_fps(SPARK_FPS),
            |el, delta| {
                el.with_transformation(gpui::Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// ZCode 基准转速：360°/s（1s/圈，Tailwind `animate-spin` 默认，无覆盖）。
const SPARK_BASE_DEG_PER_SEC: f32 = 360.;

/// **速度倍率旋钮**（第二个独立旋钮）：相对 ZCode 基准的快慢倍数。
/// 1.0 = 与 ZCode 同速；0.5 = 放慢一倍（2000ms/圈）。时长自动推导。
const SPARK_SPEED_RATIO: f32 = 0.5;

/// **唯一调参旋钮**：spinner 主动申请重绘的帧率。时长由基准转速推导，
/// 不要另改 duration。必须取 144 的整数因子（24/18/16/12…）才锁相，
/// 步幅角 = 360/本值 度。
const SPARK_FPS: f32 = 16.;
