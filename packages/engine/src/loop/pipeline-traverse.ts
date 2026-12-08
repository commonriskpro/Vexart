/**
 * pipeline-traverse.ts — Unified pre-order DFS layout writeback, layer routing, and op emission.
 *
 * Replaces walkTree array population + endLayout + writeLayoutBack + buildRenderGraphFrame
 * in a single high-performance pre-order traversal over the TGENode tree.
 *
 * Architectural guarantees:
 *   - Snapshot-and-restore atomicity on error paths (Layout never half-written).
 *   - Zero placeholder matrices for effects (computed directly before op emission).
 *   - Stacking-sorted child recursion with deferred root/element-attached floats.
 *   - Direct RenderGraphOp emission into active LayerOpBucket.
 *   - Symmetrical lifecycle: clip and layer push/pop strictly balanced.
 */

import {
  type TGENode,
  type TGEProps,
  resolveProps,
  parseColor,
  ensureCompositorExtra,
  ensureImageExtra,
  ensureCanvasExtra,
  getGridLayoutError,
} from "../ffi/node"
import {
  CMD,
  type RectangleRenderOp,
  type TextRenderOp,
  type BorderRenderOp,
  type ImageRenderOp,
  type CanvasRenderOp,
  type EffectRenderOp,
  type EffectConfig,
  type ImagePaintConfig,
  type CanvasPaintConfig,
} from "../ffi/render-graph"
import {
  hashString,
  getTransformStateId,
  getEffectStateId,
} from "./effect-hash"
export { hashString } from "./effect-hash"
import { type Matrix3 } from "../ffi/matrix"
import {
  CanvasContext,
  serializeCanvasDisplayList,
  hashCanvasDisplayList,
} from "../ffi/canvas"
import { normalizeTextForLayout, resolveLineHeightPx } from "../ffi/text-layout"
import type { WalkTreeState } from "./types"
import { collectText } from "./text-util"
import {
  type PipelineContext,
  type LayerOpBucket,
  createPipelineContext,
  getCurrentClipBounds,
  pushLayer,
  popLayer,
  emitOp,
  nodeRegistryEpoch,
} from "./pipeline-types"
import { decodeImageForNode } from "./image"
import {
  hasBackdropEffect,
  isInteractiveNode,
  BACKDROP_FIELDS,
} from "./predicates"
import { AUTO_LAYER_BUDGET, shouldPromoteToLayer } from "./layer-boundary"
import { shouldPromoteInteractionLayer } from "../reconciler/interaction"
import { ATTACH_POINT } from "./layout-adapter"
import { createScrollHandle, updateScrollContainerGeometry } from "./scroll"

import {
  attachClipStackToOp,
  createBackdropMetadata,
  createClipStateId,
  pushScrollClip,
  popScrollClip,
} from "./pipeline-clip"
import {
  applyNodeTransform,
  applyRootTransform,
} from "./pipeline-transform"
import {
  clipWindow,
  computeClipWindow,
  evaluateAABBCull,
  isOutsideClipWindow,
  isolatesSubtree,
  traversalFacts,
} from "./pipeline-damage"


// ── Traversal Result ────────────────────────────────────────────────────────

export type TraversalResult = {
  success: boolean
  layerBuckets: LayerOpBucket[]
  hasAnyTransforms: boolean
  error?: unknown
  /**
   * True when the traversal met a node floating relative to another element by
   * id. Such a traversal cannot be reused by retained scroll frames.
   */
  elementAttach?: boolean
}

/**
 * Contract between the frame coordinator and `traverseFrame` for retained
 * scroll-container bookkeeping (see "Retained scroll-container children").
 *
 * - `epoch`: identifies one generation of layout / props / structure. The
 *   coordinator changes it whenever any input of the traversal may have
 *   changed for a reason other than scrolling.
 * - `seq`: strictly increasing per traversal; retained data is only trusted if
 *   it was produced by the immediately preceding traversal.
 * - `reuse`: the previous traversal ran in this same `epoch` and completed.
 * - `layoutChanged`: only meaningful with `reuse`. The Flexily layout was
 *   recomputed since that traversal, and nothing else (structure, props, theme,
 *   viewport) changed; retained culled children are revalidated against
 *   Flexily instead of trusted (see "Retained children under a layout change").
 */
export type TraversalRetention = { epoch: number; seq: number; reuse: boolean; layoutChanged?: boolean }

// ── Module Constants & Singletons ──────────────────────────────────────────

const AUTO_LAYER_MIN_AREA = 64 * 64

const effectPool: EffectConfig[] = []
let effectPoolIdx = 0
let autoLayerCount = 0

// ── Preallocated Static Undo Journal ────────────────────────────────────────

let _journalCapacity = 256
let _journalNodes: (TGENode | null)[] = new Array(_journalCapacity).fill(null)
let _journalData: Float64Array = new Float64Array(_journalCapacity * 4)
let _journalCount = 0

function recordLayoutChange(
  node: TGENode,
  prevX: number,
  prevY: number,
  prevWidth: number,
  prevHeight: number,
): void {
  if (_journalCount >= _journalCapacity) {
    _journalCapacity *= 2
    const nextNodes: (TGENode | null)[] = new Array(_journalCapacity).fill(null)
    for (let i = 0; i < _journalCount; i++) nextNodes[i] = _journalNodes[i]
    _journalNodes = nextNodes

    const nextData = new Float64Array(_journalCapacity * 4)
    nextData.set(_journalData)
    _journalData = nextData
  }
  _journalNodes[_journalCount] = node
  const offset = _journalCount * 4
  _journalData[offset] = prevX
  _journalData[offset + 1] = prevY
  _journalData[offset + 2] = prevWidth
  _journalData[offset + 3] = prevHeight
  _journalCount++
}

function restoreJournal(): void {
  for (let i = 0; i < _journalCount; i++) {
    const node = _journalNodes[i]
    if (node) {
      const offset = i * 4
      node.layout.x = _journalData[offset]
      node.layout.y = _journalData[offset + 1]
      node.layout.width = _journalData[offset + 2]
      node.layout.height = _journalData[offset + 3]
      _journalNodes[i] = null
    }
  }
  _journalCount = 0
}

function clearJournal(): void {
  for (let i = 0; i < _journalCount; i++) {
    _journalNodes[i] = null
  }
  _journalCount = 0
}

// ── Preallocated Scroll Extents Stack ────────────────────────────────────────

const MAX_SCROLL_DEPTH = 32
const _extentMaxRight = new Float64Array(MAX_SCROLL_DEPTH)
const _extentMaxBottom = new Float64Array(MAX_SCROLL_DEPTH)
const _extentContainerAbsX = new Float64Array(MAX_SCROLL_DEPTH)
const _extentContainerAbsY = new Float64Array(MAX_SCROLL_DEPTH)
let _extentDepth = 0

function recordCulledSubtreeExtents(node: TGENode, parentAbsX: number, parentAbsY: number): void {
  if (_extentDepth === 0) return
  const d = _extentDepth - 1
  for (let i = 0; i < node.children.length; i++) {
    const child = node.children[i]
    if (child.props.scrollX || child.props.scrollY) continue
    const flex = child._flexNode
    const cLeft = flex ? flex.getComputedLeft() : 0
    const cTop = flex ? flex.getComputedTop() : 0
    const cW = flex ? flex.getComputedWidth() : child.layout.width
    const cH = flex ? flex.getComputedHeight() : child.layout.height
    const cAbsX = parentAbsX + (Number.isFinite(cLeft) ? cLeft : 0)
    const cAbsY = parentAbsY + (Number.isFinite(cTop) ? cTop : 0)
    const relRight = (cAbsX - _extentContainerAbsX[d]) + (Number.isFinite(cW) ? cW : 0)
    const relBottom = (cAbsY - _extentContainerAbsY[d]) + (Number.isFinite(cH) ? cH : 0)
    if (relRight > _extentMaxRight[d]) _extentMaxRight[d] = relRight
    if (relBottom > _extentMaxBottom[d]) _extentMaxBottom[d] = relBottom
    if (child.children.length > 0) {
      recordCulledSubtreeExtents(child, cAbsX, cAbsY)
    }
  }
}

// ── Retained scroll-container children ─────────────────────────────────────
//
// A scroll frame changes nothing about layout: every node keeps the same
// content-space rect and only the scroll offset moves. The traversal still has
// to re-emit the visible rows, but the (typically thousands of) rows outside the
// viewport used to be walked, re-registered and re-measured on every frame just
// to be culled again.
//
// While the retention epoch is unchanged (no layout, structure, prop, theme,
// viewport or interactive-state change since the traversal that recorded it),
// a direct child of a scroll container that was culled and fully registered by
// that traversal can only change status by crossing the visible window. For
// those children we keep, per container: the content-space rect, and the
// extents contribution the culled visit produced. A later frame recomputes the
// cull from those numbers with the SAME predicate as `evaluateAABBCull`; a
// still-culled child is accounted for in O(1) (counters and extents) without
// touching the node, its subtree, or `nodeRefById` (which the coordinator keeps
// across such frames). Anything else is visited exactly as before.
//
// Retained children under a layout change. A frame whose only news is a layout
// change (`TraversalRetention.layoutChanged`: no structure, prop, theme or
// viewport change, the coordinator keeps the epoch) used to start a new epoch
// and walk all N children again. Now each retained culled child is revalidated
// against Flexily, which stamps every node it recomputes with the id of the
// layout pass (`Node.getCalcGen`). The invariant relied on: a node whose stamp
// is unchanged since it was recorded was not recomputed, so its subtree is
// byte-for-byte what the recorded visit saw, relative to the node, and only
// the node's own placement can differ (a rigid shift by a sibling that grew
// or shrank). The recorded rect and extents contribution are then exact up to
// that translation, which is applied only when it is an integer (see the
// conditions in `visitChildren`). The container origin must also be the one the
// record was made against, because extents are stored relative to it. Anything
// else, including a child Flexily recomputed, takes the full visit.

const CHILD_PLAIN = 0
const CHILD_CULLED = 1

type ScrollRetention = {
  epoch: number
  seq: number
  layerKey: string
  sorted: TGENode[]
  state: Uint8Array
  left: Float64Array
  top: Float64Array
  width: Float64Array
  height: Float64Array
  extRight: Float64Array
  extBottom: Float64Array
  /** Flexily pass id that last recomputed each child when it was recorded. */
  gen: Float64Array
  /** Container absolute origin the offsets above were recorded against. */
  contAbsX: number
  contAbsY: number
}

const _retained = new WeakMap<TGENode, ScrollRetention>()
let _retention: TraversalRetention | null = null
let _layoutAware = false
let _acquiredReusable = false
/** Id of the node whose visit ended in an AABB cull (0 = none since reset). */
let _culledNodeId = 0

/** Counters for the current traversal; exposed for tests and profiling. */
export const retentionStats = { skippedChildren: 0, shiftedChildren: 0 }

/**
 * True when `node` is a direct child that the retained bookkeeping of its scroll
 * container currently treats as culled-and-registered. A prop change on such a
 * node (transform, scroll flags, ...) can change whether it is culled, so the
 * coordinator must not trust the retained state after one. Changes to any other
 * node cannot: ancestors are evaluated live every frame, visited nodes are
 * revisited, and a culled child's descendants are never examined.
 */
export function isRetainedCulledChild(node: TGENode): boolean {
  const parent = node.parent
  if (!parent) return false
  const rec = _retained.get(parent)
  if (rec === undefined) return false
  const sorted = rec.sorted
  let index = sorted === parent.children ? node._siblingIndex : -1
  if (sorted[index] !== node) index = sorted.indexOf(node)
  return index >= 0 && rec.state[index] === CHILD_CULLED
}

// Batched accounting of skipped children. Module-level on purpose: a visit
// always flushes before it descends, so nested containers never see (or
// clobber) a pending batch of their parent.
let _skipped = 0
let _skippedRight = 0
let _skippedBottom = 0

function flushSkipped(d: number, ctx: PipelineContext, state: WalkTreeState): void {
  ctx.dfsIndex += _skipped
  if (state.nodeCount) state.nodeCount.value += _skipped
  if (state.culledCount) state.culledCount.value += _skipped
  if (_skippedRight > _extentMaxRight[d]) _extentMaxRight[d] = _skippedRight
  if (_skippedBottom > _extentMaxBottom[d]) _extentMaxBottom[d] = _skippedBottom
  retentionStats.skippedChildren += _skipped
  _skipped = 0
  _skippedRight = 0
  _skippedBottom = 0
}

function acquireRetention(container: TGENode, layerKey: string): ScrollRetention | null {
  const token = _retention
  if (token === null) return null
  const prev = _retained.get(container)
  if (
    prev !== undefined &&
    token.reuse &&
    prev.epoch === token.epoch &&
    prev.seq === token.seq - 1 &&
    prev.layerKey === layerKey &&
    prev.sorted.length === container.children.length
  ) {
    prev.seq = token.seq
    _acquiredReusable = true
    return prev
  }
  const sorted = sortChildrenByStackingOrder(container.children)
  const n = sorted.length
  let rec = prev
  if (rec === undefined || rec.state.length !== n) {
    rec = {
      epoch: token.epoch,
      seq: token.seq,
      layerKey,
      sorted,
      state: new Uint8Array(n),
      left: new Float64Array(n),
      top: new Float64Array(n),
      width: new Float64Array(n),
      height: new Float64Array(n),
      extRight: new Float64Array(n),
      extBottom: new Float64Array(n),
      gen: new Float64Array(n),
      contAbsX: NaN,
      contAbsY: NaN,
    }
    _retained.set(container, rec)
  } else {
    rec.state.fill(CHILD_PLAIN)
  }
  rec.epoch = token.epoch
  rec.seq = token.seq
  rec.layerKey = layerKey
  rec.sorted = sorted
  _acquiredReusable = false
  return rec
}

function claimEffect(): EffectConfig {
  const effect = effectPool[effectPoolIdx] ?? { color: 0 }
  effectPool[effectPoolIdx++] = effect
  effect.renderObjectId = undefined
  effect.color = 0
  effect.shadow = undefined
  effect.glow = undefined
  effect.gradient = undefined
  for (const f of BACKDROP_FIELDS) effect[f] = undefined
  effect.opacity = undefined
  effect.cornerRadii = undefined
  if (effect.transform?.length === 9) {
    effect._transformBuf = effect.transform
  }
  effect.transform = undefined
  effect.transformInverse = undefined
  effect.transformBounds = undefined
  effect.filter = undefined
  effect._node = undefined
  effect._stateHash = undefined
  return effect
}

// ── Geometric & Traversal Helpers ───────────────────────────────────────────

export const pointOnRect = (point: number, w: number, h: number): { x: number; y: number } => {
  const col = Math.max(0, Math.min(2, Math.floor(point / 3)))
  const row = Math.max(0, Math.min(2, point % 3))
  return { x: w * (col / 2), y: h * (row / 2) }
}

function findElementTarget(targetKey: string, state: WalkTreeState): TGENode | undefined {
  const targetId = hashString(targetKey)
  const byId = state.nodeRefById.get(targetId)
  if (byId) return byId
  for (const node of state.nodeRefById.values()) {
    if ((node.props as Record<string, unknown>).id === targetKey) return node
  }
  return undefined
}

function hasPromotableArea(node: TGENode): boolean {
  return node.layout.width * node.layout.height >= AUTO_LAYER_MIN_AREA
}

function maxInteractiveBorder(props: TGEProps): number {
  return Math.max(
    props.focusStyle?.borderWidth ?? 0,
    props.hoverStyle?.borderWidth ?? 0,
    props.activeStyle?.borderWidth ?? 0,
  )
}

export function sortChildrenByStackingOrder(children: TGENode[]): TGENode[] {
  let hasFloating = false
  for (let i = 0; i < children.length; i++) {
    if (children[i].props.floating) {
      hasFloating = true
      break
    }
  }
  if (!hasFloating) return children
  return [...children].sort((a, b) => {
    const za = a.props.floating ? (a.props.zIndex ?? 0) : 0
    const zb = b.props.floating ? (b.props.zIndex ?? 0) : 0
    const z = za - zb
    if (z !== 0) return z
    return (a._siblingIndex ?? 0) - (b._siblingIndex ?? 0)
  })
}

// ── Core Pre-Order DFS Node Visitor ─────────────────────────────────────────

export function visitNode(
  node: TGENode,
  parentAbsX: number,
  parentAbsY: number,
  parentAbsForward: Matrix3 | null,
  parentDepth: number,
  parentScrollContainerId: number,
  insideScroll: boolean,
  insideTransform: boolean,
  insideIsolation: boolean,
  currentLayerKey: string,
  ctx: PipelineContext,
  state: WalkTreeState,
  viewportW: number,
  viewportH: number,
  deferredRootFloats: TGENode[],
  deferredElementFloats: TGENode[],
  traversalContext: { hasAnyTransforms: boolean },
): void {
  if (typeof node._flexNode?.isGridMode === "function" && getGridLayoutError(node)) {
    throw new Error("Grid layout error on node " + node.id)
  }

  const flexNode = node._flexNode
  const compLeft = flexNode ? flexNode.getComputedLeft() : 0
  const compTop = flexNode ? flexNode.getComputedTop() : 0
  const compWidth = flexNode ? flexNode.getComputedWidth() : 0
  const compHeight = flexNode ? flexNode.getComputedHeight() : 0

  if (!Number.isFinite(compLeft) || !Number.isFinite(compTop) || !Number.isFinite(compWidth) || !Number.isFinite(compHeight)) {
    throw new Error("Non-finite layout coordinates for node " + node.id)
  }

  const props = resolveProps(node)
  let absX = parentAbsX + compLeft
  let absY = parentAbsY + compTop
  const width = compWidth
  const height = compHeight

  if (props.floating) {
    const f = props.floating
    let anchorX = parentAbsX
    let anchorY = parentAbsY
    let anchorWidth = node.parent ? node.parent.layout.width : viewportW
    let anchorHeight = node.parent ? node.parent.layout.height : viewportH

    if (f === "root") {
      anchorX = 0
      anchorY = 0
      anchorWidth = viewportW
      anchorHeight = viewportH
    } else if (typeof f === "object" && f.attachTo) {
      const targetNode = findElementTarget(f.attachTo, state)
      if (targetNode && targetNode !== node) {
        anchorX = targetNode.layout.x
        anchorY = targetNode.layout.y
        anchorWidth = targetNode.layout.width
        anchorHeight = targetNode.layout.height
      }
    }

    const ape = props.floatAttach?.element ?? ATTACH_POINT.LEFT_TOP
    const app = props.floatAttach?.parent ?? ATTACH_POINT.LEFT_TOP
    const ox = props.floatOffset?.x ?? 0
    const oy = props.floatOffset?.y ?? 0

    const parentPoint = pointOnRect(app, anchorWidth, anchorHeight)
    const elementPoint = pointOnRect(ape, width, height)
    absX = anchorX + parentPoint.x - elementPoint.x + ox
    absY = anchorY + parentPoint.y - elementPoint.y + oy
  }

  const prevX = node.layout.x
  const prevY = node.layout.y
  const prevW = node.layout.width
  const prevH = node.layout.height

  if (prevX !== absX || prevY !== absY || prevW !== width || prevH !== height) {
    recordLayoutChange(node, prevX, prevY, prevW, prevH)
    node.layout.x = absX
    node.layout.y = absY
    node.layout.width = width
    node.layout.height = height
  }

  if (_extentDepth > 0) {
    const d = _extentDepth - 1
    const relRight = (absX - _extentContainerAbsX[d]) + width
    const relBottom = (absY - _extentContainerAbsY[d]) + height
    if (relRight > _extentMaxRight[d]) _extentMaxRight[d] = relRight
    if (relBottom > _extentMaxBottom[d]) _extentMaxBottom[d] = relBottom
  }

  const dfsIndex = ctx.dfsIndex++
  if (state.nodeCount) state.nodeCount.value++
  node._dfsIndex = dfsIndex
  node._depth = parentDepth
  node._scrollContainerId = parentScrollContainerId
  node._layerKey = currentLayerKey
  state.nodeRefById.set(node.id, node)

  const isScroll = !!(props.scrollX || props.scrollY)
  const hasTransformProp = props.transform !== undefined && props.transform !== null

  let pushedExtents = false
  if (isScroll) {
    if (_extentDepth < MAX_SCROLL_DEPTH) {
      _extentContainerAbsX[_extentDepth] = absX
      _extentContainerAbsY[_extentDepth] = absY
      _extentMaxRight[_extentDepth] = 0
      _extentMaxBottom[_extentDepth] = 0
      _extentDepth++
      pushedExtents = true
    }
  }

  if (
    evaluateAABBCull(
      node,
      absX,
      absY,
      width,
      height,
      parentScrollContainerId,
      insideTransform,
      hasTransformProp,
      isScroll,
      ctx,
      state,
      viewportW,
      viewportH,
    )
  ) {
    if (isScroll && _extentDepth > 0) {
      _extentDepth--
    } else if (_extentDepth > 0 && node.children.length > 0) {
      recordCulledSubtreeExtents(node, absX, absY)
    }
    _culledNodeId = node.id
    return
  }

  const parentScrollOffset =
    parentScrollContainerId !== 0
      ? ctx.scrollOffsets?.get(parentScrollContainerId)
      : undefined
  const visualX = absX + (parentScrollOffset ? parentScrollOffset.x : 0)
  const visualY = absY + (parentScrollOffset ? parentScrollOffset.y : 0)

  if (node.kind === "text") {
    state.textNodes.push(node)
  } else {
    state.boxNodes.push(node)
    if (isScroll) {
      state.scrollContainers.push(node)
      if (props.scrollSpeed && state.scrollSpeedCap) {
        state.scrollSpeedCap.value = props.scrollSpeed
      }
      const sid = props.scrollId ?? `tge-scroll-${node.id}`
      const handle = createScrollHandle(sid)
      const ox = props.scrollX ? handle.scrollX : 0
      const oy = props.scrollY ? handle.scrollY : 0
      const totalX = (parentScrollOffset?.x ?? 0) + ox
      const totalY = (parentScrollOffset?.y ?? 0) + oy
      ctx.scrollOffsets?.set(node.id, { x: totalX, y: totalY })
    }
  }

  if (node.kind === "img") {
    const extra = ensureImageExtra(node)
    if (extra.state === "idle" && props.src) {
      decodeImageForNode(node)
    }
    const imgBuf = extra.buffer
    const isGridItem = node.parent?.props.layout === "grid"
    if (imgBuf && !node._widthSizing && !isGridItem && node._flexNode) {
      node._flexNode.setWidth(imgBuf.width)
    }
    if (imgBuf && !node._heightSizing && !isGridItem && node._flexNode) {
      node._flexNode.setHeight(imgBuf.height)
    }
  }

  if (node.kind === "canvas" && props.onDraw) {
    const extra = ensureCanvasExtra(node)
    const viewportKey = props.viewport ? (props.viewport.x + "," + props.viewport.y + "," + props.viewport.zoom) : "default"
    const drawCacheKey = props.drawCacheKey === undefined ? null : (props.drawCacheKey + ":" + viewportKey)
    const canReuseCommands =
      drawCacheKey !== null &&
      extra.drawCacheKey === drawCacheKey &&
      extra.displayListCommands !== null &&
      extra.displayListHash !== null

    let commands = extra.displayListCommands
    if (!canReuseCommands) {
      const canvasCtx = new CanvasContext(props.viewport)
      props.onDraw(canvasCtx)
      commands = canvasCtx._commands
      const serializedBytes = serializeCanvasDisplayList(commands)
      extra.drawCacheKey = drawCacheKey
      extra.displayListCommands = commands
      extra.displayListHash = hashCanvasDisplayList(serializedBytes)
    }
  }

  const { nodeAbsForward } = applyNodeTransform(
    node,
    props,
    absX,
    absY,
    width,
    height,
    parentAbsForward,
    traversalContext,
    state,
  )

  const hasSubtreeTransform = !!(props.transform && node.children.length > 0)
  const transformedInsideScroll = insideScroll && hasSubtreeTransform
  const insideTransformedScrollSubtree = insideScroll && insideTransform
  const isInteractionLayer = shouldPromoteInteractionLayer(node)
  const hasBackdrop = hasBackdropEffect(props)

  let shouldBoundary = false
  if (transformedInsideScroll || insideTransformedScrollSubtree) {
    if (node._compositor) node._compositor.autoLayer = false
  } else if (!insideIsolation && shouldPromoteToLayer(node)) {
    if (node._compositor) node._compositor.autoLayer = false
    shouldBoundary = true
  } else if (!insideIsolation && !insideScroll && (isInteractionLayer || hasSubtreeTransform)) {
    if (node._compositor) node._compositor.autoLayer = false
    shouldBoundary = true
  } else if (node._compositor?.autoLayer === true) {
    if (node._compositor.unstableFrames >= 3) {
      node._compositor.autoLayer = false
      node._compositor.stableFrames = 0
      node._compositor.unstableFrames = 0
    } else {
      shouldBoundary = true
    }
  } else if (!insideIsolation && !insideScroll && !hasBackdrop && (node._compositor?.stableFrames ?? 0) >= 3 && hasPromotableArea(node) && autoLayerCount < AUTO_LAYER_BUDGET) {
    ensureCompositorExtra(node).autoLayer = true
    autoLayerCount++
    shouldBoundary = true
  }

  const shouldPushLayer = shouldBoundary || (isScroll && !insideIsolation)

  let activeLayerKey = currentLayerKey
  if (shouldPushLayer) {
    activeLayerKey = "layer:" + node.id
    pushLayer(ctx, activeLayerKey, node.id)
    state.layerBoundaries.push({
      path: "",
      nodeId: node.id,
      z: state.layerBoundaries.length,
      isScroll,
      hasBg: props.backgroundColor !== undefined,
      insideScroll,
      hasSubtreeTransform,
    })
  }
  node._layerKey = activeLayerKey

  if (node.kind === "text") {
    const content = node.text || collectText(node)
    if (!content) {
      if (shouldPushLayer) popLayer(ctx)
      return
    }

    const parentProps = node.parent ? resolveProps(node.parent) : undefined
    const whiteSpace = props.whiteSpace ?? parentProps?.whiteSpace
    const wordBreak = props.wordBreak ?? parentProps?.wordBreak
    const renderContent = normalizeTextForLayout(content, whiteSpace)
    const rawColor = props.color ?? parentProps?.color
    const color = (rawColor !== undefined ? parseColor(rawColor) : 0xe0e0e0ff) >>> 0
    const fontSize = props.fontSize ?? parentProps?.fontSize ?? 14
    const fontId = props.fontId ?? parentProps?.fontId ?? 0
    const fontFamily = (props.fontFamily ?? parentProps?.fontFamily) as string | undefined
    const fontWeight = (props.fontWeight ?? parentProps?.fontWeight) as number | undefined
    const fontStyle = (props.fontStyle ?? parentProps?.fontStyle) as string | undefined
    const lineHeight = resolveLineHeightPx(fontSize, props.lineHeight ?? parentProps?.lineHeight)
    const maxWidth = Math.max(Math.round(width), 1)
    const textHeight = Math.round(height) > 0 ? Math.round(height) : lineHeight

    const textOp: TextRenderOp = {
      kind: "text",
      renderObjectId: null,
      type: CMD.TEXT,
      x: visualX,
      y: visualY,
      width,
      height,
      color,
      cornerRadius: 0,
      extra1: fontSize,
      extra2: fontId,
      text: renderContent,
      fontId,
      fontSize,
      lineHeight,
      maxWidth,
      textHeight,
      nodeId: node.id,
      fontFamily,
      fontWeight,
      fontStyle,
      whiteSpace,
      wordBreak,
      clipBounds: getCurrentClipBounds(ctx),
    }
    attachClipStackToOp(textOp, ctx)
    emitOp(ctx, textOp)
    if (shouldPushLayer) popLayer(ctx)
    return
  }

  if (node.kind === "img") {
    state.rectNodes.push(node)
    state.rectNodeById.set(node.id, node)
    const extra = ensureImageExtra(node)
    const imgBuf = extra.buffer
    const placeholderColor = typeof props.backgroundColor === "number"
      ? (props.backgroundColor >>> 0)
      : (typeof props.backgroundColor === "string" ? (parseColor(props.backgroundColor) >>> 0) : 0x00000001)
    const radius = props.cornerRadius ?? props.borderRadius ?? 0
    const imageConfig: ImagePaintConfig = {
      renderObjectId: node.id,
      color: placeholderColor,
      cornerRadius: radius,
      imageBuffer: imgBuf ?? null,
      nativeImageHandle: extra.nativeHandle,
      objectFit: props.objectFit ?? "contain",
    }

    let effectConfig: EffectConfig | null = null
    const hasBackdrop = hasBackdropEffect(props)
    const hasTransform = props.transform !== undefined && props.transform !== null
    if (props.shadow || props.glow || props.gradient || hasBackdrop || props.cornerRadii || props.opacity !== undefined || hasTransform || props.filter) {
      effectConfig = claimEffect()
      effectConfig.renderObjectId = node.id
      effectConfig.color = placeholderColor
      effectConfig._node = node

      if (props.shadow) {
        effectConfig.shadow = props.shadow as typeof effectConfig.shadow
      }
      if (props.glow) {
        effectConfig.glow = {
          radius: props.glow.radius,
          color: typeof props.glow.color === "number" ? props.glow.color : parseColor(props.glow.color),
          intensity: props.glow.intensity ?? 80,
        }
      }
      if (props.gradient) {
        const g = props.gradient
        if (g.type === "linear") {
          effectConfig.gradient = {
            type: "linear",
            from: typeof g.from === "number" ? g.from : parseColor(g.from),
            to: typeof g.to === "number" ? g.to : parseColor(g.to),
            angle: g.angle ?? 90,
          }
        } else {
          effectConfig.gradient = {
            type: "radial",
            from: typeof g.from === "number" ? g.from : parseColor(g.from),
            to: typeof g.to === "number" ? g.to : parseColor(g.to),
          }
        }
      }
      for (const f of BACKDROP_FIELDS) {
        if (props[f] !== undefined) effectConfig[f] = props[f]
      }
      if (props.opacity !== undefined) effectConfig.opacity = props.opacity
      if (props.cornerRadii) effectConfig.cornerRadii = props.cornerRadii
      if (props.filter) effectConfig.filter = props.filter

      if (node._transforms) {
        effectConfig.transform = node._transforms.local ?? undefined
        effectConfig.transformInverse = node._transforms.localInverse ?? undefined
      }
    }

    const rectOp: RectangleRenderOp = {
      kind: "rectangle",
      renderObjectId: node.id,
      type: CMD.RECTANGLE,
      x: visualX,
      y: visualY,
      width,
      height,
      color: placeholderColor,
      cornerRadius: radius,
      radius,
      extra1: 0,
      extra2: 0,
      nodeId: node.id,
      image: imageConfig,
      canvas: null,
      effect: effectConfig,
      clipBounds: getCurrentClipBounds(ctx),
    }

    const imageOp: ImageRenderOp = {
      kind: "image",
      renderObjectId: node.id,
      type: CMD.RECTANGLE,
      x: visualX,
      y: visualY,
      width,
      height,
      color: placeholderColor,
      cornerRadius: radius,
      extra1: 0,
      extra2: 0,
      nodeId: node.id,
      textureId: extra.nativeHandle ?? 0,
      rect: rectOp,
      image: imageConfig,
      clipBounds: getCurrentClipBounds(ctx),
    }
    attachClipStackToOp(imageOp, ctx)
    emitOp(ctx, imageOp)
    if (shouldPushLayer) popLayer(ctx)
    return
  }

  if (node.kind === "canvas") {
    state.rectNodes.push(node)
    state.rectNodeById.set(node.id, node)
    const extra = ensureCanvasExtra(node)
    const placeholderColor = (((node.id & 0x00ffffff) << 8) | 0x02) >>> 0
    let canvasConfig: CanvasPaintConfig | null = null
    if (props.onDraw) {
      canvasConfig = {
        renderObjectId: node.id,
        color: placeholderColor,
        onDraw: props.onDraw,
        displayListCommands: extra.displayListCommands ?? undefined,
        viewport: props.viewport,
        displayListHash: extra.displayListHash,
      }
    }

    const rectOp: RectangleRenderOp = {
      kind: "rectangle",
      renderObjectId: node.id,
      type: CMD.RECTANGLE,
      x: visualX,
      y: visualY,
      width,
      height,
      color: placeholderColor,
      cornerRadius: 0,
      radius: 0,
      extra1: 0,
      extra2: 0,
      nodeId: node.id,
      image: null,
      canvas: canvasConfig,
      effect: null,
      clipBounds: getCurrentClipBounds(ctx),
    }

    if (canvasConfig) {
      const canvasOp: CanvasRenderOp = {
        kind: "canvas",
        renderObjectId: node.id,
        type: CMD.RECTANGLE,
        x: visualX,
        y: visualY,
        width,
        height,
        color: placeholderColor,
        cornerRadius: 0,
        extra1: 0,
        extra2: 0,
        nodeId: node.id,
        rect: rectOp,
        canvas: canvasConfig,
        clipBounds: getCurrentClipBounds(ctx),
      }
      attachClipStackToOp(canvasOp, ctx)
      emitOp(ctx, canvasOp)
    } else {
      attachClipStackToOp(rectOp, ctx)
      emitOp(ctx, rectOp)
    }
    if (shouldPushLayer) popLayer(ctx)
    return
  }

  const hasBackdropFilter = hasBackdropEffect(props)
  const hasTransform = props.transform !== undefined && props.transform !== null
  const hasSelfFilter = props.filter !== undefined
  const hasVisualBorderWidth = Math.max(
    props.borderWidth ?? 0,
    props.borderLeft ?? 0,
    props.borderRight ?? 0,
    props.borderTop ?? 0,
    props.borderBottom ?? 0,
  ) > 0
  const needsBorderGeometry = hasVisualBorderWidth && (props.cornerRadius !== undefined || props.cornerRadii !== undefined)
  const needsRect = props.backgroundColor !== undefined || props.gradient !== undefined || hasBackdropFilter || props.opacity !== undefined || isInteractiveNode(props) || hasTransform || hasSelfFilter || needsBorderGeometry || isScroll

  let effectConfig: EffectConfig | null = null

  if (needsRect) {
    state.rectNodes.push(node)
    state.rectNodeById.set(node.id, node)

    const bgColor = props.backgroundColor !== undefined ? (parseColor(props.backgroundColor) >>> 0) : (isScroll ? 0 : 0x00000001)
    const radius = props.cornerRadius ?? props.borderRadius ?? 0

    if (props.shadow || props.glow || props.gradient || hasBackdropFilter || props.cornerRadii || props.opacity !== undefined || hasTransform || props.filter) {
      effectConfig = claimEffect()
      effectConfig.renderObjectId = node.id
      effectConfig.color = bgColor
      effectConfig._node = node

      if (props.shadow) {
        effectConfig.shadow = props.shadow as typeof effectConfig.shadow
      }
      if (props.glow) {
        effectConfig.glow = {
          radius: props.glow.radius,
          color: typeof props.glow.color === "number" ? props.glow.color : parseColor(props.glow.color),
          intensity: props.glow.intensity ?? 80,
        }
      }
      if (props.gradient) {
        const g = props.gradient
        if (g.type === "linear") {
          effectConfig.gradient = {
            type: "linear",
            from: typeof g.from === "number" ? g.from : parseColor(g.from),
            to: typeof g.to === "number" ? g.to : parseColor(g.to),
            angle: g.angle ?? 90,
          }
        } else {
          effectConfig.gradient = {
            type: "radial",
            from: typeof g.from === "number" ? g.from : parseColor(g.from),
            to: typeof g.to === "number" ? g.to : parseColor(g.to),
          }
        }
      }
      for (const f of BACKDROP_FIELDS) {
        if (props[f] !== undefined) effectConfig[f] = props[f]
      }
      if (props.opacity !== undefined) effectConfig.opacity = props.opacity
      if (props.cornerRadii) effectConfig.cornerRadii = props.cornerRadii
      if (props.filter) effectConfig.filter = props.filter

      if (node._transforms) {
        effectConfig.transform = node._transforms.local ?? undefined
        effectConfig.transformInverse = node._transforms.localInverse ?? undefined
      }
    }

    const rectOp: RectangleRenderOp = {
      kind: "rectangle",
      renderObjectId: node.id,
      type: CMD.RECTANGLE,
      x: visualX,
      y: visualY,
      width,
      height,
      color: bgColor,
      cornerRadius: radius,
      radius,
      extra1: 0,
      extra2: 0,
      nodeId: node.id,
      image: null,
      canvas: null,
      effect: effectConfig,
      clipBounds: getCurrentClipBounds(ctx),
    }

    if (effectConfig) {
      const backdrop = createBackdropMetadata(effectConfig, visualX, visualY, width, height, radius, getCurrentClipBounds(ctx), ctx.clip.stack)
      const transformStateId = backdrop?.transformStateId ?? getTransformStateId(effectConfig)
      const clipStateId = backdrop?.clipStateId ?? createClipStateId(ctx.clip.stack)
      const effectStateId = backdrop?.effectStateId ?? getEffectStateId(effectConfig, radius)

      const effectOp: EffectRenderOp = {
        kind: "effect",
        renderObjectId: node.id,
        type: CMD.RECTANGLE,
        x: visualX,
        y: visualY,
        width,
        height,
        color: bgColor,
        cornerRadius: radius,
        extra1: 0,
        extra2: 0,
        nodeId: node.id,
        rect: rectOp,
        effect: effectConfig,
        backdrop,
        transformStateId,
        clipStateId,
        effectStateId,
        clipBounds: getCurrentClipBounds(ctx),
      }
      attachClipStackToOp(effectOp, ctx)
      emitOp(ctx, effectOp)
    } else if (bgColor !== 0 || radius !== 0 || isScroll) {
      attachClipStackToOp(rectOp, ctx)
      emitOp(ctx, rectOp)
    }
  }

  if (isScroll) {
    pushScrollClip(ctx, absX, absY, width, height, node.id, parentScrollOffset)
  }

  const childScrollContainerId = isScroll ? node.id : parentScrollContainerId
  const childInsideScroll = insideScroll || isScroll
  const childInsideTransform = insideTransform || hasTransformProp
  const childInsideIsolation = insideIsolation || isolatesSubtree(node, props)

  const rec = isScroll && pushedExtents ? acquireRetention(node, activeLayerKey) : null
  visitChildren(
    rec !== null ? rec.sorted : sortChildrenByStackingOrder(node.children),
    rec,
    rec !== null && _acquiredReusable,
    absX,
    absY,
    nodeAbsForward,
    parentDepth + 1,
    childScrollContainerId,
    childInsideScroll,
    childInsideTransform,
    childInsideIsolation,
    activeLayerKey,
    ctx,
    state,
    viewportW,
    viewportH,
    deferredRootFloats,
    deferredElementFloats,
    traversalContext,
  )

  if (isScroll) {
    popScrollClip(ctx)
    if (_extentDepth > 0) {
      _extentDepth--
      const extRight = _extentMaxRight[_extentDepth]
      const extBottom = _extentMaxBottom[_extentDepth]
      const contentWidth = Math.max(extRight, width)
      const contentHeight = Math.max(extBottom, height)
      const sid = props.scrollId ?? `tge-scroll-${node.id}`
      updateScrollContainerGeometry(sid, width, height, contentWidth, contentHeight)
    }
  }

  const paintBorderWidth = props.borderWidth ?? 0
  const left = props.borderLeft ?? paintBorderWidth
  const right = props.borderRight ?? paintBorderWidth
  const top = props.borderTop ?? paintBorderWidth
  const bottom = props.borderBottom ?? paintBorderWidth
  const borderColor = props.borderColor !== undefined ? (parseColor(props.borderColor) >>> 0) : 0
  const hasVisualBorder = (borderColor & 0xff) > 0 && Math.max(left, right, top, bottom) > 0
  const interactiveBorder = maxInteractiveBorder(props)
  const hasBorder = hasVisualBorder || interactiveBorder > 0

  if (hasBorder) {
    const maxBorderWidth = Math.max(left, right, top, bottom, interactiveBorder)
    const uniform = left === right && right === top && top === bottom
    const radius = props.cornerRadius ?? props.borderRadius ?? 0
    const borderOp: BorderRenderOp = {
      kind: "border",
      renderObjectId: null,
      type: CMD.BORDER,
      x: visualX,
      y: visualY,
      width,
      height,
      color: hasVisualBorder ? borderColor : 0,
      cornerRadius: radius,
      radius,
      extra1: maxBorderWidth,
      extra2: 0,
      nodeId: node.id,
      borderWidth: maxBorderWidth,
      cornerRadii: effectConfig?.cornerRadii ?? null,
      borderWidths: (!uniform && hasVisualBorder) ? { left, right, top, bottom } : null,
      clipBounds: getCurrentClipBounds(ctx),
    }
    attachClipStackToOp(borderOp, ctx)
    emitOp(ctx, borderOp)
  }

  if (shouldPushLayer) {
    popLayer(ctx)
  }
}

/**
 * Visit the children of one node in stacking order. For a scroll container
 * with retained bookkeeping (`rec`), culled children whose status is provably
 * unchanged are accounted for without being visited (see "Retained
 * scroll-container children"); every other child is visited normally and, when
 * recording, its outcome is stored for the next frame.
 */
function visitChildren(
  sortedChildren: TGENode[],
  rec: ScrollRetention | null,
  reusable: boolean,
  parentAbsX: number,
  parentAbsY: number,
  parentAbsForward: Matrix3 | null,
  childDepth: number,
  scrollContainerId: number,
  insideScroll: boolean,
  insideTransform: boolean,
  insideIsolation: boolean,
  layerKey: string,
  ctx: PipelineContext,
  state: WalkTreeState,
  viewportW: number,
  viewportH: number,
  deferredRootFloats: TGENode[],
  deferredElementFloats: TGENode[],
  traversalContext: { hasAnyTransforms: boolean },
): void {
  // Extents slot of this scroll container (valid only when `rec !== null`).
  const d = _extentDepth - 1
  let scanCulled = false
  let offX = 0
  let offY = 0
  let clipLeft = 0
  let clipTop = 0
  let clipRight = 0
  let clipBottom = 0
  if (rec !== null && reusable && state.cullingEnabled && !insideTransform && scrollContainerId !== 0) {
    const offset = ctx.scrollOffsets?.get(scrollContainerId)
    offX = offset ? offset.x : 0
    offY = offset ? offset.y : 0
    computeClipWindow(ctx, state, viewportW, viewportH)
    clipLeft = clipWindow.left
    clipTop = clipWindow.top
    clipRight = clipWindow.right
    clipBottom = clipWindow.bottom
    scanCulled = true
  }
  // Under a layout change the recorded rects are only trusted for children
  // Flexily did not recompute, and only against an unchanged container origin.
  const layoutAware = scanCulled && _layoutAware
  if (layoutAware && (rec!.contAbsX !== _extentContainerAbsX[d] || rec!.contAbsY !== _extentContainerAbsY[d])) scanCulled = false
  if (rec !== null) {
    rec.contAbsX = _extentContainerAbsX[d]
    rec.contAbsY = _extentContainerAbsY[d]
  }
  const gens = rec !== null ? rec.gen : null
  const kinds = rec !== null ? rec.state : null
  const lefts = rec !== null ? rec.left : null
  const tops = rec !== null ? rec.top : null
  const widths = rec !== null ? rec.width : null
  const heights = rec !== null ? rec.height : null
  const extRights = rec !== null ? rec.extRight : null
  const extBottoms = rec !== null ? rec.extBottom : null

  // Skipped children are accounted for in batches (see flushSkipped).

  for (let i = 0; i < sortedChildren.length; i++) {
    // Retained, still-culled children are handled before the node is even
    // dereferenced: a child recorded as culled was plain (not floating), so the
    // floating checks below cannot apply to it, and the scan stays on the typed
    // arrays instead of chasing one node and props object per row. The effects
    // are those of the culled visit minus its idempotent re-registration: dfs
    // slot, node / culled counters, extents contribution.
    if (scanCulled && kinds![i] === CHILD_CULLED) {
      const left = lefts![i]
      const top = tops![i]
      let skip = false
      if (!layoutAware) {
        skip = isOutsideClipWindow(left + offX, top + offY, widths![i], heights![i], clipLeft, clipTop, clipRight, clipBottom)
      } else {
        // Layout changed this frame (see "Retained children under a layout
        // change"). Skippable only if ALL hold; any miss falls through to the
        // full visit below:
        //  1. Flexily did not recompute the child in the latest pass, so its
        //     whole subtree is unchanged relative to the child.
        //  2. Its computed size is the recorded one.
        //  3. It is still outside the window at its new position, tested with
        //     the same predicate as the cull.
        //  4. If it moved, the move is an exact integer translation, so every
        //     rect derived from it (its own, and the extents contribution)
        //     moves by the same delta with no rounding difference.
        const flex = sortedChildren[i]._flexNode
        if (flex !== null && flex.getCalcGen() === gens![i] && flex.getComputedWidth() === widths![i] && flex.getComputedHeight() === heights![i]) {
          const nx = parentAbsX + flex.getComputedLeft()
          const ny = parentAbsY + flex.getComputedTop()
          const moved = nx !== left || ny !== top
          if (
            (!moved || (
              Number.isInteger(nx) && Number.isInteger(ny) && Number.isInteger(left) && Number.isInteger(top) &&
              Number.isInteger(extRights![i]) && Number.isInteger(extBottoms![i])
            )) &&
            isOutsideClipWindow(nx + offX, ny + offY, widths![i], heights![i], clipLeft, clipTop, clipRight, clipBottom)
          ) {
            skip = true
            if (moved) {
              const child = sortedChildren[i]
              const layout = child.layout
              // Journalled so a failed traversal rolls the move back.
              recordLayoutChange(child, layout.x, layout.y, layout.width, layout.height)
              extRights![i] += nx - left
              extBottoms![i] += ny - top
              layout.x = nx
              layout.y = ny
              lefts![i] = nx
              tops![i] = ny
              retentionStats.shiftedChildren++
            }
          }
        }
      }
      if (skip) {
        _skipped++
        if (extRights![i] > _skippedRight) _skippedRight = extRights![i]
        if (extBottoms![i] > _skippedBottom) _skippedBottom = extBottoms![i]
        continue
      }
    }

    const child = sortedChildren[i]
    if (child.props.floating === "root") {
      deferredRootFloats.push(child)
      continue
    }
    if (typeof child.props.floating === "object" && child.props.floating.attachTo) {
      traversalFacts.elementAttach = true
      const target = findElementTarget(child.props.floating.attachTo, state)
      if (!target) {
        deferredElementFloats.push(child)
        continue
      }
    }

    if (_skipped !== 0) flushSkipped(d, ctx, state)
    if (rec === null) {
      visitNode(
        child,
        parentAbsX,
        parentAbsY,
        parentAbsForward,
        childDepth,
        scrollContainerId,
        insideScroll,
        insideTransform,
        insideIsolation,
        layerKey,
        ctx,
        state,
        viewportW,
        viewportH,
        deferredRootFloats,
        deferredElementFloats,
        traversalContext,
      )
      continue
    }

    // Isolate this child's extents contribution so it can be retained.
    const savedRight = _extentMaxRight[d]
    const savedBottom = _extentMaxBottom[d]
    _extentMaxRight[d] = 0
    _extentMaxBottom[d] = 0
    _culledNodeId = 0
    visitNode(
      child,
      parentAbsX,
      parentAbsY,
      parentAbsForward,
      childDepth,
      scrollContainerId,
      insideScroll,
      insideTransform,
      insideIsolation,
      layerKey,
      ctx,
      state,
      viewportW,
      viewportH,
      deferredRootFloats,
      deferredElementFloats,
      traversalContext,
    )
    const childRight = _extentMaxRight[d]
    const childBottom = _extentMaxBottom[d]
    _extentMaxRight[d] = childRight > savedRight ? childRight : savedRight
    _extentMaxBottom[d] = childBottom > savedBottom ? childBottom : savedBottom

    // Only a plainly positioned child that ended in an AABB cull (hence was
    // registered as a culled subtree) may be skipped later.
    if (_culledNodeId === child.id && resolveProps(child).floating == null) {
      rec.state[i] = CHILD_CULLED
      rec.left[i] = child.layout.x
      rec.top[i] = child.layout.y
      rec.width[i] = child.layout.width
      rec.height[i] = child.layout.height
      rec.extRight[i] = childRight
      rec.extBottom[i] = childBottom
      rec.gen[i] = child._flexNode !== null ? child._flexNode.getCalcGen() : -1
    } else {
      rec.state[i] = CHILD_PLAIN
    }
  }
  if (_skipped !== 0) flushSkipped(d, ctx, state)
}

// ── Main Traversal Entry Point ──────────────────────────────────────────────

/**
 * Traverse TGENode tree after Flexily layout solution.
 *
 * Performs pre-order DFS to write back geometry, compute transforms,
 * route layers, and emit RenderGraphOps directly.
 *
 * Atomicity: On any layout calculation or traversal failure, node.layout
 * is rolled back to the pre-traversal snapshot atomically.
 */
export function traverseFrame(
  root: TGENode,
  state: WalkTreeState,
  viewportW: number,
  viewportH: number,
  scrollOffsets?: Map<number, { x: number; y: number }>,
  retention?: TraversalRetention,
): TraversalResult {
  nodeRegistryEpoch.value++
  effectPoolIdx = 0
  autoLayerCount = 0
  _journalCount = 0
  _retention = retention ?? null
  _layoutAware = retention?.layoutChanged === true
  _acquiredReusable = false
  _culledNodeId = 0
  traversalFacts.elementAttach = false
  retentionStats.skippedChildren = 0
  retentionStats.shiftedChildren = 0
  _skipped = 0
  _skippedRight = 0
  _skippedBottom = 0

  const activeScrollOffsets = scrollOffsets ?? (state as any).scrollOffsets ?? new Map<number, { x: number; y: number }>()
  const ctx = createPipelineContext(activeScrollOffsets)
  const traversalContext = { hasAnyTransforms: false }
  const deferredRootFloats: TGENode[] = []
  const deferredElementFloats: TGENode[] = []

  try {
    const rootPrevX = root.layout.x
    const rootPrevY = root.layout.y
    const rootPrevW = root.layout.width
    const rootPrevH = root.layout.height
    if (rootPrevX !== 0 || rootPrevY !== 0 || rootPrevW !== viewportW || rootPrevH !== viewportH) {
      recordLayoutChange(root, rootPrevX, rootPrevY, rootPrevW, rootPrevH)
      root.layout.x = 0
      root.layout.y = 0
      root.layout.width = viewportW
      root.layout.height = viewportH
    }
    root._dfsIndex = ctx.dfsIndex++
    if (state.nodeCount) state.nodeCount.value++
    root._depth = 0
    root._scrollContainerId = 0
    root._layerKey = "root"
    state.nodeRefById.set(root.id, root)
    state.boxNodes.push(root)

    const rootProps = resolveProps(root)
    const rootAbsForward = applyRootTransform(
      root,
      rootProps,
      viewportW,
      viewportH,
      traversalContext,
      state,
    )
    const rootHasTransform = rootAbsForward !== null

    const rootBg = rootProps.backgroundColor !== undefined ? (parseColor(rootProps.backgroundColor) >>> 0) : 0
    const rootRadius = rootProps.cornerRadius ?? rootProps.borderRadius ?? 0

    if (rootBg !== 0 || rootRadius !== 0) {
      const rootRectOp: RectangleRenderOp = {
        kind: "rectangle",
        renderObjectId: root.id,
        type: CMD.RECTANGLE,
        x: 0,
        y: 0,
        width: viewportW,
        height: viewportH,
        color: rootBg,
        cornerRadius: rootRadius,
        radius: rootRadius,
        extra1: 0,
        extra2: 0,
        nodeId: root.id,
        image: null,
        canvas: null,
        effect: null,
        clipBounds: null,
      }
      emitOp(ctx, rootRectOp)
      state.rectNodes.push(root)
      state.rectNodeById.set(root.id, root)
    }

    const rootIsScroll = !!(rootProps.scrollX || rootProps.scrollY)
    if (rootIsScroll) {
      state.scrollContainers.push(root)
      if (rootProps.scrollSpeed && state.scrollSpeedCap) {
        state.scrollSpeedCap.value = rootProps.scrollSpeed
      }
      const sid = rootProps.scrollId ?? `tge-scroll-${root.id}`
      const handle = createScrollHandle(sid)
      const ox = rootProps.scrollX ? handle.scrollX : 0
      const oy = rootProps.scrollY ? handle.scrollY : 0
      ctx.scrollOffsets?.set(root.id, { x: ox, y: oy })
      pushScrollClip(ctx, 0, 0, viewportW, viewportH, root.id)
      _extentContainerAbsX[0] = 0
      _extentContainerAbsY[0] = 0
      _extentMaxRight[0] = 0
      _extentMaxBottom[0] = 0
      _extentDepth = 1
    } else {
      _extentDepth = 0
    }

    const rootRec = rootIsScroll ? acquireRetention(root, "root") : null
    visitChildren(
      rootRec !== null ? rootRec.sorted : sortChildrenByStackingOrder(root.children),
      rootRec,
      rootRec !== null && _acquiredReusable,
      0,
      0,
      rootAbsForward,
      1,
      rootIsScroll ? root.id : 0,
      rootIsScroll,
      rootHasTransform,
      false,
      "root",
      ctx,
      state,
      viewportW,
      viewportH,
      deferredRootFloats,
      deferredElementFloats,
      traversalContext,
    )

    if (rootIsScroll) {
      popScrollClip(ctx)
      _extentDepth--
      const extRight = _extentMaxRight[0]
      const extBottom = _extentMaxBottom[0]
      const contentWidth = Math.max(extRight, viewportW)
      const contentHeight = Math.max(extBottom, viewportH)
      const sid = rootProps.scrollId ?? `tge-scroll-${root.id}`
      updateScrollContainerGeometry(sid, viewportW, viewportH, contentWidth, contentHeight)
    }

    let elemIdx = 0
    while (elemIdx < deferredElementFloats.length) {
      const elemFloat = deferredElementFloats[elemIdx++]
      const pAbsX = elemFloat.parent ? elemFloat.parent.layout.x : 0
      const pAbsY = elemFloat.parent ? elemFloat.parent.layout.y : 0
      visitNode(
        elemFloat,
        pAbsX,
        pAbsY,
        null,
        elemFloat.parent ? elemFloat.parent._depth + 1 : 1,
        elemFloat.parent ? elemFloat.parent._scrollContainerId : 0,
        false,
        false,
        false,
        "root",
        ctx,
        state,
        viewportW,
        viewportH,
        deferredRootFloats,
        deferredElementFloats,
        traversalContext,
      )
    }

    deferredRootFloats.sort((a, b) => {
      const za = a.props.zIndex ?? 0
      const zb = b.props.zIndex ?? 0
      const z = za - zb
      if (z !== 0) return z
      return (a._siblingIndex ?? 0) - (b._siblingIndex ?? 0)
    })

    let rootIdx = 0
    while (rootIdx < deferredRootFloats.length) {
      const rootFloat = deferredRootFloats[rootIdx++]
      rootFloat._flexNode?.calculateLayout(viewportW, viewportH)
      visitNode(
        rootFloat,
        0,
        0,
        null,
        1,
        0,
        false,
        false,
        false,
        "root",
        ctx,
        state,
        viewportW,
        viewportH,
        deferredRootFloats,
        deferredElementFloats,
        traversalContext,
      )
    }

    const rootBorderColor = rootProps.borderColor !== undefined ? (parseColor(rootProps.borderColor) >>> 0) : 0
    const rootBorderWidth = rootProps.borderWidth ?? 0
    if (rootBorderWidth > 0 && (rootBorderColor & 0xff) > 0) {
      const rootBorderOp: BorderRenderOp = {
        kind: "border",
        renderObjectId: null,
        type: CMD.BORDER,
        x: 0,
        y: 0,
        width: viewportW,
        height: viewportH,
        color: rootBorderColor,
        cornerRadius: rootRadius,
        radius: rootRadius,
        extra1: rootBorderWidth,
        extra2: 0,
        nodeId: root.id,
        borderWidth: rootBorderWidth,
        cornerRadii: null,
        borderWidths: null,
        clipBounds: null,
      }
      emitOp(ctx, rootBorderOp)
    }

    state.hasAnyTransforms = traversalContext.hasAnyTransforms
    if (state.layout) (state.layout as any).hasAnyTransforms = traversalContext.hasAnyTransforms

    clearJournal()
    return {
      success: true,
      layerBuckets: ctx.layer.allBuckets,
      hasAnyTransforms: traversalContext.hasAnyTransforms,
      elementAttach: traversalFacts.elementAttach,
    }
  } catch (error) {
    _extentDepth = 0
    restoreJournal()
    return {
      success: false,
      layerBuckets: [],
      hasAnyTransforms: false,
      error,
    }
  }
}
