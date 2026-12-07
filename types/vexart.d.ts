import { Accessor } from 'solid-js';
import { batch } from 'solid-js';
import { children } from 'solid-js';
import { createComponent } from 'solid-js';
import { createContext } from 'solid-js';
import { createEffect } from 'solid-js';
import { createMemo } from 'solid-js';
import { createSignal } from 'solid-js';
import { ErrorBoundary } from 'solid-js';
import { For } from 'solid-js';
import { Index } from 'solid-js';
import { JSX } from 'solid-js';
import { Match } from 'solid-js';
import { onCleanup } from 'solid-js';
import { onMount } from 'solid-js';
import { Show } from 'solid-js';
import { splitProps } from 'solid-js';
import { Switch } from 'solid-js';
import { untrack } from 'solid-js';
import { useContext } from 'solid-js';

/** @public */
declare type AnimationAccessor = (() => number) & {
    stop: () => void;
    cancel: () => void;
};

/** @public */
declare type AnimationSignal = [
AnimationAccessor,
(target: number) => void,
() => void
] & {
    stop: () => void;
    cancel: () => void;
};

/** @public */
export declare type AppContext = {
    /** The terminal instance */
    terminal: Terminal;
    /** The mount handle for suspend/resume/destroy */
    handle: MountHandle;
    /** Gracefully shut down the app */
    destroy: () => void;
};

/** @public */
export declare type AppRouteDefinition = {
    path: string;
    component: RouteComponent;
    layouts?: RouteLayoutComponent[];
    loading?: RouteComponent;
    error?: RouteErrorComponent;
    notFound?: RouteComponent;
    focusId?: string | null;
    keepAlive?: boolean;
};

/** @public */
export declare type AppRouteMatch = {
    route: AppRouteDefinition;
    params: RouteParams;
};

/** @public */
export declare type AppRouter = {
    current: () => AppRouterState;
    history: () => AppRouterState[];
    match: () => AppRouteMatch | null;
    push: (path: string, options?: NavigationOptions) => void;
    replace: (path: string, options?: NavigationOptions) => void;
    navigate: (path: string, options?: NavigationOptions) => void;
    back: () => boolean;
    forward: () => boolean;
};

/** @public */
export declare type AppRouterContextValue = AppRouter;

/** @public */
export declare type AppRouterFocusRestorer = (focusId: string, state: AppRouterState) => void;

/** @public */
export declare type AppRouterProviderProps = {
    router: AppRouter;
    children?: JSX.Element;
};

/** @public */
export declare type AppRouterState = {
    path: string;
    params: RouteParams;
};

/** Async validator — same signature but returns a Promise. */
/** @public */
export declare type AsyncFieldValidator<T> = (value: T, allValues: Record<string, any>) => Promise<string | undefined | null>;

/** @public */
declare const AVATAR_SIZE: {
    readonly SM: "sm";
    readonly DEFAULT: "default";
    readonly LG: "lg";
};

export declare type AvatarSize = (typeof AVATAR_SIZE)[keyof typeof AVATAR_SIZE];

/** @public */
declare const BADGE_VARIANT: {
    readonly DEFAULT: "default";
    readonly SECONDARY: "secondary";
    readonly OUTLINE: "outline";
    readonly DESTRUCTIVE: "destructive";
};

export declare type BadgeVariant = (typeof BADGE_VARIANT)[keyof typeof BADGE_VARIANT];

export { batch }

/** @public */
declare type BezierCmd = {
    kind: "bezier";
    x0: number;
    y0: number;
    cx: number;
    cy: number;
    x1: number;
    y1: number;
    color: number;
    width: number;
};

/** @public */
export declare const borders: {
    readonly rimTop: "#ffffff2e";
    readonly hairline: "#ffffff14";
    readonly glassRim: "#ffffff29";
};

/** @public */
export declare function Button(props: ButtonProps): JSX.Element;

/** @public */
export declare type ButtonProps = {
    /** Press handler — fires on Enter or Space when focused. */
    onPress?: () => void;
    /** Disabled state — not focusable, dimmed visual. */
    disabled?: boolean;
    /** Focus ID — override auto-generated focus ID. */
    focusId?: string;
    /** Render function — receives state, returns visual. */
    renderButton: (ctx: ButtonRenderContext) => JSX.Element;
};

/** @public */
export declare type ButtonRenderContext = {
    focused: boolean;
    pressed: boolean;
    disabled: boolean;
    /** Spread on the root element for click + keyboard + focus handling. */
    buttonProps: {
        focusable?: boolean;
        onPress: () => void;
    };
};

/** @public */
export declare class CanvasContext {
    /* Excluded from this release type: _commands */
    /** Current viewport transform — set by the render loop from props */
    viewport: Viewport;
    constructor(viewport?: Viewport);
    /* Excluded from this release type: _reset */
    /** Draw an anti-aliased line segment. */
    line(x0: number, y0: number, x1: number, y1: number, style: StrokeStyle): void;
    /** Draw a quadratic bezier curve. */
    bezier(x0: number, y0: number, cx: number, cy: number, x1: number, y1: number, style: StrokeStyle): void;
    /** Draw a circle or ellipse. */
    circle(cx: number, cy: number, radius: number, style?: ShapeStyle): void;
    /** Draw an ellipse. */
    ellipse(cx: number, cy: number, rx: number, ry: number, style?: ShapeStyle): void;
    /** Draw a regular polygon (3=triangle, 4=square, 5=pentagon, 6=hexagon, etc). */
    polygon(cx: number, cy: number, radius: number, sides: number, style?: ShapeStyle & {
        rotation?: number;
    }): void;
    /** Draw a rectangle (optionally rounded). */
    rect(x: number, y: number, w: number, h: number, style?: ShapeStyle & {
        radius?: number;
    }): void;
    /** Draw text at a position. */
    text(x: number, y: number, text: string, color: number): void;
    /** Draw a glow/halo effect (useful for node highlights). */
    glow(cx: number, cy: number, rx: number, ry: number, color: number, intensity?: number): void;
    /** Draw a pre-decoded RGBA image buffer, scaled to fit (x,y,w,h). */
    drawImage(x: number, y: number, w: number, h: number, data: Uint8Array, imgW: number, imgH: number, opacity?: number, opaque?: boolean): void;
    /** Fill a radial gradient (circle fade from center color to edge color). */
    radialGradient(cx: number, cy: number, radius: number, from: number, to: number): void;
    /** Fill a linear gradient in a rectangular area. angle in degrees (0=left→right, 90=top→bottom). */
    linearGradient(x: number, y: number, w: number, h: number, from: number, to: number, angle?: number): void;
    /** Paint a procedural nebula field. Prefer baking once into an offscreen buffer for performance-sensitive scenes. */
    nebula(x: number, y: number, w: number, h: number, stops: {
        color: number;
        position: number;
    }[], options?: {
        seed?: number;
        scale?: number;
        octaves?: number;
        gain?: number;
        lacunarity?: number;
        warp?: number;
        detail?: number;
        dust?: number;
    }): void;
    /** Paint a procedural starfield. Prefer baking once into an offscreen buffer for static scenes. */
    starfield(x: number, y: number, w: number, h: number, options?: {
        seed?: number;
        count?: number;
        clusterCount?: number;
        clusterStars?: number;
        warmColor?: number;
        neutralColor?: number;
        coolColor?: number;
    }): void;
}

/** @public */
declare type CanvasDrawCommand = DrawCmd;

/** @public */
declare type Capabilities = {
    /** Terminal emulator name */
    kind: TerminalKind;
    /** Kitty graphics protocol (pixel images) */
    kittyGraphics: boolean;
    /** Kitty Unicode placeholders (pixel images in tmux) */
    kittyPlaceholder: boolean;
    /** Kitty keyboard protocol (enhanced key events) */
    kittyKeyboard: boolean;
    /** Sixel graphics support */
    sixel: boolean;
    /** 24-bit true color (16M colors) */
    truecolor: boolean;
    /** SGR mouse protocol (1006) */
    mouse: boolean;
    /** SGR-Pixel mouse (mode 1016) — pixel-precision coordinates */
    mousePixel: boolean;
    /** Pixel coordinate origin: 0 for Kitty/Ghostty (0-based), 1 for WezTerm/foot/xterm (1-based) */
    mousePixelOrigin: 0 | 1;
    /** Focus in/out events (1004) */
    focus: boolean;
    /** Bracketed paste mode (2004) */
    bracketedPaste: boolean;
    /** Synchronized output (mode 2026) */
    syncOutput: boolean;
    /** Running inside tmux */
    tmux: boolean;
    /** Parent terminal behind tmux (if applicable) */
    parentKind: TerminalKind | null;
    /**
     * Best available Kitty graphics transmission mode.
     *   - "shm":    POSIX shared memory (fastest, ~0.01ms per frame)
     *   - "direct": base64 escape codes (universal, ~5-10ms per frame)
     *
     * Auto-detected during createTerminal(). SSH/remote → always "direct".
     */
    transmissionMode: "shm" | "direct";
};

/** @public */
export declare function Checkbox(props: CheckboxProps): JSX.Element;

/** @public */
export declare type CheckboxProps = {
    /** Whether the checkbox is checked. */
    checked: boolean;
    /** Called with the new value when toggled. */
    onChange?: (checked: boolean) => void;
    /** Disabled state. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Render function — receives state, returns visual. */
    renderCheckbox: (ctx: CheckboxRenderContext) => JSX.Element;
};

/** @public */
export declare type CheckboxRenderContext = ToggleRenderContext;

export { children }

/** @public */
declare type CircleCmd = {
    kind: "circle";
    cx: number;
    cy: number;
    rx: number;
    ry: number;
    fill?: number;
    stroke?: number;
    strokeWidth: number;
};

/** @public */
export declare const CLASS_NAME_UNKNOWN_BEHAVIOR: {
    readonly IGNORE: "ignore";
    readonly WARN: "warn";
    readonly ERROR: "error";
};

/** @public */
export declare type ClassNameDiagnostic = {
    className: string;
    reason: string;
    suggestion?: string;
};

/** @public */
export declare type ClassNameResolveOptions = {
    unknownClass?: ClassNameUnknownBehavior;
    onDiagnostic?: (diagnostic: ClassNameDiagnostic) => void;
};

/** @public */
export declare type ClassNameResolveResult = {
    props: VexartStyleProps;
    diagnostics: ClassNameDiagnostic[];
};

/** @public */
export declare type ClassNameUnknownBehavior = (typeof CLASS_NAME_UNKNOWN_BEHAVIOR)[keyof typeof CLASS_NAME_UNKNOWN_BEHAVIOR];

/**
 * Clear the className resolution cache.
 * Call after `setTheme()` if your app switches themes at runtime.
 * For apps that never switch themes (the common case), this is not needed.
 * @public
 */
export declare function clearClassNameCache(): void;

/** @public Clear active focus. */
export declare function clearFocus(): void;

/** @public */
export declare function clearSelection(): void;

/** @public */
export declare type CliResult = {
    code: number;
    output: string;
};

/** @public */
export declare function Code(props: CodeProps): JSX.Element;

/** @public */
export declare const CODE_DEFAULTS: CodeTheme;

/** @public */
export declare type CodeProps = {
    content: string;
    language?: string;
    /** Pluggable syntax highlighter. When omitted, renders plain monospaced lines. */
    highlighter?: Highlighter;
    width?: SizingUnit;
    height?: SizingUnit;
    /** Visual theme — all styling comes from here. */
    theme?: Partial<CodeTheme>;
    lineNumbers?: boolean;
    streaming?: boolean;
};

/** @public */
export declare type CodeTheme = {
    /** Background color. */
    bg: string | number;
    /** Default text foreground color. */
    fg: string | number;
    /** Line number foreground color. */
    lineNumberFg: string | number;
    /** Corner radius. */
    radius: number;
    /** Inner padding. */
    padding: number;
};

/** @public */
export declare const colors: {
    readonly background: "#09090b";
    readonly foreground: "#fafafa";
    readonly card: "#121216";
    readonly cardForeground: "#fafafa";
    readonly popover: "#16161cd9";
    readonly popoverForeground: "#fafafa";
    readonly primary: "#f4f4f5";
    readonly primaryHover: "#ffffff";
    readonly primaryForeground: "#09090b";
    readonly secondary: "#1f1f26";
    readonly secondaryForeground: "#e4e4e7";
    readonly muted: "#18181e";
    readonly mutedForeground: "#a1a1aa";
    readonly accent: "#272730";
    readonly accentForeground: "#fafafa";
    readonly destructive: "#ef4444";
    readonly destructiveForeground: "#fafafa";
    readonly border: "#ffffff1f";
    readonly input: "#ffffff29";
    readonly ring: "#a1a1aa";
    readonly ringSubtle: "#a1a1aa66";
    readonly transparent: "#00000000";
};

/** Color token map — keys match the default void tokens, values are hex strings. */
/** @public */
export declare type ColorTokens = {
    [K in keyof typeof colors]: string;
};

/** @public */
export declare function Combobox(props: ComboboxProps): JSX.Element;

/** @public */
export declare type ComboboxInputContext = {
    /** Current text in the input. */
    inputValue: string;
    /** Placeholder text. */
    placeholder: string;
    /** Whether the dropdown is open. */
    open: boolean;
    /** Whether the input is focused. */
    focused: boolean;
    /** Whether the combobox is disabled. */
    disabled: boolean;
    /** Currently selected label. */
    selectedLabel: string | undefined;
};

/** @public */
export declare type ComboboxOption = {
    value: string;
    label: string;
    disabled?: boolean;
};

/** @public */
export declare type ComboboxOptionContext = {
    /** Whether this option is highlighted via keyboard. */
    highlighted: boolean;
    /** Whether this option is the selected value. */
    selected: boolean;
    /** Whether this option is disabled. */
    disabled: boolean;
};

/** @public */
export declare type ComboboxProps = {
    /** Currently selected value. */
    value?: string;
    /** Called when a value is selected. */
    onChange?: (value: string) => void;
    /** All available options (filtering happens internally). */
    options: ComboboxOption[];
    /** Placeholder when no value. */
    placeholder?: string;
    /** Disabled state. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Custom filter function. Default: case-insensitive label contains. */
    filter?: (option: ComboboxOption, query: string) => boolean;
    /** Render the input area. */
    renderInput: (ctx: ComboboxInputContext) => JSX.Element;
    /** Render each option. */
    renderOption: (option: ComboboxOption, ctx: ComboboxOptionContext) => JSX.Element;
    /** Render the dropdown container. */
    renderContent?: (children: JSX.Element) => JSX.Element;
    /** Render empty state when no options match. */
    renderEmpty?: () => JSX.Element;
};

/** @public Properties that can animate on the compositor thread. */
declare const COMPOSITOR_PROPERTY: {
    readonly TRANSFORM: "transform";
    readonly OPACITY: "opacity";
};

/** @public */
declare type CompositorProperty = (typeof COMPOSITOR_PROPERTY)[keyof typeof COMPOSITOR_PROPERTY];

/** @public Per-corner radius values. */
declare type CornerRadii = {
    tl: number;
    tr: number;
    br: number;
    bl: number;
};

/** @public */
export declare function createApp(component: () => JSX.Element, options?: CreateAppOptions): Promise<AppContext>;

/** @public */
export declare type CreateAppOptions = {
    /** Keys that trigger app exit. Default: ["ctrl+c"] */
    quit?: string[];
    /** Engine mount options (maxFps, experimental, etc.) */
    mount?: MountOptions;
    /** Called when app is mounted and running */
    onReady?: (ctx: AppContext) => void;
    /** Called on unhandled error. Default: console.error + process.exit(1) */
    onError?: (error: Error) => void;
};

/** @public */
export declare function createAppRouter(routes: AppRouteDefinition[], initialPath?: string, options?: CreateAppRouterOptions): AppRouter;

/** @public */
export declare type CreateAppRouterOptions = {
    defaultFocusId?: string | null;
    restoreFocus?: boolean;
    onFocus?: AppRouterFocusRestorer;
};

/**
 * Reactive syntax highlighting helper.
 *
 * Accepts source code options and returns reactive line tokens and line count.
 * Handles synchronous and asynchronous highlighters, streaming debouncing,
 * and fallback token generation.
 *
 * @public
 */
export declare function createCode(options: CreateCodeOptions | string | (() => string)): CreateCodeResult;

/**
 * Options for `createCode` reactive helper.
 *
 * @public
 */
export declare type CreateCodeOptions = {
    content: string | (() => string);
    language?: string | (() => string | undefined);
    highlighter?: Highlighter | (() => Highlighter | undefined);
    defaultFg?: string | number | (() => string | number);
    streaming?: boolean | (() => boolean | undefined);
};

/**
 * Result of `createCode` reactive helper.
 *
 * @public
 */
export declare type CreateCodeResult = {
    tokens: Accessor<HighlightToken[][]>;
    lineCount: Accessor<number>;
};

export { createComponent }

export { createContext }

/** @public */
export declare function createDiff(diffText: string | (() => string)): {
    lines: Accessor<DiffLine[]>;
    stats: Accessor<DiffStats>;
};

export { createEffect }

/** Options for creating an extmark */
/** @public */
declare type CreateExtmarkOptions = Omit<Extmark, "id">;

/** @public */
export declare function createForm<T extends Record<string, any>>(options: FormOptions<T>): FormHandle<T>;

/** @public */
export declare const createListNavigation: typeof useListNavigation;

export { createMemo }

/** @public */
export declare function createParticleSystem(config: ParticleConfig): ParticleSystem;

/** @public */
export declare function createScrollHandle(scrollId: string): ScrollHandle;

export { createSignal }

/** @public */
export declare function createSpring(initial: number, config?: SpringConfig): AnimationSignal;

/**
 * Create named style definitions that resolve via className.
 *
 * Values are captured eagerly at call time. For reactive theme colors,
 * prefer utility classes (`bg-card`) or inline props.
 *
 * @example
 * ```ts
 * const s = createStyles({
 *   card: { padding: 24, backgroundColor: "#171717", cornerRadius: 14 },
 *   title: { fontSize: 20, fontWeight: 700, color: "#fafafa" },
 * })
 *
 * <box className={s.card}>
 *   <text className={s.title}>Hello</text>
 * </box>
 *
 * // Composable with utility classes:
 * <box className={`${s.card} hover:bg-accent`}>
 * ```
 * @public
 */
export declare function createStyles<T extends Record<string, VexartStyleProps>>(definitions: T): {
    [K in keyof T]: string;
};

/**
 * Shared hook managing text editing primitives for singleline and multiline inputs.
 *
 * @public
 */
export declare function createTextEditor(options: TextEditorOptions): TextEditorReturn;

/**
 * Create a theme definition from partial overrides.
 * Overrides are merged with the default void tokens.
 */
/** @public */
export declare function createTheme(overrides?: ThemeDefinition): Required<ThemeDefinition>;

/** @public */
export declare function createToaster(options: ToasterOptions): ToasterHandle;

/** @public */
export declare function createTransition(initial: number, config?: TransitionConfig): AnimationSignal;

/** @public */
export declare function createVoidToaster(options?: VoidToasterOptions): ToasterHandle;

/** @public */
export declare const darkTheme: Required<ThemeDefinition>;

/**
 * Format debug stats as a single-line string.
 * Useful for rendering in a text overlay.
 */
/** @public */
export declare function debugStatsLine(): string;

/**
 * Decode paste bytes to string — normalizes line endings.
 */
/** @public */
export declare function decodePasteBytes(bytes: Uint8Array | string): string;

/** @public */
export declare function defineConfig(config: VexartAppConfig): VexartAppConfig;

/** @public */
export declare const Dialog: typeof DialogRoot & {
    Overlay: typeof DialogOverlay;
    Content: typeof DialogContent;
    Close: typeof DialogClose;
};

/** @public Wrapper for a child element that closes the dialog when activated. */
export declare function DialogClose(props: DialogCloseProps): JSX.Element;

/** @public */
export declare type DialogCloseProps = {
    /** Element that closes the dialog when activated. */
    children?: JSX.Element;
};

/** @public The dialog panel that contains the content. */
export declare function DialogContent(props: DialogContentProps): JSX.Element;

/** @public */
export declare type DialogContentProps = {
    /** Content of the dialog panel. */
    children?: JSX.Element;
    /** Width of the dialog. Default: "fit" */
    width?: SizingUnit;
    /** Max width constraint. */
    maxWidth?: number;
    /** Padding inside the content area. */
    padding?: number;
    /** Corner radius. */
    cornerRadius?: number;
    /** Background color. */
    backgroundColor?: string | number;
};

/** @public */
export declare function DialogOverlay(props: DialogOverlayProps): JSX.Element;

/** @public */
export declare type DialogOverlayProps = {
    /** Background color of the overlay. Default: none (headless). */
    backgroundColor?: string | number;
    /** Backdrop blur radius. */
    backdropBlur?: number;
    /** Called when the overlay is clicked. Default: calls Dialog's onClose. */
    onClick?: () => void;
    children?: JSX.Element;
};

/** @public */
export declare type DialogProps = {
    /** Dialog content. Should contain Dialog.Overlay and/or Dialog.Content. */
    children?: JSX.Element;
    /** Called when the dialog should close (Escape key or overlay click). */
    onClose?: () => void;
};

declare function DialogRoot(props: DialogProps): JSX.Element;

/** @public */
export declare function Diff(props: DiffProps): JSX.Element;

/** @public */
export declare type DiffLine = {
    type: LineType;
    content: string;
    oldLineNum: number | null;
    newLineNum: number | null;
};

/** @public */
export declare type DiffProps = {
    diff: string;
    showLineNumbers?: boolean;
    width?: SizingUnit;
    /** Visual theme — all styling comes from here. */
    theme?: Partial<DiffTheme>;
    /** Custom line renderer. */
    children?: (line: DiffLine) => JSX.Element;
};

/** @public */
export declare type DiffStats = {
    added: number;
    removed: number;
    total: number;
};

/** @public */
export declare type DiffTheme = {
    /** Default text color. */
    fg: string | number;
    /** Muted text color (empty sign column). */
    muted: string | number;
    /** Container background. */
    bg: string | number;
    /** Container corner radius. */
    radius: number;
    /** Added line background. */
    addedBg: string | number;
    /** Removed line background. */
    removedBg: string | number;
    /** Context line background. */
    contextBg: string | number;
    /** Added sign (+) color. */
    addedSign: string | number;
    /** Removed sign (-) color. */
    removedSign: string | number;
    /** Line number foreground. */
    lineNumberFg: string | number;
    /** Line number background. */
    lineNumberBg: string | number;
    /** Hunk header background. */
    headerBg: string | number;
    /** Hunk header foreground. */
    headerFg: string | number;
    /** Horizontal padding for lines. */
    linePadding: number;
};

/** @public */
export declare function discoverAppRoutes(options?: RouteManifestOptions): Promise<FileSystemRouteManifest>;

/** @public */
export declare type DragOptions = {
    onDragStart?: (evt: NodeMouseEvent) => boolean | void;
    onDrag: (evt: NodeMouseEvent) => void;
    onDragEnd?: (evt: NodeMouseEvent) => void;
    disabled?: () => boolean;
    interaction?: InteractionBinding;
};

/** @public */
export declare type DragProps = {
    ref: (handle: NodeHandle) => void;
    onMouseDown: (evt: NodeMouseEvent) => void;
    onMouseMove: (evt: NodeMouseEvent) => void;
    onMouseUp: (evt: NodeMouseEvent) => void;
};

/** @public */
export declare type DragState = {
    dragging: () => boolean;
    dragProps: DragProps;
};

/** @public */
declare type DrawCmd = LineCmd | BezierCmd | CircleCmd | RectCmd | PolygonCmd | TextCmd | GlowCmd | ImageCmd | RadialGradientCmd | LinearGradientCmd | NebulaCmd | StarfieldCmd;

/** @public */
export declare const DropdownMenu: typeof DropdownMenuRoot & {
    Trigger: typeof DropdownMenuTrigger;
    Content: typeof DropdownMenuContent;
    Item: typeof DropdownMenuItem;
    Separator: typeof DropdownMenuSeparator;
    Label: typeof DropdownMenuLabel;
};

/** @public */
export declare function DropdownMenuContent(props: DropdownMenuContentProps): JSX.Element;

/** @public */
export declare type DropdownMenuContentProps = {
    children?: JSX.Element;
    width?: SizingUnit;
    minWidth?: number;
    maxWidth?: number;
    maxHeight?: number;
    sideOffset?: number;
    zIndex?: number;
    backgroundColor?: string | number;
    borderColor?: string | number;
    borderWidth?: number;
    cornerRadius?: number;
    padding?: number;
    shadow?: TGEProps["shadow"];
    scrollY?: boolean;
};

/** @public */
export declare type DropdownMenuContextValue = {
    open: () => boolean;
    setOpen: (open: boolean) => void;
    toggle: () => void;
    close: () => void;
};

/** @public */
export declare function DropdownMenuItem(props: DropdownMenuItemProps): JSX.Element;

/** @public */
export declare type DropdownMenuItemProps = {
    onSelect?: () => void;
    disabled?: boolean;
    destructive?: boolean;
    variant?: "default" | "destructive";
    inset?: boolean;
    children?: JSX.Element;
    paddingLeft?: number;
    paddingRight?: number;
    paddingTop?: number;
    paddingBottom?: number;
    gap?: number;
    cornerRadius?: number;
    opacity?: number;
    hoverStyle?: TGEProps["hoverStyle"];
    focusStyle?: TGEProps["focusStyle"];
};

/** @public */
export declare function DropdownMenuLabel(props: DropdownMenuLabelProps): JSX.Element;

/** @public */
export declare type DropdownMenuLabelProps = {
    children?: JSX.Element;
    paddingTop?: number;
    paddingBottom?: number;
    paddingLeft?: number;
    paddingRight?: number;
    inset?: boolean;
};

/** @public */
export declare type DropdownMenuProps = {
    /** Controlled open state. */
    open?: boolean;
    /** Initial open state when uncontrolled. Default: false. */
    defaultOpen?: boolean;
    /** Called when open state changes. */
    onOpenChange?: (open: boolean) => void;
    children?: JSX.Element;
};

declare function DropdownMenuRoot(props: DropdownMenuProps): JSX.Element;

/** @public */
export declare function DropdownMenuSeparator(props?: DropdownMenuSeparatorProps): JSX.Element;

/** @public */
export declare type DropdownMenuSeparatorProps = {
    backgroundColor?: string | number;
    paddingTop?: number;
    paddingBottom?: number;
};

/** @public */
export declare function DropdownMenuTrigger(props: DropdownMenuTriggerProps): JSX.Element;

/** @public */
export declare type DropdownMenuTriggerProps = {
    children?: JSX.Element;
};

/** @public */
export declare const easing: {
    readonly linear: (t: number) => number;
    readonly easeIn: (t: number) => number;
    readonly easeOut: (t: number) => number;
    readonly easeInOut: (t: number) => number;
    readonly easeInCubic: (t: number) => number;
    readonly easeOutCubic: (t: number) => number;
    readonly easeInOutCubic: (t: number) => number;
    readonly easeInQuart: (t: number) => number;
    readonly easeOutQuart: (t: number) => number;
    readonly easeInOutQuart: (t: number) => number;
    readonly easeOutBack: (t: number) => number;
    readonly easeOutElastic: (t: number) => number;
    readonly cubicBezier: (x1: number, y1: number, x2: number, y2: number) => EasingFn;
};

/** @public */
export declare type EasingFn = (t: number) => number;

export { ErrorBoundary }

/**
 * Extmarks system — inline text decorations for textarea/editors.
 *
 * Extmarks are positioned marks that attach to character ranges in a text buffer.
 * They survive edits (shift with insertions/deletions) and can represent:
 *   - Syntax highlighting ranges (via styleId)
 *   - Autocomplete ghost text (via ghost flag)
 *   - Search match highlights
 *   - Diagnostic underlines
 *   - Inline annotations
 *
 * Architecture:
 *   - ExtmarkManager manages a flat list of extmarks
 *   - Each extmark has a type (registered via registerType)
 *   - Types have a numeric ID for fast filtering
 *   - Extmarks are queried by type or by range
 *
 * Usage:
 *   const mgr = new ExtmarkManager()
 *   const searchType = mgr.registerType("search")
 *   const ghostType = mgr.registerType("ghost")
 *
 *   mgr.create({ start: 10, end: 15, typeId: searchType, styleId: style.getStyleId("search.match") })
 *   mgr.create({ start: 42, end: 42, typeId: ghostType, ghost: true, data: { text: "suggestion" } })
 *
 *   const searchMarks = mgr.getAllForTypeId(searchType)
 *   mgr.clear()
 */
/** A single extmark — a positioned decoration in a text buffer */
/** @public */
declare type Extmark = {
    id: number;
    /** Start character offset (inclusive) */
    start: number;
    /** End character offset (exclusive). For ghost text, start === end. */
    end: number;
    /** Type ID (from registerType) */
    typeId: number;
    /** Style ID (from SyntaxStyle.getStyleId) for visual rendering */
    styleId?: number;
    /** Foreground color override (packed RGBA) */
    fg?: number;
    /** Background color override (packed RGBA) */
    bg?: number;
    /** Priority for layering — higher wins on overlap */
    priority?: number;
    /** Ghost text flag — renders as semi-transparent text after the position */
    ghost?: boolean;
    /** Arbitrary data attached to this extmark */
    data?: Record<string, unknown>;
};

/**
 * ExtmarkManager — manages extmarks for a text buffer.
 *
 * Thread-safe for single-threaded use (no locks needed).
 * Extmarks are stored in a flat array sorted by start position.
 */
/** @public */
declare class ExtmarkManager {
    private extmarks;
    private types;
    private nextId;
    private nextTypeId;
    /** Register a named extmark type. Returns a numeric type ID. */
    registerType(name: string): number;
    /** Get the type ID for a registered type name. Returns 0 if not found. */
    getTypeId(name: string): number;
    /** Create a new extmark. Returns its unique ID. */
    create(opts: CreateExtmarkOptions): number;
    /** Remove an extmark by ID. */
    remove(id: number): boolean;
    /** Get an extmark by ID. */
    get(id: number): Extmark | undefined;
    /** Get all extmarks for a given type ID. */
    getAllForTypeId(typeId: number): Extmark[];
    /** Get all extmarks that overlap a character range [start, end). */
    getInRange(start: number, end: number): Extmark[];
    /** Get all extmarks on a specific line (given line start/end offsets). */
    getForLine(lineStart: number, lineEnd: number): Extmark[];
    /** Get all ghost text extmarks. */
    getGhostTexts(): Extmark[];
    /** Clear all extmarks. */
    clear(): void;
    /** Clear all extmarks of a specific type. */
    clearType(typeId: number): void;
    /** Get the total number of extmarks. */
    count(): number;
    /**
     * Adjust extmark positions after a text edit.
     *
     * @param editStart - Character offset where the edit starts.
     * @param oldEnd - Character offset where the old text ended.
     * @param newEnd - Character offset where the new text ends.
     */
    adjustForEdit(editStart: number, oldEnd: number, newEnd: number): void;
}

/** @public */
export declare type FieldState = {
    /** Current error message (undefined = valid). */
    error: () => string | undefined;
    /** Whether the field has been focused and blurred. */
    touched: () => boolean;
    /** Whether the value differs from initial. */
    dirty: () => boolean;
};

/**
 * Form validation system — reactive form state management.
 *
 * Creates reactive field state plus sync/async validation helpers.
 *
 * @public
 */
/** Validator returns error string or undefined/null for valid. */
/** @public */
export declare type FieldValidator<T> = (value: T, allValues: Record<string, any>) => string | undefined | null;

/** @public */
export declare type FileSystemRoute = {
    path: string;
    file: string;
    layouts: string[];
    loading?: string;
    error?: string;
    notFound?: string;
};

/** @public */
export declare type FileSystemRouteFile = {
    path: string;
    routePath: string;
    kind: RouteFileKind;
};

/** @public */
export declare type FileSystemRouteManifest = {
    root: string;
    appDir: string;
    routes: FileSystemRoute[];
    layouts: FileSystemRouteFile[];
    files: FileSystemRouteFile[];
};

/** @public Self-filter configuration applied to the element's own paint output. */
declare type FilterConfig = {
    /** Gaussian blur radius in px. Default: 0 (no blur). */
    blur?: number;
    /** Brightness: 0=black, 100=unchanged, 200=2x bright. */
    brightness?: number;
    /** Contrast: 0=grey, 100=unchanged, 200=high contrast. */
    contrast?: number;
    /** Saturation: 0=grayscale, 100=unchanged, 200=hyper-saturated. */
    saturate?: number;
    /** Grayscale: 0=unchanged, 100=full grayscale. */
    grayscale?: number;
    /** Invert: 0=unchanged, 100=fully inverted. */
    invert?: number;
    /** Sepia: 0=unchanged, 100=full sepia. */
    sepia?: number;
    /** Hue rotation in degrees (0-360). */
    hueRotate?: number;
};

/** @public */
export declare function focusedId(): string | null;

/** @public */
declare type FocusEvent_2 = {
    type: "focus";
    focused: boolean;
};
export { FocusEvent_2 as FocusEvent }

/** @public */
export declare type FocusHandle = {
    focused: () => boolean;
    focus: () => void;
    id: string;
};

/** @public */
export declare const font: {
    readonly xs: 10;
    readonly sm: 12;
    readonly base: 14;
    readonly lg: 16;
    readonly xl: 20;
    readonly "2xl": 24;
    readonly "3xl": 30;
    readonly "4xl": 36;
};

/**
 * Text layout — native Rust font measurement for Vexart.
 *
 * All text measurement uses vexart_font_measure (Rust/ttf-parser) via FFI.
 * This ensures measurement and MSDF rendering use identical font metrics.
 *
 * Word wrapping is implemented in TS with greedy word-wrap using
 * native per-word measurements — same algorithm as Rust's font::layout.
 *
 * Replaces the former Pretext + @napi-rs/canvas (Skia polyfill) path.
 */
/** @public */
declare type FontDescriptor = {
    family: string;
    size: number;
    weight?: number;
    style?: "normal" | "italic";
};

export { For }

/** @public */
export declare type FormHandle<T extends Record<string, any>> = {
    /** Reactive field values — form.values.fieldName() */
    values: {
        [K in keyof T]: () => T[K];
    };
    /** Reactive field errors — form.errors.fieldName() */
    errors: {
        [K in keyof T]: () => string | undefined;
    };
    /** Reactive field touched state — form.touched.fieldName() */
    touched: {
        [K in keyof T]: () => boolean;
    };
    /** Reactive field dirty state — form.dirty.fieldName() */
    dirty: {
        [K in keyof T]: () => boolean;
    };
    /** Set a field value. Runs sync validation if validateOnChange. */
    setValue: <K extends keyof T>(field: K, value: T[K]) => void;
    /** Set a field error manually. */
    setError: <K extends keyof T>(field: K, error: string | undefined) => void;
    /** Mark a field as touched (call on blur). Runs validation. */
    setTouched: <K extends keyof T>(field: K) => void;
    /** Whether any field has an error. */
    isValid: () => boolean;
    /** Whether the form is currently submitting. */
    submitting: () => boolean;
    /** Submit the form — validates, then calls onSubmit if valid. */
    submit: () => void;
    /** Reset to initial values, clear errors/touched/dirty. */
    reset: () => void;
    /** Get all current values as a plain object. */
    getValues: () => T;
};

/** @public */
export declare type FormOptions<T extends Record<string, any>> = {
    /** Initial values for all fields. */
    initialValues: T;
    /** Per-field sync validators. */
    validate?: {
        [K in keyof T]?: FieldValidator<T[K]>;
    };
    /** Per-field async validators (run on blur/submit). */
    validateAsync?: {
        [K in keyof T]?: AsyncFieldValidator<T[K]>;
    };
    /** Form-level validator — runs on submit after field validators. */
    validateForm?: (values: T) => Record<string, string> | undefined | null;
    /** Submit handler — only called when validation passes. */
    onSubmit: (values: T) => void | Promise<void>;
    /** Validate on every change (default: false — validate on blur/submit). */
    validateOnChange?: boolean;
};

/** @public */
export declare function getImageCacheStats(): {
    decodedCount: number;
    decodedBytes: number;
    pendingCount: number;
    scaledCacheCount: number;
    scaledEntries: number;
    scaledBytes: number;
};

/** @public */
declare function getSelection_2(): TextSelection | null;
export { getSelection_2 as getSelection }

/**
 * Get the current active theme definition (non-reactive snapshot).
 */
/** @public */
export declare function getTheme(): Required<ThemeDefinition>;

/**
 * Retrieve the currently registered theme token resolver, or null if none.
 * @public
 */
export declare function getThemeTokenResolver(): ThemeTokenResolver | null;

/**
 * Reactive theme version signal. Increments whenever `setTheme()` is called.
 * @public
 */
export declare const getThemeVersion: Accessor<number>;

/** @public */
export declare type Glow = {
    radius: number;
    color: number;
    intensity?: number;
};

/** @public */
declare type GlowCmd = {
    kind: "glow";
    cx: number;
    cy: number;
    rx: number;
    ry: number;
    color: number;
    intensity: number;
};

/** @public Glow effect configuration (pre-parse, accepts string | number colors). */
export declare type GlowConfig = {
    radius: number;
    color: string | number;
    intensity?: number;
};

/** @public */
export declare const glows: Record<"ring" | "destructive" | "success" | "ambient" | "primary", Glow>;

/** @public */
export declare type Gradient = {
    type: "linear";
    angle: number;
    from: string;
    to: string;
};

/** @public Gradient configuration (pre-parse, accepts string | number colors). */
declare type GradientConfig = {
    type: "linear";
    from: string | number;
    to: string | number;
    angle?: number;
} | {
    type: "radial";
    from: string | number;
    to: string | number;
};

/** @public */
export declare const gradients: {
    readonly card: {
        readonly type: "linear";
        readonly angle: 180;
        readonly from: "#18181f";
        readonly to: "#101014";
    };
    readonly glass: {
        readonly type: "linear";
        readonly angle: 180;
        readonly from: "#202029e6";
        readonly to: "#131318d9";
    };
    readonly primaryButton: {
        readonly type: "linear";
        readonly angle: 180;
        readonly from: "#ffffff";
        readonly to: "#e4e4e7";
    };
    readonly secondaryButton: {
        readonly type: "linear";
        readonly angle: 180;
        readonly from: "#2a2a35";
        readonly to: "#1c1c24";
    };
    readonly destructiveButton: {
        readonly type: "linear";
        readonly angle: 180;
        readonly from: "#f87171";
        readonly to: "#dc2626";
    };
    readonly subtle: {
        readonly type: "linear";
        readonly angle: 180;
        readonly from: "#16161d";
        readonly to: "#0e0e13";
    };
};

/** @beta */
export declare type GridAreaPlacement = string | {
    readonly rowStart: GridLineRef | "auto";
    readonly columnStart: GridLineRef | "auto";
    readonly rowEnd: GridLineRef | "auto";
    readonly columnEnd: GridLineRef | "auto";
};

/** @beta */
export declare type GridAutoFlow = "row" | "column" | "row-dense" | "column-dense";

/** @beta */
export declare type GridBreadth = number | GridPercent | "auto" | "min-content" | "max-content";

/** @beta */
export declare type GridContentAlignment = "start" | "end" | "center" | "space-between" | "space-around" | "space-evenly" | "stretch";

/** @beta */
export declare type GridErrorCode = "GRID_INVALID_VALUE" | "GRID_INVALID_TRACK" | "GRID_INVALID_REPEAT" | "GRID_TRACK_LIMIT" | "GRID_INVALID_AREA" | "GRID_CONFLICTING_PLACEMENT" | "GRID_INVALID_PLACEMENT" | "GRID_LINE_UNRESOLVED" | "GRID_UNSUPPORTED_ALIGNMENT" | "GRID_MEASURE_INVALID";

/** @beta */
export declare type GridFitContent = {
    readonly fitContent: number | GridPercent;
};

/** @beta */
export declare type GridFr = {
    readonly fr: number;
};

/** @beta */
export declare type GridItemAlignment = "start" | "end" | "center" | "stretch";

/** @beta */
export declare type GridLayoutError = {
    readonly code: GridErrorCode;
    readonly path: string;
    readonly nodeId: number;
};

/** @beta */
export declare type GridLineRef = number | {
    readonly name: string;
    readonly occurrence?: number;
} | {
    readonly span: number;
    readonly name?: string;
};

/** @beta */
export declare type GridMaxBreadth = GridBreadth | GridFr;

/** @beta */
export declare type GridMinMax = {
    readonly minmax: readonly [GridBreadth, GridMaxBreadth];
};

/** @beta */
export declare type GridPercent = {
    readonly percent: number;
};

/** @beta */
export declare type GridPlacement = {
    readonly start?: GridLineRef | "auto";
    readonly end?: GridLineRef | "auto";
};

/** @beta */
export declare type GridRepeatCount = number | "auto-fill" | "auto-fit";

/** @beta */
export declare type GridTrack = GridTrackSize | {
    readonly size: GridTrackSize;
    readonly before?: readonly string[];
    readonly after?: readonly string[];
} | {
    readonly repeat: {
        readonly count: GridRepeatCount;
        readonly tracks: readonly GridTrack[];
    };
};

/** @beta */
export declare type GridTrackSize = GridBreadth | GridFr | GridMinMax | GridFitContent;

/** @public */
export declare function H1(props: TypographyProps): JSX.Element;

/** @public */
export declare function H2(props: TypographyProps): JSX.Element;

/** @public */
export declare function H3(props: TypographyProps): JSX.Element;

/** @public */
export declare function H4(props: TypographyProps): JSX.Element;

/**
 * Pluggable syntax highlighting function.
 *
 * Accepts source code and an optional language identifier, and returns an array
 * of lines where each line is an array of HighlightTokens (or a Promise resolving to it).
 *
 * @public
 */
export declare type Highlighter = (content: string, language?: string) => Promise<HighlightToken[][]> | HighlightToken[][];

/**
 * Individual token with text and color for syntax highlighting.
 *
 * @public
 */
export declare type HighlightToken = {
    text: string;
    color: string | number;
};

/** @public */
export declare type HoverOptions = {
    onEnter?: () => void;
    onLeave?: () => void;
    delay?: number;
    leaveDelay?: number;
    disabled?: () => boolean;
};

/** @public */
export declare type HoverProps = {
    onMouseOver: (evt: NodeMouseEvent) => void;
    onMouseOut: (evt: NodeMouseEvent) => void;
};

/** @public */
export declare type HoverState = {
    hovered: () => boolean;
    hoverProps: HoverProps;
};

/** @public */
declare type ImageCmd = {
    kind: "image";
    x: number;
    y: number;
    w: number;
    h: number;
    data: Uint8Array;
    imgW: number;
    imgH: number;
    opacity: number;
    opaque?: boolean;
};

export { Index }

/** @public */
export declare function Input(props: InputProps): JSX.Element;

/** @public */
declare type InputEvent_2 = KeyEvent | MouseEvent_2 | FocusEvent_2 | PasteEvent | ResizeEvent;
export { InputEvent_2 as InputEvent }

/** @public */
export declare type InputProps = {
    value: string;
    onChange?: (value: string) => void;
    onSubmit?: (value: string) => void;
    placeholder?: string;
    disabled?: boolean;
    focusId?: string;
    /** Width. Default: "grow". */
    width?: SizingUnit;
    /** Height. Default: auto from theme padding + line height. */
    height?: number;
    /** Visual theme for self-rendering mode. Ignored when renderInput is set. */
    theme?: Partial<InputTheme>;
    /**
     * Optional render function for fully headless mode.
     * When provided, the Input delegates ALL visuals to this function
     * and ignores the theme prop.
     */
    renderInput?: (ctx: InputRenderContext) => JSX.Element;
};

/** @public */
export declare type InputRenderContext = {
    /** Current text value. */
    value: string;
    /** Text to display (value or placeholder). */
    displayText: string;
    /** Whether showing placeholder. */
    showPlaceholder: boolean;
    /** Cursor position (character index). */
    cursor: number;
    /** Whether the cursor blink is visible. */
    blink: boolean;
    /** Whether the input is focused. */
    focused: boolean;
    /** Whether the input is disabled. */
    disabled: boolean;
    /** Selection range [start, end] or null. */
    selection: [number, number] | null;
    /** Spread on the root element — adds focusable + click-to-focus support. */
    inputProps: {
        focusable?: boolean;
        onPress: () => void;
    };
};

/** @public */
export declare type InputSubscriber = (event: InputEvent_2) => void | boolean;

/** @public */
export declare type InputTheme = {
    /** Cursor / focused border accent color. */
    accent: string | number;
    /** Primary text color. */
    fg: string | number;
    /** Placeholder / muted text color. */
    muted: string | number;
    /** Background color. */
    bg: string | number;
    /** Border color when unfocused. */
    border: string | number;
    /** Corner radius. */
    radius: number;
    /** Inner padding (horizontal). */
    paddingX: number;
    /** Inner padding (vertical). */
    paddingY: number;
    /** Font size. */
    fontSize: number;
};

/** @public */
declare const INTERACTION_MODE: {
    readonly NONE: "none";
    readonly DRAG: "drag";
};

/** @public */
declare type InteractionBinding = "auto" | "none" | InteractionLayerState;

/** @public */
declare type InteractionLayerState = {
    ref: (handle: NodeHandle) => void;
    node: () => NodeHandle | null;
    mode: () => InteractionMode;
    begin: (mode?: Exclude<InteractionMode, "none">) => void;
    end: (mode?: Exclude<InteractionMode, "none">) => void;
};

/** @public */
declare type InteractionMode = (typeof INTERACTION_MODE)[keyof typeof INTERACTION_MODE];

/** @public Interactive style props usable in hoverStyle, activeStyle, and focusStyle. */
declare type InteractiveStyleProps = Partial<Pick<TGEProps, "backgroundColor" | "borderColor" | "borderWidth" | "cornerRadius" | "borderRadius" | "shadow" | "boxShadow" | "glow" | "gradient" | "backdropBlur" | "backdropBrightness" | "backdropContrast" | "backdropSaturate" | "backdropGrayscale" | "backdropInvert" | "backdropSepia" | "backdropHueRotate" | "opacity" | "filter">>;

export { JSX }

declare const KEY_BINDING_ACTION: {
    readonly CURSOR_LEFT: "cursor-left";
    readonly CURSOR_RIGHT: "cursor-right";
    readonly CURSOR_UP: "cursor-up";
    readonly CURSOR_DOWN: "cursor-down";
    readonly LINE_START: "line-start";
    readonly LINE_END: "line-end";
    readonly BUFFER_START: "buffer-start";
    readonly BUFFER_END: "buffer-end";
    readonly PAGE_UP: "page-up";
    readonly PAGE_DOWN: "page-down";
    readonly DELETE_BACK: "delete-back";
    readonly DELETE_FORWARD: "delete-forward";
    readonly SELECT_ALL: "select-all";
    readonly NEWLINE: "newline";
    readonly SUBMIT: "submit";
};

/** @public */
export declare type KeyBinding = {
    key: string;
    ctrl?: boolean;
    shift?: boolean;
    alt?: boolean;
    meta?: boolean;
    action: KeyBindingAction;
};

/** @public */
export declare type KeyBindingAction = (typeof KEY_BINDING_ACTION)[keyof typeof KEY_BINDING_ACTION];

/** @public */
export declare type KeyboardState = {
    key: () => KeyEvent | null;
    pressed: (name: string) => boolean;
};

/** @public */
export declare type KeyEvent = {
    type: "key";
    key: string;
    char: string;
    mods: Modifiers;
};

/** @public */
export declare function Large(props: TypographyProps): JSX.Element;

/** @public Computed layout geometry written each frame after layout. */
declare type LayoutRect = {
    x: number;
    y: number;
    width: number;
    height: number;
};

/** @public */
export declare function Lead(props: TypographyProps): JSX.Element;

/** @public */
export declare const lightTheme: Required<ThemeDefinition>;

/** @public */
export declare const LINE_TYPE: {
    readonly CONTEXT: "context";
    readonly ADDED: "added";
    readonly REMOVED: "removed";
    readonly HEADER: "header";
};

/** @public */
declare type LinearGradientCmd = {
    kind: "linearGradient";
    x: number;
    y: number;
    w: number;
    h: number;
    from: number;
    to: number;
    angle: number;
};

/**
 * Imperative drawing API for canvas nodes.
 * Draw commands are buffered during onDraw and consumed by the GPU renderer.
 */
/** @public */
declare type LineCmd = {
    kind: "line";
    x0: number;
    y0: number;
    x1: number;
    y1: number;
    color: number;
    width: number;
};

/** @public */
export declare type LineType = (typeof LINE_TYPE)[keyof typeof LINE_TYPE];

/** @public */
export declare function List(props: ListProps): JSX.Element;

/** @public */
export declare type ListItemContext = {
    selected: boolean;
    focused: boolean;
    index: number;
    /** Spread on the item element for click selection. */
    itemProps: {
        onPress: () => void;
    };
};

/** @public */
export declare type ListNavigationOptions = {
    /** Total number of items or reactive accessor returning total items. */
    count: number | (() => number);
    /** Currently selected/highlighted index or accessor. */
    selectedIndex?: number | (() => number);
    /** Called when an item is confirmed/selected (e.g. Enter key). */
    onSelect?: (index: number) => void;
    /** Called when selected index changes via navigation or programmatic update. */
    onSelectedChange?: (index: number) => void;
    /** Whether navigation wraps around at start/end. Default: false. */
    loop?: boolean;
    /** Navigation orientation. Default: "vertical". */
    orientation?: ListNavigationOrientation;
    /** Whether vim navigation keys (j/k or h/l) are enabled. Default: true. */
    vim?: boolean;
    /** Number of items to jump on PageUp / PageDown. Default: 5. */
    pageSize?: number | (() => number);
    /** Predicate returning whether an item at index is disabled. */
    isItemDisabled?: (index: number) => boolean;
};

/** @public */
export declare type ListNavigationOrientation = "vertical" | "horizontal" | "both";

/** @public */
export declare type ListNavigationReturn = {
    /** Reactive accessor for currently selected/highlighted index. */
    selectedIndex: Accessor<number>;
    /** Programmatically set selected index and trigger onSelectedChange. */
    setSelectedIndex: (index: number) => void;
    /** Key event handler. Returns true if the key was handled. */
    onKeyDown: (event: KeyEvent) => boolean;
    /** Move to next enabled item. */
    next: () => void;
    /** Move to previous enabled item. */
    prev: () => void;
    /** Move to first enabled item. */
    first: () => void;
    /** Move to last enabled item. */
    last: () => void;
    /** Jump forward by pageSize. */
    pageNext: () => void;
    /** Jump backward by pageSize. */
    pagePrev: () => void;
};

/** @public */
export declare type ListProps = {
    items: string[];
    selectedIndex: number;
    onSelectedChange?: (index: number) => void;
    onSelect?: (index: number) => void;
    disabled?: boolean;
    focusId?: string;
    /** Render each item. REQUIRED — no default visual. */
    renderItem: (item: string, ctx: ListItemContext) => JSX.Element;
    /** Render the list container. Default: vertical box. */
    renderList?: (children: JSX.Element) => JSX.Element;
};

/** @public */
export declare function Markdown(props: MarkdownProps): JSX.Element;

/** @public */
export declare type MarkdownProps = {
    content: string;
    /** Optional pluggable tokenizer (e.g. marked.Lexer.lex). Defaults to built-in fallback parser. */
    tokenizer?: MarkdownTokenizer;
    /** Optional pluggable syntax highlighter for code blocks. */
    highlighter?: Highlighter;
    /** Default text color (shorthand — overrides theme.fg). */
    color?: string | number;
    width?: SizingUnit;
    streaming?: boolean;
    /** Visual theme — all styling comes from here. */
    theme?: Partial<MarkdownTheme>;
};

/** @public */
export declare type MarkdownTheme = {
    /** Default text foreground. */
    fg: string | number;
    /** Muted/dim text (html fallback, etc). */
    muted: string | number;
    /** Heading color. */
    heading: string | number;
    /** Link color. */
    link: string | number;
    /** Bold text color. */
    bold: string | number;
    /** Italic text color. */
    italic: string | number;
    /** Inline code foreground. */
    codeFg: string | number;
    /** Inline code background. */
    codeBg: string | number;
    /** Code block theme (passed through to Code component). */
    codeBlockBg: string | number;
    /** Blockquote left border color. */
    blockquoteBorder: string | number;
    /** List bullet/number color. */
    listBullet: string | number;
    /** Table header background. */
    tableBg: string | number;
    /** Table header text color. */
    tableHeader: string | number;
    /** Horizontal rule color. */
    hrColor: string | number;
    /** Strikethrough text color. */
    del: string | number;
};

/**
 * Generic markdown token interface.
 *
 * @public
 */
export declare type MarkdownToken = {
    type: string;
    raw?: string;
    text?: string;
    tokens?: any[];
    [key: string]: any;
};

/**
 * Pluggable markdown tokenizer function contract.
 *
 * Accepts markdown source and returns an array of block tokens.
 * Compatible with `marked.Lexer.lex(src)`.
 *
 * @public
 */
export declare type MarkdownTokenizer = (src: string) => any[];

export { Match }

/** @public */
export declare function matchRoute(routes: AppRouteDefinition[], path: string): AppRouteMatch | null;

/** @public */
export declare const MD_DEFAULTS: MarkdownTheme;

/** Measure text dimensions (width and height) for a single line (no wrapping). */
/** @public */
export declare function measureText(text: string, fontIdOrOptions?: number | MeasureTextOptions): {
    width: number;
    height: number;
};

/** Options for single-line text width measurement. */
/** @public */
export declare type MeasureTextOptions = {
    fontId?: number;
    fontSize?: number;
    fontFamily?: string;
    fontWeight?: number;
    fontStyle?: string;
};

/** Measure text width for a single line (no wrapping). Uses native Rust FFI. */
/** @public */
export declare function measureTextWidth(text: string, fontIdOrOptions?: number | MeasureTextOptions): number;

/** @public */
export declare function mergeClassNameProps<T extends Record<string, unknown>>(props: T, className?: string | null): T & VexartStyleProps;

/** @public */
export declare function mergeConfig(config?: VexartAppConfig): Required<VexartAppConfig>;

/**
 * Input event types for @vexart/engine.
 *
 * All parsed input is normalized to one of these event types.
 * The parser transforms raw stdin bytes → typed events.
 */
/** @public */
export declare type Modifiers = {
    shift: boolean;
    alt: boolean;
    ctrl: boolean;
    meta: boolean;
};

/** @public */
export declare function mountApp(component: () => JSX.Element, options?: MountAppOptions): Promise<MountHandle>;

/** @public */
export declare type MountAppOptions = {
    terminal?: Terminal;
    mount?: MountOptions;
};

/** @public */
export declare type MountHandle = {
    suspend: () => void;
    resume: () => void;
    suspended: () => boolean;
    destroy: () => void;
};

/** @public */
export declare type MountOptions = {
    maxFps?: number;
    experimental?: {
        idleMaxFps?: number;
        interactionMaxFps?: number;
        frameBudgetMs?: number;
        forceLayerRepaint?: boolean;
        nativePresentation?: boolean;
        nativeLayerRegistry?: boolean;
    };
};

/** @public */
declare const MOUSE_ACTION: {
    readonly PRESS: "press";
    readonly RELEASE: "release";
    readonly MOVE: "move";
    readonly SCROLL: "scroll";
};

/** @public */
export declare type MouseAction = (typeof MOUSE_ACTION)[keyof typeof MOUSE_ACTION];

/** @public */
export declare const MouseButton: {
    readonly LEFT: 0;
    readonly MIDDLE: 1;
    readonly RIGHT: 2;
    readonly RELEASE: 3;
    readonly SCROLL_UP: 64;
    readonly SCROLL_DOWN: 65;
};

/** @public */
declare type MouseEvent_2 = {
    type: "mouse";
    action: MouseAction;
    button: number;
    x: number;
    y: number;
    mods: Modifiers;
};
export { MouseEvent_2 as MouseEvent }

/** @public */
export declare type MouseState = {
    mouse: () => MouseEvent_2 | null;
    pos: () => {
        x: number;
        y: number;
    };
};

/** @public */
export declare type MutationOptions<T, V> = {
    /** Called before the mutation — return optimistic data to set immediately. */
    onMutate?: (variables: V) => T | undefined;
    /** Called on success. */
    onSuccess?: (data: T, variables: V) => void;
    /** Called on error. Receives the previous data for rollback. */
    onError?: (error: Error, variables: V, previousData: T | undefined) => void;
    /** Called after success or error. */
    onSettled?: (data: T | undefined, error: Error | undefined, variables: V) => void;
};

/** @public */
export declare type MutationResult<T, V> = {
    /** The result of the last successful mutation. */
    data: () => T | undefined;
    /** Whether the mutation is in progress. */
    loading: () => boolean;
    /** Error from the last mutation attempt. */
    error: () => Error | undefined;
    /** Trigger the mutation. */
    mutate: (variables: V) => Promise<T | undefined>;
    /** Reset state to idle. */
    reset: () => void;
};

/** @public */
export declare function Muted(props: TypographyProps): JSX.Element;

/** @public */
export declare type NavigationOptions = {
    replace?: boolean;
    focusId?: string | null;
};

/** @public */
declare type NebulaCmd = {
    kind: "nebula";
    x: number;
    y: number;
    w: number;
    h: number;
    stops: {
        color: number;
        position: number;
    }[];
    seed: number;
    scale: number;
    octaves: number;
    gain: number;
    lacunarity: number;
    warp: number;
    detail: number;
    dust: number;
};

/** Return the next UTF-16 offset on a Unicode codepoint boundary. */
export declare function nextCodePointOffset(text: string, offset: number): number;

/** @public */
export declare type NodeHandle = {
    readonly id: number;
    readonly kind: string;
    readonly layout: LayoutRect;
    readonly isDestroyed: boolean;
    readonly text?: string;
    readonly props: Readonly<Record<string, unknown>>;
    readonly imageState?: "idle" | "loading" | "loaded" | "error";
    readonly canvasCommands?: readonly CanvasDrawCommand[];
    readonly canvasDrawCacheKey?: string;
    focus: () => void;
    blur: () => void;
    readonly isFocused: boolean;
    readonly children: NodeHandle[];
    readonly parent: NodeHandle | null;
};

/** @public Mouse event passed to onMouseDown, onMouseUp, onMouseMove, onMouseOver, and onMouseOut handlers. */
export declare type NodeMouseEvent = {
    /** Pointer X in absolute pixels (screen-space). */
    x: number;
    /** Pointer Y in absolute pixels (screen-space). */
    y: number;
    /** Pointer X relative to the node's layout origin. */
    nodeX: number;
    /** Pointer Y relative to the node's layout origin. */
    nodeY: number;
    /** Node layout width — useful for ratio calculations (e.g. slider). */
    width: number;
    /** Node layout height. */
    height: number;
};

/** @public */
export declare function normalizePath(path: string): string;

export { onCleanup }

/** @public */
export declare function onInput(handler: InputSubscriber): () => void;

export { onMount }

/** @public */
export declare function onPostScroll(cb: () => void): () => void;

/**
 * OverlayRoot — attach visual content to the root overlay plane.
 *
 * @public
 */
export declare function OverlayRoot(props: OverlayRootProps): JSX.Element;

/** @public */
export declare type OverlayRootProps = {
    children?: JSX.Element;
    zIndex?: number;
};

/** @public */
export declare function P(props: TypographyProps): JSX.Element;

/** @public */
export declare function Page(props: PageProps): JSX.Element;

/** @public */
export declare type PageProps = TGEProps & {
    children?: JSX.Element;
};

/** @public */
export declare function parseDiff(diff: string): DiffLine[];

/** @public */
export declare const parseFallbackMarkdown: typeof parseMarkdown;

/**
 * Built-in lightweight zero-dependency markdown block parser.
 *
 * Parses headings, code blocks, blockquotes, lists, tables, hr, and paragraphs.
 *
 * @public
 */
export declare function parseMarkdown(src: string): any[];

/** @public */
declare type ParticleConfig = {
    /** Number of particles. */
    count: number;
    /** World-space bounds for spawning. */
    bounds: {
        x: number;
        y: number;
        w: number;
        h: number;
    };
    /** Min/max radius in pixels. */
    radius?: {
        min: number;
        max: number;
    };
    /** Min/max velocity (pixels per second). */
    speed?: {
        min: number;
        max: number;
    };
    /** Base color (packed RGBA u32). Alpha varies per particle. */
    color?: number;
    /** Min/max alpha (0-255). */
    alpha?: {
        min: number;
        max: number;
    };
    /** Min/max lifetime in seconds (0 = immortal). */
    lifetime?: {
        min: number;
        max: number;
    };
    /** Enable glow effect on particles. */
    glow?: boolean;
    /** Glow radius multiplier (default 3). */
    glowRadius?: number;
    /** Glow intensity (0-100, default 40). */
    glowIntensity?: number;
    /** Enable twinkle (alpha oscillation). */
    twinkle?: boolean;
    /** Twinkle speed multiplier (default 1). */
    twinkleSpeed?: number;
    /** Drift direction bias in pixels per second. */
    drift?: {
        dx: number;
        dy: number;
    };
};

/** @public */
declare type ParticleSystem = {
    /** Advance simulation by dt seconds. */
    tick: (dt: number) => void;
    /** Draw particles to a CanvasContext. */
    draw: (ctx: CanvasContext) => void;
    /** Reset all particles (re-randomize). */
    reset: () => void;
    /** Current particle count. */
    count: number;
};

/** @public */
export declare type PasteEvent = {
    type: "paste";
    text: string;
};

/** @public */
declare type PolygonCmd = {
    kind: "polygon";
    cx: number;
    cy: number;
    radius: number;
    sides: number;
    rotation: number;
    fill?: number;
    stroke?: number;
    strokeWidth: number;
};

/** @public */
export declare function Popover(props: PopoverProps): JSX.Element;

/** @public */
export declare type PopoverProps = {
    /** Controlled open state. */
    open: boolean;
    /** Called when open state should change. */
    onOpenChange: (open: boolean) => void;
    /** Render the trigger element. */
    renderTrigger: (ctx: PopoverTriggerContext) => JSX.Element;
    /** Render the popover content (only when open). */
    renderContent: () => JSX.Element;
    /** Placement. Default: "bottom". */
    placement?: "top" | "bottom" | "left" | "right";
    /** Offset from trigger. Default: 4. */
    offset?: number;
    /** Whether the popover traps focus and blocks background interaction. Default: true. */
    modal?: boolean;
};

/** @public */
export declare type PopoverTriggerContext = {
    open: boolean;
    toggle: () => void;
};

/** @public */
export declare function Portal(props: PortalProps): JSX.Element;

/** @public */
export declare type PortalProps = {
    children?: JSX.Element;
};

/** @public Event passed to onPress handlers. Supports stopPropagation like DOM events. */
export declare type PressEvent = {
    /** Prevent the event from bubbling to parent nodes. */
    stopPropagation: () => void;
    /** Whether stopPropagation() was called. */
    readonly propagationStopped: boolean;
};

/** Return the previous UTF-16 offset on a Unicode codepoint boundary. */
export declare function previousCodePointOffset(text: string, offset: number): number;

/** @public */
export declare function ProgressBar(props: ProgressBarProps): JSX.Element;

/** @public */
export declare type ProgressBarProps = {
    value: number;
    max?: number;
    width?: number;
    height?: number;
    /** Render function — receives computed values, returns visual. */
    renderBar: (ctx: ProgressBarRenderContext) => JSX.Element;
};

/** @public */
export declare type ProgressBarRenderContext = {
    /** Value between 0 and 1. */
    ratio: number;
    /** Computed fill width in px. */
    fillWidth: number;
    /** Total bar width in px. */
    width: number;
    /** Bar height in px. */
    height: number;
    /** Raw value. */
    value: number;
    /** Max value. */
    max: number;
};

/** @public */
export declare function pushFocusScope(): () => void;

/** @public */
export declare type QueryOptions = {
    /** Whether to run the query immediately. Default: true. */
    enabled?: boolean;
    /** Auto-refetch interval in ms. 0 = disabled. Default: 0. */
    refetchInterval?: number;
    /** Retry count on error. Default: 0. */
    retry?: number;
    /** Retry delay in ms. Default: 1000. */
    retryDelay?: number;
};

/**
 * Data fetching hooks for UI state.
 * These helpers expose lightweight query and mutation primitives for Solid-based apps.
 */
/** @public */
export declare type QueryResult<T> = {
    /** The fetched data (undefined while loading or on error). */
    data: () => T | undefined;
    /** Whether the query is currently fetching. */
    loading: () => boolean;
    /** Error from the last fetch attempt. */
    error: () => Error | undefined;
    /** Re-run the query. */
    refetch: () => void;
    /** Manually set the data (for optimistic updates). */
    mutate: (data: T | ((prev: T | undefined) => T)) => void;
};

/** @public */
declare type RadialGradientCmd = {
    kind: "radialGradient";
    cx: number;
    cy: number;
    radius: number;
    from: number;
    to: number;
};

/** @public */
export declare function RadioGroup(props: RadioGroupProps): JSX.Element;

/** @public */
export declare type RadioGroupProps = {
    /** Currently selected value. */
    value?: string;
    /** Called with the new value when selection changes. */
    onChange?: (value: string) => void;
    /** List of radio options. */
    options: RadioOption[];
    /** Disabled — entire group is not focusable. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Render each option. Receives the option + context. */
    renderOption: (option: RadioOption, ctx: RadioOptionContext) => JSX.Element;
    /** Render the container wrapping all options. Default: column box. */
    renderGroup?: (children: JSX.Element) => JSX.Element;
};

/** @public */
export declare type RadioOption = {
    value: string;
    label: string;
    disabled?: boolean;
};

/** @public */
export declare type RadioOptionContext = {
    /** Whether this option is currently selected. */
    selected: boolean;
    /** Whether this specific option is focused (selected + group focused). */
    focused: boolean;
    /** Whether this option is disabled. */
    disabled: boolean;
    /** Index of this option. */
    index: number;
    /** Spread on the option element for click selection. */
    optionProps: {
        onPress: () => void;
    };
};

/** @public */
export declare const radius: {
    readonly sm: number;
    readonly md: number;
    readonly lg: 10;
    readonly xl: number;
    readonly xxl: number;
    readonly full: 9999;
};

/** @public */
declare type RectCmd = {
    kind: "rect";
    x: number;
    y: number;
    w: number;
    h: number;
    fill?: number;
    stroke?: number;
    strokeWidth: number;
    radius: number;
};

/** Register a font for use with Vexart text rendering. */
/** @public */
export declare function registerFont(id: number, desc: FontDescriptor): void;

/** @public */
export declare function releasePointerCapture(nodeId: number): void;

/** @public Release scroll state for an unmounted scroll container. */
export declare function releaseScrollHandle(scrollId: string): void;

/** @public */
export declare type ResizeEvent = {
    type: "resize";
};

/** @public */
declare type ResizeHandler = (size: TerminalSize) => void;

/** @public */
export declare function resolveClassName(className: string | undefined | null, options?: ClassNameResolveOptions): ClassNameResolveResult;

/** @public */
export declare const ROUTE_FILE_KIND: {
    readonly PAGE: "page";
    readonly LAYOUT: "layout";
    readonly LOADING: "loading";
    readonly ERROR: "error";
    readonly NOT_FOUND: "not-found";
};

/** @public */
export declare const ROUTE_FOCUS_ID = "vexart-route-root";

/** @public */
export declare type RouteComponent = (props: {
    params: RouteParams;
}) => JSX.Element;

/** @public */
export declare type RouteErrorComponent = (props: {
    error: unknown;
    params: RouteParams;
}) => JSX.Element;

/** @public */
export declare type RouteFileKind = (typeof ROUTE_FILE_KIND)[keyof typeof ROUTE_FILE_KIND];

/** @public */
export declare function routeFilePathToRoutePath(file: string, options?: RouteManifestOptions): string;

/** @public */
export declare type RouteLayoutComponent = (props: {
    children: JSX.Element;
    params: RouteParams;
}) => JSX.Element;

/** @public */
export declare type RouteManifestOptions = {
    root?: string;
    appDir?: string;
};

/** @public */
export declare function RouteOutlet(props: RouteOutletProps): () => JSX.Element;

/** @public */
export declare type RouteOutletProps = {
    router?: AppRouter;
    notFound?: RouteComponent;
};

/** @public */
export declare type RouteParams = Record<string, string>;

/** @public */
export declare function RouterProvider(props: AppRouterProviderProps): JSX.Element;

/** @public */
export declare function runCli(argv?: string[]): Promise<CliResult>;

/**
 * scroll.ts — programmatic scroll state
 *
 * Provides scroll handles for programmatic scroll control.
 * Flexily layout output drives scroll geometry;
 * scroll state is managed TS-side.
 *
 * The ScrollHandle API is preserved for API continuity. Scroll positions
 * are tracked in this module; the vexart composite layer handles the
 * scissor clipping during paint (paint-side, unchanged).
 *
 * Scroll IDs are stable strings shared by scroll containers and handles.
 */
/** @public */
export declare type ScrollHandle = {
    readonly scrollX: number;
    readonly scrollY: number;
    readonly contentWidth: number;
    readonly contentHeight: number;
    readonly viewportWidth: number;
    readonly viewportHeight: number;
    readonly y: number;
    readonly height: number;
    readonly scrollHeight: number;
    readonly scrollTop: number;
    scrollTo: (y: number) => void;
    scrollBy: (dy: number) => void;
    scrollIntoView: (y: number, height: number) => void;
    readonly scrollId: string;
    /* Excluded from this release type: _scrollId */
};

/** @public */
export declare function ScrollView(props: ScrollViewProps): JSX.Element;

/** @public */
export declare type ScrollViewProps = {
    /** Ref callback — receives a ScrollHandle for programmatic control. */
    ref?: (handle: ScrollHandle) => void;
    width?: SizingUnit;
    height?: SizingUnit;
    scrollX?: boolean;
    scrollY?: boolean;
    scrollSpeed?: number;
    /** Show scrollbar. Default: true (auto-hides when content fits). */
    showScrollbar?: boolean;
    scrollbarTrackColor?: string | number;
    scrollbarThumbColor?: string | number;
    backgroundColor?: string | number;
    cornerRadius?: number;
    borderColor?: string | number;
    borderWidth?: number;
    direction?: "row" | "column";
    padding?: number;
    paddingX?: number;
    paddingY?: number;
    gap?: number;
    alignX?: "left" | "right" | "center";
    alignY?: "top" | "bottom" | "center";
    children?: JSX.Element;
};

/** @public */
export declare const Select: typeof SelectRoot & {
    Trigger: typeof SelectTrigger;
    Content: typeof SelectContent;
    Item: typeof SelectItem;
};

/** @public */
export declare function SelectContent(props: SelectContentProps): JSX.Element;

/** @public */
export declare type SelectContentProps = {
    children?: JSX.Element;
};

/** @public */
export declare function SelectItem(props: SelectItemProps): JSX.Element;

/** @public */
export declare type SelectItemProps = {
    value: string;
    disabled?: boolean;
    children?: JSX.Element;
};

/** @public */
export declare type SelectOption = {
    value: string;
    label: string;
    disabled?: boolean;
};

/** @public */
export declare type SelectOptionContext = {
    /** Whether this option is currently highlighted via keyboard. */
    highlighted: boolean;
    /** Whether this option is the selected value. */
    selected: boolean;
    /** Whether this option is disabled. */
    disabled: boolean;
};

/** @public */
export declare type SelectProps = {
    /** Currently selected value. */
    value?: string;
    /** Called with the new value when an option is selected. */
    onChange?: (value: string) => void;
    /** Options list. */
    options?: SelectOption[];
    /** Placeholder text when no value is selected. */
    placeholder?: string;
    /** Disabled state — not focusable. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Render the trigger element. Receives context about current state. */
    renderTrigger?: (ctx: SelectTriggerContext) => JSX.Element;
    /** Render each option. Receives the option + context. */
    renderOption?: (option: SelectOption, ctx: SelectOptionContext) => JSX.Element;
    /** Render the dropdown container wrapping options. Default: just children. */
    renderContent?: (children: JSX.Element) => JSX.Element;
    /** Children — for compound component pattern (advanced). */
    children?: JSX.Element;
};

declare function SelectRoot(props: SelectProps): JSX.Element;

/** @public */
export declare function SelectTrigger(props: SelectTriggerProps): JSX.Element;

/** @public */
export declare type SelectTriggerContext = {
    /** Currently selected label (or undefined). */
    selectedLabel: string | undefined;
    /** Placeholder text. */
    placeholder: string;
    /** Whether the dropdown is open. */
    open: boolean;
    /** Whether this element is focused. */
    focused: boolean;
    /** Whether the select is disabled. */
    disabled: boolean;
};

/** @public */
export declare type SelectTriggerProps = {
    children?: JSX.Element;
};

/** @public */
export declare function setFocus(id: string | null): void;

/** @public */
export declare function setPointerCapture(nodeId: number): void;

/** @public */
export declare function setSelection(sel: TextSelection | null): void;

/**
 * Switch the active theme at runtime.
 * Updates all reactive color signals — only subscribed components re-render.
 */
/** @public */
export declare function setTheme(theme: Required<ThemeDefinition>): void;

/**
 * Register the global theme token resolver for className resolution.
 * @public
 */
export declare function setThemeTokenResolver(resolver: ThemeTokenResolver | null): void;

/** @public */
export declare type Shadow = {
    x: number;
    y: number;
    blur: number;
    color: number;
};

/** @public Shadow definition (pre-parse, accepts string | number colors). */
export declare type ShadowConfig = {
    x: number;
    y: number;
    blur: number;
    color: string | number;
};

/** @public */
export declare const shadows: Record<"xs" | "sm" | "md" | "lg" | "xl", Shadow[]>;

/** @public */
declare type ShapeStyle = {
    fill?: number;
    stroke?: number;
    strokeWidth?: number;
    glow?: {
        color: number;
        radius: number;
        intensity?: number;
    };
};

export { Show }

/** Supported sizing keywords. @public */
declare type SizingKeyword = "fit" | "grow" | "auto" | "fill";

/** Sizing percentage token (e.g. "100%", "50%"). @public */
declare type SizingPercent = `${number}%`;

/** Sizing pixel token (e.g. "100px", "20px"). @public */
declare type SizingPx = `${number}px`;

/** Sizing dimension unit for width and height. @public */
declare type SizingUnit = number | SizingKeyword | SizingPercent | SizingPx;

/** @public */
export declare function Slider(props: SliderProps): JSX.Element;

/** @public */
export declare type SliderProps = {
    /** Current value. */
    value: number;
    /** Called when value changes. */
    onChange: (value: number) => void;
    /** Minimum value. Default: 0. */
    min?: number;
    /** Maximum value. Default: 100. */
    max?: number;
    /** Step increment. Default: 1. */
    step?: number;
    /** Large step (Page Up/Down). Default: step * 10. */
    largeStep?: number;
    /** Disabled state. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Render function. */
    renderSlider: (ctx: SliderRenderContext) => JSX.Element;
};

/** @public */
export declare type SliderRenderContext = {
    /** Current value. */
    value: number;
    /** Min value. */
    min: number;
    /** Max value. */
    max: number;
    /** Value as percentage 0-100. */
    percentage: number;
    /** Whether the slider is focused. */
    focused: boolean;
    /** Whether the slider is disabled. */
    disabled: boolean;
    /** Whether the user is currently dragging the slider. */
    dragging: boolean;
    /** Spread these props on the track element for mouse interaction. */
    trackProps: SliderTrackProps;
};

/** @public */
export declare type SliderTrackProps = {
    ref: (handle: any) => void;
    onMouseDown: (evt: NodeMouseEvent) => void;
    onMouseMove: (evt: NodeMouseEvent) => void;
    onMouseUp: (evt: NodeMouseEvent) => void;
    focusable?: boolean;
    onPress?: () => void;
};

/** @public */
export declare function Small(props: TypographyProps): JSX.Element;

/** @public */
export declare const space: {
    readonly px: 1;
    readonly 0.5: 2;
    readonly 1: 4;
    readonly 1.5: 6;
    readonly 2: 8;
    readonly 2.5: 10;
    readonly 3: 12;
    readonly 3.5: 14;
    readonly 4: 16;
    readonly 5: 20;
    readonly 6: 24;
    readonly 7: 28;
    readonly 8: 32;
    readonly 9: 36;
    readonly 10: 40;
};

export { splitProps }

/** @public */
export declare type SpringConfig = {
    stiffness?: number;
    damping?: number;
    mass?: number;
    precision?: number;
    compositor?: {
        nodeId: number;
        property: CompositorProperty;
    };
};

/** @public */
declare type StarfieldCmd = {
    kind: "starfield";
    x: number;
    y: number;
    w: number;
    h: number;
    seed: number;
    count: number;
    clusterCount: number;
    clusterStars: number;
    warmColor: number;
    neutralColor: number;
    coolColor: number;
};

/** @public */
declare type StrokeStyle = {
    color: number;
    width?: number;
};

export { Switch }

/** @public */
export declare type SwitchProps = {
    /** Whether the switch is on. */
    checked: boolean;
    /** Called with the new value when toggled. */
    onChange?: (checked: boolean) => void;
    /** Disabled state. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Render function — receives state, returns visual. */
    renderSwitch: (ctx: SwitchRenderContext) => JSX.Element;
};

/** @public */
export declare type SwitchRenderContext = ToggleRenderContext;

/** @public */
export declare type TabItem = {
    label: string;
    content: () => JSX.Element;
};

/** @public */
export declare function Table(props: TableProps): JSX.Element;

/** @public */
export declare type TableCellContext = {
    selected: boolean;
    focused: boolean;
    rowIndex: number;
    /** Spread on the row element for click selection. */
    rowProps: {
        onPress: () => void;
    };
};

/** @public */
export declare type TableColumn = {
    key: string;
    header: string;
    width?: number | "grow";
    align?: "left" | "center" | "right";
};

/** @public */
export declare type TableProps = {
    columns: TableColumn[];
    data: Record<string, any>[];
    selectedRow?: number;
    onSelectedRowChange?: (index: number) => void;
    onRowSelect?: (index: number, row: Record<string, any>) => void;
    showHeader?: boolean;
    disabled?: boolean;
    focusId?: string;
    /** Render a header cell. If not provided, header is not rendered. */
    renderHeader?: (column: TableColumn) => JSX.Element;
    /** Render a data cell. REQUIRED — no default visual. */
    renderCell: (value: any, column: TableColumn, rowIndex: number, ctx: TableCellContext) => JSX.Element;
    /** Render a row container. Default: horizontal box. */
    renderRow?: (children: JSX.Element, rowIndex: number, ctx: TableCellContext) => JSX.Element;
    /** Render the table container. Default: vertical box. */
    renderTable?: (children: JSX.Element) => JSX.Element;
};

/** @public */
export declare type TabRenderContext = {
    active: boolean;
    focused: boolean;
    index: number;
    /** Spread on the tab header element for click-to-switch. */
    tabProps: {
        onPress: () => void;
    };
};

/** @public */
export declare function Tabs(props: TabsProps): JSX.Element;

/** @public */
declare const TABS_VARIANT: {
    readonly DEFAULT: "default";
    readonly LINE: "line";
};

/** @public */
export declare type TabsProps = {
    activeTab: number;
    onTabChange?: (index: number) => void;
    tabs: TabItem[];
    focusId?: string;
    /** Render each tab header. REQUIRED — no default visual. */
    renderTab: (tab: TabItem, ctx: TabRenderContext) => JSX.Element;
    /** Render the tab header bar container. Default: horizontal box. */
    renderTabBar?: (children: JSX.Element) => JSX.Element;
    /** Render the active panel container. Default: just the content. */
    renderPanel?: (content: JSX.Element) => JSX.Element;
    /** Render the entire tabs container. Default: vertical box. */
    renderContainer?: (tabBar: JSX.Element, panel: JSX.Element) => JSX.Element;
};

export declare type TabsVariant = (typeof TABS_VARIANT)[keyof typeof TABS_VARIANT];

/** @public */
export declare type Terminal = {
    /** Terminal emulator kind */
    kind: TerminalKind;
    /** Resolved capabilities */
    caps: Capabilities;
    /** Current terminal size */
    size: TerminalSize;
    /** Write to stdout (tmux passthrough-wrapped for Kitty graphics) */
    write: (data: string) => void;
    /** Write to stdout WITHOUT tmux wrapping (for ANSI sequences, cursor, SGR) */
    rawWrite: (data: string) => void;
    /** Write raw bytes to stdout */
    writeBytes: (data: Uint8Array) => void;
    /** Begin synchronized output frame */
    beginSync: () => void;
    /** End synchronized output frame */
    endSync: () => void;
    /** Subscribe to resize events. Returns unsubscribe. */
    onResize: (handler: ResizeHandler) => () => void;
    /** Subscribe to stdin data. Returns unsubscribe. */
    onData: (handler: (data: Buffer) => void) => () => void;
    /** Terminal background color (queried), null if unavailable */
    bgColor: [number, number, number] | null;
    /** Terminal foreground color (queried), null if unavailable */
    fgColor: [number, number, number] | null;
    /** Whether terminal background is dark */
    isDark: boolean;
    /** Set the terminal window title via OSC 2 */
    setTitle: (title: string) => void;
    /** Write text to system clipboard via OSC 52 */
    writeClipboard: (text: string) => void;
    /** Suspend Vexart mode — restore terminal for external process ($EDITOR). Call resume() to re-enter. */
    suspend: () => void;
    /** Resume Vexart mode after suspend — re-enter raw mode, alt screen, mouse, etc. */
    resume: () => void;
    /** Destroy the terminal — restore original state, remove handlers */
    destroy: () => void;
};

/**
 * Terminal identification.
 *
 * Detects which terminal emulator is running by inspecting
 * environment variables. Each terminal sets specific env vars
 * that uniquely identify it.
 *
 * Detection order matters — more specific checks first.
 */
/** @public */
declare type TerminalKind = "ghostty" | "kitty" | "wezterm" | "iterm2" | "alacritty" | "foot" | "contour" | "herdr" | "xterm" | "unknown";

/** @public */
export declare type TerminalOptions = {
    /** stdin stream (default: process.stdin) */
    stdin?: NodeJS.ReadStream;
    /** stdout stream (default: process.stdout) */
    stdout?: NodeJS.WriteStream;
    /** Skip active probing (faster init, uses static inference only) */
    skipProbe?: boolean;
    /** Skip color query */
    skipColors?: boolean;
    /** Probe timeout in ms */
    probeTimeout?: number;
    /** Manage process-level OS exit signals via ProcessSignalHub (default: true) */
    manageProcessSignals?: boolean;
    /** AbortSignal to trigger terminal destruction and cleanup */
    signal?: AbortSignal;
};

/**
 * Terminal size detection and resize handling.
 *
 * Provides terminal dimensions in both cells and pixels.
 * Pixel dimensions are essential for Vexart — they determine
 * the resolution of the pixel buffer.
 *
 * Cell pixel size (cellWidth, cellHeight) is derived from:
 *   pixelWidth / cols  and  pixelHeight / rows
 *
 * This gives us the "downsample factor" — how many pixels
 * fit in one terminal cell. Typically ~8x16 or ~10x20.
 */
/** @public */
export declare type TerminalSize = {
    /** Terminal width in columns (cells) */
    cols: number;
    /** Terminal height in rows (cells) */
    rows: number;
    /** Terminal width in pixels (0 if unavailable) */
    pixelWidth: number;
    /** Terminal height in pixels (0 if unavailable) */
    pixelHeight: number;
    /** Single cell width in pixels */
    cellWidth: number;
    /** Single cell height in pixels */
    cellHeight: number;
};

/** @public */
export declare function Textarea(props: TextareaProps): JSX.Element;

/** @public */
export declare type TextareaHandle = {
    /** Full text content */
    readonly plainText: string;
    /** Absolute cursor offset (char index from start) */
    readonly cursorOffset: number;
    /** Cursor row (0-indexed) */
    readonly cursorRow: number;
    /** Cursor column (0-indexed) */
    readonly cursorCol: number;
    /** Visual cursor with offset, row, col */
    readonly visualCursor: VisualCursor;
    /** Replace all text */
    setText: (text: string) => void;
    /** Insert text at current cursor position */
    insertText: (text: string) => void;
    /** Clear all text */
    clear: () => void;
    /** Get text in a range [start, end) */
    getTextRange: (start: number, end: number) => string;
    /** Move cursor to end of buffer */
    gotoBufferEnd: () => void;
    /** Move cursor to end of current line */
    gotoLineEnd: () => void;
    /** Focus the textarea */
    focus: () => void;
    /** Remove focus from the textarea */
    blur: () => void;
    /** Cursor color used to render the caret. */
    get cursorColor(): string | number;
    set cursorColor(color: string | number);
    /** Access the extmarks manager for this textarea */
    readonly extmarks: ExtmarkManager;
};

/** @public */
export declare type TextareaProps = {
    /** Ref callback — receives a TextareaHandle for imperative control. */
    ref?: (handle: TextareaHandle) => void;
    /** Current text value (multi-line string). */
    value: string;
    /** Called with the new value on every edit. */
    onChange?: (value: string) => void;
    /** Called on Ctrl+Enter (submit). */
    onSubmit?: (value: string) => void;
    /** Called when the cursor moves. */
    onCursorChange?: (row: number, col: number) => void;
    /**
     * Called on every key event BEFORE internal handling.
     * Return nothing to let default handling proceed.
     * The handler can call event-specific logic or preventDefault-style
     * by consuming the event in onChange.
     */
    onKeyDown?: (event: KeyEvent) => void;
    /** Called on paste events. */
    onPaste?: (text: string) => void;
    /** Placeholder text shown when value is empty. */
    placeholder?: string;
    /** Width in pixels. Default: 400. */
    width?: number;
    /** Height in pixels. Default: 200. */
    height?: number;
    /** Accent color for the focused border and cursor. */
    color?: number;
    /** Disabled state. */
    disabled?: boolean;
    /** Focus ID override. */
    focusId?: string;
    /** Custom key bindings — merged with defaults. */
    keyBindings?: KeyBinding[];
    /** Pluggable syntax highlighting function. When set, enables per-token coloring. */
    highlighter?: Highlighter;
    /** Language for syntax highlighting (e.g. "typescript"). Required with syntaxStyle. */
    language?: string;
    /** Visual theme — all styling comes from here. */
    theme?: Partial<TextareaTheme>;
};

/** @public */
export declare type TextareaTheme = {
    /** Accent color (cursor, focused border). */
    accent: string | number;
    /** Primary text color. */
    fg: string | number;
    /** Muted text color (placeholder, ghost text). */
    muted: string | number;
    /** Background when enabled. */
    bg: string | number;
    /** Background when disabled. */
    disabledBg: string | number;
    /** Border color when unfocused. */
    border: string | number;
    /** Corner radius. */
    radius: number;
    /** Inner padding. */
    padding: number;
};

/** @public */
declare type TextCmd = {
    kind: "text";
    x: number;
    y: number;
    text: string;
    color: number;
};

/** @public */
export declare type TextEditorOptions = {
    /** Current text value, or reactive accessor returning the value. */
    value: string | (() => string);
    /** Called when text changes through editor operations. */
    onChange?: (value: string) => void;
    /** Initial cursor position. Defaults to value length. */
    initialCursor?: number;
    /** Whether single-line mode is enforced (collapses newlines and tabs to space). Default: false. */
    singleLine?: boolean;
    /** Maximum undo/redo history stack size. Default: 100. */
    maxHistory?: number;
    /** Blink interval in milliseconds. Default: 530. */
    blinkInterval?: number;
};

/** @public */
export declare type TextEditorReturn = {
    /** Reactive accessor for cursor position (offset from buffer start). */
    cursor: Accessor<number>;
    /** Set cursor position, clamped within [0, text.length]. */
    setCursor: (pos: number) => void;
    /** Reactive accessor for normalized selection range [start, end] or null. */
    selection: Accessor<[number, number] | null>;
    /** Raw selection start offset (-1 if inactive). */
    selStart: Accessor<number>;
    /** Raw selection end offset (-1 if inactive). */
    selEnd: Accessor<number>;
    /** Set raw selection start offset. */
    setSelStart: (pos: number) => void;
    /** Set raw selection end offset. */
    setSelEnd: (pos: number) => void;
    /** Returns true if there is an active selection range. */
    hasSelection: () => boolean;
    /** Returns normalized [min, max] selection range. */
    selRange: () => [number, number];
    /** Programmatically set selection range or null to clear. */
    setSelection: (range: [number, number] | null) => void;
    /** Select all text. */
    selectAll: () => void;
    /** Clear active selection. */
    clearSelection: () => void;
    /** Delete active selection and return resulting string without committing. */
    deleteSelection: () => string;
    /** Insert text at cursor, replacing selection if active. */
    insertText: (text: string) => void;
    /** Delete backward (backspace) on code point boundary or remove selection. */
    deleteBackward: () => void;
    /** Delete forward (delete) on code point boundary or remove selection. */
    deleteForward: () => void;
    /** Reactive accessor for cursor blink state. */
    blink: Accessor<boolean>;
    /** Start or restart blinking. */
    startBlink: () => void;
    /** Stop blinking. */
    stopBlink: () => void;
    /** Undo last edit. */
    undo: () => void;
    /** Redo last undone edit. */
    redo: () => void;
    /** True if undo is available. */
    canUndo: Accessor<boolean>;
    /** True if redo is available. */
    canRedo: Accessor<boolean>;
};

/** @public */
export declare type TextSelection = {
    text: string;
    sourceId: number;
    start: number;
    end: number;
};

/** @public */
declare type TGEProps = {
    /** @beta */
    layout?: "flex" | "grid";
    direction?: "row" | "column";
    /** Alias for direction (opentui compat) */
    flexDirection?: "row" | "column";
    padding?: number;
    paddingX?: number;
    paddingY?: number;
    margin?: number;
    marginX?: number;
    marginY?: number;
    gap?: number;
    rowGap?: number;
    columnGap?: number;
    alignX?: "left" | "right" | "center" | "space-between" | "space-around" | "space-evenly" | "stretch";
    alignY?: "top" | "bottom" | "center" | "space-between" | "space-around" | "space-evenly" | "stretch";
    /** @beta */
    justifyContent?: "left" | "right" | "center" | "space-between" | "flex-start" | "flex-end" | "start" | "end" | "space-around" | "space-evenly" | "stretch";
    /** @beta */
    alignItems?: "top" | "bottom" | "center" | "space-between" | "flex-start" | "flex-end" | "start" | "end" | "stretch";
    /** @beta */
    gridTemplateColumns?: readonly GridTrack[];
    /** @beta */
    gridTemplateRows?: readonly GridTrack[];
    /** @beta */
    gridAutoColumns?: GridTrackSize;
    /** @beta */
    gridAutoRows?: GridTrackSize;
    /** @beta */
    gridAutoFlow?: GridAutoFlow;
    /** @beta */
    gridTemplateAreas?: readonly (readonly (string | null)[])[];
    /** @beta */
    gridColumn?: GridPlacement;
    /** @beta */
    gridRow?: GridPlacement;
    /** @beta */
    gridArea?: GridAreaPlacement;
    /** @beta */
    alignContent?: GridContentAlignment;
    /** @beta */
    justifyItems?: GridItemAlignment;
    /** @beta */
    justifySelf?: GridItemAlignment;
    /** @beta */
    alignSelf?: GridItemAlignment;
    width?: SizingUnit;
    height?: SizingUnit;
    /** When set, width behaves as "grow" (opentui compat) */
    flexGrow?: number;
    /** Accepted for CSS compatibility. Flexily handles shrinking automatically. */
    flexShrink?: number;
    /** Flex initial main-axis size before free space distribution. */
    flexBasis?: number | string;
    backgroundColor?: string | number;
    cornerRadius?: number;
    /** CSS-friendly alias for cornerRadius (Decision 1) */
    borderRadius?: number;
    cornerRadii?: CornerRadii;
    borderColor?: string | number;
    borderWidth?: number;
    /** Opacity: 0.0 = fully transparent, 1.0 = fully opaque. Multiplies alpha of entire element. */
    opacity?: number;
    /** Declarative visual property transition duration in ms (`true` = 150ms, `false` or `0` disables). */
    transition?: boolean | number;
    layer?: boolean;
    /** Declarative interaction state used by engine-level drag/compositor policies. */
    interactionMode?: InteractionMode;
    debugName?: string;
    scrollX?: boolean;
    scrollY?: boolean;
    scrollSpeed?: number;
    scrollId?: string;
    floating?: "parent" | "root" | {
        attachTo: string;
    };
    floatOffset?: {
        x: number;
        y: number;
    };
    zIndex?: number;
    floatAttach?: {
        element?: number;
        parent?: number;
    };
    pointerPassthrough?: boolean;
    viewportClip?: boolean;
    minWidth?: number;
    maxWidth?: number;
    minHeight?: number;
    maxHeight?: number;
    paddingLeft?: number;
    paddingRight?: number;
    paddingTop?: number;
    paddingBottom?: number;
    marginLeft?: number;
    marginRight?: number;
    marginTop?: number;
    marginBottom?: number;
    borderLeft?: number;
    borderRight?: number;
    borderTop?: number;
    borderBottom?: number;
    borderBetweenChildren?: number;
    shadow?: ShadowConfig | ShadowConfig[];
    /** CSS-friendly alias for shadow (Decision 1) */
    boxShadow?: TGEProps["shadow"];
    glow?: GlowConfig;
    gradient?: GradientConfig;
    backdropBlur?: number;
    /** Backdrop brightness filter. 0=black, 100=unchanged, 200=2x bright. */
    backdropBrightness?: number;
    /** Backdrop contrast filter. 0=grey, 100=unchanged, 200=high contrast. */
    backdropContrast?: number;
    /** Backdrop saturation filter. 0=grayscale, 100=unchanged, 200=hyper-saturated. */
    backdropSaturate?: number;
    /** Backdrop grayscale filter. 0=unchanged, 100=full grayscale. */
    backdropGrayscale?: number;
    /** Backdrop invert filter. 0=unchanged, 100=fully inverted. */
    backdropInvert?: number;
    /** Backdrop sepia filter. 0=unchanged, 100=full sepia. */
    backdropSepia?: number;
    /** Backdrop hue-rotate filter. 0-360 degrees, 0/360=unchanged. */
    backdropHueRotate?: number;
    /**
     * Self-filter applied to this element's own paint output.
     * Unlike backdropBlur/backdropFilter which affect content BEHIND the element,
     * `filter` affects the element's own rendered pixels (REQ-2B-401).
     */
    filter?: FilterConfig;
    /**
     * Hint that this property will change soon — pre-promotes the node to its own
     * GPU compositing layer to avoid runtime promotion cost (REQ-2B-501).
     * Accepted values: "transform", "opacity", "filter", "scroll".
     */
    willChange?: string | string[];
    /**
     * Containment boundary hint (REQ-2B-502).
     * - 'none': no containment (default).
     * - 'layout': size changes inside do not re-lay out siblings.
     * - 'paint': content clipped to bounds; no overflow visible.
     * - 'strict': layout + paint combined.
     */
    contain?: 'none' | 'layout' | 'paint' | 'strict';
    hoverStyle?: InteractiveStyleProps;
    activeStyle?: InteractiveStyleProps;
    /** Focus state — applied when element has focus (Decision 7) */
    focusStyle?: InteractiveStyleProps;
    /** Unified press handler — fires on mouse click + Enter/Space when focused (Decision 6) */
    onPress?: (event?: PressEvent) => void;
    /** Alias for onPress (web convention). If both are provided, onPress takes precedence. */
    onClick?: (event?: PressEvent) => void;
    /** Make this element focusable via Tab navigation. Like HTML tabindex="0". */
    focusable?: boolean;
    /** Explicit ID for focus registration (defaults to id or node-focus-${id}) */
    focusId?: string;
    /** Keyboard event handler — fires when this element is focused and a key is pressed. */
    onKeyDown?: (event: KeyEvent) => void;
    /** Fires when mouse button is pressed while over this node. */
    onMouseDown?: (event: NodeMouseEvent) => void;
    /** Fires when mouse button is released while over this node. */
    onMouseUp?: (event: NodeMouseEvent) => void;
    /** Fires when pointer moves over this node (every frame while hovered). */
    onMouseMove?: (event: NodeMouseEvent) => void;
    /** Fires when pointer enters this node's bounds. */
    onMouseOver?: (event: NodeMouseEvent) => void;
    /** Web-standard alias for onMouseOver. */
    onMouseEnter?: (event: NodeMouseEvent) => void;
    /** Vexart hover alias for onMouseOver. */
    onHoverEnter?: (event: NodeMouseEvent) => void;
    /** Fires when pointer leaves this node's bounds. */
    onMouseOut?: (event: NodeMouseEvent) => void;
    /** Web-standard alias for onMouseOut. */
    onMouseLeave?: (event: NodeMouseEvent) => void;
    /** Vexart hover alias for onMouseOut. */
    onHoverLeave?: (event: NodeMouseEvent) => void;
    /** Transform configuration: translate, rotate, scale, skew, perspective. */
    transform?: TransformConfig;
    /** Transform origin point. Default: "center". */
    transformOrigin?: "center" | "top-left" | "top-right" | "bottom-left" | "bottom-right" | {
        x: number;
        y: number;
    };
    /** Class name resolved by pluggable class name resolver. */
    className?: string;
    /** CSS-style prop — merged with direct props (direct props win). Decision 3. */
    style?: Partial<TGEProps>;
    /** Lowest-precedence default style layer (overridden by className, style, and direct props). */
    defaultStyle?: Partial<TGEProps>;
    /** When true, className overrides direct component props (used by styled components). */
    classOverride?: boolean;
    /** Image source — file path or URL. Decoded async on first render. */
    src?: string;
    /** How the image fits within its layout box. Default: "contain". */
    objectFit?: "contain" | "cover" | "fill" | "none";
    /** Imperative draw callback — compat/lab canvas API, called each frame with a CanvasContext. */
    onDraw?: (ctx: CanvasContext) => void;
    /** Optional cache key for static canvas draw lists. Change it when onDraw output changes. */
    drawCacheKey?: string | number;
    /** Viewport transform for pan and zoom. */
    viewport?: ViewportConfig;
    color?: string | number;
    fontSize?: number;
    fontId?: number;
    lineHeight?: number;
    wordBreak?: "normal" | "keep-all";
    whiteSpace?: "normal" | "pre-wrap" | "nowrap";
    fontFamily?: string;
    fontWeight?: number;
    fontStyle?: "normal" | "italic";
};
export { TGEProps as BoxProps }
export { TGEProps }

/** @public */
export declare const theme: {
    readonly colors: {
        readonly background: "#09090b";
        readonly foreground: "#fafafa";
        readonly card: "#121216";
        readonly cardForeground: "#fafafa";
        readonly popover: "#16161cd9";
        readonly popoverForeground: "#fafafa";
        readonly primary: "#f4f4f5";
        readonly primaryHover: "#ffffff";
        readonly primaryForeground: "#09090b";
        readonly secondary: "#1f1f26";
        readonly secondaryForeground: "#e4e4e7";
        readonly muted: "#18181e";
        readonly mutedForeground: "#a1a1aa";
        readonly accent: "#272730";
        readonly accentForeground: "#fafafa";
        readonly destructive: "#ef4444";
        readonly destructiveForeground: "#fafafa";
        readonly border: "#ffffff1f";
        readonly input: "#ffffff29";
        readonly ring: "#a1a1aa";
        readonly ringSubtle: "#a1a1aa66";
        readonly transparent: "#00000000";
    };
    readonly radius: {
        readonly sm: number;
        readonly md: number;
        readonly lg: 10;
        readonly xl: number;
        readonly xxl: number;
        readonly full: 9999;
    };
    readonly space: {
        readonly px: 1;
        readonly 0.5: 2;
        readonly 1: 4;
        readonly 1.5: 6;
        readonly 2: 8;
        readonly 2.5: 10;
        readonly 3: 12;
        readonly 3.5: 14;
        readonly 4: 16;
        readonly 5: 20;
        readonly 6: 24;
        readonly 7: 28;
        readonly 8: 32;
        readonly 9: 36;
        readonly 10: 40;
    };
    readonly font: {
        readonly xs: 10;
        readonly sm: 12;
        readonly base: 14;
        readonly lg: 16;
        readonly xl: 20;
        readonly "2xl": 24;
        readonly "3xl": 30;
        readonly "4xl": 36;
    };
    readonly weight: {
        readonly normal: 400;
        readonly medium: 500;
        readonly semibold: 600;
        readonly bold: 700;
    };
    readonly shadows: Record<"xs" | "sm" | "lg" | "xl" | "md", Shadow[]>;
    readonly glows: Record<"ring" | "destructive" | "success" | "ambient" | "primary", Glow>;
    readonly gradients: {
        readonly card: {
            readonly type: "linear";
            readonly angle: 180;
            readonly from: "#18181f";
            readonly to: "#101014";
        };
        readonly glass: {
            readonly type: "linear";
            readonly angle: 180;
            readonly from: "#202029e6";
            readonly to: "#131318d9";
        };
        readonly primaryButton: {
            readonly type: "linear";
            readonly angle: 180;
            readonly from: "#ffffff";
            readonly to: "#e4e4e7";
        };
        readonly secondaryButton: {
            readonly type: "linear";
            readonly angle: 180;
            readonly from: "#2a2a35";
            readonly to: "#1c1c24";
        };
        readonly destructiveButton: {
            readonly type: "linear";
            readonly angle: 180;
            readonly from: "#f87171";
            readonly to: "#dc2626";
        };
        readonly subtle: {
            readonly type: "linear";
            readonly angle: 180;
            readonly from: "#16161d";
            readonly to: "#0e0e13";
        };
    };
    readonly borders: {
        readonly rimTop: "#ffffff2e";
        readonly hairline: "#ffffff14";
        readonly glassRim: "#ffffff29";
    };
};

/** @public */
export declare const themeColors: ColorTokens;

/** @public */
export declare type ThemeDefinition = {
    colors: Partial<ColorTokens>;
};

/**
 * Theme token resolver interface and global registry for @vexart/app.
 *
 * Allows styled packages (such as @vexart/styled) to inject semantic tokens,
 * typography scales, radii, shadows, and runtime theme versions into the
 * className compiler without coupling the framework directly to a specific design system.
 */
/** @public */
export declare interface ThemeTokenResolver {
    getColor?: (name: string) => string | number | undefined;
    fontSizes?: Record<string, number>;
    fontWeights?: Record<string, number>;
    radii?: Record<string, number>;
    shadows?: Record<string, unknown>;
    glows?: Record<string, unknown>;
    spacePx?: number;
    getThemeVersion?: () => number;
}

/** @public */
declare const TOAST_VARIANT: {
    readonly DEFAULT: "default";
    readonly SUCCESS: "success";
    readonly ERROR: "error";
    readonly WARNING: "warning";
    readonly INFO: "info";
};

/** @public */
export declare type ToastData = {
    id: number;
    message: string;
    variant: ToastVariant;
    duration: number;
    description?: string;
};

/** @public */
export declare type ToasterHandle = {
    toast: (input: ToastInput) => number;
    dismiss: (id: number) => void;
    dismissAll: () => void;
    Toaster: () => JSX.Element;
};

/** @public */
export declare type ToasterOptions = {
    /** Position on screen. Default: "bottom-right". */
    position?: ToastPosition;
    /** Max visible toasts. Default: 5. */
    maxVisible?: number;
    /** Default duration in ms. Default: 3000. */
    defaultDuration?: number;
    /** Gap between toasts in px. Default: 4. */
    gap?: number;
    /** Padding from screen edges in px. Default: 16. */
    padding?: number;
    /** Render function for each toast. REQUIRED — no default visual. */
    renderToast: (toast: ToastData, dismiss: () => void) => JSX.Element;
};

/** @public */
export declare type ToastInput = string | {
    message: string;
    variant?: ToastVariant;
    duration?: number;
    description?: string;
};

/** @public */
export declare type ToastPosition = "top-right" | "top-left" | "bottom-right" | "bottom-left" | "top-center" | "bottom-center";

export declare type ToastVariant = (typeof TOAST_VARIANT)[keyof typeof TOAST_VARIANT];

/** Shared render context for toggle-based components (Checkbox, Switch). @public */
declare type ToggleRenderContext = {
    checked: boolean;
    focused: boolean;
    disabled: boolean;
    /** Spread on the root element for click toggle + keyboard + focus. */
    toggleProps: {
        focusable?: boolean;
        onPress: () => void;
    };
};

/** @public */
export declare function ToggleSwitch(props: SwitchProps): JSX.Element;

/**
 * Backward compatibility alias for HighlightToken.
 *
 * @public
 */
export declare type Token = HighlightToken;

/** @public */
export declare function Tooltip(props: TooltipProps): JSX.Element;

/** @public */
export declare type TooltipProps = {
    /** Text content to show in the tooltip. */
    content: string;
    /** Render function for the tooltip visual. Receives the content string. */
    renderTooltip: (content: string) => JSX.Element;
    /** Trigger element(s). */
    children: JSX.Element;
    /** Delay before showing (ms). Default: 0 (instant). */
    showDelay?: number;
    /** Delay before hiding (ms). Default: 0 (instant). */
    hideDelay?: number;
    /** Whether the tooltip is disabled. */
    disabled?: boolean;
    /** Placement relative to trigger. Default: "top". */
    placement?: "top" | "bottom" | "left" | "right";
    /** Offset from trigger in pixels. Default: 4. */
    offset?: number;
};

/** @public 2D transform configuration. */
declare type TransformConfig = {
    translateX?: number;
    translateY?: number;
    rotate?: number;
    scale?: number;
    scaleX?: number;
    scaleY?: number;
    skewX?: number;
    skewY?: number;
    perspective?: number;
    rotateX?: number;
    rotateY?: number;
};

/** @public */
export declare type TransitionConfig = {
    duration?: number;
    easing?: EasingFn;
    delay?: number;
    compositor?: {
        nodeId: number;
        property: CompositorProperty;
    };
};

/** @public */
export declare interface TypographyProps {
    children?: JSX.Element;
    color?: string | number;
}

/** Unregister a font by ID. Returns false if id is 0 (default font cannot be unregistered). */
/** @public */
export declare function unregisterFont(id: number): boolean;

export { untrack }

/** @public */
export declare function useAppTerminal(): Terminal;

/** @public */
export declare const useCodeTokens: typeof createCode;

export { useContext }

/** @public */
export declare const useDiff: typeof createDiff;

/** @public */
export declare function useDrag(opts: DragOptions): DragState;

/** @public */
export declare function useDropdownMenuContext(): DropdownMenuContextValue;

/** @public */
export declare function useFocus(opts?: {
    id?: string;
    onKeyDown?: (event: KeyEvent) => void;
    onPress?: () => void;
}): FocusHandle;

/** @public */
export declare function useHover(opts?: HoverOptions): HoverState;

/** @public */
export declare function useInput(): () => InputEvent_2 | null;

/** @public */
export declare function useKeyboard(): KeyboardState;

/** @public */
export declare function useListNavigation(options: ListNavigationOptions): ListNavigationReturn;

/** @public */
export declare function useMouse(): MouseState;

/** @public */
export declare function useMutation<T, V = void>(mutator: (variables: V) => Promise<T>, options?: MutationOptions<T, V>): MutationResult<T, V>;

/** @public */
export declare function useQuery<T>(fetcher: (context?: {
    signal?: AbortSignal;
}) => Promise<T>, options?: QueryOptions): QueryResult<T>;

/** @public */
export declare function useRouter(): AppRouter;

/** @public */
export declare function useTerminalDimensions(terminal: Terminal): {
    width: () => number;
    height: () => number;
    cols: () => number;
    rows: () => number;
    cellWidth: () => number;
    cellHeight: () => number;
};

/** @public */
export declare type VexartAppConfig = {
    app?: VexartAppConfigApp;
    theme?: VexartAppConfigTheme;
    styles?: VexartAppConfigStyles;
    terminal?: VexartAppConfigTerminal;
};

/** @public */
export declare type VexartAppConfigApp = {
    name?: string;
    defaultRoute?: string;
};

/** @public */
export declare type VexartAppConfigStyles = {
    className?: boolean;
    unknownClass?: ClassNameUnknownBehavior;
};

/** @public */
export declare type VexartAppConfigTerminal = {
    minColumns?: number;
    minRows?: number;
};

/** @public */
export declare type VexartAppConfigTheme = {
    preset?: "void" | string;
};

/** @public */
export declare type VexartStyleProps = Partial<TGEProps>;

/** @public */
declare type Viewport = {
    x: number;
    y: number;
    zoom: number;
};

/** @public Viewport transform for canvas pan/zoom. */
declare type ViewportConfig = {
    x: number;
    y: number;
    zoom: number;
};

/** @public */
export declare function VirtualList<T>(props: VirtualListProps<T>): JSX.Element;

/** @public */
export declare type VirtualListItemContext = {
    /** Whether this item is selected (for single-select mode). */
    selected: boolean;
    /** Whether this item is highlighted via keyboard. */
    highlighted: boolean;
    /** Whether the mouse is hovering this item. */
    hovered: boolean;
    /** Absolute index in the full list. */
    index: number;
};

/** @public */
export declare type VirtualListProps<T> = {
    /** Full list of items. */
    items: T[];
    /** Fixed height per item in pixels. */
    itemHeight: number;
    /**
     * Visible viewport height.
     * - `number` — fixed pixel height.
     * - `"grow"` / `"100%"` / other string — fills available space.
     *   The actual pixel height is read from the scroll handle's
     *   viewportHeight after the first layout pass.
     */
    height: SizingUnit;
    /** Width. Default: "grow". */
    width?: SizingUnit;
    /** Extra items to render above/below viewport. Default: 5. */
    overscan?: number;
    /** Render each visible item. */
    renderItem: (item: T, index: number, ctx: VirtualListItemContext) => JSX.Element;
    /** Currently selected index (-1 = none). */
    selectedIndex?: number;
    /** Called when selection changes. */
    onSelect?: (index: number) => void;
    /** Keyboard navigation. Default: true. */
    keyboard?: boolean;
    /** Focus ID override. */
    focusId?: string;
};

/** @public */
export declare type VisualCursor = {
    /** Absolute offset from buffer start */
    readonly offset: number;
    /** Row (0-indexed) */
    readonly row: number;
    /** Column (0-indexed) */
    readonly col: number;
};

/** @public */
declare const VOID_BUTTON_SIZE: {
    readonly XS: "xs";
    readonly SM: "sm";
    readonly DEFAULT: "default";
    readonly LG: "lg";
    readonly ICON: "icon";
    readonly ICON_SM: "icon-sm";
    readonly ICON_LG: "icon-lg";
};

/** @public */
declare const VOID_BUTTON_VARIANT: {
    readonly DEFAULT: "default";
    readonly SECONDARY: "secondary";
    readonly OUTLINE: "outline";
    readonly GHOST: "ghost";
    readonly DESTRUCTIVE: "destructive";
    readonly LINK: "link";
};

/** @public */
export declare function VoidAvatar(props: VoidAvatarProps): JSX.Element;

/** @public */
export declare interface VoidAvatarProps {
    name: string;
    size?: AvatarSize;
    color?: string | number;
    className?: string;
}

/** @public */
export declare function VoidBadge(props: VoidBadgeProps): JSX.Element;

/** @public */
export declare interface VoidBadgeProps {
    variant?: BadgeVariant;
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare function VoidButton(props: VoidButtonProps): JSX.Element;

/** @public */
export declare interface VoidButtonProps {
    variant?: VoidButtonVariant;
    size?: VoidButtonSize;
    disabled?: boolean;
    onPress?: (event?: PressEvent) => void;
    focusId?: string;
    children?: JSX.Element;
    className?: string;
}

export declare type VoidButtonSize = (typeof VOID_BUTTON_SIZE)[keyof typeof VOID_BUTTON_SIZE];

export declare type VoidButtonVariant = (typeof VOID_BUTTON_VARIANT)[keyof typeof VOID_BUTTON_VARIANT];

/** @public */
export declare function VoidCard(props: VoidCardProps): JSX.Element;

/** @public */
export declare function VoidCardAction(props: VoidCardActionProps): JSX.Element;

/** @public */
export declare interface VoidCardActionProps {
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare function VoidCardContent(props: VoidCardContentProps): JSX.Element;

/** @public */
export declare interface VoidCardContentProps {
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare function VoidCardDescription(props: VoidCardDescriptionProps): JSX.Element;

/** @public */
export declare interface VoidCardDescriptionProps {
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare function VoidCardFooter(props: VoidCardFooterProps): JSX.Element;

/** @public */
export declare interface VoidCardFooterProps {
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare function VoidCardHeader(props: VoidCardHeaderProps): JSX.Element;

/** @public */
export declare interface VoidCardHeaderProps {
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare interface VoidCardProps {
    children?: JSX.Element;
    size?: "default" | "sm";
    className?: string;
}

/** @public */
export declare function VoidCardTitle(props: VoidCardTitleProps): JSX.Element;

/** @public */
export declare interface VoidCardTitleProps {
    children?: JSX.Element;
    className?: string;
}

/** @public */
export declare function VoidCheckbox(props: VoidCheckboxProps): JSX.Element;

/**
 * VoidCheckbox — styled checkbox using Void design tokens.
 *
 * @public
 */
/** @public */
export declare type VoidCheckboxProps = {
    checked: boolean;
    onChange?: (checked: boolean) => void;
    label?: string;
    disabled?: boolean;
    focusId?: string;
    className?: string;
};

/** @public */
export declare function VoidCode(props: VoidCodeProps): JSX.Element;

/** @public */
export declare type VoidCodeProps = {
    content: string;
    language?: string;
    /** Optional pluggable syntax highlighter. */
    highlighter?: Highlighter;
    width?: SizingUnit;
    height?: SizingUnit;
    lineNumbers?: boolean;
    streaming?: boolean;
    /** Visual theme overrides. */
    theme?: Partial<CodeTheme>;
};

/** @public */
export declare function VoidCombobox(props: VoidComboboxProps): JSX.Element;

/** @public */
export declare type VoidComboboxProps = {
    value?: string;
    onChange?: (value: string) => void;
    options: ComboboxOption[];
    placeholder?: string;
    disabled?: boolean;
    focusId?: string;
    width?: SizingUnit;
    filter?: (option: ComboboxOption, query: string) => boolean;
    className?: string;
};

/** @public */
export declare const VoidDialog: typeof VoidDialogRoot & {
    Title: typeof VoidDialogTitle;
    Description: typeof VoidDialogDescription;
    Footer: typeof VoidDialogFooter;
};

/** @public */
export declare function VoidDialogDescription(props: VoidDialogDescriptionProps): JSX.Element;

/** @public */
export declare type VoidDialogDescriptionProps = {
    children?: JSX.Element;
};

/** @public */
export declare function VoidDialogFooter(props: VoidDialogFooterProps): JSX.Element;

/** @public */
export declare type VoidDialogFooterProps = {
    children?: JSX.Element;
};

/** @public */
export declare type VoidDialogProps = {
    /** Called when the dialog should close (Escape, overlay click). */
    onClose?: () => void;
    /** Width of the dialog panel. Default: 320. */
    width?: number;
    /** Max width constraint. Default: 480. */
    maxWidth?: number;
    children?: JSX.Element;
    className?: string;
};

declare function VoidDialogRoot(props: VoidDialogProps): JSX.Element;

/** @public */
export declare function VoidDialogTitle(props: VoidDialogTitleProps): JSX.Element;

/** @public */
export declare type VoidDialogTitleProps = {
    children?: JSX.Element;
};

/** @public */
export declare function VoidDiff(props: VoidDiffProps): JSX.Element;

/** @public */
export declare type VoidDiffProps = {
    diff: string;
    showLineNumbers?: boolean;
    width?: SizingUnit;
    /** Visual theme overrides. */
    theme?: Partial<DiffTheme>;
    /** Custom line renderer. */
    children?: (line: DiffLine) => JSX.Element;
};

/** @public */
export declare const VoidDropdownMenu: typeof VoidDropdownMenuRoot & {
    Trigger: typeof VoidDropdownMenuTrigger;
    Content: typeof VoidDropdownMenuContent;
    Item: typeof VoidDropdownMenuItem;
    Separator: typeof VoidDropdownMenuSeparator;
    Label: typeof VoidDropdownMenuLabel;
};

/** @public */
export declare function VoidDropdownMenuContent(props: VoidDropdownMenuContentProps): JSX.Element;

/** @public */
export declare type VoidDropdownMenuContentProps = {
    children?: JSX.Element;
    width?: SizingUnit;
    minWidth?: number;
    maxHeight?: number;
    sideOffset?: number;
    className?: string;
};

/** @public */
export declare function VoidDropdownMenuItem(props: VoidDropdownMenuItemProps): JSX.Element;

/** @public */
export declare type VoidDropdownMenuItemProps = {
    onSelect?: () => void;
    variant?: "default" | "destructive";
    disabled?: boolean;
    inset?: boolean;
    children?: JSX.Element;
};

/** @public */
export declare function VoidDropdownMenuLabel(props: VoidDropdownMenuLabelProps): JSX.Element;

/** @public */
export declare type VoidDropdownMenuLabelProps = {
    children?: JSX.Element;
    inset?: boolean;
};

/** @public */
export declare type VoidDropdownMenuProps = {
    open?: boolean;
    defaultOpen?: boolean;
    onOpenChange?: (open: boolean) => void;
    children?: JSX.Element;
    className?: string;
};

declare function VoidDropdownMenuRoot(props: VoidDropdownMenuProps): JSX.Element;

/** @public */
export declare function VoidDropdownMenuSeparator(): JSX.Element;

/** @public */
export declare function VoidDropdownMenuTrigger(props: VoidDropdownMenuTriggerProps): JSX.Element;

/** @public */
export declare type VoidDropdownMenuTriggerProps = {
    children?: JSX.Element;
};

/** @public */
export declare function VoidInput(props: VoidInputProps): JSX.Element;

/** @public */
export declare type VoidInputProps = {
    value: string;
    onChange?: (value: string) => void;
    onSubmit?: (value: string) => void;
    placeholder?: string;
    disabled?: boolean;
    focusId?: string;
    width?: SizingUnit;
    theme?: Partial<InputTheme>;
    className?: string;
};

/** @public */
export declare function VoidList(props: VoidListProps): JSX.Element;

/** @public */
export declare type VoidListProps = {
    items: string[];
    selectedIndex: number;
    onSelectedChange?: (index: number) => void;
    onSelect?: (index: number) => void;
    disabled?: boolean;
    focusId?: string;
    width?: SizingUnit;
    height?: SizingUnit;
};

/** @public */
export declare function VoidMarkdown(props: VoidMarkdownProps): JSX.Element;

/** @public */
export declare type VoidMarkdownProps = {
    content: string;
    /** Optional pluggable syntax highlighter for code blocks. */
    highlighter?: Highlighter;
    width?: SizingUnit;
    streaming?: boolean;
    /** Optional visual theme overrides. */
    theme?: Partial<MarkdownTheme>;
    /** Optional custom tokenizer override (defaults to marked Lexer). */
    tokenizer?: MarkdownTokenizer;
};

/** @public */
export declare function VoidPopover(props: VoidPopoverProps): JSX.Element;

/** @public */
export declare type VoidPopoverProps = {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    trigger: JSX.Element;
    children: JSX.Element;
    placement?: "top" | "bottom" | "left" | "right";
    offset?: number;
    width?: SizingUnit;
    className?: string;
    modal?: boolean;
};

/** @public */
export declare function VoidProgress(props: VoidProgressProps): JSX.Element;

/** @public */
export declare type VoidProgressProps = {
    value: number;
    max?: number;
    width?: SizingUnit;
    height?: number;
    className?: string;
};

/** @public */
export declare function VoidRadioGroup(props: VoidRadioGroupProps): JSX.Element;

/** @public */
export declare type VoidRadioGroupProps = {
    value?: string;
    onChange?: (value: string) => void;
    options: RadioOption[];
    disabled?: boolean;
    focusId?: string;
    direction?: "column" | "row";
};

/** @public */
export declare function VoidScrollView(props: VoidScrollViewProps): JSX.Element;

/** @public */
export declare type VoidScrollViewProps = {
    ref?: (handle: ScrollHandle) => void;
    width?: SizingUnit;
    height?: SizingUnit;
    scrollX?: boolean;
    scrollY?: boolean;
    scrollSpeed?: number;
    showScrollbar?: boolean;
    scrollbarTrackColor?: string | number;
    scrollbarThumbColor?: string | number;
    direction?: "row" | "column";
    padding?: number;
    paddingX?: number;
    paddingY?: number;
    gap?: number;
    alignX?: "left" | "right" | "center";
    alignY?: "top" | "bottom" | "center";
    children?: JSX.Element;
};

/** @public */
export declare function VoidSelect(props: VoidSelectProps): JSX.Element;

/** @public */
export declare type VoidSelectProps = {
    value?: string;
    onChange?: (value: string) => void;
    options?: SelectOption[];
    placeholder?: string;
    disabled?: boolean;
    focusId?: string;
    width?: SizingUnit;
    children?: JSX.Element;
    className?: string;
};

/** @public */
export declare function VoidSeparator(props: VoidSeparatorProps): JSX.Element;

/**
 * VoidSeparator — styled visual divider using Void design tokens.
 *
 * @public
 */
/** @public */
export declare interface VoidSeparatorProps {
    orientation?: "horizontal" | "vertical";
    className?: string;
}

/** @public */
export declare function VoidSkeleton(props: VoidSkeletonProps): JSX.Element;

/** @public */
export declare interface VoidSkeletonProps {
    width?: SizingUnit;
    height?: SizingUnit;
    cornerRadius?: number;
    className?: string;
}

/** @public */
export declare function VoidSlider(props: VoidSliderProps): JSX.Element;

/** @public */
export declare type VoidSliderProps = {
    value: number;
    onChange: (value: number) => void;
    min?: number;
    max?: number;
    step?: number;
    largeStep?: number;
    disabled?: boolean;
    focusId?: string;
    width?: SizingUnit;
    showValue?: boolean;
    className?: string;
};

/** @public */
export declare function VoidSwitch(props: VoidSwitchProps): JSX.Element;

/**
 * Switch — styled toggle switch using Void design tokens.
 *
 * @public
 */
/** @public */
export declare type VoidSwitchProps = {
    checked: boolean;
    onChange?: (checked: boolean) => void;
    label?: string;
    disabled?: boolean;
    focusId?: string;
    className?: string;
};

/** @public */
export declare function VoidTable(props: VoidTableProps): JSX.Element;

/** @public */
export declare type VoidTableProps = {
    columns: TableColumn[];
    data: Record<string, any>[];
    selectedRow?: number;
    onSelectedRowChange?: (index: number) => void;
    onRowSelect?: (index: number, row: Record<string, any>) => void;
    showHeader?: boolean;
    striped?: boolean;
    disabled?: boolean;
    focusId?: string;
    className?: string;
};

/** @public */
export declare function VoidTabs(props: VoidTabsProps): JSX.Element;

/** @public */
export declare type VoidTabsProps = {
    activeTab: number;
    onTabChange?: (index: number) => void;
    tabs: TabItem[];
    variant?: TabsVariant;
    focusId?: string;
    className?: string;
};

/** @public */
export declare function VoidTextarea(props: VoidTextareaProps): JSX.Element;

/** @public */
export declare type VoidTextareaProps = {
    value: string;
    onChange?: (value: string) => void;
    onSubmit?: (value: string) => void;
    onCursorChange?: (row: number, col: number) => void;
    onKeyDown?: (event: KeyEvent) => void;
    onPaste?: (text: string) => void;
    placeholder?: string;
    width?: number;
    height?: number;
    disabled?: boolean;
    focusId?: string;
    keyBindings?: KeyBinding[];
    highlighter?: Highlighter;
    language?: string;
    theme?: Partial<TextareaTheme>;
    ref?: (handle: TextareaHandle) => void;
    className?: string;
};

/** @public */
export declare type VoidTheme = typeof theme;

/**
 * Void Design System token resolver implementation for @vexart/app.
 * Maps themeColors, font, radius, shadows, glows, weight, space.px, and getThemeVersion.
 * @public
 */
export declare const voidThemeTokenResolver: {
    getColor(name: string): string | number | undefined;
    fontSizes: {
        xs: 10;
        sm: 12;
        base: 14;
        lg: 16;
        xl: 20;
        "2xl": 24;
        "3xl": 30;
        "4xl": 36;
    };
    fontWeights: {
        normal: 400;
        medium: 500;
        semibold: 600;
        bold: 700;
    };
    radii: {
        none: number;
        sm: number;
        md: number;
        lg: 10;
        xl: number;
        "2xl": number;
        full: 9999;
    };
    shadows: Record<"xs" | "sm" | "lg" | "xl" | "md", Shadow[]>;
    glows: Record<"ring" | "destructive" | "success" | "ambient" | "primary", Glow>;
    spacePx: 1;
    getThemeVersion: Accessor<number>;
};

/** @public */
export declare type VoidToasterOptions = {
    position?: ToastPosition;
    maxVisible?: number;
    defaultDuration?: number;
};

/** @public */
export declare function VoidTooltip(props: VoidTooltipProps): JSX.Element;

/** @public */
export declare type VoidTooltipProps = {
    content: string;
    children: JSX.Element;
    showDelay?: number;
    hideDelay?: number;
    disabled?: boolean;
    placement?: "top" | "bottom" | "left" | "right";
    offset?: number;
    className?: string;
};

/** @public */
export declare function VoidVirtualList<T>(props: VoidVirtualListProps<T>): JSX.Element;

/** @public */
export declare type VoidVirtualListProps<T> = {
    items: T[];
    itemHeight: number;
    height: SizingUnit;
    width?: SizingUnit;
    overscan?: number;
    selectedIndex?: number;
    onSelect?: (index: number) => void;
    keyboard?: boolean;
    focusId?: string;
    /** Render each item. Receives item, index, and context. */
    renderItem: (item: T, index: number, ctx: VirtualListItemContext) => JSX.Element;
};

/** @public */
export declare const weight: {
    readonly normal: 400;
    readonly medium: 500;
    readonly semibold: 600;
    readonly bold: 700;
};

/** @public */
export declare function writeRouteManifestModule(options?: WriteRouteManifestOptions): Promise<FileSystemRouteManifest>;

/** @public */
export declare type WriteRouteManifestOptions = RouteManifestOptions & {
    outFile?: string;
};

export { }
