//! (e) A routed two-page app with a loader and a path parameter.
//!
//! TypeScript before (`@vexart/app` router; data fetched inside the page):
//!
//! ```tsx
//! import { createResource, Show } from "solid-js"
//! import { createApp, createAppRouter, RouteOutlet, RouterProvider, useRouter } from "@vexart/app"
//! import { Button } from "@vexart/styled"
//!
//! const router = createAppRouter({
//!   routes: [
//!     { path: "/", component: Home },
//!     { path: "/users/:id", component: UserPage },
//!   ],
//! })
//!
//! function Home() {
//!   const r = useRouter()
//!   return (
//!     <box direction="column" gap={8}>
//!       <text>Home</text>
//!       <Button onPress={() => r.push("/users/7")}>Open user 7</Button>
//!     </box>
//!   )
//! }
//!
//! function UserPage(props: { params: { id: string } }) {
//!   const r = useRouter()
//!   const [user] = createResource(() => props.params.id, fetchUser)
//!   return (
//!     <box direction="column" gap={8}>
//!       <Show when={!user.loading} fallback={<text>Loading user {props.params.id}...</text>}>
//!         <text>User: {user()}</text>
//!       </Show>
//!       <Button onPress={() => r.back()}>Back</Button>
//!     </box>
//!   )
//! }
//!
//! await createApp(() => <RouterProvider router={router}><RouteOutlet /></RouterProvider>)
//! ```
//!
//! Idiom differences:
//!
//! * Routes are values: `route("users/:id")` is built with chained methods and there is no
//!   provider component. Each view receives `RouteProps { router }`, so a view reaches the router
//!   through its argument instead of `useRouter()`.
//! * `Route::load(loader, view)` replaces the `createResource` dance: the loader runs on a worker
//!   thread (so it must be `Send + Sync` and cannot touch signals), the optional
//!   `loading(...)` view shows meanwhile, an `Err` shows the `error(...)` view (with a retry
//!   callback) and the view receives the data as `Rc<T>`. The loader runs again when the params
//!   change.
//! * `router(routes).initial("/").build()` returns a `Router` (cheap `Clone`); `router.outlet()`
//!   is the element where the matched page goes.
//! * `props.param("id")` is reactive (tracks the route), so inside a `move ||` closure it updates
//!   when only the parameter changes.

use vexart_rs::framework::router::{route, router};
use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::style::*;
use vexart_rs::styled::button;
use vexart_rs::theme::tok;
use vexart_rs::{boxed, text, El};

/// The "backend": runs on a worker thread, so it takes no signals.
pub fn fetch_user(id: &str) -> Result<String, String> {
    match id {
        "7" => Ok("Ada Lovelace".to_owned()),
        other => Err(format!("no user {other}")),
    }
}

/// The view: the router's outlet inside a column.
pub fn view() -> El {
    let app = router([
        route("/").view(|props| {
            let (seven, nine) = (props.router.clone(), props.router.clone());
            boxed().column().gap(8.0).children((
                text("Home").color(tok(|t| t.foreground)),
                button("Open user 7").on_press(move || {
                    seven.push("/users/7");
                }),
                // The loader fails for this one: the route's error view shows.
                button("Open user 9").on_press(move || {
                    nine.push("/users/9");
                }),
            ))
        }),
        route("users/:id")
            .load(
                |params| fetch_user(&params["id"]),
                |props, name: std::rc::Rc<String>| {
                    let nav = props.router.clone();
                    let id = props.clone();
                    boxed().column().gap(8.0).children((
                        text(move || format!("User {}: {}", id.param("id"), name)).color(tok(|t| t.foreground)),
                        button("Back").on_press(move || {
                            nav.back();
                        }),
                    ))
                },
            )
            .loading(|props| text(move || format!("Loading user {}...", props.param("id"))).color(tok(|t| t.muted_foreground)))
            .error(|_props, info, _retry| text(format!("Failed: {}", info.message)).color(tok(|t| t.destructive))),
    ])
    .initial("/")
    .build();
    boxed().column().padding(16.0).width(px(360.0)).height(px(200.0)).child(app.outlet())
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("router"), |_| view()).expect("mount");
}
