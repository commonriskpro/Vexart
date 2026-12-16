# Migrating an app from the TypeScript API to the Rust frontend

The TypeScript/JSX frontend (`@vexart/engine`, `@vexart/headless`, `@vexart/styled`, `@vexart/app`, Solid JSX, Bun)
was removed in [DEC-017](decisions/DEC-017-typescript-frontend-removed.md); the last commit that contains it is
`0b1c4cc`. The only frontend is `vexart-rs` (`native/vexart-rs`) over `vexart-core`. This guide is for a person or
an agent porting an application written against the old API. It is written to be followed mechanically: every Rust
name in it was checked against the source (`cargo test --release -p vexart-rs --test migration` compiles and drives
the worked examples; the tables are cross-checked by script, see "Keeping this guide true").

Read the old code with `git show 0b1c4cc:<path>` and `git ls-tree -r 0b1c4cc --name-only` (for example
`git show 0b1c4cc:packages/engine/src/ffi/node-types.ts`, the `TGEProps` type).

Companion references (large, consult per component or per token):

* [docs/migration/components.md](migration/components.md): every headless and styled component, prop by prop.
* [docs/migration/class-names.md](migration/class-names.md): every `className` token of the old resolver against `El::class`.
* [native/vexart-rs/PARITY.md](../native/vexart-rs/PARITY.md): export-by-export checklist (the tables below are derived from it).
* [native/vexart-rs/README.md](../native/vexart-rs/README.md) and [docs/RUST-FRONTEND.md](RUST-FRONTEND.md): status, tooling, measurements.

## 0. The five things to know first

1. **There is no JSX and no re-rendering.** A view is an ordinary function returning an `El` (a builder for one node).
   It runs **once**, inside the app's reactive root. Nothing re-runs the function; only the *closures* you pass as
   props (`text(move || ...)`, `.bg(move || ...)`) are tracked and re-run when the signals they `.get()` change.
   A plain value (`text("hi")`, `.bg(rgba(0xff0000ff))`) is static forever. Porting `{count()}` means writing a closure.
2. **Signals are `Copy`.** `create_signal(0)` returns one `Signal<T>` (not a getter/setter pair); it moves into any number
   of `move` closures. `.get()` tracks (and needs `T: Copy`; use `.get_clone()` otherwise), `.get_untracked()` does not,
   `.set(v)` / `.update(|v| ..)` write. Reading with `.get()` inside an event handler is harmless but untracked reads
   (`get_untracked`) are the idiom there.
3. **Everything that touches the component API must run inside the app's reactive root**: the view closure, event
   handlers, effects, timers, task completions, or `App::in_root(|| ..)`. Calling `create_signal`, `theme::now()`,
   `set_timeout`, `overlay`, hooks... from another thread, from `main` before `mount`, or after the app is dropped panics
   with a message that says so.
4. **Components are functions, parts are arguments.** `<Dialog><DialogContent>...` becomes one call
   (`styled::dialog(open, || content)`); render-prop contexts (`*RenderContext`) become `*Ctx` structs passed to a closure;
   styled components are builders ending in `.build()` (or used directly as children, they convert to `El`).
5. **One frontend, one platform of record.** Layout is taffy (flex and grid), validated on Ghostty 1.4.0 / macOS only,
   no tmux placeholder transport, partial (dirty-region) emission is on by default. See section 6.

## 1. Project setup

### 1.1 Create the project

Build the CLI once from a checkout (the crates are not published; `publish = false`):

```sh
cd /path/to/Vexart
cargo build --release -p vexart-cli          # target/release/vexart  (or: cargo install --path native/vexart-cli)
vexart new myapp                              # alias: create. Dependency on vexart-rs BY PATH to this checkout
vexart new myapp --path /path/to/Vexart       # explicit checkout
vexart new myapp --git https://github.com/commonriskpro/Vexart --branch main
vexart new myapp --version 0.1                # only after the crates are published
```

`vexart new` writes `Cargo.toml`, `.gitignore` and `src/main.rs` (two routes in a shared layout). The generated
`Cargo.toml`:

```toml
[dependencies]
vexart-rs = { path = "/path/to/Vexart/native/vexart-rs", features = ["styled", "framework"] }

[profile.release]
opt-level = 3
lto = "thin"
strip = true
```

Requirements: Rust 1.100.1 (the workspace pins `rust-version = "1.100.1"`), edition 2021, a GPU adapter (WGPU; Metal on macOS)
and a Kitty-graphics terminal. Keep the release profile on `panic = "unwind"` (the default): `error_boundary` can only
contain a panic where the profile unwinds (`error::CAN_CONTAIN_PANICS`).

If you port into an existing Cargo workspace, add the same dependency line (by `path` or `git`; with `git`, cargo finds
the `vexart-rs` package inside the repository by name). `vexart-core` need not be a dependency: `vexart_rs` re-exports
`Color` and `BackdropFilter`, and tests use `AppConfig::headless`.

### 1.2 Cargo features of `vexart-rs`

| Feature | What it enables | Default | Needed by |
|---|---|---|---|
| `headless` | `vexart_rs::headless::*` (behaviour-only components, `Model`, `Ix`, form, editor, collections, overlays) | via `framework` | `@vexart/headless` |
| `styled` | `vexart_rs::styled::*` and `vexart_rs::theme` (Void design system, theme signal); implies `headless` and `markdown` | yes | `@vexart/styled` |
| `markdown` | markdown parser (`pulldown-cmark`) for `headless::markdown` / `styled::markdown` | via `styled` | `Markdown` |
| `framework` | `vexart_rs::framework` (router, `mount`, class mapper); implies `headless` | yes | `@vexart/app`, `mount` |
| `image-formats` | WebP (animated too), BMP, ICO decoding (PNG, JPEG, animated GIF are always on) | yes | `<img>` |
| `image-webp`, `image-bmp`, `image-ico` | one format each | via `image-formats` | |
| `image-tiff` | TIFF decoding (+281 KB) | off | |
| `devtools` | inspect/drive socket for `vexart inspect` and `vexart mcp` | off | |
| `hot-restart` | `persist::persist(key, signal)`: state kept by `vexart dev --keep-state` | off | |
| `count-alloc`, `gpu-tests` | benchmark allocator, GPU tests | off | |

An app that only needs primitives uses `default-features = false` (then the class mapper's theme-colour tokens
need `styled`). `vexart dev --devtools` and `--keep-state` add `devtools` / `hot-restart` for you; to build them by
hand: `features = ["styled", "framework", "devtools", "hot-restart"]`.

### 1.3 Entry point

`bun run app.tsx` + `createApp`/`mount` becomes a `main` that calls `framework::mount`:

```rust
use vexart_rs::framework::{mount, AppOptions};

fn main() {
    mount(AppOptions::new("myapp"), |_| view()).expect("mount");
}
```

`AppOptions` (the old `defineConfig` + `MountOptions` + `CreateAppOptions`): `AppOptions::new(name)` then
`.transport(Transport::{Direct, Shm})`, `.theme(ThemePreset::{Dark, Light})`, `.quit(&["ctrl+c", "q"])` (default
`ctrl+c`), `.min_size(cols, rows)` (default 80x24; refuses to start in a smaller terminal), `.default_route("/")`, and the
public fields `fallback_size`, `allow_non_tty` (frames to stdout even when it is not a terminal), `partial_emission`
(`None` follows `VEXART_PARTIAL_EMIT`). The root closure receives `&AppContext` (`caps`, `options`); inside any view
`framework::use_app()` returns it (`useAppTerminal` -> `use_app().caps`). `mount` returns `Result<(), MountError>`;
`MountError::NotATerminal` when stdout is not a TTY.

### 1.4 `vexart dev`, `--keep-state`, `--devtools`, `doctor`

| Command | What it does |
|---|---|
| `vexart dev [cargo options] [-- app args]` | builds and runs the project in the current directory; on any `.rs`/`.toml` change of the workspace stops the app, rebuilds on the normal terminal (compiler errors stay on screen; `dev` keeps waiting) and starts it again. `--release`, `--example x`, `-p app`, `--features f` go to cargo. `--watch <path>` (repeatable) adds assets; `--debounce <ms>` (default 200). One Ctrl+C quits app and `dev`. |
| `vexart dev --keep-state` | builds with `vexart-rs/hot-restart`; the app opts values in with `vexart_rs::persist::persist("key", signal)` right after creating the signal; they survive restarts (a value that no longer parses keeps its initial value). It is a restart, not live patching. |
| `vexart dev --devtools` | builds with `vexart-rs/devtools`, runs with a devtools socket (path printed; stable across restarts). |
| `vexart inspect <tree\|find\|state\|screenshot\|key\|type\|click\|scroll\|resize\|idle\|stats\|quit\|sockets>` | inspects and drives a running devtools app from a shell (section 7.2). `--json` raw output, `--socket <path>`, `--no-wait`. |
| `vexart mcp` | the same operations as an MCP server on stdio. |
| `vexart doctor [--no-probe] [--timeout <ms>]` | prints what the terminal and machine support: terminal kind, Kitty graphics, the partial-emission probe verdict, SGR-pixel mouse, shared memory, GPU adapter. Exit 0 = nothing missing, 1 = something Vexart needs is missing (no GPU, no shm, a terminal that answered the graphics query with an error), 2 = usage error. Non-TTY: live probes are skipped (`not a terminal`), it still exits 0/1. Paste it in bug reports. |

There is no `vexart build`: use `cargo build --release`. Expose values to `vexart inspect state <name>` with
`vexart_rs::devtools::expose("name", || String)` / `expose_signal("name", read_signal)` (feature `devtools`).

## 2. Mental model

### 2.1 Nodes, builders, reactive props

| TypeScript / Solid | Rust |
|---|---|
| `<box>` | `boxed()` -> `El` |
| `<text>hello</text>`, `<text>{count()}</text>` | `text("hello")`, `text(move \|\| format!("{}", count.get()))` (the content type is `String`; a `&str` literal works, a closure must return `String`) |
| `<img src=.. />` | `image(src)` (`src: impl IntoReactive<String>`) |
| `<canvas>`/`onDraw` | `canvas_ctx(w, h, \|ctx\| ..)` or `canvas(w, h, \|pixmap\| ..)` |
| props `{ padding: 4 }` | builder calls `.padding(4.0)` (`f32`, not integers) |
| children | `.child(el)`, `.children((a, b, c))` (tuples up to the supported arity), `.children(vec![..])`, `.child(each(..))` |
| a component `function Foo(props)` | `fn foo(args) -> El`; `props.children` -> an `El` or `impl IntoChildren` argument |
| `props.x` reactive getter | pass `impl IntoReactive<T>`: a value, a `Signal<T>`, or a closure |

Reactive props. Every style method that takes `impl IntoReactive<T>` accepts three shapes: a **static value**, a
**`Signal<T>`** (for `Copy` `T`, tracked directly), or a **closure `Fn() -> T`** (tracked; it re-runs when any signal it
`.get()`s changes and marks only paint or only layout dirty). Methods that take a plain `f32`/`[f32; 4]` (for example
`min_width`, `padding_sides`, `radii`, `margin_xy`) are static: wrap changing values in a closure form of the sibling method
(`margins(closure)`, `radius(closure)`). `IntoReactive` is implemented for `f32`, `u16`, `i32`, `bool`, `String`, `&str`,
`Color`, `Dim`, the style enums, `Option<Glow/BoxShadow/LinearGradient/GradientFill/Transform/BackdropFilter>`,
`[f32; 2]`, `[f32; 4]`, `Fit` and closures returning those.

Signals: `create_signal(v)` (inside the root only), `create_memo(|| ..)` -> `ReadSignal<T>`, `create_selector(|| ..)` (a memo
that only notifies on change), `create_effect(|| ..)` (vexart's wrapper: it queues tree changes, never touches the tree
re-entrantly), `batch(|| ..)` (one propagation at the end; closed correctly on panic), `untrack(|| ..)`,
`on_cleanup(|| ..)`, `create_child_scope`, `create_root`. All from `vexart_rs::reactive`. `ReadSignal` and `Signal` are `Copy`.

Handlers: `El::on_press(|e: &mut Event| ..)`; the styled/headless components take plain `Fn()` closures for their main
callback (`Button::on_press(impl Fn())`) and `Fn(&T)` for `on_change`. Closures stored by a builder are `'static`:
use `move`, and put non-`Copy` shared state in an `Rc` (clone it before each closure).

### 2.2 Control flow

| Solid | Rust | Note |
|---|---|---|
| `<Show when={c()}>` | `show(move \|\| c.get(), \|\| el)` (`vexart_rs::show`) | the child is built when `c` turns true and destroyed (node, scope, effects) when false; hidden it takes no space. There is no `fallback`: add a second `show(move \|\| !c.get(), ..)`. |
| `<For each={items()}>{(item, i) => ..}` | `each(move \|\| items.get_clone(), \|it\| key(it), \|it\| el)` | `K: Hash + Eq + Clone`. One child per key, built once in its own scope and *moved* on reorder. A same-key item is not rebuilt when its value changes: keep changing per-item state in signals the item closure captured. No index argument: put the position into the item (`items.into_iter().enumerate().collect()`). |
| `<Index each=..>` | `each` keyed by the index | |
| `<Switch><Match when=..>` | a list of one keyed by the state: `each(move \|\| vec![state.get()], \|s\| *s, \|s\| match s { .. })`; or several `show`s | the arm is rebuilt when the key changes (doctested in the `each` docs) |
| `createMemo` | `create_memo` | |
| `createEffect` | `create_effect` | runs once at creation and again when tracked signals change; dependencies are tracked automatically |
| `onCleanup` | `on_cleanup(\|\| ..)` | runs when the enclosing scope (a `show`/`each` child, a route, the app) is disposed |
| `onMount` | run the code in the view closure (it runs once, after the scope exists), or `El::on_mount(\|id: NodeId\| ..)` for the node id | |
| `batch` | `reactive::batch` | |
| `untrack` | `reactive::untrack` | |
| `createContext` / `useContext` / `Provider` | `reactive::provide_context(value)` / `reactive::use_context::<T>()` (`try_use_context`, `use_context_or_else`, `provide_context_in_new_scope`) | `T: Clone + 'static`; visible to the view code of every scope below, including `show`/`each` children (doctested in the crate docs). The router is `Clone`: `provide_context(router.clone())` is `RouterProvider`. |
| `ErrorBoundary` | `error::error_boundary(build_returning_Result, \|info, retry\| fallback)` | see 2.5 |
| `Dynamic`, `Portal` | `El::portal(anchor, placement, align, gap)` (section 3.2) | |
| `createRoot` | `reactive::create_root` (you rarely need it: `mount`/`App::new` create the root) | |
| `refs` (`ref={el => ..}`) | `El::on_mount(\|id\| ..)` gives the `NodeId`; `hooks::use_focus()` -> `FocusHandle` (`attach(el)`, `focus()`, `scope()`); `scroll::ScrollHandle` (`attach(el)`); `portal::Anchor::cell()` + `Anchor::Ref` for a node known after mount; `EditorHandle` for inputs | there are no string ids on nodes |

### 2.3 Effects, timers, cleanup

`setTimeout`/`setInterval` become `timers::set_timeout(Duration, FnOnce)` / `set_interval(Duration, FnMut)`, returning a
`TimerId` for `timers::clear_timer(id)`; they run on the app's thread inside its root. A timer created inside a
`show`/`each` child is *not* automatically cancelled: pair it with `on_cleanup(move || clear_timer(id))`.
`requestAnimationFrame`-style loops are `anim::create_transition(initial, TransitionConfig)` /
`anim::create_spring(initial, SpringConfig)` (an `Animation`: `set(target)`, `get()`, `signal()`, `is_animating()`, `stop()`),
or `particles::ParticleSystem::tick(dt)`. Quitting: `host::request_quit()`. Clipboard (OSC 52): `host::copy_to_clipboard(&str)`.
Window title: `host::set_title(&str)`.

### 2.4 Async data

Nothing in the frontend is `async`: no runtime, no `await`. Work runs on a worker thread and the result is delivered on
the app thread by the run loop (a wake fd), so signals are only ever touched from one thread.

| TypeScript | Rust |
|---|---|
| `useQuery(fetcher, options)` | `data::use_query(fetch, QueryOptions { enabled, refetch_interval, retry, retry_delay })` -> `Query<T>` with signals `data: Signal<Option<T>>`, `loading: Signal<bool>`, `error: Signal<Option<String>>`, `refetch()`, `mutate(\|old\| new)` |
| `useMutation(mutator, options)` | `data::use_mutation(mutator, MutationOptions { on_mutate, on_success, on_error, on_settled })` -> `Mutation<T, V>` with `data`, `loading`, `error`, `mutate(vars)`, `reset()` |
| `fetch(..)` / a promise | `tasks::spawn(work, done)` / `tasks::spawn_result(work, done)` (`done` always runs, with `Err(reason)` if the task panicked) / `tasks::Deferred<T>` (`spawn`, `spawn_or`, `after(Duration, v)`, `ready(v)`, `pending()`, `then`, `get`) |
| `createResource(() => id(), fetch)` | missing: `use_query`'s fetch closure is `Send + Sync` and cannot read signals. Read the signal in an effect and `tasks::spawn` with the value, or share the input through `Arc<Atomic*>`/`Arc<Mutex<_>>` and call `refetch()` from an effect. |
| errors as `Error` | errors are `String` (`Result<T, String>`) |

`Query<T>` is not `Copy`/`Clone` (it holds the refetch callback): put it in an `Rc`, or copy its three signals out and
keep only `refetch` in the `Rc`. In headless tests call `tasks::wait_idle(ms)` then `app.update()` after anything that
starts a query or a `Route::load`, otherwise results are never delivered.

### 2.5 Errors, panics, lifecycle

* Expected failures are values: `Result<T, String>` from queries and loaders, `Option<String>` field errors in forms.
* `error::error_boundary(build, fallback)` is `ErrorBoundary`. `build: Fn() -> Result<El, E: Display>`; the fallback
  gets an `ErrorInfo { message, source: Source::{Build, Update}, panicked }` and a `Retry` (`Rc<dyn Fn()>`). Failures of
  handlers, effects, timers, task completions and `show`/`each` builders reach the nearest boundary; with the
  default unwinding profile a *panic* in them is contained too. Without a boundary a panic in a handler is not contained: the panic hook restores the terminal and the process ends with the panic. `error::set_reporter(..)` observes every contained failure; `error::error_handle()`
  gives a handle to `fail(msg)` from deep inside. For a builder that cannot fail return `Ok::<_, std::convert::Infallible>(el)`.
* Lifecycle: the view closure runs once at mount; scopes of `show`/`each`/routes are disposed on removal and run their
  `on_cleanup`s; `keep_alive` routes keep theirs. The app root is disposed when `run` returns (quit).
* The terminal is restored on exit, on panic and on Ctrl+C.

### 2.6 State models (`Model<T>`)

Headless/styled inputs take `impl Into<Model<T>>` where Solid had `value`/`defaultValue`/`onChange`:

| Intent | Rust |
|---|---|
| uncontrolled, with initial value | `Model::local(initial)` or the value itself (`true`, `"abc"`, `String`, `0usize`, `0.5f32` convert) |
| bound to your signal (controlled) | pass the `Signal<T>` (it converts) or `Model::bound(sig)` |
| fully controlled | `Model::controlled(get_closure, on_change_closure)` |
| observe changes | `model.on_change(\|v: &T\| ..)` |
| read / write | `model.get()`, `model.set(v)`, `model.reader()` |

## 3. Mapping tables

Status words: **same** = same behaviour; **different: ...** = exists, with a different shape (idiom given);
**removed: ...** = no Rust equivalent, with the workaround. Anything marked `missing` is also listed in section 6.

### 3.1 Colours, sizes, units

| TypeScript | Rust |
|---|---|
| `"#ff0000"`, `"#f00"`, `"#ff000080"` | `style::hex("#ff0000")` -> `Option<Color>` (returns `None` for malformed text; unwrap in constants you control) |
| `0xff0000ff` (`0xRRGGBBAA`) | `style::rgba(0xff0000ff)` (a `const fn`, usable in `const`) |
| `Color` type | `vexart_rs::Color` (`Color::rgba(r,g,b,a)`, `Color::TRANSPARENT`) |
| `width={120}` | `.width(120.0)` or `.width(px(120.0))` |
| `width="50%"` / `"100%"` | `.width(pct(50.0))` (percent 0..=100) |
| `width="grow"` | `.width(grow())` (`vexart_rs::grow`, `Dim::Grow`: grows along the parent's main axis, stretches across it) |
| `width="fit"` | `Dim::Auto` (the default; content-sized) -- different: Flexily's `fit` also clamped to the offered width; layout rules in `tests/layout_ts.rs` reproduce it for the common cases |
| `Dim` enum | `style::Dim::{Auto, Px(f32), Pct(f32), Grow}`; `From<f32>` makes `120.0` a `Px` |
| `lineHeight={1.5}` | different: `.line_height(size * 1.5)` in **pixels** (TS read values up to 4 as a multiple of the font size). `class("leading-normal")` still does the multiple for you. |

### 3.2 `TGEProps` (every element prop) -> `El` builder

All methods below are on `vexart_rs::El` (`boxed()`, `text()`, `image()`, `canvas*()` all return `El`). "R" = takes
`impl IntoReactive<T>` (pass a value, a `Signal`, or a closure), "S" = static argument.

**Layout**

| TS prop | Rust | Notes |
|---|---|---|
| `layout: "flex"` | default | |
| `layout: "grid"` | `.grid_columns(vec![..])` / `.grid_rows(vec![..])` (either makes the box a grid container) | |
| `direction` / `flexDirection` | `.row()` (default) / `.column()` | |
| `padding` | `.padding(f32)` R | |
| `paddingX`, `paddingY` | `.padding_xy(x, y)` S | |
| `paddingLeft/Right/Top/Bottom` | `.padding_sides([top, right, bottom, left])` S | all four at once; note the CSS order |
| `margin` | `.margin(f32)` R | |
| `marginX`, `marginY` | `.margin_xy(x, y)` S | |
| `marginLeft/Right/Top/Bottom` | `.margins([top, right, bottom, left])` R | |
| `gap` | `.gap(f32)` R | |
| `rowGap`, `columnGap` | different: a flex box has one `gap`; on a grid `.grid_gap(column, row)`. Different gaps in a flex wrap: nest rows or use margins (section 6). |
| `alignX`, `alignY`, `justifyContent`, `alignItems` | `.align(Align)` (cross axis) and `.justify(Justify)` (main axis). TS names are *screen* axes: in a **row**, `alignX` = `.justify(..)` and `alignY` = `.align(..)`; in a **column**, `alignX` = `.align(..)` and `alignY` = `.justify(..)`. `left/top/flex-start/start` -> `Start`, `center` -> `Center`, `right/bottom/flex-end/end` -> `End`, `stretch` -> `Align::Stretch`, `space-between/around/evenly` -> `Justify::{SpaceBetween, SpaceAround, SpaceEvenly}` (main axis only). Defaults are `Start`/`Start` as in TS. |
| `alignSelf` | `.align_self(Align)` S (grid item: `.align_self` too); `.stretch()` shorthand | |
| `width`, `height` | `.width(Dim)`, `.height(Dim)` R | section 3.1 |
| `flexGrow` | `.grow(f32)` S | |
| `flexShrink` | `.shrink(f32)` S | clipping boxes shrink by default, others do not (as in TS) |
| `flexBasis` | missing: `.flex(1.0)` is `flex: 1 1 0`; any other basis has no builder | |
| `minWidth/maxWidth/minHeight/maxHeight` | `.min_width(f32)`, `.max_width`, `.min_height`, `.max_height` S | |
| (no TS equivalent) | `.wrap()` flex-wrap; `.flex(v)`; `.border_reserve(f32)` | |
| `gridTemplateColumns/Rows` | `.grid_columns(Vec<Track>)`, `.grid_rows(Vec<Track>)` with `grid::{fr, track_px, track_pct, track_auto, minmax, repeat, repeat_fill}`, `grid::Breadth::{Px, Pct, Fr, Auto, MinContent, MaxContent}`, `Track::FitContent(px)` | |
| `gridAutoColumns/Rows` | `.grid_auto(columns, rows)` | |
| `gridAutoFlow` | `.grid_flow(grid::Flow::{Row, Column, RowDense, ColumnDense})` | |
| `gridTemplateAreas` | `.grid_areas(&["head head", "nav main"])` (`.` = empty) | |
| `gridColumn`, `gridRow` | `.grid_col(Line, Line)`, `.grid_row(Line, Line)` with `grid::Line::{Auto, At(i16), Span(u16)}`; `.col_span(n)`, `.row_span(n)` | |
| `gridArea` | `.grid_area("name")` | |
| `alignContent`, `justifyItems`, `justifySelf` | `.grid_align_content(Justify)`, `.grid_justify_items(Align)`, `.justify_self(Align)`; also `.grid_align_items(Align)`, `.grid_justify_content(Justify)` | |

**Paint**

| TS prop | Rust | Notes |
|---|---|---|
| `backgroundColor` | `.bg(Color)` R | |
| `cornerRadius`, `borderRadius` | `.radius(f32)` R | |
| `cornerRadii {tl,tr,br,bl}` | `.radii([tl, tr, br, bl])` S | |
| `borderColor` + `borderWidth` | `.border(Border { width, color })` R (`style::Border`) | the border takes part in layout (insets content) |
| `borderLeft/Right/Top/Bottom` (width) | `.border_left(width, color)`, `.border_right`, `.border_top`, `.border_bottom` S, or `.border_sides(Some([t, r, b, l]))` R | |
| `borderBetweenChildren` | `.border_between(Border)` R | painted, takes no space |
| `opacity` | `.opacity(f32)` R | multiplies the subtree |
| `shadow`, `boxShadow` (`{x,y,blur,color}` or an array) | `.shadow(Some(BoxShadow { dx, dy, blur, color }))` R, `.shadows(&[BoxShadow])` (at most `style::MAX_SHADOWS` = 4) | `x`/`y` are `dx`/`dy` |
| `glow {radius,color,intensity}` | `.glow(Some(Glow { radius, color, intensity }))` R | TS defaulted `intensity` to 80; Rust requires it |
| `gradient {type:"linear",from,to,angle}` | `.gradient(Some(LinearGradient { from, to, angle }))` R | |
| `gradient {type:"radial",from,to}` | `.fill(Some(GradientFill::radial(from, to)))` R; conic: `GradientFill::conic(from, to, start_deg)` | two-stop only (as TS) |
| `backdropBlur` | `.backdrop_blur(radius)` S | |
| `backdropBrightness/Contrast/Saturate/Grayscale/Invert/Sepia/HueRotate` | `.backdrop(Some(BackdropFilter { blur, brightness, contrast, saturate, grayscale, invert, sepia, hue_rotate_deg }))` R; start from `BackdropFilter::IDENTITY` (`100` is the identity of brightness/contrast/saturate, `0` of the rest) | |
| `filter {blur,brightness,..,hueRotate}` | `.filter(Some(BackdropFilter { .. }))` R (filter on the box's own pixels) | `hueRotate` -> `hue_rotate_deg` |
| `transform {translateX,translateY,rotate,scale,scaleX,scaleY,skewX,skewY}` | `.transform(Some(Transform { translate: [x, y], scale: [sx, sy], rotate, skew: [kx, ky], origin }))` R | `scale` uniform -> `[s, s]`; hit-testing follows the transform |
| `transform {perspective, rotateX, rotateY}` | removed: no 3D transform | |
| `transformOrigin` | `Transform::origin: [f32; 2]` fractions of the box (`center` = `[0.5, 0.5]`, `top-left` = `[0.0, 0.0]`, ...) | |
| `hoverStyle`, `activeStyle`, `focusStyle` | `.hover_bg(Color)`, `.hover_border(Color)`, `.hover_color(Color)`, `.hover_glow(Glow)`, `.hover_ring(color, width, offset)`; same for `focus_*` (incl. `.focus_ring`) and `active_*` (no ring) | different: only background, border colour, text colour, glow and ring are state-aware. Anything else (opacity, shadow, gradient, radius, border *width*, backdrop, filter): `headless::Ix` signals (`hover`, `press`, `focus`) or `on_enter`/`on_leave` into a `Signal<bool>` and a reactive closure on the property. |
| `transition` | removed: use `anim::create_transition` / `create_spring` and bind `anim.signal()` to the prop | |
| `className` | `.class("p-4 bg-card hover:bg-accent")` S | [class-names.md](migration/class-names.md) |
| `style`, `defaultStyle`, `classOverride` | removed: call builder methods after `.class(..)` (later calls win) | |
| `zIndex` | `.z(i32)` R | among siblings |
| `pointerPassthrough` | `.passthrough(bool)` R | |
| (no TS equivalent) | `.hidden(bool)` R: out of layout and paint, like `display: none` | |
| `layer`, `interactionMode`, `willChange`, `contain`, `viewportClip`, `debugName`, `drawCacheKey` | removed: there are no retained layers to hint (opacity, transforms and clips make their own surfaces); use `vexart inspect tree` instead of `debugName` | |

**Scroll, float, overlay**

| TS prop | Rust | Notes |
|---|---|---|
| `scrollY` / `scrollX` | `.scroll_y()` / `.scroll_x()`; `.overflow([Overflow; 2])` R (`Visible`, `Hidden`, `Scroll`); `.clip()` | |
| `scrollSpeed` | `.scroll_speed(lines)` S | |
| `scrollId` + `createScrollHandle` | `scroll::ScrollHandle::new()` + `handle.attach(el)`; `scroll_to(x, y)`, `scroll_by(dx, dy)`, `scroll_into_view(pad)`, signals `x()`, `y()`, `max_x()`, `max_y()`; a bound offset: `.scroll_offset([x, y])` R; `.scrollbar(Color)` R (transparent hides it) | |
| `floating: "parent"` + `floatOffset` | `.absolute(x, y)` S (out of flow at `(left, top)` of the parent; paints in tree order) | |
| `floating: "root"` / `{attachTo}` + `floatAttach` | `.portal(anchor, placement, align, gap)`: mounts the element in the overlay layer (above the scene) next to `portal::Anchor::{Node(id), Ref(cell), Point(x, y)}`, `portal::Placement::{Below, Above, Right, Left}`, `portal::Alignment::{Start, Center, End}`, flipping at the frame edge | |
| `zIndex` on floating | `.z(..)`; overlays stack by opening order (`overlay` module) | |

**Events and focus**

| TS prop | Rust | Notes |
|---|---|---|
| `onPress`, `onClick` | `.on_press(\|e: &mut Event\| ..)` | Enter/Space on a focused node press too |
| `onMouseDown`, `onMouseUp` | `.on_mouse_down`, `.on_mouse_up` | |
| `onMouseMove` | `.on_mouse_move` | |
| `onMouseOver`, `onMouseOut` | `.on_mouse_over`, `.on_mouse_out` | bubble like the DOM's |
| `onMouseEnter`/`onHoverEnter`, `onMouseLeave`/`onHoverLeave` | `.on_enter`, `.on_leave` | do not bubble |
| `onKeyDown` | `.on_key` | on the focused node, bubbling |
| (no TS equivalent on elements) | `.on_paste`, `.on_scroll`, `.on_drag`, `.on_focus`, `.on_blur` | |
| `focusable` | `.focusable()` | Tab order is tree order |
| `focusId` | removed: nodes have no string ids; use `hooks::use_focus()` (`FocusHandle::focus()`) | |
| `NodeMouseEvent {x, y, nodeX, nodeY, width, height}` | `e.kind` is `EventKind::{Press, MouseDown, MouseUp, Move, Drag { x, y, .. }}` (frame pixels), `e.rect()` is the node `[x, y, w, h]`: `nodeX = x - rect[0]`, `width = rect[2]` | |
| `PressEvent.stopPropagation()` | `e.stop_propagation()`; also `e.prevent_default()`, `e.focus_current()`, `e.capture_pointer()`, `e.release_pointer()`, `e.node_rect(id)`, `e.target`, `e.current` | |
| `selectable` text | `.selectable()` | |

`Event<'a> { kind: EventKind<'a>, target: NodeId, current: NodeId }`. `EventKind`: `Press`, `MouseDown`, `MouseUp`, `Enter`,
`Leave`, `Move`, `Over`, `Out`, `Key(KeyEvent)`, `Paste(&str)`, `Scroll { dx, dy }`, `Drag { x, y }`, `Focus`, `Blur`.

**Text, image, canvas props**

| TS prop | Rust | Notes |
|---|---|---|
| `color` | `.color(Color)` R | text style is per text node, **not inherited** from parent boxes (set it on each `text(..)`, or wrap in a function) |
| `fontSize` | `.size(f32)` R | |
| `fontWeight` | `.weight(u16)` R | |
| `fontStyle: "italic"` | `.italic(bool)` R | |
| `fontFamily` | `.family("JetBrains Mono, monospace")` S | |
| `fontId` + `registerFont` | `fonts::register_font(id, FontDescriptor::new(family, size))` + `.font_id(id)` | |
| `lineHeight` | `.line_height(px)` R | see 3.1 |
| `whiteSpace` | `.white_space(WhiteSpace::{Normal, NoWrap, PreWrap})` R; `.nowrap(bool)` | `WhiteSpace::PRE` = `NoWrap` |
| `wordBreak` | `.word_break(WordBreak::{Normal, KeepAll, BreakAll})` R | |
| (new) | `.text_align(TextAlign::{Left, Center, Right})`, `.ellipsis(bool)`, `.max_lines(u16)` | |
| `src`, `objectFit` | `image(src)` + `.fit(media::Fit::{Contain, Cover, Fill, None})` (re-exported `vexart_rs::Fit`) | decoding is on a worker thread |
| `onDraw`, `viewport {x,y,zoom}` | `canvas_ctx(w, h, \|ctx: &mut CanvasContext\| ..)`; the draw closure re-runs when signals it reads change; `canvas::Viewport` is informational: apply pan/zoom to your coordinates yourself | max side `canvas::MAX_SIDE` = 4096 |

### 3.3 Input, keyboard, mouse types

| TypeScript | Rust |
|---|---|
| `KeyEvent { key: "enter", char: "a", mods }` (string key names; `char` = printable text or `""`) | `events::KeyEvent { key: Key, mods: Mods { shift, alt, ctrl, meta } }`; printable keys are `Key::Char(c)` (no separate `char`), named keys `Key::{Enter, Tab, Escape, Backspace, Delete, Insert, Left, Right, Up, Down, Home, End, PageUp, PageDown, F(n)}`: `"enter"` -> `Key::Enter`, `"f1"` -> `Key::F(1)`, `"a"` -> `Key::Char('a')` |
| `MouseEvent { action: press/release/move/scroll, button, x, y, mods }`, `MouseButton` | `events::MouseEvent { kind: MouseKind, x, y, mods }`, `MouseKind::{Down(Button), Up(Button), Move, Wheel { dx, dy }}`, `events::Button::{Left, Middle, Right}` (the TS numeric `button` codes 0/1/2/3/64/65 are the enum variants; release has its own `Up`) |
| `PasteEvent`, `ResizeEvent`, `FocusEvent` | `events::Input::{Key, Mouse, Paste(String), Focus(bool), Resize}` (global stream) and `EventKind::Paste/Focus/Blur` on nodes |
| quit key specs | `framework::key_matches("ctrl+c", &key_event)`; `AppOptions::quit(&["ctrl+c", "q"])` |
| `TerminalSize` | `hooks::TerminalSize { cols, rows, width, height }` |

### 3.4 `@vexart/engine`

| TypeScript export | Rust | Status |
|---|---|---|
| mount | `framework::mount` / `App::new` + `runtime::run` | done |
| MouseButton | `events::Button` | done |
| useTerminalDimensions | `hooks::use_terminal_dimensions` | done |
| decodePasteBytes | the input parser (`Input::Paste`) | done |
| createTerminal | `term::TermGuard` + `framework::terminal::infer_caps` | done |
| focusedId | `hooks::focused` (a `NodeId` signal; TS ids are strings) | partial: nodes have no string ids |
| setFocus | `hooks::FocusHandle::focus` / `Event::focus_current` | partial: by handle, not by id string |
| clearFocus | `hooks::clear_focus` | done |
| pushFocusScope | `hooks::FocusHandle::scope` + `release_focus_scope` | done |
| useFocus | `hooks::use_focus` | done |
| useDrag | `El::on_drag` + `Event::capture_pointer` | done |
| useHover | `El::on_enter` / `on_leave` (`headless::Ix`), plus `on_mouse_move` / `on_mouse_over` / `on_mouse_out` | done |
| useInteractionLayer | none | n/a: it hints the TypeScript compositor which node to promote to a layer while dragging; the Rust frontend decides retained surfaces itself (`opacity`, transforms, clips), so there is nothing to bind |
| setPointerCapture | `Event::capture_pointer` | done |
| releasePointerCapture | `Event::release_pointer` (from a `Drag` handler), else released on mouse up | done |
| onPostScroll | `scroll::ScrollHandle::{x, y, max_x, max_y}` signals (published after every update, so an effect on them runs after the scroll was applied) | done |
| getSelection | `hooks::selection` | done (painted highlight; `El::selectable` drag-selects across text nodes and wrapped lines and copies through OSC 52) |
| getSelectedText | `App::selected_text` | done |
| setSelection | `hooks::set_selection` | done (painted highlight; `El::selectable` drag-selects and copies through OSC 52) |
| clearSelection | `hooks::clear_selection` | done (painted highlight; `El::selectable` drag-selects and copies through OSC 52) |
| selectionSignal | `hooks::selection` | done (painted highlight; `El::selectable` drag-selects and copies through OSC 52) |
| onInput | `hooks::on_input` | done |
| useKeyboard | `hooks::use_keyboard` | done |
| useMouse | `hooks::use_mouse` | done |
| useInput | `hooks::use_input` | done |
| useQuery | `data::use_query` | done |
| useMutation | `data::use_mutation` | done |
| createTransition | `anim::create_transition` | done |
| createSpring | `anim::create_spring` | done |
| easing | `anim::Easing` | done |
| createScrollHandle | `scroll::ScrollHandle` (`scroll_to`, `scroll_by`, `scroll_into_view`, position signals) | done |
| releaseScrollHandle | scopes release their bindings | n/a |
| debugDumpTree | `App::debug_dump_tree` | done |
| isDebugEnabled | `debug::is_debug_enabled` | done |
| setDebug | `debug::set_debug` | done |
| toggleDebug | `debug::toggle_debug` | done |
| debugStatsLine | `debug::stats_line` | done |
| getImageCacheStats | `App::image_cache_stats` | done |
| CanvasContext | `canvas::CanvasContext` + `ui::canvas_ctx` (every TS command; the rasterizer is byte-identical to the TS one, tested against its output) | done |
| clearFontRegistry | `fonts::clear_font_registry` | done (in TypeScript the registry is a frontend table of descriptors too; the engine only resolves system fonts by family name, so no native API was needed) |
| clearTextCache | `fonts::clear_text_cache` | done (drops every node's cached text measure; the next frame lays text out again) |
| getFont | `fonts::get_font` | done |
| measureText | `App::measure_text` | done |
| measureTextWidth | `App::measure_text` (`.0`) | done |
| registerFont | `fonts::register_font` + `El::font_id` | done (`font_id` copies the descriptor when the element is built; pass a closure to follow a signal) |
| unregisterFont | `fonts::unregister_font` | done |
| createParticleSystem | `particles::ParticleSystem` (seeded, so runs are reproducible) | done |
| ExtmarkManager | `extmarks::ExtmarkManager` | done |
| ErrorBoundary | `error::error_boundary` (`Result`-returning builder, fallback with retry; failures of handlers, effects, timers, tasks and updates reach the nearest boundary) | done: panics are contained wherever the profile unwinds, which includes the workspace release profile (`panic = "unwind"` since 2026-12-09; an app that opts into `abort` loses panic containment, see `error::CAN_CONTAIN_PANICS`) |
| For | `each` | done |
| Index | `each` (keyed by index) | done |
| Match | `show` / Rust `match` | n/a |
| Show | `show` | done |
| Switch | Rust `match` inside a reactive closure | n/a |
| createComponent | a function returning `El` | n/a |
| createContext | `sycamore_reactive::provide_context` | n/a |
| createEffect | `reactive::create_effect` | done |
| createMemo | `reactive::create_memo` | done |
| useContext | `sycamore_reactive::use_context` | n/a |

### 3.5 `@vexart/headless`

| TypeScript export | Rust | Status |
|---|---|---|
| Button | `headless::inputs::button` | done |
| Checkbox | `headless::inputs::checkbox` | done |
| Combobox | `headless::inputs::combobox` | done |
| Input | `headless::inputs::editor` (single line) | done |
| RadioGroup | `headless::inputs::radio_group` | done |
| Select | `headless::inputs::select` | done |
| SelectTrigger | folded into `select` (`SelectCtx`) | done |
| SelectContent | folded into `select` (menu layer) | done |
| SelectItem | folded into `select` (`OptionCtx`) | done |
| Slider | `headless::inputs::slider` | done |
| Switch | `headless::inputs::switch` | done |
| Textarea | `headless::inputs::editor` (multiline) | done: custom key bindings (`Textarea::key_bindings`), imperative control through `EditorHandle` (`Textarea::handle`; text, caret, selection, focus; `visualCursor` is `cursor_row_col`) |
| createTextEditor | `headless::editor::Doc` + `editor` | done |
| previousCodePointOffset | `headless::editor::previous_code_point_offset` | done |
| nextCodePointOffset | `headless::editor::next_code_point_offset` | done |
| Code | `headless::code::code` | done |
| createCode | `headless::code::code_tokens` | done |
| useCodeTokens | `headless::code::code_tokens` | done |
| CODE_DEFAULTS | `CodeTheme::default()` | done |
| Markdown | `headless::markdown::markdown_view` | done |
| parseMarkdown | `headless::markdown::parse_markdown` (pulldown-cmark) | partial: block/inline model differs from `marked` tokens; custom `MarkdownTokenizer` injection is not supported |
| parseFallbackMarkdown | none | n/a: the TS fallback exists for when `marked` is absent; Rust always has its parser |
| MD_DEFAULTS | `MarkdownTheme::default()` | done |
| ProgressBar | `headless::display` / `progress_bar` | done |
| OverlayRoot | the engine's overlay layer (`Tree::sync_overlay`) | n/a: portals mount in the overlay layer automatically |
| Portal | `El::portal` + `portal` module (anchor, placement, flip) | done |
| ScrollView | `headless::collections::scroll_view` | done |
| Tabs | `headless::collections::tabs` | done |
| List | `headless::collections::list` | done |
| Table | `headless::collections::table` | done |
| VirtualList | `headless::collections::virtual_list` | done |
| useListNavigation | `headless::nav::Nav` | done |
| createListNavigation | `headless::nav::Nav` | done |
| Dialog | `headless::overlays::dialog` | done |
| DialogOverlay | folded into `dialog` (backdrop) | done |
| DialogContent | folded into `dialog` (`content` closure) | done |
| DialogClose | closing is `open.set(false)` on the model | done |
| DropdownMenu | `headless::overlays::dropdown_menu` | done |
| DropdownMenuTrigger | folded into `dropdown_menu` (trigger argument) | done |
| DropdownMenuContent | folded into `dropdown_menu` | done |
| DropdownMenuItem | `MenuEntry::item` | done |
| DropdownMenuSeparator | `MenuEntry::Separator` | done |
| DropdownMenuLabel | `MenuEntry::label` | done |
| useDropdownMenuContext | `MenuCtx` passed to the render closure | done |
| createToaster | `headless::overlays::Toaster` | done |
| Tooltip | `headless::overlays::tooltip` (hover intent) | done |
| Popover | `headless::overlays::popover` / `popover_with` | done: Escape closes the top overlay, optional focus trap (`Popover::trap_focus`), outside-click and Escape policies, focus returns to the trigger |
| Diff | `headless::diff::diff_view` | done |
| parseDiff | `headless::diff::parse_diff` | done |
| createDiff | `headless::diff::parse_diff` + `diff_stats` | done |
| useDiff | `headless::diff::parse_diff` | done |
| getDiffStats | `headless::diff::diff_stats` | done |
| LINE_TYPE | `headless::diff::LineType` | done |
| ExtmarkManager | `extmarks::ExtmarkManager` | done |
| createForm | `headless::form::form()` | done (sync and async validators, async submit) |

Prop-level mapping (every prop of every component, render contexts, callbacks, gaps):
[docs/migration/components.md](migration/components.md).

### 3.6 `@vexart/styled`

| TypeScript export | Rust | Status |
|---|---|---|
| colors | `theme::Theme` fields | done |
| radius | `theme::radius` | done |
| space | `theme::space` | done |
| font | `theme::font` | done |
| weight | `theme::weight` | done |
| shadows | `theme::SHADOW_*` | done |
| glows | `theme::GLOW_*` | done |
| gradients | `theme::GRADIENT_*` | done |
| borders | `theme::BORDER_*` | done |
| theme | `Theme::dark()` / `theme::now()` | done |
| createTheme | struct update: `Theme { card: .., ..Theme::dark() }` | done |
| darkTheme | `Theme::dark()` | done |
| lightTheme | `Theme::light()` | done |
| themeColors | `theme::theme()` signal | done |
| setTheme | `theme::set_theme` | done |
| getTheme | `theme::now()` | done |
| getThemeVersion | none | n/a: the theme is a signal; nothing needs a version counter |
| voidThemeTokenResolver | `framework::class` resolves the same tokens | done |
| H1, H2, H3, H4, P, Lead, Large, Small, Muted (9) | `styled::{h1,h2,h3,h4,p,lead,large,small,muted}` | done |
| VoidAvatar | `styled::avatar` | done |
| VoidBadge | `styled::badge` | done |
| VoidButton | `styled::button` | done |
| VoidCard, Header, Title, Description, Content, Footer (6) | `styled::card`, `card_header`, `card_title`, `card_description`, `card_content`, `card_footer` | done |
| VoidCardAction | `styled::card_action` | done |
| VoidCheckbox | `styled::checkbox` | done |
| VoidCombobox | `styled::combobox` | done |
| VoidDialog, Title, Description, Footer (4) | `styled::dialog`, `dialog_title`, `dialog_description`, `dialog_footer` | done |
| VoidDropdownMenu, Trigger, Content, Item, Separator, Label (6) | `styled::dropdown_menu` + `MenuEntry` | done |
| VoidInput | `styled::input` | done |
| VoidPopover | `styled::popover` | done |
| VoidProgress | `styled::progress` | done |
| VoidRadioGroup | `styled::radio_group` | done |
| VoidSelect | `styled::select` | done |
| VoidSeparator | `styled::separator` / `separator_vertical` | done |
| VoidSkeleton | `styled::skeleton` | done |
| VoidSlider | `styled::slider` | done |
| VoidSwitch | `styled::switch` | done |
| VoidTable | `styled::table` | done |
| VoidTabs | `styled::tabs` | done |
| createVoidToaster | `styled::toaster` | done |
| VoidTooltip | `styled::tooltip` | done |
| VoidTextarea | `styled::textarea` | done |
| VoidCode | `styled::docs` code | done |
| VoidMarkdown | `styled::docs` markdown | done |
| VoidList | `styled::list` | done |
| VoidVirtualList | `styled::virtual_list` | done |
| VoidScrollView | `styled::scroll_view` | done |
| VoidDiff | `styled::docs` diff | done |

Styled components are builders: `button("Save").variant(Variant::Outline).on_press(..)`; the enums are `styled::Variant`
and `styled::Size`. A builder converts to `El` (`.build()`, `El::from(b)`, or directly as a child of `.child/.children`);
there is no `.class()` on a builder: build first, then `El::from(b).class("..")` or any `El` method. `vexart_rs::button`
(crate root) is a different, *unstyled* widget; import the styled one from `vexart_rs::styled`.

### 3.7 `@vexart/app`: router, config, className

| TypeScript export | Rust | Status |
|---|---|---|
| Page | `boxed().width(pct(100.0)).height(pct(100.0))` | n/a |
| CLASS_NAME_UNKNOWN_BEHAVIOR | `framework::class::diagnostics` | partial: diagnostics are returned, not warn/error modes |
| clearClassNameCache | `framework::class::clear_cache` | done |
| createStyles | none | n/a: a named style is a Rust function returning an `El` modifier |
| mergeClassNameProps | none | n/a: later tokens override earlier ones inside one `class(..)` |
| resolveClassName | `El::class` | done |
| setThemeTokenResolver | none | n/a: tokens resolve against the `Theme` signal |
| getThemeTokenResolver | none | n/a |
| createAppRouter | `framework::router::router(..).build()` | done |
| matchRoute | `Router` matching (`push`) | done |
| normalizePath | `framework::router::normalize_path` | done |
| ROUTE_FOCUS_ID | entering a route focuses its first focusable node | done (no fixed id) |
| RouteOutlet | `Router::outlet` | done |
| RouterProvider | `Router` is a value; `use_app` context | n/a |
| useRouter | the `Router` handle in `RouteProps` | done |
| discoverAppRoutes | none | n/a: routes are Rust values; there is no file-system route convention |
| routeFilePathToRoutePath | none | n/a: same reason |
| ROUTE_FILE_KIND | none | n/a |
| writeRouteManifestModule | none | n/a |
| defineConfig | `AppOptions::new(..)` builder | done |
| mergeConfig | `AppOptions` defaults | done |
| createApp | `framework::mount` | done |
| useAppTerminal | `framework::use_app().caps` | done |
| mountApp | `framework::build_app` + `runtime::run` | done |
| runCli | none | n/a: Cargo is the CLI; see `examples/template_app` |

Router in practice (`framework::router`, all names below exist; example (e) is the compiled reference). Paths
are normalised (`users/:id` and `/users/:id/` are the same; `:name` captures a segment).

| Piece | Rust |
|---|---|
| a route | `route("users/:id")` -> `Route`, chained: `.view(\|props: RouteProps\| -> El)`, `.layout(\|props, outlet: El\| -> El)`, `.children([routes])`, `.redirect("/to")`, `.guard(\|router: &Router, params: &Params\| -> Guard)` (`Guard::{Allow, Redirect(String), Deny}`), `.load(loader: Fn(&Params) -> Result<T, String> + Send + Sync, view: Fn(RouteProps, Rc<T>) -> El)`, `.loading(\|props\| El)`, `.error(\|props, &ErrorInfo, Retry\| El)`, `.keep_alive(bool)`, `.focus(bool)` |
| the table | `router([routes])` -> `RouterBuilder`: `.initial("/")`, `.not_found(\|props\| El)`, `.build()` -> `Router` |
| navigation | `Router::{push, replace, navigate(path, Navigation { replace, keep_focus }), back, forward}` (return `bool`) |
| state | `Router::{path(), path_signal(), param(name), params(), history(), cursor(), is_found(), is_active(prefix), depth()}`; `*_untracked` variants for handlers |
| where the match renders | `Router::outlet()` (`RouteOutlet`): put it in the tree |
| inside a route view | `RouteProps { router, .. }` with `param(name)` / `params()` |

A `Router` is `Clone` (cheap): capture it in handlers, or `provide_context(router.clone())` for a `useRouter()`.

### 3.8 Theme and tokens

| TypeScript | Rust |
|---|---|
| `colors.background` ... (`ColorTokens`) | `theme::Theme` fields: `background, foreground, card, card_foreground, popover, popover_foreground, primary, primary_hover, primary_foreground, secondary, secondary_foreground, muted, muted_foreground, accent, accent_foreground, destructive, destructive_foreground, border, input, ring, ring_subtle, transparent` |
| `darkTheme`, `lightTheme` | `Theme::dark()`, `Theme::light()` |
| `createTheme({...})` | struct update: `Theme { card: hex("#202020").unwrap(), ..Theme::dark() }` |
| `setTheme(t)`, `getTheme()` | `theme::set_theme(t)`, `theme::now()` (untracked read); `theme::theme()` is the `Signal<Theme>` |
| reactive token in a prop | `theme::tok(\|t\| t.card)` returns a closure usable anywhere a reactive `Color` is: `.bg(tok(\|t\| t.card))` repaints on a theme switch; `theme::now().card` is a static snapshot |
| preset at mount | `AppOptions::theme(ThemePreset::Light)` |
| `radius`, `space`, `font`, `weight` | modules `theme::radius`, `theme::space`, `theme::font`, `theme::weight` |
| `shadows`, `glows`, `gradients`, `borders` | `theme::SHADOW_{XS,SM,MD,LG,XL}` (arrays of `BoxShadow`, pass with `.shadows(&SHADOW_MD)`), `theme::GLOW_{RING,DESTRUCTIVE,SUCCESS,AMBIENT,PRIMARY}`, `theme::GRADIENT_{CARD,GLASS,PRIMARY_BUTTON,SECONDARY_BUTTON,DESTRUCTIVE_BUTTON,SUBTLE}`, `theme::BORDER_{RIM_TOP,HAIRLINE,GLASS_RIM}` |
| `getThemeVersion` | removed (the theme is a signal) |

### 3.9 Hooks, selection, focus (summary)

`useKeyboard()` -> `hooks::use_keyboard()` (`Keyboard { key, mods }` signals, `pressed(Key)`); `useMouse()` ->
`hooks::use_mouse()` (`ReadSignal<Pointer { x, y, down, mods }>`); `useInput()` -> `hooks::use_input()`; `onInput(cb)` ->
`hooks::on_input(|input: &Input| -> bool)` (return `true` to consume; returns a `Subscription`, `.cancel()`);
`useTerminalDimensions()` -> `hooks::use_terminal_dimensions()` (`ReadSignal<TerminalSize>`); `useFocus()` ->
`hooks::use_focus()`; `focusedId` -> `hooks::focused()` (`ReadSignal<Option<NodeId>>`); `clearFocus` -> `hooks::clear_focus()`;
`pushFocusScope` -> `FocusHandle::scope()` and `hooks::release_focus_scope()`; selection -> `hooks::selection()`,
`set_selection(node, start, end)`, `set_selection_range`, `clear_selection()`, `App::selected_text()`.

### 3.10 Canvas, particles, images, animation

| TypeScript | Rust |
|---|---|
| `CanvasContext` commands (`line`, `bezier`, `circle`, `ellipse`, `polygon`, `rect`, `text`, `glow`, `drawImage`, `radialGradient`, `linearGradient`, `nebula`, `starfield`) | `canvas::CanvasContext`: `line`, `bezier`, `circle`, `ellipse`, `polygon`, `rect`, `text`, `glow`, `draw_image`, `radial_gradient`, `linear_gradient`, `nebula`, `starfield`; styles `StrokeStyle::new(color).width(w)`, `ShapeStyle::fill(color)` / `stroke(color, w)` / `.with_stroke` / `.with_glow` / `.radius` / `.rotation`; `rasterize(w, h)`. Coordinates are `f64`. The rasterizer is the TS one ported (tests compare outputs), run on the CPU and uploaded as a texture. |
| `createParticleSystem(cfg)` | `particles::ParticleSystem::new(ParticleConfig::new([x, y, w, h]))`; `tick(dt)`, `draw(&mut ctx)`, `reset()`, `count()` (seeded, reproducible) |
| `createTransition`, `createSpring`, `easing` | `anim::create_transition(initial, TransitionConfig { duration, easing, delay })`, `anim::create_spring(initial, SpringConfig)`, `anim::Easing::{Linear, EaseIn, EaseOut, EaseInOut, EaseInCubic.., EaseOutBack, EaseOutElastic, CubicBezier(..)}` with `Easing::apply(t)` |
| `ExtmarkManager` | `extmarks::ExtmarkManager` (standalone; not wired to the editor) |
| images | `image(path)`; PNG/JPEG/GIF(animated)/WebP(animated)/BMP/ICO (+TIFF with `image-tiff`); **no AVIF**. `App::image_cache_stats()` |
| fonts | `fonts::{register_font, unregister_font, clear_font_registry, get_font, clear_text_cache}`; `App::measure_text(text, families, size, weight, italic)` -> `(w, h)` |
| debug | `debug::{set_debug, toggle_debug, is_debug_enabled, stats_line}`, `App::debug_dump_tree()`; prefer `vexart inspect tree` |

## 4. Side-by-side worked examples

Each file is under `native/vexart-rs/examples/migration/` and is compiled **and driven with real input** by
`native/vexart-rs/tests/migration.rs` (`cargo test --release -p vexart-rs --test migration`), so they cannot rot. The text
below is those files verbatim (a test fails if this guide and the files differ). The TypeScript "before" snippets are
illustrative.

### (a) A counter with a styled button.

<!-- example:a_counter.rs -->
````rust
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
````
<!-- /example -->

### (b) A form: text input, validation, submit.

<!-- example:b_form.rs -->
````rust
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
````
<!-- /example -->

### (c) A list with selection and keyboard navigation inside a scrolling area.

<!-- example:c_list.rs -->
````rust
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
````
<!-- /example -->

### (d) A dialog opened from a button, and a toast fired from a button.

<!-- example:d_dialog_toast.rs -->
````rust
//! (d) A dialog opened from a button, and a toast fired from a button.
//!
//! TypeScript before (`@vexart/styled` Dialog parts + `createToaster`):
//!
//! ```ts
//! import { createSignal } from "solid-js"
//! import { createToaster } from "@vexart/headless"
//! import { Button, Dialog, DialogDescription, DialogFooter, DialogTitle, Toaster } from "@vexart/styled"
//!
//! function Page() {
//!   const [open, setOpen] = createSignal(false)
//!   const toaster = createToaster()
//!   return (
//!     <box direction="column" gap={8}>
//!       <Button onPress={() => setOpen(true)}>Open dialog</Button>
//!       <Button variant="secondary" onPress={() => toaster.toast("Saved")}>Fire toast</Button>
//!       <Dialog open={open()} onOpenChange={setOpen}>
//!         <DialogTitle>Delete project</DialogTitle>
//!         <DialogDescription>This cannot be undone.</DialogDescription>
//!         <DialogFooter>
//!           <Button onPress={() => setOpen(false)}>Close</Button>
//!         </DialogFooter>
//!       </Dialog>
//!       <Toaster toaster={toaster} />
//!     </box>
//!   )
//! }
//! ```
//!
//! Idiom differences:
//!
//! * There is no compound `<Dialog><DialogTitle/>...` tree: `dialog(open, || content)` takes a
//!   closure that builds the content each time the dialog opens, and `dialog_title`,
//!   `dialog_description` and `dialog_footer` are plain functions returning elements.
//! * `open` is a `Signal<bool>` (converted into the dialog's `Model<bool>`); closing is
//!   `open.set(false)`. Escape and a backdrop click close it too, without extra code.
//! * The dialog and the toast stack render in the overlay layer, so where in the tree you put
//!   them does not affect layout.
//! * The toaster is created in the view and `toaster.view()` is mounted once. `VoidToaster` is
//!   `Clone` (not `Copy`): clone it into each closure that fires toasts.

use vexart_rs::framework::{mount, AppOptions};
use vexart_rs::headless::overlays::ToastVariant;
use vexart_rs::reactive::create_signal;
use vexart_rs::styled::{button, Variant, dialog, dialog_description, dialog_footer, dialog_title, toaster};
use vexart_rs::{boxed, El};

/// The view: two buttons, the dialog and the toast stack.
pub fn view() -> El {
    let open = create_signal(false);
    let toasts = toaster();
    let fire = toasts.clone();
    boxed().column().gap(8.0).padding(16.0).children((
        button("Open dialog").on_press(move || open.set(true)),
        button("Fire toast").variant(Variant::Secondary).on_press(move || {
            fire.push("Saved", ToastVariant::Success, Some("Your changes are stored"));
        }),
        // The content closure runs on every open; `open` is `Copy` so it moves in freely.
        dialog(open, move || {
            boxed().column().gap(8.0).children((
                dialog_title("Delete project"),
                dialog_description("This cannot be undone."),
                dialog_footer(button("Close").on_press(move || open.set(false))),
            ))
        })
        .build(),
        toasts.view(),
    ))
}

/// Run it in a terminal.
#[allow(dead_code)]
pub fn run() {
    mount(AppOptions::new("dialog"), |_| view()).expect("mount");
}
````
<!-- /example -->

### (e) A routed two-page app with a loader and a path parameter.

<!-- example:e_router.rs -->
````rust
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
````
<!-- /example -->

### (f) Switching between the light and the dark theme.

<!-- example:f_theme.rs -->
````rust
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
````
<!-- /example -->

### (g) Async data with loading, error and retry states.

<!-- example:g_async.rs -->
````rust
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
````
<!-- /example -->


## 5. Behavioural differences to expect

| Area | TypeScript frontend | Rust frontend |
|---|---|---|
| Layout engine | Flexily (Yoga-compatible, JS) | taffy 0.16 (flex and grid). `tests/layout_ts.rs` pins the TypeScript rules that matter (column boxes fill their parent, row boxes and text keep to their content, `grow` stretches across the main axis, pixel snapping). Known difference: when a row overflows, Flexily shrinks overflowing text to zero while taffy stops at min-content (the longest word), so a too-narrow row can overflow instead of collapsing. |
| Text style inheritance | none either (set per text node) | none: `.color(..)`, `.size(..)` belong to each `text(..)` |
| `className` `items-*` / `justify-*` | map to the *vertical* / *horizontal* screen axes whatever the direction | map to CSS cross / main axes: `flex items-center` (a column) now centres horizontally. Check every `items-*`/`justify-*` in a column; use typed `.align(..)` / `.justify(..)` when in doubt. |
| `lineHeight` | up to 4 is a multiple of the font size | `line_height` is pixels (`class("leading-*")` keeps the multiple) |
| Retained layers | `layer`, auto-promotion, `useInteractionLayer` | none to manage: the frontend decides surfaces (opacity, transforms, clips) and paints only changed 32 px tiles |
| Emission | whole frames, partial opt-in | **partial emission on by default** where configuration comes from the environment (`AppConfig::from_env`, `framework::mount`): behind a capability probe, never in tmux; `VEXART_PARTIAL_EMIT=0` (or `false`, `off`) turns it off, `force` skips the probe. `AppConfig::default()` and `AppConfig::headless` leave it off. |
| Selection | `getSelection`/`setSelection` over text nodes | `El::selectable()` on a text node or container: drag-select across text nodes and wrapped lines, release copies via OSC 52; `hooks::selection()` signal, `App::selected_text()` (separate rows joined by newlines, soft wraps add nothing). Nothing is selectable unless an ancestor opted in. |
| Image formats | PNG, JPEG, GIF | PNG, JPEG, GIF (animated), WebP (animated), BMP, ICO by default; TIFF by feature; no AVIF |
| Terminals | Kitty, Ghostty, Herdr, WezTerm, tmux | Kitty-graphics terminals; **tmux is unsupported** (frames go direct; no placeholder transport; partial emission never arms). Validated only on **Ghostty 1.4.0 / macOS**; not tested on Kitty/WezTerm/Linux. SSH uses the direct transport, local terminals shared memory. Non-TTY stdout is refused unless `AppOptions::allow_non_tty`. |
| Frontends | two (TS and experimental Rust) | one; no JS runtime, no Bun, no npm package |
| Output identity | | not pixel-identical to the TS render (DEC-016); `tests/scene_parity.rs` owns Rust snapshots |
| Hot reload | HMR/Bun watch | `vexart dev` rebuilds and restarts; `--keep-state` keeps `persist`ed signals; no live patching |
| Errors | JS exceptions, `ErrorBoundary` | `Result` values; panics contained by `error_boundary` only while the profile unwinds |
| Threads | single-threaded JS, `await` | the app is single-threaded; background work only through `tasks`/`use_query`/`Route::load` (results delivered on the app thread) |
| Listing | `children` order, keyed `For` | `each` needs `K: Hash + Eq + Clone`; no index |
| Focus ids, `useRouter()` context | strings, context | `NodeId`/`FocusHandle`; `RouteProps.router` or `provide_context(router.clone())` |

## 6. Not available (ranked by how likely a real app is to hit them)

Each item has the workaround. "Gap" means the TypeScript capability exists and the Rust API has no equivalent.

1. **State styles beyond colour/glow/ring.** `hoverStyle`/`focusStyle`/`activeStyle` with `opacity`, `shadow`,
   `gradient`, `borderWidth`, `cornerRadius`, `backdrop*`, `filter`. Workaround: a `Signal<bool>` set from `on_enter`/`on_leave`
   (or `headless::Ix`, which every headless ctx exposes) and a reactive closure on that property. Mechanical to add but it
   touches the paint model; not done.
2. **Separate row/column gap in a flex box** (`rowGap`/`columnGap`, `gap-x-*`/`gap-y-*`). Flex has one `gap`; grids have
   `.grid_gap(column, row)`. Workaround: a grid, or nested rows.
3. **Component-level props** (full list with workarounds in [components.md](migration/components.md) "Gaps"): styled builders
   have no `.class()` or layout props (build to `El` first); `DropdownMenu` has no controlled `open`/`onOpenChange`
   (`overlays::menu_layer` with your own `Model<bool>`); `Dialog` has no `onClose` (observe the model); `Tooltip` has no
   `hideDelay`/`disabled`; the styled `toaster()` hides `position`/`maxVisible`/`defaultDuration` behind `.inner`; `Table` has no
   `showHeader`/column alignment/rich cells; `VirtualList` takes a `count` closure and px heights; `Tabs` has no wrap-around or
   index in its ctx; `Select` has no compound mode, `Combobox` no `renderEmpty`; `Textarea` has no `onCursorChange`/`onKeyDown`/
   `highlighter`, `createTextEditor` no programmatic `undo`/`redo`; `List`, `Table`, `Markdown`, `Diff`, `Code` are built once (wrap
   in `each`/rebuild to react to data); offsets in `Doc`/`EditorHandle` are `char` indices (TS used UTF-16 units).
4. **`focusId` / focus by string id.** Nodes have no string ids. Use `hooks::use_focus()` (`FocusHandle`), `EditorHandle::focus()`,
   or keep the `NodeId` from `El::on_mount`.
5. **`className` tokens** the Rust mapper does not accept (see [class-names.md](migration/class-names.md); unknown tokens are
   ignored, list them with `framework::class::diagnostics("..")`): `transition*`/`duration-*` (use `anim`), state variants other
   than `bg-`/`border-<colour>`/`text-<colour>` (`hover:rounded`, `hover:opacity`, ...), `border-{t,b,l,r}[-n]`,
   `rounded-{t,b,l,r,tl,tr,bl,br}`, `gap-x/y`, `grid*`/`col-span`, `glow-*`, `backdrop-*`, `[#rgba]` 4-digit hex. And the
   semantic difference of `items-*`/`justify-*` (section 5).
6. **Reactive resources.** `createResource(() => id(), fetch)`: no refetch-on-dependency; `use_query`'s fetch cannot read signals.
   Workaround in 2.4. There is no `async`/`await`.
7. **3D transforms** (`perspective`, `rotateX`, `rotateY`) and **`flexBasis`** other than 0.
8. **Canvas `viewport`** as a prop: `canvas::Viewport` is informational; pan/zoom is applied by the caller's drawing code.
9. **`MountHandle`** (`suspend`, `resume`, `destroy`) and **`maxFps`/idle fps caps**: there is no handle; the run loop is
   `runtime::run`/`mount` until `host::request_quit()`. Frame pacing is not configurable (`AppConfig::scroll_speed` caps wheel speed).
10. **Plugin slots** (`TgePlugin`, `SlotRegistry`), **file-system route discovery** (`discoverAppRoutes`, route manifest),
    **`runCli`**, **`createStyles` ids**: dropped on purpose; routes are Rust values, plugins are function calls, Cargo is the CLI.
11. **`getThemeVersion`, `setThemeTokenResolver`**: the theme is a signal; tokens resolve against it.
12. **A packaged headless test harness.** `AppConfig::headless(w, h)` + `App::new` + `feed`/`frame`/`update`/`tree()` are public, but the
    "find a node by text and click it" helpers are not an API; copy the tested ones from section 7.3.
13. **AVIF images**, the **tmux placeholder transport**, **live hot patching**, a CSS-like **declarative `transition` prop**:
    not implemented (see `PARITY.md` "Open work").
14. **Rich children** in typography components (text only), reactive `color` on typography, `Avatar` name/colour, `Checkbox`/
    `Switch` label are static; `createForm` values are `String`.

Fixed while writing this guide (so you will not hit them): CSS hex colour strings (`style::hex`), `vexart_rs::Color`,
`AppConfig::headless`, `leading-*` class tokens (were pixels, are multiples), class `shadow*`, `z-N`, `flex-auto/initial/none`,
`grow-0`, `shrink`, `w-grow`/`h-grow`, `border-1/4/8`, `bg-primary-hover`, `bg-ring-subtle`, and the context API re-exported
from `reactive`.

## 7. Migration checklist and verification

### 7.1 File-by-file checklist (an agent can follow this literally)

1. Read the old app: list entry file, components, hooks usage, `className` strings, `@vexart/*` imports
   (`git grep -n "@vexart/" -- <app path>`).
2. `vexart new <name>`; replace its `src/main.rs` view with your port. Keep modules 1:1 with the old files
   (`foo.tsx` -> `foo.rs`), one `pub fn foo(args) -> El` per old component; props that were reactive (`props.x()`/accessors)
   become `impl IntoReactive<T>` or `impl Fn() -> T + 'static` arguments, children become `El`/`impl IntoChildren`.
3. Per file, in order:
   a. Imports: `@vexart/engine` -> `vexart_rs::{boxed, text, image, El, ...}`; `@vexart/styled` -> `vexart_rs::styled::*`;
      `@vexart/headless` -> `vexart_rs::headless::*`; `@vexart/app` -> `vexart_rs::framework::*`; `solid-js` -> `vexart_rs::reactive::*`
      and `vexart_rs::{show, each}`.
   b. State: `createSignal` -> `create_signal` (one `Signal`; `count()` -> `count.get()`; `setCount(v)` -> `count.set(v)`;
      `setCount(n => n + 1)` -> `count.update(|n| *n += 1)` or `count.set(count.get_untracked() + 1)`).
   c. JSX -> builders using section 3.2. `<box a={..} b={..}>` -> `boxed().a(..).b(..)`. Dynamic values -> closures. Strings in
      `<text>` -> `text(..)` (closure for anything that changes).
   d. Control flow -> section 2.2. Contexts -> `provide_context`/`use_context`.
   e. Components -> `docs/migration/components.md` (prop-level) and sections 3.5-3.7. Compound parts -> arguments.
   f. `className` -> keep as `.class("..")` after checking `class-names.md` and `diagnostics()`, or replace by typed builders
      (preferred; they are compiler-checked).
   g. Effects/timers/async -> sections 2.3-2.4.
   h. Routes -> `framework::router`; layout components -> `Route::layout`; `useRouter()` -> `RouteProps.router` or context.
4. After each file: `cargo check`; after the app compiles: `cargo clippy --release`.
5. Add headless tests (7.3) for each ported screen: build the view with `App::new(AppConfig::headless(w, h), view)`, drive it with
   `feed`, assert on `tree()`.
6. Run `vexart dev --devtools`, then verify visually and by script (7.2).
7. Check section 6 against the old app's features; for each hit apply the workaround or ask for a decision.

### 7.2 Verifying with `vexart inspect`

```sh
vexart dev --devtools                       # prints the socket; keep it running
vexart inspect tree                         # ids, kinds, absolute pixel rectangles, text, focus/hover
vexart inspect find --text "Save"           # exact text; --contains, --kind, --focusable
vexart inspect click --text "Save"          # waits for idle; --no-wait to return at once
vexart inspect key tab && vexart inspect type "hello" && vexart inspect key enter
vexart inspect scroll 400 300 5             # x y dy [dx]
vexart inspect state                        # values the app exposed with devtools::expose
vexart inspect screenshot /tmp/now.png      # a PNG of the current frame
vexart inspect stats                        # frame times, damage, emitted bytes, memory
vexart inspect quit
```

Compare the tree against the old app's layout (`tree` has the pixel rectangles), take a screenshot of each screen and
compare it with the old one by eye. `vexart mcp` offers the same operations to an MCP client.

### 7.3 Headless `App` tests

No terminal or GPU is needed: `AppConfig::headless(width, height)` builds a lazy-GPU, discard-presentation configuration. These helpers
(`native/vexart-rs/examples/migration/harness.rs`, tested) find a node by text, click it and press keys; copy them into your crate's
`tests/common/mod.rs`:

<!-- example:harness.rs -->
````rust
//! Headless test helpers for a ported app: build the view without a terminal or GPU, find a node
//! by its text, click it, press keys. Copy this into your crate's `tests/common/mod.rs`.
#![allow(dead_code)]

use vexart_rs::{App, AppConfig, El, NodeId};

/// An app with no terminal and no GPU: layout, input and tree logic only.
pub fn app(w: u32, h: u32, view: impl FnOnce() -> El) -> App {
    App::new(AppConfig::headless(w, h), view).expect("a lazy context needs no adapter")
}

/// The first node (depth first) whose text is `needle`.
pub fn find_text(a: &App, needle: &str) -> Option<NodeId> {
    let mut stack = vec![a.tree().root()?];
    while let Some(n) = stack.pop() {
        if a.tree().node(n)?.text == needle {
            return Some(n);
        }
        stack.extend(a.tree().children(n));
    }
    None
}

/// An SGR-pixel mouse press and release at the centre of `node`, then one update.
pub fn click(a: &mut App, node: NodeId) {
    let r = a.tree().abs_rect(node).expect("laid out");
    let (x, y) = ((r[0] + r[2] / 2.0) as u32 + 1, (r[1] + r[3] / 2.0) as u32 + 1);
    a.feed(format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m").as_bytes());
    a.update();
}

/// Type text and press keys: `press(&mut a, b"abc")`, `b"\t"` Tab, `b"\r"` Enter, `b"\x1b[B"` Down.
pub fn press(a: &mut App, bytes: &[u8]) {
    a.feed(bytes);
    a.update();
}
````
<!-- /example -->


Keys are bytes: `b"\t"` (Tab), `b"\r"` (Enter), `b"\x1b[B"` (Down), `b"abc"` (text). Run `a.update()` (or `a.frame()`) after
input to apply changes, `tasks::wait_idle(ms)` then `a.update()` after anything asynchronous, `a.in_root(|| signal.set(..))` to
write signals from the test, and `a.render_rgba()` for pixels. The compiled tests of section 4 (`tests/migration.rs`) are the
reference for every pattern (form typing, list keys, dialogs, routes with loaders, theme switches, queries).

## Keeping this guide true

* `cargo test --release -p vexart-rs --test migration` compiles the examples, drives them, and fails if section 4 differs
  from the files.
* Every `ident` in the tables was grepped against `native/vexart-rs/src`; when you rename or remove an API, grep this file
  and `docs/migration/*.md`.
