//! (g) Async data with loading, error and retry states.
//!
//! TypeScript before (`@vexart/engine` `useQuery`):
//!
//! ```tsx
//! import { Show } from "solid-js"
//! import { useQuery } from "@vexart/engine"
//! import { Button } from "@vexart/styled"
//!
//! function Weather(props: { fail: () => boolean }) {
//!   const q = useQuery(async () => {
//!     if (props.fail()) throw new Error("network down")
//!     return "21 C, clear"
//!   })
//!   return (
//!     <box direction="column" gap={8}>
//!       <Show when={q.loading()}><text>Loading...</text></Show>
//!       <Show when={q.error()}>
//!         {(e) => (
//!           <box direction="column" gap={8}>
//!             <text color={colors.destructive}>Error: {e().message}</text>
//!             <Button onPress={() => q.refetch()}>Retry</Button>
//!           </box>
//!         )}
//!       </Show>
//!       <text>{q.data() ? `Weather: ${q.data()}` : ""}</text>
//!     </box>
//!   )
//! }
//! ```
//!
//! Idiom differences:
//!
//! * The fetch function is synchronous Rust returning `Result<T, String>` and runs on a **worker
//!   thread**: it must be `Fn + Send + Sync + 'static`. It cannot read a `Signal` (signals belong
//!   to the app thread); share state with it through `Arc<Atomic*>` / `Arc<Mutex<_>>` instead.
//!   There is no `async`/`await` and no runtime.
//! * `use_query` returns `Query<T>` with `data`, `loading` and `error` as `Signal`s (the
//!   TypeScript accessors) and a `refetch()` method. The errors are `String`, not `Error`.
//! * `Query` is not `Copy` (it holds the refetch callback); put it in an `Rc` to share it between
//!   the view's closures, or copy the three signals out and keep only `refetch` in the `Rc`.
//! * `show(when, then)` is the `<Show>`: the child is built when `when()` turns true and is
//!   destroyed when it turns false.
//! * Results are delivered on the app thread by the run loop (`tasks::run_ready`), so signals
//!   are only ever touched from one thread.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use vexart_rs::data::{use_query, QueryOptions};
use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::style::*;
use vexart_rs::styled::button;
use vexart_rs::theme::tok;
use vexart_rs::{boxed, show, text, El};

/// The "network": fails while `down` is set.
pub fn fetch_weather(down: &AtomicBool) -> Result<String, String> {
    if down.load(Ordering::SeqCst) {
        return Err("network down".to_owned());
    }
    Ok("21 C, clear".to_owned())
}

/// The view over an externally controlled switch (a test or a "go offline" toggle flips `down`).
pub fn view_with(down: Arc<AtomicBool>) -> El {
    let query = Rc::new(use_query(move || fetch_weather(&down), QueryOptions::default()));
    let (data, loading, error) = (query.data, query.loading, query.error);
    let again = query.clone();
    boxed().column().gap(8.0).padding(16.0).width(px(320.0)).children((
        show(move || loading.get(), || text("Loading...").color(tok(|t| t.muted_foreground))),
        show(
            move || error.get_clone().is_some(),
            move || {
                let again = again.clone();
                boxed().column().gap(8.0).children((
                    text(move || format!("Error: {}", error.get_clone().unwrap_or_default())).color(tok(|t| t.destructive)),
                    button("Retry").on_press(move || again.refetch()),
                ))
            },
        ),
        text(move || data.get_clone().map(|d| format!("Weather: {d}")).unwrap_or_default()).color(tok(|t| t.foreground)),
    ))
}

/// The view with a network that is up.
pub fn view() -> El {
    view_with(Arc::new(AtomicBool::new(false)))
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("async"), |_| view()).expect("mount");
}
