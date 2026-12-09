//! Code view: lines of coloured tokens from a pluggable highlighter (the same contract as the
//! TypeScript `Highlighter`, synchronous), optional line numbers, a streaming mode that shows
//! plain text first and highlights after a 150 ms pause.

use super::inputs::{wrap, Paint};
use crate::dynamic::each;
use crate::reactive::{create_effect, create_signal, on_cleanup, ReadSignal};
use crate::style::*;
use crate::timers::{clear_timer, set_timeout};
use crate::ui::{boxed, text, El};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use vexart_core::Color;

pub const LINE_HEIGHT: f32 = 17.0;
pub const CHAR_WIDTH: f32 = 9.0;

/// A run of text and its colour (`None`: the theme foreground).
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub text: String,
    pub color: Option<Color>,
}

/// `(content, language) -> lines of tokens`.
pub type Highlighter = Rc<dyn Fn(&str, Option<&str>) -> Vec<Vec<Token>>>;

#[derive(Clone)]
pub struct CodeTheme {
    pub bg: Paint,
    pub fg: Paint,
    pub line_number_fg: Paint,
    pub radius: f32,
    pub padding: f32,
}

/// The headless defaults (`CODE_DEFAULTS`): transparent background, light text, no radius or
/// padding. The TypeScript defaults are all `currentColor`; Rust has no text colour inheritance,
/// so the foreground is a fixed light grey.
impl Default for CodeTheme {
    fn default() -> Self {
        let fg = crate::headless::inputs::paint(vexart_core::Color::rgba(0xe4, 0xe4, 0xe7, 0xff));
        CodeTheme { bg: crate::headless::inputs::paint(vexart_core::Color::TRANSPARENT), fg: fg.clone(), line_number_fg: fg, radius: 0.0, padding: 0.0 }
    }
}

pub struct CodeOpts {
    pub language: Option<String>,
    pub highlighter: Option<Highlighter>,
    pub line_numbers: bool,
    pub streaming: bool,
    pub width: Dim,
    pub height: Dim,
    pub theme: CodeTheme,
}

fn plain(content: &str) -> Vec<Vec<Token>> {
    content.split('\n').map(|l| vec![Token { text: l.to_owned(), color: None }]).collect()
}

/// The token lines of `content()`, recomputed when it changes.
pub fn code_tokens(content: impl Fn() -> String + 'static, language: Option<String>, highlighter: Option<Highlighter>, streaming: bool) -> ReadSignal<Vec<Vec<Token>>> {
    let tokens = create_signal(plain(&crate::reactive::untrack(&content)));
    let timer: Rc<Cell<Option<crate::timers::TimerId>>> = Rc::new(Cell::new(None));
    let effect_timer = timer.clone();
    create_effect(move || {
        let timer = effect_timer.clone();
        let c = content();
        let Some(h) = highlighter.clone() else {
            tokens.set(plain(&c));
            return;
        };
        if let Some(t) = timer.take() {
            clear_timer(t);
        }
        if streaming {
            tokens.set(plain(&c));
            let (lang, tm) = (language.clone(), timer.clone());
            timer.set(Some(set_timeout(Duration::from_millis(150), move || {
                tm.set(None);
                tokens.set(h(&c, lang.as_deref()));
            })));
        } else {
            tokens.set(h(&c, language.as_deref()));
        }
    });
    let tm = timer.clone();
    on_cleanup(move || {
        if let Some(t) = tm.take() {
            clear_timer(t);
        }
    });
    *tokens
}

/// A code block: one 17px row per line, tokens as text runs, an optional line-number gutter of
/// `(digits + 1) * 9` px.
pub fn code(content: impl Fn() -> String + 'static, opts: CodeOpts) -> El {
    let CodeOpts { language, highlighter, line_numbers, streaming, width, height, theme } = opts;
    let tokens = code_tokens(content, language, highlighter, streaming);
    let fg = theme.fg.clone();
    let lnfg = theme.line_number_fg.clone();
    let lines = each(
        move || (0..tokens.with(|t| t.len())).collect::<Vec<_>>(),
        |i| *i,
        move |i| {
            let (fg, lnfg) = (fg.clone(), lnfg.clone());
            let spans = each(
                move || (0..tokens.with(|t| t.get(i).map_or(0, Vec::len))).collect::<Vec<_>>(),
                |j| *j,
                {
                    let fg = fg.clone();
                    move |j| {
                        let f = fg.clone();
                        text(move || tokens.with(|t| t.get(i).and_then(|l| l.get(j)).map(|k: &Token| k.text.clone()).unwrap_or_default()))
                            .size(14.0)
                            .color(move || tokens.with(|t| t.get(i).and_then(|l| l.get(j)).and_then(|k: &Token| k.color)).unwrap_or_else(|| f()))
                            .nowrap(true)
                    }
                },
            )
            .row();
            let mut row = boxed().row().height(px(LINE_HEIGHT)).width(pct(100.0)).shrink(0.0);
            if line_numbers {
                row = row.child(
                    boxed()
                        .width(move || px(((tokens.with(|t| t.len()).to_string().len() + 1) as f32) * CHAR_WIDTH))
                        .child(
                            text(move || {
                                let n = tokens.with(|t| t.len()).to_string().len();
                                format!("{:>n$}", i + 1)
                            })
                            .size(14.0)
                            .color(wrap(&lnfg))
                            .nowrap(true),
                        ),
                );
            }
            row.child(spans)
        },
    )
    .column();
    // A line wider than the block scrolls sideways. (The TypeScript block squeezes the tokens of a
    // long line into the box and wraps them in the middle of a word, which reads as garbage.)
    boxed().column().width(width).height(height).radius(theme.radius).padding(theme.padding).bg(wrap(&theme.bg)).scroll_x().child(lines)
}
