//! (b) A form: text input, validation, submit.
//!
//! TypeScript before (`@vexart/headless` form state + `@vexart/styled` input):
//!
//! ```ts
//! import { createSignal, Show } from "solid-js"
//! import { createForm } from "@vexart/headless"
//! import { Button, Input } from "@vexart/styled"
//!
//! function Signup() {
//!   const [done, setDone] = createSignal("")
//!   const form = createForm({
//!     initialValues: { name: "" },
//!     validate: { name: (v) => (v.trim() === "" ? "Name is required" : undefined) },
//!     onSubmit: (values) => setDone(`Hello, ${values.name}!`),
//!   })
//!   return (
//!     <box direction="column" gap={8}>
//!       <Input value={form.field("name").value()} onChange={(v) => form.setValue("name", v)}
//!              onSubmit={() => form.submit()} placeholder="Your name" />
//!       <Show when={form.field("name").error()}>
//!         {(err) => <text color={colors.destructive}>{err()}</text>}
//!       </Show>
//!       <Button onPress={() => form.submit()}>Save</Button>
//!       <text>{done()}</text>
//!     </box>
//!   )
//! }
//! ```
//!
//! Idiom differences:
//!
//! * `form()` is a builder: declare fields and validators, then `build(on_submit)`. Validators
//!   are `Fn(&str, &HashMap) -> Option<String>` (`Some(message)` means invalid), like returning
//!   a string or `undefined`.
//! * Each field exposes plain `Signal`s (`value`, `error`, `touched`), which are `Copy` and can be
//!   handed straight to `input(...)` (a `Signal<String>` converts into the input's `Model`).
//! * The `Form` itself is not `Copy` (it owns `Rc`s): clone it once per closure that needs it.
//! * No `<Show>`: an error text bound to the error signal simply renders an empty string when
//!   there is no error.

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::headless::form::form;
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{button, input};
use vexart_rs::theme::tok;
use vexart_rs::{boxed, text, El};

/// The view: an input, its error, a save button and the submitted result.
pub fn view() -> El {
    let done = create_signal(String::new());
    let f = form()
        .validated("name", "", |value, _all| value.trim().is_empty().then(|| "Name is required".to_owned()))
        .build(move |values| done.set(format!("Hello, {}!", values["name"])));
    let name = f.field("name");
    let (on_enter, on_save) = (f.clone(), f.clone());
    boxed().column().gap(8.0).padding(16.0).width(px(320.0)).children((
        input(name.value).placeholder("Your name").on_submit(move |_text| on_enter.submit()),
        text(move || name.error.get_clone().unwrap_or_default()).size(12.0).color(tok(|t| t.destructive)),
        button("Save").on_press(move || on_save.submit()),
        text(move || done.get_clone()).size(14.0).color(tok(|t| t.foreground)),
    ))
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("form"), |_| view()).expect("mount");
}
