//! Void design tokens and the runtime theme.
//!
//! `Theme` is a plain `Copy` struct of colour tokens. It lives in a signal provided through the
//! reactive context at the root scope, so every styled component reads it inside reactive
//! props (`tok(|t| t.card)`) and a `set_theme` call repaints them without rebuilding the tree.
//! Non-colour tokens (radius, spacing, font sizes, weights, shadows, glows, gradients) are
//! constants like in the TypeScript design system: only colours are themed.

use crate::reactive::{create_signal, Signal};
use crate::style::{rgba, BoxShadow, Glow, LinearGradient};
use sycamore_reactive::{provide_context, try_use_context, use_global_scope};
use vexart_core::Color;

#[derive(Debug, Clone, Copy, PartialEq)]
/// The colour tokens of one theme (dark, light or custom).
pub struct Theme {
    /// Page background.
    pub background: Color,
    /// Default text colour on the background.
    pub foreground: Color,
    /// Card and panel surface.
    pub card: Color,
    /// Text colour on cards.
    pub card_foreground: Color,
    /// Floating surface (menus, popovers, tooltips).
    pub popover: Color,
    /// Text colour on popovers.
    pub popover_foreground: Color,
    /// Main action fill (primary buttons, checked controls).
    pub primary: Color,
    /// Primary fill while hovered.
    pub primary_hover: Color,
    /// Text colour on primary fills.
    pub primary_foreground: Color,
    /// Secondary action fill.
    pub secondary: Color,
    /// Text colour on secondary fills.
    pub secondary_foreground: Color,
    /// Subdued surface (inputs, tracks, skeletons).
    pub muted: Color,
    /// Subdued text colour (hints, captions).
    pub muted_foreground: Color,
    /// Hover and selection highlight surface.
    pub accent: Color,
    /// Text colour on accent surfaces.
    pub accent_foreground: Color,
    /// Danger action and error colour.
    pub destructive: Color,
    /// Text colour on destructive fills.
    pub destructive_foreground: Color,
    /// Default one-pixel border colour.
    pub border: Color,
    /// Border colour of form inputs.
    pub input: Color,
    /// Focus ring colour.
    pub ring: Color,
    /// Translucent focus ring used for soft halos.
    pub ring_subtle: Color,
    /// Fully transparent colour.
    pub transparent: Color,
}

impl Theme {
    /// The default dark theme (the void tokens).
    pub const fn dark() -> Theme {
        Theme {
            background: rgba(0x09090bff),
            foreground: rgba(0xfafafaff),
            card: rgba(0x121216ff),
            card_foreground: rgba(0xfafafaff),
            popover: rgba(0x16161cd9),
            popover_foreground: rgba(0xfafafaff),
            primary: rgba(0xf4f4f5ff),
            primary_hover: rgba(0xffffffff),
            primary_foreground: rgba(0x09090bff),
            secondary: rgba(0x1f1f26ff),
            secondary_foreground: rgba(0xe4e4e7ff),
            muted: rgba(0x18181eff),
            muted_foreground: rgba(0xa1a1aaff),
            accent: rgba(0x272730ff),
            accent_foreground: rgba(0xfafafaff),
            destructive: rgba(0xef4444ff),
            destructive_foreground: rgba(0xfafafaff),
            border: rgba(0xffffff1f),
            input: rgba(0xffffff29),
            ring: rgba(0xa1a1aaff),
            ring_subtle: rgba(0xa1a1aa66),
            transparent: rgba(0x00000000),
        }
    }

    /// The light preset.
    pub const fn light() -> Theme {
        Theme {
            background: rgba(0xffffffff),
            foreground: rgba(0x0a0a0aff),
            card: rgba(0xf5f5f5ff),
            card_foreground: rgba(0x0a0a0aff),
            popover: rgba(0xf5f5f5ff),
            popover_foreground: rgba(0x0a0a0aff),
            primary: rgba(0x171717ff),
            primary_hover: rgba(0x000000ff),
            primary_foreground: rgba(0xfafafaff),
            secondary: rgba(0xf0f0f0ff),
            secondary_foreground: rgba(0x171717ff),
            muted: rgba(0xf0f0f0ff),
            muted_foreground: rgba(0x737373ff),
            accent: rgba(0xf0f0f0ff),
            accent_foreground: rgba(0x171717ff),
            destructive: rgba(0xdc2626ff),
            destructive_foreground: rgba(0xfafafaff),
            border: rgba(0x00000020),
            input: rgba(0x00000026),
            ring: rgba(0x0a0a0aff),
            ring_subtle: rgba(0x0a0a0a80),
            transparent: rgba(0x00000000),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Theme::dark()
    }
}

/// The theme signal of the running app, created on first use at the root scope.
pub fn theme() -> Signal<Theme> {
    if let Some(s) = try_use_context::<Signal<Theme>>() {
        return s;
    }
    use_global_scope().run_in(|| {
        let s = create_signal(Theme::dark());
        provide_context(s);
        s
    })
}

/// Switch the active theme: every subscribed prop repaints, nothing is rebuilt.
pub fn set_theme(t: Theme) {
    theme().set(t);
}

/// A reactive colour token: `bg(tok(|t| t.card))`.
pub fn tok(f: fn(&Theme) -> Color) -> impl Fn() -> Color + 'static {
    let s = theme();
    move || f(&s.get())
}

/// Current value of a token, tracked by the surrounding effect.
pub fn now() -> Theme {
    theme().get()
}

// ---- scales (constants shared by all themes) ----

/// Corner radii in pixels.
pub mod radius {
    /// Corner radius, 6.0 px.
    pub const SM: f32 = 6.0;
    /// Corner radius, 8.0 px.
    pub const MD: f32 = 8.0;
    /// Corner radius, 10.0 px.
    pub const LG: f32 = 10.0;
    /// Corner radius, 14.0 px.
    pub const XL: f32 = 14.0;
    /// Corner radius, 18.0 px.
    pub const XXL: f32 = 18.0;
    /// Corner radius, fully rounded (pill or circle).
    pub const FULL: f32 = 9999.0;
}

/// Spacing scale in pixels (S1 = 4, steps follow the Tailwind scale).
pub mod space {
    /// Spacing of 1.0 px.
    pub const PX: f32 = 1.0;
    /// Spacing of 2.0 px.
    pub const S0_5: f32 = 2.0;
    /// Spacing of 4.0 px.
    pub const S1: f32 = 4.0;
    /// Spacing of 6.0 px.
    pub const S1_5: f32 = 6.0;
    /// Spacing of 8.0 px.
    pub const S2: f32 = 8.0;
    /// Spacing of 10.0 px.
    pub const S2_5: f32 = 10.0;
    /// Spacing of 12.0 px.
    pub const S3: f32 = 12.0;
    /// Spacing of 14.0 px.
    pub const S3_5: f32 = 14.0;
    /// Spacing of 16.0 px.
    pub const S4: f32 = 16.0;
    /// Spacing of 20.0 px.
    pub const S5: f32 = 20.0;
    /// Spacing of 24.0 px.
    pub const S6: f32 = 24.0;
    /// Spacing of 28.0 px.
    pub const S7: f32 = 28.0;
    /// Spacing of 32.0 px.
    pub const S8: f32 = 32.0;
    /// Spacing of 36.0 px.
    pub const S9: f32 = 36.0;
    /// Spacing of 40.0 px.
    pub const S10: f32 = 40.0;
}

/// Font sizes in pixels.
pub mod font {
    /// Font size of 10.0 px.
    pub const XS: f32 = 10.0;
    /// Font size of 12.0 px.
    pub const SM: f32 = 12.0;
    /// Font size of 14.0 px.
    pub const BASE: f32 = 14.0;
    /// Font size of 16.0 px.
    pub const LG: f32 = 16.0;
    /// Font size of 20.0 px.
    pub const XL: f32 = 20.0;
    /// Font size of 24.0 px.
    pub const XXL: f32 = 24.0;
    /// Font size of 30.0 px.
    pub const XXXL: f32 = 30.0;
    /// Font size of 36.0 px.
    pub const XXXXL: f32 = 36.0;
}

/// Font weights (CSS numeric scale).
pub mod weight {
    /// Font weight 400.
    pub const NORMAL: u16 = 400;
    /// Font weight 500.
    pub const MEDIUM: u16 = 500;
    /// Font weight 600.
    pub const SEMIBOLD: u16 = 600;
    /// Font weight 700.
    pub const BOLD: u16 = 700;
}

const fn sh(dy: f32, blur: f32, color: u32) -> BoxShadow {
    BoxShadow { dx: 0.0, dy, blur, color: rgba(color) }
}

/// Box shadow layers for the xs elevation.
pub const SHADOW_XS: [BoxShadow; 1] = [sh(1.0, 2.0, 0x0000004d)];
/// Box shadow layers for the sm elevation.
pub const SHADOW_SM: [BoxShadow; 2] = [sh(1.0, 3.0, 0x00000066), sh(1.0, 2.0, 0x0000004d)];
/// Box shadow layers for the md elevation.
pub const SHADOW_MD: [BoxShadow; 2] = [sh(4.0, 6.0, 0x00000066), sh(2.0, 4.0, 0x0000004d)];
/// Box shadow layers for the lg elevation.
pub const SHADOW_LG: [BoxShadow; 2] = [sh(10.0, 15.0, 0x0000004d), sh(4.0, 6.0, 0x00000033)];
/// Box shadow layers for the xl elevation.
pub const SHADOW_XL: [BoxShadow; 2] = [sh(20.0, 25.0, 0x0000004d), sh(8.0, 10.0, 0x00000033)];

/// Glow preset: ring.
pub const GLOW_RING: Glow = Glow { radius: 6.0, color: rgba(0x73737380), intensity: 40.0 };
/// Glow preset: destructive.
pub const GLOW_DESTRUCTIVE: Glow = Glow { radius: 6.0, color: rgba(0xdc262680), intensity: 40.0 };
/// Glow preset: success.
pub const GLOW_SUCCESS: Glow = Glow { radius: 6.0, color: rgba(0x22c55e80), intensity: 40.0 };
/// Glow preset: ambient.
pub const GLOW_AMBIENT: Glow = Glow { radius: 12.0, color: rgba(0xffffff0d), intensity: 25.0 };
/// Glow preset: primary.
pub const GLOW_PRIMARY: Glow = Glow { radius: 8.0, color: rgba(0xffffff26), intensity: 35.0 };

const fn lin(from: u32, to: u32) -> LinearGradient {
    LinearGradient { from: rgba(from), to: rgba(to), angle: 180.0 }
}
/// Vertical linear gradient preset for card.
pub const GRADIENT_CARD: LinearGradient = lin(0x18181fff, 0x101014ff);
/// Vertical linear gradient preset for glass.
pub const GRADIENT_GLASS: LinearGradient = lin(0x202029e6, 0x131318d9);
/// Vertical linear gradient preset for primary button.
pub const GRADIENT_PRIMARY_BUTTON: LinearGradient = lin(0xffffffff, 0xe4e4e7ff);
/// Vertical linear gradient preset for secondary button.
pub const GRADIENT_SECONDARY_BUTTON: LinearGradient = lin(0x2a2a35ff, 0x1c1c24ff);
/// Vertical linear gradient preset for destructive button.
pub const GRADIENT_DESTRUCTIVE_BUTTON: LinearGradient = lin(0xf87171ff, 0xdc2626ff);
/// Vertical linear gradient preset for subtle.
pub const GRADIENT_SUBTLE: LinearGradient = lin(0x16161dff, 0x0e0e13ff);

/// Bright top-edge rim colour for glass surfaces.
pub const BORDER_RIM_TOP: Color = rgba(0xffffff2e);
/// Faint hairline border colour.
pub const BORDER_HAIRLINE: Color = rgba(0xffffff14);
/// Rim colour around glass panels.
pub const BORDER_GLASS_RIM: Color = rgba(0xffffff29);
