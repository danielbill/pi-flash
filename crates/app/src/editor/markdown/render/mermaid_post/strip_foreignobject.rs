//! 删 `<foreignObject>` + 去重冗余 fallback 标签组（Zed postprocess/
//! strip_foreignobject.rs）。
//!
//! merman raster-safe 管线已把 foreignObject 标签换成原生 text fallback 组
//! （`data-merman-foreignobject="fallback"`）。大多数图里 fallback 组是标签
//! 的**唯一**副本，必须保留；但 user journey 等会同时输出原生 `<text>` 和
//! fallback 组，栅格化两份会出现重影——只在与原生 text 内容重复时才丢弃。

use std::collections::{HashSet, VecDeque};

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use super::{ReaderIter, XmlResult};

// ---- strip_foreignobject：删 <foreignObject> + 去重冗余 fallback 标签组 ----
//
// merman 的 raster-safe SVG 管线会把 <foreignObject> 标签转成原生 <text> fallback
// 组（`data-merman-foreignobject="fallback"`），并在宿主后处理前删掉原
// <foreignObject>。对大多数图型，fallback <text> 组是标签的**唯一**副本，必须保留。
//
// 但有些图型（如 user journey）会既渲染一个真正的原生 <text>，又把它包进
// <foreignObject> 变成 fallback 组；两份都栅格化会让同一标签出现两次、大小略异。
// 因此：仅当 fallback 组的文本与图中某处原生（非 fallback）<text> 重复时才丢弃；
// 没有原生孪生副本的 fallback 组一律保留。
//
// ```xml
// <!-- before -->
// <text class="task">Make tea</text>
// <g data-merman-foreignobject="fallback"><text>Make tea</text></g>
//
// <!-- after -->
// <text class="task">Make tea</text>
// ```

const FALLBACK_TEXT_CLASS: &str = "merman-foreignobject-fallback-text";

/// 收集所有原生（非 fallback）`<text>` 的 trim 后文本；fallback 组命中即视为重复。
fn collect_native_text_contents(svg: &str) -> HashSet<String> {
    let mut contents = HashSet::new();
    let mut reader = Reader::from_str(svg);
    reader.config_mut().check_end_names = false;

    let mut in_native_text = false;
    let mut current = String::new();
    for event in ReaderIter::new(reader) {
        match event {
            Ok(Event::Start(e)) if e.name().as_ref() == b"text" => {
                in_native_text = !is_fallback_text(&e);
                current.clear();
            }
            Ok(Event::Text(t)) if in_native_text => {
                if let Ok(decoded) = t.decode() {
                    current.push_str(&decoded);
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"text" => {
                if in_native_text {
                    let trimmed = current.trim();
                    if !trimmed.is_empty() {
                        contents.insert(trimmed.to_string());
                    }
                }
                in_native_text = false;
            }
            _ => {}
        }
    }
    contents
}

fn is_fallback_text(e: &BytesStart<'_>) -> bool {
    e.try_get_attribute("class")
        .ok()
        .flatten()
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok())
        .is_some_and(|v| v.split_whitespace().any(|c| c == FALLBACK_TEXT_CLASS))
}

fn is_fallback_group(e: &BytesStart<'_>) -> bool {
    e.try_get_attribute("data-merman-foreignobject")
        .ok()
        .flatten()
        .is_some_and(|attr| attr.value.as_ref() == b"fallback")
}

struct StripForeignObject<'a, I> {
    inner: I,
    /// 正在被剥离的 `<foreignObject>` 内部深度。
    foreign_depth: usize,
    /// 原生 `<text>` 的 trim 后文本；fallback 组命中即作为重复丢弃。
    native_text_contents: HashSet<String>,
    /// 当前正在检视的 fallback 组的缓冲事件 + 组内嵌套深度 + 累积文本。
    buffer: Vec<Event<'a>>,
    fallback_depth: usize,
    buffered_text: String,
    /// 待发射事件（已刷出、非重复的 fallback 组）。
    output: VecDeque<Event<'a>>,
}

impl<'a, I> StripForeignObject<'a, I> {
    fn buffer_fallback_event(&mut self, event: Event<'a>) {
        match &event {
            Event::Start(_) => self.fallback_depth += 1,
            Event::End(_) => self.fallback_depth = self.fallback_depth.saturating_sub(1),
            Event::Text(t) => {
                if let Ok(decoded) = t.decode() {
                    self.buffered_text.push_str(&decoded);
                }
            }
            _ => {}
        }
        self.buffer.push(event);

        if self.fallback_depth == 0 {
            let is_duplicate = self
                .native_text_contents
                .contains(self.buffered_text.trim());
            let group = std::mem::take(&mut self.buffer);
            if !is_duplicate {
                self.output.extend(group);
            }
        }
    }
}

impl<'a, I: Iterator<Item = XmlResult<'a>>> Iterator for StripForeignObject<'a, I> {
    type Item = XmlResult<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(event) = self.output.pop_front() {
                return Some(Ok(event));
            }

            let event = match self.inner.next()? {
                Ok(event) => event,
                Err(e) => return Some(Err(e)),
            };

            // 剥掉 foreignObject 及其内容（防御性：merman 已删过，但漏网一个就无法栅格化）。
            match &event {
                Event::Start(e) if e.name().as_ref() == b"foreignObject" => {
                    self.foreign_depth += 1;
                    continue;
                }
                Event::Start(_) if self.foreign_depth > 0 => {
                    self.foreign_depth += 1;
                    continue;
                }
                Event::End(_) if self.foreign_depth > 0 => {
                    self.foreign_depth -= 1;
                    continue;
                }
                Event::Empty(e) if e.name().as_ref() == b"foreignObject" => {
                    continue;
                }
                _ if self.foreign_depth > 0 => {
                    continue;
                }
                _ => {}
            }

            if self.fallback_depth > 0 {
                self.buffer_fallback_event(event);
                continue;
            }

            // 开始缓冲一个 fallback 组，等看到它的文本后再决定是否与原生标签重复。
            if let Event::Start(e) = &event {
                if e.name().as_ref() == b"g" && is_fallback_group(e) {
                    self.fallback_depth = 1;
                    self.buffered_text.clear();
                    self.buffer.push(event);
                    continue;
                }
            }

            return Some(Ok(event));
        }
    }
}

pub(super) fn process<'a>(
    events: impl Iterator<Item = XmlResult<'a>>,
    svg: &str,
) -> impl Iterator<Item = XmlResult<'a>> {
    // 图里没有 fallback 组就不做预扫描。
    let native_text_contents = if svg.contains("data-merman-foreignobject=\"fallback\"") {
        collect_native_text_contents(svg)
    } else {
        HashSet::new()
    };
    StripForeignObject {
        inner: events,
        foreign_depth: 0,
        native_text_contents,
        buffer: Vec::new(),
        fallback_depth: 0,
        buffered_text: String::new(),
        output: VecDeque::new(),
    }
}
