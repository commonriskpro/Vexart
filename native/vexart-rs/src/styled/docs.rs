//! Styled code, markdown and diff views.

use super::builders;
use crate::dynamic::each;
use crate::headless::code::{code as h_code, CodeOpts, CodeTheme, Highlighter};
use crate::headless::diff::{diff_view, parse_diff, DiffTheme};
use crate::headless::inputs::Paint;
use crate::headless::markdown::{markdown_view, parse_markdown, MarkdownTheme};
use crate::style::*;
use crate::theme::{self, radius, space};
use crate::ui::El;
use std::rc::Rc;
use vexart_core::Color;

fn paint(f: fn(&theme::Theme) -> Color) -> Paint {
    Rc::new(theme::tok(f))
}

/// Code block with optional syntax highlighting; build it with `code`.
pub struct Code {
    content: Rc<dyn Fn() -> String>,
    language: Option<String>,
    highlighter: Option<Highlighter>,
    line_numbers: bool,
    streaming: bool,
    width: Dim,
    height: Dim,
}

/// A code block showing the reactive `content`.
pub fn code(content: impl Fn() -> String + 'static) -> Code {
    Code { content: Rc::new(content), language: None, highlighter: None, line_numbers: false, streaming: false, width: Dim::Auto, height: Dim::Auto }
}

impl Code {
    /// Sets the language used for highlighting.
    pub fn language(mut self, l: &str) -> Self {
        self.language = Some(l.to_owned());
        self
    }
    /// Sets the syntax highlighter (none renders plain text).
    pub fn highlighter(mut self, h: Highlighter) -> Self {
        self.highlighter = Some(h);
        self
    }
    /// Shows a line number gutter (default false).
    pub fn line_numbers(mut self, on: bool) -> Self {
        self.line_numbers = on;
        self
    }
    /// Show plain text immediately and highlight 150 ms after the content stops changing.
    pub fn streaming(mut self, on: bool) -> Self {
        self.streaming = on;
        self
    }
    /// Block width.
    pub fn width(mut self, w: Dim) -> Self {
        self.width = w;
        self
    }
    /// Block height.
    pub fn height(mut self, h: Dim) -> Self {
        self.height = h;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let c = self.content;
        h_code(
            move || c(),
            CodeOpts {
                language: self.language,
                highlighter: self.highlighter,
                line_numbers: self.line_numbers,
                streaming: self.streaming,
                width: self.width,
                height: self.height,
                theme: CodeTheme { bg: paint(|t| t.card), fg: paint(|t| t.foreground), line_number_fg: paint(|t| t.muted_foreground), radius: radius::MD, padding: space::S3 },
            },
        )
    }
}

/// Rendered markdown document; build it with `markdown`.
pub struct Markdown {
    content: Rc<dyn Fn() -> String>,
    highlighter: Option<Highlighter>,
    streaming: bool,
    width: Dim,
}

/// A markdown document rendering the reactive `content`.
pub fn markdown(content: impl Fn() -> String + 'static) -> Markdown {
    Markdown { content: Rc::new(content), highlighter: None, streaming: false, width: pct(100.0) }
}

impl Markdown {
    /// Sets the syntax highlighter (none renders plain text).
    pub fn highlighter(mut self, h: Highlighter) -> Self {
        self.highlighter = Some(h);
        self
    }
    /// Shows plain text first and highlights once the content settles (for streamed content).
    pub fn streaming(mut self, on: bool) -> Self {
        self.streaming = on;
        self
    }
    /// Document width (100% by default).
    pub fn width(mut self, w: Dim) -> Self {
        self.width = w;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let Markdown { content, highlighter, streaming, width } = self;
        let th = MarkdownTheme {
            fg: paint(|t| t.foreground),
            muted: paint(|t| t.muted_foreground),
            heading: paint(|t| t.foreground),
            link: paint(|t| t.ring),
            bold: paint(|t| t.foreground),
            italic: paint(|t| t.muted_foreground),
            code_fg: paint(|t| t.foreground),
            code_bg: paint(|t| t.muted),
            code_block_bg: paint(|t| t.card),
            blockquote_border: paint(|t| t.border),
            list_bullet: paint(|t| t.ring),
            table_bg: paint(|t| t.card),
            table_header: paint(|t| t.foreground),
            hr: paint(|t| t.border),
            del: paint(|t| t.muted_foreground),
        };
        // One child per distinct content: a change rebuilds the blocks.
        each(move || vec![content()], |s| s.clone(), move |src| markdown_view(&parse_markdown(&src), &th, highlighter.clone(), streaming, width)).column()
    }
}

/// Unified diff view; build it with `diff`.
pub struct Diff {
    text: String,
    line_numbers: bool,
    width: Dim,
}

/// A unified diff view of `text`.
pub fn diff(text: &str) -> Diff {
    Diff { text: text.to_owned(), line_numbers: true, width: pct(100.0) }
}

impl Diff {
    /// Shows old and new line number gutters (default true).
    pub fn line_numbers(mut self, on: bool) -> Self {
        self.line_numbers = on;
        self
    }
    /// View width (100% by default).
    pub fn width(mut self, w: Dim) -> Self {
        self.width = w;
        self
    }

    /// Builds the element tree.
    pub fn build(self) -> El {
        let th = DiffTheme {
            fg: paint(|t| t.foreground),
            muted: paint(|t| t.muted_foreground),
            bg: paint(|t| t.card),
            radius: radius::MD,
            added_bg: rgba(0x1a3a1aff),
            removed_bg: rgba(0x3a1a1aff),
            context_bg: rgba(0x00000000),
            added_sign: rgba(0x4ec94eff),
            removed_sign: rgba(0xe05050ff),
            line_number_fg: paint(|t| t.muted_foreground),
            line_number_bg: paint(|t| t.card),
            header_bg: paint(|t| t.muted),
            header_fg: paint(|t| t.foreground),
            line_padding: space::S2,
        };
        diff_view(&parse_diff(&self.text), self.line_numbers, self.width, &th)
    }
}

builders!(Code, Markdown, Diff);
