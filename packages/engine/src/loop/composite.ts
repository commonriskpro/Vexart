/**
 * composite.ts — Frame compositing orchestrator.
 *
 * Extracted from loop.ts as part of Phase 3 Slice 3.1.
 * Design ref: openspec/changes/phase-3-loop-decomposition/design.md §Output+Coordinator
 *
 * Owns the full per-frame pipeline:
 *   1. Feed scroll + pointer state & check compositor-only fast path
 *   2. updateInteractiveStates
 *   3. calculateRoots → traverseFrame (single unified DFS layout & render pass)
 *   4. findLayerBoundaries + assignLayersSpatial
 *   5. beginSync → paintFrame → endSync + debug stats
 *
 * Exports:
 *   - CompositeFrameState — all dependencies the coordinator injects per frame
 *   - compositeFrame()    — renders one complete frame
 */

import type { Terminal } from "../terminal/index"
import type { RenderCommand } from "../ffi/render-graph"
import type { TGENode } from "../ffi/node"
import type { FrameProfile, LayerBoundary, LayerSlot, DirtyTrackingHandle, InteractionLatencyTracking, CompositeFrameState, WalkCounters } from "./types"
export type { FrameProfile, CompositeFrameState } from "./types"
import {
  paintFrame as _paintFrame,
  type PaintFrameState,
} from "./paint"
import type { createVexartLayoutCtx } from "./layout-adapter"
import { resetFrameTracking } from "../animation/compositor-path"
import type { DamageRect } from "../ffi/damage"
import type { Layer, LayerStoreHandle } from "../ffi/layers"
import type { RendererBackend } from "../ffi/renderer-backend"
import { traverseFrame, isRetainedCulledChild } from "./pipeline-traverse"
import type { LayerOpBucket } from "./pipeline-types"
import { partialEmitRequested } from "../ffi/partial-emit"
import { isLayoutDirty, clearLayoutDirty, onGlobalDirty, DIRTY_KIND } from "../reconciler/dirty"
import { getThemeEpoch } from "../styling/theme-context"
import { routeScrollDeltas } from "./composite-scroll"
import { getEffectivePosition } from "../reconciler/hit-test"
import { createScrollHandle } from "./scroll"
import {
  bindLayerDirtyStore,
  unbindLayerDirtyStore,
  markLayerDirtyByKey,
  markLayerDamageByKey,
  updateInteractiveStates,
} from "./composite-damage"
import {
  createFrameProfile,
  buildWalkState,
  resetWalkAccumulators,
  syncVisualPropsToOps,
  tryCompositorOnlyFrame,
  assignSlotsFromBuckets,
  reportCompositeDebugStats,
} from "./composite-schedule"

// ── Scroll-frame retention bookkeeping ────────────────────────────────────
//
// Scrolling changes no layout: nodes keep their content-space rects and only
// the scroll offset moves. A frame whose only news is a new scroll offset
// therefore skips the layout pass and lets the traversal reuse per-container
// bookkeeping (see pipeline-traverse "Retained scroll-container children").
// That reuse is valid only while nothing else changed since the traversal that
// recorded it. A "retention epoch" counts those generations: it is advanced
// whenever layout, structure, props, theme or the viewport may have changed.
//
// Dirty marks are classified by what they can invalidate:
//   - pointer / scroll interaction marks and frame requests: nothing;
//   - structural marks (anything but a per-node visual mark): everything;
//   - per-node visual marks (the reconciler's prop writes, and hover / focus
//     feedback): only if the node is a direct child the retained state treats
//     as culled. Every other node is either evaluated live on each frame
//     (ancestors of a scroll container), revisited (anything visible), or
//     never examined while its culled ancestor stays culled. Those marks are
//     seen through the loop's pending node damage queue (checked on every
//     frame, so a mark made on a frame that did not traverse is not lost).
// Layout-affecting prop writes additionally set the layout-dirty flag.

let mutationSeq = 0
onGlobalDirty((scope) => {
  if (scope.kind === DIRTY_KIND.INTERACTION || scope.kind === DIRTY_KIND.FRAME_REQUEST) return
  if (scope.kind === DIRTY_KIND.NODE_VISUAL && scope.nodeId !== undefined) return
  mutationSeq++
})

type RetentionBook = {
  epoch: number
  /** Epoch whose traversal completed and recorded retained data (-1: none). */
  recordedEpoch: number
  seq: number
  mutationSeq: number
  themeEpoch: number
  viewportWidth: number
  viewportHeight: number
  /** A prop of a retained culled child changed since the last traversal. */
  pendingInvalidate: boolean
  /** Last traversal met an element-attached float (never reusable). */
  elementAttach: boolean
  /** Flat [containerId, x, y, ...] offsets the last traversal ran with. */
  offsets: number[]
}

const retentionBooks = new WeakMap<CompositeFrameState, RetentionBook>()

function retentionBook(s: CompositeFrameState): RetentionBook {
  let book = retentionBooks.get(s)
  if (!book) {
    book = {
      epoch: 0,
      recordedEpoch: -1,
      seq: 0,
      mutationSeq: -1,
      themeEpoch: -1,
      viewportWidth: -1,
      viewportHeight: -1,
      pendingInvalidate: false,
      elementAttach: false,
      offsets: [],
    }
    retentionBooks.set(s, book)
  }
  return book
}

/** True when the scroll offsets differ from the ones the last traversal used. */
function scrollOffsetsChanged(book: RetentionBook, offsets: Map<number, { x: number; y: number }>): boolean {
  const prev = book.offsets
  if (prev.length !== offsets.size * 3) return true
  let at = 0
  for (const [id, offset] of offsets) {
    if (prev[at] !== id || prev[at + 1] !== offset.x || prev[at + 2] !== offset.y) return true
    at += 3
  }
  return false
}

/** True when `recorded` (stride-3 id, x, y) holds a non-origin offset for the container. */
function offsetRecordedAsMoved(recorded: number[] | null, id: number): boolean {
  if (!recorded) return false
  for (let at = 0; at < recorded.length; at += 3) {
    if (recorded[at] === id) return recorded[at + 1] !== 0 || recorded[at + 2] !== 0
  }
  return false
}

function recordScrollOffsets(book: RetentionBook, offsets: Map<number, { x: number; y: number }>): void {
  const out = book.offsets
  out.length = 0
  for (const [id, offset] of offsets) out.push(id, offset.x, offset.y)
}

// Stand-in map handed to resetWalkAccumulators when `nodeRefById` must survive
// the reset (clearing it is the only part of the reset retained frames skip).
const retainedNodeRefs = new Map<number, TGENode>()

export {
  bindLayerDirtyStore,
  unbindLayerDirtyStore,
  markLayerDirtyByKey,
  markLayerDamageByKey,
  createFrameProfile,
}

function syncEagerScrollOffsets(s: CompositeFrameState): void {
  if (s.scrollContainers.length === 0) return

  const localOffsets = new Map<number, { x: number; y: number }>()
  for (const container of s.scrollContainers) {
    const sid = container.props.scrollId ?? `tge-scroll-${container.id}`
    const handle = createScrollHandle(sid)
    const ox = container.props.scrollX ? handle.scrollX : 0
    const oy = container.props.scrollY ? handle.scrollY : 0
    localOffsets.set(container.id, { x: ox, y: oy })
  }

  const getCompounded = (container: TGENode): { x: number; y: number } => {
    const cached = s.scrollOffsets.get(container.id)
    if (cached) return cached
    const local = localOffsets.get(container.id) ?? { x: 0, y: 0 }
    let parent = container.parent
    let parentContainer: TGENode | null = null
    while (parent) {
      if (parent.props.scrollX || parent.props.scrollY) {
        parentContainer = parent
        break
      }
      parent = parent.parent
    }
    if (!parentContainer) {
      s.scrollOffsets.set(container.id, local)
      return local
    }
    const parentTotal = getCompounded(parentContainer)
    const total = { x: parentTotal.x + local.x, y: parentTotal.y + local.y }
    s.scrollOffsets.set(container.id, total)
    return total
  }

  s.scrollOffsets.clear()
  for (const container of s.scrollContainers) {
    getCompounded(container)
  }
}

// ── compositeFrame ────────────────────────────────────────────────────────

/**
 * Render one complete frame through the full pipeline.
 *
 * Called by the coordinator's frame() each tick.
  * Returns early (without clearing dirty) if the layout adapter emits no commands.
 */
export function compositeFrame(s: CompositeFrameState, profile?: FrameProfile) {
  const dirtyVersionAtFrameStart = s.dirty.dirtyVersion()
  const dirtyBeforeFrame = s.dirty.dirtyCount()
  const scrollStart = profile ? performance.now() : 0

  // ── Step 1: Feed scroll + pointer state ──
  const now = Date.now()
  const dt = Math.min((now - s.lastFrameTime.value) / 1000, 0.1)
  s.lastFrameTime.value = now

  // Route scroll deltas to the innermost scroll container at pointer position
  let sdx = s.scroll.x
  let sdy = s.scroll.y
  if (s.walkCounters.scrollSpeedCap > 0 && (sdx !== 0 || sdy !== 0)) {
    const cellH = s.term.size.cellHeight || 16
    const maxDelta = s.walkCounters.scrollSpeedCap * cellH
    sdx = Math.max(-maxDelta, Math.min(maxDelta, sdx))
    sdy = Math.max(-maxDelta, Math.min(maxDelta, sdy))
  }
  routeScrollDeltas(s, sdx, sdy)
  s.scroll.x = 0
  s.scroll.y = 0

  // Post-scroll hooks
  for (const cb of s.postScrollCallbacks) cb()
  syncEagerScrollOffsets(s)
  if (profile) profile.scrollMs = performance.now() - scrollStart

  // Compositor fast path
  if (tryCompositorOnlyFrame(s, profile, dirtyVersionAtFrameStart, dirtyBeforeFrame)) {
    return
  }

  // ── Step 2: Update interactive states ──
  const interactionStart = profile ? performance.now() : 0
  const { hadClick, changed, layoutChanged } = updateInteractiveStates(s)
  if (profile) profile.interactionMs = performance.now() - interactionStart
  const dirtyVersionForFrame = s.dirty.dirtyVersion()

  // ── Step 3: Walk tree & Flexily layout pass ──
  const layoutStart = profile || s.debugCadence ? performance.now() : 0
  const isStateLayoutDirty = typeof (s.dirty as any).isLayoutDirty === "function"
    ? (s.dirty as any).isLayoutDirty()
    : isLayoutDirty()
  const layoutDirty = (s.lastLayerBuckets === undefined)
    || (s.root._flexNode?.isDirty?.() ?? false)
    || isStateLayoutDirty
    || layoutChanged
    || s.forceLayerRepaint

  // A scroll offset that differs from the one the last traversal ran with needs
  // a fresh traversal (visual positions, culling, clips) but no layout pass.
  const book = retentionBook(s)
  if (!book.pendingInvalidate) {
    for (const pending of s.pendingNodeDamageRects) {
      const node = s.nodeRefById.get(pending.nodeId)
      if (node && isRetainedCulledChild(node)) {
        book.pendingInvalidate = true
        break
      }
    }
  }
  const scrollMoved = s.lastLayerBuckets !== undefined && scrollOffsetsChanged(book, s.scrollOffsets)

  let layerBuckets: LayerOpBucket[] | null = null
  let boundaries: LayerBoundary[] = []
  let bgSlot: LayerSlot
  let contentSlots: LayerSlot[]
  let slotBoundaryByKey: Map<string, LayerBoundary>
  let needsGraphRebuild = false

  if (!layoutDirty && !scrollMoved && s.lastLayerBuckets) {
    needsGraphRebuild = syncVisualPropsToOps(s.lastLayerBuckets, s.nodeRefById, s.boxNodes, s.dirty)
  }

  if (!layoutDirty && !scrollMoved && s.lastLayerBuckets && !needsGraphRebuild) {
    layerBuckets = s.lastLayerBuckets
    boundaries = s.lastBoundaries ?? []
    bgSlot = s.lastBgSlot!
    contentSlots = s.lastContentSlots ?? []
    slotBoundaryByKey = s.lastSlotBoundaryByKey ?? new Map()
    if (profile) {
      profile.walkTreeMs = 0
      profile.layoutComputeMs = 0
      profile.layoutWritebackMs = 0
      profile.layoutMs = performance.now() - layoutStart
      profile.layerAssignMs = 0
      profile.commands = layerBuckets.reduce((sum, b) => sum + b.ops.length, 0)
      profile.dirtyBefore = dirtyBeforeFrame
    }
  } else {
    // Retention epoch: anything but a pure scroll since the traversal that
    // recorded retained data starts a new generation (and a full walk).
    const themeEpoch = getThemeEpoch()
    const invalidatedByOther = needsGraphRebuild
      || mutationSeq !== book.mutationSeq
      || book.pendingInvalidate
      || themeEpoch !== book.themeEpoch
      || s.viewportWidth !== book.viewportWidth
      || s.viewportHeight !== book.viewportHeight
      || book.recordedEpoch !== book.epoch
    // A frame whose only news is a layout change keeps the retained epoch: the
    // traversal revalidates each retained child against Flexily instead (see
    // pipeline-traverse, "Retained children under a layout change").
    // `forceLayerRepaint` is already part of `layoutDirty`; it stays a full walk.
    const layoutOnly = layoutDirty && !invalidatedByOther && !s.forceLayerRepaint
    const invalidated = invalidatedByOther || (layoutDirty && !layoutOnly)
    if (invalidated) book.epoch++
    const reuseRetained = !invalidated && !book.elementAttach
    book.mutationSeq = mutationSeq
    book.themeEpoch = themeEpoch
    book.viewportWidth = s.viewportWidth
    book.viewportHeight = s.viewportHeight
    book.pendingInvalidate = false
    book.seq++
    // Offsets the previous traversal used, needed below to damage containers that
    // moved back to the origin (their rect shows other content than before).
    const previousOffsets = scrollMoved ? book.offsets.slice() : null
    recordScrollOffsets(book, s.scrollOffsets)
    // A retained frame keeps `nodeRefById`: culled children it does not revisit
    // stay registered exactly as the traversal that recorded them left them.
    resetWalkAccumulators(reuseRetained ? { ...s, nodeRefById: retainedNodeRefs } : s)
    if (layoutDirty) {
      s.layoutAdapter.beginLayout()
      if (profile) profile.walkTreeMs = 0
      const layoutComputeStart = profile ? performance.now() : 0
      s.layoutAdapter.calculateRoots(s.root._flexNode)
      if (profile) profile.layoutComputeMs = performance.now() - layoutComputeStart
      const layoutError = s.layoutAdapter.getLastLayoutError()
      if (layoutError) {
        book.recordedEpoch = -1
        book.offsets.length = 0
        if (profile) profile.layoutMs = performance.now() - layoutStart
        return
      }
    } else if (profile) {
      profile.walkTreeMs = 0
      profile.layoutComputeMs = 0
    }

    // Single unified DFS traversal pass
    const layoutWritebackStart = profile ? performance.now() : 0
    const walkState = buildWalkState(s)
    const traversalResult = traverseFrame(
      s.root,
      walkState,
      s.viewportWidth,
      s.viewportHeight,
      s.scrollOffsets,
      { epoch: book.epoch, seq: book.seq, reuse: reuseRetained, layoutChanged: layoutOnly },
    )
    if (!traversalResult.success) {
      book.recordedEpoch = -1
      book.offsets.length = 0
      if (profile) profile.layoutMs = performance.now() - layoutStart
      return
    }
    book.recordedEpoch = book.epoch
    book.elementAttach = traversalResult.elementAttach === true
    s.walkCounters.scrollSpeedCap = walkState.scrollSpeedCap.value
    s.hasAnyTransforms = traversalResult.hasAnyTransforms

    // Mark damage on layers for any scrolled containers: a container that is
    // scrolled now, or that was scrolled by the previous traversal and is back at
    // the origin (its clip rect shows different rows than the layer last painted).
    for (let i = 0; i < s.scrollContainers.length; i++) {
      const container = s.scrollContainers[i]
      const total = s.scrollOffsets.get(container.id)
      if (total && (total.x !== 0 || total.y !== 0 || offsetRecordedAsMoved(previousOffsets, container.id))) {
        const layerKey = container._layerKey ?? "bg"
        const pos = getEffectivePosition(container, s.scrollOffsets)
        const containerRect: DamageRect = {
          x: Math.round(pos.x),
          y: Math.round(pos.y),
          width: Math.round(container.layout.width),
          height: Math.round(container.layout.height),
        }
        markLayerDamageByKey(layerKey, containerRect)
      }
    }

    if (profile) profile.layoutWritebackMs = performance.now() - layoutWritebackStart
    if (profile) profile.layoutMs = performance.now() - layoutStart

    // Step 4: Clear layout dirty flags
    if (layoutDirty) {
      clearLayoutDirty()
      if (typeof (s.dirty as any).clearLayoutDirty === "function") {
        (s.dirty as any).clearLayoutDirty()
      }
    }

    layerBuckets = traversalResult.layerBuckets
    s.lastLayerBuckets = layerBuckets
    if (syncVisualPropsToOps(layerBuckets, s.nodeRefById, s.boxNodes, s.dirty)) {
      s.dirty.markDirty()
    }

    const totalOps = layerBuckets.reduce((sum, b) => sum + b.ops.length, 0)
    if (totalOps === 0) {
      s.dirty.clearDirty(dirtyVersionForFrame)
      return
    }

    const prepStart = s.debugCadence ? performance.now() : 0
    const layerAssignStart = profile ? performance.now() : 0

    // ── Step 4: Layer boundary + slot assignment ──
    const assigned = assignSlotsFromBuckets(
      layerBuckets,
      s.layerBoundaries,
      s.nodeRefById,
      s.forceLayerRepaint,
    )
    boundaries = assigned.boundaries
    bgSlot = assigned.bgSlot
    contentSlots = assigned.contentSlots
    slotBoundaryByKey = assigned.slotBoundaryByKey

    const flatCommands = assigned.flatCommands
    s.lastCommands = flatCommands
    s.lastBoundaries = boundaries
    s.lastBgSlot = bgSlot
    s.lastContentSlots = contentSlots
    s.lastSlotBoundaryByKey = slotBoundaryByKey

    if (profile) {
      profile.layerAssignMs = performance.now() - layerAssignStart
      profile.prepMs = performance.now() - prepStart
      profile.commands = totalOps
      profile.dirtyBefore = dirtyBeforeFrame
    }
  }

  const cellW = s.term.size.cellWidth || 8
  const cellH = s.term.size.cellHeight || 16

  // ── Step 5: beginSync → paint → endSync ──
  const beginSyncStart = s.debugCadence ? performance.now() : 0
  s.term.beginSync()
  if (profile) profile.beginSyncMs = performance.now() - beginSyncStart

  const paintStart = s.debugCadence ? performance.now() : 0
  // Only while partial emission is requested: otherwise the default path builds and pays for nothing.
  const contentDamage = s.contentDamage && partialEmitRequested() ? s.contentDamage : undefined
  if (!contentDamage) s.contentDamage?.clear()
  const paintState: PaintFrameState = {
    viewportWidth: s.viewportWidth,
    viewportHeight: s.viewportHeight,
    transmissionMode: s.transmissionMode,
    useLayerCompositing: s.useLayerCompositing,
    forceLayerRepaint: s.forceLayerRepaint,
    expFrameBudgetMs: s.expFrameBudgetMs,
    debugCadence: s.debugCadence,
    debugDragRepro: s.debugDragRepro,
    layerStore: s.layerStore,
    layerCache: s.layerCache,
    activeSlotKeys: s.activeSlotKeys,
    suppressNativeLayerDeletes: s.term.caps.tmux && s.term.caps.kittyPlaceholder,
    frameDirtyRects: s.frameDirtyRects,
    pendingNodeDamageRects: s.pendingNodeDamageRects,
    contentDamage,
    nodeRefById: s.nodeRefById,

    backendOverride: s.backendOverride,
    interaction: s.interaction,
    profile,
    layerBuckets: layerBuckets ?? undefined,
  }
  const layerPlan = { bgSlot, contentSlots, slotBoundaryByKey, boundaries }
  const paintResult = _paintFrame(layerPlan, s.lastCommands ?? [], cellW, cellH, paintState, layerBuckets ?? undefined)
  s.pendingNodeDamageRects.length = 0

  // Write back interaction latency from paint state bag
  s.interaction.lastPresentedInteractionSeq.value = paintState.interaction.lastPresentedInteractionSeq.value
  s.interaction.lastPresentedInteractionLatencyMs.value = paintState.interaction.lastPresentedInteractionLatencyMs.value
  s.interaction.lastPresentedInteractionType.value = paintState.interaction.lastPresentedInteractionType.value

  // Override debug stats with coordinator-owned values (nodeCount, dirtyBefore)
  reportCompositeDebugStats(s, paintResult, dirtyBeforeFrame)

  if (profile) {
    const totalPaintMs = performance.now() - paintStart
    profile.ioMs = paintResult.ioMs
    profile.paintMs = Math.max(0, totalPaintMs - paintResult.ioMs)
  }

  const endSyncStart = s.debugCadence ? performance.now() : 0
  s.term.endSync()
  if (profile) {
    profile.endSyncMs = performance.now() - endSyncStart
    profile.repainted = paintResult.repaintedThisFrame
  }

  s.dirty.clearDirty(dirtyVersionForFrame)
  resetFrameTracking()
}
