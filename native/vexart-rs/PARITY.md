# TypeScript surface vs `vexart-rs`

> **Historical checklist.** The TypeScript frontend was removed (DEC-017, last commit with it: `0b1c4cc`), so this
> file compares `vexart-rs` against an API that no longer exists in the tree. It is kept as a record of which
> features the Rust frontend covers; the package paths named below are in git history, not on disk.

Every *value* export (functions, classes, constants) of `@vexart/headless` `public.ts`,
`@vexart/styled` `public.ts`, `@vexart/engine` `public.ts` and `@vexart/app` `public.ts`, with its
Rust equivalent. Type-only exports are not listed one by one: each maps to the Rust type of the
same role (a props type becomes the builder's methods, a `*RenderContext` becomes the `*Ctx` struct
passed to the render closure).

Status: **done** (same behaviour), **partial** (works, a stated part is missing or shaped
differently), **missing** (not implemented; reason given), **n/a** (a JavaScript/Solid concept
with no Rust meaning; what replaces it is named).

Count of table rows (a row can cover several exports, e.g. the nine typography components):
headless 55 (52 done, 1 partial, 2 n/a), styled 48 (47 done, 1 n/a), engine 59 (50 done, 2 partial,
7 n/a), app 25 (13 done, 1 partial, 11 n/a). Nothing is marked missing: what is not carried over is
either n/a or listed under "Dropped on purpose" and "Open work".

Compound TypeScript components (`SelectTrigger`/`SelectContent`/`SelectItem`, `Dialog*`,
`DropdownMenu*`) are one function here that takes the parts as arguments or closures: the Rust
API is one call, not a tree of JSX parts.

## `@vexart/headless`

| TS export | Rust | Status |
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

## `@vexart/styled`

| TS export | Rust | Status |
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

## `@vexart/engine`

| TS export | Rust | Status |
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

## `@vexart/app`

| TS export | Rust | Status |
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

Route features: `keepAlive` (`Route::keep_alive`), per-route `loading` and `error` views and an
async `loader` (`Route::load`, `Route::loading`, `Route::error`, with retry) are done. Added over the
TS router: redirects and guards.

## Not in the TypeScript API, added here

`on_mouse_move/over/out`, `white_space` / `word_break` text control (including break-all),
`El::border_between`, `El::scroll_speed`, animated GIF and WebP, WebP/BMP/ICO/TIFF through cargo
features (`image-formats`, `image-tiff`), `EditorHandle`, `error_boundary`, the overlay stack
(`overlay` module), the `bench` example with a stand-in Kitty terminal.

## Type-only exports

Not counted one by one above. Each maps to the Rust type of its role: `*Props` types are the
builder methods of the element or component, `*RenderContext` / `*Context` types are the `*Ctx`
structs handed to render closures, `InputSubscriber`, `KeyboardState`, `MouseState`, `DragState`,
`HoverState`, `QueryResult`, `MutationResult`, `TextSelection`, `FocusEvent` / `KeyEvent` /
`MouseEvent` / `PasteEvent` / `ResizeEvent` are the structs and enums of `events`, `hooks`, `data`.
Types that describe JSX typing (`JSX.IntrinsicElements`, `Component`, `ParentProps`, `Accessor` and
the like) have no Rust counterpart: functions returning `El` replace them.

## Dropped on purpose (Rust-first; not needed)

* Plugin slots (`@vexart/app` extension points): Rust apps compose by calling functions.
* File-system route discovery (`discoverAppRoutes`, `routeFilePathToRoutePath`, the manifest
  writer): routes are Rust values.
* JSX- and Solid-specific exports (`createComponent`, `createContext`, `Match`, `Switch`,
  `RouterProvider`, `Page`, the theme-token resolver hooks): the language already provides them.
* `useInteractionLayer` (see its row).
* Cross-pixel parity with the TypeScript render is not a goal (DEC-016): `scene_parity` owns Rust
  snapshots (the TypeScript goldens were removed with the TypeScript frontend).

## Open work

* AVIF images: the decoder is the native dav1d, a heavy native dependency; not offered.
* Remaining layout and paint differences against the TypeScript render are listed with the scene
  table in the README (overflowing rows shrink text differently: Flexily shrinks to zero, taffy to
  min-content).
* A layout tree owned by this crate (taffy's traits on `Tree`): evaluated and not done, see the README's "Layout tree ownership" (rounding was made incremental instead).
* One `App` per process thread: the hooks, overlay stack, timers and theme are thread-local
  state (about twenty cells in `hooks`, `overlay`, `timers`, `tasks`, `reactive`, `host`, `fonts`,
  `error`). A second `App` on a thread hits the first one's disposed global signals. Lifting this
  means moving that state into a context object swapped in on every `App` entry point; the cost
  on the hot path would be small, but the change touches every module and the free-function
  component API (which has no `App` to reach), so it is not done. Use one process per `App`
  (the `bench` example does).
* tmux placeholder transport (unicode placeholders) for the Rust frontend: the engine has the
  placeholder encoder (`vexart-core` `kitty/placeholder*.rs`), so the work is wiring `AppConfig`
  and the cell grid/diacritics layout into `present`; not done.
* Declarative per-element transitions: `anim::create_transition` / `create_spring` drive signals,
  which covers the use; a CSS-like `transition` prop is not added.
