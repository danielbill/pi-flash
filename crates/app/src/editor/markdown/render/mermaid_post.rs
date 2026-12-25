//! mermaid SVG 后处理（ks7w 六期，Zed crates/mermaid_render 配方）。
//!
//! merman 出图后、栅格化前的工序，全部是 quick_xml 流式改写：
//! - **accent 上色**：按节点出现顺序给 `<g class="node">` / `<text>` 打
//!   `pf-accent-N` 类，再在 `<style>` 里注入 N 套 fill/stroke 规则；节点
//!   标签按位置归到所属节点（`NodeTracker`）。
//! - **element_fixup**：svg 根 `background-color: white` → 主题背景；删
//!   NaN/0 尺寸的 `<rect>`；text/tspan 硬编码 `#333/black/white` → 主题
//!   文字色；字体家族统一。
//! - **inject_css**：整套主题 CSS 追加进 `<style>`，选择器限定到 `#svg-id`。
//!
//! 与 Zed 的差异：颜色载体是 `[u8; 3]`（PF `Theme` 槽位是 u32 RGB）。

use std::fmt::Write as _;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, Writer};

mod accent;
mod inject_css;
mod strip_foreignobject;

pub(crate) type XmlResult<'a> = Result<Event<'a>, quick_xml::Error>;

/// 主题色载体（sRGB）。
pub(crate) type Rgb = [u8; 3];

/// 一个 accent 档：描边色 + 填充底色。
#[derive(Debug, Clone, Copy)]
pub(crate) struct AccentColor {
    pub foreground: Rgb,
    pub background: Rgb,
}

/// mermaid 主题（对齐 Zed `MermaidTheme` 的槽位集）。
#[derive(Debug, Clone)]
pub(crate) struct MermaidTheme {
    pub dark_mode: bool,
    pub font_family: String,
    pub background: Rgb,
    pub primary_color: Rgb,
    pub primary_text_color: Rgb,
    pub primary_border_color: Rgb,
    pub secondary_color: Rgb,
    pub tertiary_color: Rgb,
    pub line_color: Rgb,
    pub text_color: Rgb,
    pub edge_label_background: Rgb,
    pub cluster_background: Rgb,
    pub cluster_border: Rgb,
    pub note_background: Rgb,
    pub note_border: Rgb,
    pub actor_background: Rgb,
    pub actor_border: Rgb,
    pub activation_background: Rgb,
    pub activation_border: Rgb,
    pub git_branch_colors: [Rgb; 8],
    pub git_branch_label_colors: [Rgb; 8],
    pub er_attr_bg_odd: Rgb,
    pub er_attr_bg_even: Rgb,
    pub error_color: Rgb,
    pub warning_color: Rgb,
    pub accent_colors: Vec<AccentColor>,
}

pub(crate) fn css_color(c: Rgb) -> String {
    let [r, g, b] = c;
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// u32 RGB（`0xRRGGBB`）→ 载体。
pub(crate) fn rgb(c: u32) -> Rgb {
    [
        (c >> 16 & 0xFF) as u8,
        (c >> 8 & 0xFF) as u8,
        (c & 0xFF) as u8,
    ]
}

/// merman 站点配置（Zed `to_merman_config` 同款）：主题变量 → mermaid
/// `theme: base` 的 themeVariables。
pub(crate) fn merman_config(theme: &MermaidTheme) -> merman::MermaidConfig {
    let primary = css_color(theme.primary_color);
    let primary_text = css_color(theme.primary_text_color);
    let primary_border = css_color(theme.primary_border_color);
    let line = css_color(theme.line_color);
    let secondary = css_color(theme.secondary_color);
    let tertiary = css_color(theme.tertiary_color);
    let background = css_color(theme.background);
    let cluster_bg = css_color(theme.cluster_background);
    let cluster_border = css_color(theme.cluster_border);
    let edge_label_bg = css_color(theme.edge_label_background);
    let text = css_color(theme.text_color);
    let note_bg = css_color(theme.note_background);
    let note_border = css_color(theme.note_border);
    let actor_bg = css_color(theme.actor_background);
    let actor_border = css_color(theme.actor_border);
    let activation_bg = css_color(theme.activation_background);
    let activation_border = css_color(theme.activation_border);
    let er_odd = css_color(theme.er_attr_bg_odd);
    let er_even = css_color(theme.er_attr_bg_even);
    let git: [String; 8] = theme.git_branch_colors.map(css_color);
    let git_lbl: [String; 8] = theme.git_branch_label_colors.map(css_color);

    // `json!` 每对键值约耗 2 层宏递归，58 对整块会超默认上限 128（recursion_limit 只能在
    // crate 根设，Zed 正是在其 crate 根放宽到 256），故拆成两段建好再合并；键值原样。
    let mut theme_vars = serde_json::json!({
        "primaryColor": primary,
        "primaryTextColor": primary_text,
        "primaryBorderColor": primary_border,
        "lineColor": line,
        "secondaryColor": secondary,
        "secondaryTextColor": text,
        "tertiaryColor": tertiary,
        "tertiaryTextColor": text,
        "background": background,
        "mainBkg": primary,
        "nodeBorder": primary_border,
        "nodeTextColor": primary_text,
        "clusterBkg": cluster_bg,
        "clusterBorder": cluster_border,
        "titleColor": text,
        "edgeLabelBackground": edge_label_bg,
        "textColor": text,
        "fontFamily": theme.font_family,
        "noteBkgColor": note_bg,
        "noteBorderColor": note_border,
        "noteTextColor": text,
        "actorBkg": actor_bg,
        "actorBorder": actor_border,
        "actorTextColor": primary_text,
        "labelTextColor": text,
        "loopTextColor": text,
        "signalColor": text,
        "signalTextColor": text,
        "activationBkgColor": activation_bg,
        "activationBorderColor": activation_border,
    });
    let theme_vars_tail = serde_json::json!({
        "classText": text,
        "labelColor": primary_text,
        "attributeBackgroundColorOdd": er_odd,
        "attributeBackgroundColorEven": er_even,
        "pieTitleTextColor": text,
        "pieSectionTextColor": text,
        "pieLegendTextColor": text,
        "pieStrokeColor": primary_border,
        "pieOuterStrokeColor": primary_border,
        "quadrant1Fill": primary,
        "quadrant2Fill": primary,
        "quadrant3Fill": primary,
        "quadrant4Fill": primary,
        "quadrant1TextFill": text,
        "quadrant2TextFill": text,
        "quadrant3TextFill": text,
        "quadrant4TextFill": text,
        "quadrantPointFill": line,
        "quadrantPointTextFill": text,
        "quadrantTitleFill": text,
        "quadrantXAxisTextFill": text,
        "quadrantYAxisTextFill": text,
        "quadrantExternalBorderStrokeFill": primary_border,
        "quadrantInternalBorderStrokeFill": primary_border,
    });
    if let Some(map) = theme_vars.as_object_mut() {
        if let Some(tail) = theme_vars_tail.as_object() {
            for (key, value) in tail {
                map.insert(key.clone(), value.clone());
            }
        }
        for (((i, color), label), pie_number) in git.iter().enumerate().zip(&git_lbl).zip(1..) {
            map.insert(format!("cScale{i}"), color.clone().into());
            map.insert(format!("cScaleLabel{i}"), label.clone().into());
            map.insert(format!("pie{pie_number}"), color.clone().into());
        }
    }
    merman::MermaidConfig::from_value(serde_json::json!({
        "theme": "base",
        "darkMode": theme.dark_mode,
        "fontFamily": theme.font_family,
        // resvg 不能栅格化 foreignObject；merman raster-safe 管线会把它们换成
        // 原生 SVG text（merman-foreignobject-fallback-text）
        "htmlLabels": true,
        "flowchart": { "htmlLabels": true, "padding": 16 },
        "themeVariables": theme_vars,
    }))
}

// ---- 入口 ----

pub(crate) fn postprocess(svg: &str, theme: &MermaidTheme) -> Result<String, String> {
    let svg_id = extract_svg_id(svg);
    let mut reader = Reader::from_str(svg);
    reader.config_mut().check_end_names = false;
    let events = ReaderIter::new(reader);
    let events = strip_foreignobject::process(events, svg);
    let events = element_fixup(events, theme);
    let events = accent::process(events, theme);
    let events = inject_css::process(events, theme, &svg_id);
    let mut writer = Writer::new(Vec::with_capacity(svg.len()));
    for event in events {
        let event = event.map_err(|e| e.to_string())?;
        writer.write_event(event).map_err(|e| e.to_string())?;
    }
    String::from_utf8(writer.into_inner()).map_err(|_| "SVG output is not valid UTF-8".into())
}

fn extract_svg_id(svg: &str) -> String {
    let mut reader = Reader::from_str(svg);
    reader.config_mut().check_end_names = false;
    for event in ReaderIter::new(reader) {
        let Ok(Event::Start(e) | Event::Empty(e)) = event else {
            continue;
        };
        if e.name().as_ref() == b"svg" {
            return e
                .try_get_attribute("id")
                .ok()
                .flatten()
                .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok())
                .map(|v| v.into_owned())
                .unwrap_or_default();
        }
    }
    String::new()
}

pub(super) struct ReaderIter<'a> {
    pub(super) reader: Reader<&'a [u8]>,
    pub(super) done: bool,
}

impl<'a> ReaderIter<'a> {
    pub(super) fn new(reader: Reader<&'a [u8]>) -> Self {
        Self {
            reader,
            done: false,
        }
    }
}

impl<'a> Iterator for ReaderIter<'a> {
    type Item = XmlResult<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.reader.read_event() {
            Ok(Event::Eof) => {
                self.done = true;
                None
            }
            Ok(event) => Some(Ok(event)),
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

// ---- element_fixup：svg 根背景 / 坏 rect / 硬编码文字色 / 字体 ----

fn rewrap<'a>(event: &Event<'_>, elem: BytesStart<'a>) -> Event<'a> {
    match event {
        Event::Start(_) => Event::Start(elem),
        _ => Event::Empty(elem),
    }
}

fn rewrite_attr<'a>(
    e: &BytesStart<'_>,
    attr_name: &[u8],
    new_value: &str,
) -> Result<BytesStart<'a>, quick_xml::Error> {
    let name = e.name();
    let tag =
        std::str::from_utf8(name.as_ref()).map_err(|e| quick_xml::Error::Encoding(e.into()))?;
    let mut new_elem = BytesStart::new(tag.to_owned());
    for attr in e.attributes() {
        let attr = attr?;
        if attr.key.as_ref() == attr_name {
            let key =
                std::str::from_utf8(attr_name).map_err(|e| quick_xml::Error::Encoding(e.into()))?;
            new_elem.push_attribute((key, new_value));
        } else {
            new_elem.push_attribute(attr);
        }
    }
    Ok(new_elem)
}

fn is_bad_rect(e: &BytesStart<'_>) -> Result<bool, quick_xml::Error> {
    for attr_name in ["width", "height"] {
        match e.try_get_attribute(attr_name)? {
            None => return Ok(true),
            Some(attr) => {
                let val = attr.normalized_value(XmlVersion::Implicit1_0)?;
                let trimmed = val.trim();
                if trimmed.is_empty() {
                    return Ok(true);
                }
                if let Ok(n) = trimmed.parse::<f64>()
                    && (!n.is_finite() || n <= 0.0)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn is_hardcoded_text_fill(val: &str) -> bool {
    matches!(
        val,
        "" | "#333" | "black" | "#000" | "#000000" | "white" | "#fff" | "#ffffff"
    )
}

fn rewrite_background_style<'a>(style: &'a str, background_css: &str) -> std::borrow::Cow<'a, str> {
    const PROPERTY: &str = "background-color:";
    let Some(property_start) = style.find(PROPERTY) else {
        return std::borrow::Cow::Borrowed(style);
    };
    let value_start = property_start + PROPERTY.len();
    let value_end = style[value_start..]
        .find(';')
        .map_or(style.len(), |offset| value_start + offset);
    let value = style[value_start..value_end].trim();
    let is_white = value.eq_ignore_ascii_case("white")
        || value.eq_ignore_ascii_case("#fff")
        || value.eq_ignore_ascii_case("#ffffff");
    if !is_white {
        return std::borrow::Cow::Borrowed(style);
    }
    let mut rewritten = String::with_capacity(style.len() + background_css.len());
    rewritten.push_str(&style[..value_start]);
    rewritten.push_str(background_css);
    rewritten.push_str(&style[value_end..]);
    std::borrow::Cow::Owned(rewritten)
}

fn font_family_declaration_value(declaration: &str) -> Option<&str> {
    let (property, value) = declaration.split_once(':')?;
    property
        .trim()
        .eq_ignore_ascii_case("font-family")
        .then(|| value.trim())
}

fn rewrite_font_style<'a>(style: &'a str, font_family: &str) -> std::borrow::Cow<'a, str> {
    let mut font_family_declaration_count = 0;
    let mut has_target_font_family = false;
    for declaration in style.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        if let Some(value) = font_family_declaration_value(declaration) {
            font_family_declaration_count += 1;
            has_target_font_family = value == font_family;
        }
    }
    if font_family_declaration_count == 1 && has_target_font_family {
        return std::borrow::Cow::Borrowed(style);
    }
    let mut rewritten = String::with_capacity(style.len() + font_family.len() + 16);
    for declaration in style.split(';') {
        let declaration = declaration.trim();
        if declaration.is_empty() || font_family_declaration_value(declaration).is_some() {
            continue;
        }
        if !rewritten.is_empty() {
            rewritten.push(' ');
        }
        rewritten.push_str(declaration);
        rewritten.push(';');
    }
    if !rewritten.is_empty() {
        rewritten.push(' ');
    }
    let _ = write!(rewritten, "font-family: {font_family};");
    std::borrow::Cow::Owned(rewritten)
}

struct ElementFixup<I> {
    inner: I,
    background_css: String,
    text_color_css: String,
    font_family_css: String,
    svg_seen: bool,
    skip_rect_depth: usize,
}

impl<'a, I: Iterator<Item = XmlResult<'a>>> ElementFixup<I> {
    fn rewrite_svg_style(
        &self,
        e: &BytesStart<'_>,
    ) -> Result<Option<BytesStart<'a>>, quick_xml::Error> {
        let Some(style) = e
            .try_get_attribute("style")?
            .map(|a| a.normalized_value(XmlVersion::Implicit1_0))
            .transpose()?
        else {
            return Ok(None);
        };
        let new_style = rewrite_background_style(&style, &self.background_css);
        if matches!(new_style, std::borrow::Cow::Borrowed(_)) {
            return Ok(None);
        }
        Ok(Some(rewrite_attr(e, b"style", &new_style)?))
    }

    fn rewrite_text_element(
        &self,
        e: &BytesStart<'_>,
        fix_fill: bool,
    ) -> Result<BytesStart<'a>, quick_xml::Error> {
        let name = e.name();
        let tag =
            std::str::from_utf8(name.as_ref()).map_err(|e| quick_xml::Error::Encoding(e.into()))?;
        let mut new_elem = BytesStart::new(tag.to_owned());
        let mut has_font_family = false;
        let mut has_style = false;
        for attr in e.attributes() {
            let attr = attr?;
            match attr.key.as_ref() {
                b"fill" if fix_fill => {
                    let val = attr.normalized_value(XmlVersion::Implicit1_0)?;
                    if is_hardcoded_text_fill(&val) {
                        new_elem.push_attribute(("fill", self.text_color_css.as_str()));
                    } else {
                        new_elem.push_attribute(attr);
                    }
                }
                b"font-family" => {
                    has_font_family = true;
                    new_elem.push_attribute(("font-family", self.font_family_css.as_str()));
                }
                b"style" => {
                    has_style = true;
                    let style = attr.normalized_value(XmlVersion::Implicit1_0)?;
                    let style = rewrite_font_style(&style, &self.font_family_css);
                    new_elem.push_attribute(("style", style.as_ref()));
                }
                _ => new_elem.push_attribute(attr),
            }
        }
        if !has_font_family {
            new_elem.push_attribute(("font-family", self.font_family_css.as_str()));
        }
        if !has_style {
            let style = format!("font-family: {};", self.font_family_css);
            new_elem.push_attribute(("style", style.as_str()));
        }
        Ok(new_elem)
    }

    fn process_event(&mut self, event: Event<'a>) -> Result<Option<Event<'a>>, quick_xml::Error> {
        match &event {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"svg" && !self.svg_seen => {
                self.svg_seen = true;
                if let Some(new_elem) = self.rewrite_svg_style(e)? {
                    Ok(Some(rewrap(&event, new_elem)))
                } else {
                    Ok(Some(event))
                }
            }
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"rect" => {
                if is_bad_rect(e)? {
                    if matches!(event, Event::Start(_)) {
                        self.skip_rect_depth = 1;
                    }
                    Ok(None)
                } else {
                    Ok(Some(event))
                }
            }
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"text" => {
                Ok(Some(rewrap(&event, self.rewrite_text_element(e, true)?)))
            }
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == b"tspan" => {
                Ok(Some(rewrap(&event, self.rewrite_text_element(e, false)?)))
            }
            _ => Ok(Some(event)),
        }
    }
}

impl<'a, I: Iterator<Item = XmlResult<'a>>> Iterator for ElementFixup<I> {
    type Item = XmlResult<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let event = match self.inner.next()? {
                Ok(ev) => ev,
                Err(e) => return Some(Err(e)),
            };
            if self.skip_rect_depth > 0 {
                match &event {
                    Event::Start(_) => self.skip_rect_depth += 1,
                    Event::End(_) => self.skip_rect_depth -= 1,
                    _ => {}
                }
                continue;
            }
            match self.process_event(event) {
                Ok(Some(ev)) => return Some(Ok(ev)),
                Ok(None) => continue,
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

fn element_fixup<'a>(
    events: impl Iterator<Item = XmlResult<'a>>,
    theme: &MermaidTheme,
) -> impl Iterator<Item = XmlResult<'a>> {
    ElementFixup {
        inner: events,
        background_css: css_color(theme.background),
        text_color_css: css_color(theme.text_color),
        font_family_css: theme.font_family.clone(),
        svg_seen: false,
        skip_rect_depth: 0,
    }
}
