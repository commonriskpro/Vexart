//! (f) Switching between the light and the dark theme.
//!
//! TypeScript before (`@vexart/styled` `setTheme`, `darkTheme` / `lightTheme`):
//!
//! ```ts
//! import { createSignal } from "solid-js"
//! import { Button, Card, CardContent, CardTitle, colors, darkTheme, lightTheme, setTheme } from "@vexart/styled"
//!
//! function Page() {
//!   const [dark, setDark] = createSignal(true)
//!   const toggle = () => {
//!     setDark(!dark())
//!     setTheme(dark() ? darkTheme : lightTheme)
//!   }
//!   return (
//!     <box backgroundColor={colors.background} padding={16}>
//!       <Card>
//!         <CardTitle>Themed card</CardTitle>
//!         <CardContent><Button onPress={toggle}>{dark() ? "Use light" : "Use dark"}</Button></CardContent>
//!       </Card>
//!     </box>
//!   )
//! }
//! ```
//!
//! Idiom differences:
//!
//! * The active theme is a signal (`theme::theme()`); `theme::set_theme(Theme::light())` writes
//!   it. Every styled component already reads its colours through it, so nothing is rebuilt:
//!   only the colour props repaint.
//! * Your own colours follow the theme with a *closure*: `.bg(tok(|t| t.background))`. A static
//!   `.bg(rgba(0x112233ff))` is fixed and ignores the theme, which is the usual migration
//!   surprise when a TypeScript `colors.background` constant was only "live" inside JSX.
//! * `theme::now()` reads the whole theme (tracked inside closures); `theme::tok` makes one
//!   reactive token.
//! * `set_theme` needs the app's reactive context: call it from an event handler or the view,
//!   not from another thread.

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{button, card, card_content, card_title};
use vexart_rs::theme::{self, tok, Theme};
use vexart_rs::{boxed, text, El};

/// The view: a page-coloured box with a card and the toggle button.
pub fn view() -> El {
    let dark = create_signal(true);
    boxed().padding(16.0).bg(tok(|t| t.background)).child(card().width(px(260.0)).children((
        card_title("Themed card"),
        card_content(text(move || if dark.get() { "Dark theme" } else { "Light theme" }.to_owned()).color(tok(|t| t.card_foreground))),
        card_content(button(move || if dark.get() { "Use light" } else { "Use dark" }.to_owned()).on_press(move || {
            let next = !dark.get_untracked();
            dark.set(next);
            theme::set_theme(if next { Theme::dark() } else { Theme::light() });
        })),
    )))
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("theme"), |_| view()).expect("mount");
}
