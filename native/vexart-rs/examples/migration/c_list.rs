//! (c) A list with selection and keyboard navigation inside a scrolling area.
//!
//! TypeScript before (`@vexart/headless` `List` / `useListNavigation` + `@vexart/styled`):
//!
//! ```ts
//! import { createSignal } from "solid-js"
//! import { List } from "@vexart/styled"
//!
//! const fruits = ["Apple", "Banana", "Cherry", "Date", "Elderberry", "Fig", "Grape", "Honeydew"]
//!
//! function Picker() {
//!   const [selected, setSelected] = createSignal<number | null>(null)
//!   const [opened, setOpened] = createSignal("")
//!   return (
//!     <box direction="column" gap={8}>
//!       <List items={fruits} selected={selected()} onSelectedChange={setSelected}
//!             onSelect={(i) => setOpened(fruits[i])} height={96} />
//!       <text>Highlighted: {selected() === null ? "none" : fruits[selected()!]}</text>
//!       <text>Opened: {opened()}</text>
//!     </box>
//!   )
//! }
//! ```
//!
//! Idiom differences:
//!
//! * Component state is a `Model<T>`: `Model::bound(signal)` two-way binds a signal (the
//!   TypeScript `value` + `onChange` pair), `Model::local(v)` is uncontrolled and
//!   `Model::controlled(get, set)` hands every change request to you. A bare `Signal<T>`
//!   converts with `.into()`/`Model::from` for most components, but `list` takes the `Model`
//!   explicitly.
//! * The styled `list` scrolls itself (`overflow-y`) and keeps the highlighted row in view; a
//!   headless `Nav` (`headless::nav::Nav`) is the same Up/Down/Home/End/PageUp/PageDown logic if
//!   you build your own list from `headless::collections::list`.
//! * Keys: Tab focuses the list, Up/Down (and `j`/`k`) move the selection, Enter calls
//!   `on_select`, a click selects and activates.

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::headless::Model;
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::list;
use vexart_rs::theme::tok;
use vexart_rs::{boxed, text, El};

/// The rows.
pub const FRUITS: [&str; 8] = ["Apple", "Banana", "Cherry", "Date", "Elderberry", "Fig", "Grape", "Honeydew"];

/// The view: the list plus two lines showing the highlighted and the opened row.
pub fn view() -> El {
    let selected = create_signal(None::<usize>);
    let opened = create_signal(String::new());
    let items: Vec<String> = FRUITS.iter().map(|s| s.to_string()).collect();
    boxed().column().gap(8.0).padding(16.0).width(px(260.0)).children((
        list(items, Model::bound(selected))
            .size(pct(100.0), px(96.0))
            .on_select(move |i| opened.set(FRUITS[i].to_owned())),
        text(move || format!("Highlighted: {}", selected.get().map_or("none", |i| FRUITS[i]))).color(tok(|t| t.foreground)),
        text(move || format!("Opened: {}", opened.get_clone())).color(tok(|t| t.foreground)),
    ))
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("list"), |_| view()).expect("mount");
}
