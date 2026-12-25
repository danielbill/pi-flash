//! accent 上色（Zed postprocess/accent_colors.rs + class_diagram/mindmap/
//! sequence_diagram 子模块拍平）+ util（text_color_for_background）。
//!
//! mermaid 没有「每节点一色」的机制：按节点出现顺序给 `<g class="node">` /
//! `<text>` 打 `pf-accent-N` 类，节点标签按位置归节点（`NodeTracker`），
//! `inject_css` 再注入对应 fill/stroke 规则。

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use super::{MermaidTheme, Rgb, XmlResult};

// ---- accent_colors：按出现顺序给节点打 pf-accent-N 类 ----
//
// mermaid 基本没有给单个节点上色的机制（少数图型支持 `:::my-css-class`，多数不
// 支持）。这里只注入类名，inject_css 再为这些类注入 CSS 规则。
// Zed 的三个子模块（class_diagram / mindmap / sequence_diagram）已拍平，以分节注释分隔。

struct NodeRect {
    cx: f64,
    cy: f64,
    half_height: f64,
    accent_idx: usize,
}

#[derive(Default)]
struct NodeTracker {
    rects: Vec<NodeRect>,
    building: Option<NodeRect>,
}

impl NodeTracker {
    fn start_node(&mut self, cx: f64, cy: f64, half_height: f64, accent_idx: usize) {
        self.building = Some(NodeRect {
            cx,
            cy,
            half_height,
            accent_idx,
        });
    }

    fn maybe_finish_node(&mut self) {
        if let Some(rect) = self.building.take() {
            self.rects.push(rect);
        }
    }

    fn update_half_height(&mut self, e: &BytesStart<'_>) {
        if let Some(node) = &mut self.building
            && let Some(hh) = parse_path_half_height(e)
            && hh > node.half_height
        {
            node.half_height = hh;
        }
    }

    fn lookup_accent(&self, e: &BytesStart<'_>) -> Option<usize> {
        lookup_position_accent(&self.rects, e)
    }
}

fn parse_translate(e: &BytesStart<'_>) -> Option<(f64, f64)> {
    let attr = e.try_get_attribute("transform").ok()??;
    let val = attr.normalized_value(XmlVersion::Implicit1_0).ok()?;
    let inner = val.strip_prefix("translate(")?.strip_suffix(')')?;
    let (x_str, y_str) = inner.split_once(',')?;
    Some((x_str.trim().parse().ok()?, y_str.trim().parse().ok()?))
}

fn parse_path_half_height(e: &BytesStart<'_>) -> Option<f64> {
    let attr = e.try_get_attribute("d").ok()??;
    let d = attr.normalized_value(XmlVersion::Implicit1_0).ok()?;
    let rest = d.strip_prefix('M')?.trim_start();
    // 路径数据以 `M x,y ...` 开头；y 坐标是第二个 空白/逗号 分隔的 token。
    let y: f64 = rest
        .split([' ', ','])
        .filter(|token| !token.is_empty())
        .nth(1)?
        .parse()
        .ok()?;
    Some(y.abs())
}

// 下面两个数组本质上是 `format!("pf-accent-{i}")` 的免分配版本。
const ACCENT_CLASSES: [&str; 8] = [
    "pf-accent-0",
    "pf-accent-1",
    "pf-accent-2",
    "pf-accent-3",
    "pf-accent-4",
    "pf-accent-5",
    "pf-accent-6",
    "pf-accent-7",
];

const CHART_COLOR_CLASSES: [&str; 8] = [
    "pf-chart-0",
    "pf-chart-1",
    "pf-chart-2",
    "pf-chart-3",
    "pf-chart-4",
    "pf-chart-5",
    "pf-chart-6",
    "pf-chart-7",
];

fn accent_class_name(index: usize) -> &'static str {
    ACCENT_CLASSES[index % ACCENT_CLASSES.len()]
}

fn chart_color_class_name(index: usize) -> &'static str {
    CHART_COLOR_CLASSES[index % CHART_COLOR_CLASSES.len()]
}

/// 包装 [`add_class`]，保留原事件的 `Start`/`Empty` 变体。
fn add_to_event<'a>(
    ev: &Event<'_>,
    e: &BytesStart<'_>,
    cl: &str,
) -> Result<Event<'a>, quick_xml::Error> {
    let new_elem = add_class(e, cl)?;
    Ok(match ev {
        Event::Start(_) => Event::Start(new_elem),
        _ => Event::Empty(new_elem),
    })
}

/// 给元素加一个 CSS 类，保留已有类。
fn add_class<'a>(
    e: &BytesStart<'_>,
    class_to_add: &str,
) -> Result<BytesStart<'a>, quick_xml::Error> {
    let name = e.name();
    let tag =
        std::str::from_utf8(name.as_ref()).map_err(|e| quick_xml::Error::Encoding(e.into()))?;
    let mut new_elem = BytesStart::new(tag.to_owned());
    let mut class_found = false;
    for attr in e.attributes() {
        let attr = attr?;
        if attr.key.local_name().as_ref() == b"class" {
            let existing = attr.normalized_value(XmlVersion::Implicit1_0)?;
            let new_class = format!("{existing} {class_to_add}");
            new_elem.push_attribute(("class", new_class.as_str()));
            class_found = true;
        } else {
            new_elem.push_attribute(attr);
        }
    }
    if !class_found {
        new_elem.push_attribute(("class", class_to_add));
    }
    Ok(new_elem)
}

#[derive(Debug, Clone, Copy)]
struct AccentStackEntry {
    /// 嵌套 text 继承的 accent，即使该组没有布局几何也继承。
    accent_idx: Option<usize>,
    /// 该组是否调过 `NodeTracker::start_node`、稍后必须 finish。
    tracks_node: bool,
}

impl AccentStackEntry {
    fn none() -> Self {
        Self {
            accent_idx: None,
            tracks_node: false,
        }
    }

    fn accent(accent_idx: usize, tracks_node: bool) -> Self {
        Self {
            accent_idx: Some(accent_idx),
            tracks_node,
        }
    }

    fn tracks_node(self) -> bool {
        self.tracks_node
    }

    fn accent_idx(self) -> Option<usize> {
        self.accent_idx
    }
}

fn current_stack_accent(stack: &[AccentStackEntry]) -> Option<usize> {
    stack.iter().rev().find_map(|entry| entry.accent_idx())
}

// merman 的 fallback 覆盖组有意保留 `node`、`section-*` 等源类，好让宿主 CSS 能给
// fallback 文本上色；但它们不是布局节点，accent 追踪不能把它们算成新节点。
fn is_foreign_object_fallback_group(e: &BytesStart<'_>) -> Result<bool, quick_xml::Error> {
    Ok(e.try_get_attribute("data-merman-foreignobject")?
        .is_some_and(|attr| attr.value.as_ref() == b"fallback"))
}

fn lookup_position_accent(node_rects: &[NodeRect], e: &BytesStart<'_>) -> Option<usize> {
    let parse_attr = |name: &str| -> Option<f64> {
        e.try_get_attribute(name)
            .ok()??
            .normalized_value(XmlVersion::Implicit1_0)
            .ok()?
            .parse()
            .ok()
    };
    let x: f64 = parse_attr("x")?;
    let y: f64 = parse_attr("y")?;

    node_rects.iter().find_map(|rect| {
        let in_y = (y - rect.cy).abs() <= rect.half_height + 5.0;
        let in_x = (x - rect.cx).abs() <= rect.half_height * 2.0;
        (in_x && in_y).then_some(rect.accent_idx)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagramType {
    Flowchart,
    Mindmap,
    ClassDiagram,
    StateDiagram,
    SequenceDiagram,
    Unhandled,
}

fn detect_diagram_type(e: &BytesStart<'_>) -> DiagramType {
    let class = match e
        .try_get_attribute("class")
        .ok()
        .flatten()
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok())
    {
        Some(c) => c,
        None => return DiagramType::SequenceDiagram,
    };

    for token in class.split_whitespace() {
        match token {
            "flowchart" => return DiagramType::Flowchart,
            "mindmap" => return DiagramType::Mindmap,
            "classDiagram" => return DiagramType::ClassDiagram,
            "statediagram" => return DiagramType::StateDiagram,
            "journey" => return DiagramType::Unhandled,
            _ => {}
        }
    }

    DiagramType::SequenceDiagram
}

/// 不同图型算 accent 需要不同状态。
enum Handler {
    /// 尚未识别图型。
    Pending,
    /// 图型不需要注入类。
    Passthrough,
    Flowchart(ClassDiagramAccents),
    Mindmap(MindmapAccents),
    ClassDiagram(ClassDiagramAccents),
    StateDiagram(ClassDiagramAccents),
    Sequence(SequenceDiagramAccents),
}

struct AccentColors<'theme, I> {
    inner: I,
    theme: &'theme MermaidTheme,
    handler: Handler,
    in_legend: bool,
    legend_color_idx: usize,
    in_plot: bool,
    plot_depth: usize,
    plot_path_done: bool,
    pie_color_idx: usize,
    quadrant_point_idx: usize,
}

impl<'a, 'theme, I: Iterator<Item = XmlResult<'a>>> AccentColors<'theme, I> {
    fn process_chart_colors(&mut self, event: Event<'a>) -> Result<Event<'a>, quick_xml::Error> {
        match &event {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"g" => {
                let is_start = matches!(event, Event::Start(_));
                // 只有真正的开标签才增加嵌套深度。自闭合 `<g/>` 没有匹配的 `</g>`，
                // 若计数会让 `plot_depth` 永久虚高、`in_plot` 卡住。
                if self.in_plot && is_start {
                    self.plot_depth += 1;
                }
                if let Some(class_attr) = e.try_get_attribute("class")? {
                    let class = class_attr.normalized_value(XmlVersion::Implicit1_0)?;
                    if class.as_ref() == "plot" {
                        if is_start && !self.in_plot {
                            self.in_plot = true;
                            self.plot_depth = 1;
                            self.plot_path_done = false;
                        }
                    } else if class.as_ref() == "legend" {
                        self.in_legend = true;
                    } else if class.as_ref() == "data-point" {
                        let accent_count = self.theme.accent_colors.len();
                        if accent_count > 0 {
                            let idx = self.quadrant_point_idx % accent_count;
                            self.quadrant_point_idx += 1;
                            return add_to_event(&event, e, &accent_class_name(idx));
                        }
                    }
                }
                Ok(event)
            }

            Event::End(e) if e.name().as_ref() == b"g" => {
                if self.in_plot {
                    self.plot_depth = self.plot_depth.saturating_sub(1);
                    if self.plot_depth == 0 {
                        self.in_plot = false;
                    }
                }
                Ok(event)
            }

            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"rect" => {
                if self.in_legend && self.legend_color_idx < 8 {
                    let class = chart_color_class_name(self.legend_color_idx);
                    self.legend_color_idx += 1;
                    self.in_legend = false;
                    add_to_event(&event, e, &class)
                } else if self.in_plot {
                    add_to_event(&event, e, &chart_color_class_name(0))
                } else {
                    Ok(event)
                }
            }

            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"path" => {
                let class_val = e
                    .try_get_attribute("class")?
                    .map(|a| a.normalized_value(XmlVersion::Implicit1_0))
                    .transpose()?;

                if class_val.as_deref() == Some("pieCircle") {
                    let class = chart_color_class_name(self.pie_color_idx % 8);
                    self.pie_color_idx += 1;
                    add_to_event(&event, e, &class)
                } else if self.in_plot
                    && !self.plot_path_done
                    && e.try_get_attribute("stroke")?.is_some()
                {
                    self.plot_path_done = true;
                    add_to_event(&event, e, &chart_color_class_name(1))
                } else {
                    Ok(event)
                }
            }

            _ => Ok(event),
        }
    }
}

impl<'a, 'theme, I: Iterator<Item = XmlResult<'a>>> Iterator for AccentColors<'theme, I> {
    type Item = XmlResult<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let event = match self.inner.next()? {
            Ok(ev) => ev,
            Err(e) => return Some(Err(e)),
        };

        if matches!(self.handler, Handler::Pending) {
            if let Event::Start(e) | Event::Empty(e) = &event {
                if e.name().as_ref() == b"svg" {
                    let diagram_type = detect_diagram_type(e);
                    let count = self.theme.accent_colors.len();
                    self.handler = match diagram_type {
                        DiagramType::Flowchart => {
                            Handler::Flowchart(ClassDiagramAccents::new(count))
                        }
                        DiagramType::Mindmap => Handler::Mindmap(MindmapAccents::new()),
                        DiagramType::ClassDiagram => {
                            Handler::ClassDiagram(ClassDiagramAccents::new(count))
                        }
                        DiagramType::StateDiagram => {
                            Handler::StateDiagram(ClassDiagramAccents::new(count))
                        }
                        DiagramType::SequenceDiagram => {
                            Handler::Sequence(SequenceDiagramAccents::new(count))
                        }
                        DiagramType::Unhandled => Handler::Passthrough,
                    };
                }
            }
        }

        let event = match &mut self.handler {
            Handler::Flowchart(h) | Handler::ClassDiagram(h) | Handler::StateDiagram(h) => {
                h.process_event(event)
            }
            Handler::Mindmap(h) => h.process_event(event),
            Handler::Sequence(h) => h.process_event(event),
            Handler::Passthrough | Handler::Pending => Ok(event),
        };

        Some(match event {
            Ok(event) => self.process_chart_colors(event),
            err => err,
        })
    }
}

pub(super) fn process<'a>(
    events: impl Iterator<Item = XmlResult<'a>>,
    theme: &MermaidTheme,
) -> impl Iterator<Item = XmlResult<'a>> {
    AccentColors {
        inner: events,
        theme,
        handler: Handler::Pending,
        in_legend: false,
        legend_color_idx: 0,
        in_plot: false,
        plot_depth: 0,
        plot_path_done: false,
        pie_color_idx: 0,
        quadrant_point_idx: 0,
    }
}

// -- accent_colors / class_diagram（同时服务 flowchart / statediagram） --

struct ClassDiagramAccents {
    accent_count: usize,
    accent_g_stack: Vec<AccentStackEntry>,
    node_counter: usize,
    nodes: NodeTracker,
    current_text_accent: Option<usize>,
}

impl ClassDiagramAccents {
    fn new(accent_count: usize) -> Self {
        Self {
            accent_count,
            accent_g_stack: Vec::new(),
            node_counter: 0,
            nodes: NodeTracker::default(),
            current_text_accent: None,
        }
    }

    fn process_event<'a>(&mut self, event: Event<'a>) -> Result<Event<'a>, quick_xml::Error> {
        if self.accent_count == 0 {
            return Ok(event);
        }

        match &event {
            Event::Start(e) if e.name().as_ref() == b"g" => {
                if is_foreign_object_fallback_group(e)? {
                    self.accent_g_stack.push(AccentStackEntry::none());
                    return Ok(event);
                }

                let is_node = if let Some(class_attr) = e.try_get_attribute("class")? {
                    let class = class_attr.normalized_value(XmlVersion::Implicit1_0)?;
                    class
                        .split_whitespace()
                        .any(|token| token == "node" || token == "stateGroup")
                } else {
                    false
                };

                if is_node {
                    let accent_idx = self.node_counter % self.accent_count;
                    self.node_counter += 1;

                    let tracks_node = if let Some((cx, cy)) = parse_translate(e) {
                        self.nodes.start_node(cx, cy, 30.0, accent_idx);
                        true
                    } else {
                        false
                    };

                    self.accent_g_stack
                        .push(AccentStackEntry::accent(accent_idx, tracks_node));
                    let new_elem = add_class(e, &accent_class_name(accent_idx))?;
                    return Ok(Event::Start(new_elem));
                }

                self.accent_g_stack.push(AccentStackEntry::none());
                Ok(event)
            }

            Event::End(e) if e.name().as_ref() == b"g" => {
                if let Some(entry) = self.accent_g_stack.pop() {
                    if entry.tracks_node() {
                        self.nodes.maybe_finish_node();
                    }
                }
                Ok(event)
            }

            Event::Start(e) | Event::Empty(e)
                if matches!(
                    e.name().as_ref(),
                    b"rect" | b"path" | b"circle" | b"polygon" | b"ellipse"
                ) =>
            {
                if e.name().as_ref() == b"path" {
                    self.nodes.update_half_height(e);
                }

                Ok(event)
            }

            Event::Start(e) | Event::Empty(e)
                if e.name().as_ref() == b"text" || e.name().as_ref() == b"tspan" =>
            {
                let is_start = matches!(event, Event::Start(_));
                let is_text = e.name().as_ref() == b"text";

                let accent_idx = if is_text {
                    self.nodes
                        .lookup_accent(e)
                        .or_else(|| current_stack_accent(&self.accent_g_stack))
                } else {
                    self.current_text_accent
                };

                if let Some(idx) = accent_idx {
                    if is_text && is_start {
                        self.current_text_accent = Some(idx);
                    }
                    return add_to_event(&event, e, &accent_class_name(idx));
                }

                Ok(event)
            }

            Event::End(e) if e.name().as_ref() == b"text" => {
                self.current_text_accent = None;
                Ok(event)
            }

            _ => Ok(event),
        }
    }
}

// -- accent_colors / mindmap --

struct MindmapAccents {
    section_classes: Vec<String>,
    section_g_stack: Vec<AccentStackEntry>,
    nodes: NodeTracker,
    current_text_section: Option<usize>,
}

impl MindmapAccents {
    fn new() -> Self {
        Self {
            section_classes: Vec::new(),
            section_g_stack: Vec::new(),
            nodes: NodeTracker::default(),
            current_text_section: None,
        }
    }

    fn process_event<'a>(&mut self, event: Event<'a>) -> Result<Event<'a>, quick_xml::Error> {
        match &event {
            Event::Start(e) if e.name().as_ref() == b"g" => {
                if is_foreign_object_fallback_group(e)? {
                    self.section_g_stack.push(AccentStackEntry::none());
                    return Ok(event);
                }

                let section_idx = self.parse_section_class(e)?;
                if let Some(idx) = section_idx {
                    let tracks_node = if let Some((tx, ty)) = parse_translate(e) {
                        self.nodes.start_node(tx, ty, 0.0, idx);
                        true
                    } else {
                        false
                    };
                    self.section_g_stack
                        .push(AccentStackEntry::accent(idx, tracks_node));
                } else {
                    self.section_g_stack.push(AccentStackEntry::none());
                }
                Ok(event)
            }

            Event::End(e) if e.name().as_ref() == b"g" => {
                if let Some(entry) = self.section_g_stack.pop() {
                    if entry.tracks_node() {
                        self.nodes.maybe_finish_node();
                    }
                }
                Ok(event)
            }

            Event::Start(e) | Event::Empty(e)
                if matches!(
                    e.name().as_ref(),
                    b"path" | b"rect" | b"circle" | b"polygon" | b"ellipse"
                ) =>
            {
                if e.name().as_ref() == b"path" {
                    self.nodes.update_half_height(e);
                }
                Ok(event)
            }

            Event::Start(e) | Event::Empty(e)
                if e.name().as_ref() == b"text" || e.name().as_ref() == b"tspan" =>
            {
                let section_idx = self.current_section_accent().or_else(|| {
                    if e.name().as_ref() == b"text" {
                        self.nodes.lookup_accent(e)
                    } else {
                        None
                    }
                });

                if e.name().as_ref() == b"text" {
                    self.current_text_section = section_idx;
                }

                let idx = section_idx.or(self.current_text_section);

                if let Some(idx) = idx {
                    if let Some(class_name) = self.section_class_name(idx) {
                        return add_to_event(&event, e, class_name);
                    }
                }

                Ok(event)
            }

            Event::End(e) if e.name().as_ref() == b"text" => {
                self.current_text_section = None;
                Ok(event)
            }

            _ => Ok(event),
        }
    }

    fn parse_section_class(
        &mut self,
        e: &BytesStart<'_>,
    ) -> Result<Option<usize>, quick_xml::Error> {
        let class_attr = match e.try_get_attribute("class")? {
            Some(attr) => attr,
            None => return Ok(None),
        };
        let class = class_attr.normalized_value(XmlVersion::Implicit1_0)?;
        let is_root = class.split_whitespace().any(|t| t == "section-root");

        for token in class.split_whitespace() {
            if let Some(rest) = token.strip_prefix("section-") {
                if rest == "-1" || rest.parse::<u32>().is_ok() {
                    let class_name = if is_root {
                        "section-root section--1".to_string()
                    } else {
                        format!("section-{rest}")
                    };
                    let idx = self.section_classes.len();
                    self.section_classes.push(class_name);
                    return Ok(Some(idx));
                }
            }
        }
        Ok(None)
    }

    fn current_section_accent(&self) -> Option<usize> {
        current_stack_accent(&self.section_g_stack)
    }

    fn section_class_name(&self, idx: usize) -> Option<&str> {
        self.section_classes.get(idx).map(|s| s.as_str())
    }
}

// -- accent_colors / sequence_diagram --

struct SequenceDiagramAccents {
    accent_count: usize,
    actor_bottom_counter: usize,
    actor_top_counter: usize,
    last_actor_accent: Option<usize>,
    current_text_accent: Option<usize>,
}

impl SequenceDiagramAccents {
    fn new(accent_count: usize) -> Self {
        Self {
            accent_count,
            actor_bottom_counter: 0,
            actor_top_counter: 0,
            last_actor_accent: None,
            current_text_accent: None,
        }
    }

    fn process_event<'a>(&mut self, event: Event<'a>) -> Result<Event<'a>, quick_xml::Error> {
        if self.accent_count == 0 {
            return Ok(event);
        }

        match &event {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"rect" => {
                if let Some(idx) = self.check_actor_rect(e)? {
                    add_to_event(&event, e, &accent_class_name(idx))
                } else {
                    Ok(event)
                }
            }

            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"text" => {
                if let Some(idx) = self.check_actor_text(e)? {
                    self.current_text_accent = Some(idx);
                    add_to_event(&event, e, &accent_class_name(idx))
                } else {
                    Ok(event)
                }
            }

            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"tspan" => {
                if let Some(idx) = self.current_text_accent {
                    add_to_event(&event, e, &accent_class_name(idx))
                } else {
                    Ok(event)
                }
            }

            Event::End(e) if e.name().as_ref() == b"text" => {
                self.current_text_accent = None;
                Ok(event)
            }

            _ => Ok(event),
        }
    }

    fn check_actor_rect(&mut self, e: &BytesStart<'_>) -> Result<Option<usize>, quick_xml::Error> {
        let class_attr = match e.try_get_attribute("class")? {
            Some(a) => a,
            None => return Ok(None),
        };
        let class_val = class_attr.normalized_value(XmlVersion::Implicit1_0)?;
        if class_val.contains("actor-bottom") {
            let idx = self.actor_bottom_counter % self.accent_count;
            self.actor_bottom_counter += 1;
            self.last_actor_accent = Some(idx);
            Ok(Some(idx))
        } else if class_val.contains("actor-top") {
            let idx = self.actor_top_counter % self.accent_count;
            self.actor_top_counter += 1;
            self.last_actor_accent = Some(idx);
            Ok(Some(idx))
        } else {
            Ok(None)
        }
    }

    fn check_actor_text(&mut self, e: &BytesStart<'_>) -> Result<Option<usize>, quick_xml::Error> {
        let class_attr = match e.try_get_attribute("class")? {
            Some(a) => a,
            None => return Ok(None),
        };
        let class_val = class_attr.normalized_value(XmlVersion::Implicit1_0)?;
        if class_val.contains("actor") && class_val.contains("actor-box") {
            Ok(self.last_actor_accent.take())
        } else {
            Ok(None)
        }
    }
}

// ---- util：text_color_for_background（Zed postprocess/util.rs，OKLab 对比度算法） ----
//
// 为给定背景生成可读的文字色，用 OKLCH 空间微微带上背景自身的色相。
// 结果保留约 15% 的背景色度，让文字与 surroundings 和谐而不是死黑/死白；
// 亮度按背景对比度选定。只用于 error/warning 文字色。
//
// Zed 用 gpui::Hsla/Rgba；这里输入输出换成 `[u8; 3]`，内部仍走 f32 0..1。

/// OKLab 算法的浮点工作载体（sRGB 分量 0..1）。
type RgbF = [f32; 3];

pub(super) fn text_color_for_background(background: Rgb) -> Rgb {
    let [r, g, b] = background;
    let rgba: RgbF = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0];
    let r_lin = srgb_to_linear(rgba[0]);
    let g_lin = srgb_to_linear(rgba[1]);
    let b_lin = srgb_to_linear(rgba[2]);

    let (_, ok_a, ok_b) = linear_rgb_to_oklab(r_lin, g_lin, b_lin);
    let chroma = (ok_a * ok_a + ok_b * ok_b).sqrt();
    let hue = ok_b.atan2(ok_a);

    let bg_luminance = relative_luminance(rgba);
    let text_l = if bg_luminance > 0.18 { 0.18 } else { 0.96 };
    let text_c = chroma * 0.15;

    let build = |c: f32| -> RgbF {
        let (tr, tg, tb) = oklab_to_linear_rgb(text_l, c * hue.cos(), c * hue.sin());
        [
            linear_to_srgb(tr.clamp(0.0, 1.0)),
            linear_to_srgb(tg.clamp(0.0, 1.0)),
            linear_to_srgb(tb.clamp(0.0, 1.0)),
        ]
    };

    let meets_contrast =
        |fg: RgbF| contrast_ratio_between(bg_luminance, relative_luminance(fg)) >= 4.5;

    let candidate = build(text_c);
    let result = if meets_contrast(candidate) {
        candidate
    } else {
        // 二分查找仍满足 4.5:1 的最大色度。
        let mut lo = 0.0_f32;
        let mut hi = text_c;
        for _ in 0..16 {
            let mid = (lo + hi) * 0.5;
            if meets_contrast(build(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let best = build(lo);
        // 浮点精度可能让二分结果刚好落在 4.5:1 门槛之下；兜底纯黑/纯白。
        if meets_contrast(best) {
            best
        } else if bg_luminance > 0.18 {
            [0.0, 0.0, 0.0]
        } else {
            [1.0, 1.0, 1.0]
        }
    };
    [
        (result[0] * 255.0).round().clamp(0.0, 255.0) as u8,
        (result[1] * 255.0).round().clamp(0.0, 255.0) as u8,
        (result[2] * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn linear_rgb_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    (
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    )
}

fn oklab_to_linear_rgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    (
        4.0767416621 * l_ * l_ * l_ - 3.3077115913 * m_ * m_ * m_ + 0.2309699292 * s_ * s_ * s_,
        -1.2684380046 * l_ * l_ * l_ + 2.6097574011 * m_ * m_ * m_ - 0.3413193965 * s_ * s_ * s_,
        -0.0041960863 * l_ * l_ * l_ - 0.7034186147 * m_ * m_ * m_ + 1.7076147010 * s_ * s_ * s_,
    )
}

fn relative_luminance(c: RgbF) -> f32 {
    0.2126 * srgb_to_linear(c[0]) + 0.7152 * srgb_to_linear(c[1]) + 0.0722 * srgb_to_linear(c[2])
}

fn contrast_ratio_between(luminance_a: f32, luminance_b: f32) -> f32 {
    let (lighter, darker) = if luminance_a > luminance_b {
        (luminance_a, luminance_b)
    } else {
        (luminance_b, luminance_a)
    };
    (lighter + 0.05) / (darker + 0.05)
}
