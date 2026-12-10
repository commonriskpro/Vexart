//! A utility-class mapper: `el.class("p-4 gap-2 rounded-lg bg-card hover:bg-accent")`.
//!
//! The TypeScript `className` resolver exists because JSX props are strings and need a table of
//! tokens; its cost there is a Map lookup per distinct string. In Rust the typed builder methods
//! (`.padding(16.0).gap(8.0)`) already exist and are checked by the compiler, so this mapper is
//! offered as an *ergonomic* layer for porting TypeScript views and for data-driven styling, not
//! as the recommended path:
//!
//! * each distinct class string is parsed **once** into a list of resolved operations and cached
//!   (thread-local, bounded like the TypeScript LRU at 2048 entries); applying a cached string
//!   is a loop over `Copy` operations with no allocation beyond the cache lookup;
//! * unknown tokens are collected (see [`diagnostics`]) instead of being silently dropped;
//! * theme colour tokens (`bg-card`, `text-muted-foreground`, `border-border`) are *reactive*
//!   (they read the theme signal), so a theme switch repaints. `hover:`/`focus:`/`active:`
//!   colour variants are stored as fixed paints by the engine's state-paint model, so they
//!   resolve against the theme *at the time the class is applied*.
//!
//! Numbers follow the TypeScript resolver: spacing `p-4` is 4 x 4 px, `[13]`/`[13px]` are
//! literal pixels, sizes `w-full`/`h-full` are 100 %, radii and font sizes use the same scales,
//! and `flex` means a column like the TypeScript `flex`.

use crate::style::{pct, px, rgba, Align, Border, Justify, Overflow, TextAlign};
use crate::ui::El;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use vexart_core::Color;

/// Entries kept before the cache is cleared (the TypeScript cache is bounded the same way).
pub const MAX_CACHE: usize = 2048;

#[derive(Clone, Copy, Debug)]
enum Paint {
    Fixed(Color),
    #[cfg(feature = "styled")]
    Token(fn(&crate::theme::Theme) -> Color, u8),
}

impl Paint {
    fn now(self) -> Color {
        match self {
            Paint::Fixed(c) => c,
            #[cfg(feature = "styled")]
            Paint::Token(f, a) => with_alpha(f(&crate::reactive::untrack(crate::theme::now)), a),
        }
    }
    fn reactive(self) -> impl Fn() -> Color + 'static {
        move || match self {
            Paint::Fixed(c) => c,
            #[cfg(feature = "styled")]
            Paint::Token(f, a) => with_alpha(f(&crate::theme::now()), a),
        }
    }
}

fn with_alpha(c: Color, pct: u8) -> Color {
    if pct >= 100 {
        return c;
    }
    Color::rgba(c.r, c.g, c.b, (c.a as u32 * pct as u32 / 100) as u8)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Base,
    Hover,
    Focus,
    Active,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Column,
    Row,
    Wrap,
    Flex1,
    Grow(f32),
    Shrink(f32),
    /// `flex-auto`, `flex-initial`, `flex-none`: grow and shrink together.
    Flex(f32, f32),
    Pad([f32; 4]),
    Margin([f32; 4]),
    Gap(f32),
    Width(crate::style::Dim),
    Height(crate::style::Dim),
    MinW(f32),
    MaxW(f32),
    MinH(f32),
    MaxH(f32),
    Items(Align),
    Justify(Justify),
    Radius(f32),
    Bg(Target, Paint),
    BorderColor(Target, Paint),
    BorderWidth(f32),
    TextColor(Target, Paint),
    Size(f32),
    Weight(u16),
    LineHeight(f32),
    Italic(bool),
    TextAlign(TextAlign),
    NoWrap,
    Opacity(f32),
    Overflow([Overflow; 2]),
    Hidden,
    Truncate,
    Z(i32),
    #[cfg(feature = "styled")]
    Shadow(&'static [crate::style::BoxShadow]),
}

/// A class string that did not resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// The offending token.
    pub token: String,
}

struct Parsed {
    ops: Vec<Op>,
    unknown: Vec<Diagnostic>,
}

thread_local! {
    static CACHE: RefCell<HashMap<String, Rc<Parsed>>> = RefCell::new(HashMap::new());
}

/// Forget every parsed string (call after changing what tokens mean, as `clearClassNameCache`).
pub fn clear_cache() {
    CACHE.with(|c| c.borrow_mut().clear());
}

/// Number of distinct strings currently cached.
pub fn cache_len() -> usize {
    CACHE.with(|c| c.borrow().len())
}

/// The tokens of `classes` that did not resolve.
pub fn diagnostics(classes: &str) -> Vec<Diagnostic> {
    parsed(classes).unknown.clone()
}

fn spacing(v: &str) -> Option<f32> {
    if let Some(n) = bracket(v) {
        return Some(n);
    }
    if v == "px" {
        return Some(1.0);
    }
    v.parse::<f32>().ok().filter(|n| n.is_finite()).map(|n| (n * 4.0).round())
}

fn bracket(v: &str) -> Option<f32> {
    let inner = v.strip_prefix('[')?.strip_suffix(']')?;
    inner.strip_suffix("px").unwrap_or(inner).parse::<f32>().ok().filter(|n| n.is_finite())
}

fn size(v: &str) -> Option<crate::style::Dim> {
    match v {
        "full" => Some(pct(100.0)),
        "grow" => Some(crate::style::grow()),
        "auto" | "fit" => Some(crate::style::Dim::Auto),
        _ => {
            if let Some(inner) = v.strip_prefix('[').and_then(|x| x.strip_suffix("]")).and_then(|x| x.strip_suffix('%')) {
                return inner.parse::<f32>().ok().map(pct);
            }
            spacing(v).map(px)
        }
    }
}

fn radius_of(v: &str) -> Option<f32> {
    Some(match v {
        "none" => 0.0,
        "sm" => 6.0,
        "" | "md" => 8.0,
        "lg" => 10.0,
        "xl" => 14.0,
        "2xl" => 18.0,
        "full" => 9999.0,
        _ => bracket(v)?,
    })
}

fn font_size(v: &str) -> Option<f32> {
    Some(match v {
        "xs" => 10.0,
        "sm" => 12.0,
        "base" => 14.0,
        "lg" => 16.0,
        "xl" => 20.0,
        "2xl" => 24.0,
        "3xl" => 30.0,
        "4xl" => 36.0,
        _ => bracket(v)?,
    })
}

fn font_weight(v: &str) -> Option<u16> {
    Some(match v {
        "normal" => 400,
        "medium" => 500,
        "semibold" => 600,
        "bold" => 700,
        _ => return None,
    })
}

fn hex(v: &str) -> Option<Color> {
    crate::style::hex(v.strip_prefix("[#")?.strip_suffix(']')?)
}

fn palette(name: &str) -> Option<Color> {
    let (family, shade) = name.rsplit_once('-')?;
    let row: [u32; 11] = match family {
        "zinc" => [0xfafafa, 0xf4f4f5, 0xe4e4e7, 0xd4d4d8, 0xa1a1aa, 0x71717a, 0x52525b, 0x3f3f46, 0x27272a, 0x18181b, 0x09090b],
        "slate" => [0xf8fafc, 0xf1f5f9, 0xe2e8f0, 0xcbd5e1, 0x94a3b8, 0x64748b, 0x475569, 0x334155, 0x1e293b, 0x0f172a, 0x020617],
        "neutral" => [0xfafafa, 0xf5f5f5, 0xe5e5e5, 0xd4d4d4, 0xa3a3a3, 0x737373, 0x525252, 0x404040, 0x262626, 0x171717, 0x0a0a0a],
        "red" => [0xfef2f2, 0xfee2e2, 0xfecaca, 0xfca5a5, 0xf87171, 0xef4444, 0xdc2626, 0xb91c1c, 0x991b1b, 0x7f1d1d, 0x450a0a],
        "amber" => [0xfffbeb, 0xfef3c7, 0xfde68a, 0xfcd34d, 0xfbbf24, 0xf59e0b, 0xd97706, 0xb45309, 0x92400e, 0x78350f, 0x451a03],
        "emerald" => [0xecfdf5, 0xd1fae5, 0xa7f3d0, 0x6ee7b7, 0x34d399, 0x10b981, 0x059669, 0x047857, 0x065f46, 0x064e3b, 0x022c22],
        "blue" => [0xeff6ff, 0xdbeafe, 0xbfdbfe, 0x93c5fd, 0x60a5fa, 0x3b82f6, 0x2563eb, 0x1d4ed8, 0x1e40af, 0x1e3a8a, 0x172554],
        "violet" => [0xf5f3ff, 0xede9fe, 0xddd6fe, 0xc4b5fd, 0xa78bfa, 0x8b5cf6, 0x7c3aed, 0x6d28d9, 0x5b21b6, 0x4c1d95, 0x2e1065],
        _ => return None,
    };
    let at = ["50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950"].iter().position(|s| *s == shade)?;
    Some(rgba(row[at] << 8 | 0xff))
}

#[cfg(feature = "styled")]
fn token_color(name: &str) -> Option<fn(&crate::theme::Theme) -> Color> {
    use crate::theme::Theme;
    Some(match name {
        "background" => |t: &Theme| t.background,
        "foreground" => |t: &Theme| t.foreground,
        "card" => |t: &Theme| t.card,
        "card-foreground" => |t: &Theme| t.card_foreground,
        "popover" => |t: &Theme| t.popover,
        "popover-foreground" => |t: &Theme| t.popover_foreground,
        "primary" => |t: &Theme| t.primary,
        "primary-foreground" => |t: &Theme| t.primary_foreground,
        "secondary" => |t: &Theme| t.secondary,
        "secondary-foreground" => |t: &Theme| t.secondary_foreground,
        "muted" => |t: &Theme| t.muted,
        "muted-foreground" => |t: &Theme| t.muted_foreground,
        "accent" => |t: &Theme| t.accent,
        "accent-foreground" => |t: &Theme| t.accent_foreground,
        "destructive" => |t: &Theme| t.destructive,
        "destructive-foreground" => |t: &Theme| t.destructive_foreground,
        "border" => |t: &Theme| t.border,
        "input" => |t: &Theme| t.input,
        "ring" => |t: &Theme| t.ring,
        "primary-hover" => |t: &Theme| t.primary_hover,
        "ring-subtle" => |t: &Theme| t.ring_subtle,
        _ => return None,
    })
}

fn color(name: &str) -> Option<Paint> {
    let (base, alpha) = match name.split_once('/') {
        Some((b, a)) => (b, a.parse::<u8>().ok().filter(|a| *a <= 100)?),
        None => (name, 100),
    };
    let fixed = |c: Color| Some(Paint::Fixed(with_alpha(c, alpha)));
    if let Some(c) = hex(base) {
        return fixed(c);
    }
    match base {
        "black" => return fixed(rgba(0x000000ff)),
        "white" => return fixed(rgba(0xffffffff)),
        "transparent" => return fixed(rgba(0x00000000)),
        _ => {}
    }
    #[cfg(feature = "styled")]
    if let Some(f) = token_color(base) {
        return Some(Paint::Token(f, alpha));
    }
    palette(base).and_then(fixed)
}

fn sides(v: [f32; 4], kind: &str) -> [f32; 4] {
    // `kind`: "", x, y, t, r, b, l; order is [top, right, bottom, left].
    let mut out = [0.0; 4];
    let on = |i: &[usize], out: &mut [f32; 4]| i.iter().for_each(|&k| out[k] = v[0]);
    match kind {
        "" => on(&[0, 1, 2, 3], &mut out),
        "x" => on(&[1, 3], &mut out),
        "y" => on(&[0, 2], &mut out),
        "t" => on(&[0], &mut out),
        "r" => on(&[1], &mut out),
        "b" => on(&[2], &mut out),
        _ => on(&[3], &mut out),
    }
    out
}

fn parse_token(raw: &str) -> Option<Op> {
    let (target, t) = if let Some(r) = raw.strip_prefix("hover:") {
        (Target::Hover, r)
    } else if let Some(r) = raw.strip_prefix("focus:") {
        (Target::Focus, r)
    } else if let Some(r) = raw.strip_prefix("active:") {
        (Target::Active, r)
    } else {
        (Target::Base, raw)
    };
    // Only colour tokens may carry a state prefix.
    let colour_only = target != Target::Base;
    if let Some(v) = t.strip_prefix("bg-") {
        return color(v).map(|c| Op::Bg(target, c));
    }
    if let Some(v) = t.strip_prefix("border-") {
        if let Some(c) = color(v) {
            return Some(Op::BorderColor(target, c));
        }
        if colour_only {
            return None;
        }
        return match v {
            "0" => Some(Op::BorderWidth(0.0)),
            "1" => Some(Op::BorderWidth(1.0)),
            "2" => Some(Op::BorderWidth(2.0)),
            "4" => Some(Op::BorderWidth(4.0)),
            "8" => Some(Op::BorderWidth(8.0)),
            _ => bracket(v).map(Op::BorderWidth),
        };
    }
    if colour_only {
        return t.strip_prefix("text-").and_then(color).map(|c| Op::TextColor(target, c));
    }
    Some(match t {
        "flex" | "flex-col" => Op::Column,
        "flex-row" => Op::Row,
        "flex-wrap" => Op::Wrap,
        "flex-1" => Op::Flex1,
        "flex-none" => Op::Flex(0.0, 0.0),
        "flex-auto" => Op::Flex(1.0, 1.0),
        "flex-initial" => Op::Flex(0.0, 1.0),
        "grow-0" => Op::Grow(0.0),
        "shrink" => Op::Shrink(1.0),
        "grow" => Op::Grow(1.0),
        "shrink-0" => Op::Shrink(0.0),
        "items-start" => Op::Items(Align::Start),
        "items-center" => Op::Items(Align::Center),
        "items-end" => Op::Items(Align::End),
        "items-stretch" => Op::Items(Align::Stretch),
        "justify-start" => Op::Justify(Justify::Start),
        "justify-center" => Op::Justify(Justify::Center),
        "justify-end" => Op::Justify(Justify::End),
        "justify-between" => Op::Justify(Justify::SpaceBetween),
        "justify-around" => Op::Justify(Justify::SpaceAround),
        "justify-evenly" => Op::Justify(Justify::SpaceEvenly),
        "border" => Op::BorderWidth(1.0),
        "text-left" => Op::TextAlign(TextAlign::Left),
        "text-center" => Op::TextAlign(TextAlign::Center),
        "text-right" => Op::TextAlign(TextAlign::Right),
        "italic" => Op::Italic(true),
        "not-italic" => Op::Italic(false),
        "truncate" => Op::Truncate,
        "whitespace-nowrap" => Op::NoWrap,
        "hidden" => Op::Hidden,
        "overflow-hidden" => Op::Overflow([Overflow::Hidden; 2]),
        "overflow-scroll" => Op::Overflow([Overflow::Scroll; 2]),
        "overflow-x-scroll" => Op::Overflow([Overflow::Scroll, Overflow::Visible]),
        "overflow-y-scroll" => Op::Overflow([Overflow::Visible, Overflow::Scroll]),
        _ => return parse_valued(t),
    })
}

fn parse_valued(t: &str) -> Option<Op> {
    for (prefix, kind) in [("px-", "x"), ("py-", "y"), ("pt-", "t"), ("pr-", "r"), ("pb-", "b"), ("pl-", "l"), ("p-", "")] {
        if let Some(v) = t.strip_prefix(prefix) {
            return spacing(v).map(|n| Op::Pad(sides([n, 0.0, 0.0, 0.0], kind)));
        }
    }
    for (prefix, kind) in [("mx-", "x"), ("my-", "y"), ("mt-", "t"), ("mr-", "r"), ("mb-", "b"), ("ml-", "l"), ("m-", "")] {
        if let Some(v) = t.strip_prefix(prefix) {
            return spacing(v).map(|n| Op::Margin(sides([n, 0.0, 0.0, 0.0], kind)));
        }
    }
    if let Some(v) = t.strip_prefix("gap-") {
        return spacing(v).map(Op::Gap);
    }
    if let Some(v) = t.strip_prefix("min-w-") {
        return spacing(v).map(Op::MinW);
    }
    if let Some(v) = t.strip_prefix("max-w-") {
        return spacing(v).map(Op::MaxW);
    }
    if let Some(v) = t.strip_prefix("min-h-") {
        return spacing(v).map(Op::MinH);
    }
    if let Some(v) = t.strip_prefix("max-h-") {
        return spacing(v).map(Op::MaxH);
    }
    if let Some(v) = t.strip_prefix("w-") {
        return size(v).map(Op::Width);
    }
    if let Some(v) = t.strip_prefix("h-") {
        return size(v).map(Op::Height);
    }
    if t == "rounded" {
        return Some(Op::Radius(8.0));
    }
    if let Some(v) = t.strip_prefix("rounded-") {
        return radius_of(v).map(Op::Radius);
    }
    if let Some(v) = t.strip_prefix("font-") {
        return font_weight(v).map(Op::Weight);
    }
    if let Some(v) = t.strip_prefix("text-") {
        if let Some(s) = font_size(v) {
            return Some(Op::Size(s));
        }
        return color(v).map(|c| Op::TextColor(Target::Base, c));
    }
    if let Some(v) = t.strip_prefix("leading-") {
        return match v {
            "none" => Some(Op::LineHeight(1.0)),
            "tight" => Some(Op::LineHeight(1.25)),
            "snug" => Some(Op::LineHeight(1.375)),
            "normal" => Some(Op::LineHeight(1.5)),
            "relaxed" => Some(Op::LineHeight(1.625)),
            "loose" => Some(Op::LineHeight(2.0)),
            _ => match v.parse::<u32>() {
                // Tailwind's numeric scale: `leading-6` is 24 px.
                Ok(n) if (3..=10).contains(&n) => Some(Op::LineHeight(n as f32 * 4.0)),
                Ok(_) => None,
                Err(_) => bracket(v).filter(|n| *n > 0.0).map(Op::LineHeight),
            },
        };
    }
    if let Some(v) = t.strip_prefix("z-") {
        return v.parse::<i32>().ok().map(Op::Z);
    }
    #[cfg(feature = "styled")]
    if let Some(v) = t.strip_prefix("shadow") {
        use crate::theme::{SHADOW_LG, SHADOW_MD, SHADOW_SM, SHADOW_XL, SHADOW_XS};
        return match v {
            "" | "-md" => Some(Op::Shadow(&SHADOW_MD)),
            "-xs" => Some(Op::Shadow(&SHADOW_XS)),
            "-sm" => Some(Op::Shadow(&SHADOW_SM)),
            "-lg" => Some(Op::Shadow(&SHADOW_LG)),
            "-xl" => Some(Op::Shadow(&SHADOW_XL)),
            "-none" => Some(Op::Shadow(&[])),
            _ => None,
        };
    }
    if let Some(v) = t.strip_prefix("opacity-") {
        return v.parse::<f32>().ok().filter(|n| n.is_finite()).map(|n| Op::Opacity((n / 100.0).clamp(0.0, 1.0)));
    }
    None
}

fn parsed(classes: &str) -> Rc<Parsed> {
    if let Some(p) = CACHE.with(|c| c.borrow().get(classes).cloned()) {
        return p;
    }
    let mut ops = Vec::new();
    let mut unknown = Vec::new();
    for tok in classes.split_whitespace() {
        match parse_token(tok) {
            Some(op) => ops.push(op),
            None => unknown.push(Diagnostic { token: tok.to_owned() }),
        }
    }
    let p = Rc::new(Parsed { ops, unknown });
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= MAX_CACHE {
            c.clear();
        }
        c.insert(classes.to_owned(), p.clone());
    });
    p
}

fn apply(el: El, op: Op) -> El {
    match op {
        Op::Column => el.column(),
        Op::Row => el.row(),
        Op::Wrap => el.wrap(),
        Op::Flex1 => el.flex(1.0),
        Op::Grow(v) => el.grow(v),
        Op::Shrink(v) => el.shrink(v),
        Op::Flex(g, sh) => el.grow(g).shrink(sh),
        Op::Pad(p) => el.padding_sides(p),
        Op::Margin(m) => el.margins(m),
        Op::Gap(g) => el.gap(g),
        Op::Width(d) => el.width(d),
        Op::Height(d) => el.height(d),
        Op::MinW(v) => el.min_width(v),
        Op::MaxW(v) => el.max_width(v),
        Op::MinH(v) => el.min_height(v),
        Op::MaxH(v) => el.max_height(v),
        Op::Items(a) => el.align(a),
        Op::Justify(j) => el.justify(j),
        Op::Radius(r) => el.radius(r),
        Op::Bg(Target::Base, p) => match p {
            Paint::Fixed(c) => el.bg(c),
            #[cfg(feature = "styled")]
            Paint::Token(..) => el.bg(p.reactive()),
        },
        Op::Bg(Target::Hover, p) => el.hover_bg(p.now()),
        Op::Bg(Target::Focus, p) => el.focus_bg(p.now()),
        Op::Bg(Target::Active, p) => el.active_bg(p.now()),
        Op::BorderColor(Target::Base, _) | Op::BorderWidth(_) => el, // resolved together in `class`
        Op::BorderColor(Target::Hover, p) => el.hover_border(p.now()),
        Op::BorderColor(Target::Focus, p) => el.focus_border(p.now()),
        Op::BorderColor(Target::Active, p) => el.active_border(p.now()),
        Op::TextColor(Target::Base, p) => match p {
            Paint::Fixed(c) => el.color(c),
            #[cfg(feature = "styled")]
            Paint::Token(..) => el.color(p.reactive()),
        },
        Op::TextColor(Target::Hover, p) => el.hover_color(p.now()),
        Op::TextColor(Target::Focus, p) => el.focus_color(p.now()),
        Op::TextColor(Target::Active, p) => el.active_color(p.now()),
        Op::Size(s) => el.size(s),
        Op::Weight(w) => el.weight(w),
        Op::LineHeight(_) => el, // resolved after the whole list, against the final font size
        Op::Italic(i) => el.italic(i),
        Op::TextAlign(a) => el.text_align(a),
        Op::NoWrap => el.nowrap(true),
        Op::Opacity(o) => el.opacity(o),
        Op::Overflow(o) => el.overflow(o),
        Op::Hidden => el.hidden(true),
        Op::Truncate => el.nowrap(true).ellipsis(true),
        Op::Z(z) => el.z(z),
        #[cfg(feature = "styled")]
        Op::Shadow(list) => el.shadows(list),
    }
}

impl El {
    /// Apply utility classes (see the [module docs](self)). Tokens apply in order, later ones
    /// override earlier ones; unknown tokens are ignored (see [`diagnostics`]).
    pub fn class(self, classes: &str) -> El {
        let p = parsed(classes);
        let el = p.ops.iter().fold(self, |el, op| apply(el, *op));
        // Line height: up to 4 is a multiple of the font size, above it pixels (what the TypeScript
        // engine did with `lineHeight`; `El::line_height` itself takes pixels). A multiple needs the
        // final size, so it waits for the whole list: `leading-normal text-sm` equals `text-sm leading-normal`.
        let el = match p.ops.iter().rev().find_map(|o| if let Op::LineHeight(l) = o { Some(*l) } else { None }) {
            Some(l) if l <= 4.0 => {
                let px = (el.tstyle.size * l).ceil();
                el.line_height(px)
            }
            Some(l) => el.line_height(l.ceil()),
            None => el,
        };
        // Border width and colour are one engine property: resolve the last of each together.
        let width = p.ops.iter().rev().find_map(|o| if let Op::BorderWidth(w) = o { Some(*w) } else { None });
        let paint = p.ops.iter().rev().find_map(|o| if let Op::BorderColor(Target::Base, c) = o { Some(*c) } else { None });
        let cur = el.style.border;
        match (width, paint) {
            (None, None) => el,
            (w, None) => {
                let b = Border { width: w.unwrap_or(0.0), color: cur.color };
                el.border(b)
            }
            (w, Some(Paint::Fixed(c))) => el.border(Border { width: w.unwrap_or(cur.width), color: c }),
            #[cfg(feature = "styled")]
            (w, Some(p @ Paint::Token(..))) => {
                let width = w.unwrap_or(cur.width);
                let f = p.reactive();
                el.border(move || Border { width, color: f() })
            }
        }
    }
}
