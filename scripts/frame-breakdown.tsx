import { existsSync } from "node:fs"
import { mkdir, readFile, rm, writeFile } from "node:fs/promises"
import { dirname } from "node:path"
import { createSignal } from "solid-js"
import {
  applyCompositorTransform,
  compositorTransformValue,
  FRAME_BREAKDOWN_REPORT_VERSION,
  FULL_FRAME_PRESENTATION_PATH,
  hasChangingCompositorTransforms,
  hasChangingNumbers,
  emissionProblem,
  MEASUREMENT_SCOPE,
  metricMeanings,
  needsBuiltinConsumer,
  parseFrameBreakdownOptions,
  resolveConsumerKind,
  SCENARIO,
  SCENARIO_EMISSION,
  TRANSPORT_OBSERVATION,
  type ConsumerKind,
  type EmissionExpectation,
  type FrameBreakdownOptions,
  type ScenarioName,
  type TransmissionMode,
} from "./frame-breakdown-contract"
import { DsrTimeout, openDsrChannel, type DsrChannel } from "./dsr-channel"
import { createTextRelay } from "./shm-consumer"
import { createTerminalStandIn, DSR_REPLY } from "./terminal-standin"
import { partialEmitMode } from "../packages/engine/src/ffi/partial-emit"

/** Partial emission is on by default (VEXART_PARTIAL_EMIT=0|false|off opts out): the stand-in then answers the probe. */
const PARTIAL_EMIT_ON = () => partialEmitMode(process.env.VEXART_PARTIAL_EMIT) !== "off"

/** Set in the producer process the benchmark re-executes itself as when it runs behind the built-in stand-in consumer's pty. */
const CHILD_ENV = "VEXART_FRAME_BREAKDOWN_CHILD"
/** A run whose numbers cannot be trusted; reported without a stack trace. */
class InvalidMeasurement extends Error {}

/** Longest wait for the shm ring to drain, or for the consumer's DSR reply, before the run is declared invalid. */
const SHM_DRAIN_TIMEOUT_MS = 10_000

interface Size {
  width: number
  height: number
}

interface TerminalSize {
  cols: number
  rows: number
  pixelWidth: number
  pixelHeight: number
  cellWidth: number
  cellHeight: number
}

interface TerminalCaps {
  kind: "kitty"
  kittyGraphics: boolean
  kittyPlaceholder: boolean
  kittyKeyboard: boolean
  sixel: boolean
  truecolor: boolean
  mouse: boolean
  focus: boolean
  bracketedPaste: boolean
  syncOutput: boolean
  tmux: boolean
  parentKind: null
  transmissionMode: TransmissionMode
}

interface MockTerminal {
  kind: "kitty"
  caps: TerminalCaps
  size: TerminalSize
  write: () => void
  rawWrite: () => void
  writeBytes: () => void
  beginSync: () => void
  endSync: () => void
  onResize: () => () => void
  onData: (handler: (data: Buffer) => void) => () => void
  bgColor: null
  fgColor: null
  isDark: boolean
  setTitle: () => void
  writeClipboard: () => void
  suspend: () => void
  resume: () => void
  destroy: () => void
}

interface FrameSample {
  totalMs: number
  scrollMs: number
  walkTreeMs: number
  layoutComputeMs: number
  layoutWritebackMs: number
  interactionMs: number
  relayoutMs: number
  layoutMs: number
  layerAssignMs: number
  prepMs: number
  paintNativeSnapshotMs: number
  paintLayerPrepMs: number
  paintFrameContextMs: number
  paintBackendBeginMs: number
  paintReuseMs: number
  paintRenderGraphMs: number
  paintBackendPaintMs: number
  paintBackendCompositeMs: number
  paintBackendReadbackMs: number
  paintBackendNativeEmitMs: number
  paintBackendNativeReadbackMs: number
  paintBackendNativeCompressMs: number
  paintBackendNativeShmPrepareMs: number
  paintBackendNativeWriteMs: number
  paintBackendNativeRawBytes: number
  paintBackendNativePayloadBytes: number
  paintBackendUniformMs: number
  paintLayerCleanupMs: number
  paintBackendEndMs: number
  paintPresentationMs: number
  paintInteractionStatsMs: number
  paintMs: number
  ioMs: number
  beginSyncMs: number
  endSyncMs: number
  commands: number
  repainted: number
  dirtyBefore: number
  ffiCallCount: number
  /** Native `encode_us` of this frame's presentation (whole emit incl. shm copy/stdout write; hash included on direct). */
  nativeEncodeMs: number
  /** 1 when the native emitter reported a presentation (new stats object) during this frame, else 0. */
  nativePresented: number
  /** 1 when that presentation wrote pixels (payload > 0, for shm and direct), else 0. */
  nativeEmitted: number
  /**
   * Frame start until the consumer (stand-in or real terminal) finished processing the frame; null when no
   * consumer answers (producer-only). Includes totalMs. Only meaningful for emitted frames.
   */
  e2eMs: number | null
}

interface PercentileSummary {
  min: number
  p50: number
  p95: number
  p99: number
  max: number
  avg: number
}

/** Percentiles of `e2eMs` over the emitted frames only; `samples` is how many that was (0 = not measured). */
interface E2eSummary extends PercentileSummary {
  samples: number
}

interface StageSummary {
  totalMs: PercentileSummary
  scrollMs: PercentileSummary
  walkTreeMs: PercentileSummary
  layoutComputeMs: PercentileSummary
  layoutWritebackMs: PercentileSummary
  interactionMs: PercentileSummary
  relayoutMs: PercentileSummary
  layoutMs: PercentileSummary
  layerAssignMs: PercentileSummary
  prepMs: PercentileSummary
  paintNativeSnapshotMs: PercentileSummary
  paintLayerPrepMs: PercentileSummary
  paintFrameContextMs: PercentileSummary
  paintBackendBeginMs: PercentileSummary
  paintReuseMs: PercentileSummary
  paintRenderGraphMs: PercentileSummary
  paintBackendPaintMs: PercentileSummary
  paintBackendCompositeMs: PercentileSummary
  paintBackendReadbackMs: PercentileSummary
  paintBackendNativeEmitMs: PercentileSummary
  paintBackendNativeReadbackMs: PercentileSummary
  paintBackendNativeCompressMs: PercentileSummary
  paintBackendNativeShmPrepareMs: PercentileSummary
  paintBackendNativeWriteMs: PercentileSummary
  paintBackendNativeRawBytes: PercentileSummary
  paintBackendNativePayloadBytes: PercentileSummary
  nativeEncodeMs: PercentileSummary
  paintBackendUniformMs: PercentileSummary
  paintLayerCleanupMs: PercentileSummary
  paintBackendEndMs: PercentileSummary
  paintPresentationMs: PercentileSummary
  paintInteractionStatsMs: PercentileSummary
  paintMs: PercentileSummary
  ioMs: PercentileSummary
  beginSyncMs: PercentileSummary
  endSyncMs: PercentileSummary
  ffiCallCount: PercentileSummary
}

interface SymbolCount {
  symbol: string
  count: number
}

interface ScenarioReport {
  name: ScenarioName
  width: number
  height: number
  framesRequested: number
  framesMeasured: number
  /** Measured frames whose presentation wrote pixels. */
  framesEmitted: number
  /** Measured frames the native emitter skipped as identical (shm only). */
  framesSkipped: number
  /** Measured frames with no presentation at all (ring full, no consumer, or nothing drawn). */
  framesNotPresented: number
  emission: EmissionExpectation
  summary: StageSummary
  /** End-to-end time (producer frame start -> consumer processed it) over the emitted frames. See report.metrics. */
  e2eMs: E2eSummary
  topFfiSymbols: SymbolCount[]
  frames: FrameSample[]
  compositorTransformValues?: number[]
  compositorTransformChanged?: boolean
  /** scroll-heavy: scroll container offset (px, <= 0) after each measured frame. */
  scrollOffsets?: number[]
  scrollOffsetChanged?: boolean
}

interface BenchmarkReport {
  version: typeof FRAME_BREAKDOWN_REPORT_VERSION
  generatedAt: string
  runtime: string
  platform: string
  arch: string
  frames: number
  warmup: number
  transport: TransmissionMode
  nativePresentation: boolean
  nativePresentationRequested: boolean
  measurementScope: typeof MEASUREMENT_SCOPE
  visibleTerminalLatencyMeasured: false
  presentationPath: typeof FULL_FRAME_PRESENTATION_PATH
  transportObservation: typeof TRANSPORT_OBSERVATION
  deprecatedMetrics: string[]
  /** Who consumed the frames: the built-in stand-in (not a terminal), the real terminal, or nobody (producer-only). */
  consumerKind: ConsumerKind
  /** True when nothing consumed the stream: totalMs is producer-side only and direct/shm are not comparable. */
  producerOnly: boolean
  /** True when e2eMs was measured (a consumer answered the DSR query after every frame). */
  e2eMeasured: boolean
  /** What totalMs and e2eMs mean for this run. */
  metrics: { totalMs: string; e2eMs: string }
  /** Filled by the parent for the built-in stand-in: what it processed. */
  consumerStats?: {
    shmSegments: number
    shmBytes: number
    images: number
    imageBytes: number
    wireBytes: number
    compressedImages: number
    markers: number
  }
  /** Non-empty means the numbers must not be used; the gate rejects the report. */
  invalidReasons: string[]
  scenarios: ScenarioReport[]
}

interface EngineModules {
  createRenderLoop: typeof import("../packages/engine/src/loop/loop").createRenderLoop
  setFrameProfileSink: typeof import("../packages/engine/src/loop/loop").setFrameProfileSink
  solidRender: typeof import("../packages/engine/src/reconciler/reconciler").render
  setProp: typeof import("../packages/engine/src/reconciler/reconciler").setProp
  markDirty: typeof import("../packages/engine/src/reconciler/dirty").markDirty
  resetFocus: typeof import("../packages/engine/src/reconciler/focus").resetFocus
  clearSelection: typeof import("../packages/engine/src/reconciler/selection").clearSelection
  bindLoop: typeof import("../packages/engine/src/reconciler/pointer").bindLoop
  unbindLoop: typeof import("../packages/engine/src/reconciler/pointer").unbindLoop
  registerAnimationDescriptor: typeof import("../packages/engine/src/animation/compositor-path").registerAnimationDescriptor
  resetVexartFfiCallCounts: typeof import("../packages/engine/src/ffi/vexart-bridge").resetVexartFfiCallCounts
  getVexartFfiCallCount: typeof import("../packages/engine/src/ffi/vexart-bridge").getVexartFfiCallCount
  getVexartFfiCallCountsBySymbol: typeof import("../packages/engine/src/ffi/vexart-bridge").getVexartFfiCallCountsBySymbol
  configureKittyTransportManager: typeof import("../packages/engine/src/output/transport-manager").configureKittyTransportManager
  createScrollHandle: typeof import("../packages/engine/src/loop/scroll").createScrollHandle
  getLastNativeStats: typeof import("../packages/engine/src/ffi/gpu-layer-compositor").getLastNativePresentationStatsForTest
  openKittyShmSymbols: typeof import("../packages/engine/src/ffi/vexart-bridge").openKittyShmSymbols
}

function parseCli(): FrameBreakdownOptions {
  return parseFrameBreakdownOptions(process.argv.slice(2))
}

/** `observeInput`: something answers on stdin (a consumer, built-in or real), so the engine may read the probe reply there. */
function createMockTerminal(width: number, height: number, transport: TransmissionMode, observeInput: boolean): MockTerminal {
  const noop = () => {}
  const cellWidth = 8
  const cellHeight = 16
  return {
    kind: "kitty",
    caps: {
      kind: "kitty",
      kittyGraphics: true,
      kittyPlaceholder: false,
      kittyKeyboard: false,
      sixel: false,
      truecolor: true,
      mouse: false,
      focus: false,
      bracketedPaste: false,
      syncOutput: false,
      tmux: false,
      parentKind: null,
      transmissionMode: transport,
    },
    size: {
      cols: Math.ceil(width / cellWidth),
      rows: Math.ceil(height / cellHeight),
      pixelWidth: width,
      pixelHeight: height,
      cellWidth,
      cellHeight,
    },
    write: noop,
    rawWrite: noop,
    writeBytes: noop,
    beginSync: noop,
    endSync: noop,
    onResize: () => noop,
    // Terminal input for the engine. Only partial emission reads it (the probe answer and error replies).
    onData: (handler: (data: Buffer) => void) => {
      // A listener on stdin keeps the process alive: only where a consumer answers and the mode is on.
      if (!observeInput || !PARTIAL_EMIT_ON()) return noop
      const listener = (chunk: Uint8Array | string) => handler(Buffer.from(chunk))
      process.stdin.on("data", listener)
      return () => void process.stdin.off("data", listener)
    },
    bgColor: null,
    fgColor: null,
    isDark: true,
    setTitle: noop,
    writeClipboard: noop,
    suspend: noop,
    resume: noop,
    destroy: noop,
  }
}

/**
 * Per-scene hooks the driver uses to mutate a scene between frames. Scenes
 * register their reactive setters here while rendering; setup cost stays out
 * of the measured frames because the scene is built before warmup.
 */
interface SceneControl {
  setTick?: (value: number) => void
  setLines?: Array<(value: string) => void>
}

function DashboardScene(size: Size & { tick?: () => number }) {
  const tick = size.tick
  const cardColors = [0x4eaed0ff, 0xa78bfaff, 0x34d399ff, 0xfbbf24ff]
  const rows = size.height >= 1000 ? 18 : 8
  return (
    <box width={size.width} height={size.height} backgroundColor={0x141414ff} direction="column" gap={18} padding={32}>
      <box direction="row" gap={16} width="100%" height={64}>
        <box width={64} height={64} backgroundColor={0x4eaed0ff} cornerRadius={32} shadow={{ x: 0, y: 4, blur: 12, color: 0x00000060 }} />
        <box height={64} width="grow" backgroundColor={0x262626ff} cornerRadius={12} padding={16}>
          <text color={0xfafafaff} fontSize={18}>Vexart 120fps Dashboard Benchmark</text>
          <text color={0xa3a3a3ff} fontSize={12}>Retained Rust runtime · {size.width}×{size.height}</text>
        </box>
        {tick ? (
          <box width={220} height={64} backgroundColor={0x1000a0ff + ((tick() * 0x05030100) & 0x7f7f7f00)} cornerRadius={12} padding={16}>
            <text color={0xfafafaff} fontSize={18}>{`Frame ${tick()}`}</text>
          </box>
        ) : null}
      </box>

      <box direction="row" gap={16} width="100%">
        {cardColors.map((color, index) => (
          <box width="grow" height={112} backgroundColor={0x1e1e2eff} cornerRadius={14} padding={18} shadow={{ x: 0, y: 2, blur: 8, color: 0x00000040 }}>
            <box width={32} height={32} backgroundColor={color} cornerRadius={8} />
            <text color={0xa3a3a3ff} fontSize={12}>Metric {index + 1}</text>
            <text color={0xfafafaff} fontSize={18}>{String((index + 1) * 24)}%</text>
          </box>
        ))}
      </box>

      <box width="100%" height="grow" gradient={{ type: "linear", from: 0x1a1a2eff, to: 0x0a0a0fff, angle: 135 }} cornerRadius={18} padding={24} direction="column" gap={8}>
        {Array.from({ length: rows }, (_, i) => (
          <box width="100%" height={34} backgroundColor={i % 2 === 0 ? 0xffffff08 : 0x00000000} cornerRadius={5} padding={8} direction="row" gap={10}>
            <text color={0x6b7280ff} fontSize={12}>{String(i + 1).padStart(2, "0")}</text>
            <box width={`${32 + ((i + (tick ? tick() : 0)) % 9) * 7}%`} height={18} backgroundColor={0x4eaed020} cornerRadius={4} />
            <text color={0xfafafaff} fontSize={12}>Pipeline item {i + 1}</text>
          </box>
        ))}
      </box>
    </box>
  )
}

function DirtyRegionScene(size: Size) {
  return (
    <box width={size.width} height={size.height} backgroundColor={0x101014ff} padding={48}>
      <box width={220} height={80} focusable backgroundColor={0x262626ff} hoverStyle={{ backgroundColor: 0x3a3a4aff, borderWidth: 2, borderColor: 0x4eaed0ff }} cornerRadius={12} padding={18}>
        <text color={0xfafafaff} fontSize={18}>Hover target</text>
        <text color={0xa3a3a3ff} fontSize={12}>dirty-region benchmark</text>
      </box>
    </box>
  )
}

function CompositorScene(size: Size) {
  return (
    <box width={size.width} height={size.height} backgroundColor={0x101014ff} padding={80}>
      <box layer willChange="transform" width={320} height={180} backgroundColor={0x262626ff} cornerRadius={18} padding={24} shadow={{ x: 0, y: 8, blur: 20, color: 0x00000060 }}>
        <text color={0xfafafaff} fontSize={22}>Compositor layer</text>
        <text color={0xa3a3a3ff} fontSize={13}>transform/opacity fast path</text>
      </box>
    </box>
  )
}

/**
 * Hover-transition scene: interactive buttons with hoverStyle.
 * Measures the double-layout path (HP-5) when pointer moves between elements.
 * Kept shallow (no nested .map()) to avoid SolidJS universal reconciler stack overflow.
 */
function HoverTransitionScene(size: Size) {
  return (
    <box width={size.width} height={size.height} backgroundColor={0x101014ff} padding={24} direction="column" gap={8}>
      <box direction="row" gap={8} width="100%">
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 1</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 2</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 3</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 4</text></box>
      </box>
      <box direction="row" gap={8} width="100%">
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 5</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 6</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 7</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 8</text></box>
      </box>
      <box direction="row" gap={8} width="100%">
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 9</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 10</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 11</text></box>
        <box width="grow" height={48} focusable backgroundColor={0x1e1e2eff} cornerRadius={8} hoverStyle={{ backgroundColor: 0x3a3a4aff }} activeStyle={{ backgroundColor: 0x4a4a5aff }} padding={8}><text color={0xa3a3a3ff} fontSize={11}>Btn 12</text></box>
      </box>
    </box>
  )
}

const SCROLL_ID = "bench-scroll"
const SCROLL_ROWS = 120 // 120 rows x 40 px = 4800 px of content in a ~1032 px viewport
// 37 px per frame is not a divisor of the 40 px row pitch (36 + 4 gap), so the clip edge cuts a
// row on almost every frame (a multiple of 40 would only ever land on row boundaries). The sweep
// starts at offset 0 and comes back to exactly 0 every 120 frames, which keeps the return to the
// origin offset (a past engine defect: the frame was not repainted) inside the measured path.
const SCROLL_STEP_PX = 37 // per-frame scroll delta
const SCROLL_SWEEP_FRAMES = 60 // direction flips every 60 frames (2220 px, inside the 3768 px range)

/**
 * Scroll-heavy scene: content ~4.6 viewports tall inside a scroll container, so
 * every frame the clip edge cuts through different rows.
 * Measures applyOffsetToDescendants cost (HP-6).
 */
function ScrollHeavyScene(size: Size) {
  return (
    <box width={size.width} height={size.height} backgroundColor={0x101014ff} padding={24}>
      <box width="100%" height="grow" scrollY scrollId={SCROLL_ID} direction="column" gap={4}>
        {Array.from({ length: SCROLL_ROWS }, (_, i) => (
          <box width="100%" height={36} backgroundColor={i % 2 === 0 ? 0x1a1a2eff : 0x16161eff} cornerRadius={4} padding={8}>
            <text color={0xd4d4d4ff} fontSize={11}>{`Item ${i + 1}`}</text>
          </box>
        ))}
      </box>
    </box>
  )
}

const LONG_LIST_ROWS = 5000
const LONG_LIST_ROW_HEIGHT = 30 // 30 px rows + 4 px gap in a ~1032 px viewport: ~30 visible
const LONG_LIST_VISIBLE = 30
const LONG_LIST_BASE_COLOR = 0x1a1a2eff
const LONG_LIST_HEIGHT_ROW = 10

/** 5000 rows in a scroll container; the driver mutates visible rows via setProp. */
function LongListScene(size: Size) {
  return (
    <box width={size.width} height={size.height} backgroundColor={0x101014ff} padding={24}>
      <box width="100%" height="grow" scrollY direction="column" gap={4}>
        {Array.from({ length: LONG_LIST_ROWS }, (_, i) => (
          <box width="100%" height={LONG_LIST_ROW_HEIGHT} backgroundColor={i % 2 === 0 ? LONG_LIST_BASE_COLOR : 0x16161eff} cornerRadius={4} padding={6}>
            <text color={0xd4d4d4ff} fontSize={12}>{`Row ${i + 1} - list item with a short label`}</text>
          </box>
        ))}
      </box>
    </box>
  )
}

const TEXT_LINES = 40
const TEXT_PHRASES = [
  "ok",
  "short status line",
  "a medium length line of log output with a few words",
  "a considerably longer line of text that mixes identifiers like render_graph_paint, layout_compute and walk_tree to vary its width across the row",
  "GET /api/v1/items?limit=50 200 12ms",
]

function textLineValue(index: number, version: number) {
  return `${String(index + 1).padStart(2, "0")} ${TEXT_PHRASES[index % TEXT_PHRASES.length]} #${version}`
}

/** ~40 text lines of mixed length; the driver rewrites one line per frame. */
function TextHeavyScene(size: Size & { ctl: SceneControl }) {
  const setters: Array<(value: string) => void> = []
  const lines = Array.from({ length: TEXT_LINES }, (_, i) => {
    const [line, setLine] = createSignal(textLineValue(i, 0))
    setters.push(setLine)
    return line
  })
  size.ctl.setLines = setters
  return (
    <box width={size.width} height={size.height} backgroundColor={0x101014ff} padding={24} direction="column" gap={4}>
      {lines.map((line) => (
        <text color={0xd4d4d4ff} fontSize={14}>{line()}</text>
      ))}
    </box>
  )
}

function AnimatedDashboardScene(size: Size & { ctl: SceneControl }) {
  const [tick, setTick] = createSignal(0)
  size.ctl.setTick = setTick
  return <DashboardScene width={size.width} height={size.height} tick={tick} />
}

async function loadEngine(): Promise<EngineModules> {
  const loop = await import("../packages/engine/src/loop/loop")
  const reconciler = await import("../packages/engine/src/reconciler/reconciler")
  const dirty = await import("../packages/engine/src/reconciler/dirty")
  const focus = await import("../packages/engine/src/reconciler/focus")
  const selection = await import("../packages/engine/src/reconciler/selection")
  const pointer = await import("../packages/engine/src/reconciler/pointer")
  const compositor = await import("../packages/engine/src/animation/compositor-path")
  const bridge = await import("../packages/engine/src/ffi/vexart-bridge")
  const transport = await import("../packages/engine/src/output/transport-manager")
  const scroll = await import("../packages/engine/src/loop/scroll")
  const layerCompositor = await import("../packages/engine/src/ffi/gpu-layer-compositor")
  return {
    createRenderLoop: loop.createRenderLoop,
    setFrameProfileSink: loop.setFrameProfileSink,
    solidRender: reconciler.render,
    setProp: reconciler.setProp,
    markDirty: dirty.markDirty,
    resetFocus: focus.resetFocus,
    clearSelection: selection.clearSelection,
    bindLoop: pointer.bindLoop,
    unbindLoop: pointer.unbindLoop,
    registerAnimationDescriptor: compositor.registerAnimationDescriptor,
    resetVexartFfiCallCounts: bridge.resetVexartFfiCallCounts,
    getVexartFfiCallCount: bridge.getVexartFfiCallCount,
    getVexartFfiCallCountsBySymbol: bridge.getVexartFfiCallCountsBySymbol,
    configureKittyTransportManager: transport.configureKittyTransportManager,
    createScrollHandle: scroll.createScrollHandle,
    getLastNativeStats: layerCompositor.getLastNativePresentationStatsForTest,
    openKittyShmSymbols: bridge.openKittyShmSymbols,
  }
}

function percentile(values: number[], ratio: number) {
  if (values.length === 0) return 0
  const sorted = values.slice().sort((a, b) => a - b)
  const index = Math.min(sorted.length - 1, Math.max(0, Math.ceil(sorted.length * ratio) - 1))
  return sorted[index]
}

function summarize(values: number[]): PercentileSummary {
  if (values.length === 0) return { min: 0, p50: 0, p95: 0, p99: 0, max: 0, avg: 0 }
  const sum = values.reduce((acc, value) => acc + value, 0)
  return {
    min: Math.min(...values),
    p50: percentile(values, 0.5),
    p95: percentile(values, 0.95),
    p99: percentile(values, 0.99),
    max: Math.max(...values),
    avg: sum / values.length,
  }
}

function summarizeFrames(frames: FrameSample[]): StageSummary {
  return {
    totalMs: summarize(frames.map((frame) => frame.totalMs)),
    scrollMs: summarize(frames.map((frame) => frame.scrollMs)),
    walkTreeMs: summarize(frames.map((frame) => frame.walkTreeMs)),
    layoutComputeMs: summarize(frames.map((frame) => frame.layoutComputeMs)),
    layoutWritebackMs: summarize(frames.map((frame) => frame.layoutWritebackMs)),
    interactionMs: summarize(frames.map((frame) => frame.interactionMs)),
    relayoutMs: summarize(frames.map((frame) => frame.relayoutMs)),
    layoutMs: summarize(frames.map((frame) => frame.layoutMs)),
    layerAssignMs: summarize(frames.map((frame) => frame.layerAssignMs)),
    prepMs: summarize(frames.map((frame) => frame.prepMs)),
    paintNativeSnapshotMs: summarize(frames.map((frame) => frame.paintNativeSnapshotMs)),
    paintLayerPrepMs: summarize(frames.map((frame) => frame.paintLayerPrepMs)),
    paintFrameContextMs: summarize(frames.map((frame) => frame.paintFrameContextMs)),
    paintBackendBeginMs: summarize(frames.map((frame) => frame.paintBackendBeginMs)),
    paintReuseMs: summarize(frames.map((frame) => frame.paintReuseMs)),
    paintRenderGraphMs: summarize(frames.map((frame) => frame.paintRenderGraphMs)),
    paintBackendPaintMs: summarize(frames.map((frame) => frame.paintBackendPaintMs)),
    paintBackendCompositeMs: summarize(frames.map((frame) => frame.paintBackendCompositeMs)),
    paintBackendReadbackMs: summarize(frames.map((frame) => frame.paintBackendReadbackMs)),
    paintBackendNativeEmitMs: summarize(frames.map((frame) => frame.paintBackendNativeEmitMs)),
    paintBackendNativeReadbackMs: summarize(frames.map((frame) => frame.paintBackendNativeReadbackMs)),
    paintBackendNativeCompressMs: summarize(frames.map((frame) => frame.paintBackendNativeCompressMs)),
    paintBackendNativeShmPrepareMs: summarize(frames.map((frame) => frame.paintBackendNativeShmPrepareMs)),
    paintBackendNativeWriteMs: summarize(frames.map((frame) => frame.paintBackendNativeWriteMs)),
    paintBackendNativeRawBytes: summarize(frames.map((frame) => frame.paintBackendNativeRawBytes)),
    paintBackendNativePayloadBytes: summarize(frames.map((frame) => frame.paintBackendNativePayloadBytes)),
    nativeEncodeMs: summarize(frames.map((frame) => frame.nativeEncodeMs)),
    paintBackendUniformMs: summarize(frames.map((frame) => frame.paintBackendUniformMs)),
    paintLayerCleanupMs: summarize(frames.map((frame) => frame.paintLayerCleanupMs)),
    paintBackendEndMs: summarize(frames.map((frame) => frame.paintBackendEndMs)),
    paintPresentationMs: summarize(frames.map((frame) => frame.paintPresentationMs)),
    paintInteractionStatsMs: summarize(frames.map((frame) => frame.paintInteractionStatsMs)),
    paintMs: summarize(frames.map((frame) => frame.paintMs)),
    ioMs: summarize(frames.map((frame) => frame.ioMs)),
    beginSyncMs: summarize(frames.map((frame) => frame.beginSyncMs)),
    endSyncMs: summarize(frames.map((frame) => frame.endSyncMs)),
    ffiCallCount: summarize(frames.map((frame) => frame.ffiCallCount)),
  }
}

function summarizeE2e(frames: FrameSample[]): E2eSummary {
  const values = frames.flatMap((frame) => (frame.nativeEmitted === 1 && frame.e2eMs !== null ? [frame.e2eMs] : []))
  return { ...summarize(values), samples: values.length }
}

function topSymbols(counts: Map<string, number>): SymbolCount[] {
  return Array.from(counts.entries())
    .map(([symbol, count]) => ({ symbol, count }))
    .sort((a, b) => b.count - a.count)
    .slice(0, 12)
}

function topStageP95(summary: StageSummary) {
  return Object.entries(summary)
    .filter(([stage]) => stage !== "totalMs" && stage !== "ffiCallCount" && !stage.endsWith("Bytes"))
    .map(([stage, value]) => ({ stage, p95: value.p95 }))
    .filter((entry) => entry.p95 > 0)
    .sort((a, b) => b.p95 - a.p95)
    .slice(0, 6)
}



async function runScenario(engine: EngineModules, name: ScenarioName, size: Size, frames: number, warmup: number, transport: TransmissionMode, nativePresentation: boolean, channel: DsrChannel | null): Promise<ScenarioReport> {
  memPhase(`${name}:setup`)
  engine.resetVexartFfiCallCounts()
  const capturedProfiles: FrameSample[] = []
  engine.setFrameProfileSink((profile) => {
    capturedProfiles.push({
      totalMs: profile.totalMs,
      scrollMs: profile.scrollMs,
      walkTreeMs: profile.walkTreeMs,
      layoutComputeMs: profile.layoutComputeMs,
      layoutWritebackMs: profile.layoutWritebackMs,
      interactionMs: profile.interactionMs,
      relayoutMs: profile.relayoutMs,
      layoutMs: profile.layoutMs,
      layerAssignMs: profile.layerAssignMs,
      prepMs: profile.prepMs,
      paintNativeSnapshotMs: profile.paintNativeSnapshotMs,
      paintLayerPrepMs: profile.paintLayerPrepMs,
      paintFrameContextMs: profile.paintFrameContextMs,
      paintBackendBeginMs: profile.paintBackendBeginMs,
      paintReuseMs: profile.paintReuseMs,
      paintRenderGraphMs: profile.paintRenderGraphMs,
      paintBackendPaintMs: profile.paintBackendPaintMs,
      paintBackendCompositeMs: profile.paintBackendCompositeMs,
      paintBackendReadbackMs: profile.paintBackendReadbackMs,
      paintBackendNativeEmitMs: profile.paintBackendNativeEmitMs,
      paintBackendNativeReadbackMs: profile.paintBackendNativeReadbackMs,
      paintBackendNativeCompressMs: profile.paintBackendNativeCompressMs,
      paintBackendNativeShmPrepareMs: profile.paintBackendNativeShmPrepareMs,
      paintBackendNativeWriteMs: profile.paintBackendNativeWriteMs,
      paintBackendNativeRawBytes: profile.paintBackendNativeRawBytes,
      paintBackendNativePayloadBytes: profile.paintBackendNativePayloadBytes,
      paintBackendUniformMs: profile.paintBackendUniformMs,
      paintLayerCleanupMs: profile.paintLayerCleanupMs,
      paintBackendEndMs: profile.paintBackendEndMs,
      paintPresentationMs: profile.paintPresentationMs,
      paintInteractionStatsMs: profile.paintInteractionStatsMs,
      paintMs: profile.paintMs,
      ioMs: profile.ioMs,
      beginSyncMs: profile.beginSyncMs,
      endSyncMs: profile.endSyncMs,
      commands: profile.commands,
      repainted: profile.repainted,
      dirtyBefore: profile.dirtyBefore,
      ffiCallCount: 0,
      nativeEncodeMs: 0,
      nativePresented: 0,
      nativeEmitted: 0,
      e2eMs: null,
    })
  })
  engine.configureKittyTransportManager({
    preferredMode: transport,
    probe: { shm: transport === "shm" },
  })
  const term = createMockTerminal(size.width, size.height, transport, channel !== null)
  const forceLayerRepaint = name === SCENARIO.DASHBOARD_SMOKE || name === SCENARIO.DASHBOARD_1080P
  const loop = engine.createRenderLoop(term as never, {
    experimental: {
      forceLayerRepaint,
      nativePresentation,
      nativeLayerRegistry: nativePresentation,
    },
  })
  engine.bindLoop(loop)
  const ctl: SceneControl = {}
  const dispose = engine.solidRender(() => renderScenario(name, size, ctl) as never, loop.root)
  const compositorTarget = name === SCENARIO.COMPOSITOR_ONLY
    ? loop.root.children[0]?.children[0]
    : null
  if (name === SCENARIO.COMPOSITOR_ONLY && !compositorTarget) {
    throw new Error("compositor-only scenario did not create a target node")
  }
  if (compositorTarget) {
    const registered = engine.registerAnimationDescriptor({
      nodeId: compositorTarget.id,
      property: "transform",
      from: -8,
      to: 8,
      startTime: performance.now(),
      physics: { kind: "transition", easing: (t: number) => t, duration: 1000 },
    })
    if (!registered) throw new Error("compositor-only target did not qualify for compositor path")
  }
  const compositorTransformValues: number[] = []

  // Scenarios whose content changes every frame. The driver is built before
  // warmup so scene lookup/setup is never part of a measured frame.
  const isListScenario = name === SCENARIO.LONG_LIST_COLOR || name === SCENARIO.LONG_LIST_HEIGHT
  const listRows = isListScenario ? (loop.root.children[0]?.children[0]?.children ?? []) : []
  if (isListScenario && listRows.length !== LONG_LIST_ROWS) {
    throw new Error(`${name} expected ${LONG_LIST_ROWS} rows, found ${listRows.length}`)
  }
  if (name === SCENARIO.TEXT_HEAVY && ctl.setLines?.length !== TEXT_LINES) throw new Error("text-heavy scene did not register its line setters")
  if (name === SCENARIO.DASHBOARD_ANIMATED && !ctl.setTick) throw new Error("dashboard-animated scene did not register its tick setter")
  const drivesContent = isListScenario || name === SCENARIO.TEXT_HEAVY || name === SCENARIO.DASHBOARD_ANIMATED
  /** Applies exactly one visible change for step `n` (n counts warmup + measured frames). */
  const mutate = (n: number) => {
    if (name === SCENARIO.LONG_LIST_COLOR) {
      // One visible row per frame gets a colour no row of the previous cycle had.
      const row = listRows[n % LONG_LIST_VISIBLE]
      const r = 40 + ((n * 53) % 200)
      const b = 200 - ((n * 29) % 150)
      engine.setProp(row, "backgroundColor", ((r << 24) | (120 << 16) | (b << 8) | 0xff) >>> 0)
    } else if (name === SCENARIO.LONG_LIST_HEIGHT) {
      // One visible row alternates height, shifting every row below it.
      engine.setProp(listRows[LONG_LIST_HEIGHT_ROW], "height", n % 2 === 0 ? LONG_LIST_ROW_HEIGHT + 24 : LONG_LIST_ROW_HEIGHT)
    } else if (name === SCENARIO.TEXT_HEAVY) {
      const line = n % TEXT_LINES
      ctl.setLines![line](textLineValue(line, n + 1))
    } else if (name === SCENARIO.DASHBOARD_ANIMATED) {
      ctl.setTick!(n + 1)
    }
  }
  /**
   * shm ring backpressure: the ring has 3 slots and a slot is only freed when
   * the consumer unlinks it. Waiting for a full drain after every frame (outside
   * the timed window) is what a terminal at display pace does, and guarantees
   * the next emit finds a free slot, so measured emit cost is never a refusal.
   */
  const shmSymbols = transport === "shm" ? engine.openKittyShmSymbols() : null
  if (transport === "shm" && !shmSymbols) throw new Error("native library does not export the shm ring ABI (vexart_kitty_shm_is_drained)")
  /** Sends the DSR query that brackets the frame just emitted (null without a consumer). */
  const mark = () => channel?.send() ?? null
  const replied = async (pending: Promise<void> | null) => {
    if (!pending) return
    try {
      await pending
    } catch (error) {
      if (error instanceof DsrTimeout) throw new InvalidMeasurement(`${name}: ${error.message}`)
      throw error
    }
  }
  const settle = async (pending: Promise<void> | null = null) => {
    await replied(pending)
    await tick()
    if (!shmSymbols) return
    const deadline = performance.now() + SHM_DRAIN_TIMEOUT_MS
    while ((shmSymbols.vexart_kitty_shm_is_drained() as number) !== 1) {
      if (performance.now() > deadline) {
        throw new InvalidMeasurement(`${name}: shm ring did not drain within ${SHM_DRAIN_TIMEOUT_MS} ms; nothing is consuming the segments (run with a built-in consumer, --consumer=builtin, or inside a Kitty-capable terminal)`)
      }
      await tick()
    }
  }
  // `lastNativePresentationStats` is replaced by a new object whenever the native
  // emitter reports a presentation, so identity change == "this frame was emitted".
  let lastStats = engine.getLastNativeStats()
  const observeNative = () => {
    const stats = engine.getLastNativeStats()
    const presented = stats !== null && stats !== lastStats
    lastStats = stats
    // A skipped identical frame still reports stats, with payload 0 (shm and direct alike).
    const wrote = presented && (stats?.payloadBytes ?? 0) > 0
    return {
      nativePresented: presented ? 1 : 0,
      nativeEmitted: wrote ? 1 : 0,
      nativeEncodeMs: presented ? (stats?.encodeUs ?? 0) / 1000 : 0,
    }
  }
  const scrollHandle = name === SCENARIO.SCROLL_HEAVY ? engine.createScrollHandle(SCROLL_ID) : null
  const scrollOffsets: number[] = []

  try {
    engine.markDirty()
    if (scrollHandle) {
      // Scroll deltas are routed to the container under the pointer; park it mid-viewport.
      loop.feedPointer(size.width / 2, size.height / 2, false)
    }
    memPhase(`${name}:warmup`)
    for (let i = 0; i < warmup; i++) {
      if (compositorTarget) {
        applyCompositorTransform(compositorTarget, (node, prop, value) => engine.setProp(node, prop, value), i)
      }
      if (name === SCENARIO.NOOP_RETAINED && i > 0) {
        loop.frame()
      } else if (drivesContent && i > 0) {
        mutate(i)
        loop.frame()
      } else {
        engine.markDirty()
        loop.frame()
      }
      await settle(mark())
    }

    capturedProfiles.length = 0
    lastStats = engine.getLastNativeStats()
    engine.resetVexartFfiCallCounts()
    memPhase(`${name}:run`)
    const manualFrames: FrameSample[] = []
    for (let i = 0; i < frames; i++) {
      const beforeFfi = engine.getVexartFfiCallCount()
      const start = performance.now()
      if (name === SCENARIO.NOOP_RETAINED) {
        loop.frame()
      } else if (name === SCENARIO.DIRTY_REGION) {
        const x = i % 2 === 0 ? 80 : 420
        loop.feedPointer(x, 90, false)
        loop.frame()
      } else if (name === SCENARIO.HOVER_TRANSITION) {
        // Alternate pointer between button grid cells to trigger hover transitions.
        // 3 rows × 4 cols of buttons. Stresses interaction + relayout (HP-5).
        const col = i % 4
        const row = Math.floor(i / 4) % 3
        const x = 24 + col * (size.width - 48) / 4 + 60
        const y = 24 + row * 56 + 24
        loop.feedPointer(x, y, false)
        loop.frame()
      } else if (name === SCENARIO.SCROLL_HEAVY) {
        // Feed scroll deltas to stress applyOffsetToDescendants (HP-6).
        // Negative dy scrolls the content up (offset goes below 0); flip direction
        // every SCROLL_SWEEP_FRAMES so the sweep stays inside the content range.
        const direction = Math.floor(i / SCROLL_SWEEP_FRAMES) % 2 === 0 ? -SCROLL_STEP_PX : SCROLL_STEP_PX
        loop.feedScroll(0, direction)
        loop.frame()
        scrollOffsets.push(scrollHandle!.scrollY)
      } else if (drivesContent) {
        mutate(warmup + i)
        loop.frame()
      } else if (name === SCENARIO.COMPOSITOR_ONLY) {
        if (!compositorTarget) {
          throw new Error("compositor-only scenario target disappeared")
        }
        // Continue the warmup's alternation: restarting at 0 can repeat the last warmup
        // frame's transform, and an identical frame is (rightly) skipped by the emitter.
        applyCompositorTransform(compositorTarget, (node, prop, value) => engine.setProp(node, prop, value), warmup + i)
        const transformValue = compositorTransformValue(compositorTarget)
        if (transformValue === null) throw new Error("compositor-only transform prop was not applied")
        compositorTransformValues.push(transformValue)
        engine.markDirty()
        loop.frame()
      } else {
        engine.markDirty()
        loop.frame()
      }
      const elapsed = performance.now() - start
      // Queued right behind the frame's escape stream, outside the timed window; answered once the consumer processed everything before it.
      const pending = mark()
      const ffiCallCount = engine.getVexartFfiCallCount() - beforeFfi
      const native = observeNative()
      await replied(pending)
      const e2eMs = pending ? performance.now() - start : null
      manualFrames.push({
        totalMs: elapsed,
        scrollMs: 0,
        walkTreeMs: 0,
        layoutComputeMs: 0,
        layoutWritebackMs: 0,
        interactionMs: 0,
        relayoutMs: 0,
        layoutMs: 0,
        layerAssignMs: 0,
        prepMs: 0,
        paintNativeSnapshotMs: 0,
        paintLayerPrepMs: 0,
        paintFrameContextMs: 0,
        paintBackendBeginMs: 0,
        paintReuseMs: 0,
        paintRenderGraphMs: 0,
        paintBackendPaintMs: 0,
        paintBackendCompositeMs: 0,
        paintBackendReadbackMs: 0,
        paintBackendNativeEmitMs: 0,
        paintBackendNativeReadbackMs: 0,
        paintBackendNativeCompressMs: 0,
        paintBackendNativeShmPrepareMs: 0,
        paintBackendNativeWriteMs: 0,
        paintBackendNativeRawBytes: 0,
        paintBackendNativePayloadBytes: 0,
        paintBackendUniformMs: 0,
        paintLayerCleanupMs: 0,
        paintBackendEndMs: 0,
        paintPresentationMs: 0,
        paintInteractionStatsMs: 0,
        paintMs: 0,
        ioMs: 0,
        beginSyncMs: 0,
        endSyncMs: 0,
        commands: 0,
        repainted: 0,
        dirtyBefore: 0,
        ffiCallCount,
        nativeEncodeMs: native.nativeEncodeMs,
        nativePresented: native.nativePresented,
        nativeEmitted: native.nativeEmitted,
        e2eMs,
      })
      await settle()
    }

    memPhase(`${name}:idle`)
    if (process.env.FB_MEM) await printMemory(name)
    const parsed = capturedProfiles
    const framesMeasured = name === SCENARIO.NOOP_RETAINED
      ? manualFrames
      : parsed.slice(-frames).map((frame, index) => ({
          ...frame,
          ffiCallCount: manualFrames[index]?.ffiCallCount ?? 0,
          nativeEncodeMs: manualFrames[index]?.nativeEncodeMs ?? 0,
          nativePresented: manualFrames[index]?.nativePresented ?? 0,
          nativeEmitted: manualFrames[index]?.nativeEmitted ?? 0,
          e2eMs: manualFrames[index]?.e2eMs ?? null,
        }))
    const framesEmitted = framesMeasured.reduce((count, frame) => count + frame.nativeEmitted, 0)
    const framesPresented = framesMeasured.reduce((count, frame) => count + frame.nativePresented, 0)
    return {
      name,
      width: size.width,
      height: size.height,
      framesRequested: frames,
      framesMeasured: framesMeasured.length,
      framesEmitted,
      framesSkipped: framesPresented - framesEmitted,
      framesNotPresented: framesMeasured.length - framesPresented,
      emission: SCENARIO_EMISSION[name],
      summary: summarizeFrames(framesMeasured),
      e2eMs: summarizeE2e(framesMeasured),
      topFfiSymbols: topSymbols(engine.getVexartFfiCallCountsBySymbol()),
      frames: framesMeasured,
      ...(name === SCENARIO.COMPOSITOR_ONLY
        ? {
            compositorTransformValues,
            compositorTransformChanged: hasChangingCompositorTransforms(compositorTransformValues),
          }
        : {}),
      ...(name === SCENARIO.SCROLL_HEAVY
        ? {
            scrollOffsets,
            scrollOffsetChanged: hasChangingNumbers(scrollOffsets),
          }
        : {}),
    }
  } finally {
    engine.unbindLoop()
    engine.resetFocus()
    engine.clearSelection()
    dispose()
    loop.destroy()
    engine.setFrameProfileSink(null)
  }
}

function renderScenario(name: ScenarioName, size: Size, ctl: SceneControl) {
  if (name === SCENARIO.DIRTY_REGION) return <DirtyRegionScene width={size.width} height={size.height} />
  if (name === SCENARIO.COMPOSITOR_ONLY) return <CompositorScene width={size.width} height={size.height} />
  if (name === SCENARIO.HOVER_TRANSITION) return <HoverTransitionScene width={size.width} height={size.height} />
  if (name === SCENARIO.SCROLL_HEAVY) return <ScrollHeavyScene width={size.width} height={size.height} />
  if (name === SCENARIO.LONG_LIST_COLOR || name === SCENARIO.LONG_LIST_HEIGHT) return <LongListScene width={size.width} height={size.height} />
  if (name === SCENARIO.TEXT_HEAVY) return <TextHeavyScene width={size.width} height={size.height} ctl={ctl} />
  if (name === SCENARIO.DASHBOARD_ANIMATED) return <AnimatedDashboardScene width={size.width} height={size.height} ctl={ctl} />
  return <DashboardScene width={size.width} height={size.height} />
}

function tick() {
  return new Promise<void>((resolve) => setTimeout(resolve, 0))
}

function printScenario(report: ScenarioReport, kind: ConsumerKind) {
  const total = report.summary.totalMs
  const layout = report.summary.layoutMs
  const paint = report.summary.paintMs
  const ffi = report.summary.ffiCallCount
  const stages = topStageP95(report.summary)
  const e2e = report.e2eMs
  console.log(`  ${report.name.padEnd(18)} ${report.width}×${report.height} frames=${report.framesMeasured} emitted=${report.framesEmitted} skipped=${report.framesSkipped} not-presented=${report.framesNotPresented} (${report.emission})`)
  console.log(`    ${kind === "none" ? "producer-only (no terminal) " : ""}totalMs p50=${total.p50.toFixed(2)} p95=${total.p95.toFixed(2)} p99=${total.p99.toFixed(2)} avg=${total.avg.toFixed(2)} ms`)
  if (kind === "none") console.log("    e2eMs not measured (no consumer)")
  else if (e2e.samples === 0) console.log("    e2eMs n/a (no frame was emitted)")
  else console.log(`    e2eMs p50=${e2e.p50.toFixed(2)} p95=${e2e.p95.toFixed(2)} avg=${e2e.avg.toFixed(2)} max=${e2e.max.toFixed(2)} ms over ${e2e.samples} emitted frames (${kind === "real-terminal" ? "real terminal" : "stand-in consumer, not a terminal"})`)
  console.log(`    layout p95=${layout.p95.toFixed(2)} paint p95=${paint.p95.toFixed(2)} ffi avg=${ffi.avg.toFixed(1)}`)
  if (stages.length > 0) {
    console.log(`    bottlenecks p95: ${stages.map((entry) => `${entry.stage}=${entry.p95.toFixed(2)}`).join(", ")}`)
  }
  if (report.summary.paintBackendNativeEmitMs.p95 > 0) {
    const raw = report.summary.paintBackendNativeRawBytes.p50
    const payload = report.summary.paintBackendNativePayloadBytes.p50
    const ratio = raw > 0 ? payload / raw : 0
    console.log(`    native encode avg=${report.summary.nativeEncodeMs.avg.toFixed(2)} p95=${report.summary.nativeEncodeMs.p95.toFixed(2)} ms`)
    console.log(`    native emit p95: rb=${report.summary.paintBackendNativeReadbackMs.p95.toFixed(2)} compress=${report.summary.paintBackendNativeCompressMs.p95.toFixed(2)} shm=${report.summary.paintBackendNativeShmPrepareMs.p95.toFixed(2)} write=${report.summary.paintBackendNativeWriteMs.p95.toFixed(2)} ms payload=${(payload / 1024).toFixed(0)}KB raw=${(raw / 1024).toFixed(0)}KB ratio=${ratio.toFixed(2)}`)
  }
  if (report.topFfiSymbols.length > 0) {
    console.log(`    top ffi: ${report.topFfiSymbols.slice(0, 4).map((entry) => `${entry.symbol}:${entry.count}`).join(", ")}`)
  }
}

/** The legend printed before any number: which clock each figure is on and who consumed the frames. */
function printMeaning(kind: ConsumerKind) {
  const meaning = metricMeanings(kind)
  console.log(`   consumer: ${kind === "builtin-standin" ? "built-in stand-in behind a pty (a stand-in, NOT a terminal; absolute numbers differ from a real terminal)" : kind === "real-terminal" ? "the real terminal this benchmark runs in" : "none: PRODUCER-ONLY (no terminal)"}`)
  console.log(`   totalMs = ${meaning.totalMs}`)
  console.log(`   e2eMs   = ${meaning.e2eMs}\n`)
}

/**
 * Re-executes this script as the producer with stdout and stdin attached to a
 * pseudo-terminal whose master side is the stand-in consumer (terminal-standin.ts).
 * The stand-in does what a Kitty terminal does with the stream: `shm` segments
 * are read and unlinked, `direct` images are reassembled, base64-decoded and
 * inflated. It answers the producer's DSR query only after everything sent
 * before it was processed, which is what makes the producer's e2e timing and
 * backpressure real. Log text the producer prints is relayed to this process's
 * stdout. Returns the exit code.
 */
async function runWithBuiltinConsumer(options: FrameBreakdownOptions): Promise<number> {
  const relay = createTextRelay((text) => process.stdout.write(text))
  // Unless partial emission is opted out the stand-in plays a terminal that supports frame edits: it answers the probe.
  const standin = createTerminalStandIn({
    onText: relay.write,
    onMarker: () => child.terminal?.write(DSR_REPLY),
    answerProbes: PARTIAL_EMIT_ON(),
    reply: (text) => child.terminal?.write(text),
  })
  // Resolves when the pty reports EOF, i.e. every byte the producer wrote has been delivered to `data`.
  let eof: () => void = () => {}
  const drained = new Promise<void>((resolve) => { eof = resolve })
  const child = Bun.spawn([process.execPath, ...process.execArgv, import.meta.path, ...process.argv.slice(2)], {
    terminal: {
      cols: 200,
      rows: 50,
      data: (_terminal, chunk) => standin.feed(chunk),
      exit: () => eof(),
    },
    env: { ...process.env, [CHILD_ENV]: "1" },
  })
  const code = await child.exited
  await drained
  child.terminal?.close()
  const summary = standin.finish()
  relay.flush()
  const problems: string[] = summary.failures.map((failure) => `consumer: ${failure}`)

  if (existsSync(options.output)) {
    const report = JSON.parse(await readFile(options.output, "utf8")) as BenchmarkReport
    const emitted = report.scenarios.reduce((total, scenario) => total + scenario.framesEmitted, 0)
    const processed = options.transport === "shm" ? summary.shm.segments : summary.direct.images
    // Warmup frames are emitted too, so the consumer must have seen at least every measured emit.
    if (code === 0 && processed < emitted) {
      problems.push(`consumer processed ${processed} ${options.transport === "shm" ? "segments" : "images"} but the report claims ${emitted} emitted frames`)
    }
    const queries = report.scenarios.length * (report.warmup + report.frames)
    if (code === 0 && summary.markers !== queries) {
      problems.push(`consumer answered ${summary.markers} DSR queries but the run brackets ${queries} frames`)
    }
    report.consumerStats = {
      shmSegments: summary.shm.segments,
      shmBytes: summary.shm.bytes,
      images: summary.direct.images,
      imageBytes: summary.direct.imageBytes,
      wireBytes: summary.direct.wireBytes,
      compressedImages: summary.direct.compressedImages,
      markers: summary.markers,
    }
    report.invalidReasons.push(...problems)
    await writeFile(options.output, JSON.stringify(report, null, 2) + "\n")
  }
  const mb = (bytes: number) => (bytes / (1024 * 1024)).toFixed(0)
  console.log(options.transport === "shm"
    ? `   stand-in consumer: ${summary.shm.segments} shm segments (${mb(summary.shm.bytes)} MB) read and unlinked, ${summary.markers} DSR replies`
    : `   stand-in consumer: ${summary.direct.images} direct images (${mb(summary.direct.wireBytes)} MB base64 on the pty, ${mb(summary.direct.imageBytes)} MB of pixels after inflate, ${summary.direct.compressedImages} compressed), ${summary.markers} DSR replies`)
  if (problems.length > 0) {
    problems.forEach((problem) => console.error(`❌ ${problem}`))
    return code === 0 ? 1 : code
  }
  return code
}

/** FB_MEM=1: a sampler of the process RSS, remembering the highest value and the phase it happened in. */
const memTrace = { phase: "start", peak: 0, peakPhase: "", last: 0, timer: null as ReturnType<typeof setInterval> | null }
function memPhase(phase: string) {
  memTrace.phase = phase
  if (!process.env.FB_MEM || memTrace.timer) return
  memTrace.timer = setInterval(() => {
    const rss = process.memoryUsage.rss()
    if (rss > memTrace.peak) { memTrace.peak = rss; memTrace.peakPhase = memTrace.phase }
    if (process.env.FB_MEM === "trace" && performance.now() - memTrace.last > 150) {
      memTrace.last = performance.now()
      console.log(`   memtrace ${memTrace.phase} rss=${(rss / 1048576).toFixed(0)}MB`)
    }
  }, 5)
  memTrace.timer.unref()
}

/** FB_MEM=1: the producer's memory after a scenario, steady (rss now, JS heap after a full GC) and peak (maxRSS). */
async function printMemory(name: string) {
  const mb = (bytes: number) => (bytes / (1024 * 1024)).toFixed(1)
  const active = process.memoryUsage().rss
  if (process.env.FB_HOLD_MS) await Bun.sleep(Number(process.env.FB_HOLD_MS)) // idle: lets the loop's idle trim run, or time to attach vmmap
  const before = process.memoryUsage()
  Bun.gc(true)
  const after = process.memoryUsage()
  const { heapStats } = await import("bun:jsc")
  const stats = heapStats()
  if (process.env.FB_MEM === "types") {
    const top = Object.entries(stats.objectTypeCounts).sort((a, b) => b[1] - a[1]).slice(0, 8).map(([type, count]) => `${type}=${count}`).join(" ")
    console.log(`   jstypes ${name}: ${top}`)
  }
  const { getNativeResourceStats } = await import("../packages/engine/src/loop/resource-stats")
  const kinds = getNativeResourceStats()?.resourcesByKind ?? {}
  const native = Object.entries(kinds).map(([kind, v]) => `${kind}=${v.count}/${mb(v.bytes)}MB`).join(" ")
  console.log(`   native ${name}: ${native}`)
  console.log(`   memory ${name}: rssActive=${mb(active)}MB rss=${mb(before.rss)}MB peakRss=${mb(process.resourceUsage().maxRSS * 1024)}MB sampledPeak=${mb(memTrace.peak)}MB@${memTrace.peakPhase} heapUsed=${mb(after.heapUsed)}MB heapCapacity=${mb(stats.heapCapacity)}MB external=${mb(after.external)}MB arrayBuffers=${mb(after.arrayBuffers)}MB objects=${stats.objectCount} rssAfterGc=${mb(after.rss)}MB`)
}

async function main() {
  const options = parseCli()
  const isChild = process.env[CHILD_ENV] === "1"
  const hints = { isTTY: process.stdout.isTTY === true, env: process.env }
  if (!isChild && needsBuiltinConsumer(options.consumer, hints)) {
    process.exitCode = await runWithBuiltinConsumer(options)
    return
  }
  const kind: ConsumerKind = isChild ? "builtin-standin" : resolveConsumerKind(options.consumer, hints)
  if (kind !== "none" && process.stdin.isTTY !== true) {
    throw new InvalidMeasurement("end-to-end timing reads the terminal's DSR reply on stdin, which is not a terminal; run inside the terminal, or pass --consumer=builtin (or --consumer=none for producer-only numbers)")
  }
  // A failed run must never leave a previous run's report behind for the gate to pass.
  await rm(options.output, { force: true })
  const engine = await loadEngine()
  const scenarios: Array<{ name: ScenarioName; size: Size }> = [
    { name: SCENARIO.DASHBOARD_SMOKE, size: { width: 800, height: 600 } },
    { name: SCENARIO.DASHBOARD_1080P, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.NOOP_RETAINED, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.DIRTY_REGION, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.COMPOSITOR_ONLY, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.HOVER_TRANSITION, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.SCROLL_HEAVY, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.DASHBOARD_ANIMATED, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.LONG_LIST_COLOR, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.LONG_LIST_HEIGHT, size: { width: 1920, height: 1080 } },
    { name: SCENARIO.TEXT_HEAVY, size: { width: 1920, height: 1080 } },
  ]

  printMeaning(kind)
  console.log("\n🔬 Vexart frame breakdown — frames=" + String(options.frames) + " warmup=" + String(options.warmup) + " transport=" + options.transport + " transportObservation=requested-mode nativePresentationRequested=" + (options.nativePresentation ? "on" : "off") + " presentationPath=full-frame scope=internal-frame-timing visibleTerminalLatency=not-measured\n")
  const filtered = options.scenarioFilter
    ? scenarios.filter((s) => options.scenarioFilter!.split(",").map((x) => x.trim()).includes(s.name))
    : scenarios
  const reports: ScenarioReport[] = []
  const channel = kind === "none" ? null : openDsrChannel()
  try {
    for (const scenario of filtered) {
      const report = await runScenario(engine, scenario.name, scenario.size, options.frames, options.warmup, options.transport, options.nativePresentation, channel)
      reports.push(report)
      printScenario(report, kind)
    }
  } finally {
    channel?.close()
  }

  const invalidReasons = reports
    .map((report) => emissionProblem(report.name, report))
    .filter((problem): problem is string => problem !== null)

  const output: BenchmarkReport = {
    version: FRAME_BREAKDOWN_REPORT_VERSION,
    generatedAt: new Date().toISOString(),
    runtime: `bun ${Bun.version}`,
    platform: process.platform,
    arch: process.arch,
    frames: options.frames,
    warmup: options.warmup,
    transport: options.transport,
    nativePresentation: options.nativePresentation,
    nativePresentationRequested: options.nativePresentation,
    measurementScope: MEASUREMENT_SCOPE,
    visibleTerminalLatencyMeasured: false,
    presentationPath: FULL_FRAME_PRESENTATION_PATH,
    transportObservation: TRANSPORT_OBSERVATION,
    deprecatedMetrics: ["paintNativeSnapshotMs"],
    consumerKind: kind,
    producerOnly: kind === "none",
    e2eMeasured: kind !== "none",
    metrics: metricMeanings(kind),
    invalidReasons,
    scenarios: reports,
  }
  await mkdir(dirname(options.output), { recursive: true })
  await writeFile(options.output, JSON.stringify(output, null, 2) + "\n")
  if (invalidReasons.length > 0) {
    console.error(`\n❌ INVALID MEASUREMENT (report written to ${options.output} but marked invalid):`)
    invalidReasons.forEach((reason) => console.error(`   - ${reason}`))
    process.exitCode = 1
    return
  }
  console.log(`\n✅ wrote ${options.output}\n`)
}

try {
  await main()
} catch (error) {
  if (!(error instanceof InvalidMeasurement)) throw error
  console.error(`\n❌ INVALID MEASUREMENT: ${error.message}`)
  process.exitCode = 1
}
