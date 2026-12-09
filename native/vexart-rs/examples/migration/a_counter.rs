//! (a) A counter with a styled button.
//!
//! TypeScript before (`@vexart/engine` + `@vexart/styled`, Solid signals):
//!
//! ```ts
//! import { createSignal } from "solid-js"
//! import { createApp } from "@vexart/app"
//! import { Button, Card, CardContent, CardTitle } from "@vexart/styled"
//!
//! function Counter() {
//!   const [count, setCount] = createSignal(0)
//!   return (
//!     <box padding={24}>
//!       <Card width={260}>
//!         <CardTitle>Counter</CardTitle>
//!         <CardContent>
//!           <text fontSize={14}>clicked {count()} times</text>
//!         </CardContent>
//!         <CardContent>
//!           <Button onPress={() => setCount((n) => n + 1)}>Click me</Button>
//!         </CardContent>
//!       </Card>
//!     </box>
//!   )
//! }
//!
//! await createApp(() => <Counter />)
//! ```
//!
//! Idiom differences, in the code below:
//!
//! * There is no JSX and no compiler: `view()` is an ordinary function that runs **once** and
//!   returns an [`El`] tree. Nothing re-runs the function; only the closures you pass for
//!   reactive props are re-evaluated.
//! * `createSignal` returns a getter/setter pair in Solid. Here `create_signal` returns one
//!   `Signal<T>` that is `Copy`, so it moves into any number of `move` closures without
//!   `.clone()`.
//! * In Solid `{count()}` inside JSX is made reactive by the compiler. Here a *static* value
//!   (`text("hi")`) never changes, and a *closure* (`text(move || ...)`) is tracked: it re-runs
//!   when a signal it `.get()`s changes.
//! * `.get()` subscribes the surrounding closure (like calling `count()` in Solid);
//!   `.get_untracked()` reads without subscribing (like `untrack(count)`). Event handlers do not
//!   need tracking, so they use `.get_untracked()`.

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{button, card, card_content, card_title};
use vexart_rs::{boxed, text, El};

/// The view: a card with the count and a button that increments it.
pub fn view() -> El {
    let count = create_signal(0u32);
    boxed().padding(24.0).child(card().width(px(260.0)).children((
        card_title("Counter"),
        // A closure: re-evaluated each time `count` changes, nothing else is rebuilt.
        card_content(text(move || format!("clicked {} times", count.get())).size(14.0)),
        // `count` is `Copy`, so `move` takes a copy and the signal stays usable everywhere.
        card_content(button("Click me").on_press(move || count.set(count.get_untracked() + 1))),
    )))
}

/// Run it in a terminal (`createApp` in TypeScript).
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("counter"), |_| view()).expect("mount");
}
