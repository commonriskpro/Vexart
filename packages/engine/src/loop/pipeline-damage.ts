/**
 * pipeline-damage.ts — Scroll-aware AABB culling and subtree registration helpers.
 *
 * Layout-transition damage is deliberately not computed here: a layout change
 * rebuilds the ops of the affected layer, and a layer whose ops changed is
 * repainted from its own damage (see composite-schedule / paint-layer), so a
 * per-node transition rect queued during the traversal had no consumer.
 */

import { type TGENode, type TGEProps } from "../ffi/node"
import type { WalkTreeState } from "./types"
import { type PipelineContext, getCurrentClipBounds } from "./pipeline-types"

/**
 * Collects all nodes in a subtree recursively.
 */
export function collectAllNodes(node: TGENode, out: TGENode[] = []): TGENode[] {
  out.push(node)
  for (let i = 0; i < node.children.length; i++) {
    collectAllNodes(node.children[i], out)
  }
  return out
}

/**
 * Facts gathered while a traversal walks the tree (visited or culled nodes).
 * `elementAttach` records that some node floats relative to another element by
 * id: resolving such a target depends on the order in which nodes were
 * registered during THIS traversal, so a traversal that saw one can never be
 * reused by a later scroll-only frame. Reset by `traverseFrame`.
 */
export const traversalFacts = { elementAttach: false }

/**
 * Registers a culled subtree into WalkTreeState so node refs and scroll container IDs remain consistent.
 */
export function registerCulledSubtree(node: TGENode, state: WalkTreeState): void {
  state.nodeRefById.set(node.id, node)
  const floating = node.props.floating
  if (typeof floating === "object" && floating !== null && floating.attachTo) traversalFacts.elementAttach = true
  for (let i = 0; i < node.children.length; i++) {
    const child = node.children[i]
    child._scrollContainerId = node._scrollContainerId
    child._layerKey = node._layerKey
    registerCulledSubtree(child, state)
  }
}

/**
 * Checks whether a node isolates its subtree (via opacity or CSS filter).
 */
export function isolatesSubtree(node: TGENode, props: TGEProps): boolean {
  return (
    node.kind !== "text" &&
    node.children.length > 0 &&
    (props.filter !== undefined ||
      (typeof props.opacity === "number" && props.opacity < 1))
  )
}

/**
 * True when the visual rect lies fully outside the clip window (or the window
 * is empty). Single definition shared by the per-node cull and the retained
 * scroll-container scan, so both always agree.
 */
export function isOutsideClipWindow(
  visualX: number,
  visualY: number,
  width: number,
  height: number,
  clipLeft: number,
  clipTop: number,
  clipRight: number,
  clipBottom: number,
): boolean {
  return (
    clipRight <= clipLeft ||
    clipBottom <= clipTop ||
    visualX + width <= clipLeft ||
    visualX >= clipRight ||
    visualY + height <= clipTop ||
    visualY >= clipBottom
  )
}

/** Scratch result of `computeClipWindow` (single-threaded, read immediately). */
export const clipWindow = { left: 0, top: 0, right: 0, bottom: 0 }

/**
 * Visible window for culling: the active scissor clip intersected with the
 * viewport. Result is left in `clipWindow`.
 */
export function computeClipWindow(
  ctx: PipelineContext,
  state: WalkTreeState,
  viewportW: number,
  viewportH: number,
): void {
  const clipBounds = getCurrentClipBounds(ctx)
  const vpW = state.viewportWidth ?? viewportW
  const vpH = state.viewportHeight ?? viewportH
  clipWindow.left = clipBounds ? Math.max(0, clipBounds.x) : 0
  clipWindow.top = clipBounds ? Math.max(0, clipBounds.y) : 0
  clipWindow.right = clipBounds ? Math.min(vpW, clipBounds.x + clipBounds.width) : vpW
  clipWindow.bottom = clipBounds ? Math.min(vpH, clipBounds.y + clipBounds.height) : vpH
}

/**
 * Evaluates scroll-aware AABB culling against viewport and scissor clip.
 * Returns true if the node is completely culled from the current view.
 */
export function evaluateAABBCull(
  node: TGENode,
  absX: number,
  absY: number,
  width: number,
  height: number,
  parentScrollContainerId: number,
  insideTransform: boolean,
  hasTransformProp: boolean,
  isScroll: boolean,
  ctx: PipelineContext,
  state: WalkTreeState,
  viewportW: number,
  viewportH: number,
): boolean {
  if (
    !state.cullingEnabled ||
    insideTransform ||
    hasTransformProp ||
    isScroll ||
    width <= 0 ||
    height <= 0
  ) {
    return false
  }

  const scrollOffset =
    parentScrollContainerId !== 0
      ? ctx.scrollOffsets?.get(parentScrollContainerId)
      : undefined
  const visualX = absX + (scrollOffset ? scrollOffset.x : 0)
  const visualY = absY + (scrollOffset ? scrollOffset.y : 0)

  computeClipWindow(ctx, state, viewportW, viewportH)
  const clipLeft = clipWindow.left
  const clipTop = clipWindow.top
  const clipRight = clipWindow.right
  const clipBottom = clipWindow.bottom

  if (isOutsideClipWindow(visualX, visualY, width, height, clipLeft, clipTop, clipRight, clipBottom)) {
    if (state.culledCount) state.culledCount.value++
    registerCulledSubtree(node, state)
    return true
  }

  return false
}
