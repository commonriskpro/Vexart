//! Unified-diff view: parsing (`parse_diff`) and a line view with old/new line-number gutter.

use super::code::{CHAR_WIDTH, LINE_HEIGHT};
use super::inputs::{wrap, Paint};
use crate::style::*;
use crate::ui::{boxed, text, El};
use vexart_core::Color;

/// Kind of a diff line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineType {
    /// An unchanged line (space prefix).
    Context,
    /// An added line (`+`).
    Added,
    /// A removed line (`-`).
    Removed,
    /// A hunk (`@@`) or file header line.
    Header,
}

/// One parsed line of a unified diff.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffLine {
    /// What kind of line it is.
    pub kind: LineType,
    /// The text without the `+`, `-` or space prefix.
    pub content: String,
    /// Line number in the old file (`None` for added and header lines).
    pub old: Option<u32>,
    /// Line number in the new file (`None` for removed and header lines).
    pub new: Option<u32>,
}

/// Counts of changed lines in a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffStats {
    /// Number of added lines.
    pub added: usize,
    /// Number of removed lines.
    pub removed: usize,
    /// Added plus removed.
    pub total: usize,
}

/// Count the added and removed lines of `lines`.
pub fn diff_stats(lines: &[DiffLine]) -> DiffStats {
    let added = lines.iter().filter(|l| l.kind == LineType::Added).count();
    let removed = lines.iter().filter(|l| l.kind == LineType::Removed).count();
    DiffStats { added, removed, total: added + removed }
}

/// Parse a unified diff (hunk headers set the line counters; file headers become `Header`
/// lines; an empty line inside a hunk is an empty context line).
pub fn parse_diff(diff: &str) -> Vec<DiffLine> {
    if diff.trim().is_empty() {
        return Vec::new();
    }
    let (mut old, mut new) = (0u32, 0u32);
    let mut out = Vec::new();
    let line = |kind, content: &str, old, new| DiffLine { kind, content: content.to_owned(), old, new };
    for raw in diff.split('\n') {
        if let Some(rest) = raw.strip_prefix("@@") {
            // @@ -a[,b] +c[,d] @@
            let nums: Vec<u32> = rest
                .split_whitespace()
                .take(2)
                .filter_map(|p| p.trim_start_matches(['-', '+']).split(',').next().and_then(|n| n.parse().ok()))
                .collect();
            if let [o, n] = nums[..] {
                (old, new) = (o, n);
            }
            out.push(line(LineType::Header, raw, None, None));
        } else if raw.starts_with("---") || raw.starts_with("+++") || raw.starts_with("diff ") || raw.starts_with("index ") {
            out.push(line(LineType::Header, raw, None, None));
        } else if let Some(c) = raw.strip_prefix('+') {
            out.push(line(LineType::Added, c, None, Some(new)));
            new += 1;
        } else if let Some(c) = raw.strip_prefix('-') {
            out.push(line(LineType::Removed, c, Some(old), None));
            old += 1;
        } else if let Some(c) = raw.strip_prefix(' ') {
            out.push(line(LineType::Context, c, Some(old), Some(new)));
            old += 1;
            new += 1;
        } else if raw.is_empty() && (old > 0 || new > 0) {
            out.push(line(LineType::Context, "", Some(old), Some(new)));
            old += 1;
            new += 1;
        }
    }
    out
}

/// Visual tokens of a diff view.
#[derive(Clone)]
pub struct DiffTheme {
    /// Foreground of the line content.
    pub fg: Paint,
    /// Foreground of the blank sign column of context lines.
    pub muted: Paint,
    /// Background of the whole view.
    pub bg: Paint,
    /// Corner radius, in px.
    pub radius: f32,
    /// Background of added lines.
    pub added_bg: Color,
    /// Background of removed lines.
    pub removed_bg: Color,
    /// Background of context lines.
    pub context_bg: Color,
    /// Colour of the `+` sign.
    pub added_sign: Color,
    /// Colour of the `-` sign.
    pub removed_sign: Color,
    /// Foreground of the line numbers.
    pub line_number_fg: Paint,
    /// Background of the line-number gutter.
    pub line_number_bg: Paint,
    /// Background of header lines.
    pub header_bg: Paint,
    /// Foreground of header lines.
    pub header_fg: Paint,
    /// Horizontal padding of header rows, in px.
    pub line_padding: f32,
}

/// A diff view of the parsed `lines`. The gutter is `(2 * digits + 3) * 9` px wide.
pub fn diff_view(lines: &[DiffLine], line_numbers: bool, width: Dim, theme: &DiffTheme) -> El {
    let digits = lines.iter().map(|l| l.old.unwrap_or(0).max(l.new.unwrap_or(0))).max().unwrap_or(0).to_string().len();
    let gutter = if line_numbers { (digits * 2 + 3) as f32 * CHAR_WIDTH } else { 0.0 };
    let rows: Vec<El> = lines
        .iter()
        .map(|l| {
            if l.kind == LineType::Header {
                return boxed()
                    .row()
                    .height(px(LINE_HEIGHT))
                    .width(pct(100.0))
                    .shrink(0.0)
                    .padding_xy(theme.line_padding, 0.0)
                    .bg(wrap(&theme.header_bg))
                    .child(text(l.content.clone()).size(14.0).color(wrap(&theme.header_fg)).nowrap(true));
            }
            let (bg, sign) = match l.kind {
                LineType::Added => (theme.added_bg, Some(("+", theme.added_sign))),
                LineType::Removed => (theme.removed_bg, Some(("-", theme.removed_sign))),
                _ => (theme.context_bg, None),
            };
            let num = |n: Option<u32>| {
                boxed().width(px(digits as f32 * CHAR_WIDTH)).row().justify(Justify::End).child(text(n.map_or(String::new(), |n| n.to_string())).size(14.0).color(wrap(&theme.line_number_fg)).nowrap(true))
            };
            let mut row = boxed().row().height(px(LINE_HEIGHT)).width(pct(100.0)).shrink(0.0).bg(bg);
            if line_numbers {
                row = row.child(boxed().row().width(px(gutter)).padding_xy(4.0, 0.0).bg(wrap(&theme.line_number_bg)).children((num(l.old), num(l.new))));
            }
            let sign_el = match sign {
                Some((c, color)) => text(c).size(14.0).color(color),
                None => text(" ").size(14.0).color(wrap(&theme.muted)),
            };
            row.children((boxed().width(px(CHAR_WIDTH * 2.0)).row().justify(Justify::Center).child(sign_el), text(l.content.clone()).size(14.0).color(wrap(&theme.fg)).nowrap(true)))
        })
        .collect();
    boxed().column().width(width).radius(theme.radius).bg(wrap(&theme.bg)).children(rows)
}
