//! Pure selection geometry for selectable TextViews (pi-flash patch).
//!
//! A mouse selection is a *linear* range between two points: the anchor where
//! the mouse went down and the head where it last moved. Every visual line of
//! every inline text is classified against that range, then each character is
//! tested against its line's rule. The classification lives in plain functions
//! so the host app can regression-test it — this vendored crate's own test
//! target cannot be built from the workspace that patches it.
//!
//! Why not a bounding rectangle (the upstream model): a rectangle knows
//! nothing about direction, so it has to guess whether a line is the first or
//! the last of the range from the rectangle's height alone. A drag across two
//! lines whose endpoints sit at a similar height produced a rectangle no
//! taller than one line, was taken for a single-line selection, and both
//! lines kept only the characters between the two x positions.

use std::time::Duration;

use gpui::{Half, Pixels, Point};

/// How one visual line relates to the selection range.
///
/// `from`/`to` below are window coordinates; `from` is always the endpoint on
/// the earlier line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineRule {
    /// The line lies before the anchor's line or after the head's line.
    Outside,
    /// The line is strictly between the two endpoints: everything is selected.
    Whole,
    /// First line of the range: selected from this x onwards.
    From(Pixels),
    /// Last line of the range: selected up to this x.
    To(Pixels),
    /// Anchor and head share this line: selected between the two x positions.
    Between(Pixels, Pixels),
}

/// Classify the visual line whose top edge is `line_top`.
///
/// A line is the range's first line when the anchor's y falls inside it
/// (`line_top <= from.y < line_top + line_height`), and the last line when the
/// head's y does. Points outside every line (in a margin, or beyond the bounds
/// of a neighbouring text block) resolve the natural way: an anchor above all
/// lines selects them from their start, a head below all lines selects them to
/// their end, and an anchor in the gap under a paragraph starts on the line
/// below it.
pub fn line_rule(
    line_top: Pixels,
    line_height: Pixels,
    from: Point<Pixels>,
    to: Point<Pixels>,
) -> LineRule {
    let line_bottom = line_top + line_height;
    if line_bottom <= from.y || line_top > to.y {
        return LineRule::Outside;
    }

    let is_from_line = line_top <= from.y;
    let is_to_line = line_bottom > to.y;
    match (is_from_line, is_to_line) {
        (true, true) => {
            let (lo, hi) = if from.x <= to.x {
                (from.x, to.x)
            } else {
                (to.x, from.x)
            };
            LineRule::Between(lo, hi)
        }
        (true, false) => LineRule::From(from.x),
        (false, true) => LineRule::To(to.x),
        (false, false) => LineRule::Whole,
    }
}

/// Whether the glyph box `[pos.x, pos.x + width)` on a line governed by
/// `rule` is selected. `width` may be zero for a newline.
///
/// Ordinary characters are in when their center falls inside the line's
/// interval, which keeps the cut at the nearest character boundary. A newline
/// has no width and no caret can ever sit behind it, so it joins as soon as
/// the range reaches the end of its line: the trailing break of the first line
/// is copied, the one on the last line is not.
pub fn char_selected(rule: LineRule, pos: Point<Pixels>, width: Pixels, is_newline: bool) -> bool {
    let (lo, hi) = match rule {
        LineRule::Outside => return false,
        LineRule::Whole => return true,
        LineRule::From(x) => (Some(x), None),
        LineRule::To(x) => (None, Some(x)),
        LineRule::Between(lo, hi) => (Some(lo), Some(hi)),
    };

    if is_newline {
        return hi.map_or(true, |x| pos.x <= x);
    }

    let center = pos.x + width.half();
    lo.map_or(true, |x| center >= x) && hi.map_or(true, |x| center <= x)
}

/// How a new source text relates to the one a TextView already shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextChange {
    /// Same text: nothing to do.
    Unchanged,
    /// The new text starts with the previous one: streaming growth.
    Append,
    /// Anything else: the content was replaced.
    Replace,
}

pub fn classify_text_change(previous: &str, next: &str) -> TextChange {
    if previous == next {
        TextChange::Unchanged
    } else if next.starts_with(previous) {
        TextChange::Append
    } else {
        TextChange::Replace
    }
}

/// How long to wait after a re-parse that took `last_parse` before the next
/// one may start.
///
/// Normally the base `interval`. A parse that is expensive relative to the
/// interval (a long message, a big code block) stretches the cooldown to four
/// times its own duration, so re-parsing a growing stream never takes more than
/// about a quarter of a core: for those messages the text refreshes a little
/// later, but the machine stays cool.
pub fn cooldown(interval: Duration, last_parse: Duration) -> Duration {
    interval.max(last_parse.saturating_mul(4))
}

/// Order two selection endpoints top→bottom (ties broken by x).
pub fn order_points(a: Point<Pixels>, b: Point<Pixels>) -> (Point<Pixels>, Point<Pixels>) {
    let b_first = b.y < a.y || (b.y == a.y && b.x < a.x);
    if b_first {
        (b, a)
    } else {
        (a, b)
    }
}
