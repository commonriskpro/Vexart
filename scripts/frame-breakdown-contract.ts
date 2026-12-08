import type { TGENode, TransformConfig } from "../packages/engine/src/ffi/node"

export const FRAME_BREAKDOWN_REPORT_VERSION = 6
export const DEFAULT_FRAME_BREAKDOWN_REPORT_PATH = "/tmp/vexart-frame-breakdown-report.json"
export const MEASUREMENT_SCOPE = "internal-frame-timing"
export const TRANSPORT_OBSERVATION = "requested-mode"
export const FULL_FRAME_PRESENTATION_PATH = "full-frame"

/**
 * Single source of truth for scenario names. The gate only thresholds the
 * names it lists in REQUIRED_SCENARIOS; every other scenario in a report is
 * accepted and ignored by the gate.
 */
export const SCENARIO = {
  DASHBOARD_SMOKE: "dashboard-800x600",
  DASHBOARD_1080P: "dashboard-1080p",
  NOOP_RETAINED: "noop-retained",
  DIRTY_REGION: "dirty-region",
  COMPOSITOR_ONLY: "compositor-only",
  HOVER_TRANSITION: "hover-transition",
  // Real scroll: content is several viewports tall and the offset moves every frame.
  SCROLL_HEAVY: "scroll-heavy",
  // Full 1080p dashboard where visible pixels change every frame, so direct
  // transport really compresses, encodes and writes every frame.
  DASHBOARD_ANIMATED: "dashboard-1080p-animated",
  // 5000-row scroll list (~30 visible); one visible row changes per frame.
  LONG_LIST_COLOR: "long-list-5000-color",
  LONG_LIST_HEIGHT: "long-list-5000-height",
  // ~40 lines of mixed-length text; one line changes per frame.
  TEXT_HEAVY: "text-heavy-40",
} as const

export type ScenarioName = (typeof SCENARIO)[keyof typeof SCENARIO]
export type TransmissionMode = "direct" | "shm"

/**
 * Whether every measured frame of a scenario must reach the native emitter.
 *
 * "always": visible pixels change every frame, so a frame that is not emitted
 * means the measurement is invalid (shm ring full or no consumer, a stalled
 * driver, or a dedup that wrongly swallowed a changed frame).
 * "may-skip": identical frames (static scenes) or no frame at all (noop) are
 * legitimately skipped, so the emitted count is reported but not enforced.
 */
export type EmissionExpectation = "always" | "may-skip"

export const SCENARIO_EMISSION: Record<ScenarioName, EmissionExpectation> = {
  [SCENARIO.DASHBOARD_SMOKE]: "may-skip",
  [SCENARIO.DASHBOARD_1080P]: "may-skip",
  [SCENARIO.NOOP_RETAINED]: "may-skip",
  [SCENARIO.DIRTY_REGION]: "always",
  [SCENARIO.COMPOSITOR_ONLY]: "always",
  [SCENARIO.HOVER_TRANSITION]: "always",
  [SCENARIO.SCROLL_HEAVY]: "always",
  [SCENARIO.DASHBOARD_ANIMATED]: "always",
  [SCENARIO.LONG_LIST_COLOR]: "always",
  [SCENARIO.LONG_LIST_HEIGHT]: "always",
  [SCENARIO.TEXT_HEAVY]: "always",
}

/** How the measured frames of one scenario ended up at the native emitter. */
export interface EmissionCounts {
  framesMeasured: number
  /** Presentation that wrote pixels (shm: payload > 0; direct: native emit reached, see note below). */
  framesEmitted: number
  /** Native emitter ran and reported nothing to send (shm: stats with payload 0 = identical frame skipped). */
  framesSkipped: number
  /** No presentation reported at all: shm ring full / nobody consuming, or nothing was drawn. */
  framesNotPresented: number
}

/**
 * Returns a message when a scenario's emission counts make its timings
 * untrustworthy, or null. On `direct` the native stats carry no byte counts, so
 * a skipped identical frame is indistinguishable from an emitted one there;
 * only "not presented" is detectable.
 */
export function emissionProblem(name: ScenarioName, counts: EmissionCounts): string | null {
  if (SCENARIO_EMISSION[name] !== "always") return null
  if (counts.framesEmitted >= counts.framesMeasured) return null
  return `${name}: only ${counts.framesEmitted}/${counts.framesMeasured} measured frames were emitted `
    + `(${counts.framesSkipped} skipped as identical, ${counts.framesNotPresented} never presented: shm ring full, no consumer, or nothing drawn). `
    + "Emit cost is under-reported, so these timings are invalid."
}

export type ConsumerMode = "auto" | "builtin" | "none"

/**
 * Who consumed the frames the producer emitted.
 *  - "builtin-standin": a stand-in this benchmark runs behind a pty (it parses the Kitty stream, reads shm
 *    segments or base64-decodes + inflates direct images, then discards the pixels). NOT a terminal.
 *  - "real-terminal": stdout is a Kitty-capable terminal that does the work itself.
 *  - "none": nobody; the stream goes wherever stdout points (usually /dev/null). Producer-only numbers.
 */
export type ConsumerKind = "builtin-standin" | "real-terminal" | "none"

export const CONSUMER_KINDS: readonly ConsumerKind[] = ["builtin-standin", "real-terminal", "none"]

/** What each timing in a report means, per consumer kind. Printed by the benchmark and stored in the report. */
export function metricMeanings(kind: ConsumerKind): { totalMs: string; e2eMs: string } {
  const totalMs = "producer frame time: layout + paint + native emit, measured inside the producer; excludes the wait for the previous frame to be consumed"
  if (kind === "none") {
    return { totalMs: `${totalMs}. PRODUCER-ONLY (no terminal): nobody decodes the stream, so direct and shm are not comparable`, e2eMs: "not measured" }
  }
  const who = kind === "real-terminal" ? "the real terminal" : "the built-in stand-in consumer (a stand-in, not a terminal)"
  return {
    totalMs,
    e2eMs: `time from the start of the frame until ${who} has fully processed it (shm: segment read; direct: pty transfer + base64 decode + inflate), measured by a DSR query (ESC[5n) answered after everything before it was processed; emitted frames only; GPU upload and display are not included`,
  }
}

interface TerminalHints {
  isTTY: boolean
  env: Record<string, string | undefined>
}

/** True when stdout is a terminal known to consume Kitty graphics (and shm segments) itself. */
export function stdoutIsKittyTerminal(hints: TerminalHints): boolean {
  if (!hints.isTTY) return false
  const env = hints.env
  if (env.TMUX) return false
  return env.TERM === "xterm-kitty"
    || env.KITTY_WINDOW_ID !== undefined
    || env.TERM_PROGRAM === "ghostty"
    || env.TERM_PROGRAM === "WezTerm"
}

/** Which consumer a run of this benchmark ends up with. */
export function resolveConsumerKind(mode: ConsumerMode, hints: TerminalHints): ConsumerKind {
  if (mode === "none") return "none"
  if (mode === "builtin") return "builtin-standin"
  return stdoutIsKittyTerminal(hints) ? "real-terminal" : "builtin-standin"
}

/** Whether the benchmark must run its own consumer (behind a pty) for this invocation, for either transport. */
export function needsBuiltinConsumer(mode: ConsumerMode, hints: TerminalHints): boolean {
  return resolveConsumerKind(mode, hints) === "builtin-standin"
}

export interface FrameBreakdownOptions {
  frames: number
  warmup: number
  output: string
  transport: TransmissionMode
  nativePresentation: boolean
  scenarioFilter: string | null
  consumer: ConsumerMode
}

export function parseFrameBreakdownOptions(
  args: string[],
  defaults: Partial<FrameBreakdownOptions> = {},
): FrameBreakdownOptions {
  let frames = defaults.frames ?? 300
  let warmup = defaults.warmup ?? 5
  let output = defaults.output ?? DEFAULT_FRAME_BREAKDOWN_REPORT_PATH
  let transport = defaults.transport ?? "shm"
  let nativePresentation = defaults.nativePresentation ?? true
  let scenarioFilter = defaults.scenarioFilter ?? null
  let consumer: ConsumerMode = defaults.consumer ?? "auto"

  for (let i = 0; i < args.length; i++) {
    const arg = args[i]
    if (arg === "--frames") frames = Number(args[++i] ?? frames)
    else if (arg.startsWith("--frames=")) frames = Number(arg.slice("--frames=".length))
    else if (arg === "--warmup") warmup = Number(args[++i] ?? warmup)
    else if (arg.startsWith("--warmup=")) warmup = Number(arg.slice("--warmup=".length))
    else if (arg === "--output") output = args[++i] ?? output
    else if (arg.startsWith("--output=")) output = arg.slice("--output=".length)
    else if (arg === "--transport") {
      const value = args[++i]
      if (value === "direct" || value === "shm") transport = value
    } else if (arg.startsWith("--transport=")) {
      const value = arg.slice("--transport=".length)
      if (value === "direct" || value === "shm") transport = value
    } else if (arg === "--native-presentation") {
      nativePresentation = true
    } else if (arg === "--no-native-presentation") {
      nativePresentation = false
    } else if (arg.startsWith("--native-presentation=")) {
      const value = arg.slice("--native-presentation=".length)
      nativePresentation = value === "1" || value === "true" || value === "yes"
    } else if (arg === "--scenarios") {
      scenarioFilter = args[++i] ?? null
    } else if (arg.startsWith("--scenarios=")) {
      scenarioFilter = arg.slice("--scenarios=".length)
    } else if (arg === "--consumer") {
      const value = args[++i]
      if (value === "auto" || value === "builtin" || value === "none") consumer = value
    } else if (arg.startsWith("--consumer=")) {
      const value = arg.slice("--consumer=".length)
      if (value === "auto" || value === "builtin" || value === "none") consumer = value
    }
  }

  return {
    frames: Number.isFinite(frames) && frames > 0 ? Math.floor(frames) : 300,
    warmup: Number.isFinite(warmup) && warmup >= 0 ? Math.floor(warmup) : 5,
    output,
    transport,
    nativePresentation,
    scenarioFilter,
    consumer,
  }
}

export function compositorTransformForFrame(frameIndex: number): TransformConfig {
  return { translateX: frameIndex % 2 === 0 ? -8 : 8 }
}

type SetProperty = (node: TGENode, name: string, value: unknown) => unknown

export function applyCompositorTransform(
  target: TGENode,
  setProperty: SetProperty,
  frameIndex: number,
): TransformConfig {
  const transform = compositorTransformForFrame(frameIndex)
  setProperty(target, "transform", transform)
  return transform
}

export function compositorTransformValue(target: TGENode): number | null {
  const transform = target.props.transform
  if (typeof transform !== "object" || transform === null) return null
  const translateX = (transform as { translateX?: unknown }).translateX
  return typeof translateX === "number" && Number.isFinite(translateX) ? translateX : null
}

export function hasChangingNumbers(values: number[]): boolean {
  return values.length >= 2 && values.some((value, index) => index > 0 && value !== values[index - 1])
}

export function hasChangingCompositorTransforms(values: number[]): boolean {
  return values.length >= 2 && values.some((value, index) => index > 0 && value !== values[index - 1])
}
