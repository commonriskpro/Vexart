//! Styled display components: badge, card, avatar, separator, progress, skeleton and the
//! typography scale.

use super::builders;
use crate::headless::display::progress_bar;
use crate::reactive::{IntoReactive, Reactive};
use crate::style::*;
use crate::theme::{self, font, radius, space, tok, weight};
use crate::ui::{boxed, text, El, IntoChildren};
use vexart_core::Color;

// ---- badge ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BadgeVariant {
    #[default]
    Default,
    Secondary,
    Outline,
    Destructive,
}

pub struct Badge {
    label: Reactive<String>,
    variant: BadgeVariant,
}

pub fn badge(label: impl IntoReactive<String>) -> Badge {
    Badge { label: label.into_reactive(), variant: BadgeVariant::Default }
}

impl Badge {
    pub fn variant(mut self, v: BadgeVariant) -> Self {
        self.variant = v;
        self
    }

    pub fn build(self) -> El {
        let v = self.variant;
        let ts = theme::theme();
        let pick = move |t: &theme::Theme| match v {
            BadgeVariant::Default => (t.primary, t.primary_foreground, None),
            BadgeVariant::Secondary => (t.secondary, t.secondary_foreground, None),
            BadgeVariant::Outline => (t.transparent, t.foreground, Some(t.border)),
            BadgeVariant::Destructive => (t.destructive, t.destructive_foreground, None),
        };
        boxed()
            .row()
            .align(Align::Center)
            .justify(Justify::Center)
            .gap(space::S1)
            .height(px(22.0))
            .padding_xy(space::S2_5, 0.0)
            .radius(radius::FULL)
            .bg(move || pick(&ts.get()).0)
            .border(move || match pick(&ts.get()).2 {
                Some(c) => Border { width: 1.0, color: c },
                None => Border::default(),
            })
            .child(text(self.label).size(font::XS).weight(weight::MEDIUM).color(move || pick(&ts.get()).1))
    }
}

// ---- card ----

#[derive(Default)]
pub struct Card {
    small: bool,
    width: Option<Dim>,
    children: Vec<El>,
}

pub fn card() -> Card {
    Card::default()
}

impl Card {
    /// The compact card (padding and gap 16 instead of 24).
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    pub fn width(mut self, w: Dim) -> Self {
        self.width = Some(w);
        self
    }
    pub fn child(mut self, c: impl Into<El>) -> Self {
        self.children.push(c.into());
        self
    }
    pub fn children(mut self, c: impl IntoChildren) -> Self {
        c.push_into(&mut self.children);
        self
    }

    pub fn build(self) -> El {
        let pad = if self.small { space::S4 } else { space::S6 };
        let el = boxed()
            .column()
            .gap(pad)
            .bg(tok(|t| t.card))
            .gradient(Some(theme::GRADIENT_CARD))
            .radius(radius::LG)
            .border({
                let ts = theme::theme();
                move || Border { width: 1.0, color: ts.get().border }
            })
            .padding_xy(0.0, pad)
            .shadows(&theme::SHADOW_MD)
            .children(self.children);
        match self.width {
            Some(w) => el.width(w),
            None => el,
        }
    }
}

pub fn card_header(children: impl IntoChildren) -> El {
    boxed().column().gap(space::S1_5).padding_xy(space::S6, 0.0).children(children)
}

pub fn card_title(t: impl IntoReactive<String>) -> El {
    text(t).color(tok(|t| t.card_foreground)).size(font::BASE).weight(weight::SEMIBOLD).line_height(font::BASE)
}

pub fn card_description(t: impl IntoReactive<String>) -> El {
    text(t).color(tok(|t| t.muted_foreground)).size(font::SM)
}

/// The card body. Like the TypeScript `VoidCardContent` it is a plain (row) box that shrinks to its
/// content, so a single child (usually a column) decides its width; use `.column()` on a child to stack.
pub fn card_content(children: impl IntoChildren) -> El {
    boxed().padding_xy(space::S6, 0.0).children(children)
}

pub fn card_footer(children: impl IntoChildren) -> El {
    boxed().row().align(Align::Center).gap(space::S2).padding_xy(space::S6, 0.0).children(children)
}

/// An action (button, icon) aligned to the top right of the card header (`VoidCardAction`).
pub fn card_action(children: impl IntoChildren) -> El {
    boxed().row().justify(Justify::End).align(Align::Start).children(children)
}

// ---- avatar ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AvatarSize {
    Sm,
    #[default]
    Default,
    Lg,
}

pub struct Avatar {
    name: String,
    size: AvatarSize,
    color: Option<Color>,
}

pub fn avatar(name: &str) -> Avatar {
    Avatar { name: name.to_owned(), size: AvatarSize::Default, color: None }
}

impl Avatar {
    pub fn size(mut self, s: AvatarSize) -> Self {
        self.size = s;
        self
    }
    pub fn color(mut self, c: Color) -> Self {
        self.color = Some(c);
        self
    }

    pub fn build(self) -> El {
        let (d, f) = match self.size {
            AvatarSize::Sm => (24.0, font::XS),
            AvatarSize::Default => (32.0, font::SM),
            AvatarSize::Lg => (40.0, font::BASE),
        };
        let initial: String = self.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let el = boxed().width(px(d)).height(px(d)).radius(d / 2.0).align(Align::Center).justify(Justify::Center);
        let el = match self.color {
            Some(c) => el.bg(c),
            None => el.bg(tok(|t| t.muted)),
        };
        el.child(text(initial).size(f).weight(weight::MEDIUM).color(tok(|t| t.foreground)))
    }
}

// ---- separator, skeleton, progress ----

pub fn separator() -> El {
    boxed().height(px(1.0)).width(grow()).bg(tok(|t| t.border))
}

pub fn separator_vertical() -> El {
    boxed().width(px(1.0)).height(grow()).bg(tok(|t| t.border))
}

pub struct Skeleton {
    width: Dim,
    height: Dim,
    radius: f32,
}

pub fn skeleton() -> Skeleton {
    Skeleton { width: grow(), height: px(16.0), radius: radius::MD }
}

impl Skeleton {
    pub fn width(mut self, w: Dim) -> Self {
        self.width = w;
        self
    }
    pub fn height(mut self, h: Dim) -> Self {
        self.height = h;
        self
    }
    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    pub fn build(self) -> El {
        boxed().width(self.width).height(self.height).radius(self.radius).bg(tok(|t| t.muted))
    }
}

pub struct Progress {
    value: Box<dyn Fn() -> f32>,
    max: f32,
    width: f32,
    height: f32,
}

pub fn progress(value: impl Fn() -> f32 + 'static) -> Progress {
    Progress { value: Box::new(value), max: 100.0, width: 220.0, height: 6.0 }
}

impl Progress {
    pub fn max(mut self, m: f32) -> Self {
        self.max = m;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }

    pub fn build(self) -> El {
        let Progress { value, max, width, height } = self;
        let ts = theme::theme();
        progress_bar(value, max, move |ctx| {
            let ratio = ctx.ratio.clone();
            boxed()
                .width(px(width))
                .height(px(height))
                .radius(radius::FULL)
                .bg(tok(|t| t.card))
                .border(move || Border { width: 1.0, color: ts.get().border })
                .child(boxed().width(move || pct(ratio() * 100.0)).height(px(height)).radius(radius::FULL).bg(tok(|t| t.primary)))
        })
    }
}

// ---- typography ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typo {
    H1,
    H2,
    H3,
    H4,
    P,
    Lead,
    Large,
    Small,
    Muted,
}

pub struct Type {
    kind: Typo,
    text: Reactive<String>,
    color: Option<Color>,
}

impl Type {
    pub fn color(mut self, c: Color) -> Self {
        self.color = Some(c);
        self
    }

    pub fn build(self) -> El {
        let (size, w, muted) = match self.kind {
            Typo::H1 => (font::XXXXL, Some(weight::BOLD), false),
            Typo::H2 => (font::XXXL, Some(weight::SEMIBOLD), false),
            Typo::H3 => (font::XL, Some(weight::SEMIBOLD), false),
            Typo::H4 => (font::LG, Some(weight::SEMIBOLD), false),
            Typo::P => (font::BASE, None, false),
            Typo::Lead => (font::XL, None, true),
            Typo::Large => (font::LG, Some(weight::SEMIBOLD), false),
            Typo::Small => (font::SM, Some(weight::MEDIUM), false),
            Typo::Muted => (font::SM, None, true),
        };
        let el = text(self.text).size(size);
        let el = match w {
            Some(w) => el.weight(w),
            None => el,
        };
        match (self.color, muted) {
            (Some(c), _) => el.color(c),
            (None, true) => el.color(tok(|t| t.muted_foreground)),
            (None, false) => el.color(tok(|t| t.foreground)),
        }
    }
}

macro_rules! typo {
    ($($name:ident => $kind:ident),*) => {$(
        pub fn $name(t: impl IntoReactive<String>) -> Type {
            Type { kind: Typo::$kind, text: t.into_reactive(), color: None }
        }
    )*};
}
typo!(h1 => H1, h2 => H2, h3 => H3, h4 => H4, p => P, lead => Lead, large => Large, small => Small, muted => Muted);

builders!(Badge, Card, Avatar, Skeleton, Progress, Type);
