# Component prop-level table: TS (0b1c4cc) -> vexart-rs

Rust paths are relative to crate `vexart_rs` (native/vexart-rs/src). Names verified against source by the section authors.

## Gaps
Ranked most-likely-to-matter first. "all" = every component.

1. **all / `className`**: styled builders have no `.class()`. Workaround: `.build()` to `El`, then `El::class(..)` (applies to root element only; for Input/Textarea it no longer feeds the inner theme).
2. **all / `focusId`**: no id-based focus (nodes have no string ids). Workaround: `hooks::use_focus()`; `EditorHandle::focus()` for input/textarea; focus follows tree order.
3. **Button (headless+styled) / `onPress(event)`**: Rust `on_press` is `Fn()` with no `PressEvent`. Workaround: `El::on_press(impl Fn(&mut Event))` on the built element.
4. **Input / Textarea (styled and headless) / `theme` (InputTheme, TextareaTheme)**: no per-instance theme on styled; headless uses `EditorTheme` (text, placeholder, caret, selection, size) and you style the box you return from `render`. Styled Input has fixed height 33px, no `max_length`. Workaround: `set_theme` or headless `editor`.
5. **Input / Textarea ctx**: `EditorCtx` has no `value`, `displayText`, `cursor`, `selection`, `blink`. Workaround: read the model and `EditorHandle`.
6. **Textarea / `onCursorChange`, `onKeyDown`, `onPaste`**: missing (key/paste only reach a parent handler for events the editor leaves unhandled). Workaround: poll `EditorHandle::cursor_row_col()`, `KeyBinding`, `hooks::on_input`.
7. **Textarea / `highlighter`, `language`, accent `color` (styled), handle `cursorColor`, handle `extmarks`**: missing (`ExtmarkManager` exists standalone but is not wired to the editor).
8. **createTextEditor / `undo()`, `redo()`, `canUndo`, `canRedo`, `maxHistory`, `blinkInterval`, `startBlink/stopBlink/blink`**: no programmatic access; history internal (cap 200), blink fixed 530 ms; undo only by Ctrl+Z/Y keys. Offsets are `char` indices in `Doc`/`EditorHandle` (TS: UTF-16), byte offsets in `previous_code_point_offset`/`next_code_point_offset`.
9. **Select / compound mode (`SelectTrigger`, `SelectContent`, `SelectItem`, `children`)**: replaced by `Vec<SelectOption>` + three render closures (headless `select`); no styled compound equivalent. Trigger ctx has no `placeholder`. Options are a static snapshot (not reactive; same for Combobox, RadioGroup).
10. **Combobox / `renderEmpty`, ctx `selectedLabel`**: missing. `filter` must be a non-capturing `fn(&ComboOption, &str) -> bool`, not a closure. Typing is a simplified key handler (no caret, selection, paste).
11. **DropdownMenu (headless+styled) / `open`, `defaultOpen`, `onOpenChange`**: open state is internal. `useDropdownMenuContext` has no `setOpen/toggle/close`. Workaround: `overlays::menu_layer` + your own `Model<bool>`. Also missing: content `width`, `maxHeight` (fixed 320), `sideOffset` (fixed 4), `zIndex`, default minWidth 128, item/label `inset`, rich (non-text) item/label children.
12. **Dialog / `onClose`, overlay `onClick`/children, panel `className`**: closing is `open.set(false)`; observe with `Model::on_change` / `Model::controlled`. Dialog title/description take text only. `DialogOpts` has no `Default`.
13. **Popover / `modal` default**: TS default true; Rust focus trap is opt-in (`trap_focus()`), background not blocked; `offset` fixed 4; styled `width` px only; panel `className` missing; toggling is not automatic.
14. **Tooltip / `hideDelay`, `disabled`, `offset`, alignment**: missing (offset fixed 4, centre alignment, no defaults for placement/delay); styled label is static `&str`.
15. **Toaster (styled) / `position`, `maxVisible`, `defaultDuration`, per-toast `duration`, `dismissAll`**: not options on `styled::toaster()`; reachable via `VoidToaster { inner: Toaster::new(ToasterOpts{..}) }` / `.inner`. (Headless: no functional gap; ids are per `Toaster`.)
16. **Table (headless+styled) / `showHeader`, `Column.align` rendering, cell content other than `String`, `onRowSelect(row)`**: header always shown; align field exists but unused; rows positional `Vec<Vec<String>>` (column key not used for lookup); select callback gives index only.
17. **VirtualList / `items: T[]`, `height` "grow"/"100%", `overscan`, `keyboard`, `highlighted`, Space-select, `onSelect` (styled)**: items become a `count` closure + `render_item(usize, ItemCtx)`; height px only; overscan fixed 3; no keyboard toggle; styled `onSelect` is a no-op; Space does not select.
18. **List / Table / Markdown / Diff / Code reactivity**: built once (not reactive); wrap in `each`/rebuild. Custom item render in styled List needs headless `list`.
19. **useListNavigation / createListNavigation**: `Nav` is a stateless key mapper: no selectedIndex accessor, no `onSelect`/`onSelectedChange`, no clamp when count shrinks, no public `pageNext/pagePrev`.
20. **Tabs / `TabCtx.index`, wrap-around (`loop: true`)**: missing; no wrap at ends.
21. **Slider / ctx `min`, `max`, `dragging`; styled `width` "grow"/percent; arrow-key step snapping**: missing (width `f32` px only; arrows do not snap to `step`, only drag does).
22. **RadioGroup / ctx `index`**: missing.
23. **Progress / ProgressBar / ctx `width`, `height`, `fillWidth`; `max` default 100; styled `width` "grow"/percent**: missing.
24. **ScrollView / `scrollX`, `scrollY`, `direction`, `paddingX/Y`, `alignX/Y` (styled builder), `scrollbarTrackColor`, `contentHeight`/`viewportHeight` on handle**: styled builder lacks them (use `El` methods on `.build()`); only thumb drawn; handle exposes `max_y`/`max_x`; `scroll_view` always applies `.scroll_y()`; default direction Row, not column.
25. **Markdown / pluggable `tokenizer`, `color`, inline markup in table cells, nested lists**: not supported (supply your own `Vec<Block>`; set `theme.fg`; nested lists flattened). `parseFallbackMarkdown` n/a.
26. **Code / async (Promise) `highlighter`, `defaultFg`; reactive `language`/`highlighter`/`streaming`**: missing/static.
27. **Diff / `children` (custom line renderer), `DIFF_DEFAULTS`, reactive `createDiff`**: missing; some theme fields are `Color` not `Paint`. Styled Code/Markdown/Diff have no `theme` override (use headless `code`, `markdown_view`, `diff_view` with theme structs).
28. **OverlayRoot / `zIndex`**: no component (portals mount in the overlay layer automatically). Use `El::portal`.
29. **Typography / `children` rich JSX, reactive `color`**: text only; static `Color`.
30. **Avatar `name`/`color`, Checkbox/Switch `label`**: static props, not reactive.
31. **createForm / typed values**: values are `String` only; access through `form.field("x")`, `form.dirty(name)`. No validator helpers (TS exported none either).
32. **Theme / `getThemeVersion`, `voidThemeTokenResolver`**: n/a (theme is a signal). `createTheme` = struct update `Theme { .., ..Theme::dark() }`; hex colours via `rgba(..)` or `style::hex(..)`.

Naming note: styled button enums are `styled::Variant` and `styled::Size`; `vexart_rs::button` at crate root is a different, unstyled widget.

---

# Part A: headless inputs (prop level)

Paths: Rust headless = `vexart_rs::headless::inputs::*` (`native/vexart-rs/src/headless/inputs.rs`), editor core = `vexart_rs::headless::editor::*` (`editor.rs`), styled = `vexart_rs::styled::*` (`styled/inputs.rs`, re-exported flat via `styled/mod.rs`; every styled builder implements `From<X> for El` and `IntoChildren`, so it can be passed as a child or `.into()`/`.build()` to `El`).
Common idioms (verified in `headless/mod.rs`):
- State: `Model<T>` with `Model::local(initial)` (uncontrolled; `From<bool|f32|&str|String|usize>` so `true.into()`, `"abc".into()`), `Model::bound(sig: Signal<T>)` (a `Signal<T>` converts via `From`), `Model::controlled(get: impl Fn()->T, on_change: impl Fn(T))` (TS `value`+`onChange`), `model.on_change(impl Fn(&T))` (runs before the write). TS `value`/`defaultValue`/`onChange` -> one `Model<T>` argument.
- `disabled`: `impl IntoFlag` = `bool | Signal<bool> | Flag | Fn()->bool` (`Flag = Rc<dyn Fn()->bool>`). TS `disabled?: boolean` -> same, reactive.
- `focusId`: no equivalent on any component (see Gaps). Focus order is tree order; programmatic focus via `hooks::use_focus()`/`FocusHandle::focus()` or `EditorHandle::focus()`.
- `Ix { hover, press, focus: Signal<bool> }` is in every headless ctx; `ix.attach(el)` is done by the component, the returned `El` is already the focus stop (TS `*Props` spread is not needed).
- `className` / layout props: styled builders have no `.class()`; use `El::from(builder).class("...")` (`framework/class.rs`, `El::class(&str)`) or any `El` method (`.width(Dim)`, `.padding(f32)`, `.margin(f32)`...) on the built element. For headless, the render closure returns the `El`, so style it there.
- Every headless fn takes render closures that return `El`; TS `renderX` props -> closure args (listed per component).

---

### Button -> `headless::inputs::button`
`pub fn button(disabled: impl IntoFlag, on_press: impl Fn() + 'static, render: impl FnOnce(ButtonCtx) -> El) -> El`
Styled: `styled::button(label: impl IntoReactive<String>) -> styled::Button` (name `Button` in `styled` collides conceptually with `events::Button` mouse enum; the headless ctx is `ButtonCtx`).

| TS prop | Rust equivalent | note |
|---|---|---|
| `onPress?: () => void` | `on_press: impl Fn() + 'static` (2nd arg); styled `Button::on_press(impl Fn() + 'static)` | no event argument (TS styled passed `PressEvent`; headless TS had none) |
| `disabled?: boolean` | `disabled: impl IntoFlag` (1st arg); styled `Button::disabled(impl IntoFlag)` | press ignored while true; styled also dims to 0.5 |
| `focusId?: string` | removed | no focus ids; see Gaps |
| `renderButton(ctx)` | `render: impl FnOnce(ButtonCtx) -> El` (3rd arg) | |
| ctx `focused: boolean` | `ctx.ix.focus: Signal<bool>` | signal, read with `.get()` in reactive props |
| ctx `pressed: boolean` | `ctx.ix.press: Signal<bool>` | |
| ctx `disabled: boolean` | `ctx.disabled: Flag` | call `(ctx.disabled)()` |
| ctx `buttonProps.onPress / focusable` | removed (automatic) | the component adds `.focusable().on_press(..)` to the element your closure returns |
| (hover, new in Rust) | `ctx.ix.hover: Signal<bool>` | TS used engine `hoverStyle` |
| Enter/Space activation | built in via `on_press` (Enter/Space/click all dispatch press) | |
| styled `variant?: VoidButtonVariant` | `Button::variant(Variant)`; `styled::Variant::{Default,Secondary,Outline,Ghost,Destructive,Link}` | TS `VOID_BUTTON_VARIANT` consts -> enum |
| styled `size?: VoidButtonSize` | `Button::size(Size)`; `styled::Size::{Xs,Sm,Default,Lg,Icon,IconSm,IconLg}` | |
| styled `children?: JSX.Element` | label: `button(label)` constructor arg (`IntoReactive<String>`, so a closure/signal is reactive); rich children: `Button::content(el: El)` | |
| styled `className?: string` | `El::from(styled::button("x")).class("...")` | applied after the built styles |
| width/height/padding (via className) | `El` methods on the built element | |

### Checkbox -> `headless::inputs::checkbox`
`pub fn checkbox(model: impl Into<Model<bool>>, disabled: impl IntoFlag, render: impl FnOnce(ToggleCtx) -> El) -> El`
Styled: `styled::checkbox(checked: impl Into<Model<bool>>) -> styled::Checkbox`

| TS prop | Rust equivalent | note |
|---|---|---|
| `checked: boolean` | `model: impl Into<Model<bool>>` (1st arg) | `true.into()` uncontrolled; `Model::controlled(..)`; a `Signal<bool>` |
| `onChange?: (checked:boolean)=>void` | `Model::on_change(impl Fn(&bool))` on the model, or styled `Checkbox::on_change(impl Fn(&bool) + 'static)` | the callback gets `&bool` (the new value) |
| `disabled?: boolean` | `disabled: impl IntoFlag`; styled `Checkbox::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `renderCheckbox(ctx)` | `render: impl FnOnce(ToggleCtx) -> El` | `ToggleCtx` shared with `switch`/`toggle` |
| ctx `checked` | `ctx.checked: Rc<dyn Fn() -> bool>` | |
| ctx `focused` | `ctx.ix.focus: Signal<bool>` | |
| ctx `disabled` | `ctx.disabled: Flag` | |
| ctx `toggleProps` | removed (automatic) | component adds `.focusable().on_press(..)` (click/Enter/Space flip the model) |
| styled `label?: string` | `Checkbox::label(&str)` | |
| styled `className?: string` | `El::from(checkbox(..)).class("...")` | |

### Switch -> `headless::inputs::switch`
`pub fn switch(model: impl Into<Model<bool>>, disabled: impl IntoFlag, render: impl FnOnce(ToggleCtx) -> El) -> El`
Styled: `styled::switch(checked: impl Into<Model<bool>>) -> styled::Switch`

| TS prop | Rust equivalent | note |
|---|---|---|
| `checked: boolean` | `model: impl Into<Model<bool>>` | as Checkbox |
| `onChange?: (checked)=>void` | `Model::on_change(impl Fn(&bool))`; styled `Switch::on_change(impl Fn(&bool) + 'static)` | |
| `disabled?: boolean` | `disabled: impl IntoFlag`; styled `Switch::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `renderSwitch(ctx)` | `render: impl FnOnce(ToggleCtx) -> El` | |
| ctx `checked` / `focused` / `disabled` / `toggleProps` | `ctx.checked: Rc<dyn Fn()->bool>` / `ctx.ix.focus: Signal<bool>` / `ctx.disabled: Flag` / removed (automatic) | |
| styled `label?: string` | `Switch::label(&str)` | |
| styled `className?: string` | `El::from(switch(..)).class("...")` | |
| (shared helper) `createToggle` / `ToggleRenderContext` | `headless::inputs::toggle(model, disabled, render)` + `ToggleCtx` | checkbox/switch are aliases of it |

### RadioGroup -> `headless::inputs::radio_group`
`pub fn radio_group(model: impl Into<Model<String>>, options: Vec<RadioOption>, disabled: impl IntoFlag, render_option: impl Fn(&RadioOption, RadioCtx) -> El, render_group: impl FnOnce(Vec<El>) -> El) -> El`
Styled: `styled::radio_group(value: impl Into<Model<String>>, options: Vec<RadioOption>) -> styled::RadioGroup`

| TS prop | Rust equivalent | note |
|---|---|---|
| `value?: string` | `model: impl Into<Model<String>>` (1st arg) | `"a".into()` uncontrolled; `Model::controlled`; `Signal<String>` |
| `onChange?: (value:string)=>void` | `Model::on_change(impl Fn(&String))`; styled `RadioGroup::on_change(impl Fn(&String) + 'static)` | |
| `options: RadioOption[]` | `options: Vec<RadioOption>`; `RadioOption { value: String, label: String, disabled: bool }`, `RadioOption::new(value: &str, label: &str)` (enabled) | per-option disabled: set the `disabled` field |
| `disabled?: boolean` | `disabled: impl IntoFlag`; styled `RadioGroup::disabled(impl IntoFlag)` | whole group |
| `focusId?: string` | removed | the group element is the single focus stop |
| `renderOption(option, ctx)` | `render_option: impl Fn(&RadioOption, RadioCtx) -> El` | |
| `renderGroup?(children)` | `render_group: impl FnOnce(Vec<El>) -> El` (required in Rust; TS default was a column box) | styled: `RadioGroup::row()` for a row (gap 16) else column (gap 8) |
| ctx `selected: boolean` | `ctx.selected: Rc<dyn Fn() -> bool>` | |
| ctx `focused: boolean` | `ctx.focused: Rc<dyn Fn() -> bool>` | selected AND group focused |
| ctx `disabled: boolean` | `ctx.disabled: bool` | per-option only (static); the group `disabled` flag is yours to combine |
| ctx `index: number` | removed: `options.iter().position(..)` / `.enumerate()` over your `Vec` | not in `RadioCtx` |
| ctx `optionProps.onPress` | removed (automatic) | click selects and focuses the group |
| (new in Rust) | `ctx.hover: Signal<bool>` | |
| styled `direction?: "column"\|"row"` | `RadioGroup::row()` (no arg; default column) | |
| keyboard | arrows and `hjkl` (`Nav` Both, looping), Space/Enter selects first if none | |

### Slider -> `headless::inputs::slider`
`pub fn slider(model: impl Into<Model<f32>>, opts: SliderOpts, disabled: impl IntoFlag, render: impl FnOnce(SliderCtx) -> El) -> El`
Styled: `styled::slider(value: impl Into<Model<f32>>) -> styled::Slider`

| TS prop | Rust equivalent | note |
|---|---|---|
| `value: number` | `model: impl Into<Model<f32>>` | `50.0f32.into()`; `Model::controlled`; `Signal<f32>` |
| `onChange: (value:number)=>void` (required) | `Model::on_change(impl Fn(&f32))`; styled `Slider::on_change(impl Fn(&f32) + 'static)` | |
| `min?: number` (def 0) | `SliderOpts::min: f32` (def 0.0); styled `Slider::range(min: f32, max: f32)` | `SliderOpts::default()` |
| `max?: number` (def 100) | `SliderOpts::max: f32` (def 100.0); styled `Slider::range(min, max)` | |
| `step?: number` (def 1) | `SliderOpts::step: f32` (def 1.0); styled `Slider::step(f32)` | |
| `largeStep?: number` (def step*10) | `SliderOpts::large_step: Option<f32>` (`None` = 10 steps); styled `Slider::large_step(f32)` | |
| `disabled?: boolean` | `disabled: impl IntoFlag`; styled `Slider::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `renderSlider(ctx)` | `render: impl FnOnce(SliderCtx) -> El` | the returned element IS the track and focus stop (pointer x is mapped to its rect) |
| ctx `value` | `ctx.value: Rc<dyn Fn() -> f32>` | |
| ctx `min`, `max` | removed: use your own `SliderOpts` values (captured in the closure) | not in `SliderCtx` |
| ctx `percentage` | `ctx.percent: Rc<dyn Fn() -> f32>` | 0..=100 |
| ctx `focused` | `ctx.ix.focus: Signal<bool>` | |
| ctx `disabled` | `ctx.disabled: Flag` | |
| ctx `dragging` | `ctx.ix.press: Signal<bool>` | true from mouse-down to mouse-up (closest equivalent) |
| ctx `trackProps` (ref, onMouseDown/Move/Up, focusable, onPress) | removed (automatic) | component wires mouse down, `on_drag` with pointer capture, keys |
| styled `width?: SizingUnit` | `Slider::width(f32)` px only (default 220) | percent/`"grow"` not accepted: wrap/override via `El::width` on the built element |
| styled `showValue?: boolean` | `Slider::show_value(bool)` (default true) | |
| styled `className?: string` | `El::from(slider(..)).class("...")` | |
| keyboard | arrows and `hjkl` by `step`, PageUp/Down by `large_step`, Home/End | Rust clamps but arrow results are not snapped to `step`; drag is snapped |

### Select (+ SelectTrigger / SelectContent / SelectItem) -> `headless::inputs::select`
`pub fn select(model: impl Into<Model<String>>, options: Vec<SelectOption>, disabled: impl IntoFlag, render_trigger: impl FnOnce(SelectCtx) -> El, render_option: impl Fn(&SelectOption, OptionCtx) -> El + 'static, render_list: impl Fn(Vec<El>) -> El + 'static) -> El`
Styled: `styled::select(value: impl Into<Model<String>>, options: Vec<SelectOption>) -> styled::Select`
The TS compound parts do not exist: options are a `Vec`, the floating menu is built in (`overlays::menu_layer`, Below/Start, gap 4).

| TS prop | Rust equivalent | note |
|---|---|---|
| `value?: string` | `model: impl Into<Model<String>>` | empty string = nothing selected |
| `onChange?: (value:string)=>void` | `Model::on_change(impl Fn(&String))`; styled `Select::on_change(impl Fn(&String) + 'static)` | |
| `options?: SelectOption[]` | `options: Vec<SelectOption>`; `SelectOption { value: String, label: String, disabled: bool }`, `SelectOption::new(value: &str, label: &str)` | |
| `placeholder?: string` | styled `Select::placeholder(&str)` (default "Select…"); headless: none, show it yourself when `(ctx.label)().is_empty()` | |
| `disabled?: boolean` | `disabled: impl IntoFlag`; styled `Select::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `renderTrigger?(ctx)` | `render_trigger: impl FnOnce(SelectCtx) -> El` (required) | |
| `renderOption?(option, ctx)` | `render_option: impl Fn(&SelectOption, OptionCtx) -> El + 'static` | |
| `renderContent?(children)` | `render_list: impl Fn(Vec<El>) -> El + 'static` | |
| `children?` (compound API) | removed: pass `options` | |
| trigger ctx `selectedLabel: string\|undefined` | `ctx.label: Rc<dyn Fn() -> String>` | empty string instead of `undefined` |
| trigger ctx `placeholder` | removed from ctx (capture your own string in the closure) | |
| trigger ctx `open` | `ctx.open: Rc<dyn Fn() -> bool>` | |
| trigger ctx `focused` | `ctx.ix.focus: Signal<bool>` | |
| trigger ctx `disabled` | `ctx.disabled: Flag` | |
| (new in Rust) | `ctx.ix.hover`, `ctx.ix.press` | |
| option ctx `highlighted` | `OptionCtx::highlighted: Rc<dyn Fn() -> bool>` | |
| option ctx `selected` | `OptionCtx::selected: Rc<dyn Fn() -> bool>` | |
| option ctx `disabled` | `OptionCtx::disabled: bool` | |
| `SelectTrigger` `{children}` | removed: the element returned by `render_trigger` | |
| `SelectContent` `{children}` | removed: `render_list` wraps the rows | |
| `SelectItem` `{value, disabled?, children}` | removed: one `SelectOption { value, label, disabled }` + `render_option` | custom item children -> draw in `render_option` |
| styled `width?: SizingUnit` | `Select::width(impl Into<Dim>)` (px `180.0`, `pct(..)`, `grow()`; default Grow) | |
| styled `className?: string` | `El::from(select(..)).class("...")` | |
| keyboard | Enter/Space open and (open) select highlighted; Down/Up open or move; Escape and outside click close | |

### Combobox -> `headless::inputs::combobox`
`pub fn combobox(model: impl Into<Model<String>>, options: Vec<ComboOption>, filter: fn(&ComboOption, &str) -> bool, disabled: impl IntoFlag, render_field: impl FnOnce(ComboCtx) -> El, render_option: impl Fn(&ComboOption, OptionCtx) -> El + 'static, render_list: impl Fn(El) -> El + 'static) -> El`
Styled: `styled::combobox(value: impl Into<Model<String>>, options: Vec<ComboOption>) -> styled::Combobox`

| TS prop | Rust equivalent | note |
|---|---|---|
| `value?: string` | `model: impl Into<Model<String>>` | |
| `onChange?: (value:string)=>void` | `Model::on_change(impl Fn(&String))`; styled `Combobox::on_change(impl Fn(&String) + 'static)` | fires on pick only |
| `options: ComboboxOption[]` | `options: Vec<ComboOption>`; `ComboOption { value: String, label: String, disabled: bool }`, `ComboOption::new(value: &str, label: &str)` | TS type `ComboboxOption` -> `ComboOption` |
| `placeholder?: string` | styled `Combobox::placeholder(&str)` (default "Search…"); headless: none, show it yourself when `(ctx.query)().is_empty()` | |
| `disabled?: boolean` | `disabled: impl IntoFlag`; styled `Combobox::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `filter?: (option, query)=>boolean` | `filter: fn(&ComboOption, &str) -> bool` (3rd arg; plain `fn`, non-capturing); styled `Combobox::filter(fn(&ComboOption, &str) -> bool)`; default `headless::inputs::default_filter` | closures that capture state are not accepted |
| `renderInput(ctx)` | `render_field: impl FnOnce(ComboCtx) -> El` | you only draw the field; the typing/keys are handled for you |
| `renderOption(option, ctx)` | `render_option: impl Fn(&ComboOption, OptionCtx) -> El + 'static` | |
| `renderContent?(children)` | `render_list: impl Fn(El) -> El + 'static` | receives ONE column `El` of rows, not a Vec |
| `renderEmpty?()` | missing | see Gaps |
| input ctx `inputValue` | `ctx.query: Rc<dyn Fn() -> String>` | |
| input ctx `placeholder` | removed from ctx (capture it) | |
| input ctx `open` | `ctx.open: Rc<dyn Fn() -> bool>` | |
| input ctx `focused` | `ctx.ix.focus: Signal<bool>` | |
| input ctx `disabled` | `ctx.disabled: Flag` | |
| input ctx `selectedLabel` | missing | derive: `options.iter().find(|o| o.value == model.get()).map(|o| o.label.clone())` |
| option ctx `highlighted` / `selected` / `disabled` | `OptionCtx::highlighted: Rc<dyn Fn()->bool>` / `OptionCtx::selected: Rc<dyn Fn()->bool>` / `OptionCtx::disabled: bool` | same `OptionCtx` as select |
| styled `width?: SizingUnit` | `Combobox::width(impl Into<Dim>)` | |
| styled `className?: string` | `El::from(combobox(..)).class("...")` | |
| typing | the field is NOT a text editor: the key handler builds the query from `Key::Char`/Backspace (no caret, selection, paste, IME) | |

### Input (incl. InputTheme) -> `headless::inputs::editor` (single line)
`pub fn editor(opts: EditorOpts, render: impl FnOnce(EditorCtx, El) -> El) -> El` with `EditorOpts::multiline = false` (default). Options: `EditorOpts::new(value: impl Into<Model<String>>, theme: EditorTheme) -> EditorOpts`, then set pub fields.
Styled: `styled::input(value: impl Into<Model<String>>) -> styled::Input`

| TS prop | Rust equivalent | note |
|---|---|---|
| `value: string` | `EditorOpts::value: Model<String>` / `EditorOpts::new(value, theme)`; styled `input(value)` | |
| `onChange?: (value)=>void` | `Model::on_change(impl Fn(&String))`; styled `Input::on_change(impl Fn(&String) + 'static)` | |
| `onSubmit?: (value)=>void` | `EditorOpts::on_submit: Option<Rc<dyn Fn(String)>>`; styled `Input::on_submit(impl Fn(String) + 'static)` | Enter (single line) |
| `placeholder?: string` | `EditorOpts::placeholder: String`; styled `Input::placeholder(&str)` | shown only when empty AND unfocused |
| `disabled?: boolean` | `EditorOpts::disabled: Flag`; styled `Input::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `width?: SizingUnit` (def grow) | styled `Input::width(Dim)` (default `pct(100.0)`, takes `Dim` not `impl Into<Dim>`); headless: `.width(..)` on the box you return | |
| `height?: number` | styled: missing (fixed 33 px); headless: `.height(..)` on the box you return | |
| `theme?: Partial<InputTheme>` | headless `EditorOpts::theme: EditorTheme` (only text/placeholder/caret/selection/size); the rest is the box you build in `render`; styled `Input`: no theme override (missing) | see InputTheme rows |
| `renderInput?(ctx)` | `render: impl FnOnce(EditorCtx, El) -> El` | 2nd arg = the editor content (text rows + caret + placeholder) to place in your box |
| (new in Rust) | `EditorOpts::max_length: Option<usize>`, `EditorOpts::key_bindings: Vec<KeyBinding>`, `EditorOpts::handle: Option<EditorHandle>`; styled `Input::handle(&EditorHandle)` | |
| ctx `value: string` | read the model: `value.get()` (keep your `Model<String>` clone) | not in `EditorCtx` |
| ctx `displayText`, `showPlaceholder` | `ctx.empty: Rc<dyn Fn() -> bool>` | placeholder drawn by the editor itself |
| ctx `cursor: number` | `EditorHandle::cursor() -> usize` (chars) | |
| ctx `blink: boolean` | removed (internal; caret painted by the editor, `CARET_BLINK` = 530 ms) | |
| ctx `focused: boolean` | `ctx.ix.focus: Signal<bool>` | |
| ctx `disabled: boolean` | `ctx.disabled: Flag` | |
| ctx `selection: [number,number]\|null` | `EditorHandle::selection() -> Option<(usize, usize)>` | |
| ctx `inputProps` | removed (automatic; click focuses, drag selects) | |
| (new in Rust) | `ctx.lines: Rc<dyn Fn() -> usize>`, `ctx.ix.hover`, `ctx.ix.press` | |
| InputTheme `accent` | `EditorTheme::caret: Paint` (caret) + your focus border colour in `render` | `Paint = Rc<dyn Fn() -> Color>`; helpers `paint(Color)`, `wrap(&Paint)` |
| InputTheme `fg` | `EditorTheme::text: Paint` | |
| InputTheme `muted` | `EditorTheme::placeholder: Paint` | |
| InputTheme `bg` | `.bg(..)` on the box returned by `render` | |
| InputTheme `border` | `.border(Border{..})` on the box returned by `render` | |
| InputTheme `radius` | `.radius(..)` on the box returned by `render` | |
| InputTheme `paddingX` / `paddingY` | `.padding_xy(x: f32, y: f32)` on the box returned by `render` | |
| InputTheme `fontSize` | `EditorTheme::size: f32` | |
| (new in Rust) selection colour | `EditorTheme::selection: Paint` | |
| styled `className?: string` (width/colors via class overrides) | `El::from(input(..)).class("...")` (applies to the outer box) | TS parsed class into theme; Rust applies to the element |
| styled `theme?: Partial<InputTheme>` | missing in styled (use headless `editor`) | |

### Textarea (incl. TextareaTheme, KeyBinding, VisualCursor, TextareaHandle -> EditorHandle) -> `headless::inputs::editor` (multiline)
`EditorOpts { multiline: true, .. }` through `editor(opts, render)`. Styled: `styled::textarea(value: impl Into<Model<String>>) -> styled::Textarea`

| TS prop | Rust equivalent | note |
|---|---|---|
| `ref?: (handle: TextareaHandle)=>void` | `let h = EditorHandle::new();` then `Textarea::handle(&EditorHandle)` / `EditorOpts::handle = Some(h.clone())` | create the handle first and pass it in (no callback) |
| `value: string` | `EditorOpts::value: Model<String>`; styled `textarea(value)` | |
| `onChange?: (value)=>void` | `Model::on_change(impl Fn(&String))`; styled `Textarea::on_change(impl Fn(&String) + 'static)` | |
| `onSubmit?: (value)=>void` | `EditorOpts::on_submit: Option<Rc<dyn Fn(String)>>`; styled `Textarea::on_submit(impl Fn(String) + 'static)` | Ctrl+Enter (or a `KeyAction::Submit` binding) |
| `onCursorChange?: (row, col)=>void` | missing | workaround: effect reading `EditorHandle::cursor_row_col() -> (usize, usize)` after edits/key events |
| `onKeyDown?: (event)=>void` | missing | workaround: `KeyBinding` for specific keys, or `hooks::on_input`/`hooks::use_input` global handler (not pre-empting the editor) |
| `onPaste?: (text)=>void` | missing | paste is handled inside the editor (filters control chars except `\n`); workaround: `hooks::on_input` sees `Input::Paste` |
| `placeholder?: string` | `EditorOpts::placeholder`; styled `Textarea::placeholder(&str)` | |
| `width?: number` (def 400) | styled `Textarea::size(w: Dim, h: Dim)` (default `pct(100.0)` x `px(120.0)`) | |
| `height?: number` (def 200) | styled `Textarea::size(w, h)` | |
| `color?: number` (accent) | `EditorTheme::caret: Paint` (headless) | styled: missing |
| `disabled?: boolean` | `EditorOpts::disabled`; styled `Textarea::disabled(impl IntoFlag)` | |
| `focusId?: string` | removed | |
| `keyBindings?: KeyBinding[]` | `EditorOpts::key_bindings: Vec<headless::editor::KeyBinding>`; styled `Textarea::key_bindings(Vec<KeyBinding>)` | take precedence over built-ins (TS merged by identical key+mods; Rust looks them up first) |
| `highlighter?: Highlighter` | missing | no per-token colouring in `editor`; see Gaps |
| `language?: string` | missing | |
| `theme?: Partial<TextareaTheme>` | headless `EditorOpts::theme: EditorTheme`; styled: no override | |
| (new in Rust) | `EditorOpts::max_length: Option<usize>` (headless only) | |
| ctx (no render ctx in TS; self-rendering) | `render: FnOnce(EditorCtx, El) -> El` (`ctx.ix`, `ctx.disabled`, `ctx.empty`, `ctx.lines`) | |
| TextareaTheme `accent` | `EditorTheme::caret: Paint` (+ focus border in `render`) | |
| TextareaTheme `fg` | `EditorTheme::text: Paint` | |
| TextareaTheme `muted` | `EditorTheme::placeholder: Paint` | |
| TextareaTheme `bg` / `disabledBg` | `.bg(move \|\| if dis() {..} else {..})` on the box from `render` | |
| TextareaTheme `border` / `radius` / `padding` | `.border(..)` / `.radius(..)` / `.padding(f32)` on the box from `render` | |
| (new) font size | `EditorTheme::size: f32` (TS fixed 14) | |
| `KeyBinding.key: string` | `KeyBinding::key: events::Key` (enum, e.g. `Key::Left`, `Key::Char('a')`, `Key::Enter`) | constructor `KeyBinding::new(key: Key, action: KeyAction)` |
| `KeyBinding.ctrl/shift/alt/meta?: boolean` | `KeyBinding::mods: Mods` set via builder `.ctrl()`, `.shift()`, `.alt()`, `.meta()` | matching: ctrl must equal; shift/alt/meta required only if set (as TS) |
| `KeyBinding.action: KeyBindingAction` | `KeyBinding::action: KeyAction` enum | |
| `KEY_BINDING_ACTION.*` | `KeyAction::{CursorLeft, CursorRight, CursorUp, CursorDown, LineStart, LineEnd, BufferStart, BufferEnd, PageUp, PageDown, DeleteBack, DeleteForward, SelectAll, NewLine, Submit}` | 1:1 |
| `DEFAULT_KEY_BINDINGS` (internal) | built into `Doc::key`; not exported | |
| extra: `matches`/`canonical` | `KeyBinding::matches(KeyEvent) -> bool`, `KeyBinding::canonical(KeyEvent) -> Option<KeyEvent>` | |
| `VisualCursor.offset` | `EditorHandle::cursor() -> usize` | UTF-16 offset in TS, `char` index in Rust |
| `VisualCursor.row` / `.col` | `EditorHandle::cursor_row_col() -> (usize, usize)` (row, col) | 0-based; no struct, a tuple |
| `TextareaHandle.plainText` | `EditorHandle::text() -> String` | |
| `.cursorOffset` | `EditorHandle::cursor() -> usize` | |
| `.cursorRow` / `.cursorCol` | `EditorHandle::cursor_row_col() -> (usize, usize)` | |
| `.visualCursor` | `cursor()` + `cursor_row_col()` | |
| `.setText(text)` | `EditorHandle::set_text(&str) -> bool` | caret to end; respects `max_length` (returns false when refused); not in undo history |
| `.insertText(text)` | `EditorHandle::insert_text(&str) -> bool` | replaces selection |
| `.clear()` | `EditorHandle::clear() -> bool` | |
| `.getTextRange(start, end)` | `EditorHandle::text_range(start: usize, end: usize) -> String` | char indices |
| `.gotoBufferEnd()` | `EditorHandle::goto_buffer_end()` | |
| `.gotoLineEnd()` | `EditorHandle::goto_line_end()` | |
| `.focus()` | `EditorHandle::focus()` | applied at next frame |
| `.blur()` | `EditorHandle::blur()` | |
| `.cursorColor` get/set | missing | colour is a `Paint` fixed in `EditorTheme::caret` (a `Paint` closure can read a signal: set via a `Signal<Color>` captured in it) |
| `.extmarks: ExtmarkManager` | missing: `extmarks::ExtmarkManager` exists standalone but is not connected to `editor` | |
| (new in Rust) | `EditorHandle::set_cursor(usize)`, `select(start, end)`, `select_all()`, `selection() -> Option<(usize,usize)>`, `selected_text() -> String`, `focused() -> bool` | |
| handle lifetime | reads return empty/0 and writes do nothing before build or after removal; call from handlers/effects (or `App::in_root`) | |

### createTextEditor (+ previousCodePointOffset / nextCodePointOffset) -> `headless::editor::Doc` (pure) + `EditorHandle`/`editor` (live)
There is no hook. `Doc { pub text: String, pub cursor: usize, pub anchor: Option<usize> }` (char indices) is the pure document; `editor()` owns the signals, history and blink. `Doc::new(text: &str) -> Doc` (caret at end, no selection).

| TS option / return field | Rust equivalent | note |
|---|---|---|
| option `value: string \| () => string` | `Doc::text` / `EditorOpts::value: Model<String>` | |
| option `onChange` | `Model::on_change(impl Fn(&String))` | |
| option `initialCursor` | `Doc { cursor, .. }` / `EditorHandle::set_cursor(usize)` (editor starts at end) | |
| option `singleLine` | `EditorOpts::multiline = false`; `Doc::key(k, multiline: false)` | different: Rust ignores Enter/Up/Down in single-line and paste strips control chars; TS replaced `\r\n\t` by a space; `EditorHandle::set_text` does not collapse newlines |
| option `maxHistory` (def 100) | removed | fixed internal cap of 200 undo entries |
| option `blinkInterval` (def 530) | removed | const `inputs::CARET_BLINK` (530 ms), not configurable |
| ret `cursor` | `Doc::cursor`; live: `EditorHandle::cursor() -> usize` | |
| ret `setCursor(pos)` | `Doc.cursor = pos` (clamp yourself); live: `EditorHandle::set_cursor(usize)` (clamped, clears selection) | |
| ret `selection` | `Doc::selection() -> Option<(usize, usize)>` (ordered); live `EditorHandle::selection()` | |
| ret `selStart` / `selEnd` (raw, -1 inactive) | `Doc::anchor: Option<usize>` / `Doc::cursor` | |
| ret `setSelStart` / `setSelEnd` | assign `Doc::anchor = Some(n)` / `Doc::cursor = n` | |
| ret `hasSelection()` | `Doc::selection().is_some()` | |
| ret `selRange()` | `Doc::selection()` | |
| ret `setSelection(range\|null)` | live: `EditorHandle::select(start, end)`; clear: `EditorHandle::set_cursor(h.cursor())`; pure: set `anchor` | |
| ret `selectAll()` | `Doc::select_all()`; live `EditorHandle::select_all()` | |
| ret `clearSelection()` | `Doc.anchor = None` | live: `set_cursor(cursor())` |
| ret `deleteSelection(): string` | `Doc::delete_selection() -> bool` (mutates `doc.text`; read it after) | |
| ret `insertText(text)` | `Doc::insert(&str)`; live `EditorHandle::insert_text(&str) -> bool` | |
| ret `deleteBackward()` / `deleteForward()` | `Doc::key(KeyEvent { key: Key::Backspace / Key::Delete, mods: Mods::NONE }, multiline) -> Outcome` | `Outcome { handled, edited, copy, cut, undo, redo }`; no dedicated method |
| ret `blink` / `startBlink` / `stopBlink` | removed (internal) | |
| ret `undo()` / `redo()` | missing programmatically: `Doc::key` returns `Outcome.undo/redo` for Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z but history lives inside `editor` | |
| ret `canUndo` / `canRedo` | missing | |
| (new in Rust) | `Doc::len()`, `is_empty()`, `lines() -> Vec<&str>`, `line_col(i: usize) -> (usize, usize)`, `index_of(line, col) -> usize`, `selected_text() -> String`, `Doc::key(KeyEvent, multiline: bool) -> Outcome` | |
| `previousCodePointOffset(text, offset)` | `headless::editor::previous_code_point_offset(s: &str, pos: usize) -> usize` | **byte** offsets (TS: UTF-16 units); clamped to char boundary |
| `nextCodePointOffset(text, offset)` | `headless::editor::next_code_point_offset(s: &str, pos: usize) -> usize` | byte offsets |
| `TextEditorOptions` / `TextEditorReturn` types | removed (no Rust types) | |

#### Gaps (this part, detail)

- Button/Checkbox/Switch/RadioGroup/Slider/Select/Combobox/Input/Textarea, `focusId`: assigned focus ids; no Rust equivalent. Workaround: focus order is tree order; programmatic focus via `hooks::use_focus()` + `FocusHandle::attach/focus`, or `EditorHandle::focus()` for editors.
- Button (styled), `onPress(event?: PressEvent)`: event argument; Rust `on_press` is `Fn()` with no event. Workaround: wrap the built `El` with `El::on_press(|e| ..)` for the event.
- RadioGroup, ctx `index`: option index; not in `RadioCtx`. Workaround: `enumerate` your options when rendering.
- Slider, ctx `min` / `max`: not in `SliderCtx`. Workaround: capture the same values you gave `SliderOpts`.
- Slider (styled), `width` as `SizingUnit` ("grow"/percent): `Slider::width(f32)` px only. Workaround: `.width(..)` on the built `El`.
- Slider keyboard: arrow results are not snapped to `step` (only pointer drag is), TS-parity unverified.
- Select, trigger ctx `placeholder`: not in ctx; capture it in the closure.
- Select compound `SelectTrigger`/`SelectContent`/`SelectItem` and `children` API: removed; use `Vec<SelectOption>` + three render closures.
- Combobox, `renderEmpty`: empty-state render for no matches; missing. Workaround: in `render_list` check emptiness yourself (rows are a single `El`; use `ctx.query` + your own filter count to draw a "No results" row).
- Combobox, ctx `selectedLabel`: missing; derive from options + model.
- Combobox, `filter`: only a non-capturing `fn(&ComboOption, &str) -> bool`; closures capturing state not accepted. Workaround: pre-filter via a `static`/thread_local or build `options` yourself.
- Combobox input: typing is a simplified key handler (no caret movement, selection, paste); the TS version used the full text editor.
- Input (styled): no `height`, no `theme` override, no `max_length`; use headless `editor` with `EditorOpts`.
- Input/Textarea, `InputRenderContext.value/displayText/cursor/selection/blink`: not in `EditorCtx`; read `Model<String>` and `EditorHandle` (cursor, selection); blink is internal.
- Input/Textarea, `InputTheme`/`TextareaTheme` as a theme object: replaced by `EditorTheme` (text, placeholder, caret, selection, size) plus styling the box you return from `render`.
- Textarea, `onCursorChange(row, col)`: no callback. Workaround: effect over `EditorHandle::cursor_row_col()`.
- Textarea, `onKeyDown(event)` (pre-handler): missing. Workaround: `KeyBinding` list, or `hooks::on_input`.
- Textarea, `onPaste(text)`: missing. Workaround: `hooks::on_input` (`Input::Paste`).
- Textarea, `color` (accent prop): headless `EditorTheme::caret` only; styled missing.
- Textarea, `highlighter` / `language` (per-token syntax colouring): missing. Closest: `headless::code` display components (read-only) or build your own overlay.
- TextareaHandle, `cursorColor` setter: missing (use a `Paint` closure reading a signal).
- TextareaHandle, `extmarks` (`ExtmarkManager`, ghost text, styled ranges): `extmarks::ExtmarkManager` exists but is not wired into `editor`; no ghost text or range styling in the textarea.
- TextareaHandle `ref` callback: replaced by creating `EditorHandle::new()` before building and passing `&handle`.
- createTextEditor: `undo()`, `redo()`, `canUndo`, `canRedo`, `maxHistory`, `blinkInterval`, `startBlink/stopBlink`, `blink`: no programmatic access (history/blink internal to `editor`; undo only via Ctrl+Z/Y keys, max 200, blink fixed at 530 ms).
- createTextEditor, `singleLine` text sanitising (newline/tab to space): Rust paste filters control characters instead; `EditorHandle::set_text` does not collapse newlines.
- Offsets: TS offsets are UTF-16 code units; Rust `Doc`/`EditorHandle` offsets are `char` indices and `previous/next_code_point_offset` are byte offsets. Values do not transfer 1:1 for non-BMP/non-ASCII text.
- All styled components, `className`: no `.class()` on the builders; use `El::from(builder).class(..)` after building (override ordering differs from TS `classOverride`).

Coverage: 11 components/groups (Button, Checkbox, Combobox, Input, RadioGroup, Select(+3 parts), Slider, Switch, Textarea, createTextEditor, code-point helpers); about 250 table rows (props, ctx fields, theme/handle/binding fields).

# Part B: headless display, containers, collections, overlays, forms

Conventions used below (verified in source):
- `headless::` = `vexart_rs::headless`. Paths: `headless::code`, `::markdown`, `::display`, `::collections`, `::nav`, `::overlays`, `::diff`, `::form`; plus `vexart_rs::portal`, `vexart_rs::scroll`.
- No JSX children: headless Rust components are free functions returning `ui::El`; visuals come from render closures (`FnOnce`/`Fn`), the closure runs once, changing state is read through `Rc<dyn Fn() -> T>` / `Signal<T>` fields of the ctx (call as `(ctx.selected)()`).
- `Model<T>` (`headless::Model`): `Model::local(v)` (uncontrolled = TS defaultValue), `Model::bound(sig)` / `sig.into()` (two-way signal), `Model::controlled(get: Fn()->T, on_change: Fn(T))` (TS value + onChange), `.on_change(Fn(&T))` (extra observer), `.get()`, `.set(v)`, `.reader()`. `From<bool|f32|&str|String|usize>` give `Model::local`. TS "no selection" `-1`/`undefined` is `Option<usize>` = `None`.
- Flags: `IntoFlag` (bool, `Signal<bool>`, `Fn()->bool`) for TS `disabled`.
- `Paint = Rc<dyn Fn() -> Color>`; `headless::inputs::paint(Color) -> Paint`; `headless::inputs::wrap(&Paint)` -> closure. TS colour `string|number` -> `vexart_core::Color` (Paint when themable).
- Sizing: `style::{px(f32), pct(f32)}`, `Dim::{Auto (= TS "fit"), Px, Pct, Grow}`. `boxed()` default direction is **Row** (TS `<box>` default was column): call `.column()` where TS relied on the default.
- Layout/style props TS components exposed (width/height/padding/gap/cornerRadius/backgroundColor/border/...) are `El` builder methods on the El you return from the render closure (or on the El the function returns): `.width(impl IntoReactive<Dim>)`, `.height(..)`, `.padding(f32)`, `.padding_xy(x,y)`, `.padding_sides([t,r,b,l])`, `.gap(f32)`, `.radius(f32)`, `.bg(Color)`, `.border(Border{width,color})`, `.min_width/.max_width/.min_height/.max_height(f32)`, `.opacity(f32)`, `.align(Align)` (cross axis), `.justify(Justify)` (main axis), `.shadow(Option<BoxShadow>)`, `.z(i32)`, `.hover_bg(Color)`/`.focus_bg(Color)`/... (replace TS hoverStyle/focusStyle), `.scroll_y()/.scroll_x()`, `.clip()`. TS `class`/className does not exist in headless.

---

### Code -> `headless::code::code`
```rust
pub fn code(content: impl Fn() -> String + 'static, opts: CodeOpts) -> El
pub struct CodeOpts { language: Option<String>, highlighter: Option<Highlighter>, line_numbers: bool, streaming: bool, width: Dim, height: Dim, theme: CodeTheme }   // no Default: all fields required
pub type Highlighter = Rc<dyn Fn(&str, Option<&str>) -> Vec<Vec<Token>>>;   // sync only
pub struct Token { text: String, color: Option<Color> }                        // None = theme fg
```
| TS prop | Rust equivalent | note |
|---|---|---|
| content: string | `code(content: impl Fn() -> String)` first arg | reactive closure (read a signal inside it) |
| language?: string | `CodeOpts.language: Option<String>` | static (not reactive) |
| highlighter?: Highlighter | `CodeOpts.highlighter: Option<Highlighter>` | sync only; TS allowed `Promise<HighlightToken[][]>` -> missing: async highlighter (workaround: run it in `tasks::Deferred`/`spawn`, write result to a signal and render tokens yourself) |
| width?: SizingUnit (default "fit") | `CodeOpts.width: Dim` | `Dim::Auto` = "fit"; must be given |
| height?: SizingUnit (default "fit") | `CodeOpts.height: Dim` | `Dim::Auto` |
| theme?: Partial<CodeTheme> | `CodeOpts.theme: CodeTheme` | whole struct; partial = `CodeTheme { bg: paint(c), ..CodeTheme::default() }` |
| lineNumbers?: boolean (default false) | `CodeOpts.line_numbers: bool` | gutter `(digits+1)*9` px |
| streaming?: boolean | `CodeOpts.streaming: bool` | static; plain text first, highlight after 150 ms pause |
| HighlightToken / Token `{text, color: string\|number}` | `code::Token { text: String, color: Option<Color> }` | colour optional |
| Highlighter `(content, language?) => tokens` | `Highlighter = Rc<dyn Fn(&str, Option<&str>) -> Vec<Vec<Token>>>` | wrap with `Rc::new(|src, lang| ...)` |
| CodeTheme.bg / fg / lineNumberFg | `CodeTheme.bg / fg / line_number_fg: Paint` | |
| CodeTheme.radius / padding | `CodeTheme.radius: f32` / `padding: f32` | |
| CODE_DEFAULTS | `CodeTheme::default()` | TS `currentColor` -> fixed light grey `#e4e4e7` (no colour inheritance in Rust) |
| (new) consts | `code::LINE_HEIGHT` (17.0), `code::CHAR_WIDTH` (9.0) | |
| (behaviour) long lines | block gets `.scroll_x()`; TS squeezed/wrapped | different |

### createCode / useCodeTokens -> `headless::code::code_tokens`
```rust
pub fn code_tokens(content: impl Fn() -> String + 'static, language: Option<String>, highlighter: Option<Highlighter>, streaming: bool) -> ReadSignal<Vec<Vec<Token>>>
```
| TS prop | Rust equivalent | note |
|---|---|---|
| options: string \| () => string \| CreateCodeOptions | positional args | no options struct, no shorthand |
| content | arg 1 `Fn() -> String` | |
| language (value or accessor) | arg 2 `Option<String>` | static |
| highlighter (value or accessor) | arg 3 `Option<Highlighter>` | static, sync only (no Promise support) |
| defaultFg | none | missing: fallback tokens have `color: None`; apply the colour yourself when rendering (`unwrap_or(fg)`) |
| streaming (value or accessor) | arg 4 `bool` | static; 150 ms debounce via `timers::set_timeout`, cleared `on_cleanup` |
| result.tokens: Accessor<HighlightToken[][]> | returned `ReadSignal<Vec<Vec<Token>>>` | `.get_clone()` / `.with(|t| ..)` |
| result.lineCount | `tokens.with(\|t\| t.len())` | no separate accessor |
| highlighter throws -> fallback | none | a panicking highlighter is not caught |

### Markdown -> `headless::markdown::markdown_view` (+ `parse_markdown`)
```rust
pub fn parse_markdown(src: &str) -> Vec<Block>            // #[cfg(feature = "markdown")] (on by default via `styled`)
pub fn markdown_view(blocks: &[Block], theme: &MarkdownTheme, highlighter: Option<Highlighter>, streaming: bool, width: Dim) -> El
```
Reactive idiom (from `styled/docs.rs`): `each(move || vec![content()], |s| s.clone(), move |src| markdown_view(&parse_markdown(&src), &th, hl.clone(), streaming, width)).column()` (`dynamic::each`).
| TS prop | Rust equivalent | note |
|---|---|---|
| content: string | `parse_markdown(&str)` then `blocks: &[Block]` arg | `markdown_view` is NOT reactive; wrap in `each` as above for changing content |
| tokenizer?: MarkdownTokenizer (e.g. marked.Lexer.lex) | none | missing: pluggable tokenizer; bring your own parser by producing `Vec<Block>` (public enum `Block`/`Inline`/`ListItem`) |
| highlighter?: Highlighter | arg `highlighter: Option<Highlighter>` | for fenced code blocks; sync only |
| color?: string\|number (overrides theme.fg) | none | missing: set `theme.fg` instead |
| width?: SizingUnit (default "100%") | arg `width: Dim` | pass `pct(100.0)` for TS default |
| streaming?: boolean | arg `streaming: bool` | forwarded to code blocks |
| theme?: Partial<MarkdownTheme> | arg `theme: &MarkdownTheme` | whole struct; `MarkdownTheme { heading: paint(c), ..MarkdownTheme::default() }` |
| MarkdownTheme.fg/muted/heading/link/bold/italic/codeFg/codeBg/codeBlockBg/blockquoteBorder/listBullet/tableBg/tableHeader/del | same, snake_case, all `Paint`: `fg, muted, heading, link, bold, italic, code_fg, code_bg, code_block_bg, blockquote_border, list_bullet, table_bg, table_header, del` | |
| MarkdownTheme.hrColor | `MarkdownTheme.hr: Paint` | renamed |
| MD_DEFAULTS | `MarkdownTheme::default()` | `currentColor` -> light grey, `transparent` kept |
| parseMarkdown(src): any[] (marked-like tokens) | `parse_markdown(&str) -> Vec<Block>` | pulldown-cmark (CommonMark+GFM tables+strikethrough); different model: `Block::{Heading{depth,inlines}, Paragraph, Code{lang,text}, Quote(Vec<Block>), List{ordered,start,items: Vec<ListItem{level,inlines}>}, Rule, Table{header: Vec<String>, rows: Vec<Vec<String>>}, Html(String), Space}`, `Inline::{Text, Strong, Em, Del, Code, Link{children,href}, Break}`; table cells are plain `String` (no inline markup), nested lists flattened by `level` |
| parseFallbackMarkdown | none | n/a (Rust always has the parser) |
| MarkdownToken / MarkdownTokenizer types | none | removed with the pluggable tokenizer |

### ProgressBar -> `headless::display::progress_bar`
```rust
pub fn progress_bar(value: impl Fn() -> f32 + 'static, max: f32, render: impl FnOnce(ProgressCtx) -> El) -> El
pub struct ProgressCtx { ratio: Rc<dyn Fn() -> f32>, value: Rc<dyn Fn() -> f32>, max: f32 }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| value: number | arg 1 `Fn() -> f32` | reactive closure |
| max?: number (default 100) | arg 2 `f32` | static, no default: pass `100.0` |
| width?: number (default 200) | none | removed: set `.width(px(200.0))` on the El you build; compute fill yourself |
| height?: number (default 12) | none | removed: `.height(px(12.0))` on your El |
| renderBar(ctx) | arg 3 `render: FnOnce(ProgressCtx) -> El` | |
| ctx.ratio (0..1, clamped) | `ProgressCtx.ratio: Rc<dyn Fn() -> f32>` | call `(ctx.ratio)()` |
| ctx.value | `ProgressCtx.value: Rc<dyn Fn() -> f32>` | |
| ctx.max | `ProgressCtx.max: f32` | plain value |
| ctx.fillWidth (round(width*ratio)) | none | missing: compute `.width(move \|\| px((W * (ctx.ratio)()).round()))` |
| ctx.width / ctx.height | none | missing: you know them (you set them) |

### OverlayRoot -> n/a (engine overlay layer) / `El::portal`
No Rust component: `Tree` has one overlay layer; anything given `.portal(..)` mounts there.
| TS prop | Rust equivalent | note |
|---|---|---|
| children | the El you call `.portal(Anchor::Point(0.0, 0.0), Placement::Below, Alignment::Start, 0.0)` on | make it `.width(pct(100.0)).height(pct(100.0))` for the full-frame plane (as `dialog`/`Toaster::view` do) |
| zIndex?: number (default 1000) | removed | overlay layer is always above the scene; relative order inside = tree order; `El::z(i32)` for siblings in the overlay |

### Portal -> `El::portal` (module `portal`)
```rust
El::portal(self, anchor: Anchor, placement: Placement, align: Alignment, gap: f32) -> El
portal::Anchor::{Node(NodeId), Ref(Rc<Cell<Option<NodeId>>>), Point(f32, f32)};  Anchor::cell() -> Rc<Cell<Option<NodeId>>>
portal::Placement::{Below, Above, Right, Left} (Default Below);  portal::Alignment::{Start, Center, End} (Default Start)
```
| TS prop | Rust equivalent | note |
|---|---|---|
| children | the El itself: `child.portal(...)` | leaves an absolute empty placeholder in the tree; content is mounted in the overlay; removed with the placeholder |
| (implicit: root plane at 0,0) | `Anchor::Point(0.0, 0.0)` + `Placement::Below` + `Alignment::Start` + gap `0.0` | |
| (new) anchor to a node | `Anchor::Ref(cell)` filled by `el.on_mount(move \|id\| cell.set(Some(id)))` | flips to opposite side near the frame edge, clamped into frame |

### ScrollView -> `headless::collections::scroll_view` (+ `scroll::ScrollHandle`)
```rust
pub fn scroll_view(scrollbar: Option<vexart_core::Color>, content: El) -> El     // = content.scroll_y().focusable() [+ .scrollbar(c)]
scroll::ScrollHandle::{new() -> Self, attach(&self, El) -> El, scroll_to(x: f32, y: f32), scroll_by(dx: f32, dy: f32), scroll_into_view(pad: f32), x()/y()/max_x()/max_y() -> ReadSignal<f32>}
```
Container is the El you pass in; remember `.column()` (default is Row) and a fixed height.
| TS prop | Rust equivalent | note |
|---|---|---|
| ref?: (handle: ScrollHandle) => void | `let h = ScrollHandle::new(); h.attach(el)` | handle is created first, attached to the scroll El (`on_mount`) |
| width / height | `.width(Dim)` / `.height(Dim)` on `content` | |
| scrollX / scrollY | `.scroll_x()` / `.scroll_y()` on `content` | `scroll_view` always applies `.scroll_y()` (no way to turn it off; vertical-only wrapper), add `.scroll_x()` yourself |
| scrollSpeed (lines per tick) | `El::scroll_speed(lines: f32)` | on content |
| showScrollbar (default true) | arg `scrollbar: Option<Color>` | `None` = no bar (TS default was a bar) |
| scrollbarThumbColor | arg `scrollbar: Some(color)` / `El::scrollbar(Color)` | |
| scrollbarTrackColor | none | missing: track is not drawn; thumb only |
| backgroundColor / cornerRadius / borderColor+borderWidth | `.bg(Color)` / `.radius(f32)` / `.border(Border{width,color})` on content | |
| direction | `.row()` / `.column()` | Rust default is Row |
| padding / paddingX / paddingY | `.padding(f32)` / `.padding_xy(x, y)` | |
| gap | `.gap(f32)` | |
| alignX / alignY | `.align(Align)` / `.justify(Justify)` (axis depends on direction) | |
| children | `.child(..)` / `.children(..)` | |
| ScrollHandle.scrollY / scrollX | `handle.y()` / `handle.x()`: `ReadSignal<f32>` | Rust offsets are positive px (TS `scrollTo` took negative y in VirtualList) |
| ScrollHandle.contentHeight / viewportHeight / scrollHeight | `handle.max_y()` = content minus viewport | missing: contentHeight/viewportHeight individually (derive: none for viewport) |
| ScrollHandle.contentWidth / viewportWidth | `handle.max_x()` (content - viewport) | same |
| ScrollHandle.scrollTo(y) | `scroll_to(x, y)` | applied next frame, clamped |
| ScrollHandle.scrollBy(dy) | `scroll_by(dx, dy)` | |
| ScrollHandle.scrollIntoView(y, height) | `scroll_into_view(pad)` | different: attach the handle to the element to reveal; reveals within ancestors |
| ScrollHandle.y / height / scrollTop / scrollId | none | scrollId n/a; scrollTop = `y()` |
| onPostScroll | effect on the handle signals | |

### Tabs -> `headless::collections::tabs`
```rust
pub fn tabs(tabs: Vec<Tab>, active: impl Into<Model<usize>>, render_tab: impl Fn(&Tab, TabCtx) -> El, render_bar: impl FnOnce(Vec<El>) -> El, render_panel: impl FnOnce(El) -> El, render_container: impl FnOnce(El, El) -> El) -> El
pub struct Tab { label: String, content: Rc<dyn Fn() -> El> };  Tab::new(label: &str, content: impl Fn() -> El + 'static) -> Tab
pub struct TabCtx { active: Rc<dyn Fn() -> bool>, hover: Signal<bool>, focused: Rc<dyn Fn() -> bool> }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| activeTab: number | arg `active: impl Into<Model<usize>>` | `Model::local(0)` / `signal.into()` / `Model::controlled(get, set)` |
| onTabChange?(index) | `Model::controlled(.., on_change)` or `Model::local(0).on_change(Fn(&usize))` | |
| tabs: TabItem[] `{label, content}` | `Vec<Tab>`, `Tab::new(label, content_fn)` | content rebuilt each time the tab becomes active |
| focusId?: string | none | missing: focus ids do not exist; the tab bar El is the focus stop (`Tab` order) |
| renderTab(tab, ctx) | `render_tab(&Tab, TabCtx) -> El` | press/hover handlers attached for you |
| ctx.active | `TabCtx.active: Rc<dyn Fn() -> bool>` | |
| ctx.focused | `TabCtx.focused: Rc<dyn Fn() -> bool>` | true while the bar has focus (not per-tab) |
| ctx.index | none | missing: `render_tab` gets no index; count calls in the closure (`Cell<usize>`) or key on `tab.label` |
| ctx.tabProps.onPress | built in | click sets `active` and focuses the bar |
| (new) | `TabCtx.hover: Signal<bool>` | |
| renderTabBar?(children) | `render_bar: FnOnce(Vec<El>) -> El` | required (no default; use `\|els\| boxed().row().children(els)`) |
| renderPanel?(content) | `render_panel: FnOnce(El) -> El` | required (`\|p\| p`) |
| renderContainer?(bar, panel) | `render_container: FnOnce(El, El) -> El` | required (`\|b, p\| boxed().column().child(b).child(p)`) |
| keyboard (loop: true, horizontal) | Left/Right and `h`/`l` | different: Rust tabs do NOT wrap (`Nav::default` looping=false); missing option to loop |

### List -> `headless::collections::list`
```rust
pub fn list(count: usize, selected: Model<Option<usize>>, disabled: impl IntoFlag, on_select: impl Fn(usize) + 'static, render_item: impl Fn(usize, ItemCtx) -> El, render_list: impl FnOnce(Vec<El>) -> El) -> El
pub struct ItemCtx { selected: Rc<dyn Fn() -> bool>, hover: Signal<bool>, focused: Rc<dyn Fn() -> bool> }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| items: string[] | arg `count: usize` | items are not passed: look up `items[i]` in `render_item`; built once (not reactive: rebuild via `each`/`show` if the list changes) |
| selectedIndex: number | arg `selected: Model<Option<usize>>` | `Model::local(Some(0))`, `sig.into()`, `Model::controlled(..)`; `None` = nothing selected |
| onSelectedChange?(index) | `Model::controlled(get, set)` / `selected.on_change(Fn(&Option<usize>))` | |
| onSelect?(index) | arg `on_select: Fn(usize)` | Enter, or click |
| disabled?: boolean | arg `disabled: impl IntoFlag` | bool / signal / closure |
| focusId?: string | none | missing |
| renderItem(item, ctx) | `render_item(usize, ItemCtx) -> El` | index is arg 1 |
| ctx.selected | `ItemCtx.selected: Rc<dyn Fn() -> bool>` | |
| ctx.focused | `ItemCtx.focused: Rc<dyn Fn() -> bool>` | |
| ctx.index | `render_item` arg 1 | |
| ctx.itemProps.onPress | built in | click: select + `on_select` + focus |
| renderList?(children) | `render_list: FnOnce(Vec<El>) -> El` | required (`\|rows\| boxed().column().children(rows)`) |
| (new) | `ItemCtx.hover: Signal<bool>` | |
| keyboard | Up/Down/`j`/`k`, Home/End, PageUp/PageDown (5), Enter; list auto-reveals selection | |

### Table -> `headless::collections::table`
```rust
pub fn table(columns: Vec<Column>, rows: Vec<Vec<String>>, selected: Model<Option<usize>>, disabled: impl IntoFlag, on_select: impl Fn(usize) + 'static, render_header: impl Fn(&Column) -> El, render_cell: impl Fn(&str, &Column, &RowCtx) -> El, render_row: impl Fn(Vec<El>, &RowCtx) -> El, render_table: impl FnOnce(Vec<El>) -> El) -> El
pub struct Column { key: String, header: String, width: Option<f32>, align: TextAlign };  Column::new(key: &str, header: &str) -> Column;  .width(w: f32) -> Column
pub struct RowCtx { selected: Rc<dyn Fn() -> bool>, focused: Rc<dyn Fn() -> bool>, index: usize }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| columns: TableColumn[] | arg `columns: Vec<Column>` | |
| TableColumn.key / header | `Column.key` / `Column.header` (`Column::new(key, header)`) | `key` is only an identifier now: cells are positional |
| TableColumn.width?: number\|"grow" | `Column.width: Option<f32>` / `Column::width(f32)` | `None` = grow |
| TableColumn.align?: left/center/right | `Column.align: TextAlign` (pub field; default `TextAlign::Left`) | stored only: the table does not apply it; read `col.align` in `render_cell` and call `.text_align(..)` |
| data: Record<string, any>[] | arg `rows: Vec<Vec<String>>` | `rows[r][c]` follows `columns`; cells are `String` only (missing: typed `any` values; format yourself); static |
| selectedRow?: number | arg `selected: Model<Option<usize>>` | |
| onSelectedRowChange?(index) | `Model::controlled(..)` / `.on_change(Fn(&Option<usize>))` | |
| onRowSelect?(index, row) | arg `on_select: Fn(usize)` | row object not passed: index `rows` yourself |
| showHeader?: boolean | none | missing: header row always rendered; make `render_header` return an empty `boxed()` (still takes a row of height 0 if empty) |
| disabled?: boolean | arg `disabled: impl IntoFlag` | |
| focusId?: string | none | missing |
| renderHeader?(column) | `render_header: Fn(&Column) -> El` | required |
| renderCell(value, column, rowIndex, ctx) | `render_cell: Fn(&str, &Column, &RowCtx) -> El` | row index = `ctx.index`; value is `&str` |
| renderRow?(children, rowIndex, ctx) | `render_row: Fn(Vec<El>, &RowCtx) -> El` | required; index = `ctx.index` |
| renderTable?(children) | `render_table: FnOnce(Vec<El>) -> El` | required; receives header row first, then data rows |
| ctx.selected / focused | `RowCtx.selected` / `RowCtx.focused: Rc<dyn Fn() -> bool>` | |
| ctx.rowIndex | `RowCtx.index: usize` | |
| ctx.rowProps.onPress | built in | row click: select + `on_select` + focus |
| keyboard | Up/Down/`j`/`k`/Home/End/Page, Enter | |

### VirtualList -> `headless::collections::virtual_list`
```rust
pub fn virtual_list(count: impl Fn() -> usize + 'static, opts: VirtualOpts, selected: Model<Option<usize>>, on_select: impl Fn(usize) + 'static, render_item: impl Fn(usize, ItemCtx) -> El + 'static) -> El
pub struct VirtualOpts { item_height: f32, height: f32, overscan: usize }   // no Default
```
| TS prop | Rust equivalent | note |
|---|---|---|
| items: T[] | arg `count: Fn() -> usize` | reactive count; look up `items[i]` in `render_item` |
| itemHeight: number | `VirtualOpts.item_height: f32` | |
| height: SizingUnit | `VirtualOpts.height: f32` | px only; missing: "grow"/"100%" auto-measured viewport (workaround: fixed px, or `ScrollHandle` max_y measurement) |
| width?: SizingUnit (default "grow") | none | missing as arg: chain `.width(..)` on the returned El |
| overscan?: number (default 5) | `VirtualOpts.overscan: usize` | pass `5` |
| renderItem(item, index, ctx) | `render_item(usize, ItemCtx) -> El` | index arg 1; row height forced to `item_height` |
| ctx.selected | `ItemCtx.selected: Rc<dyn Fn() -> bool>` | selection and keyboard highlight are one `selected` model |
| ctx.highlighted | none | merged with `selected`; missing as separate value |
| ctx.hovered | `ItemCtx.hover: Signal<bool>` | renamed |
| ctx.index | `render_item` arg 1 | |
| (new) | `ItemCtx.focused` | |
| selectedIndex?: number (-1 none) | arg `selected: Model<Option<usize>>` | `Model::local(None)` |
| onSelect?(index) | arg `on_select: Fn(usize)` | Enter or click (TS also fired on Space: Rust does not) |
| keyboard?: boolean (default true) | none | missing: always keyboard-navigable |
| focusId?: string | none | missing |
| scrolling | wheel scrolls by px, `on_scroll` handler | no ScrollHandle exposed |

### useListNavigation / createListNavigation -> `headless::nav::Nav`
Stateless key mapper (no signals); you hold the selected index yourself (`Model<Option<usize>>`).
```rust
pub struct Nav { orientation: Orientation, looping: bool, vim: bool, page: usize }   // pub fields; Default: Vertical, false, true, 5
Nav::default(); Nav::horizontal(); Nav::first(count, off: &dyn Fn(usize)->bool) -> Option<usize>; Nav::last(count, off) -> Option<usize>
nav.next(count, cur: Option<usize>, off) -> Option<usize>; nav.prev(count, cur, off); nav.key(k: KeyEvent, count, cur, off) -> Option<usize>; nav.handles(k: KeyEvent) -> bool
enum Orientation { Vertical, Horizontal, Both }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| count: number\|()=>number | arg `count: usize` of each call | pass current value |
| selectedIndex?: number\|()=>number | arg `cur: Option<usize>` | |
| onSelect?(index) (Enter) | none | missing: handle `Key::Enter` in your `on_key` yourself (as `list` does) |
| onSelectedChange?(index) | none | apply the returned `Some(i)` to your Model (`m.set(Some(i))`) |
| loop?: boolean | `Nav.looping: bool` | |
| orientation?: "vertical"\|"horizontal"\|"both" | `Nav.orientation: Orientation::{Vertical, Horizontal, Both}` | `Nav::horizontal()` shortcut |
| vim?: boolean | `Nav.vim: bool` | |
| pageSize?: number\|()=>number | `Nav.page: usize` | static |
| isItemDisabled?(index) | arg `off: &dyn Fn(usize) -> bool` (true = disabled) | `&\|_\| false` for none |
| return.selectedIndex | none | missing: your own Model |
| return.setSelectedIndex(i) | `model.set(Some(i))` | |
| return.onKeyDown(event): boolean | `nav.handles(k)` (is it ours) + `nav.key(k, count, cur, off)` (new index) | use inside `El::on_key`: `let EventKind::Key(k) = e.kind`; then `e.prevent_default(); e.stop_propagation()` |
| return.next / prev | `nav.next(..)` / `nav.prev(..)` | return the index instead of setting it |
| return.first / last | `Nav::first(count, off)` / `Nav::last(count, off)` | associated fns (no `self`) |
| return.pageNext / pagePrev | none public | via `nav.key` with `Key::PageDown`/`PageUp` only; missing direct fns |
| clamp when count shrinks | none | missing: clamp the Model yourself |

### Dialog (+ DialogOverlay, DialogContent, DialogClose) -> `headless::overlays::dialog`
```rust
pub fn dialog(open: impl Into<Model<bool>>, opts: DialogOpts, content: impl Fn() -> El + 'static) -> El
pub struct DialogOpts { backdrop: Rc<dyn Fn() -> Color>, blur: f32, close_on_backdrop: bool, close_on_escape: bool }   // no Default
```
Mount it anywhere in the tree (portal to overlay). Content is built when open, destroyed on close; focus trapped, restored on close.
| TS prop | Rust equivalent | note |
|---|---|---|
| (Dialog mounted/unmounted by parent `<Show>`) | arg `open: impl Into<Model<bool>>` | new: explicit open state; `Model::local(false)`, `sig.into()`, `Model::controlled(..)` |
| Dialog.onClose | `Model` change to `false` (`.on_change(Fn(&bool))`) | Escape/backdrop call `open.set(false)` |
| Dialog.children | arg `content: Fn() -> El` | the panel, centred by the layer |
| DialogOverlay.backgroundColor | `DialogOpts.backdrop: Rc<dyn Fn() -> Color>` | `Rc::new(\|\| Color::rgba(0,0,0,0x99))` |
| DialogOverlay.backdropBlur | `DialogOpts.blur: f32` | 0 = none |
| DialogOverlay.onClick (default close) | `DialogOpts.close_on_backdrop: bool` | missing: custom backdrop click handler (only close on/off) |
| DialogOverlay.children | none | missing: nothing can be drawn inside the backdrop layer except `content` |
| (Escape closes; TS always) | `DialogOpts.close_on_escape: bool` | |
| DialogContent.width | `.width(Dim)` on the El `content()` returns | TS default "fit" = `Dim::Auto` |
| DialogContent.maxWidth | `.max_width(f32)` | |
| DialogContent.padding | `.padding(f32)` | |
| DialogContent.cornerRadius | `.radius(f32)` | |
| DialogContent.backgroundColor | `.bg(Color)` | |
| DialogContent.children | `.child(..)` | content press does `stop_propagation` automatically |
| DialogClose.children | any El with `.on_press(move \|_\| open.set(false))` | clone the `Model<bool>` into the closure |
| overlay-stack / focus scope | built in (`overlay::register`, `FocusOp::Scope`) | |

### DropdownMenu (+ Trigger, Content, Item, Separator, Label, useDropdownMenuContext) -> `headless::overlays::dropdown_menu`
```rust
pub fn dropdown_menu(entries: Vec<MenuEntry>, disabled: impl IntoFlag, render_trigger: impl FnOnce(MenuCtx) -> El, render_item: impl Fn(&MenuEntry, MenuItemCtx) -> El + 'static, render_other: impl Fn(&MenuEntry) -> El + 'static, render_panel: impl Fn(Vec<El>) -> El + 'static) -> El
enum MenuEntry { Item{label, shortcut: Option<String>, disabled, destructive, on_select: Rc<dyn Fn()>}, Separator, Label(String) }
MenuEntry::item(label: &str, on_select: impl Fn() + 'static); MenuEntry::label(&str); MenuEntry::Separator; .destructive(); .disabled(); .shortcut(&str)
struct MenuCtx { open: Rc<dyn Fn() -> bool>, ix: Ix }   struct MenuItemCtx { highlighted: Rc<dyn Fn() -> bool>, disabled: bool }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| DropdownMenu.open (controlled) | none | missing: open state is internal (private signal); no Model, cannot open/close from outside |
| DropdownMenu.defaultOpen | none | missing: always starts closed |
| DropdownMenu.onOpenChange | none | missing |
| DropdownMenuTrigger.children | `render_trigger: FnOnce(MenuCtx) -> El` | press toggles; Enter/Space/Down open; focusable added |
| MenuCtx (TS context `{open, setOpen, toggle, close}` via useDropdownMenuContext) | `MenuCtx { open: Rc<dyn Fn()->bool>, ix: Ix }` (trigger only) | missing: `setOpen`/`toggle`/`close` and any context for items |
| DropdownMenuContent.children | `entries: Vec<MenuEntry>` + `render_panel: Fn(Vec<El>) -> El` | items are data, not child elements |
| Content.width / minWidth / maxWidth / maxHeight | `.width(..)/.min_width(f32)/.max_width(f32)/.max_height(f32)` on the El `render_panel` returns | TS defaults minWidth 128, maxHeight 320 are not applied: set yourself |
| Content.scrollY | `.scroll_y()` on the panel El | TS auto-enabled with maxHeight |
| Content.backgroundColor / borderColor+borderWidth / cornerRadius / padding / shadow | `.bg(Color)` / `.border(Border)` / `.radius(f32)` / `.padding(f32)` / `.shadow(Some(BoxShadow))` on the panel El | |
| Content.sideOffset (default 4) | none | missing: gap fixed at 4.0 (`menu_layer(.., Placement::Below, Alignment::Start, 4.0, ..)`); for other gap/placement build with `overlays::menu_layer` yourself |
| Content.zIndex | none | missing |
| Item.onSelect | `MenuEntry::item(label, on_select: Fn())` | runs then closes the menu |
| Item.disabled | `MenuEntry::item(..).disabled()` | skipped by navigation |
| Item.destructive / variant: "destructive" | `.destructive()` | read `MenuEntry::Item { destructive, .. }` in `render_item` to colour it |
| Item.inset | none | missing: add left padding in `render_item` |
| Item.children (any JSX) | `label: &str` only | missing: rich item content; draw anything in `render_item(&entry, ctx)` by matching `MenuEntry::Item { label, shortcut, .. }` |
| Item.paddingLeft/Right/Top/Bottom, gap, cornerRadius, opacity | El builders on the El `render_item` returns | |
| Item.hoverStyle / focusStyle | `MenuItemCtx.highlighted` (virtual highlight, driven by hover and Up/Down) + `.hover_bg(..)` | items are not focusable; the trigger keeps focus |
| (new) | `MenuEntry::shortcut(&str)`, `MenuItemCtx.disabled` | |
| Separator.backgroundColor / paddingTop / paddingBottom | `render_other(&MenuEntry::Separator) -> El` | you draw it |
| Label.children / padding* / inset | `MenuEntry::label(&str)` + `render_other(&MenuEntry::Label(s))` | |
| Escape / outside click | built in (`menu_layer`) | |
| keyboard | trigger focus: Down/Enter/Space open; Up/Down move; Enter/Space activate; Escape closes | TS had none beyond Escape |

### createToaster -> `headless::overlays::Toaster`
```rust
Toaster::new(opts: ToasterOpts) -> Toaster   // Clone
toast(&self, message: &str) -> u32;  push(&self, message: &str, variant: ToastVariant, description: Option<&str>, duration: Option<Duration>) -> u32
dismiss(&self, id: u32);  dismiss_all(&self);  visible(&self) -> Vec<ToastData>;  view(&self, render: impl Fn(&ToastData, Rc<dyn Fn()>) -> El + 'static) -> El
pub struct ToasterOpts { position: ToastPosition, max_visible: usize, default_duration: Duration, gap: f32, padding: f32 }   // Default: BottomRight, 5, 3000 ms, 4.0, 16.0
enum ToastVariant { Default, Success, Error, Warning, Info }   enum ToastPosition { TopRight, TopLeft, TopCenter, BottomRight, BottomLeft, BottomCenter }
pub struct ToastData { id: u32, message: String, variant: ToastVariant, duration: Duration, description: Option<String> }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| ToasterOptions.position ("top-right"...) | `ToasterOpts.position: ToastPosition` | `TopRight/TopLeft/TopCenter/BottomRight/BottomLeft/BottomCenter` |
| maxVisible | `ToasterOpts.max_visible: usize` | |
| defaultDuration (ms) | `ToasterOpts.default_duration: Duration` | `Duration::from_millis(3000)` |
| gap / padding | `ToasterOpts.gap / padding: f32` | |
| renderToast(toast, dismiss) (required) | arg of `Toaster::view(render: Fn(&ToastData, Rc<dyn Fn()>) -> El)` | dismiss is `Rc<dyn Fn()>`: call `dismiss()` |
| handle.toast(input: ToastInput) | `toast(&str)` or `push(msg, variant, description, duration)` | `ToastInput` string-or-object split in two fns; `duration: None` = default; `Duration::ZERO` = persistent |
| ToastInput.message / variant? / duration? / description? | `push` args 1-4 | |
| handle.dismiss(id: number) | `dismiss(id: u32)` | |
| handle.dismissAll() | `dismiss_all()` | |
| handle.Toaster (component) | `view(render)` | mount once at the app root; passthrough pointer |
| ToastData.id/message/variant/duration/description | `ToastData.id: u32 / message: String / variant / duration: Duration / description: Option<String>` | |
| TOAST_VARIANT | `ToastVariant` enum | |
| ToastPosition | `ToastPosition` enum | |
| (new) | `Toaster::visible()` tracked list | |
| id counter | per `Toaster` (TS: module-global) | |

### Tooltip -> `headless::overlays::tooltip`
```rust
pub fn tooltip(trigger: El, delay: Duration, placement: Placement, gap: f32, content: impl Fn() -> El + 'static) -> El     // pub const TOOLTIP_DELAY: Duration = 400 ms
```
| TS prop | Rust equivalent | note |
|---|---|---|
| children (trigger) | arg `trigger: El` | |
| content: string + renderTooltip(content) | arg `content: Fn() -> El` | merge: build the El yourself from your string |
| showDelay?: number (default 0) | arg `delay: Duration` | no default: `TOOLTIP_DELAY` (400 ms) or `Duration::ZERO` |
| hideDelay?: number | none | missing: hides instantly on leave |
| disabled?: boolean | none | missing: don't wrap in `tooltip(..)` when disabled |
| placement?: "top"\|"bottom"\|"left"\|"right" (default top) | arg `placement: Placement` | `Above`/`Below`/`Left`/`Right`; no default: pass `Placement::Above` for TS default |
| offset?: number (default 4) | arg `gap: f32` | |
| (alignment) | none | fixed `Alignment::Center` |
| (trigger) | mouse enter/leave only; no focus trigger; Escape dismisses | |

### Popover -> `headless::overlays::popover` / `popover_with`
```rust
pub fn popover(open: impl Into<Model<bool>>, placement: Placement, align: Alignment, gap: f32, render_trigger: impl FnOnce(PopoverCtx) -> El, content: impl Fn() -> El + 'static) -> El
pub fn popover_with(open, placement, align, gap, opts: LayerOpts, render_trigger, content) -> El
pub struct PopoverCtx { open: Rc<dyn Fn() -> bool>, toggle: Rc<dyn Fn()>, close: Rc<dyn Fn()> }
pub struct LayerOpts { close_on_outside: bool, close_on_escape: bool, trap_focus: bool }   // Default: true, true, false
```
| TS prop | Rust equivalent | note |
|---|---|---|
| open: boolean + onOpenChange(open) | arg `open: impl Into<Model<bool>>` | controlled: `Model::controlled(get, on_change)`; uncontrolled `Model::local(false)`; bound `sig.into()` |
| renderTrigger(ctx) | `render_trigger: FnOnce(PopoverCtx) -> El` | |
| ctx.open | `PopoverCtx.open: Rc<dyn Fn() -> bool>` | |
| ctx.toggle | `PopoverCtx.toggle: Rc<dyn Fn()>` | call from your El's `on_press` (not automatic) |
| (new) | `PopoverCtx.close: Rc<dyn Fn()>` | |
| renderContent() | arg `content: Fn() -> El` | built only while open |
| placement?: top/bottom/left/right (default bottom) | arg `placement: Placement` (`Above/Below/Left/Right`) | no default |
| (alignment) | arg `align: Alignment` | new: `Start` ~ TS left/top edge alignment |
| offset?: number (default 4) | arg `gap: f32` | |
| modal?: boolean (default true) | `LayerOpts.trap_focus: bool` (+ `close_on_outside`) | default differs: Rust `trap_focus` false (use `popover_with(.., LayerOpts { trap_focus: true, ..LayerOpts::default() }, ..)`); TS modal=false also had no outside-dismiss -> `close_on_outside: false` |
| Escape dismiss | `LayerOpts.close_on_escape` | |
| PopoverTriggerContext / PopoverProps types | `PopoverCtx` / function args | |

### Diff -> `headless::diff::diff_view` (+ `parse_diff`, `diff_stats`)
```rust
pub fn parse_diff(diff: &str) -> Vec<DiffLine>;  pub fn diff_stats(lines: &[DiffLine]) -> DiffStats
pub fn diff_view(lines: &[DiffLine], line_numbers: bool, width: Dim, theme: &DiffTheme) -> El     // not reactive; wrap in `each` like markdown
pub struct DiffLine { kind: LineType, content: String, old: Option<u32>, new: Option<u32> }   enum LineType { Context, Added, Removed, Header }
pub struct DiffStats { added: usize, removed: usize, total: usize }
```
| TS prop | Rust equivalent | note |
|---|---|---|
| diff: string | `parse_diff(&str)` -> `lines: &[DiffLine]` arg | non-reactive view: `each(move \|\| vec![text()], .., \|s\| diff_view(&parse_diff(&s), ..))` |
| showLineNumbers?: boolean (default true) | arg `line_numbers: bool` | pass `true` |
| width?: SizingUnit (default "100%") | arg `width: Dim` | `pct(100.0)` |
| theme?: Partial<DiffTheme> | arg `theme: &DiffTheme` | no `Default`: missing DIFF_DEFAULTS; build every field |
| children?(line) custom line renderer | none | missing: write own rows from `parse_diff` output |
| DiffTheme.fg / muted / bg / lineNumberFg / lineNumberBg / headerBg / headerFg | `Paint` fields `fg, muted, bg, line_number_fg, line_number_bg, header_bg, header_fg` | |
| DiffTheme.radius / linePadding | `radius: f32` / `line_padding: f32` | |
| DiffTheme.addedBg / removedBg / contextBg / addedSign / removedSign | `added_bg / removed_bg / context_bg / added_sign / removed_sign: Color` | plain `Color`, not Paint (not themable at runtime) |
| DIFF_DEFAULTS | none | missing |
| parseDiff(diff) | `parse_diff(&str) -> Vec<DiffLine>` | |
| DiffLine.type / content / oldLineNum / newLineNum | `kind: LineType` / `content` / `old: Option<u32>` / `new: Option<u32>` | |
| LINE_TYPE.CONTEXT/ADDED/REMOVED/HEADER | `LineType::{Context, Added, Removed, Header}` | |
| getDiffStats(lines) | `diff_stats(&[DiffLine]) -> DiffStats` | |
| createDiff / useDiff `{lines, stats}` accessors | `parse_diff` + `diff_stats` inside `create_memo` | missing as a helper: `create_memo(move \|\| parse_diff(&src()))` (`reactive::create_memo`) |

### createForm -> `headless::form::form`
```rust
pub fn form() -> FormBuilder
FormBuilder::{field(name: &str, initial: &str), validated(name, initial, v: Fn(&str, &HashMap<String,String>) -> Option<String>), validated_async(name, v: Fn(&str, &HashMap<String,String>) -> Deferred<Option<String>>), validate_form(f: Fn(&HashMap<String,String>) -> HashMap<String,String>), validate_on_change(on: bool), build(on_submit: Fn(HashMap<String,String>)) -> Form, build_async(on_submit: Fn(HashMap<String,String>) -> Deferred<()>) -> Form}
Form (Clone): field(&self, name) -> Field; values() -> HashMap<String,String>; set_value(name, &str); set_error(name, Option<&str>); touch(name); dirty(name) -> bool; is_valid() -> bool; submit(); reset(); pub submitting: Signal<bool>
Field (Copy) { value: Signal<String>, error: Signal<Option<String>>, touched: Signal<bool> }
pub type Validator = Rc<dyn Fn(&str, &HashMap<String,String>) -> Option<String>>;  pub type AsyncValidator = Rc<dyn Fn(&str, &HashMap<String,String>) -> Deferred<Option<String>>>
```
`Deferred` = `vexart_rs::tasks::Deferred` (`ready(v)`, `after(Duration, v)`, `spawn(work)`, `pending()`). Unknown field names panic (`field`, `set_value`, `touch`).
| TS prop | Rust equivalent | note |
|---|---|---|
| FormOptions.initialValues: T | `.field(name, initial)` / `.validated(name, initial, v)` per field | all values are `String` (missing: typed values bool/number/object; encode/parse yourself); field order = declaration order |
| validate: {[K]: FieldValidator} | `.validated(name, initial, Fn(&str, &HashMap<String,String>) -> Option<String>)` | validator is declared together with the field; `(value, allValues)` -> `Option<String>` (None = valid) |
| validateAsync: {[K]: AsyncFieldValidator} | `.validated_async(name, Fn(&str, &HashMap) -> Deferred<Option<String>>)` | field must also be declared; run on submit after sync pass, in parallel |
| validateForm?(values) => Record<string,string>\|null | `.validate_form(Fn(&HashMap<String,String>) -> HashMap<String,String>)` | return empty map for valid; unknown keys ignored |
| onSubmit(values) => void\|Promise | `.build(Fn(HashMap<String,String>))` / `.build_async(Fn(..) -> Deferred<()>)` | `submitting` stays true until the Deferred resolves |
| validateOnChange?: boolean | `.validate_on_change(bool)` | |
| FieldValidator<T> / AsyncFieldValidator<T> | `form::Validator` / `form::AsyncValidator` aliases | no generic T |
| (validators helpers) | none | TS exported no validator helpers (only the types); none in Rust either |
| FormHandle.values.x() | `form.field("x").value` (`Signal<String>`; `.get_clone()` tracked) | |
| FormHandle.errors.x() | `form.field("x").error` (`Signal<Option<String>>`) | |
| FormHandle.touched.x() | `form.field("x").touched` (`Signal<bool>`) | |
| FormHandle.dirty.x() | `form.dirty("x") -> bool` | method, not on `Field` |
| FieldState {error, touched, dirty} | `Field {value, error, touched}` + `Form::dirty(name)` | `dirty` not in `Field` |
| setValue(field, value) | `set_value(&str, &str)` | |
| setError(field, error) | `set_error(&str, Option<&str>)` | |
| setTouched(field) | `touch(&str)` | marks touched and validates the field |
| isValid() | `is_valid()` | |
| submitting() | `form.submitting: Signal<bool>` (pub field) | |
| submit() | `submit()` | |
| reset() | `reset()` | also cancels in-flight validations/submits |
| getValues() | `values() -> HashMap<String,String>` | untracked |

---

#### Gaps (this part, detail)

- Code / createCode: async (Promise) highlighter — closest: compute with `Deferred::spawn` into a signal and render your own rows. `defaultFg` option — tokens have `color: None`, apply fg when rendering. `language`/`highlighter`/`streaming` are static (TS accepted accessors).
- Markdown: pluggable `tokenizer` (marked.Lexer.lex) — closest: produce `Vec<Block>` yourself. `color` override prop — set `theme.fg`. Not reactive on `content` — wrap in `each(|| vec![content()], ..)`. Table cells have no inline markup; lists have only inline items (nested flattened with `level`).
- ProgressBar: `width`/`height`/`fillWidth` in ctx and default max 100 — compute from `ratio` and your own sizes.
- OverlayRoot: `zIndex` prop — none (overlay layer always on top; order by tree order / `El::z`).
- ScrollView: `scrollbarTrackColor` (track not drawn); `contentHeight`/`viewportHeight` as separate values (only `max_y`/`max_x` = content minus viewport); `scroll_view` always forces `.scroll_y()`; direction default differs (Row).
- Tabs: `focusId`; `TabCtx.index` (render_tab gets no index); wrap-around loop (TS `loop: true`, Rust tabs do not wrap).
- List / Table / VirtualList: `focusId`; Table `showHeader` (header always rendered), typed cell values (`String` only), `Column.align` not applied by the table; VirtualList `height` "grow"/"100%" auto-measure (fixed px only), `keyboard` off switch, separate `highlighted` vs `selected`, Space-to-select, `width` option (chain `.width` on result); `items` are not passed (count + index lookup), list/table content is built once (not reactive).
- useListNavigation: stateful accessors (`selectedIndex`, `setSelectedIndex`, `onSelect`, `onSelectedChange`), shrink-clamp, public `pageNext`/`pagePrev` — closest: keep a `Model<Option<usize>>` and apply `Nav::key` results.
- Dialog: DialogOverlay `onClick` custom handler and `children` (only `close_on_backdrop` bool); `DialogOpts` has no `Default`.
- DropdownMenu: controlled/default/`onOpenChange` open state (internal signal; no Model); `useDropdownMenuContext` with `setOpen/toggle/close` (only `MenuCtx{open, ix}` on trigger); `sideOffset` (fixed 4.0), `zIndex`, Content defaults minWidth 128/maxHeight 320, Item `inset`, rich Item children (label `&str` only). Closest: build your own with `overlays::menu_layer`/`menu_layer_with` + `Model<bool>`.
- Tooltip: `hideDelay`, `disabled` (don't wrap), focus trigger, alignment (fixed centre), TS default placement/delay (no defaults in Rust).
- Popover: TS `modal` default true vs Rust `trap_focus` default false; modal=false outside-dismiss semantics mapped to `close_on_outside`; trigger toggle is not automatic.
- Diff: `children` custom line renderer, `DIFF_DEFAULTS`/`DiffTheme::default()`, `createDiff` reactive helper, `added_bg`/`removed_bg`/`context_bg`/`added_sign`/`removed_sign` are `Color` not `Paint`; `diff_view` not reactive on text.
- createForm: typed (non-string) values, generic `T`, `values.x()`/`errors.x()` object accessors (use `form.field("x")`), `dirty` on `Field` (use `form.dirty(name)`); TS `validators` helpers do not exist in the TS source either.
- createToaster: none beyond `renderToast` moving to `Toaster::view(render)`; ids per `Toaster` not global.

Coverage: 20 TS components/hooks (Code, createCode/useCodeTokens, Markdown/parseMarkdown, ProgressBar, OverlayRoot, Portal, ScrollView+ScrollHandle, Tabs, List, Table, VirtualList, useListNavigation/createListNavigation, Dialog+Overlay/Content/Close, DropdownMenu+Trigger/Content/Item/Separator/Label/context, createToaster, Tooltip, Popover, Diff+parseDiff/createDiff/getDiffStats, createForm); about 255 prop/field rows.

# Part C: styled typography, display, inputs, theme/tokens

Conventions (verified in source):
- Rust crate `vexart_rs`; styled builders live in `vexart_rs::styled::*` (re-exported flat from `styled::{inputs,display}`), feature `styled` (default). Every builder has `pub fn build(self) -> El` and also converts with `.into()` / is accepted directly as a child (`styled::builders!` macro: `From<_> for El` + `IntoChildren`).
- Option/handle types are in headless: `vexart_rs::headless::inputs::{RadioOption, SelectOption, ComboOption, EditorHandle}`, `vexart_rs::headless::editor::{KeyBinding, KeyAction}`, `vexart_rs::headless::{Model, Flag, IntoFlag, no}`. Sizing helpers `px(f32)`, `pct(f32)`, `grow()` and `Dim` come from `vexart_rs::style::*` (re-exported at crate root). `Dim: From<f32>` (a bare `180.0` is `Dim::Px`).
- `IntoReactive<String>` accepts `&str`, `String` or a closure `Fn() -> String` (this is how a reactive label/children text is passed). `IntoFlag` accepts `bool`, `Signal<bool>`, `Flag` or `Fn() -> bool`.
- **Model idiom** (`headless::Model<T>`): TS `value` + `onChange` (controlled) -> `Model::controlled(get: impl Fn() -> T, on_change: impl Fn(T))`; TS signal/store two-way -> `Model::bound(sig: Signal<T>)` (or pass a `Signal<T>` directly, `From<Signal<T>>`); TS uncontrolled/defaultValue -> `Model::local(initial)` (or pass the initial `bool`/`f32`/`&str`/`String`/`usize` directly: `From<..> for Model<..>`). `.on_change(impl Fn(&T))` on a `Model` and on every styled builder runs after each change request. Model readers: `model.get()`, `model.set(v)`, `model.reader()`.
- **`className`** (every TS styled component): no builder arg. Build then apply the framework class parser: `button("x").build().class("w-40 mt-2")` (`El::class(&str)`, `framework::class`, feature `framework`, default on). Applied to the root El only. Listed once here; rows below say "see className".
- **`focusId`** (every TS focusable component): `removed`. No id-based focus in Rust: focus order is tree order. To focus programmatically: `hooks::use_focus()` -> `FocusHandle{focused, attach(El), focus(), scope()}` on a wrapper El, or `EditorHandle::focus()` for input/textarea. Listed once here; rows below say "see focusId".
- Styled TS components exposed no `*RenderContext`; those contexts belong to headless (other part). Only the built-in styled look exists in Rust; to get a custom look use the headless fn with its `*Ctx`.

---

## Typography

### H1, H2, H3, H4, P, Lead, Large, Small, Muted (TypographyProps) -> `styled::{h1,h2,h3,h4,p,lead,large,small,muted}`
Signature (macro-generated, same for all nine): `styled::h1(t: impl IntoReactive<String>) -> Type` (also `h2 h3 h4 p lead large small muted`). `Type` has `.color(c: Color) -> Self` and `.build() -> El`; it converts to `El` (`.into()`, or direct child). `Typo` enum (`H1..Muted`) is pub but only used inside `Type`; no public constructor other than the nine fns.

| TS prop | Rust equivalent | note |
|---|---|---|
| `children?: JSX.Element` | ctor arg `t: impl IntoReactive<String>` | text only (`&str`, `String`, or closure `|| format!(..)` for reactive text). Nested JSX children (inline spans, mixed elements) have no equivalent, see Gaps |
| `color?: string \| number` | `.color(c: Color)` | static `Color` only (`rgba(0xRRGGBBAA)`, `style::hex("#rrggbb")` returns `Option<Color>`); not reactive. For a theme-reactive colour build `text(..)` yourself with `.color(theme::tok(\|t\| t.primary))` |
| (default colour) | `foreground` for h1-h4,p,large,small; `muted_foreground` for lead,muted | read reactively from the theme |
| (sizes) | H1 `font::XXXXL`(36) bold; H2 `XXXL`(30) semibold; H3 `XL`(20) semibold; H4 `LG`(16) semibold; P `BASE`(14); Lead `XL`(20) muted; Large `LG`(16) semibold; Small `SM`(12) medium; Muted `SM`(12) | identical to the TS table |
| (layout/style props) | not exposed in TS either | the returned `Type` has no El methods; call `.build()` to get an `El` and chain `.margin(..)`, `.class(..)` etc. |

---

## Display

### VoidAvatar (AvatarSize) -> `styled::avatar`
`styled::avatar(name: &str) -> Avatar`; enum `styled::AvatarSize { Sm, Default, Lg }` (Default is `Default`).

| TS prop | Rust equivalent | note |
|---|---|---|
| `name: string` | ctor arg `name: &str` | static (copied at construction); first char uppercased shown. TS used `charAt(0)`, Rust takes the first `char` |
| `size?: AvatarSize` ("sm"/"default"/"lg") | `.size(s: AvatarSize)` | 24/32/40 px, font xs/sm/base |
| `color?: string \| number` | `.color(c: Color)` | background; default `theme muted` (reactive). Static Color only |
| `className?` | see className | `avatar("A").build().class(..)` |
| consts `AVATAR_SIZE` | `AvatarSize::{Sm,Default,Lg}` | enum replaces the const object |

### VoidBadge (BadgeVariant) -> `styled::badge`
`styled::badge(label: impl IntoReactive<String>) -> Badge`; enum `styled::BadgeVariant { Default, Secondary, Outline, Destructive }`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `children?: JSX.Element` | ctor arg `label: impl IntoReactive<String>` | text only |
| `variant?: BadgeVariant` | `.variant(v: BadgeVariant)` | default `BadgeVariant::Default` |
| `className?` | see className | |
| consts `BADGE_VARIANT` | `BadgeVariant::*` | |

### VoidButton (variant/size) -> `styled::button`
`styled::button(label: impl IntoReactive<String>) -> Button`. Note: `vexart_rs::button(label, on_press) -> El` (crate root, `widgets.rs`) is a different, unstyled widget; import styled explicitly (`use vexart_rs::styled::button`). Enums `styled::Variant { Default, Secondary, Outline, Ghost, Destructive, Link }` and `styled::Size { Xs, Sm, Default, Lg, Icon, IconSm, IconLg }` (not named `ButtonVariant`/`ButtonSize`; they are the unprefixed `Variant`/`Size`).

| TS prop | Rust equivalent | note |
|---|---|---|
| `variant?: VoidButtonVariant` | `.variant(v: Variant)` | default `Variant::Default` |
| `size?: VoidButtonSize` ("xs","sm","default","lg","icon","icon-sm","icon-lg") | `.size(s: Size)` | `Xs Sm Default Lg Icon IconSm IconLg`; heights 24/32/36/40, icon squares 36/32/40 |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | accepts bool/Signal<bool>/closure (reactive; TS was a plain boolean); dims to 0.5 opacity and ignores press |
| `onPress?: (event?: PressEvent) => void` | `.on_press(f: impl Fn() + 'static)` | no event argument, see Gaps (`PressEvent`). Fires on click and Enter/Space when focused |
| `focusId?: string` | see focusId | |
| `children?: JSX.Element` | ctor `label: impl IntoReactive<String>`; or `.content(el: El)` | `.content(El)` replaces the text label with arbitrary content (icon + label row) |
| `className?: string` | see className | |
| consts `VOID_BUTTON_VARIANT`, `VOID_BUTTON_SIZE` | `Variant::*`, `Size::*` | |

### VoidCard + Header/Title/Description/Content/Footer/Action -> `styled::card` and free fns
`styled::card() -> Card` (builder); parts are free fns: `card_header(children: impl IntoChildren) -> El`, `card_title(t: impl IntoReactive<String>) -> El`, `card_description(t: impl IntoReactive<String>) -> El`, `card_content(children: impl IntoChildren) -> El`, `card_footer(children: impl IntoChildren) -> El`, `card_action(children: impl IntoChildren) -> El`. `IntoChildren` is implemented for `El`, `Vec<El>`, tuples of `IntoChildren` (and all styled builders), so `card_header((card_title("T"), card_description("D")))`.

| TS prop | Rust equivalent | note |
|---|---|---|
| VoidCard `children` | `.child(c: impl Into<El>)` / `.children(c: impl IntoChildren)` | |
| VoidCard `size?: "default" \| "sm"` | `.small()` | no arg; `small` = padding/gap 16, default 24 |
| VoidCard `className` | see className | |
| (VoidCard width, via className in TS) | `.width(w: Dim)` | Card builder only; takes `Dim` (use `px(320.0)`), not `Into<Dim>` |
| VoidCardHeader `children`, `className` | `card_header(children)`; className via `.class(..)` on the returned El | column, gap 6, padding-x 24 |
| VoidCardTitle `children`, `className` | `card_title(t)` returns `El` (a text El) | text only; foreground `card_foreground`, 14 semibold. `.class(..)` on result |
| VoidCardDescription `children`, `className` | `card_description(t)` | text only; muted_foreground 12 |
| VoidCardContent `children`, `className` | `card_content(children)` | plain row box padding-x 24 (shrinks to content like TS; stack with a child `.column()`) |
| VoidCardFooter `children`, `className` | `card_footer(children)` | row, align center, gap 8, padding-x 24 |
| VoidCardAction `children`, `className` | `card_action(children)` | row, justify End, align Start (TS: alignX right, alignY top) |

### VoidProgress -> `styled::progress`
`styled::progress(value: impl Fn() -> f32 + 'static) -> Progress` (value is a reactive closure, not a Model/number).

| TS prop | Rust equivalent | note |
|---|---|---|
| `value: number` | ctor arg `value: impl Fn() -> f32 + 'static` | pass `move \|\| sig.get()` for reactive; for static `\|\| 40.0` |
| `max?: number` | `.max(m: f32)` | default 100 |
| `width?: SizingUnit` | `.width(w: f32)` | pixels only (default 220); `pct`/`grow` not supported, see Gaps |
| `height?: number` | `.height(h: f32)` | default 6 |
| `className` | see className | |
| (ProgressBarRenderContext) | headless `ProgressCtx{ratio: Rc<dyn Fn()->f32>, value: Rc<dyn Fn()->f32>, max: f32}` via `headless::display::progress_bar(value, max, render)` | styled does not expose it |

### VoidSeparator -> `styled::separator` / `styled::separator_vertical`
`styled::separator() -> El` (1 px high, width grow); `styled::separator_vertical() -> El` (1 px wide, height grow). Both return `El`, no builder.

| TS prop | Rust equivalent | note |
|---|---|---|
| `orientation?: "horizontal" \| "vertical"` | different: choose the fn: `separator()` (horizontal) or `separator_vertical()` | no runtime arg, not reactive |
| `className?` | see className | `separator().class(..)` (El already) |

### VoidSkeleton -> `styled::skeleton`
`styled::skeleton() -> Skeleton`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `width?: SizingUnit` | `.width(w: Dim)` | default `grow()`; `Dim` not `Into<Dim>` (use `px(120.0)`, `pct(50.0)`) |
| `height?: SizingUnit` | `.height(h: Dim)` | default `px(16.0)` |
| `cornerRadius?: number` | `.radius(r: f32)` | default `theme::radius::MD` (8) |
| `className?` | see className | |

---

## Inputs

### VoidCheckbox -> `styled::checkbox`
`styled::checkbox(checked: impl Into<Model<bool>>) -> Checkbox`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `checked: boolean` | ctor arg `checked: impl Into<Model<bool>>` | `Model::local(false)`/plain `bool` = uncontrolled; `Signal<bool>` or `Model::bound(sig)` = two-way; `Model::controlled(get, set)` = controlled (TS equivalent of `checked`+`onChange`) |
| `onChange?: (checked: boolean) => void` | `.on_change(f: impl Fn(&bool) + 'static)` | takes `&bool`; runs on each change request, wraps the model |
| `label?: string` | `.label(l: &str)` | static string |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | reactive allowed |
| `focusId?` | see focusId | |
| `className?` | see className | |
| (CheckboxRenderContext: `checked`, `focused`, `disabled`, `toggleProps`) | headless `ToggleCtx{checked: Rc<dyn Fn()->bool>, ix: Ix{hover,press,focus: Signal<bool>}, disabled: Flag}` via `headless::inputs::checkbox(model, disabled, render)` | not exposed by styled; `toggleProps` is internal (the fn wires press/keys) |

### VoidSwitch -> `styled::switch`
`styled::switch(checked: impl Into<Model<bool>>) -> Switch`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `checked: boolean` | ctor arg `checked: impl Into<Model<bool>>` | same Model idiom as checkbox |
| `onChange?: (checked: boolean) => void` | `.on_change(f: impl Fn(&bool) + 'static)` | |
| `label?: string` | `.label(l: &str)` | |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | |
| `focusId?`, `className?` | see focusId / see className | |
| (SwitchRenderContext) | headless `ToggleCtx` via `headless::inputs::switch(model, disabled, render)` | not exposed by styled |

### VoidCombobox -> `styled::combobox`
`styled::combobox(value: impl Into<Model<String>>, options: Vec<ComboOption>) -> Combobox`. `ComboOption { value: String, label: String, disabled: bool }`, `ComboOption::new(value: &str, label: &str)` (enabled); disabled via struct update `ComboOption { disabled: true, ..ComboOption::new("a","A") }`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `value?: string` | ctor arg `value: impl Into<Model<String>>` | Model idiom (`&str`/`String` = uncontrolled initial; `Signal<String>`; `Model::controlled`). Required in Rust |
| `onChange?: (value: string) => void` | `.on_change(f: impl Fn(&String) + 'static)` | |
| `options: ComboboxOption[]` | ctor arg `options: Vec<ComboOption>` | static Vec (snapshot at build) |
| `placeholder?: string` | `.placeholder(p: &str)` | default `"Search…"` |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | |
| `focusId?` | see focusId | |
| `width?: SizingUnit` | `.width(w: impl Into<Dim>)` | default `grow()`; field and menu width: `180.0`, `pct(..)`, `grow()` |
| `filter?: (option, query) => boolean` | `.filter(f: fn(&ComboOption, &str) -> bool)` | plain `fn` pointer, NOT a closure (cannot capture); default `headless::inputs::default_filter` (label contains query, case-insensitive) |
| `className?` | see className | |
| (ComboboxInputContext `inputValue, placeholder, open, focused, disabled, selectedLabel`) | headless `ComboCtx{open: Rc<dyn Fn()->bool>, query: Rc<dyn Fn()->String>, ix: Ix, disabled: Flag}` | no `selectedLabel`/`placeholder` field in ctx (compute from options yourself); only via `headless::inputs::combobox(model, options, filter, disabled, render_field, render_option, render_list)` |
| (ComboboxOptionContext `highlighted, selected, disabled`) | headless `OptionCtx{selected: Rc<dyn Fn()->bool>, highlighted: Rc<dyn Fn()->bool>, disabled: bool}` | |
| `renderEmpty` (headless) | missing | not in styled TS either; headless `combobox` has no empty renderer param |

### VoidInput -> `styled::input`
`styled::input(value: impl Into<Model<String>>) -> Input`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `value: string` | ctor arg `value: impl Into<Model<String>>` | Model idiom |
| `onChange?: (value: string) => void` | `.on_change(f: impl Fn(&String) + 'static)` | |
| `onSubmit?: (value: string) => void` | `.on_submit(f: impl Fn(String) + 'static)` | called with the text on Enter |
| `placeholder?: string` | `.placeholder(p: &str)` | |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | |
| `focusId?: string` | see focusId; for imperative focus use `.handle(&EditorHandle)` then `handle.focus()` | |
| `width?: SizingUnit` | `.width(w: Dim)` | default `pct(100.0)` (TS default was "grow"); takes `Dim`, not `Into<Dim>` |
| `theme?: Partial<InputTheme>` (accent, fg, muted, bg, border, radius, paddingX, paddingY, fontSize) | removed: theme tokens drive colours (`theme::set_theme`); per-instance tweaks via `.build()` then El methods/`.class(..)` on the outer field box | the inner `EditorTheme` (text/placeholder/caret/selection colours + size 12) is fixed in styled; a custom look needs `headless::inputs::editor(EditorOpts, render)` with your own `EditorTheme{text, placeholder, caret, selection: Paint, size}` |
| `className?` (TS read width/colour/radius/padding/fontSize overrides from it) | see className | in TS className overrides fed the theme; in Rust `.class(..)` styles the outer field box El, so e.g. `px-4`/`bg-*` apply to the box |
| (height; headless only) | fixed 33 px | not configurable in styled |
| (new) programmatic access | `.handle(handle: &EditorHandle)` | `EditorHandle::new()`; methods `text() set_text(&str) insert_text(&str) clear() text_range(s,e) cursor() cursor_row_col() set_cursor(usize) goto_buffer_end() goto_line_end() select(s,e) select_all() selection() selected_text() focused() focus() blur()` |
| (InputRenderContext `value, displayText, showPlaceholder, cursor, blink, focused, disabled, selection, inputProps`) | headless `EditorCtx{ix: Ix, disabled: Flag, empty: Rc<dyn Fn()->bool>, lines: Rc<dyn Fn()->usize>}` | via `headless::inputs::editor(opts, \|ctx, content\| ..)`; cursor/selection are read through `EditorHandle` |

### VoidProgress: see Display section.

### VoidRadioGroup -> `styled::radio_group`
`styled::radio_group(value: impl Into<Model<String>>, options: Vec<RadioOption>) -> RadioGroup`. `RadioOption { value: String, label: String, disabled: bool }`, `RadioOption::new(value: &str, label: &str)`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `value?: string` | ctor arg `value: impl Into<Model<String>>` | Model idiom |
| `onChange?: (value: string) => void` | `.on_change(f: impl Fn(&String) + 'static)` | |
| `options: RadioOption[]` | ctor arg `options: Vec<RadioOption>` | per-option `disabled` via struct field |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | group-level; option-level is `RadioOption.disabled` |
| `focusId?: string` | see focusId | the group is the focus stop (arrows/hjkl move selection) |
| `direction?: "column" \| "row"` | `.row()` | no arg; default column (gap 8), `.row()` = row gap 16 |
| (RadioOptionContext `selected, focused, disabled, index, optionProps`) | headless `RadioCtx{selected: Rc<dyn Fn()->bool>, focused: Rc<dyn Fn()->bool>, hover: Signal<bool>, disabled: bool}` | no `index` field; via `headless::inputs::radio_group(model, options, disabled, render_option(&RadioOption, RadioCtx), render_group(Vec<El>))` |
| `className` | not a TS prop of VoidRadioGroup | `.build().class(..)` still works |

### VoidSelect -> `styled::select`
`styled::select(value: impl Into<Model<String>>, options: Vec<SelectOption>) -> Select`. `SelectOption { value: String, label: String, disabled: bool }`, `SelectOption::new(value: &str, label: &str)`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `value?: string` | ctor arg `value: impl Into<Model<String>>` | Model idiom |
| `onChange?: (value: string) => void` | `.on_change(f: impl Fn(&String) + 'static)` | |
| `options?: SelectOption[]` | ctor arg `options: Vec<SelectOption>` | required in Rust; options-mode only |
| `placeholder?: string` | `.placeholder(p: &str)` | default `"Select…"` |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | |
| `focusId?` | see focusId | |
| `width?: SizingUnit` | `.width(w: impl Into<Dim>)` | default `grow()`; applies to trigger and menu |
| `children?: JSX.Element` (compound: Select.Trigger / Select.Content / Select.Item `{value, disabled, children}`) | different: folded into options; each item is a `SelectOption`; custom item look via headless `select(..)` `render_option` | compound children mode has no styled Rust equivalent; PARITY: SelectTrigger/SelectItem "folded into `select`" |
| `className?` | see className | |
| (SelectTriggerContext `selectedLabel, placeholder, open, focused, disabled`) | headless `SelectCtx{open: Rc<dyn Fn()->bool>, ix: Ix, disabled: Flag, label: Rc<dyn Fn()->String>}` | `label` empty string = nothing selected (replaces `selectedLabel: undefined`); no `placeholder` field; `focused` is `ctx.ix.focus` |
| (SelectOptionContext `highlighted, selected, disabled`) | headless `OptionCtx{selected, highlighted: Rc<dyn Fn()->bool>, disabled: bool}` | via `headless::inputs::select(model, options, disabled, render_trigger, render_option(&SelectOption, OptionCtx), render_list(Vec<El>))` |
| (headless `renderContent`) | the `render_list` arg of headless `select` | |

### VoidSlider -> `styled::slider`
`styled::slider(value: impl Into<Model<f32>>) -> Slider`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `value: number` | ctor arg `value: impl Into<Model<f32>>` | Model idiom (`f32` plain = local) |
| `onChange: (value: number) => void` | `.on_change(f: impl Fn(&f32) + 'static)` | optional in Rust (TS required) |
| `min?: number` / `max?: number` | `.range(min: f32, max: f32)` | one call sets both; default 0..100 |
| `step?: number` | `.step(s: f32)` | default 1 |
| `largeStep?: number` | `.large_step(s: f32)` | PageUp/PageDown; default ten steps |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | |
| `focusId?` | see focusId | |
| `width?: SizingUnit` | `.width(w: f32)` | pixels only, default 220; `pct`/`grow` not supported, see Gaps |
| `showValue?: boolean` | `.show_value(v: bool)` | default true |
| `className?` | see className | |
| (SliderRenderContext `value, min, max, percentage, focused, disabled, dragging, trackProps`) | headless `SliderCtx{value: Rc<dyn Fn()->f32>, percent: Rc<dyn Fn()->f32>, ix: Ix, disabled: Flag}` via `headless::inputs::slider(model, SliderOpts{min,max,step,large_step: Option<f32>}, disabled, render)` | no `min`/`max` fields (you passed them), no `dragging` field (`ix.press` is the closest), `trackProps` internal |

### VoidTextarea -> `styled::textarea`
`styled::textarea(value: impl Into<Model<String>>) -> Textarea`.

| TS prop | Rust equivalent | note |
|---|---|---|
| `value: string` | ctor arg `value: impl Into<Model<String>>` | Model idiom |
| `onChange?: (value: string) => void` | `.on_change(f: impl Fn(&String) + 'static)` | |
| `onSubmit?: (value: string) => void` | `.on_submit(f: impl Fn(String) + 'static)` | on Ctrl+Enter (or a `KeyAction::Submit` binding) |
| `onCursorChange?: (row, col) => void` | missing | closest: read `EditorHandle::cursor_row_col() -> (usize, usize)` from your own handlers (not tracked/reactive) |
| `onKeyDown?: (event: KeyEvent) => void` | removed: closest `.build().on_key(f: impl Fn(&mut Event))` on the outer El | keys the editor handles call `stop_propagation`, so the parent handler only sees unhandled keys; use `.key_bindings(..)` to intercept handled ones |
| `onPaste?: (text: string) => void` | removed: closest `.build().on_paste(f)` on outer El | the editor's own paste handler stops propagation, so the parent does not see it |
| `placeholder?: string` | `.placeholder(p: &str)` | |
| `width?: number` | `.size(w: Dim, h: Dim)` | width and height together, defaults `pct(100.0)` x `px(120.0)`; takes `Dim` (accepts `pct`) |
| `height?: number` | `.size(w: Dim, h: Dim)` | see above; there are no separate `.width`/`.height` methods |
| `disabled?: boolean` | `.disabled(d: impl IntoFlag)` | |
| `focusId?` | see focusId; use `.handle(&EditorHandle)` + `handle.focus()` | |
| `keyBindings?: KeyBinding[]` | `.key_bindings(b: Vec<headless::editor::KeyBinding>)` | `KeyBinding::new(key: Key, action: KeyAction)` then `.ctrl() .alt() .shift() .meta()`; `KeyAction::{CursorLeft, CursorRight, CursorUp, CursorDown, LineStart, LineEnd, BufferStart, BufferEnd, PageUp, PageDown, DeleteBack, DeleteForward, SelectAll, NewLine, Submit}`; `Key` is `vexart_rs::Key` (e.g. `Key::Enter`, `Key::Char('a')`). Custom bindings take precedence over built-in keys (TS merged by exact key+mods). TS `KEY_BINDING_ACTION` constants -> `KeyAction` variants; the same 15 actions as TS `KEY_BINDING_ACTION` |
| `highlighter?: Highlighter` | missing | the textarea does not highlight; `styled::Code` has `.highlighter(..)` for read-only code |
| `language?: string` | missing | same as highlighter |
| `theme?: Partial<TextareaTheme>` (accent, fg, muted, bg, disabledBg, border, radius, padding) | removed: tokens drive colours (`theme::set_theme`); fixed look (14 px text, padding 12, radius 8) | custom look: headless `editor(EditorOpts{.., multiline: true, theme: EditorTheme{..}}, render)` |
| `ref?: (handle: TextareaHandle) => void` | `.handle(handle: &EditorHandle)` | create `EditorHandle::new()` (Clone, shared) and pass it. Mapping: `plainText`->`text()`, `cursorOffset`->`cursor()`, `cursorRow/cursorCol/visualCursor`->`cursor_row_col()`, `setText`->`set_text(&str) -> bool`, `insertText`->`insert_text(&str) -> bool`, `clear`->`clear() -> bool`, `getTextRange(s,e)`->`text_range(s,e)`, `gotoBufferEnd`->`goto_buffer_end()`, `gotoLineEnd`->`goto_line_end()`, `focus/blur`->`focus()/blur()`; extras `select(s,e)`, `select_all()`, `selection()`, `selected_text()`, `set_cursor(usize)`, `focused()`. `cursorColor` get/set and `extmarks` have no equivalent |
| `className?` (TS read width/height/colours from it) | see className | `.class(..)` applies to the outer box; prefer `.size(w,h)` for dimensions |
| (headless-only `maxLength`) | `headless::inputs::EditorOpts.max_length: Option<usize>` | not exposed by the styled builder; use headless `editor` |

---

## Theme/tokens

Rust file `native/vexart-rs/src/theme.rs` (module `vexart_rs::theme`, feature `styled`). Only colours are themed; every other token is a `const`. Theme state is a per-App `Signal<Theme>` (needs an app current: inside `App`/`App::in_root`).

| TS export | Rust name | note |
|---|---|---|
| `colors` (token map) / `ColorTokens` | `theme::Theme` struct fields (`Color`, not hex string) | `ColorTokens` keys camelCase -> snake_case fields: `background, foreground, card, card_foreground, popover, popover_foreground, primary, primary_hover, primary_foreground, secondary, secondary_foreground, muted, muted_foreground, accent, accent_foreground, destructive, destructive_foreground, border, input, ring, ring_subtle, transparent` (22, all present) |
| `radius` {sm,md,lg,xl,xxl,full} | `theme::radius::{SM, MD, LG, XL, XXL, FULL}` | `f32` consts 6, 8, 10, 14, 18, 9999 |
| `space` {px,0.5,1,1.5,2,2.5,3,3.5,4,5,6,7,8,9,10} | `theme::space::{PX, S0_5, S1, S1_5, S2, S2_5, S3, S3_5, S4, S5, S6, S7, S8, S9, S10}` | `f32` consts (1, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 36, 40) |
| `font` {xs,sm,base,lg,xl,"2xl","3xl","4xl"} | `theme::font::{XS, SM, BASE, LG, XL, XXL, XXXL, XXXXL}` | `f32` 10,12,14,16,20,24,30,36 (`2xl`->`XXL`, `3xl`->`XXXL`, `4xl`->`XXXXL`) |
| `weight` {normal,medium,semibold,bold} | `theme::weight::{NORMAL, MEDIUM, SEMIBOLD, BOLD}` | `u16` 400/500/600/700 |
| `shadows` {xs,sm,md,lg,xl} (`Shadow{x,y,blur,color}`) | `theme::SHADOW_XS: [BoxShadow;1]`, `SHADOW_SM/MD/LG/XL: [BoxShadow;2]` | apply with `El::shadows(&theme::SHADOW_MD)` or one layer `El::shadow(Some(SHADOW_XS[0]))`; `BoxShadow{dx, dy, blur, color: Color}` (TS `x` -> `dx`, `y` -> `dy`) |
| `glows` {ring,destructive,success,ambient,primary} (`Glow{radius,color,intensity}`) | `theme::GLOW_RING`, `GLOW_DESTRUCTIVE`, `GLOW_SUCCESS`, `GLOW_AMBIENT`, `GLOW_PRIMARY` (`style::Glow{radius, color: Color, intensity: f32}`) | `El::glow(Some(theme::GLOW_RING))` |
| `gradients` {card,glass,primaryButton,secondaryButton,destructiveButton,subtle} (`Gradient{type,angle,from,to}`) | `theme::GRADIENT_CARD`, `GRADIENT_GLASS`, `GRADIENT_PRIMARY_BUTTON`, `GRADIENT_SECONDARY_BUTTON`, `GRADIENT_DESTRUCTIVE_BUTTON`, `GRADIENT_SUBTLE` (`style::LinearGradient{from, to, angle}`, all angle 180) | `El::gradient(Some(theme::GRADIENT_CARD))`; no `type` field (linear only; radial via `El::fill(GradientFill)`) |
| `borders` {rimTop,hairline,glassRim} | `theme::BORDER_RIM_TOP`, `BORDER_HAIRLINE`, `BORDER_GLASS_RIM` | `Color` consts |
| `theme` (object of all tokens) / `VoidTheme` type | no single object: `theme::now() -> Theme` for colours + the const modules above | `VoidTheme` type -> none (colours = `Theme`) |
| `createTheme(overrides)` | struct update: `Theme { primary: rgba(0x..), ..Theme::dark() }` | hex strings -> `Color` with `style::rgba(0xRRGGBBAA)` or `style::hex("#rrggbb") -> Option<Color>` |
| `ThemeDefinition` `{colors: Partial<ColorTokens>}` | `theme::Theme` (full, `Copy`, `PartialEq`) | no wrapper, no `colors` nesting, partial = struct update |
| `darkTheme` | `Theme::dark()` (`const fn`); also `Theme::default()` | |
| `lightTheme` | `Theme::light()` (`const fn`) | |
| `themeColors` (reactive getters) | `theme::theme() -> Signal<Theme>`; token helper `theme::tok(f: fn(&Theme) -> Color) -> impl Fn() -> Color` | reactive prop: `.bg(theme::tok(\|t\| t.card))`, or `let ts = theme::theme(); .bg(move \|\| ts.get().card)`; `f` must be a non-capturing `fn`/closure literal |
| `setTheme(theme)` | `theme::set_theme(t: Theme)` | repaints subscribed props, nothing rebuilt |
| `getTheme()` | `theme::now() -> Theme` | tracked when read inside an effect/reactive prop (TS was a non-reactive snapshot); untracked read: `theme::theme().get_untracked()` |
| `getThemeVersion` | none | n/a per PARITY (theme is a signal) |
| `voidThemeTokenResolver` | `framework::class` resolves tokens against the `Theme` signal | no resolver object to register |
| `VoidTheme` / `ColorTokens` / `ThemeDefinition` field `colors` | see rows above | |
| `Shadow`, `Glow`, `Gradient` types | `style::BoxShadow`, `style::Glow`, `style::LinearGradient` | |

---

#### Gaps (this part, detail)

- Typography H1..Muted `children`: arbitrary JSX children (nested text/inline elements) -> only `impl IntoReactive<String>`. Workaround: build `text(..)` / row of `text(..)` Els yourself and use `.color(..)/.size(..)/.weight(..)`.
- Typography `color`: reactive/themed override -> `Type::color(Color)` is static. Workaround: `text(s).size(font::LG).color(theme::tok(|t| t.primary))`.
- VoidButton `onPress(event?: PressEvent)`: event arg dropped -> `on_press(Fn())`. Workaround: use `.build().on_press(|e: &mut Event| ..)` (adds a second handler on the root El) or headless `button`.
- All `focusId` props (button, checkbox, switch, combobox, input, radio group, select, slider, textarea): no id-based focus. Workaround: `hooks::use_focus()` + `FocusHandle::focus()/scope()`, `EditorHandle::focus()` for input/textarea.
- All `className` props: no builder arg; use `.build().class("..")` on the root El. In TS, VoidInput/VoidTextarea fed className (width, height, colour, radius, padding, fontSize) into the inner theme; in Rust `.class` styles only the outer box.
- VoidProgress `width: SizingUnit` and VoidSlider `width: SizingUnit`: only `f32` pixels (no `pct`/`grow`/`fit`). Workaround: wrap in a sized El, or `headless::display::progress_bar` / `headless::inputs::slider` with your own render.
- VoidInput `theme: Partial<InputTheme>` and VoidTextarea `theme: Partial<TextareaTheme>`: no per-instance theme. Workaround: `theme::set_theme`, or headless `editor(EditorOpts{theme: EditorTheme{..}, ..}, render)`.
- VoidInput `height` is fixed at 33 px; no override (workaround: headless `editor`).
- VoidTextarea `onCursorChange`: no callback. Workaround: poll `EditorHandle::cursor_row_col()` (untracked) from a timer/handler.
- VoidTextarea `onKeyDown` / `onPaste`: no props; parent `.on_key` / `.on_paste` only receive events the editor did not consume. Workaround: `key_bindings(..)` for keys, headless `editor` for paste.
- VoidTextarea `highlighter`, `language`: unsupported in the textarea (no inline syntax highlighting).
- VoidTextarea `ref` handle: `cursorColor` setter and `extmarks` (ExtmarkManager) have no Rust equivalent.
- VoidTextarea `width`/`height` as separate props: single `.size(w: Dim, h: Dim)`.
- VoidSelect compound mode (`children` with Select.Trigger/Content/Item): not available in styled; use `options: Vec<SelectOption>`; for custom items use headless `select`.
- VoidSelect/VoidCombobox/VoidRadioGroup `options` reactivity: `Vec` snapshot at build (not a reactive list). Workaround: rebuild via `show`/`each` keyed on the data.
- VoidCombobox `filter`: only a `fn(&ComboOption, &str) -> bool` pointer, not a capturing closure. Combobox ctx has no `selectedLabel`/`placeholder`; headless has no `renderEmpty`.
- RadioOptionContext `index`, SliderRenderContext `dragging`/`min`/`max`, SelectTriggerContext `placeholder`: not in the Rust `*Ctx` (use closest: `ix.press`, closed-over opts, closure-captured placeholder).
- VoidAvatar `name` and VoidCheckbox/VoidSwitch `label` are static (`&str`), not reactive; Avatar `color` static.
- Theme: `getThemeVersion` (none), `createTheme`/`ThemeDefinition` wrapper (use struct update), hex-string colours (use `rgba(..)`/`style::hex(..)`), `voidThemeTokenResolver`/token-resolver registration (n/a).

Coverage: 30 components (9 typography, Avatar, Badge, Button, Card + 6 parts, Checkbox, Combobox, Input, Progress, RadioGroup, Select, Separator, Skeleton, Slider, Switch, Textarea) plus the theme/tokens section; about 150 TS props / ctx fields mapped.

# Part D: styled overlays, collections, docs
## Part D: overlays, collections, docs (styled)

Conventions (verified): paths are relative to crate `vexart_rs` (`native/vexart-rs`). `styled::*` re-exports only the styled fns/builders/enums; headless types live in `headless::{overlays,collections,code,diff,markdown}` (e.g. `headless::collections::{Column, Tab}`, `headless::overlays::{MenuEntry, ToastVariant, ToastPosition, ToasterOpts}`). Every styled builder is turned into an `El` with `.build()`, `.into()` or by passing it as a child (`builders!` macro). TS `className` has no builder method anywhere in this part: use `builder.build().class("...")` (`El::class(&str)` in `src/framework/class.rs`); TS layout props not listed below (width/padding/...) are `El` methods on the built element (`width(impl IntoReactive<Dim>)`, `height`, `padding(f32)`, `padding_xy(f32,f32)`, `gap(f32)`, `min_width(f32)`, `max_width(f32)`, `max_height(f32)`, `margins([f32;4])`). `Dim` helpers: `px(f32)`, `pct(f32)`, `grow()`, `Dim::Auto`.

Model idiom (`headless::Model<T>`, `src/headless/mod.rs`): `Model::local(initial)` = uncontrolled (also `impl From<bool|f32|&str|String|usize> for Model<_>`, so `true.into()`); `Model::bound(sig: Signal<T>)` (also `From<Signal<T>>`) = two-way bound to a signal; `Model::controlled(get: impl Fn()->T, on_change: impl Fn(T))` = TS controlled `value` + `onChange`; `model.on_change(impl Fn(&T)) -> Model<T>` = extra observer after every change request; `get()`, `set(T)`, `reader()`. `Flag = Rc<dyn Fn()->bool>`; `IntoFlag` is implemented for `bool`, `Signal<bool>`, `Flag`, `Fn()->bool` (so `disabled(true)`/`disabled(sig)`/`disabled(|| ..)` work). `Placement::{Below, Above, Right, Left}` and `Alignment::{Start, Center, End}` are in `portal` (re-exported at crate root as `vexart_rs::{Placement, Alignment}`).

---

### VoidDialog -> `styled::dialog` (+ `Dialog` builder)
`styled::dialog(open: impl Into<Model<bool>>, content: impl Fn() -> El + 'static) -> Dialog` ; `Dialog::build(self) -> El`
TS had no `open` prop: the dialog existed while mounted (`<Show when=...>`). Rust: the dialog is always in the tree and shown while the model is true.

| TS prop | Rust equivalent | note |
|---|---|---|
| (implicit: mounted = open) | ctor arg 1 `open: impl Into<Model<bool>>` | `Model::local(false)` / `Model::bound(sig)` / `Signal<bool>.into()` / `Model::controlled(get, set)`. Escape and backdrop press call `open.set(false)` |
| onClose?: () => void | different: observe the model: `Model::bound(sig).on_change(\|v: &bool\| if !*v { .. })` or `Model::controlled(get, \|v\| { .. })` | closing is `open.set(false)`; there is no separate on_close callback |
| width?: number (default 320) | `Dialog::width(self, w: f32)` | default 320.0 |
| maxWidth?: number (default 480) | `Dialog::max_width(self, w: f32)` | default 480.0 |
| children?: JSX.Element | ctor arg 2 `content: impl Fn() -> El + 'static` | called each time it opens; return one `El` (e.g. `boxed().column().children((dialog_title(..), dialog_description(..), dialog_footer(..)))`) |
| className?: string | `dialog(..).build().class("..")` | applies to the returned root (backdrop layer), not to the panel |
| (Dialog.Overlay backgroundColor/backdropBlur/onClick) | fixed in styled: backdrop `rgba(0x000000b8)`, blur 12, close on backdrop press and Escape | removed: for other values use `headless::overlays::dialog(open, DialogOpts { backdrop: Rc<dyn Fn()->Color>, blur: f32, close_on_backdrop: bool, close_on_escape: bool }, content)` |
| Dialog.Close wrapper | different: call `open.set(false)` from an `on_press` | e.g. `button("Cancel").on_press(move \|_\| open.set(false))` (clone the model) |

### VoidDialog.Title -> `styled::dialog_title`
`styled::dialog_title(t: impl IntoReactive<String>) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| children?: JSX.Element | ctor arg `t: impl IntoReactive<String>` | text only (`&str`, `String`, closure or signal); arbitrary children not supported, build your own `text(..)` |

### VoidDialog.Description -> `styled::dialog_description`
`styled::dialog_description(t: impl IntoReactive<String>) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| children?: JSX.Element | ctor arg `t: impl IntoReactive<String>` | text only |

### VoidDialog.Footer -> `styled::dialog_footer`
`styled::dialog_footer(children: impl IntoChildren) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| children?: JSX.Element | ctor arg `children: impl IntoChildren` | tuple/Vec/array of `El`/builders; row, right-aligned, gap `space::S2` |

---

### VoidDropdownMenu (+ Trigger / Content / Item / Separator / Label) -> `styled::dropdown_menu`
`styled::dropdown_menu(trigger: impl Into<El>, entries: Vec<MenuEntry>) -> DropdownMenu` ; `DropdownMenu::build(self) -> El`
One call replaces the compound tree: Trigger = `trigger` arg, Content/Item/Separator/Label = `entries`. Menu `MenuEntry` (in `headless::overlays`): `MenuEntry::item(label: &str, on_select: impl Fn() + 'static) -> MenuEntry`, `MenuEntry::label(text: &str) -> MenuEntry`, `MenuEntry::Separator` (enum variant), modifiers `.destructive()`, `.disabled()`, `.shortcut(s: &str)` (all `self -> MenuEntry`, only act on Item).
Keys: Enter/Space/Down on the trigger open; Up/Down move highlight (skips disabled); Enter/Space activate; Escape/outside press close. The trigger element is made focusable and gets press/key handlers.

Root (VoidDropdownMenuProps):

| TS prop | Rust equivalent | note |
|---|---|---|
| open?: boolean | missing: open state is internal (`create_signal(false)` in `headless::overlays::dropdown_menu`) | no controlled/default open in styled or headless; no way to open it programmatically |
| defaultOpen?: boolean | missing | menu always starts closed |
| onOpenChange?: (open) => void | missing | closest: `on_select` of each item runs when an item is activated (menu closes first) |
| children?: JSX.Element | ctor args `trigger` + `entries` | |
| className?: string | `.build().class("..")` | applies to the wrapper (the trigger el with the layer child), not to the panel |

Trigger (VoidDropdownMenuTriggerProps):

| TS prop | Rust equivalent | note |
|---|---|---|
| children?: JSX.Element | ctor arg 1 `trigger: impl Into<El>` | typically `button("Options").variant(Variant::Outline)`; styled overrides its press handler to toggle |

Content (VoidDropdownMenuContentProps):

| TS prop | Rust equivalent | note |
|---|---|---|
| children?: JSX.Element | ctor arg 2 `entries: Vec<MenuEntry>` | |
| width?: SizingUnit | missing | panel is content-sized; closest: `min_width` |
| minWidth?: number (default 128) | `DropdownMenu::min_width(self, w: f32)` | default 128.0 |
| maxHeight?: number (default 320) | missing | fixed `max_height(320.0)` in styled; for another value use `headless::overlays::dropdown_menu` with your own `render_panel` |
| sideOffset?: number (default 4) | missing | fixed gap 4.0 (headless `dropdown_menu` also hardcodes Placement::Below, Alignment::Start, gap 4.0) |
| className?: string | missing on the panel | see root |

Item (VoidDropdownMenuItemProps):

| TS prop | Rust equivalent | note |
|---|---|---|
| onSelect?: () => void | `MenuEntry::item(label, on_select: impl Fn() + 'static)` | closure takes no args |
| variant?: "default" \| "destructive" | `MenuEntry::destructive(self)` | red text and tinted highlight |
| disabled?: boolean | `MenuEntry::disabled(self)` | static bool, not reactive; skipped by navigation |
| inset?: boolean | missing | no left indent variant; workaround: custom `render_item` via `headless::overlays::dropdown_menu` |
| children?: JSX.Element | ctor arg `label: &str` | text only |
| (new in Rust) shortcut hint | `MenuEntry::shortcut(self, s: &str)` | display only |

Separator: `MenuEntry::Separator` (no props; TS `VoidDropdownMenuSeparator()` had none).

Label (VoidDropdownMenuLabelProps):

| TS prop | Rust equivalent | note |
|---|---|---|
| children?: JSX.Element | `MenuEntry::label(text: &str)` | text only |
| inset?: boolean | missing | see Item.inset |

Render context (TS `useDropdownMenuContext(): {open, setOpen, toggle, close}`) -> `headless::overlays::MenuCtx { open: Rc<dyn Fn()->bool>, ix: Ix }` (trigger render closure of headless `dropdown_menu`; no setOpen/toggle/close) and `MenuItemCtx { highlighted: Rc<dyn Fn()->bool>, disabled: bool }`. Styled does not expose either.

---

### VoidPopover -> `styled::popover`
`styled::popover(open: impl Into<Model<bool>>, trigger: impl Into<El>, content: impl Fn() -> El + 'static) -> Popover` ; `Popover::build(self) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| open: boolean | ctor arg 1 `open: impl Into<Model<bool>>` | `Model::local(false)`, `Model::bound(sig)`, `Signal<bool>.into()`, `Model::controlled(get, set)` |
| onOpenChange: (open) => void | different: `Model::controlled(get, \|v\| ..)` or `Model::bound(sig).on_change(\|v: &bool\| ..)` | styled itself toggles on trigger press (`ctx.toggle`), and closes on outside press / Escape via `open.set(false)` (TS trigger had to call onOpenChange itself) |
| trigger: JSX.Element | ctor arg 2 `trigger: impl Into<El>` | styled adds `on_press(toggle)` to it |
| children: JSX.Element | ctor arg 3 `content: impl Fn() -> El + 'static` | built each time it opens |
| placement?: "top"\|"bottom"\|"left"\|"right" | `Popover::placement(self, p: Placement)` | top=`Placement::Above`, bottom=`Below` (default), left=`Left`, right=`Right`; flips near frame edge; alignment fixed `Alignment::Start` |
| offset?: number (default 4) | missing | fixed gap 4.0 in styled; headless `popover_with(open, placement, align, gap, opts, render_trigger, content)` takes `gap: f32` and `Alignment` |
| width?: SizingUnit | `Popover::width(self, w: f32)` | px only (`Option<f32>`); no `"100%"`/grow |
| className?: string | missing on panel | `build().class(..)` hits the trigger wrapper, not the panel; custom panel via `headless::overlays::popover_with` |
| modal?: boolean (default true) | different: `Popover::trap_focus(self)` | opt-in (default off) focus trap: focus moves in, Tab cycles inside, returns to trigger on close. Background interaction is not blocked (an outside press closes it) |
| (new in Rust) | `Popover::close_on_outside(self, on: bool)`, `Popover::close_on_escape(self, on: bool)` | default true each; covers TS `modal` dismissal semantics |
| PopoverTriggerContext {open, toggle} | `headless::overlays::PopoverCtx { open: Rc<dyn Fn()->bool>, toggle: Rc<dyn Fn()>, close: Rc<dyn Fn()> }` | only in headless `popover`/`popover_with` `render_trigger` closure |

---

### VoidTooltip -> `styled::tooltip`
`styled::tooltip(trigger: impl Into<El>, label: &str) -> Tooltip` ; `Tooltip::build(self) -> El`
(Do not confuse with `vexart_rs::tooltip(el, label)` = `widgets::tooltip`, an unstyled variant with fixed 400 ms.)

| TS prop | Rust equivalent | note |
|---|---|---|
| content: string | ctor arg 2 `label: &str` | copied to `String`; not reactive |
| children: JSX.Element | ctor arg 1 `trigger: impl Into<El>` | |
| showDelay?: number (ms, styled default 500) | `Tooltip::delay(self, d: std::time::Duration)` | default `Duration::from_millis(500)` |
| hideDelay?: number | missing | hides immediately on pointer leave |
| disabled?: boolean | missing | workaround: conditionally wrap (`if on { tooltip(t, l).into() } else { t }`) |
| placement?: "top"\|"bottom"\|"left"\|"right" | `Tooltip::placement(self, p: Placement)` | default `Placement::Above` (TS top); alignment fixed Center |
| offset?: number (default 4) | missing | fixed gap 4.0 (headless `tooltip(trigger, delay, placement, gap: f32, content)` takes it) |
| className?: string | missing | `build().class(..)` hits the trigger, not the bubble |

---

### createVoidToaster (VoidToasterOptions) -> `styled::toaster`
`styled::toaster() -> VoidToaster` (struct `VoidToaster { pub inner: headless::overlays::Toaster }`, `#[derive(Clone)]`)
Mount `toaster.view()` once at the app root (TS: render `handle.Toaster()`).

VoidToasterOptions:

| TS prop | Rust equivalent | note |
|---|---|---|
| position?: ToastPosition (default "bottom-right") | missing in `styled::toaster()` (fixed `ToastPosition::BottomRight`) | workaround: `headless::overlays::Toaster::new(ToasterOpts { position: ToastPosition::TopCenter, ..})` + own render closure in `.view(\|t: &ToastData, dismiss: Rc<dyn Fn()>\| El)` (loses the Void look) or build `VoidToaster { inner }` yourself (the `inner` field is `pub`, but `VoidToaster::view` styling is fixed to the Void card and uses `inner`'s position, so `VoidToaster { inner: Toaster::new(ToasterOpts { position, gap: space::S2, padding: space::S4, ..Default::default() }) }.view()` gives Void look + custom position/limits) |
| maxVisible?: number (default 5) | same workaround: `ToasterOpts::max_visible: usize` | styled uses default 5 |
| defaultDuration?: number (ms, default 3000) | same workaround: `ToasterOpts::default_duration: Duration` | styled uses default 3000 ms |
| (gap, padding: fixed `space[2]`, `space[4]` in TS) | `ToasterOpts::gap: f32`, `ToasterOpts::padding: f32` | set to `space::S2` / `space::S4` in `toaster()` |

ToasterHandle -> `VoidToaster` methods:

| TS member | Rust equivalent | note |
|---|---|---|
| toast(input: ToastInput): number — string | `VoidToaster::toast(&self, message: &str) -> u32` | default variant |
| toast({message, variant?, description?}) | `VoidToaster::push(&self, message: &str, variant: ToastVariant, description: Option<&str>) -> u32` | `ToastVariant::{Default, Success, Error, Warning, Info}` (`headless::overlays`) |
| toast({duration?}) | `VoidToaster.inner.push(message, variant, description, duration: Option<Duration>) -> u32` | styled `push` always uses the default duration; `Duration::ZERO` = sticky |
| dismiss(id: number) | `VoidToaster::dismiss(&self, id: u32)` | |
| dismissAll() | `VoidToaster.inner.dismiss_all()` | not wrapped on `VoidToaster` |
| Toaster: () => JSX.Element | `VoidToaster::view(&self) -> El` | overlay-layer portal, pointer passes through empty areas |
| renderToast (headless option) | `headless::overlays::Toaster::view(render: impl Fn(&ToastData, Rc<dyn Fn()>) -> El + 'static)` | `ToastData { id: u32, message: String, variant: ToastVariant, duration: Duration, description: Option<String> }` |

---

### VoidTable -> `styled::table`
`styled::table(columns: Vec<Column>, rows: Vec<Vec<String>>, selected: Model<Option<usize>>) -> Table` ; `Table::build(self) -> El`
`Column` (`headless::collections`): `Column::new(key: &str, header: &str) -> Column`, `Column::width(self, w: f32) -> Column`, public fields `key: String, header: String, width: Option<f32>, align: TextAlign`.

| TS prop | Rust equivalent | note |
|---|---|---|
| columns: TableColumn[] ({key, header, width?: number\|"grow", align?}) | ctor arg 1 `columns: Vec<Column>` | `width: "grow"` = omit `.width()` (None grows); `width: n` = `.width(n)` |
| TableColumn.key | `Column::key` | identifier only; cells are positional (`rows[r][c]` follows `columns` order), not looked up by key |
| TableColumn.align | `Column::align: TextAlign` (struct field, no builder) | field exists but is not applied by `styled::table` / `headless::collections::table`: missing |
| data: Record<string, any>[] | ctor arg 2 `rows: Vec<Vec<String>>` | convert values to `String` yourself (TS did `String(v)`, null -> ""); missing cell -> "" |
| selectedRow?: number | ctor arg 3 `selected: Model<Option<usize>>` | TS -1 = none -> `None` |
| onSelectedRowChange?: (index) => void | `selected.on_change(impl Fn(&Option<usize>))` or `Model::controlled(get, set)` | fires on click and on Up/Down/Home/End |
| onRowSelect?: (index, row) => void | `Table::on_select(self, f: impl Fn(usize) + 'static)` | row index only (look the row up in your data); fires on click and Enter |
| showHeader?: boolean | missing | header row always rendered |
| striped?: boolean (default true) | `Table::striped(self, s: bool)` | default true |
| disabled?: boolean | `Table::disabled(self, d: impl IntoFlag)` | reactive via closure/signal |
| focusId?: string | missing | no focus ids; table is the focus stop (focusable el) |
| className?: string | `build().class("..")` | |
| renderHeader / renderCell / renderRow / renderTable (headless TableProps; not exposed by TS VoidTable) | `headless::collections::table(columns, rows, selected, disabled, on_select, render_header: Fn(&Column)->El, render_cell: Fn(&str,&Column,&RowCtx)->El, render_row: Fn(Vec<El>,&RowCtx)->El, render_table: FnOnce(Vec<El>)->El)` | |
| TableCellContext {selected, focused, rowIndex, rowProps} | `RowCtx { selected: Rc<dyn Fn()->bool>, focused: Rc<dyn Fn()->bool>, index: usize }` | `rowProps.onPress` is attached by `table` itself (no spreading) |

---

### VoidTabs -> `styled::tabs` (`TabsVariant`)
`styled::tabs(tabs: Vec<Tab>, active: impl Into<Model<usize>>) -> Tabs` ; `Tabs::build(self) -> El`
`Tab::new(label: &str, content: impl Fn() -> El + 'static) -> Tab` (`headless::collections`); only the active tab's content exists in the tree (rebuilt on activation). `enum TabsVariant { Default, Line }` (styled; derive Debug, Clone, Copy, PartialEq, Eq, Default).

| TS prop | Rust equivalent | note |
|---|---|---|
| activeTab: number | ctor arg 2 `active: impl Into<Model<usize>>` | `0usize.into()` / `Model::local(0)` (uncontrolled), `Model::bound(sig)` / `Signal<usize>.into()`, `Model::controlled(get, set)` |
| onTabChange?: (index) => void | `Model::on_change(impl Fn(&usize))` on the model, or `Model::controlled` | |
| tabs: TabItem[] ({label, content: () => JSX}) | ctor arg 1 `tabs: Vec<Tab>` | `Tab::new(label, \|\| El)`; `Tab { label: String, content: Rc<dyn Fn()->El> }` |
| variant?: "default" \| "line" (`TABS_VARIANT`) | `Tabs::variant(self, v: TabsVariant)` | `TabsVariant::Default` / `TabsVariant::Line`; the `TABS_VARIANT` const object is replaced by the enum |
| focusId?: string | missing | tab bar is the focus stop; Left/Right (and h/l) switch |
| className?: string | `build().class("..")` | applies to the outer container |
| TabRenderContext {active, focused, index, tabProps} | `headless::collections::TabCtx { active: Rc<dyn Fn()->bool>, hover: Signal<bool>, focused: Rc<dyn Fn()->bool> }` | only in headless `tabs(tabs, active, render_tab: Fn(&Tab,TabCtx)->El, render_bar: FnOnce(Vec<El>)->El, render_panel: FnOnce(El)->El, render_container: FnOnce(El,El)->El)`; `index` not provided (iterate yourself), `tabProps.onPress` attached automatically |

---

### VoidList -> `styled::list`
`styled::list(items: Vec<String>, selected: Model<Option<usize>>) -> List` ; `List::build(self) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| items: string[] | ctor arg 1 `items: Vec<String>` | static (taken by value; count fixed at build) |
| selectedIndex: number | ctor arg 2 `selected: Model<Option<usize>>` | TS -1 -> `None` |
| onSelectedChange?: (index) => void | `selected.on_change(impl Fn(&Option<usize>))` or `Model::controlled` | fires on arrows/jk/Home/End/Page and click |
| onSelect?: (index) => void | `List::on_select(self, f: impl Fn(usize) + 'static)` | Enter or click |
| disabled?: boolean | `List::disabled(self, d: impl IntoFlag)` | |
| focusId?: string | missing | list is the focus stop |
| width?: SizingUnit | `List::size(self, w: Dim, h: Dim)` | sets width and height together (`build().width(..)` for one) |
| height?: SizingUnit | `List::size(self, w: Dim, h: Dim)` | see above |
| renderItem / renderList (headless ListProps; not exposed by VoidList) | `headless::collections::list(count: usize, selected, disabled, on_select: Fn(usize), render_item: Fn(usize, ItemCtx)->El, render_list: FnOnce(Vec<El>)->El)` | |
| ListItemContext {selected, focused, index, itemProps} | `ItemCtx { selected: Rc<dyn Fn()->bool>, hover: Signal<bool>, focused: Rc<dyn Fn()->bool> }` | `index` is the closure's first arg; `itemProps.onPress` attached automatically; `hover` is new (replaces `hoverStyle`) |

---

### VoidVirtualList -> `styled::virtual_list`
`styled::virtual_list(count: impl Fn() -> usize + 'static, item_height: f32, height: f32, selected: Model<Option<usize>>, render_item: impl Fn(usize) -> El + 'static) -> El` (a free fn returning `El`, no builder)

| TS prop | Rust equivalent | note |
|---|---|---|
| items: T[] | ctor arg 1 `count: impl Fn() -> usize` | reactive count; items are not passed: the caller indexes its own data in `render_item(i)` |
| itemHeight: number | ctor arg 2 `item_height: f32` | |
| height: SizingUnit | ctor arg 3 `height: f32` | px only; `"grow"`/`"100%"` (viewport height read from layout) missing: pass a fixed px height |
| width?: SizingUnit (default grow) | missing on the fn | built wrapper fills the parent; set `virtual_list(..).width(px(..))` on the returned `El` |
| overscan?: number (default 5) | missing: fixed 3 in styled | `headless::collections::VirtualOpts { item_height, height, overscan }` via headless `virtual_list` |
| renderItem: (item, index, ctx) => JSX | ctor arg 5 `render_item: impl Fn(usize) -> El` | no `item` and no ctx: styled wraps each row with selected/hover background itself |
| selectedIndex?: number | ctor arg 4 `selected: Model<Option<usize>>` | -1 -> `None` |
| onSelect?: (index) => void | missing in styled (hardcoded no-op) | closest: `selected.on_change(impl Fn(&Option<usize>))`, or headless `virtual_list(count, VirtualOpts, selected, on_select: Fn(usize), render_item: Fn(usize, ItemCtx)->El)` |
| keyboard?: boolean (default true) | missing | keys (arrows/jk/Page/Home/End) always on |
| focusId?: string | missing | |
| VirtualListItemContext {selected, highlighted, hovered, index} | `ItemCtx { selected: Rc<dyn Fn()->bool>, hover: Signal<bool>, focused: Rc<dyn Fn()->bool> }` (headless only) | no separate `highlighted` (selection is the highlight); `hovered` = `hover`; `index` = closure arg |

---

### VoidScrollView -> `styled::scroll_view`
`styled::scroll_view() -> ScrollView` ; `ScrollView::build(self) -> El` (the built `El` is the scrolling box: `scroll_y`, `focusable`, themed scrollbar thumb)

| TS prop | Rust equivalent | note |
|---|---|---|
| ref?: (handle: ScrollHandle) => void | different: `let h = scroll::ScrollHandle::new(); h.attach(scroll_view()...build())` | `ScrollHandle` (`vexart_rs::scroll`): `scroll_to(x: f32, y: f32)`, `scroll_by(dx, dy)`, `scroll_into_view(pad: f32)`, signals `x()`, `y()`, `max_x()`, `max_y()` (`ReadSignal<f32>`); no `contentHeight`/`viewportHeight` fields (derive from `max_y`) |
| width?: SizingUnit | `ScrollView::size(self, w: Dim, h: Dim)` | sets both |
| height?: SizingUnit | `ScrollView::size(self, w: Dim, h: Dim)` | |
| scrollX?: boolean | missing on builder | `build().scroll_x()` (replaces overflow: horizontal only); both axes: `build().overflow([Overflow::Scroll, Overflow::Scroll])` |
| scrollY?: boolean (styled default true) | missing on builder (always vertical) | `build().overflow([..])` to change |
| scrollSpeed?: number | `El::scroll_speed(self, lines: f32)` on `build()` | lines per wheel tick (default 1); capped by `AppConfig::scroll_speed` |
| showScrollbar?: boolean | `El::scrollbar(self, c: impl IntoReactive<Color>)` on `build()` | transparent colour hides it; styled sets `theme.border` |
| scrollbarTrackColor?: color | missing | only a thumb is drawn, no track |
| scrollbarThumbColor?: color | `El::scrollbar(self, c: impl IntoReactive<Color>)` on `build()` | overrides styled thumb colour |
| direction?: "row" \| "column" | missing on builder | `build().row()` (default column) |
| padding?: number | `ScrollView::padding(self, p: f32)` | |
| paddingX?: number | missing on builder | `build().padding_xy(x: f32, y: f32)` (overrides `padding`) |
| paddingY?: number | missing on builder | `build().padding_xy(x, y)` |
| gap?: number | `ScrollView::gap(self, g: f32)` | |
| alignX?: "left"\|"right"\|"center" | missing on builder | `build().align(Align::{Start,Center,End})` in a column (cross axis) |
| alignY?: "top"\|"bottom"\|"center" | missing on builder | `build().justify(Justify::{Start,Center,End})` in a column (main axis) |
| children?: JSX.Element | `ScrollView::child(self, c: impl Into<El>)`, `ScrollView::children(self, c: impl IntoChildren)` | |
| (headless backgroundColor/cornerRadius/borderColor/borderWidth) | fixed `theme.secondary` bg, `radius::MD`, 1px `theme.input` border | override on `build()`: `.bg(..)`, `.radius(..)`, `.border(Border{..})` |
| (headless) `headless::collections::scroll_view(scrollbar: Option<Color>, content: El) -> El` | | unstyled equivalent |

---

### VoidCode -> `styled::code`
`styled::code(content: impl Fn() -> String + 'static) -> Code` ; `Code::build(self) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| content: string | ctor arg `content: impl Fn() -> String + 'static` | reactive closure (read inside; recomputes tokens when it changes) |
| language?: string | `Code::language(self, l: &str)` | passed to the highlighter |
| highlighter?: Highlighter | `Code::highlighter(self, h: headless::code::Highlighter)` | `Highlighter = Rc<dyn Fn(&str, Option<&str>) -> Vec<Vec<Token>>>`, `Token { text: String, color: Option<Color> }` (None = theme fg); synchronous |
| width?: SizingUnit | `Code::width(self, w: Dim)` | default `Dim::Auto` |
| height?: SizingUnit | `Code::height(self, h: Dim)` | default `Dim::Auto` |
| lineNumbers?: boolean | `Code::line_numbers(self, on: bool)` | default false |
| streaming?: boolean | `Code::streaming(self, on: bool)` | plain text first, highlight 150 ms after content settles |
| theme?: Partial<CodeTheme> | missing in styled (theme fixed to card/foreground/muted-foreground, `radius::MD`, `space::S3`) | use `headless::code::code(content, CodeOpts { language, highlighter, line_numbers, streaming, width, height, theme: CodeTheme { bg: Paint, fg: Paint, line_number_fg: Paint, radius: f32, padding: f32 } })`; `Paint = Rc<dyn Fn()->Color>`-style (`headless::inputs::Paint`) |

### VoidMarkdown -> `styled::markdown`
`styled::markdown(content: impl Fn() -> String + 'static) -> Markdown` ; `Markdown::build(self) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| content: string | ctor arg `content: impl Fn() -> String + 'static` | reactive; a change rebuilds all blocks (keyed by whole content) |
| highlighter?: Highlighter | `Markdown::highlighter(self, h: Highlighter)` | for fenced code blocks |
| width?: SizingUnit | `Markdown::width(self, w: Dim)` | default `pct(100.0)` |
| streaming?: boolean | `Markdown::streaming(self, on: bool)` | |
| theme?: Partial<MarkdownTheme> | missing in styled (fixed Void theme) | use `headless::markdown::markdown_view(&parse_markdown(&src), &MarkdownTheme{..}, highlighter: Option<Highlighter>, streaming: bool, width: Dim) -> El`; fields snake_case: `fg, muted, heading, link, bold, italic, code_fg, code_bg, code_block_bg, blockquote_border, list_bullet, table_bg, table_header, hr (TS hrColor), del`, all `Paint` |
| tokenizer?: MarkdownTokenizer | removed | built-in pulldown-cmark parser (`headless::markdown::parse_markdown(&str) -> Vec<Block>`); token model differs from `marked`, no injection |

### VoidDiff -> `styled::diff`
`styled::diff(text: &str) -> Diff` ; `Diff::build(self) -> El`

| TS prop | Rust equivalent | note |
|---|---|---|
| diff: string | ctor arg `text: &str` | copied once at build: NOT reactive (rebuild the element, e.g. inside `each`/`show`, when the diff changes) |
| showLineNumbers?: boolean | `Diff::line_numbers(self, on: bool)` | default true |
| width?: SizingUnit | `Diff::width(self, w: Dim)` | default `pct(100.0)` |
| theme?: Partial<DiffTheme> | missing in styled (fixed) | use `headless::diff::diff_view(&parse_diff(text), line_numbers: bool, width: Dim, &DiffTheme{..})`; fields `fg, muted, bg, radius, added_bg, removed_bg, context_bg, added_sign, removed_sign, line_number_fg, line_number_bg, header_bg, header_fg, line_padding` (Paint or Color) |
| children?: (line: DiffLine) => JSX | missing | custom line renderer unsupported; workaround: `headless::diff::parse_diff(&str) -> Vec<DiffLine>` and build rows yourself. `DiffLine { kind: LineType, content: String, old: Option<u32>, new: Option<u32> }` (TS `type, oldLineNum, newLineNum`), `LineType::{Context, Added, Removed, Header}`; `diff_stats(&[DiffLine]) -> DiffStats { added, removed, total }` |

---

#### Gaps (this part, detail)

- VoidDialog: `onClose` (no callback; use `Model::on_change`/`controlled` and watch for false); `className` on the panel; Dialog.Overlay options other than the fixed backdrop (use `headless::overlays::dialog` + `DialogOpts`); Title/Description take text only, not arbitrary children.
- VoidDropdownMenu: `open`/`defaultOpen`/`onOpenChange` (open state internal; cannot open programmatically or observe open/close); Content `width`, `maxHeight` (fixed 320), `sideOffset` (fixed 4), placement; Item/Label `inset`; Item/Label children limited to a `&str`; `className`. Workaround: headless `dropdown_menu` with own render closures (still no controlled open).
- VoidPopover: `offset` (fixed 4); `modal` default-true semantics (trap focus is opt-in via `trap_focus()`, background not blocked); `width` px only; `className` on panel; alignment fixed Start.
- VoidTooltip: `hideDelay`, `disabled` (wrap conditionally), `offset` (fixed 4), `className`; label is a static `&str`.
- createVoidToaster: `position`, `maxVisible`, `defaultDuration` (use `VoidToaster { inner: Toaster::new(ToasterOpts{..}) }`); per-toast `duration` only via `toaster.inner.push(.., Some(Duration))`; `dismissAll` only via `inner.dismiss_all()`.
- VoidTable: `showHeader`; `focusId`; `className`; `Column.align` (field exists, not rendered); `data` as `Record` (positional `Vec<Vec<String>>`, no key lookup); `onRowSelect` gets index only (no row).
- VoidTabs: `focusId`; `className` is on `build()` only; `TabRenderContext.index` absent from `TabCtx`.
- VoidList: `focusId`; custom item rendering only via headless `list`; `width`/`height` set together via `size()`.
- VoidVirtualList: `items` (count closure instead), item/ctx not passed to render fn, `height` other than px (no "grow"/"100%"), `width` prop (use `.width()` on result), `overscan` (fixed 3), `onSelect` (no-op in styled), `keyboard` toggle, `focusId`, `highlighted` vs `selected` distinction.
- VoidScrollView: `scrollX`, `scrollY` toggles, `direction`, `paddingX`/`paddingY`, `alignX`/`alignY`, `scrollbarTrackColor` (no track; only thumb), `showScrollbar` bool (use transparent thumb), `scrollSpeed` (all doable via `El` methods on `build()`, except track colour); `ref` is `ScrollHandle::attach`; `ScrollHandle` has no `contentHeight`/`viewportHeight`.
- VoidCode: `theme` override (use headless `code` + `CodeOpts`); highlighter is synchronous.
- VoidMarkdown: `theme` override (use headless `markdown_view`); `tokenizer` injection (removed; fixed pulldown-cmark parser).
- VoidDiff: `theme` override and `children` line renderer (use headless `parse_diff`/`diff_view`); `diff` text is not reactive.
- All components: `className` prop has no builder method (use `.build().class("..")`, which targets the root element only).

Coverage: 13 TS components (VoidDialog, Title, Description, Footer, VoidDropdownMenu with Trigger/Content/Item/Separator/Label counted as 1 compound, VoidPopover, VoidTooltip, createVoidToaster, VoidTable, VoidTabs, VoidList, VoidVirtualList, VoidScrollView, VoidCode, VoidMarkdown, VoidDiff) with ~125 prop/member rows.
