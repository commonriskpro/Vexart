# className (TS) vs `El::class` (Rust) — token table

Sources: TS = `git show 0b1c4cc:packages/app/src/styles/class-name.ts` (+ `theme-resolver.ts`, `packages/styled/src/theme/theme.ts` `voidThemeTokenResolver`, `packages/engine/src/ffi/node-types.ts` `resolveProps`, `flex-sync-style.ts`, `text-layout.ts`). Rust = `native/vexart-rs/src/framework/class.rs` (read in full; the real parser is `parse_token` / `parse_valued` / `color`). Rust paths below are relative to `native/vexart-rs/src/`.

Legend for the Rust column: `yes` = same tokens, same result; `different` = token accepted but the result differs from TS; `no` = token is unknown to Rust (goes to `diagnostics()`, silently ignored by `class`).

Row counting rule: one row per token pattern (a pattern like `p-{n}` is one row, not one per value). Counts are at the bottom (section 4).

## Gaps (TS tokens Rust `class` does not accept or gets wrong), ranked by likelihood an app uses them

Already fixed on this branch (rows below say `yes`): `leading-*` multiples, `shadow*`, `z-N`, `flex-auto/initial/none`, `grow-0`, `shrink`, `w-grow`/`h-grow`, `border-1/4/8`, `primary-hover`, `ring-subtle`.

Rank is by how common the utility is in the TS showcase/styled-style code and in Tailwind-style apps.

1. **`items-*` / `justify-*` swap meaning in column containers (silent, `different`).** TS maps `items-*` to `alignY` and `justify-*` to `alignX` (`syncAlign` in `flex-sync-style.ts`: for `direction: "column"` it sets justifyContent from `alignY` and alignItems from `alignX`). So in TS `flex items-center` centres **vertically** and `flex justify-center` centres **horizontally**, in either direction (screen axes). Rust `class` maps `items-*` to `El::align` (cross axis) and `justify-*` to `El::justify` (main axis), i.e. CSS semantics. Rows are identical; **columns (`flex`, `flex-col`, the TS default) are swapped**. A ported `flex items-center justify-center` still centres both ways, but `flex items-center` alone now centres horizontally instead of vertically. Port by hand: swap the two for column parents.
4. **`transition`, `transition-{all,colors,opacity,transform,none}`, `duration-{75,100,150,200,300,500,700,1000}` (`no`).** Very common in styled components. No class equivalent; Rust animation is explicit: `anim::create_transition(initial, TransitionConfig)` / `create_spring` driving a reactive prop.
5. **`hover:`/`focus:`/`active:` on anything except `bg-*`, `border-<colour>`, `text-<colour>` (`no`).** TS applies the state to `hover:rounded-*`, `hover:border-<width>`, `hover:opacity-*`, `hover:glow-*`, `hover:backdrop-*` (and silently applies *every other* state-prefixed token, e.g. `hover:p-4`, to the **base** style — a TS quirk, not a feature). Rust returns `None` for any state-prefixed non-colour token, so it is reported as unknown. Rust has only `hover_/focus_/active_` `bg`, `border`, `color`, plus `hover_glow`/`focus_glow`/`active_glow`, `hover_ring`/`focus_ring`.
6. **`border-{t,b,l,r}` and `border-{t,b,l,r}-{0,1,2,4,8,[n]}` (`no`).** Rust `class` accepts `border`, `border-0/1/2/4/8` and `border-[n]` only. Per-side: `.border_top(width, color)`, `.border_bottom`, `.border_left`, `.border_right`, `.border_sides(Some([t,r,b,l]))`.
7. **`rounded-{t,b,l,r,tl,tr,bl,br}[-size]` (`no`).** Rust: `.radii([tl, tr, br, bl])`.
10. **`gap-x-{n}`, `gap-y-{n}` (`no`).** No flex column/row gap builder; `.gap(f)` is uniform. For grid containers `.grid_gap(column, row)`.
12. **`grid`, `grid-cols-{1..12}`, `col-span-{1..12}` (`no`).** `.grid_columns(vec![fr(1.0); n])` (`grid::fr`, or `repeat(n, vec![fr(1.0)])`), `.col_span(n)`; also `grid_rows`, `grid_areas`, `grid_gap`, etc.
13. **`glow-{ring,destructive,success,ambient,primary,none}` (`no`).** `.glow(Some(Glow{radius,color,intensity}))`; state forms `hover_glow` / `focus_glow` / `active_glow`; `.focus_ring(color, width, offset)`.
14. **`backdrop-blur[-{none,xs,sm,md,lg,xl,2xl,3xl}]`, `backdrop-brightness-N`, `-contrast-N`, `-saturate-N`, `-grayscale[-N]`, `-invert[-N]`, `-sepia[-N]`, `-hue-rotate-N` (`no`).** `.backdrop_blur(radius)` (TS scale: none 0, xs 4, sm 8, md 12, lg 16, xl 24, 2xl 40, 3xl 64; bare `backdrop-blur` = 8) or `.backdrop(Some(BackdropFilter{..}))` (struct has a `blur` field and `BackdropFilter::IDENTITY`; read `style.rs` for the other field names before use).
15. **`text-left/center/right` (`different`).** TS sets `alignX` (box alignment of content); Rust sets `El::text_align`.
16. **`truncate` (`different`).** TS: `whiteSpace nowrap` + `wordBreak keep-all`; Rust: `nowrap(true).ellipsis(true)` (adds an ellipsis TS does not).
19. **Colour edge forms (`no`):** `[#rgba]` (4-digit hex; `style::hex` accepts only 3/6/8), and fractional alpha `/12.5` (Rust parses `u8`).
20. **`layer` (`no`).** TS retained-layer flag; no `layer` builder found in `ui.rs` (Rust retains layers automatically). Nothing to port.
21. **`createStyles` ids (`no`).** See section 3.
22. **Theme tokens without the `styled` cargo feature (`no`).** `token_color` is `#[cfg(feature = "styled")]`; without that feature `bg-card`, `text-muted-foreground`, `border-border` etc. are unknown.
23. **Tokens only Rust has** (no TS equivalent): `flex-wrap`, `hidden`, `overflow-hidden`, `whitespace-nowrap` (see section 2).

## 1. Full TS token table

State prefixes `hover:`, `active:`, `focus:` are listed once in section 2; this table lists base forms. `{n}` = a number (spacing: n*4 px, rounded; `0` = 0; `px` = 1 px; `[n]` / `[npx]` = literal px). `{c}` = a colour (see colour rows).

### 1a. Layout / flex / grid

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `flex` | direction column (NOT row) | yes | `.column()` |
| `flex-col` | direction column | yes | `.column()` |
| `flex-row` | direction row | yes | `.row()` |
| `flex-1` | grow 1, shrink 1, basis 0 | yes | `.flex(1.0)` |
| `flex-auto` | grow 1, shrink 1 | yes | `.grow(1.0).shrink(1.0)` |
| `flex-initial` | grow 0, shrink 1 | yes | `.grow(0.0).shrink(1.0)` |
| `flex-none` | grow 0, shrink 0 | yes | `.grow(0.0).shrink(0.0)` |
| `grow` | flexGrow 1 | yes | `.grow(1.0)` |
| `grow-0` | flexGrow 0 | yes | `.grow(0.0)` |
| `shrink` | flexShrink 1 | yes | `.shrink(1.0)` |
| `shrink-0` | flexShrink 0 | yes | `.shrink(0.0)` |
| `grid` | layout grid | no | `.grid_columns(..)` (a grid is created on first grid call) |
| `grid-cols-{1..12}` | N equal `1fr` columns | no | `.grid_columns(vec![fr(1.0); n])` (`grid::fr`) |
| `col-span-{1..12}` | grid column span | no | `.col_span(n)` |
| `items-start` | alignY top | different (axis swap in column parents, see Gaps #1) | `.align(Align::Start)` / `.justify(Justify::Start)` depending on direction |
| `items-center` | alignY center | different (same) | `.align(Align::Center)` / `.justify(Justify::Center)` |
| `items-end` | alignY bottom | different (same) | `.align(Align::End)` / `.justify(Justify::End)` |
| `items-stretch` | alignY stretch | different (same) | `.align(Align::Stretch)` |
| `justify-start` | alignX left | different (same) | `.justify(Justify::Start)` / `.align(Align::Start)` |
| `justify-center` | alignX center | different (same) | `.justify(Justify::Center)` / `.align(Align::Center)` |
| `justify-end` | alignX right | different (same) | `.justify(Justify::End)` / `.align(Align::End)` |
| `justify-between` | alignX space-between | different (same) | `.justify(Justify::SpaceBetween)` |
| `justify-around` | alignX space-around | different (same) | `.justify(Justify::SpaceAround)` |
| `justify-evenly` | alignX space-evenly | different (same) | `.justify(Justify::SpaceEvenly)` |
| `z-{n}` | zIndex n (integer) | yes | `.z(n)` |
| `layer` | retained layer flag | no | none (Rust retains layers automatically) |

### 1b. Spacing

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `p-{n}` / `p-px` / `p-[n]` | padding all | yes | `.padding(f)` |
| `px-{n}` `py-{n}` | padding x / y | yes | `.padding_xy(x, y)` |
| `pt-{n}` `pr-{n}` `pb-{n}` `pl-{n}` | padding per side | yes | `.padding_sides([t, r, b, l])` |
| `m-{n}` (+ `px`, `[n]`) | margin all | yes | `.margin(f)` |
| `mx-{n}` `my-{n}` | margin x / y | yes | `.margin_xy(x, y)` |
| `mt-{n}` `mr-{n}` `mb-{n}` `ml-{n}` | margin per side | yes | `.margins([t, r, b, l])` |
| `gap-{n}` (+ `px`, `[n]`) | gap both axes | yes | `.gap(f)` |
| `gap-x-{n}` | columnGap | no | none for flex; grid: `.grid_gap(column, row)` |
| `gap-y-{n}` | rowGap | no | none for flex; grid: `.grid_gap(column, row)` |

Note: negative values (`-m-4`) are unsupported in both. Rust `spacing` also accepts fractional `{n}` such as `1.5` (-> 6 px, rounded), as TS does.

### 1c. Size

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `w-{n}` / `h-{n}` / `w-px` / `w-[n]` | fixed px | yes | `.width(px(f))` / `.height(px(f))` |
| `w-full` / `h-full` | 100% | yes | `.width(pct(100.0))` |
| `w-[50%]` / `h-[50%]` | percent | yes | `.width(pct(50.0))` |
| `w-fit` / `h-fit` | fit-content | different (Rust maps to `Dim::Auto`; `auto` is also accepted by Rust but not by TS) | `.width(style::Dim::Auto)` |
| `w-grow` / `h-grow` | grow to fill parent | yes | `.width(style::grow())` / `.height(style::grow())` |
| `min-w-{n}` `min-h-{n}` `max-w-{n}` `max-h-{n}` (+ `px`, `[n]`) | min/max px (no `full`) | yes | `.min_width(f)` `.min_height(f)` `.max_width(f)` `.max_height(f)` |

### 1d. Border / radius

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `border` | 1 px border | yes | `.border(Border{width:1.0,..})` |
| `border-{0,2}` | width 0 / 2 | yes | `.border(..)` |
| `border-{1,4,8}` | width 1 / 4 / 8 | yes | `.border(Border{width, color})` |
| `border-[n]` / `border-[npx]` | literal width | yes | `.border(..)` |
| `border-{c}` | border colour (checked before width) | yes | `.border(Border{color,..})` |
| `border-t` `border-b` `border-l` `border-r` | 1 px per-side | no | `.border_top(w, color)` `.border_bottom` `.border_left` `.border_right` |
| `border-{t,b,l,r}-{0,1,2,4,8,[n]}` | per-side width | no | `.border_sides(Some([t, r, b, l]))` |
| `rounded` | md (8) | yes | `.radius(8.0)` |
| `rounded-{none,sm,md,lg,xl,2xl,full}` | 0 / 6 / 8 / 10 / 14 / 18 / 9999 | yes | `.radius(f)` |
| `rounded-[n]` | literal px | yes | `.radius(f)` |
| `rounded-{t,b,l,r,tl,tr,bl,br}` and `...-{size}` / `-[n]` | per-corner (default md) | no | `.radii([tl, tr, br, bl])` |

### 1e. Colour (apply to `bg-`, `border-`, `text-`)

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `bg-{c}` | backgroundColor | yes | `.bg(color)` |
| `text-{c}` | text colour (after font-size match fails) | yes | `.color(color)` |
| `{c}`: `[#rgb]` `[#rrggbb]` `[#rrggbbaa]` | arbitrary hex | yes | `style::hex("#..")` |
| `{c}`: `[#rgba]` (4 digits) | arbitrary hex with alpha | no | `style::hex` rejects 4 digits; use 8 digits |
| `{c}`: `black` `white` `transparent` | fixed colours | yes | `rgba(0x000000ff)` etc. |
| `{c}`: theme `background` `foreground` `card` `card-foreground` `popover` `popover-foreground` `primary` `primary-foreground` `secondary` `secondary-foreground` `muted` `muted-foreground` `accent` `accent-foreground` `destructive` `destructive-foreground` `border` `input` `ring` (19) | Void theme tokens | yes (only with the `styled` feature; reactive to theme switches) | `theme::now().<field>` |
| `{c}`: `primary-hover` | Void token | yes | `theme::now().primary_hover` |
| `{c}`: `ring-subtle` | Void token | yes | `theme::now().ring_subtle` |
| `{c}`: Tailwind palette `zinc` `slate` `neutral` `red` `amber` `emerald` `blue` `violet` x `50 100 200 ... 900 950` (8 x 11 = 88) | fixed palette | yes | `rgba(0x..)` |
| `{c}/{0..100}` | alpha, e.g. `bg-card/50`, `border-white/10` | yes (integer 0..=100 only; TS also accepts decimals like `/12.5`) | `Color::rgba(r,g,b,a)` |

Colour resolution order is the same in both (arbitrary hex, theme token, black/white/transparent, palette); with a custom `ThemeTokenResolver` TS tokens could be anything, Rust only knows the 19 listed fields.

### 1f. Typography

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `text-{xs,sm,base,lg,xl,2xl,3xl,4xl}` | font size 10 / 12 / 14 / 16 / 20 / 24 / 30 / 36 | yes | `.size(f)` |
| `text-[n]` / `text-[npx]` | literal font size | yes | `.size(f)` |
| `font-{normal,medium,semibold,bold}` | weight 400 / 500 / 600 / 700 | yes | `.weight(w)` |
| `leading-{none,tight,snug,normal,relaxed,loose}` | 1 / 1.25 / 1.375 / 1.5 / 1.625 / 2 x font size | yes (multiple of the final font size, resolved after the whole token list) | `.line_height(size * 1.5)` |
| `leading-{3..10}` | n*4 px | yes | `.line_height(n as f32 * 4.0)` / `leading-[n]` |
| `leading-[n]` / `leading-[npx]` (> 0) | px (TS: values <= 4 are a multiplier) | yes (<= 4 is a multiple of the font size, as in TS) | `.line_height(f)` |
| `text-left` `text-center` `text-right` | TS: alignX; Rust: text align | different | `.text_align(TextAlign::Left/Center/Right)` |
| `truncate` | nowrap + keep-all | different (Rust: nowrap + ellipsis) | `.nowrap(true)` |
| `italic` / `not-italic` | font style | yes | `.italic(bool)` |

### 1g. Effects / interaction / misc

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `opacity-{n}` | n/100 clamped 0..1 (any finite n) | yes | `.opacity(f)` |
| `shadow` (=md) `shadow-{xs,sm,md,lg,xl}` `shadow-none` | box shadow from theme | yes (needs feature `styled`) | `.shadows(&[BoxShadow])` / `.shadow(Some(..))` |
| `glow-{ring,destructive,success,ambient,primary}` `glow-none` | glow from theme | no | `.glow(Some(Glow{..}))`, `focus_glow`, `hover_glow` |
| `backdrop-blur` (=8) `backdrop-blur-{none,xs,sm,md,lg,xl,2xl,3xl}` | blur 0/4/8/12/16/24/40/64 | no | `.backdrop_blur(f)` |
| `backdrop-brightness-{n}` `backdrop-contrast-{n}` `backdrop-saturate-{n}` | backdrop filter | no | `.backdrop(Some(BackdropFilter{..}))` |
| `backdrop-grayscale[-{n}]` `backdrop-invert[-{n}]` `backdrop-sepia[-{n}]` (bare = 100) | backdrop filter | no | `.backdrop(Some(BackdropFilter{..}))` |
| `backdrop-hue-rotate-{n}` | backdrop filter | no | `.backdrop(Some(BackdropFilter{..}))` |
| `overflow-scroll` `overflow-x-scroll` `overflow-y-scroll` | scrollX / scrollY | yes (via `Overflow::Scroll`, not via `.scroll_x()`/`.scroll_y()`) | `.overflow([..])`, `.scroll_x()`, `.scroll_y()` |
| `transition` `transition-{all,colors,opacity,transform}` | transition 150 ms (base only) | no | `anim::create_transition` |
| `transition-none` | transition 0 | no | none needed |
| `duration-{75,100,150,200,300,500,700,1000}` | transition ms (base only) | no | `anim::TransitionConfig` |
| `{createStyles id}` e.g. `_vs_card_1` | registered style object | no | a Rust fn returning a styled `El`, or a `const &str` class string |

### 1h. State variants

| TS token pattern | meaning | Rust `class` supports? | Rust equivalent builder if no/different |
|---|---|---|---|
| `hover:bg-{c}` `active:bg-{c}` `focus:bg-{c}` | state background | yes (resolved against the theme when `class` is applied, not reactive) | `.hover_bg` `.active_bg` `.focus_bg` |
| `hover:border-{c}` `active:` `focus:` | state border colour | yes (same caveat) | `.hover_border` `.active_border` `.focus_border` |
| `hover:text-{c}` `active:` `focus:` | TS: sets the BASE colour (quirk: `applyToTarget` is not used for `color`); Rust: state colour | different (Rust is the correct behaviour) | `.hover_color` `.active_color` `.focus_color` |
| `hover:border-{n}` `hover:rounded-*` `hover:opacity-*` `hover:glow-*` `hover:backdrop-*` | state-targeted in TS | no | `.hover_glow(..)`, `.hover_ring(..)`, `.focus_ring(..)`; width/radius/opacity/backdrop states have no builder in `ui.rs` |
| `hover:{any other token}` (`hover:p-4`, `hover:flex-row`, ...) | TS: applied to the BASE style (quirk) | no (Rust: unknown) | n/a |

Also: TS has no `sm:`/`md:`/`dark:`/`group-*`/`disabled:` variants; neither does Rust.

## 2. Tokens only Rust accepts (not in TS)

`flex-wrap` (`.wrap()`), `hidden` (`.hidden(true)`), `overflow-hidden`, `whitespace-nowrap` (`.nowrap(true)`), `auto` for `w-`/`h-`. TS had no class for these (props only).

## 3. Behaviour differences around className

| Topic | TS | Rust |
|---|---|---|
| Unknown tokens | `resolveClassName(cls, {unknownClass, onDiagnostic})`: `CLASS_NAME_UNKNOWN_BEHAVIOR` = `IGNORE` / `WARN` / `ERROR`. `ERROR` throws `Unsupported Vexart class: <tok>`, `WARN` does `console.warn`; every unknown also yields a `ClassNameDiagnostic{className, reason, suggestion}` and calls `onDiagnostic`. The app-level default was `WARN` (`defineConfig({styles:{unknownClass}})`, `mergeConfig` default `WARN`, `styles.className` default `true`) but the engine-registered resolver (`setClassNameResolver((cls) => resolveClassName(cls).props)`) passes no options, so in practice unknowns were **silent** at render time unless the app called `resolveClassName` itself with options. | `El::class` **always ignores** unknown tokens (no warn, no error, no config). Detect them explicitly with `framework::class::diagnostics(classes: &str) -> Vec<Diagnostic>` (`Diagnostic { token: String }`; no reason/suggestion). No `IGNORE/WARN/ERROR` enum, no `styles.unknownClass` / `styles.className` config. Typical use: `debug_assert!(class::diagnostics(S).is_empty())` in a test. |
| `style` prop | `style?: Partial<TGEProps>` merged over className, under direct props. | No such prop. Chain builder calls after `.class(..)`; later calls win. |
| `defaultStyle` prop | Lowest-precedence layer (used internally by element defaults and styled components). | None. Element defaults are builder defaults; put `.class("..")` first, overrides after. |
| `classOverride` prop | When true, className beats direct component props (styled components use it so user `className` overrides the component's own props). | None. Order of calls is the only mechanism: apply the component's own styling first, the user's class string last. |
| Merge order | Default path: `defaultStyle` < `className` < `style` < direct props. `classOverride` path: `defaultStyle` < direct props < `className` < `style`. `hoverStyle`/`focusStyle`/`activeStyle` merged key-by-key across the same layers; `backgroundColor` from className clears `gradient` in the classOverride path. | Strictly call order: `class` applies tokens left to right (later token wins), then any later builder call wins over it. Exception: border width and colour are resolved together after the loop (last `border-W` and last `border-{c}` each win, merged with the current border). A class `bg-*` does not clear a previously set `.gradient(..)`. |
| Caching | Module `Map` LRU, `MAX_CLASS_NAME_CACHE_SIZE = 2048`; **skipped** when options are passed; cleared automatically when the theme epoch or the resolver changes; `clearClassNameCache()`, `getClassNameCacheSize()`. | Thread-local `HashMap<String, Rc<Parsed>>`, cap `class::MAX_CACHE = 2048` and the **whole cache is cleared** when full (not LRU eviction). Not cleared on theme change because theme tokens are stored as `Token(fn, alpha)` and read from the theme signal (reactive). `class::clear_cache()`, `class::cache_len()`. |
| Theme reactivity | Static: tokens resolve to a hex string at resolve time; cache invalidated by `getThemeVersion()`/`bumpThemeEpoch`. | Base `bg-`/`text-`/`border-` theme tokens are reactive closures (a theme switch repaints). `hover:`/`focus:`/`active:` colours are fixed `Color`s resolved with `theme::now()` (untracked) when `class` runs, so they do not follow a later theme switch. Requires the `styled` feature. |
| `createStyles` | `createStyles({card:{padding:24, backgroundColor:"#171717"}})` returns `{card: "_vs_card_1"}`; the id is used as a class token and `Object.assign`ed over props (values captured eagerly; composable with utilities). | No equivalent. Replace with a plain Rust function `fn card(el: El) -> El { el.padding(24.0).bg(..) }` or a `const` class string. |
| Theme token resolver | `ThemeTokenResolver{getColor, fontSizes, fontWeights, radii, shadows, glows, spacePx, getThemeVersion}`, registered with `setThemeTokenResolver(voidThemeTokenResolver)` (done at startup by the `vexart` barrel). Lets a design system add colours, scales, shadows and glows to className. | Not pluggable. Fixed tables in `class.rs` (font sizes, weights, radii, leading, palette) plus the 19 `Theme` colour fields in `token_color` (`styled` feature). The active theme is `theme::set_theme(Theme)` / `theme::now()`; `AppOptions.theme: ThemePreset::{Dark, Light}`. To support extra tokens you must edit `token_color`/`radius_of` etc. (no hook). Spacing unit (`px` = 1) is fixed; `spacePx` override is gone. |
| `mergeClassNameProps(props, className)` | Returns `{...resolved, ...props}` (props win). | None. |
| `resolveClassName` result | Returns data (`props`, `diagnostics`). | `class` mutates an `El`; the only introspection is `diagnostics()`. |
| `VexartStyleProps` | `Partial<TGEProps>` type for style objects. | None; use `Style`/`TextStyle` via builders. |
| `Page` | `Page(props: TGEProps & {children})` = `<box width="100%" height="100%" {...props}>`, exported by `@vexart/app`. | No `Page` type in `framework`. Use the root `El` with `.width(pct(100.0)).height(pct(100.0))` (or `.width(grow()).height(grow())`) in your route function (`framework::router::route`). |
| State variants & non-colour props | `hover:rounded-lg`, `hover:opacity-50`, etc. supported; other state-prefixed tokens leak to the base style. | Only `bg`/`border`/`text` colours accept state prefixes; all others unknown. |
| Axis semantics for `items-*`/`justify-*` | Screen axes (see Gaps #1). | CSS main/cross axes. |

## 4. Counts

Section 1 has 88 TS token-pattern rows (state-variant rows included). Rust: 40 `yes`, 16 `different` (accepted but the result differs), 32 `no` (unknown to Rust). Rust accepts 56 of 88 patterns, 40 of them equivalently. Rust-only tokens (section 2): 4 (`flex-wrap`, `hidden`, `overflow-hidden`, `whitespace-nowrap`) plus `auto` size.
