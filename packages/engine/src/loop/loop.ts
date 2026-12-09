import { releaseSubtreeImages } from "../ffi/native-image-assets"
import { visualDamageRect } from "./damage-bounds"
import { createContentDamageTracker } from "./content-damage"
/**
 * loop.ts — Render loop coordinator.
 *
 * Owns scheduling, state, and the public RenderLoop API.
 * Delegates each frame to compositeFrame() in composite.ts.
 *
 * Architecture (per design.md §Coordinator):
 *   scheduleNextFrame → frame() → compositeFrame(state)
 *     → walkTree → layout → assignLayers → paint → composite
 */

// NOTE: All console.log/warn/error calls in production code paths should be
// gated behind env vars (VEXART_DEBUG_*, VEXART_LOG_*). Ungated logging at
// 60fps causes measurable I/O overhead.

import type { Terminal } from "../terminal/index"
import { type TGENode, createNode, parseSizing } from "../ffi/node"
import { syncAllLayoutProps, syncLayoutProp } from "../ffi/flex-sync"
import { createVexartLayoutCtx } from "./layout-adapter"
import {
  DIRTY_KIND,
  createDirtyTracker,
  markDirty as globalMarkDirty,
  isDirty as globalIsDirty,
  clearDirty as globalClearDirty,
  dirtyVersion as globalDirtyVersion,
  markLayoutDirty as globalMarkLayoutDirty,
  onGlobalDirty,
  onGlobalLayoutDirty,
  type DirtyScope,
} from "../reconciler/dirty"
import { unbindLoop } from "../reconciler/pointer"
import { setActiveScrollOffsets } from "../reconciler/hit-test"
import { pointerMotionIsObservable, toPointerObserver, type PointerObserver } from "./layout"
import { pointerWakePolicy } from "./pointer-wake"
import {
  hasActiveAnimations,
  resetActiveAnimations,
  setLoopAnimationDriver,
  stepActiveAnimations,
} from "./animation"
import { resetCompositorPathState } from "../animation/compositor-path"
import { getActiveEngineContext, setActiveEngineContext } from "../context"
import { clearImageCache } from "./image"
import { debugFrameStart, debugRecordFfiCounts } from "./debug"
import { type Layer, createLayerStore } from "../ffi/layers"
import { type DamageRect } from "../ffi/damage"
import { createGpuRendererBackendForTerminal } from "../ffi/gpu-renderer-backend"

import { getRendererBackend, setRendererBackend, type RendererBackend } from "../ffi/renderer-backend"
import {
  boostWindowFor as schedulerBoostWindowFor,
  hasRecentInteraction as schedulerHasRecentInteraction,
  type InteractionKind,
} from "./frame-scheduler"
import { bindLayerDirtyStore, unbindLayerDirtyStore, compositeFrame, createFrameProfile, type CompositeFrameState, type FrameProfile } from "./composite"
import type { LayerBoundary, RenderLoop } from "./types"
import { createFrameScheduler } from "../scheduler/index"
import { disableNativePresentation, enableNativePresentation, isNativePresentationEnabled, isNativePresentationForcedOff, nativePresentationForcedOffReason } from "../ffi/native-presentation-flags"
import { tickNativePresentationRecovery } from "../ffi/native-presentation-ops"
import { getVexartFfiCallCount, getVexartFfiCallCountsBySymbol, resetVexartFfiCallCounts } from "../ffi/vexart-bridge"

type FrameProfileSink = (profile: FrameProfile) => void

let frameProfileSink: FrameProfileSink | null = null

export function setFrameProfileSink(sink: FrameProfileSink | null) {
  frameProfileSink = sink
}

function freeFlexTree(node: TGENode): void {
  if (node._flexNode) {
    node._flexNode.free()
    node._flexNode = null
  }
  for (const child of node.children) freeFlexTree(child)
}

/**
 * A viewport change is a new constraint for every retained Grid node, not
 * just for the root. Flexily propagates dirty state from a node to its
 * ancestors, but it intentionally does not mark descendants dirty; visiting
 * the Grid nodes here prevents a nested Grid from reusing a stale intrinsic
 * snapshot after resize.
 */
function markGridTreeDirty(node: TGENode): number {
  let count = 0
  if (node.props.layout === "grid" && node._flexNode) {
    node._flexNode.markDirty()
    count++
  }
  for (const child of node.children) count += markGridTreeDirty(child)
  return count
}

/** @public */
export type RenderLoopOptions = {
  backend?: RendererBackend
  experimental?: {
    frameBudgetMs?: number
    maxFps?: number
    idleMaxFps?: number
    interactionMaxFps?: number
    forceLayerRepaint?: boolean
    nativePresentation?: boolean
    nativeLayerRegistry?: boolean
    /** Milliseconds without a frame before idle memory is trimmed; 0 disables. Default 5000 (`VEXART_IDLE_TRIM_MS`). */
    idleTrimMs?: number
  }
}

/** Idle time before the loop trims frame-cost memory: `VEXART_IDLE_TRIM_MS`, 5 s by default, 0 = never. */
function idleTrimDefaultMs() {
  const value = Number(process.env.VEXART_IDLE_TRIM_MS)
  return process.env.VEXART_IDLE_TRIM_MS !== undefined && Number.isFinite(value) && value >= 0 ? value : 5000
}

/** @public */
export type { RenderLoop }

/** @public */
export function createRenderLoop(term: Terminal, opts?: RenderLoopOptions): RenderLoop {
  const layoutAdapter = createVexartLayoutCtx()
  const dirtyTracker = createDirtyTracker()
  setLoopAnimationDriver(true)
  // Interactive nodes whose state pointer motion can change, snapshotted from
  // the last frame's walk. Rebuilt lazily on the first pointer event after a
  // frame, so per-move cost is independent of tree size.
  let pointerObservers: PointerObserver[] | null = null
  let hasRetainedFrame = false
  const isDirty = () => dirtyTracker.isDirty() || globalIsDirty()
  const clearDirty = (expectedVersion?: number) => {
    dirtyTracker.clearDirty(expectedVersion)
    if (!dirtyTracker.isDirty()) {
      globalClearDirty()
    }
  }
  const markDirty = (scope?: DirtyScope) => {
    dirtyTracker.markDirty()
    globalMarkDirty(scope, dirtyTracker)
  }
  const layerStore = createLayerStore()
  const { createLayer, updateLayerGeometry, markLayerClean, imageIdForLayer, resetLayers, dirtyCount, layerCount, markLayerDamaged, getPreviousLayerRect, removeLayer } = layerStore
  const markAllDirty = layerStore.markAllDirty

  const expFrameBudgetMs = opts?.experimental?.frameBudgetMs ?? 0

  if (term.caps.tmux ? !term.caps.kittyPlaceholder : !term.caps.kittyGraphics) {
    throw new Error("Vexart GPU-only renderer requires a terminal with Kitty graphics support")
  }
  const isTmuxPlaceholderPresentation = term.caps.tmux && term.caps.kittyPlaceholder
  const nativePresentationRequested = opts?.experimental?.nativePresentation !== false
  if (!nativePresentationRequested) {
    disableNativePresentation("nativePresentation disabled by render loop option")
  } else if (isNativePresentationForcedOff()) {
    disableNativePresentation(nativePresentationForcedOffReason() ?? "native presentation forced off")
  } else {
    // All transport modes (direct/file/shm) are handled natively by Rust.
    // Rust does readback+compress+emit internally — no TS readback needed.
    enableNativePresentation(`native presentation for ${term.caps.transmissionMode} transport`)
  }

  const root = createNode("root")
  root._dirtyTracker = dirtyTracker
  let viewportWidth = term.size.pixelWidth || term.size.cols * (term.size.cellWidth || 8)
  let viewportHeight = term.size.pixelHeight || term.size.rows * (term.size.cellHeight || 16)
  root.props = { width: viewportWidth, height: viewportHeight }
  root._widthSizing = parseSizing(viewportWidth)
  root._heightSizing = parseSizing(viewportHeight)
  syncAllLayoutProps(root)
  layoutAdapter.init(viewportWidth, viewportHeight)

  // ── Per-loop damage and layout state ──
  const frameDirtyRects: DamageRect[] & { clear?: () => void } = []
  frameDirtyRects.clear = () => { frameDirtyRects.length = 0 }
  const pendingNodeDamageRects: Array<{ nodeId: number; rect: DamageRect }> & { clear?: () => void } = []
  pendingNodeDamageRects.clear = () => { pendingNodeDamageRects.length = 0 }
  const scrollOffsets = new Map<number, { x: number; y: number }>()
  const activeSlotKeys = new Set<string>()


  let timer: ReturnType<typeof setTimeout> | null = null
  const maxFps = opts?.experimental?.maxFps ?? 60
  const idleMaxFps = opts?.experimental?.idleMaxFps ?? Math.min(maxFps, 60)
  const interactionMaxFps = opts?.experimental?.interactionMaxFps ?? Math.min(maxFps, 60)
  const forceLayerRepaint = opts?.experimental?.forceLayerRepaint === true
  const idleFps = Math.max(1, Math.min(idleMaxFps, maxFps))
  const interactionFps = Math.max(1, Math.min(interactionMaxFps, maxFps))
  const idleInterval = Math.max(Math.round(1000 / idleFps), 8)
  const activeInterval = Math.max(Math.round(1000 / maxFps), 8)
  const interactionInterval = Math.max(Math.round(1000 / interactionFps), 8)
  const keyInteractionBoostMs = 220
  const scrollInteractionBoostMs = 320
  const pointerInteractionBoostMs = 520
  const interactionNudgeDelayMs = 4
  let isSuspended = false
  let scheduledIntervalMs = 0
  let scheduledDelayMs = 0
  let scheduledAtMs = 0
  let lastFrameStartedAt = 0
  let nextFrameDeadlineMs = 0
  let interactionBoostUntilMs = performance.now()
  let lastInteractionFrameAt = 0
  let loopStarted = false
  let isRenderingFrame = false
  let pendingInteractionFrameKind: InteractionKind | null = null

  // ── Stable state objects passed by reference into compositeFrame ──
  const scroll = { x: 0, y: 0 }
  const pointer = { x: viewportWidth / 2, y: viewportHeight / 2, down: false, dirty: true, pendingPress: false, pendingRelease: false, capturedNodeId: 0, pressOriginSet: false, prevActiveNode: null as TGENode | null }
  const walkCounters = { scrollSpeedCap: 0 }
  const rectNodes: TGENode[] = []
  const textNodes: TGENode[] = []
  const boxNodes: TGENode[] = []
  const nodeRefById = new Map<number, TGENode>()
  const rectNodeById = new Map<number, TGENode>()
  const layerBoundaries: LayerBoundary[] = []
  const scrollContainers: TGENode[] = []
  const nodeCountValue = { value: 0 }
  const layerCache = new Map<string, Layer>()
  bindLayerDirtyStore(layerCache)
  const postScrollCallbacks: (() => void)[] = []
  const lastPresentedInteractionSeq = { value: 0 }
  const lastPresentedInteractionLatencyMs = { value: 0 }
  const lastPresentedInteractionType = { value: null as string | null }
  const lastFrameTime = { value: Date.now() }

  // ── Frame budget scheduler (Slice 3.4) ──
  const scheduler = createFrameScheduler()

  const loopBackend: RendererBackend = opts?.backend ?? getRendererBackend() ?? createGpuRendererBackendForTerminal(term)
  if (!opts?.backend && !getRendererBackend()) setRendererBackend(loopBackend)

  function getOrCreateLayer(key: string, z: number): Layer {
    const existing = layerCache.get(key)
    if (existing) { existing.z = z; return existing }
    const layer = createLayer(z)
    layerCache.set(key, layer)
    return layer
  }

  function boostFor(kind: InteractionKind) {
    return schedulerBoostWindowFor(kind, { key: keyInteractionBoostMs, scroll: scrollInteractionBoostMs, pointer: pointerInteractionBoostMs })
  }

  function markInteractionActive(kind: InteractionKind = "pointer") {
    interactionBoostUntilMs = Math.max(interactionBoostUntilMs, performance.now() + boostFor(kind))
  }

  function hasRecentInteraction() {
    return schedulerHasRecentInteraction(performance.now(), interactionBoostUntilMs, pointer.capturedNodeId, pointer.down)
  }

  function scheduleNextFrame() {
    if (isSuspended || !loopStarted) return
    if (timer !== null) { clearTimeout(timer); timer = null }
    if (!isDirty() && !hasActiveAnimations() && dirtyCount() === 0) return
    const interval = (hasActiveAnimations() || hasRecentInteraction()) ? activeInterval : idleInterval
    const now = performance.now()
    if (nextFrameDeadlineMs === 0 || scheduledIntervalMs !== interval) {
      nextFrameDeadlineMs = now + interval
    } else {
      nextFrameDeadlineMs += interval
      if (nextFrameDeadlineMs < now) nextFrameDeadlineMs = now
    }
    scheduledIntervalMs = interval
    scheduledAtMs = now
    scheduledDelayMs = Math.max(0, nextFrameDeadlineMs - now)
    timer = setTimeout(() => { timer = null; try { if (isDirty() || hasActiveAnimations()) frame() } catch (e) { console.error("[vexart] frame error:", e) } scheduleNextFrame() }, scheduledDelayMs)
  }

  function nudgeInteraction(kind: InteractionKind) {
    markInteractionActive(kind)
    if (isSuspended || timer === null || !isDirty()) return
    const now = performance.now()
    const wait = Math.max(0, interactionInterval - (now - lastInteractionFrameAt))
    const targetDelay = Math.max(kind === "pointer" ? 0 : kind === "scroll" ? 1 : interactionNudgeDelayMs, wait)
    const remainingMs = Math.max(0, nextFrameDeadlineMs - now)
    if (remainingMs <= targetDelay + 1) return
    clearTimeout(timer)
    timer = null
    scheduledDelayMs = targetDelay
    scheduledAtMs = now
    nextFrameDeadlineMs = now + targetDelay
    timer = setTimeout(() => { try { if (isDirty()) frame() } catch (e) { console.error("[vexart] frame error:", e) } scheduleNextFrame() }, targetDelay)
  }

  function requestInteractionFrame(kind: InteractionKind) {
    markInteractionActive(kind)
    if (isSuspended || !isDirty()) return
    pendingInteractionFrameKind = kind
    if (!isRenderingFrame) nudgeInteraction(kind)
  }

  function wakeForDirty(kind: InteractionKind = "pointer") {
    if (!loopStarted || isSuspended || !isDirty()) return
    markInteractionActive(kind)
    if (isRenderingFrame) {
      pendingInteractionFrameKind = pendingInteractionFrameKind ?? kind
      return
    }
    if (timer === null) {
      scheduledDelayMs = 0
      scheduledAtMs = performance.now()
      nextFrameDeadlineMs = scheduledAtMs
      timer = setTimeout(() => { try { if (isDirty()) frame() } catch (e) { console.error("[vexart] frame error:", e) } scheduleNextFrame() }, 0)
      return
    }
    nudgeInteraction(kind)
  }

  // When any caller (reconciler, mount, focus system) marks dirty via the
  // global tracker, also mark all GPU layers dirty so the paint phase does
  // not reuse stale cached layers, then wake the loop. This is essential for
  // Solid updates caused by event handlers running during a frame: the state
  // mutation may happen after the input nudge, so dirty itself must schedule
  // the follow-up repaint.
  const queueScopedNodeDamage = (scope: DirtyScope) => {
    if (scope.kind !== DIRTY_KIND.NODE_VISUAL || scope.nodeId === undefined) return false
    const node = nodeRefById.get(scope.nodeId)
    if (!node) return false
    const rect = scope.rect ?? (node.layout.width > 0 && node.layout.height > 0 ? visualDamageRect(node, 32) : null)
    if (!rect) return false
    pendingNodeDamageRects.push({ nodeId: scope.nodeId, rect })
    return true
  }

  const unsubGlobalDirty = onGlobalDirty((scope) => {
    dirtyTracker.markDirty()
    if (scope.kind === DIRTY_KIND.FULL) {
      markAllDirty()
    } else if (scope.kind === DIRTY_KIND.NODE_VISUAL) {
      // Try scoped layer damage via the walk-tree node ref. If the node isn't
      // in nodeRefById (new node from reconciliation, or text child that walkTree
      // doesn't track individually), skip the markAllDirty fallback — the global
      // dirty flag is already set by the caller, so the frame loop will run
      // walkTree which discovers the new node and paints its layer.
      // markAllDirty for unresolved NODE_VISUAL was defeating layer caching
      // because every reactive update that inserts/removes nodes triggered it.
      queueScopedNodeDamage(scope)
    }
    wakeForDirty("pointer")
  })

  const unsubGlobalLayoutDirty = onGlobalLayoutDirty(() => {
    dirtyTracker.markLayoutDirty()
  })

  function feedScroll(dx: number, dy: number) {
    scroll.x += dx; scroll.y += dy
    markInteractionActive("scroll")
    markDirty({ kind: DIRTY_KIND.INTERACTION })
  }

  function currentPointerObservers(): PointerObserver[] {
    if (pointerObservers) return pointerObservers
    const list: PointerObserver[] = []
    for (const node of rectNodes) {
      const observer = toPointerObserver(node)
      if (observer) list.push(observer)
    }
    pointerObservers = list
    return list
  }

  /** True when pointer motion could change something (capture, or any hover/active/move observer). */
  function needsPointerRepaint(): boolean {
    if (pointer.capturedNodeId !== 0) return true
    return currentPointerObservers().length > 0
  }

  /**
   * Can a plain move (no button edge) change anything observable? Only answerable
   * against retained state: when a frame is pending, running, animating or has
   * never run, the retained layout may be stale, so the caller wakes as before.
   */
  function pointerMoveIsObservable(): boolean {
    if (pointerWakePolicy.legacy) return true
    if (pointer.down || pointer.capturedNodeId !== 0) return true
    if (!hasRetainedFrame || isRenderingFrame || isDirty() || hasActiveAnimations() || pendingInteractionFrameKind !== null) return true
    if (dirtyTracker.isLayoutDirty()) return true
    const observers = currentPointerObservers()
    if (observers.length === 0) return false
    setActiveScrollOffsets(scrollOffsets)
    return pointerMotionIsObservable(observers, pointer.x, pointer.y, pointer.down, scrollOffsets)
  }

  function feedPointer(x: number, y: number, down: boolean) {
    const moved = x !== pointer.x || y !== pointer.y
    const changedDown = down !== pointer.down
    pointer.x = x; pointer.y = y
    if (down && !pointer.down) pointer.pendingPress = true
    if (!down && pointer.down) pointer.pendingRelease = true
    pointer.down = down
    pointer.dirty = true
    const wakeForMove = !changedDown && moved && pointerMoveIsObservable()
    if (changedDown || wakeForMove) {
      markInteractionActive("pointer")
      markDirty({ kind: DIRTY_KIND.INTERACTION })
    }
    // Presses/releases are nudged by the input layer; moves nudge here so a
    // move that cannot change anything never schedules a frame at all.
    if (wakeForMove) requestInteractionFrame("pointer")
  }

  // ── Stable CompositeFrameState (built once, mutated each frame) ──
  const cs: CompositeFrameState = {
    root,
    viewportWidth,
    viewportHeight,
    term,
    layoutAdapter,
    scroll,
    pointer,
    postScrollCallbacks,
    walkCounters,
    rectNodes, textNodes, boxNodes,
    rectNodeById, nodeRefById,
    layerBoundaries, scrollContainers, nodeCountValue,
    layerCache, activeSlotKeys, frameDirtyRects, pendingNodeDamageRects, scrollOffsets,
    contentDamage: createContentDamageTracker(),
    layerStore: { getOrCreateLayer, getPreviousLayerRect, updateLayerGeometry, markLayerDamaged, markLayerClean, imageIdForLayer, removeLayer, layerCount },
    dirty: {
      markDirty,
      markAllDirty,
      clearDirty,
      dirtyVersion: () => dirtyTracker.dirtyVersion(),
      dirtyCount,
      isLayoutDirty: () => dirtyTracker.isLayoutDirty(),
      clearLayoutDirty: () => dirtyTracker.clearLayoutDirty(),
      markLayoutDirty: () => {
        dirtyTracker.markLayoutDirty()
        globalMarkLayoutDirty(dirtyTracker)
      },
    } as unknown as import("./types").DirtyTrackingHandle,

    backendOverride: loopBackend,
    useLayerCompositing: true,
    forceLayerRepaint,
    expFrameBudgetMs,
    transmissionMode: term.caps.transmissionMode,
    debugCadence: !!frameProfileSink,
    debugDragRepro: false,
    interaction: { lastPresentedInteractionSeq, lastPresentedInteractionLatencyMs, lastPresentedInteractionType },
    lastFrameTime,
  }

  // Idle trim: once nothing has rendered for a while, give back the memory that only makes the
  // next frame cheaper (see `RendererBackend.trim`). Armed after every frame, so an application
  // that draws continuously never trims and one that went quiet trims exactly once.
  const idleTrimMs = opts?.experimental?.idleTrimMs ?? idleTrimDefaultMs()
  let idleTrimTimer: ReturnType<typeof setTimeout> | null = null
  function armIdleTrim() {
    if (idleTrimTimer !== null) clearTimeout(idleTrimTimer)
    idleTrimTimer = null
    if (idleTrimMs <= 0 || isSuspended) return
    idleTrimTimer = setTimeout(() => {
      idleTrimTimer = null
      if (isSuspended || isRenderingFrame || isDirty() || hasActiveAnimations()) return
      try { loopBackend.trim?.() } catch (e) { console.error("[vexart] idle trim error:", e) }
    }, idleTrimMs)
    ;(idleTrimTimer as { unref?: () => void }).unref?.()
  }

  function frame() {
    tickNativePresentationRecovery()
    if (isRenderingFrame) return
    if (!isDirty() && !hasActiveAnimations() && (dirtyCount() === 0 || !hasRecentInteraction()) && pendingInteractionFrameKind === null) return
    isRenderingFrame = true
    const frameStartedAt = performance.now()
    if (hasActiveAnimations()) {
      stepActiveAnimations(frameStartedAt)
    }
    if (hasRecentInteraction()) lastInteractionFrameAt = frameStartedAt
    const prevEngineCtx = getActiveEngineContext()
    if (root._engineContext) setActiveEngineContext(root._engineContext)
    try {
      const profile: FrameProfile | undefined = frameProfileSink
        ? createFrameProfile({
            scheduledIntervalMs,
            scheduledDelayMs,
            timerDelayMs: scheduledAtMs > 0 ? frameStartedAt - scheduledAtMs - scheduledDelayMs : 0,
            sincePrevFrameMs: lastFrameStartedAt > 0 ? frameStartedAt - lastFrameStartedAt : 0,
          })
        : undefined
      lastFrameStartedAt = frameStartedAt
      // Update mutable viewport fields in cs (may change on resize)
      cs.viewportWidth = viewportWidth
      cs.viewportHeight = viewportHeight
      cs.backendOverride = loopBackend
      cs.debugCadence = !!frameProfileSink
      resetVexartFfiCallCounts()
      const finishDebugFrame = debugFrameStart()
      compositeFrame(cs, profile)
      // Drain scheduler lanes in priority order after the main frame
      scheduler.drainFrame(expFrameBudgetMs > 0 ? expFrameBudgetMs : 12, () => !hasRecentInteraction() && !isDirty())
      debugRecordFfiCounts(getVexartFfiCallCount(), Object.fromEntries(getVexartFfiCallCountsBySymbol()))
      finishDebugFrame()
      if (profile) {
        profile.totalMs = performance.now() - frameStartedAt
        frameProfileSink?.({ ...profile })
      }
    } finally {
      if (root._engineContext) setActiveEngineContext(prevEngineCtx)
      isRenderingFrame = false
      hasRetainedFrame = true
      armIdleTrim()
      pointerObservers = null
      if (pendingInteractionFrameKind && !isSuspended && isDirty()) {
        const kind = pendingInteractionFrameKind
        pendingInteractionFrameKind = null
        nudgeInteraction(kind)
      } else {
        pendingInteractionFrameKind = null
      }
    }
  }

  // Resize coalescing: at most one resize+frame in flight. The first event
  // while idle renders immediately; events that arrive while a resize frame is
  // running (or queued behind it in the same turn) only record the latest size
  // and are rendered by a single drain that runs right after the in-flight
  // turn yields (setTimeout 0, no debounce). Superseded sizes never render.
  type PendingResize = { width: number; height: number }
  let resizePending: PendingResize | null = null
  let resizeDrainTimer: ReturnType<typeof setTimeout> | null = null

  function applyResizeState(next: PendingResize) {
    viewportWidth = next.width; viewportHeight = next.height
    layoutAdapter.setDimensions(next.width, next.height)
    root.props.width = next.width; root.props.height = next.height
    root._widthSizing = parseSizing(next.width); root._heightSizing = parseSizing(next.height)
    syncLayoutProp(root, "width", next.width); syncLayoutProp(root, "height", next.height)
    markGridTreeDirty(root)
    resetLayers(); layerCache.clear()
    pointerObservers = null
    globalMarkLayoutDirty(dirtyTracker)
    markDirty(); markAllDirty(); markInteractionActive()
  }

  function drainResize() {
    const next = resizePending
    if (!next) return
    resizePending = null
    // The drain timer both marks the resize as in flight and, once it fires,
    // renders whatever size arrived meanwhile.
    resizeDrainTimer = setTimeout(() => {
      resizeDrainTimer = null
      if (resizePending) drainResize()
    }, 0)
    applyResizeState(next)
    if (timer !== null) { clearTimeout(timer); timer = null }
    scheduledDelayMs = 0; nextFrameDeadlineMs = 0
    // Render in a microtask: still the same turn (no delay), but after every
    // other onResize subscriber (app-level dimension signals) has updated, so
    // the frame already contains size-dependent content instead of needing a
    // second frame for it.
    queueMicrotask(() => {
      if (isSuspended) return
      if (!isRenderingFrame) frame()
      if (timer === null) scheduleNextFrame()
    })
  }

  const unsubResize = term.onResize((size) => {
    const next = {
      width: size.pixelWidth || size.cols * (size.cellWidth || 8),
      height: size.pixelHeight || size.rows * (size.cellHeight || 16),
    }
    if (isSuspended) {
      resizePending = null
      applyResizeState(next)
      return
    }
    resizePending = next
    if (resizeDrainTimer !== null || isRenderingFrame) {
      // Busy: the in-flight drain timer (or the frame's own follow-up) picks up
      // the latest size. Guarantee a drain exists even when only a frame runs.
      if (resizeDrainTimer === null) {
        resizeDrainTimer = setTimeout(() => {
          resizeDrainTimer = null
          if (resizePending) drainResize()
        }, 0)
      }
      return
    }
    drainResize()
  })

  const renderLoop: RenderLoop = {
    root,
    backend: loopBackend,
    feedScroll,
    feedPointer,
    nudgeInteraction,
    requestInteractionFrame,
    needsPointerRepaint,
    setPointerCapture(nodeId: number) {
      pointer.capturedNodeId = nodeId
    },
    releasePointerCapture(nodeId: number) {
      if (pointer.capturedNodeId === nodeId) pointer.capturedNodeId = 0
    },
    getCapturedNodeId() {
      return pointer.capturedNodeId
    },
    onPostScroll(cb: () => void) {
      postScrollCallbacks.push(cb)
      return () => { const idx = postScrollCallbacks.indexOf(cb); if (idx >= 0) postScrollCallbacks.splice(idx, 1) }
    },
    start() { loopStarted = true; frame(); nextFrameDeadlineMs = 0; scheduleNextFrame() },
    stop() { loopStarted = false; if (timer) { clearTimeout(timer); timer = null }; scheduledDelayMs = 0; nextFrameDeadlineMs = 0 },
    frame,
    markNodeLayerDamaged(nodeId: number, rect?: DamageRect) {
      const node = nodeRefById.get(nodeId)
      if (!node) return
      const layer = layerCache.get(node._layerKey ?? "bg")
      if (!layer) return
      if (rect) markLayerDamaged(layer, rect); else layer.dirty = true
      markDirty({ kind: DIRTY_KIND.NODE_VISUAL, nodeId, rect })
    },
    suspend() {
      if (isSuspended) return
      isSuspended = true
      if (timer) { clearTimeout(timer); timer = null }
      scheduledDelayMs = 0; nextFrameDeadlineMs = 0
      term.suspend()
    },
    resume() {
      if (!isSuspended) return
      isSuspended = false
      term.resume()
      markDirty(); markAllDirty()
      loopStarted = true
      frame(); nextFrameDeadlineMs = 0; scheduleNextFrame()
    },
    suspended() { return isSuspended },
    scheduleTask: scheduler.scheduleTask,
    destroy() {
      loopStarted = false
      isSuspended = true
      if (idleTrimTimer !== null) { clearTimeout(idleTrimTimer); idleTrimTimer = null }
      if (timer) {
        clearTimeout(timer)
        timer = null
      }
      scheduledDelayMs = 0
      nextFrameDeadlineMs = 0
      unsubGlobalDirty()
      unsubGlobalLayoutDirty()
      unsubResize()
      if (resizeDrainTimer !== null) { clearTimeout(resizeDrainTimer); resizeDrainTimer = null }
      resizePending = null
      unbindLoop(renderLoop)

      unbindLayerDirtyStore(layerCache)
      releaseSubtreeImages(root)
      clearImageCache()
      loopBackend.destroy?.()
      if (getRendererBackend() === loopBackend) {
        setRendererBackend(null)
      }

      resetLayers()
      layerCache.clear()
      frameDirtyRects.clear?.()
      frameDirtyRects.length = 0
      pendingNodeDamageRects.clear?.()
      pendingNodeDamageRects.length = 0
      scrollOffsets.clear()
      activeSlotKeys.clear()

      setLoopAnimationDriver(false)
      resetActiveAnimations()
      resetCompositorPathState()

      layoutAdapter.destroy()
      freeFlexTree(root)
      root._dirtyTracker = null
      dirtyTracker.clearDirty()
      dirtyTracker.clearLayoutDirty()
      pointerObservers = null
    },
  }

  return renderLoop
}
