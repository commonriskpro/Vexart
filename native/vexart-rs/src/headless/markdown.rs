//! Markdown: a block model (`Block`, `Inline`), a parser over `pulldown-cmark` (feature
//! `markdown`; CommonMark plus GFM tables and strikethrough) and the view. The model is public so
//! an application can bring its own parser. Rendering follows the TypeScript component:
//! emphasis is a colour change (no bold/italic faces), inline code is a tinted chip, lists are
//! inline-only items, code blocks use the `code` view.

use super::code::{code, CodeOpts, CodeTheme, Highlighter, LINE_HEIGHT, CHAR_WIDTH};
use super::inputs::{wrap, Paint};
use crate::style::*;
use crate::ui::{boxed, text, El};
use vexart_core::Color;

/// An inline span of a paragraph, heading or list item.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    /// Plain text.
    Text(String),
    /// Strong emphasis (`**x**`); drawn with the theme's bold colour.
    Strong(Vec<Inline>),
    /// Emphasis (`*x*`); drawn with the theme's italic colour.
    Em(Vec<Inline>),
    /// Strikethrough (`~~x~~`).
    Del(Vec<Inline>),
    /// Inline code (`` `x` ``), drawn as a tinted chip.
    Code(String),
    /// A hyperlink.
    Link {
        /// The link text.
        children: Vec<Inline>,
        /// The target URL.
        href: String,
    },
    /// A hard line break.
    Break,
}

/// One item of a list, flattened: nesting is expressed by `level`.
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// 0 for top-level items; nested list items follow their parent with a deeper level.
    pub level: u16,
    /// The item's text.
    pub inlines: Vec<Inline>,
}

/// A block of a markdown document.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A heading.
    Heading {
        /// Level, 1 to 6.
        depth: u8,
        /// The heading text.
        inlines: Vec<Inline>,
    },
    /// A paragraph.
    Paragraph(Vec<Inline>),
    /// A fenced or indented code block.
    Code {
        /// Language of the fence, if given.
        lang: Option<String>,
        /// The code, without the fences.
        text: String,
    },
    /// A block quote holding blocks.
    Quote(Vec<Block>),
    /// A list.
    List {
        /// Numbered instead of bulleted.
        ordered: bool,
        /// Number of the first item (ordered lists).
        start: u64,
        /// The items, nested ones flattened with a deeper `level`.
        items: Vec<ListItem>,
    },
    /// A horizontal rule.
    Rule,
    /// A GFM table.
    Table {
        /// Header cells.
        header: Vec<String>,
        /// Body rows of cells.
        rows: Vec<Vec<String>>,
    },
    /// Raw HTML, shown as text.
    Html(String),
    /// Blank-line separation between two top-level blocks (renders as a half-line spacer).
    Space,
}

/// Parse CommonMark plus GFM tables and strikethrough into blocks; blank input gives no blocks.
#[cfg(feature = "markdown")]
pub fn parse_markdown(src: &str) -> Vec<Block> {
    use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
    if src.trim().is_empty() {
        return Vec::new();
    }
    /// An open list: ordered, start, items so far, items of nested lists waiting for their parent.
    type OpenList = (bool, u64, Vec<ListItem>, Vec<ListItem>);
    /// An open table: header, rows, the row in progress, in the header.
    type OpenTable = (Vec<String>, Vec<Vec<String>>, Vec<String>, bool);
    #[derive(Default)]
    struct Ctx {
        blocks: Vec<Vec<Block>>,
        inlines: Vec<Vec<Inline>>,
        links: Vec<String>,
        list: Vec<OpenList>,
        table: Option<OpenTable>,
        code: Option<(Option<String>, String)>,
        heading: Option<u8>,
        item_level: Vec<u16>,
    }
    let mut c = Ctx { blocks: vec![Vec::new()], inlines: vec![Vec::new()], ..Ctx::default() };
    let plain = |v: &[Inline]| -> String {
        fn go(v: &[Inline], out: &mut String) {
            for i in v {
                match i {
                    Inline::Text(t) | Inline::Code(t) => out.push_str(t),
                    Inline::Strong(c) | Inline::Em(c) | Inline::Del(c) | Inline::Link { children: c, .. } => go(c, out),
                    Inline::Break => out.push('\n'),
                }
            }
        }
        let mut s = String::new();
        go(v, &mut s);
        s
    };
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut tops: Vec<std::ops::Range<usize>> = Vec::new();
    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph => c.inlines.push(Vec::new()),
                Tag::Heading { level, .. } => {
                    c.heading = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    });
                    c.inlines.push(Vec::new());
                }
                Tag::BlockQuote => c.blocks.push(Vec::new()),
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) if !l.is_empty() => Some(l.to_string()),
                        _ => None,
                    };
                    c.code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    c.list.push((start.is_some(), start.unwrap_or(1), Vec::new(), Vec::new()));
                    c.item_level.push(c.list.len() as u16 - 1);
                }
                Tag::Item => c.inlines.push(Vec::new()),
                Tag::Table(_) => c.table = Some((Vec::new(), Vec::new(), Vec::new(), true)),
                Tag::TableHead | Tag::TableRow => {
                    if let Some(t) = c.table.as_mut() {
                        t.2.clear();
                    }
                }
                Tag::TableCell => c.inlines.push(Vec::new()),
                Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } => {
                    if let Tag::Link { dest_url, .. } = &tag {
                        c.links.push(dest_url.to_string());
                    }
                    c.inlines.push(Vec::new());
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    let v = c.inlines.pop().unwrap_or_default();
                    // A paragraph inside a list item is part of the item.
                    if c.list.is_empty() {
                        c.blocks.last_mut().unwrap().push(Block::Paragraph(v));
                    } else if let Some(top) = c.inlines.last_mut() {
                        if !top.is_empty() {
                            top.push(Inline::Text(" ".into()));
                        }
                        top.extend(v);
                    }
                }
                TagEnd::Heading(_) => {
                    let v = c.inlines.pop().unwrap_or_default();
                    let depth = c.heading.take().unwrap_or(1);
                    c.blocks.last_mut().unwrap().push(Block::Heading { depth, inlines: v });
                }
                TagEnd::BlockQuote => {
                    let inner = c.blocks.pop().unwrap_or_default();
                    c.blocks.last_mut().unwrap().push(Block::Quote(inner));
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, t)) = c.code.take() {
                        c.blocks.last_mut().unwrap().push(Block::Code { lang, text: t.trim_end_matches('\n').to_owned() });
                    }
                }
                TagEnd::Item => {
                    let v = c.inlines.pop().unwrap_or_default();
                    let level = c.list.len() as u16 - 1;
                    if let Some(l) = c.list.last_mut() {
                        l.2.push(ListItem { level, inlines: v });
                        // Items of lists nested in this one come right after it.
                        let nested = std::mem::take(&mut l.3);
                        l.2.extend(nested);
                    }
                }
                TagEnd::List(_) => {
                    c.item_level.pop();
                    if let Some((ordered, start, items, _)) = c.list.pop() {
                        if c.list.is_empty() {
                            c.blocks.last_mut().unwrap().push(Block::List { ordered, start, items });
                        } else if let Some(parent) = c.list.last_mut() {
                            // Nested items follow their parent at a deeper level.
                            parent.3.extend(items);
                        }
                    }
                }
                TagEnd::TableCell => {
                    let v = c.inlines.pop().unwrap_or_default();
                    if let Some(t) = c.table.as_mut() {
                        t.2.push(plain(&v));
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = c.table.as_mut() {
                        t.0 = std::mem::take(&mut t.2);
                        t.3 = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = c.table.as_mut() {
                        let row = std::mem::take(&mut t.2);
                        t.1.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some((h, r, _, _)) = c.table.take() {
                        c.blocks.last_mut().unwrap().push(Block::Table { header: h, rows: r });
                    }
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                    let v = c.inlines.pop().unwrap_or_default();
                    let node = match end {
                        TagEnd::Emphasis => Inline::Em(v),
                        TagEnd::Strong => Inline::Strong(v),
                        TagEnd::Strikethrough => Inline::Del(v),
                        _ => Inline::Link { children: v, href: c.links.pop().unwrap_or_default() },
                    };
                    if let Some(top) = c.inlines.last_mut() {
                        top.push(node);
                    }
                }
                _ => {}
            },
            Event::Text(t) => match c.code.as_mut() {
                Some((_, buf)) => buf.push_str(&t),
                None => {
                    if let Some(top) = c.inlines.last_mut() {
                        top.push(Inline::Text(t.to_string()));
                    }
                }
            },
            Event::Code(t) => {
                if let Some(top) = c.inlines.last_mut() {
                    top.push(Inline::Code(t.to_string()));
                }
            }
            Event::SoftBreak => {
                if let Some(top) = c.inlines.last_mut() {
                    top.push(Inline::Text(" ".into()));
                }
            }
            Event::HardBreak => {
                if let Some(top) = c.inlines.last_mut() {
                    top.push(Inline::Break);
                }
            }
            Event::Rule => c.blocks.last_mut().unwrap().push(Block::Rule),
            Event::Html(h) | Event::InlineHtml(h) => c.blocks.last_mut().unwrap().push(Block::Html(h.to_string())),
            _ => {}
        }
        if c.blocks.len() == 1 && c.blocks[0].len() > tops.len() {
            tops.push(range);
        }
    }
    let blocks = c.blocks.pop().unwrap_or_default();
    // A blank line between two top-level blocks becomes a `Space` block (as marked's `space` token).
    let mut out = Vec::with_capacity(blocks.len() * 2);
    let mut first = true;
    for (b, r) in blocks.into_iter().zip(tops) {
        // Two newlines in the whitespace right before the block: a blank line separated it.
        let newlines = src[..r.start].chars().rev().take_while(|c| c.is_whitespace()).filter(|c| *c == '\n').count();
        if !first && newlines >= 2 {
            out.push(Block::Space);
        }
        first = false;
        out.push(b);
    }
    out
}

/// Colours of a markdown view.
#[derive(Clone)]
pub struct MarkdownTheme {
    /// Body text.
    pub fg: Paint,
    /// Secondary text: code-block line numbers and raw HTML.
    pub muted: Paint,
    /// Headings.
    pub heading: Paint,
    /// Link text.
    pub link: Paint,
    /// Strong text.
    pub bold: Paint,
    /// Emphasised text.
    pub italic: Paint,
    /// Inline code text.
    pub code_fg: Paint,
    /// Inline code chip background.
    pub code_bg: Paint,
    /// Code block background.
    pub code_block_bg: Paint,
    /// Left bar of block quotes.
    pub blockquote_border: Paint,
    /// List bullets and numbers.
    pub list_bullet: Paint,
    /// Background of the table header row.
    pub table_bg: Paint,
    /// Text of table header cells.
    pub table_header: Paint,
    /// Horizontal rules.
    pub hr: Paint,
    /// Struck-through text.
    pub del: Paint,
}

/// The headless defaults (`MD_DEFAULTS`): see [`CodeTheme`]'s default
/// for why `currentColor` becomes a fixed light grey.
impl Default for MarkdownTheme {
    fn default() -> Self {
        use crate::headless::inputs::paint;
        use vexart_core::Color;
        let fg = paint(Color::rgba(0xe4, 0xe4, 0xe7, 0xff));
        let clear = paint(Color::TRANSPARENT);
        MarkdownTheme {
            fg: fg.clone(),
            muted: clear.clone(),
            heading: fg.clone(),
            link: fg.clone(),
            bold: fg.clone(),
            italic: fg.clone(),
            code_fg: fg.clone(),
            code_bg: clear.clone(),
            code_block_bg: clear.clone(),
            blockquote_border: fg.clone(),
            list_bullet: fg.clone(),
            table_bg: clear,
            table_header: fg.clone(),
            hr: fg.clone(),
            del: fg,
        }
    }
}

struct Span {
    text: String,
    color: Paint,
    chip: Option<Paint>,
}

fn spans(inl: &[Inline], base: &Paint, th: &MarkdownTheme, out: &mut Vec<Span>) {
    for i in inl {
        match i {
            Inline::Text(t) => out.push(Span { text: t.clone(), color: base.clone(), chip: None }),
            Inline::Strong(c) => spans(c, &th.bold, th, out),
            Inline::Em(c) => spans(c, &th.italic, th, out),
            Inline::Del(c) => spans(c, &th.del, th, out),
            Inline::Link { children, .. } => spans(children, &th.link, th, out),
            Inline::Code(t) => out.push(Span { text: format!(" {t} "), color: th.code_fg.clone(), chip: Some(th.code_bg.clone()) }),
            Inline::Break => out.push(Span { text: "\n".into(), color: base.clone(), chip: None }),
        }
    }
}

fn span_row(inl: &[Inline], base: &Paint, th: &MarkdownTheme, size: f32) -> El {
    let mut v = Vec::new();
    spans(inl, base, th, &mut v);
    // One style run: an ordinary wrapping text node.
    if let [only] = &v[..] {
        if only.chip.is_none() {
            return text(only.text.clone()).size(size).color(wrap(&only.color)).width(pct(100.0));
        }
    }
    // Mixed styles: a wrapping row of word pieces. Each piece keeps its trailing space (a
    // wrapping text node would trim it), so the pieces read as one line of prose.
    let mut els: Vec<El> = Vec::new();
    for s in v {
        match s.chip {
            Some(bg) => els.push(boxed().bg(wrap(&bg)).radius(3.0).child(text(s.text).size(size).color(wrap(&s.color)).nowrap(true))),
            None => {
                let mut rest = s.text.as_str();
                while !rest.is_empty() {
                    let cut = rest.find(' ').map_or(rest.len(), |i| {
                        let tail = rest[i..].len() - rest[i..].trim_start_matches(' ').len();
                        i + tail
                    });
                    let (piece, tail) = rest.split_at(cut);
                    els.push(text(piece.to_owned()).size(size).color(wrap(&s.color)).nowrap(true));
                    rest = tail;
                }
            }
        }
    }
    boxed().row().wrap().width(pct(100.0)).children(els)
}

fn block(b: &Block, th: &MarkdownTheme, hl: &Option<Highlighter>, streaming: bool) -> El {
    match b {
        Block::Heading { depth, inlines } => {
            let size = [20.0, 18.0, 16.0, 15.0, 14.0, 14.0][(*depth as usize).clamp(1, 6) - 1];
            span_row(inlines, &th.heading, th, size).padding_xy(0.0, 4.0)
        }
        Block::Paragraph(inl) => span_row(inl, &th.fg, th, 14.0),
        Block::Code { lang, text } => {
            let content = text.clone();
            boxed().width(pct(100.0)).padding_xy(0.0, 4.0).child(code(
                move || content.clone(),
                CodeOpts {
                    language: lang.as_deref().map(language_alias),
                    highlighter: hl.clone(),
                    line_numbers: false,
                    streaming,
                    width: pct(100.0),
                    height: Dim::Auto,
                    theme: CodeTheme { bg: th.code_block_bg.clone(), fg: th.fg.clone(), line_number_fg: th.muted.clone(), radius: 6.0, padding: 10.0 },
                },
            ))
        }
        Block::Quote(inner) => {
            let ts = th.blockquote_border.clone();
            boxed()
                .column()
                .width(pct(100.0))
                .padding_xy(12.0, 4.0)
                .border(move || Border { width: 2.0, color: ts() })
                .children(inner.iter().map(|b| block(b, th, hl, streaming)).collect::<Vec<_>>())
        }
        Block::List { ordered, start, items } => {
            let mut counters: Vec<u64> = Vec::new();
            let rows: Vec<El> = items
                .iter()
                .map(|it| {
                    counters.truncate(it.level as usize + 1);
                    while counters.len() <= it.level as usize {
                        counters.push(*start);
                    }
                    let n = counters[it.level as usize];
                    counters[it.level as usize] += 1;
                    let prefix = if *ordered { format!("{n}. ") } else { "• ".to_owned() };
                    boxed().row().width(pct(100.0)).padding_xy(8.0 + 16.0 * it.level as f32, 0.0).children((
                        text(prefix).size(14.0).color(wrap(&th.list_bullet)).nowrap(true),
                        span_row(&it.inlines, &th.fg, th, 14.0),
                    ))
                })
                .collect();
            boxed().column().width(pct(100.0)).gap(2.0).padding_xy(0.0, 2.0).children(rows)
        }
        Block::Space => boxed().width(pct(100.0)).height(px(LINE_HEIGHT / 2.0)),
        Block::Rule => boxed().width(pct(100.0)).height(px(1.0)).bg(wrap(&th.hr)),
        Block::Html(h) => boxed().width(pct(100.0)).child(text(h.clone()).size(14.0).color(wrap(&th.muted))),
        Block::Table { header, rows } => {
            let cols = header.len();
            let mut widths = vec![0usize; cols];
            for (c, w) in widths.iter_mut().enumerate() {
                *w = header[c].chars().count();
                for r in rows {
                    *w = (*w).max(r.get(c).map_or(0, |s| s.chars().count()));
                }
            }
            let cell = |s: &str, c: usize, color: &Paint| {
                boxed().min_width(widths[c] as f32 * CHAR_WIDTH).padding_xy(8.0, 0.0).shrink(0.0).child(text(s.to_owned()).size(14.0).color(wrap(color)).nowrap(true))
            };
            let mut out: Vec<El> = vec![boxed().row().width(pct(100.0)).bg(wrap(&th.table_bg)).padding(4.0).children(header.iter().enumerate().map(|(c, h)| cell(h, c, &th.table_header)).collect::<Vec<_>>())];
            for r in rows {
                out.push(boxed().row().width(pct(100.0)).padding(4.0).children((0..cols).map(|c| cell(r.get(c).map_or("", String::as_str), c, &th.fg)).collect::<Vec<_>>()));
            }
            boxed().column().width(pct(100.0)).gap(1.0).padding_xy(0.0, 4.0).children(out)
        }
    }
}

fn language_alias(l: &str) -> String {
    match l.to_lowercase().as_str() {
        "ts" => "typescript".into(),
        "tsx" => "typescriptreact".into(),
        "js" => "javascript".into(),
        "jsx" => "javascriptreact".into(),
        "md" => "markdown".into(),
        "py" => "python".into(),
        "rb" => "ruby".into(),
        "sh" => "bash".into(),
        "yml" => "yaml".into(),
        other => other.to_owned(),
    }
}

/// A markdown view of `blocks` (width 100%, a column with 6px gaps).
pub fn markdown_view(blocks: &[Block], theme: &MarkdownTheme, highlighter: Option<Highlighter>, streaming: bool, width: Dim) -> El {
    let els: Vec<El> = blocks.iter().map(|b| block(b, theme, &highlighter, streaming)).collect();
    boxed().column().width(width).gap(6.0).children(els)
}

#[allow(dead_code)]
const _: (f32, Option<Color>) = (LINE_HEIGHT, None);
