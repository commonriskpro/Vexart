# Vexart — AI & LLM Technical Reference Manual
**Authoritative Machine-Readable Guide for AI Models, Autonomous Subagents, and Code Generators**

---

## 1. Context Primer & System Architecture

This document is the definitive technical manual for Large Language Models (LLMs), autonomous agents, and code generation systems building terminal applications with **Vexart**. 

Vexart is not a standard text-mode terminal library (such as `blessed` or `ink`), nor is it a web browser DOM. Vexart is a **pixel-native, GPU-accelerated terminal UI engine**. Applications are written in JSX using a SolidJS Universal Reconciler, laid out with sub-pixel precision using the Flexily engine (Flexbox & CSS Grid), and rasterized through native Rust/WGPU graphics pipelines directly to terminal windows supporting the Kitty Graphics Protocol (over POSIX Shared Memory or direct APC streams).

### System Pipeline Architecture

```
JSX (SolidJS universal reconciler)
  │  Components run ONCE as factory setups; no Virtual DOM.
  ▼
TypeScript Scene Graph (retained Node tree)
  │  Fine-grained reactive updates patch Node properties directly.
  ▼
Flexily Layout Engine (packages/internal-flexily)
  │  Pure JS engine computing sub-pixel layout (Flexbox + CSS Grid).
  ▼
Render Graph Construction
  │  Compiles layout rectangles, MSDF text, and visual effects into paint queues.
  ▼
Rust/WGPU Native Rendering Boundary (native/libvexart C ABI over native/vexart-core, via bun:ffi)
  │  Hardware-accelerated shader pipelines (21 pipelines): rounded rects,
  │  analytic box shadows, outer glows, linear/radial/conic gradients,
  │  and glassmorphic backdrop blurs.
  ▼
Kitty Presentation Protocol
     Direct Terminal: Emits Application Program Command (APC) sequences (\x1b_G...\x1b\\).
     tmux (3.4+): Wraps APC in Device Control String (DCS) passthrough envelopes (\x1bPtmux;...\x1b\\)
     with Unicode placeholder cells (U+10EEEE) over POSIX Shared Memory (SHM) or files.
```

### Native FFI Boundary & Calling Convention
All FFI exports from `libvexart` adhere strictly to the ARM64 register calling convention limit of **≤ 8 scalar parameters**. When transferring complex render graph commands, transformation matrices, or asset descriptors, parameters are serialized into contiguous `ArrayBuffer` instances (`Uint8Array`, `Float32Array`) passed as pointer + length pairs. Native state is owned by a safe `vexart_core::Context` (crate `native/vexart-core`) behind one global `Mutex<Option<Context>>` in the FFI layer, and `_ctx: u64` is reserved.

### Critical Execution Invariant
The consumer barrel `vexart` and engine `vexart/engine` share a single universal reconciler instance. Code runs inside the **Bun** runtime with `--conditions=browser` and `--preload ./solid-plugin.ts` to execute JSX without a browser DOM.

### Public engine boundary
The published `vexart/engine` entry point supports `mount`, `createTerminal`,
user-facing hooks, public types such as `NodeHandle`, and the debug controls
`toggleDebug`, `setDebug`, `isDebugEnabled`, `debugDumpTree`, and
`debugStatsLine`. Keep one internal scene/layout tree and use the cached
`NodeHandle` for refs; never construct or reach into raw nodes. `createNode`,
`createRenderLoop`, `solidRender`, `createHandle`, layout internals,
native/renderer backends, FFI bindings, and diagnostic state/culling helpers
(`debugState`, `debugDumpCulledNodes`) are implementation-only. JSX uses the
shared reconciler via published `vexart/jsx-runtime`;
`@vexart/engine/jsx-runtime` is workspace compiler wiring, and
`@vexart/engine/internal` is workspace-only for maintainers/tests, not a
published import path.

---

## 2. Core Mental Model & Reactivity Rules

The primary reason AI code generators fail when writing Vexart code is applying **React mental models** instead of **SolidJS Universal Reconciler principles**.

### Rule 1: Components are Setup Factories, NOT Render Functions
In React, component functions re-run on every state change. In SolidJS / Vexart:
- Component functions execute **EXACTLY ONCE** when instantiated.
- State changes **DO NOT** re-execute the component body.
- Local variables assigned in the body snapshot values **once** and never update.

```tsx
// ❌ CATASTROPHIC REACT HALLUCINATION:
function BadCounter(props: { count: number }) {
  // Evaluated ONCE at mount. countValue stays forever at initial value!
  const countValue = props.count; 
  const doubled = countValue * 2; 

  return <text>{doubled}</text>;
}

// ✅ CORRECT SOLIDJS / VEXART PATTERN:
function GoodCounter(props: { count: number }) {
  // Use createMemo or direct accessor functions for derived state
  const doubled = createMemo(() => props.count * 2);

  return <text>{doubled()}</text>;
}
```

### Rule 2: NEVER Destructure Props
`props` in Vexart is a reactive Proxy object. Destructuring strips reactivity immediately.

```tsx
// ❌ CATASTROPHIC ERROR: Destructuring breaks reactivity
function MetricCard({ title, value }: { title: string; value: number }) {
  return (
    <box>
      <text>{title}</text>
      <text>{value}</text>
    </box>
  );
}

// ✅ CORRECT: Retain props reference or use splitProps
function MetricCard(props: { title: string; value: number }) {
  return (
    <box>
      <text>{props.title}</text>
      <text>{props.value}</text>
    </box>
  );
}
```

### Rule 3: NEVER Destructure `themeColors`
The Void theme system exports `themeColors`, an object backed by reactive getters. Reading `themeColors.background` inside JSX subscribes that specific visual property to theme updates. Destructuring snapshots the string value at execution time, permanently freezing dark mode.

```tsx
// ❌ CATASTROPHIC ERROR: themeColors destructured in module or function scope
import { themeColors } from "vexart";
const { background, foreground } = themeColors; // STATIC STRINGS FOREVER!

function ThemedPanel() {
  // Will NEVER react to setTheme(lightTheme)
  return <box backgroundColor={background}><text color={foreground}>Hello</text></box>;
}

// ✅ CORRECT: Property access inside JSX prop expressions
import { themeColors } from "vexart";

function ThemedPanel() {
  return (
    <box backgroundColor={themeColors.background}>
      <text color={themeColors.foreground}>Hello</text>
    </box>
  );
}
```

### Rule 4: Mandatory Declarative Control Flow (`<Show>`, `<For>`, `<Switch>`, `<Match>`)
Never use array `.map()` or inline ternary soup for structural DOM changes. SolidJS universal reconciler cannot diff unkeyed `.map()` arrays correctly, leading to node thrashing and memory leaks.

```tsx
import { For, Show, Switch, Match } from "vexart";

// ✅ Arrays: Always use <For>
<For each={items()}>
  {(item, index) => (
    <box className="p-2 border border-border">
      <text>{item.name} (Index: {index()})</text>
    </box>
  )}
</For>

// ✅ Conditionals: Always use <Show>
<Show when={isLoggedIn()} fallback={<text>Please sign in</text>}>
  <UserProfile user={currentUser()} />
</Show>

// ✅ Multi-branch conditionals: Always use <Switch> / <Match>
<Switch fallback={<text>Status Unknown</text>}>
  <Match when={status() === "loading"}><text>Loading...</text></Match>
  <Match when={status() === "error"}><text>Error occurred</text></Match>
  <Match when={status() === "success"}><text>Success!</text></Match>
</Switch>
```

### Rule 5: Lifecycle & Symmetrical Resource Cleanup
Use `onMount()` for initialization and `onCleanup()` for disposing timers, network connections, or event listeners.

```tsx
import { onMount, onCleanup, createSignal } from "vexart";

function Clock() {
  const [time, setTime] = createSignal(new Date().toLocaleTimeString());

  onMount(() => {
    const timer = setInterval(() => setTime(new Date().toLocaleTimeString()), 1000);
    // Mandatory cleanup: prevents timer leaks on unmount
    onCleanup(() => clearInterval(timer));
  });

  return <text>{time()}</text>;
}
```

---

## 3. Element Taxonomy: Intrinsics vs Components vs Hallucinations

Vexart provides a rich intrinsic element taxonomy spanning core terminal primitives, modern web-native JSX intrinsics, headless logic primitives, and styled Void 2.0 components.

| Taxonomy Level | Source | Elements | Support `className`? | Description |
| :--- | :--- | :--- | :---: | :--- |
| **Engine Intrinsics** | `@vexart/engine` / `"vexart"` | Core: `<box>`, `<text>`, `<img>` / `<image>`, `<canvas>`<br>Web-Native: `<div>`, `<section>`, `<header>`, `<footer>`, `<main>`, `<nav>`, `<button>`, `<span>`, `<p>`, `<h1>`–`<h4>`, `<label>` | **YES** | Native layout and rendering nodes. `@vexart/app` installs the Tailwind `className` engine for all intrinsics. |
| **Headless Components** | `@vexart/headless` / `"vexart"` | `<ToggleSwitch>`, `<Select>`, `<Dialog>`, `<VirtualList>`, `<Tabs>`, etc. | N/A | Unstyled behavior and keyboard/mouse interaction contracts. |
| **Styled Void Components**| `@vexart/styled` / `"vexart"` | `<VoidButton>`, `<VoidCard>`, `<VoidInput>`, `<VoidTabs>`, `<VoidDialog>`, `<VoidBadge>`, etc. | **YES** | Pre-styled design system implementing Void 2.0 OLED tokens. Directly accepts `className` overrides (e.g. `<VoidButton className="w-full h-12 bg-emerald-500">`). |

### Web-Native JSX Intrinsics
Vexart engine provides native reconciler and layout support for modern web JSX elements:
- **Block Containers (`<div>`, `<section>`, `<header>`, `<footer>`, `<main>`, `<nav>`)**:
  - Automatically default to `direction="column"` (vertical flow), matching standard web box behavior (unlike `<box>` which defaults to `direction="row"`).
- **Interactive Buttons (`<button>`)**:
  - Automatically default to `focusable={true}`, `alignX="center"`, and `alignY="center"`.
  - Supports `onClick` (alias of `onPress`), `onMouseEnter` / `onHoverEnter` (alias of `onMouseOver`), and `onMouseLeave` / `onHoverLeave` (alias of `onMouseOut`).
- **Typography & Text Elements (`<span>`, `<p>`, `<h1>`, `<h2>`, `<h3>`, `<h4>`, `<label>`)**:
  - Render as text nodes with pre-configured heading scales (`h1` = 28px bold, `h2` = 22px bold, `h3` = 18px semibold, `h4` = 16px semibold, `p` = 14px, `span`/`label` = 14px).
  - Automatically inherit parent typography (`fontSize`, `color`, `fontWeight`, `fontFamily`, `lineHeight`).
- **Bare Text Children**:
  - Direct string children inside `<box>`, `<div>`, `<button>`, `<section>`, etc., work natively (e.g. `<div>Hello World</div>` or `<button>Submit</button>`), automatically synthesized into inherited text nodes.

```tsx
// ✅ FULLY SUPPORTED NATIVE JSX:
<div className="p-4 gap-2 bg-zinc-900 rounded-lg">
  <h1>Dashboard Title</h1>
  <p className="text-zinc-400">Welcome to Vexart</p>
  <button onClick={() => console.log("clicked")} className="bg-indigo-600 px-4 py-2 rounded">
    Click Me
  </button>
</div>
```

### ⛔ RESTRICTED WEB CONCEPTS & UNSUPPORTED DOM
While web JSX tags are supported natively as engine layout nodes, the reconciler has **NO Browser DOM**.
- ❌ **No Browser Globals / DOM APIs**: `document.getElementById`, `window`, `querySelector`, `addEventListener` do not exist.
- ❌ `<scroll>` is **NOT an intrinsic element**. For scrolling containers, use `<box scrollY scrollId="...">`, `<div>` with `overflow-y-scroll`, or `<ScrollView>` / `<VoidScrollView>`.
- ❌ Unimplemented tags: `<a>` (use `<button>` or `<box onPress=...>`), `<ul>`/`<ol>`/`<li>` (use `<div>` with `<For>`), HTML `<table>` (use Vexart `<Table>` / `<VoidTable>`), raw `<input>`/`<textarea>` (use `<Input>` / `<VoidInput>`, `<Textarea>` / `<VoidTextarea>`).
- ❌ Deleted legacy primitives: `<Span>`, `<RichText>`, `<WrapRow>`, `@vexart/primitives`. (Package `@vexart/primitives` was deleted and merged into `@vexart/app`).

---

## 4. Layout System: Flexbox & 2D CSS Grid (Flexily Engine)

Vexart uses Flexily, an embedded sub-pixel layout engine supporting both Flexbox and full CSS Grid specifications.

### Default Layout Invariant: Horizontal Flow (16:9 Standard)
Aligned with browser CSS Flexbox and modern 16:9 widescreen terminal displays, Vexart containers default to `direction="row"`. For vertical layout, specify `direction="column"` or `className="flex-col"`.

### 4.1 Flexbox Properties
Set on `<box>` (or via `className`):
- `direction` / `flexDirection`: `"row" | "column"` (Default: `"row"`).
- `alignX` / `justifyContent`: `"left" | "center" | "right" | "space-between" | "flex-start" | "flex-end"`.
- `alignY` / `alignItems`: `"top" | "center" | "bottom" | "space-between" | "flex-start" | "flex-end"`.
- `gap`: `number` (gap between child elements in pixels).
- `padding`: `number` (uniform), or `paddingX`, `paddingY`, `paddingLeft`, `paddingRight`, `paddingTop`, `paddingBottom`.
- `margin`: `number` (uniform), or `marginX`, `marginY`, `marginLeft`, `marginRight`, `marginTop`, `marginBottom`.
- `width` / `height`: `number` (fixed pixels), `"grow"` (fill available), `"fit"` (shrink to content), or `"100%"` (percentage).
- `flexGrow`: `number` (e.g. `1` to expand).
- `flexShrink`: `number`.
- Sizing constraints: `minWidth`, `maxWidth`, `minHeight`, `maxHeight`.

### 4.2 2D CSS Grid System (Beta Profile)
Enable Grid by setting `layout="grid"` on the container.

#### Container Grid Props
- `layout`: Must be `"grid"`.
- `gridTemplateColumns`: Array of tracks. Supported track specifications:
  - Fixed pixels: `[200, 300]`
  - Fractional: `[{ fr: 1 }, { fr: 2 }]`
  - Percentage: `[{ percent: 50 }, { percent: 50 }]`
  - Intrinsic: `"auto"`, `"min-content"`, `"max-content"`
  - Bounds: `[{ minmax: [100, { fr: 1 }] }]`
  - Fit Content: `[{ fitContent: 250 }]`
  - Repeated tracks: `[{ repeat: { count: 3, tracks: [{ fr: 1 }] } }]` or `count: "auto-fill" | "auto-fit"`
- `gridTemplateRows`: Same track format as columns.
- `gridAutoColumns` / `gridAutoRows`: Track size for implicitly created tracks.
- `gridAutoFlow`: `"row" | "column" | "row-dense" | "column-dense"`.
- `gridTemplateAreas`: 2D array of area name strings (or `null` for empty cells):
  ```tsx
  gridTemplateAreas={[
    ["header", "header"],
    ["sidebar", "main"],
    ["footer", "footer"]
  ]}
  ```
- Alignment Props:
  - Content distribution: `justifyContent`, `alignContent` (`"start" | "end" | "center" | "space-between" | "space-around" | "space-evenly" | "stretch"`).
  - Item alignment: `justifyItems`, `alignItems` (`"start" | "end" | "center" | "stretch"`).

#### Item Placement Props
Child nodes placed in a Grid container can use:
- `gridColumn`: `{ start: 1, end: 3 }` or `{ start: { span: 2 } }`.
- `gridRow`: `{ start: 1, end: 2 }` or `{ start: 2, end: 4 }`.
- `gridArea`: String matching a template area name (`"header"`), or four-line object:
  `{ rowStart: 1, columnStart: 1, rowEnd: 2, columnEnd: 3 }`.
- `justifySelf` / `alignSelf`: Per-item alignment overrides (`"start" | "end" | "center" | "stretch"`).

```tsx
<box
  layout="grid"
  width="100%"
  height={600}
  gridTemplateColumns={[240, { fr: 1 }]}
  gridTemplateRows={[60, { fr: 1 }, 40]}
  gridTemplateAreas={[
    ["header", "header"],
    ["nav", "content"],
    ["footer", "footer"]
  ]}
  gap={12}
>
  <box gridArea="header" backgroundColor="#171717" padding={12}>
    <text fontSize={18} fontWeight={700}>Header</text>
  </box>
  <box gridArea="nav" backgroundColor="#1a1a1a" padding={12}>
    <text>Navigation</text>
  </box>
  <box gridArea="content" backgroundColor="#0f0f0f" padding={16}>
    <text>Main Content</text>
  </box>
  <box gridArea="footer" backgroundColor="#171717" padding={8}>
    <text fontSize={12} color="#a3a3a3">Status: Ready</text>
  </box>
</box>
```

### 4.3 Floating Elements (Out-of-Flow Overlays)
For tooltips, context menus, floating badges, or dialogs, elements can be positioned out of normal flex/grid flow without altering sibling coordinates:
- `floating`: `"parent"` (relative to parent box), `"root"` (relative to terminal screen root), or `{ attachTo: string }` (attached to a target node ID).
- `floatOffset`: `{ x: number, y: number }` (pixel offset).
- `floatAttach`: `{ element?: number, parent?: number }` using the 3x3 anchor grid (0: top-left, 4: center, 8: bottom-right).
- `zIndex`: `number` (layer stacking order).
- `viewportClip`: `boolean` (clips to terminal screen boundary; defaults to `true`).
- `pointerPassthrough`: `boolean` (allows clicks to pass through to underlying elements).

---

## 5. Styling & Theming (`className` and Tokens)

The `@vexart/app` package enables the fast-cached Tailwind-like utility compiler for the `<box>` and `<text>` intrinsics.

### 5.1 Supported Tailwind Utility Classes
- **Spacing**:
  - Padding: `p-0` through `p-10`, `px-4`, `py-2`, `pt-2`, `pr-2`, `pb-2`, `pl-2`.
  - Margin: `m-0` through `m-10`, `mx-4`, `my-2`, `mt-2`, `mr-2`, `mb-2`, `ml-2`.
  - Gap: `gap-1` through `gap-8`.
- **Sizing**:
  - `w-full` (`100%`), `w-fit` (`"fit"`), `w-grow` (`"grow"`), `w-16`, `w-32`, `w-64`.
  - `h-full`, `h-fit`, `h-grow`, `h-16`, `h-32`, `h-64`.
  - Constraints: `min-w-32`, `max-w-64`, `min-h-16`, `max-h-64`.
- **Flexbox & Grid**:
  - Presets: `flex-1` (flex: 1 1 0%), `flex-auto` (flex: 1 1 auto), `flex-initial` (flex: 0 1 auto), `flex-none` (flex: none).
  - Direction: `flex-row`, `flex-col` / `flex`.
  - Alignment: `items-start`, `items-center`, `items-end`, `items-stretch`, `justify-start`, `justify-center`, `justify-end`, `justify-between`, `justify-around`.
  - Flex behavior: `grow`, `grow-0`, `shrink`, `shrink-0`.
  - CSS Grid: `grid` (`display: grid`), `grid-cols-1` through `grid-cols-12`, `col-span-1` through `col-span-12`.
- **Borders & Radii**:
  - Directional borders: `border-t`, `border-b`, `border-l`, `border-r`, `border-t-2`, `border-b-4`, etc.
  - Border width: `border` (1px), `border-0`, `border-2`, `border-4`.
  - Border color: `border-border`, `border-input`, `border-ring`, `border-primary`.
  - Directional radii: `rounded-t-*`, `rounded-b-*`, `rounded-l-*`, `rounded-r-*`, `rounded-tl-*`, `rounded-tr-*`, `rounded-bl-*`, `rounded-br-*`.
  - Uniform radii: `rounded-none` (0), `rounded-sm` (6px), `rounded` / `rounded-md` (8px), `rounded-lg` (10px), `rounded-xl` (14px), `rounded-2xl` (18px), `rounded-full` (9999px).
- **Arbitrary Bracket Syntax**:
  - Spacing & Sizing: `w-[320px]`, `h-[48px]`, `p-[10px]`, `m-[12px]`, `gap-[8px]`, `text-[15px]`, `border-[2px]`, `rounded-[10px]`.
  - Colors: `bg-[#141418]`, `text-[#e4e4e7]`, `border-[#ffffff15]`.
- **Tailwind Palette Colors & Opacity Modifiers**:
  - Standard palettes: `zinc`, `slate`, `neutral`, `red`, `amber`, `emerald`, `blue`, `violet` (scales 50 through 950).
  - Opacity modifiers: `/opacity` syntax on background and borders (`bg-white/10`, `border-white/15`, `bg-zinc-900/80`, `bg-black/50`).
- **Colors & Surfaces**:
  - Background: `bg-background`, `bg-card`, `bg-primary`, `bg-secondary`, `bg-muted`, `bg-accent`, `bg-destructive`, `bg-transparent`, `bg-black`, `bg-white`.
  - Text: `text-foreground`, `text-card-foreground`, `text-primary-foreground`, `text-secondary-foreground`, `text-muted`, `text-muted-foreground`, `text-accent-foreground`, `text-destructive`.
- **Typography**:
  - Font sizes: `text-xs` (10px), `text-sm` (12px), `text-base` (14px), `text-lg` (16px), `text-xl` (20px), `text-2xl` (24px), `text-3xl` (30px), `text-4xl` (36px).
  - Weights: `font-normal` (400), `font-medium` (500), `font-semibold` (600), `font-bold` (700).
  - Alignment & Styles: `text-left`, `text-center`, `text-right`, `italic`, `not-italic`, `truncate`.
- **Interactive Pseudo-states**:
  - Hover: `hover:bg-accent`, `hover:border-primary`, `hover:text-foreground`.
  - Active: `active:bg-muted`, `active:opacity-80`.
  - Focus: `focus:border-ring`, `focus:bg-accent`.
- **Effects & Compositing**:
  - Shadows: `shadow-xs`, `shadow-sm`, `shadow` / `shadow-md`, `shadow-lg`, `shadow-xl`, `shadow-none`.
  - Glows: `glow-ring`, `glow-destructive`, `glow-success`, `glow-none`.
  - Glassmorphic backdrop blur: `backdrop-blur` (8px), `backdrop-blur-sm` (8px), `backdrop-blur-md` (12px), `backdrop-blur-lg` (16px), `backdrop-blur-xl` (24px).
  - Overflow: `overflow-x-scroll`, `overflow-y-scroll`, `overflow-scroll`.
  - Layer promotion: `layer`.
  - Z-Index: `z-0` through `z-50`.
- **Styled Component Overrides**:
  - `className` overrides work directly on all `@vexart/styled` components (`VoidAvatar`, `VoidBadge`, `VoidButton`, `VoidCard` and its subcomponents, `VoidCheckbox`, `VoidCombobox`, `VoidDialog`, `VoidDropdownMenu` content, `VoidInput`, `VoidPopover`, `VoidProgress`, `VoidSelect`, `VoidSeparator`, `VoidSkeleton`, `VoidSlider`, `VoidSwitch`, `VoidTable`, `VoidTabs`, `VoidTextarea`, `VoidTooltip`):
    `<VoidButton className="w-full h-12 bg-emerald-500">`
    `<VoidCard className="p-6 bg-zinc-900/90 border-emerald-500/30">`

### 5.2 OLED Void 2.0 Design System Tokens & Theming
Vexart includes an OLED-black design system (`@vexart/styled`) with Void 2.0 visual tokens.

```typescript
import { colors, themeColors, setTheme, darkTheme, lightTheme, createTheme, gradients, borders, glows } from "vexart";

// Static default color tokens (Void 2.0 OLED)
colors.background      // "#09090b" (near-OLED black)
colors.foreground      // "#fafafa"
colors.card            // "#121216" (Void 2.0 elevated surface)
colors.secondary       // "#1f1f26"
colors.muted           // "#18181e"
colors.mutedForeground // "#a1a1aa"
colors.accent          // "#272730"
colors.primary         // "#f4f4f5"
colors.border          // "#ffffff1f" (12% crisp border)
colors.ring            // "#a1a1aa"

// Void 2.0 Gradients
gradients.card              // Linear surface gradient (180deg, #18181f to #101014)
gradients.glass             // Glassmorphism gradient (180deg, #202029e6 to #131318d9)
gradients.primaryButton     // Hero action button gradient (180deg, #ffffff to #e4e4e7)
gradients.secondaryButton   // Secondary button gradient (180deg, #2a2a35 to #1c1c24)
gradients.destructiveButton // Destructive button gradient (180deg, #f87171 to #dc2626)
gradients.subtle            // Low-contrast gradient (180deg, #16161d to #0e0e13)

// Void 2.0 Specular Borders
borders.rimTop         // "#ffffff2e" (top specular reflection)
borders.hairline       // "#ffffff14" (hairline divider)
borders.glassRim       // "#ffffff29" (glass rim border)

// Void 2.0 Outer Glows
glows.ambient          // { radius: 24, color: 0x00000080, intensity: 40 } (dialog/card depth)
glows.primary          // { radius: 12, color: 0x6366f140, intensity: 50 } (hero action accent)
glows.ring             // { radius: 6, color: 0x73737380, intensity: 40 } (focus ring)

// Reactive getters:
themeColors.background // Reads an active SolidJS signal under the hood!

// Runtime theme switching:
// Subscribed components update immediately without reloading or unmounting
setTheme(lightTheme);
setTheme(darkTheme);

// Creating a customized theme:
const customTheme = createTheme({
  colors: {
    background: "#050510",
    primary: "#6366f1",
    card: "#121216",
  }
});
setTheme(customTheme);
```

#### Void 2.0 Glassmorphism on Floating Overlays
Floating components apply native GPU glassmorphism with crisp, unblurred text:
- `Dialog.Overlay` owns `backdropBlur={12}` on background `target 0`, blurring background content behind the modal.
- `Dialog.Content` and floating panels (`VoidPopover`, `VoidDropdownMenu`, `VoidSelect`, `VoidCombobox`, `VoidTooltip`, `VoidToast`) use `gradients.glass`, `borders.glassRim`, `shadows.lg` / `shadows.xl`, and `glows.ambient` on elevated foreground layers for an obsidian glass look with 100% crisp, unblurred text.
- **Target-Level Blur Invariant**: In `libvexart`, backdrop blur operates per render target. Blur must only be placed on background overlay targets (such as `Dialog.Overlay` on `target 0`), never on containers that hold their own text without a separate foreground layer.

### 5.3 Native GPU Visual Effects (Props API)
For fine-grained effect control, apply props directly to `<box>`:

```tsx
<box
  // Drop Shadow (single or multi-shadow array)
  shadow={[
    { x: 0, y: 4, blur: 8, spread: 0, color: 0x00000040 },
    { x: 0, y: 16, blur: 32, spread: 2, color: 0x00000060 }
  ]}
  
  // Outer Glow
  glow={{ radius: 24, color: 0x56d4c8ff, intensity: 50 }}
  
  // Linear / Radial Gradients (hex strings or u32 RGBA)
  gradient={{
    type: "radial",
    from: "#3b82f6",
    to: "#1e1b4b"
  }}
  
  // Element Self-Filter (CSS filter parity on own rendering)
  filter={{
    blur: 2,
    brightness: 110,
    contrast: 105,
    saturate: 120,
    grayscale: 0,
    invert: 0
  }}
  
  // Glassmorphic Backdrop Filter (affects content behind the box)
  backdropBlur={16}
  backdropBrightness={110}
  backdropContrast={120}
  backdropSaturate={130}
  backdropGrayscale={0}
  backdropInvert={0}
  backdropSepia={0}
  backdropHueRotate={0}
  
  // Directional Borders & Metrics
  borderLeft={{ width: 4, color: "#3b82f6" }}
  borderRight={{ width: 1, color: "#262626" }}
  borderTop={{ width: 1, color: "#262626" }}
  borderBottom={{ width: 1, color: "#262626" }}
  
  // Per-corner radius
  cornerRadii={{ tl: 16, tr: 16, br: 4, bl: 4 }}
  
  // 2D Transformations & Origin
  transform={{
    translate: [10, -5],
    scale: [1.05, 1.05],
    rotate: 15,
    skew: [0, 5]
  }}
  transformOrigin={[0.5, 0.5]}
/>
```

---

## 6. Interaction, Events, Focus & Scrolling

### 6.1 Event Propagation (`onPress` vs Low-Level Mouse)
Vexart maintains a clean separation between high-level synthetic action events and raw pointer events:

1. **`onPress` and `onClick` (Bubbles)**:
   - Dispatched when a node is clicked with the mouse (pointer press + release inside bounds) **OR** when the node has focus and the user presses `Enter` or `Space`.
   - `onClick` is fully supported as a direct alias of `onPress`.
   - Bubbles up the ancestor tree. Call `event.stopPropagation()` to halt propagation.
2. **Raw Pointer Callbacks (DO NOT Bubble)**:
   - `onMouseDown`, `onMouseUp`, `onMouseMove`, `onMouseOver`, `onMouseOut`.
   - `onMouseEnter` / `onHoverEnter` are supported as aliases of `onMouseOver`.
   - `onMouseLeave` / `onHoverLeave` are supported as aliases of `onMouseOut`.
   - Dispatched directly to the target hit node.
   - Receive `NodeMouseEvent: { x, y, nodeX, nodeY, width, height }`.
     - `x, y`: Screen absolute pixel coordinates.
     - `nodeX, nodeY`: Relative to the node's top-left corner.
     - `width, height`: Rendered dimensions of the node.
3. **Pointer Capture**:
   - `setPointerCapture(nodeId)` locks all mouse movement and release events to the target node until `releasePointerCapture(nodeId)` or button release. Essential for sliders and dragging.

```tsx
<box
  focusable
  onPress={(e) => {
    e?.stopPropagation(); // Prevent parent container from catching press
    console.log("Button clicked or Enter/Space pressed!");
  }}
  onMouseDown={(e) => {
    // Relative coordinates inside node
    console.log(`Mouse down at ${e.nodeX}px, ${e.nodeY}px`);
  }}
/>
```

### 6.2 Focus Contracts & Keyboard Navigation
Vexart features an integrated keyboard focus runtime:
- `focusable={true}`: Adding this prop automatically registers the node in the focus ring.
- `Tab` / `Shift+Tab`: Cycles through registered focusable elements.
- `focusStyle`: Declarative visual overrides applied automatically when focused (e.g. `focusStyle={{ borderColor: themeColors.ring, borderWidth: 1 }}`).
- `useFocus()`: Hook for programmatic control:
  ```tsx
  import { useFocus } from "vexart";

  const searchFocus = useFocus({
    id: "search-input",
    onKeyDown: (e) => {
      if (e.key === "Escape") searchFocus.focus();
    }
  });

  // Check state: searchFocus.focused()
  // Trigger focus: searchFocus.focus()
  ```
- **Modal Focus Trapping (`pushFocusScope`)**:
  When opening modal dialogs, isolate focus so `Tab` cannot escape into background elements:
  ```tsx
  import { pushFocusScope } from "vexart";

  // pushFocusScope creates a new focus scope and returns a disposer closure (popScope)
  const popScope = pushFocusScope();
  // Later (e.g. on modal close or unmount):
  popScope();
  ```
  Note that there is no separate `popFocusScope` function; calling the returned disposer closure restores the previous focus scope.

### 6.3 Keyboard Handling
Focused nodes receive `onKeyDown(event: KeyEvent)`.
- Key identifiers: `"Enter"`, `"Escape"`, `"Tab"`, `"Backspace"`, `"ArrowUp"`, `"ArrowDown"`, `"ArrowLeft"`, `"ArrowRight"`, `"a"`, `"1"`, etc.
- Modifiers in `event.mods`: `event.mods.ctrl`, `event.mods.shift`, `event.mods.alt`, `event.mods.meta`.

### 6.4 Scrolling & Viewport Clipping
Enable scrolling on containers by setting `scrollX={true}` or `scrollY={true}`:
- Containers automatically scissor-clip children to their bounding box.
- Interactive elements outside the scroll viewport are automatically culled from hit-testing.
- Programmatic control:
  ```tsx
  import { createScrollHandle } from "vexart";

  const scroller = createScrollHandle("my-scroll-list");
  // In JSX:
  <box scrollY scrollId="my-scroll-list" height={300}>
    {/* Large content */}
  </box>

  // Programmatic scroll: takes a negative vertical offset `y <= 0` to scroll down:
  scroller.scrollTo(-500); // Scroll down by 500px from the top (offset: -500)
  scroller.scrollBy(-50);  // Scroll further down by 50px

  // Read current scroll position:
  const currentOffset = scroller.scrollTop; // Returns distance scrolled from top: -scrollY (e.g. 500)
  ```
  Note that in Vexart internal geometry, `scrollY` is non-positive (`<= 0`). Passing `-500` to `scrollTo()` sets `scrollY = -500`, which shifts content up by 500px so lower content becomes visible. `scroller.scrollTop` exposes this as a positive number (`500`).

### 6.5 Reactive Engine Hooks

#### `useTerminalDimensions(terminal)`
Requires a valid `Terminal` instance. In applications mounted via `createApp()` or `mountApp()`, obtain the managed terminal using `useAppTerminal()`:

```tsx
import { createApp, useAppTerminal, useTerminalDimensions } from "vexart";

function ResponsiveHeader() {
  const terminal = useAppTerminal();
  const dims = useTerminalDimensions(terminal);

  return (
    <box className="w-full p-2 bg-card border-b border-border">
      <text>Cols: {dims.columns()} | Rows: {dims.rows()} | Pixels: {dims.width()}×{dims.height()}</text>
    </box>
  );
}
```

#### `useHover(options)`
Tracks mouse pointer hover status with optional debounce timers:

```tsx
import { useHover } from "vexart";

function HoverCard() {
  const { hovered, hoverProps } = useHover({ delay: 50, leaveDelay: 100 });

  return (
    <box
      {...hoverProps}
      className="p-4 rounded-lg border border-border"
      backgroundColor={hovered() ? "#262626" : "#171717"}
    >
      <text>{hovered() ? "Hovered!" : "Resting"}</text>
    </box>
  );
}
```

#### `useDrag(options)`
Provides managed drag interaction with automatic pointer capture and hit bounds tracking:

```tsx
import { useDrag } from "vexart";

function DraggableHandle() {
  const { dragging, dragProps } = useDrag({
    onDragStart: (e) => console.log("Drag started at", e.x, e.y),
    onDrag: (e) => console.log("Dragging to", e.x, e.y),
    onDragEnd: (e) => console.log("Drag ended"),
  });

  return (
    <box
      {...dragProps}
      className="p-3 rounded bg-primary cursor-pointer"
      opacity={dragging() ? 0.7 : 1.0}
    >
      <text>{dragging() ? "Dragging..." : "Grab Handle"}</text>
    </box>
  );
}
```

#### `useQuery(key, fetcher, options)` & `useMutation(mutationFn, options)`
Reactive asynchronous data fetching with automatic loading states, retries, and optimistic mutations:

```tsx
import { useQuery, useMutation, Show, For } from "vexart";

function UserList() {
  const users = useQuery("users", () => fetch("/api/users").then(r => r.json()), {
    refetchInterval: 10000,
    retry: 2,
  });

  const deleteUser = useMutation(async (id: string) => fetch(`/api/users/${id}`, { method: "DELETE" }), {
    onSuccess: () => users.refetch(),
  });

  return (
    <box className="flex-col gap-2">
      <Show when={!users.loading()} fallback={<text>Loading users...</text>}>
        <For each={users.data()}>
          {(u) => <text>{u.name}</text>}
        </For>
      </Show>
    </box>
  );
}
```

#### `createTransition(sourceSignal, options)` & `createSpring(sourceSignal, options)`
Hardware-accelerated animation primitives for smooth transitions:

```tsx
import { createSignal, createTransition, createSpring, easing } from "vexart";

const [expanded, setExpanded] = createSignal(false);

// Eased duration transition:
const height = createTransition(() => (expanded() ? 300 : 60), {
  duration: 200,
  easing: easing.easeInOutCubic,
});

// Physics-based spring:
const scale = createSpring(() => (expanded() ? 1.0 : 0.8), {
  stiffness: 200,
  damping: 15,
});
```

---

## 7. Unified Barrel Imports & Collision Rules

All application-level dependencies should be imported directly from `"vexart"`.

```typescript
import {
  // App Lifecycle & Core Primitives (@vexart/app)
  createApp,
  mountApp,
  Page,
  // <box>/<text> intrinsics receive className support from @vexart/app
  useAppTerminal,

  // OLED Void Themed Components (@vexart/styled)
  VoidButton,          // Themed Void button (variants: default, secondary, destructive, outline, ghost)
  VoidCard, VoidCardHeader, VoidCardTitle, VoidCardDescription, VoidCardContent, VoidCardFooter, VoidCardAction,
  VoidBadge,
  VoidAvatar,
  VoidSeparator,
  VoidSkeleton,
  VoidInput,
  VoidTextarea,
  VoidCheckbox,
  VoidSwitch,
  VoidRadioGroup,
  VoidSelect,
  VoidCombobox,
  VoidSlider,
  VoidProgress,
  VoidTabs,
  VoidTable,
  VoidDialog, VoidDialogTitle, VoidDialogDescription, VoidDialogFooter,
  VoidDropdownMenu, VoidDropdownMenuTrigger, VoidDropdownMenuContent, VoidDropdownMenuItem, VoidDropdownMenuSeparator, VoidDropdownMenuLabel,
  VoidTooltip,
  VoidPopover,
  VoidCode,
  VoidMarkdown,
  VoidList,
  VoidVirtualList,
  VoidScrollView,
  createVoidToaster,

  // Theme Tokens & Runtime (@vexart/styled)
  colors, radius, space, font, weight, shadows, glows,
  themeColors, setTheme, getTheme, getThemeVersion, darkTheme, lightTheme, createTheme,

  // Headless Components (@vexart/headless)
  Button,              // Unstyled Headless Button (requires renderButton / ctx.buttonProps)
  ToggleSwitch,        // Headless Switch renamed to avoid colliding with SolidJS Switch!
  VirtualList,
  createForm,
  createToaster,

  // App Router (@vexart/app)
  createAppRouter,
  RouteOutlet,
  RouterProvider,
  useRouter,

  // Engine Hooks (@vexart/engine; also re-exported by vexart)
  useFocus,
  setFocus,
  focusedId,
  pushFocusScope,
  useKeyboard,
  useMouse,
  useInput,
  onInput,
  useHover,
  useDrag,
  useQuery,
  useMutation,
  RGBA,

  // SolidJS Reactivity & Control Flow
  createSignal,
  createEffect,
  createMemo,
  onMount,
  onCleanup,
  batch,
  untrack,
  For,
  Show,
  Switch,              // SolidJS Control Flow Switch
  Match,
  Index,
  ErrorBoundary
} from "vexart";
```

### Collision Resolution Rules
1. **`Button` vs `VoidButton` (CRITICAL)**: `Button` exported from `"vexart"` is the **headless, unstyled primitive** from `@vexart/headless` (which takes a `renderButton` callback). For the pre-styled, themed Void design system button with variants (`default`, `secondary`, `destructive`, `outline`, `ghost`), you **MUST** use `VoidButton`.
2. **`<box>` and `<text>`**: Engine intrinsics; `@vexart/app` installs `className` utility class parsing for them. Type them with `JSX.IntrinsicElements["box"]` and `JSX.IntrinsicElements["text"]` when needed.
3. **`ToggleSwitch`**: Headless switch is exported as `ToggleSwitch` to prevent collision with SolidJS control flow `<Switch>`.
4. **`useRouter`**: Exported from `@vexart/app` (app-level router).

---

## 8. Four Production-Grade Architectural Templates

The following four templates are complete, syntactically verified, and copy-paste ready for immediate production deployment.

### Template 1: Minimal Standalone CLI Application
A complete standalone interactive CLI tool featuring counter state, key bindings, quit handling, and terminal auto-sizing.

```tsx
import { createApp, VoidButton, createSignal } from "vexart";

function CounterApp() {
  const [count, setCount] = createSignal(0);

  return (
    <box className="w-full h-full p-8 flex-col items-center justify-center bg-background">
      <box className="p-6 bg-card rounded-xl border border-border flex-col items-center gap-4 shadow-lg">
        <text className="text-xl font-bold text-foreground">
          Vexart Minimal CLI Counter
        </text>
        <text className="text-4xl font-bold text-primary">
          {count()}
        </text>
        <box className="flex-row gap-3 mt-2">
          <VoidButton
            variant="default"
            onPress={() => setCount((c) => c + 1)}
          >
            Increment (+1)
          </VoidButton>
          <VoidButton
            variant="secondary"
            onPress={() => setCount((c) => c - 1)}
          >
            Decrement (-1)
          </VoidButton>
          <VoidButton
            variant="outline"
            onPress={() => setCount(0)}
          >
            Reset
          </VoidButton>
        </box>
        <text className="text-xs text-muted-foreground mt-4">
          Press Tab to navigate buttons • Enter/Space to activate • Press 'q' or Ctrl+C to exit
        </text>
      </box>
    </box>
  );
}

// Entry point with terminal lifecycle management
await createApp(() => <CounterApp />, {
  quit: ["ctrl+c", "q"],
});
```

---

### Template 2: Interactive Form with Validation and Focus Management
A production form utilizing `createForm` from `@vexart/headless`, styled Void inputs, error messaging, and keyboard submission.

```tsx
import {
  createApp,
  VoidButton,
  VoidInput,
  VoidCheckbox,
  VoidCard,
  VoidCardHeader,
  VoidCardTitle,
  VoidCardDescription,
  VoidCardContent,
  VoidCardFooter,
  createForm,
  createSignal,
  Show
} from "vexart";

function FormApp() {
  const [submittedData, setSubmittedData] = createSignal<string | null>(null);

  const form = createForm({
    initialValues: {
      username: "",
      email: "",
      terms: false,
    },
    validate: {
      username: (val) => {
        if (!val || val.trim().length === 0) return "Username is required";
        if (val.length < 3) return "Username must be at least 3 characters";
        return undefined;
      },
      email: (val) => {
        if (!val || val.trim().length === 0) return "Email is required";
        if (!val.includes("@") || !val.includes(".")) return "Invalid email address";
        return undefined;
      },
      terms: (val) => {
        if (!val) return "You must accept the terms";
        return undefined;
      },
    },
    onSubmit: (values) => {
      setSubmittedData(JSON.stringify(values, null, 2));
    },
  });

  return (
    <box className="w-full h-full p-8 flex-col items-center justify-center bg-background">
      <box className="w-96">
        <VoidCard>
          <VoidCardHeader>
            <VoidCardTitle>User Registration</VoidCardTitle>
            <VoidCardDescription>Enter details to create an account</VoidCardDescription>
          </VoidCardHeader>

          <VoidCardContent>
            <box className="flex-col gap-4">
              {/* Username Field */}
              <box className="flex-col gap-1">
                <text className="text-sm font-medium text-foreground">Username</text>
                <VoidInput
                  value={form.values.username()}
                  onChange={(val) => form.setValue("username", val)}
                  placeholder="johndoe"
                />
                <Show when={form.errors.username()}>
                  <text className="text-xs text-destructive">{form.errors.username()}</text>
                </Show>
              </box>

              {/* Email Field */}
              <box className="flex-col gap-1">
                <text className="text-sm font-medium text-foreground">Email Address</text>
                <VoidInput
                  value={form.values.email()}
                  onChange={(val) => form.setValue("email", val)}
                  placeholder="john@example.com"
                />
                <Show when={form.errors.email()}>
                  <text className="text-xs text-destructive">{form.errors.email()}</text>
                </Show>
              </box>

              {/* Terms Checkbox */}
              <box className="flex-row items-center gap-2 mt-2">
                <VoidCheckbox
                  checked={form.values.terms()}
                  onChange={(checked) => form.setValue("terms", checked)}
                />
                <text className="text-sm text-foreground">I accept the service agreement</text>
              </box>
              <Show when={form.errors.terms()}>
                <text className="text-xs text-destructive">{form.errors.terms()}</text>
              </Show>
            </box>
          </VoidCardContent>

          <VoidCardFooter>
            <box className="flex-row justify-between items-center w-full">
              <VoidButton variant="outline" onPress={() => form.reset()}>
                Reset
              </VoidButton>
              <VoidButton variant="default" onPress={() => form.submit()}>
                Submit Registration
              </VoidButton>
            </box>
          </VoidCardFooter>
        </VoidCard>
      </box>

      <Show when={submittedData()}>
        <box className="mt-4 p-4 bg-card rounded-lg border border-border flex-col gap-1">
          <text className="text-xs font-semibold text-primary">Form Submitted Successfully:</text>
          <text className="text-xs text-muted-foreground">{submittedData()!}</text>
        </box>
      </Show>
    </box>
  );
}

await createApp(() => <FormApp />, { quit: ["ctrl+c"] });
```

---

### Template 3: 2D Operational Dashboard (CSS Grid & Signals)
A complex operations center UI using CSS Grid layouts, real-time simulated telemetry signals, tabbed views, and status badges.

```tsx
import {
  createApp,
  VoidBadge,
  VoidTabs,
  createSignal,
  onMount,
  onCleanup,
  For,
  themeColors
} from "vexart";

function DashboardApp() {
  const [activeTab, setActiveTab] = createSignal(0);
  const [cpuUsage, setCpuUsage] = createSignal(24);
  const [memUsage, setMemUsage] = createSignal(58);
  const [requestsPerSec, setRequestsPerSec] = createSignal(1240);
  
  const [logs, setLogs] = createSignal<string[]>([
    "[10:00:01] System boot complete. GPU pipeline initialized.",
    "[10:00:04] Transport connected via POSIX SHM.",
    "[10:00:12] Ingress proxy healthy: 0 errors reported.",
  ]);

  onMount(() => {
    const interval = setInterval(() => {
      setCpuUsage(Math.floor(20 + Math.random() * 50));
      setMemUsage(Math.floor(55 + Math.random() * 10));
      setRequestsPerSec(Math.floor(1200 + Math.random() * 300));
      
      if (Math.random() > 0.6) {
        const time = new Date().toLocaleTimeString();
        setLogs((prev) => [...prev.slice(-6), `[${time}] Heartbeat ack: nodes in sync`]);
      }
    }, 1500);

    onCleanup(() => clearInterval(interval));
  });

  return (
    <box
      layout="grid"
      width="100%"
      height="100%"
      gridTemplateColumns={[260, { fr: 1 }]}
      gridTemplateRows={[50, { fr: 1 }, 30]}
      gridTemplateAreas={[
        ["header", "header"],
        ["sidebar", "content"],
        ["footer", "footer"]
      ]}
      gap={8}
      className="p-3 bg-background"
    >
      {/* Header Area */}
      <box gridArea="header" className="px-4 flex-row items-center justify-between bg-card rounded-lg border border-border">
        <box className="flex-row items-center gap-3">
          <text className="text-base font-bold text-foreground">CLUSTER CONTROL MATRIX</text>
          <VoidBadge variant="outline">REGION: US-EAST-1</VoidBadge>
        </box>
        <box className="flex-row items-center gap-2">
          <text className="text-xs text-muted-foreground">SHM Transport:</text>
          <VoidBadge variant="default">ONLINE</VoidBadge>
        </box>
      </box>

      {/* Sidebar Area */}
      <box gridArea="sidebar" className="p-4 flex-col gap-4 bg-card rounded-lg border border-border">
        <text className="text-sm font-semibold text-foreground">METRICS OVERVIEW</text>
        
        <box className="flex-col gap-1 p-3 bg-background rounded border border-border">
          <text className="text-xs text-muted-foreground">CPU UTILIZATION</text>
          <text className="text-xl font-bold text-primary">{cpuUsage()}%</text>
        </box>

        <box className="flex-col gap-1 p-3 bg-background rounded border border-border">
          <text className="text-xs text-muted-foreground">MEMORY RESIDENT</text>
          <text className="text-xl font-bold text-foreground">{memUsage()}%</text>
        </box>

        <box className="flex-col gap-1 p-3 bg-background rounded border border-border">
          <text className="text-xs text-muted-foreground">INGRESS RATE</text>
          <text className="text-xl font-bold text-foreground">{requestsPerSec()} req/s</text>
        </box>
      </box>

      {/* Main Content Area */}
      <box gridArea="content" className="p-4 flex-col gap-4 bg-card rounded-lg border border-border">
        <VoidTabs
          activeTab={activeTab()}
          onTabChange={setActiveTab}
          tabs={[
            {
              label: "Live Cluster Logs",
              content: () => (
                <box className="flex-col gap-2 mt-2 p-3 bg-background rounded border border-border h-64 overflow-y-scroll">
                  <For each={logs()}>
                    {(log) => <text className="text-xs font-medium text-muted-foreground">{log}</text>}
                  </For>
                </box>
              ),
            },
            {
              label: "Service Nodes",
              content: () => (
                <box className="flex-col gap-2 mt-2">
                  <text className="text-sm text-foreground">Active Workloads: 14 pods across 3 worker nodes.</text>
                  <text className="text-xs text-muted-foreground">All nodes passing deep health checks.</text>
                </box>
              ),
            },
          ]}
        />
      </box>

      {/* Footer Area */}
      <box gridArea="footer" className="px-4 flex-row items-center justify-between bg-card rounded border border-border">
        <text className="text-xs text-muted-foreground">Vexart Kernel Engine • Native Pipeline</text>
        <text className="text-xs text-muted-foreground">Press 'q' to disconnect</text>
      </box>
    </box>
  );
}

await createApp(() => <DashboardApp />, { quit: ["ctrl+c", "q"] });
```

---

### Template 4: Modal Dialog with Focus Trap & Backdrop Blur
A modal dialog pattern demonstrating glassmorphic backdrop blur and automatic focus trapping with `VoidDialog`.

```tsx
import {
  createApp,
  VoidButton,
  VoidDialog,
  VoidDialogTitle,
  VoidDialogDescription,
  VoidDialogFooter,
  createSignal,
  Show
} from "vexart";

function ConfirmPurgeDialog(props: { onClose: () => void; onConfirm: () => void }) {
  // VoidDialog automatically activates a focus trap scope and restores focus upon dismissal
  return (
    <VoidDialog onClose={props.onClose} width={420}>
      <VoidDialogTitle>Confirm Destructive Action</VoidDialogTitle>
      <VoidDialogDescription>
        Are you sure you want to purge cache node storage? This operation cannot be
        undone and will temporarily degrade throughput.
      </VoidDialogDescription>

      <VoidDialogFooter>
        <VoidButton
          variant="outline"
          onPress={props.onClose}
        >
          Cancel (Esc)
        </VoidButton>
        <VoidButton
          variant="destructive"
          onPress={() => {
            props.onConfirm();
            props.onClose();
          }}
        >
          Confirm Purge
        </VoidButton>
      </VoidDialogFooter>
    </VoidDialog>
  );
}

function ModalDemoApp() {
  const [modalOpen, setModalOpen] = createSignal(false);
  const [actionConfirmed, setActionConfirmed] = createSignal(false);

  return (
    <box className="w-full h-full p-8 flex-col items-center justify-center bg-background">
      <box className="p-8 bg-card rounded-xl border border-border flex-col items-center gap-4">
        <text className="text-lg font-bold text-foreground">
          System Action Center
        </text>
        <text className="text-sm text-muted-foreground">
          Modals automatically trap Tab focus and dismiss on Escape or overlay click.
        </text>
        <VoidButton variant="destructive" onPress={() => setModalOpen(true)}>
          Purge Storage Node
        </VoidButton>

        <Show when={actionConfirmed()}>
          <text className="text-xs text-primary mt-2">
            Status: Storage node purge command acknowledged.
          </text>
        </Show>
      </box>

      {/* Modal Dialog with Automatic Focus Scoping & Glassmorphic Blur */}
      <Show when={modalOpen()}>
        <ConfirmPurgeDialog
          onClose={() => setModalOpen(false)}
          onConfirm={() => setActionConfirmed(true)}
        />
      </Show>
    </box>
  );
}

await createApp(() => <ModalDemoApp />, { quit: ["ctrl+c"] });
```

---

## 9. AI Pitfalls & Anti-Patterns Matrix

The following matrix documents the most frequent critical hallucinations made by AI systems when writing Vexart code. Check every generated snippet against this table before finalizing output.

| # | Anti-Pattern / Hallucination | Root-Cause Reason AIs Do It | Catastrophic Failure Symptom | Architectural Fix |
| :- | :--- | :--- | :--- | :--- |
| **1** | `const { background } = themeColors;` | Treating `themeColors` as a static JSON dictionary. | Color strings snapshot once; `setTheme()` never changes color. | Read properties directly in JSX: `<box backgroundColor={themeColors.background}>` |
| **2** | `const { title, count } = props;` | React habits where props are plain objects. | Reactivity severed; changes to `props.count` will not re-render. | Access via `props.title`, `props.count`, or use `splitProps(props, [...])`. |
| **3** | Confusing container direction defaults | Assuming `<div>` and `<box>` behave identically. | Unexpected horizontal vs vertical layout flow. | `<div>` defaults to vertical (`direction="column"`); `<box>` defaults to horizontal (`direction="row"`). |
| **4** | Expecting browser DOM APIs on JSX tags | Assuming `<div>` has DOM methods (`addEventListener`, `classList`). | Runtime TypeError: DOM methods do not exist on terminal nodes. | Use declarative Vexart props (`className`, `onClick`, `style`). |
| **5** | `items.map(item => <box>...)` | React array mapping pattern. | Loss of key reconciliation, leaks on update, broken re-ordering. | Always use `<For each={items()}>{(item) => ...}</For>`. |
| **6** | `useState(0)`, `useEffect(...)` | React Hook hallucination. | Runtime ReferenceError: `useState` is not defined. | Use SolidJS primitives: `createSignal(0)`, `createEffect(...)`. |
| **7** | Missing `onPress` / `onClick` handlers | Relying on unhandled clicks for custom boxes without focus. | Elements cannot be activated via Enter or Space. | Set `focusable={true}` and use `onPress` (or `onClick`). |
| **8** | Expecting `<Span>`, `<RichText>`, `<WrapRow>` | Outdated documentation or deleted packages (`@vexart/primitives`). | Module not found or export undefined. | Use `<box>` and `<text>` with Flexbox props or `className`. |
| **9** | Forgetting `focusable={true}` on custom interactive `<box>` | Assuming all elements with click handlers receive keyboard focus. | Tab key skips the element completely; inaccessible via keyboard. | Add `focusable={true}` (or `focusable`) to any element handling `onKeyDown` / `onPress`. |
| **10**| Dynamic `itemHeight` in `VirtualList` | CSS flex assumption that items can have variable heights. | Virtual scroll calculation corrupts viewport indexing and jitters. | Provide fixed numeric `itemHeight: number` (e.g. `itemHeight={32}`). |
| **11**| Passing raw CSS strings (`style="display: flex"`) | Browser CSS habits. | Reconciler ignores string styles or throws type error. | Use `className` utility classes (`className="flex-row p-4"`) or typed props. |
| **12**| Destructively mutating themes: `themeColors.background = "#fff"` | Assuming state is directly mutable. | Throws in strict mode or causes silent failure (read-only getter). | Use `setTheme(createTheme({ colors: { background: "#fff" } }))`. |
| **13**| Passing cell coordinates to DevTools MCP mouse tools | Assuming terminal coordinates use legacy cell columns/rows. | Clicks land near the top-left corner instead of the target element. | With SGR-Pixel (mode 1016), DevTools `vexart_click` takes **pixel coordinates** (`x`, `y`) matching screenshot dimensions directly. |
| **14**| Omitting `onCleanup` for intervals/subscriptions | Relying on garbage collection or component re-renders. | Severe memory leaks and background zombie CPU utilization. | Always register disposal via `onCleanup(() => unsub())`. |


## Partial (dirty-region) emission (default on)

Sending only damaged rectangles as Kitty `a=f,r=1` edits is ON by default behind a terminal capability probe, while at most 50 % of the
screen changed (whole frames above that); `VEXART_PARTIAL_EMIT=0|false|off` opts out, `force` skips the probe. It is never used inside tmux.
Validated on Ghostty 1.4.0 and a stand-in; not tested on Kitty or WezTerm. The capability probe edits an undisplayed image, so it is NOT an end-to-end check: a terminal may accept edits and still not repaint a displayed image; verify by eye with `scripts/partial-visual-check.tsx`. Engine: `packages/engine/src/ffi/partial-emit.ts`
(shared env rule `partialEmitMode`, damage computation, `setPartialEmit`), composition in `gpu-layer-compositor.ts` via `vexart_composite_recompose`
(only once the mode is armed).
Rust: `Context::recompose`, `Context::plan_recompose`, `Context::mark_composed`, `Context::set_partial_emit`, `Context::observe_terminal_input`; `ContextConfig::default()` leaves the mode off, `ContextConfig::from_env()` turns it on. Design, fallbacks and
validation commands: `docs/packages/native-wgpu-boundary.md` section 6.5. Equivalence harness:
`scripts/partial-equivalence.tsx`.
