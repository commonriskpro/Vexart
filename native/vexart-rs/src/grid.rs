//! CSS grid: track lists, auto tracks, flow, named areas and item placement. A grid container is a
//! node with a `GridContainer` in its extension data; its children are laid out by taffy's grid
//! algorithm and may carry a `GridItem` (placement, self alignment) in their style.

use crate::style::{Align, Justify};

/// A track size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Breadth {
    Px(f32),
    /// Percent of the container, 0..=100.
    Pct(f32),
    /// A share of the free space.
    Fr(f32),
    Auto,
    MinContent,
    MaxContent,
}

/// One entry of a track list.
#[derive(Debug, Clone, PartialEq)]
pub enum Track {
    One(Breadth),
    /// `minmax(min, max)`.
    MinMax(Breadth, Breadth),
    /// `fit-content(px)`.
    FitContent(f32),
    /// `repeat(count, tracks...)`.
    Repeat(Repeat, Vec<Track>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Count(u16),
    AutoFill,
    AutoFit,
}

pub const fn fr(v: f32) -> Track {
    Track::One(Breadth::Fr(v))
}

pub const fn track_px(v: f32) -> Track {
    Track::One(Breadth::Px(v))
}

pub const fn track_pct(v: f32) -> Track {
    Track::One(Breadth::Pct(v))
}

pub const fn track_auto() -> Track {
    Track::One(Breadth::Auto)
}

pub const fn minmax(min: Breadth, max: Breadth) -> Track {
    Track::MinMax(min, max)
}

/// `n` copies of `tracks`.
pub fn repeat(n: u16, tracks: Vec<Track>) -> Track {
    Track::Repeat(Repeat::Count(n), tracks)
}

/// As many copies of `tracks` as fit.
pub fn repeat_fill(tracks: Vec<Track>) -> Track {
    Track::Repeat(Repeat::AutoFill, tracks)
}

/// How auto-placed items fill the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flow {
    #[default]
    Row,
    Column,
    RowDense,
    ColumnDense,
}

/// A grid line reference of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Line {
    #[default]
    Auto,
    /// 1-based line; negative counts from the end.
    At(i16),
    Span(u16),
}

/// Placement and self alignment of a grid item (in `Style`, so it is `Copy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridItem {
    /// `[start, end]` of the row and the column.
    pub row: [Line; 2],
    pub col: [Line; 2],
    pub justify_self: Option<Align>,
}

impl GridItem {
    pub fn is_default(&self) -> bool {
        *self == GridItem::default()
    }
}

/// Container side of a grid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GridContainer {
    pub columns: Vec<Track>,
    pub rows: Vec<Track>,
    pub auto_columns: Vec<Track>,
    pub auto_rows: Vec<Track>,
    pub flow: Flow,
    /// `[column gap, row gap]`; `None` uses the box's `gap` for both.
    pub gaps: Option<[f32; 2]>,
    /// Template rows of area names separated by spaces; `.` is an empty cell.
    pub areas: Vec<String>,
    pub justify_items: Option<Align>,
    /// Alignment of the items inside their cells across the block axis (`None`: stretch, like
    /// the TypeScript grid, whatever the box's own `align`).
    pub align_items: Option<Align>,
    pub justify_content: Option<Justify>,
    pub align_content: Option<Justify>,
}

fn breadth_max(b: Breadth) -> taffy::MaxTrackSizingFunction {
    use taffy::MaxTrackSizingFunction as M;
    match b {
        Breadth::Px(v) => M::length(v),
        Breadth::Pct(v) => M::percent(v / 100.0),
        Breadth::Fr(v) => M::fr(v),
        Breadth::Auto => M::auto(),
        Breadth::MinContent => M::min_content(),
        Breadth::MaxContent => M::max_content(),
    }
}

fn breadth_min(b: Breadth) -> taffy::MinTrackSizingFunction {
    use taffy::MinTrackSizingFunction as M;
    match b {
        Breadth::Px(v) => M::length(v),
        Breadth::Pct(v) => M::percent(v / 100.0),
        // A flexible minimum is not valid CSS; the track's floor is its content.
        Breadth::Fr(_) | Breadth::Auto => M::auto(),
        Breadth::MinContent => M::min_content(),
        Breadth::MaxContent => M::max_content(),
    }
}

fn single(t: &Track) -> taffy::TrackSizingFunction {
    match t {
        Track::One(b @ Breadth::Fr(_)) => taffy::style_helpers::minmax(taffy::MinTrackSizingFunction::auto(), breadth_max(*b)),
        Track::One(b) => taffy::style_helpers::minmax(breadth_min(*b), breadth_max(*b)),
        Track::MinMax(a, b) => taffy::style_helpers::minmax(breadth_min(*a), breadth_max(*b)),
        Track::FitContent(v) => {
            taffy::style_helpers::minmax(taffy::MinTrackSizingFunction::auto(), taffy::MaxTrackSizingFunction::fit_content_px(*v))
        }
        // Nested repeats are not valid; take the first track.
        Track::Repeat(_, inner) => inner.first().map_or_else(|| single(&track_auto()), single),
    }
}

pub(crate) fn template(list: &[Track]) -> Vec<taffy::GridTemplateComponent<String>> {
    list.iter()
        .map(|t| match t {
            Track::Repeat(kind, inner) => taffy::GridTemplateComponent::Repeat(taffy::GridTemplateRepetition {
                count: match kind {
                    Repeat::Count(n) => taffy::RepetitionCount::Count(*n),
                    Repeat::AutoFill => taffy::RepetitionCount::AutoFill,
                    Repeat::AutoFit => taffy::RepetitionCount::AutoFit,
                },
                tracks: inner.iter().map(single).collect(),
                line_names: Vec::new(),
            }),
            other => taffy::GridTemplateComponent::Single(single(other)),
        })
        .collect()
}

pub(crate) fn auto_tracks(list: &[Track]) -> Vec<taffy::TrackSizingFunction> {
    list.iter().map(single).collect()
}

pub(crate) fn areas(rows: &[String]) -> Option<taffy::GridTemplateAreas<String>> {
    if rows.is_empty() {
        return None;
    }
    let grid: Vec<Vec<&str>> = rows.iter().map(|r| r.split_whitespace().collect()).collect();
    let columns = grid.iter().map(Vec::len).max().unwrap_or(0);
    let mut names: Vec<&str> = Vec::new();
    for row in &grid {
        for n in row {
            if *n != "." && !names.contains(n) {
                names.push(n);
            }
        }
    }
    let list = names
        .iter()
        .filter_map(|name| {
            let (mut r0, mut r1, mut c0, mut c1) = (usize::MAX, 0, usize::MAX, 0);
            for (r, row) in grid.iter().enumerate() {
                for (c, n) in row.iter().enumerate() {
                    if n == name {
                        r0 = r0.min(r);
                        r1 = r1.max(r + 1);
                        c0 = c0.min(c);
                        c1 = c1.max(c + 1);
                    }
                }
            }
            (r0 != usize::MAX).then(|| taffy::GridTemplateArea {
                name: (*name).to_owned(),
                row_start: r0 as u16 + 1,
                row_end: r1 as u16 + 1,
                column_start: c0 as u16 + 1,
                column_end: c1 as u16 + 1,
            })
        })
        .collect();
    Some(taffy::GridTemplateAreas { areas: list, row_count: grid.len() as u16, column_count: columns as u16 })
}

pub(crate) fn placement(l: [Line; 2]) -> taffy::Line<taffy::GridPlacement<String>> {
    let one = |l: Line| match l {
        Line::Auto => taffy::GridPlacement::Auto,
        Line::At(n) => taffy::style_helpers::line(n),
        Line::Span(n) => taffy::style_helpers::span(n),
    };
    taffy::Line { start: one(l[0]), end: one(l[1]) }
}

pub(crate) fn area_placement(name: &str) -> [taffy::Line<taffy::GridPlacement<String>>; 2] {
    let named = |suffix: &str| taffy::GridPlacement::NamedLine(format!("{name}-{suffix}"), 1);
    [
        taffy::Line { start: named("start"), end: named("end") },
        taffy::Line { start: named("start"), end: named("end") },
    ]
}
