/**
 * layout.ts — Layout writeback + interaction state management.
 *
 * Contains standalone functions that were previously closures inside
 * `createRenderLoop`. Each function receives its dependencies as explicit
 * parameters (state bag pattern) instead of capturing them via closure.
 *
 * Extracted from loop.ts as part of Phase 3 Slice 1.3.
 * Design ref: openspec/changes/phase-3-loop-decomposition/design.md §Downstream-First
 */

import type { TGENode } from "../ffi/node"
import { createPressEvent, resolveProps } from "../ffi/node"
import { focusedId, setFocusedId, getNodeFocusId } from "../reconciler/focus"
import { buildNodeMouseEvent, getEffectivePosition, isFullyOutsideScrollViewport, isPointInsideScrollViewports } from "../reconciler/hit-test"
import { isInteractiveNode } from "./predicates"
// ── Stacking-order sorting ───────────────────────────────────────────────
function localStackingZ(node: TGENode) {
  return node.props.floating ? (node.props.zIndex ?? 0) : 0
}

type StackingContextEntry = {
  node: TGENode
  z: number
}

function getStackingContextPath(node: TGENode): StackingContextEntry[] {
  const path: StackingContextEntry[] = []
  let curr: TGENode | null = node
  while (curr) {
    if (curr.parent === null || (curr.props.floating && curr.props.zIndex !== undefined)) {
      const z = curr.props.floating ? (curr.props.zIndex ?? 0) : 0
      path.unshift({ node: curr, z })
    }
    curr = curr.parent
  }
  return path
}

function depth(node: TGENode) {
  // Use cached _depth from walkTree when available (O(1) vs O(d) parent walk)
  if (node._depth > 0) return node._depth
  let total = 0
  let current: TGENode | null = node
  while (current) {
    total++
    current = current.parent
  }
  return total
}

function compareInCommonParent(a: TGENode, b: TGENode): number {
  if (a === b) return 0

  let left = a
  let right = b
  let leftDepth = depth(left)
  let rightDepth = depth(right)

  while (leftDepth > rightDepth && left.parent) {
    left = left.parent
    leftDepth--
  }
  while (rightDepth > leftDepth && right.parent) {
    right = right.parent
    rightDepth--
  }

  if (left === right) return depth(a) - depth(b)

  while (left.parent && right.parent && left.parent !== right.parent) {
    left = left.parent
    right = right.parent
  }

  const z = localStackingZ(left) - localStackingZ(right)
  if (z !== 0) return z
  return (left._siblingIndex ?? 0) - (right._siblingIndex ?? 0)
}

export function compareStackingPaintOrder(a: TGENode, b: TGENode): number {
  if (a === b) return 0

  const pA = getStackingContextPath(a)
  const pB = getStackingContextPath(b)
  const minLen = Math.min(pA.length, pB.length)

  for (let i = 0; i < minLen; i++) {
    if (pA[i].node !== pB[i].node) {
      if (pA[i].z !== pB[i].z) return pA[i].z - pB[i].z
      return compareInCommonParent(pA[i].node, pB[i].node)
    }
  }

  if (pA.length !== pB.length) {
    const deeper = pA.length > pB.length ? pA[minLen] : pB[minLen]
    const sign = pA.length > pB.length ? 1 : -1
    if (deeper.z !== 0) return sign * (deeper.z > 0 ? 1 : -1)
    return compareInCommonParent(a, b)
  }

  return compareInCommonParent(a, b)
}

export function sortNodesByStackingPaintOrder(nodes: TGENode[]) {
  const needsSort = nodes.some((node) => !!node.props.floating && (node.props.zIndex ?? 0) !== 0)
  if (!needsSort) return nodes
  return [...nodes].sort(compareStackingPaintOrder)
}

// ── Interactive state (hover/active/focus) ────────────────────────────────

/**
 * State bag for updateInteractiveStates.
 * The coordinator passes these slices in and owns all mutable fields.
 */
export type InteractiveStatesBag = {
  rectNodes: TGENode[]
  rectNodeById: Map<number, TGENode>
  pointerX: number
  pointerY: number
  pointerDown: boolean
  pointerDirty: boolean
  pendingPress: boolean
  pendingRelease: boolean
  capturedNodeId: number
  pressOriginSet: boolean
  prevActiveNode: TGENode | null
  /** Scroll offsets keyed by scroll container nodeId. Used for hit-testing without mutating node.layout. */
  scrollOffsets: Map<number, { x: number; y: number }>
  /** Called when any interaction state changes (triggers repaint). */
  onChanged: () => void
  /** Called when a specific node had visual-only interaction state changes. */
  onNodeVisualChanged?: (node: TGENode) => void
}

// ── Hit-testing helper ────────────────────────────────────────────────────

function hitTestNode(
  node: TGENode,
  pointerX: number,
  pointerY: number,
  isCaptured: boolean,
  scrollOffsets: Map<number, { x: number; y: number }>,
): boolean {
  if (isCaptured) return true
  if (!isPointInsideScrollViewports(node, pointerX, pointerY, scrollOffsets)) return false
  const l = node.layout

  // HP-6: Compute effective screen position with scroll offset
  const effectivePosition = getEffectivePosition(node, scrollOffsets)
  const effectiveX = effectivePosition.x
  const effectiveY = effectivePosition.y

  // Transform-aware hit-test: use accumulated inverse matrix if present
  const transforms = node._transforms
  const hitInverse = transforms ? (transforms.accInverse ?? transforms.localInverse) : null
  if (hitInverse) {
    const relX = pointerX - effectiveX
    const relY = pointerY - effectiveY
    const w = hitInverse[6] * relX + hitInverse[7] * relY + hitInverse[8]
    if (Math.abs(w) <= 1e-12) return false
    const localX = (hitInverse[0] * relX + hitInverse[1] * relY + hitInverse[2]) / w
    const localY = (hitInverse[3] * relX + hitInverse[4] * relY + hitInverse[5]) / w
    const hitW = l.width
    const hitH = l.height
    const hitX = 0
    const hitY = 0
    return (
      localX >= hitX - 0.5 &&
      localX < hitX + hitW + 0.5 &&
      localY >= hitY - 0.5 &&
      localY < hitY + hitH + 0.5
    )
  }

  // Standard axis-aligned hit-test
  const hitW = l.width
  const hitH = l.height
  const hitX = effectiveX
  const hitY = effectiveY
  return (
    pointerX >= hitX - 0.5 &&
    pointerX < hitX + hitW + 0.5 &&
    pointerY >= hitY - 0.5 &&
    pointerY < hitY + hitH + 0.5
  )
}

// ── Pointer-motion observability ─────────────────────────────────────────

/**
 * A node whose interactive state can be observed by pointer motion alone:
 * hover style or enter/leave handlers (hover edge), activeStyle (active edge)
 * or a move handler. Nodes that are merely pressable/focusable are excluded:
 * their `_hovered` flag is recomputed from scratch on every press/release
 * frame and is invisible in between.
 */
export type PointerObserver = {
  node: TGENode
  hover: boolean
  active: boolean
  move: boolean
}

/** Classify a node for pointer-motion observability; null when it has none. */
export function toPointerObserver(node: TGENode): PointerObserver | null {
  if (node.destroyed) return null
  const props = resolveProps(node)
  const hover = !!(props.hoverStyle || props.onMouseOver || props.onMouseEnter || props.onHoverEnter ||
    props.onMouseOut || props.onMouseLeave || props.onHoverLeave)
  const active = !!props.activeStyle
  const move = !!props.onMouseMove
  if (!hover && !active && !move) return null
  return { node, hover, active, move }
}

/**
 * Side-effect-free mirror of updateInteractiveStates for a pointer move with
 * no button edge: returns true when running that pass at the current pointer
 * position would change a hover/active flag a style or handler can observe,
 * or would invoke a move handler. Must stay in lockstep with the loop above.
 */
export function pointerMotionIsObservable(
  observers: PointerObserver[],
  pointerX: number,
  pointerY: number,
  pointerDown: boolean,
  scrollOffsets: Map<number, { x: number; y: number }>,
): boolean {
  for (const observer of observers) {
    const node = observer.node
    if (node.destroyed) return true
    if (isFullyOutsideScrollViewport(node)) {
      if (node._hovered || node._active) return true
      continue
    }
    const isOver = hitTestNode(node, pointerX, pointerY, false, scrollOffsets)
    if (observer.move && isOver) return true
    if (observer.hover && node._hovered !== isOver) return true
    if (observer.active && node._active !== (isOver && pointerDown)) return true
  }
  return false
}

// ── Scroll viewport culling ──────────────────────────────────────────────

/** Returns true if node is outside its scroll viewport and should be skipped. */
function clearOffscreenInteractiveState(
  node: TGENode,
  bag: InteractiveStatesBag,
): { skip: boolean; changed: boolean } {
  if (node.props.scrollX || node.props.scrollY) return { skip: false, changed: false }

  const fullyOutsideViewport = isFullyOutsideScrollViewport(node)
  let scrollParent = node.parent
  while (scrollParent) {
    if (scrollParent.props.scrollX || scrollParent.props.scrollY) {
      if (fullyOutsideViewport) {
        let changed = false
        const props = resolveProps(node)
        if (node._hovered) {
          node._hovered = false
          node._vpDirty = true
          if (props.hoverStyle) { changed = true; bag.onNodeVisualChanged?.(node) }
        }
        if (node._active) {
          node._active = false
          node._vpDirty = true
          if (props.activeStyle) { changed = true; bag.onNodeVisualChanged?.(node) }
        }
        return { skip: true, changed }
      }
      break
    }
    scrollParent = scrollParent.parent
  }
  return { skip: !!(scrollParent && fullyOutsideViewport), changed: false }
}

// ── Click target resolution ──────────────────────────────────────────────

/**
 * Resolve which node should receive onPress.
 * Three scenarios:
 *   A) Normal: was active, now released while still hovered
 *   B) Fast click: press+release in same frame
 *   C) Node recycled: use hovered node at release position
 */
function resolveClickTarget(
  bag: InteractiveStatesBag,
  justPressed: boolean,
  justReleased: boolean,
  pressedThisFrame: TGENode | null,
  hoveredPressTarget: TGENode | null,
): TGENode | null {
  if (bag.prevActiveNode && !bag.prevActiveNode._active && bag.prevActiveNode._hovered) {
    return bag.prevActiveNode // Scenario A
  }
  if (justPressed && justReleased) return pressedThisFrame // Scenario B
  if (justReleased && bag.pressOriginSet) return hoveredPressTarget // Scenario C
  return null
}

// ── onPress bubbling ─────────────────────────────────────────────────────

function dispatchPress(clickTarget: TGENode) {
  const event = createPressEvent()
  let target: TGENode | null = clickTarget
  while (target && !event.propagationStopped) {
    const props = resolveProps(target)
    if (props.focusable) {
      const fid = getNodeFocusId(target)
      if (fid) setFocusedId(fid)
    }
    if (props.onPress) props.onPress(event)
    else if (props.onClick) props.onClick(event)
    target = target.parent
  }
}

// ── Post-click focus sync ────────────────────────────────────────────────

function syncFocusStateAfterClick(
  bag: InteractiveStatesBag,
  previousFocusId: string | null | undefined,
): boolean {
  const newFocusId = focusedId()
  if (newFocusId === previousFocusId) return false
  let changed = false
  for (const node of bag.rectNodes) {
    if (node.destroyed) continue
    const props = resolveProps(node)
    if (!props.focusable) continue
    const nodeFocusId = getNodeFocusId(node)
    const isFocused = nodeFocusId !== undefined && nodeFocusId === newFocusId
    if (node._focused !== isFocused) {
      node._focused = isFocused
      node._vpDirty = true
      if (props.focusStyle) {
        bag.onNodeVisualChanged?.(node)
        changed = true
      }
    }
  }
  return changed
}

// ── Main orchestrator ────────────────────────────────────────────────────

/**
 * Track nodes with interactive styles for hit-testing + focus bridging.
 * Also dispatches per-node mouse callbacks (onMouseDown/Up/Move/Over/Out).
 *
 * Mutates `bag` fields: pendingPress, pendingRelease, pressOriginSet,
 * prevActiveNode, capturedNodeId, pointerDirty.
 *
 * Returns true if a click was dispatched (focus/onPress fired).
 */
export function updateInteractiveStates(bag: InteractiveStatesBag): boolean {
  let changed = false
  const currentFocusId = focusedId()

  // 1. Consume queued press/release edges
  const justPressed = bag.pendingPress
  const justReleased = bag.pendingRelease
  bag.pendingPress = false
  bag.pendingRelease = false

  const captureNode = bag.capturedNodeId !== 0 ? (bag.rectNodeById.get(bag.capturedNodeId) ?? null) : null

  // 2. Walk all interactive nodes — hit-test, update hover/active, dispatch mouse events
  const paintOrderedRectNodes = sortNodesByStackingPaintOrder(bag.rectNodes)
  let newActiveNode: TGENode | null = null
  let pressedThisFrame: TGENode | null = null
  let hoveredPressTarget: TGENode | null = null

  for (const node of paintOrderedRectNodes) {
    if (node.destroyed) continue
    const props = resolveProps(node)
    if (!isInteractiveNode(props)) continue

    // Skip off-screen nodes inside scroll containers
    const offscreen = clearOffscreenInteractiveState(node, bag)
    if (offscreen.changed) changed = true
    if (offscreen.skip) continue

    const isCaptured = captureNode === node
    const isOver = hitTestNode(node, bag.pointerX, bag.pointerY, isCaptured, bag.scrollOffsets)
    const isDown = isOver && bag.pointerDown
    if (isOver && (props.onPress || props.onClick || props.focusable)) hoveredPressTarget = node

    // Dispatch mouse enter/leave
    if (node._hovered !== isOver) {
      const onEnter = props.onMouseOver ?? props.onMouseEnter ?? props.onHoverEnter
      const onLeave = props.onMouseOut ?? props.onMouseLeave ?? props.onHoverLeave
      if (isOver && onEnter) onEnter(buildNodeMouseEvent(node, bag.pointerX, bag.pointerY))
      if (!isOver && onLeave) onLeave(buildNodeMouseEvent(node, bag.pointerX, bag.pointerY))
      node._hovered = isOver
      node._vpDirty = true
      if (props.hoverStyle) { bag.onNodeVisualChanged?.(node); changed = true }
    }

    // Dispatch mousedown/mouseup on edges
    if (isOver && justPressed) {
      pressedThisFrame = node
      bag.pressOriginSet = true
      if (props.onMouseDown) props.onMouseDown(buildNodeMouseEvent(node, bag.pointerX, bag.pointerY))
    }
    if (isOver && justReleased && props.onMouseUp) props.onMouseUp(buildNodeMouseEvent(node, bag.pointerX, bag.pointerY))

    // Dispatch mousemove while hovered
    if (isOver && bag.pointerDirty && props.onMouseMove) props.onMouseMove(buildNodeMouseEvent(node, bag.pointerX, bag.pointerY))

    // Update active state
    if (node._active !== isDown) {
      node._active = isDown
      node._vpDirty = true
      if (props.activeStyle) { bag.onNodeVisualChanged?.(node); changed = true }
    }
    if (isDown) newActiveNode = node

    // Bridge focus system
    if (props.focusable) {
      const nodeFocusId = getNodeFocusId(node)
      const isFocused = nodeFocusId !== undefined && nodeFocusId === currentFocusId
      if (node._focused !== isFocused) {
        node._focused = isFocused
        node._vpDirty = true
        if (props.focusStyle) { bag.onNodeVisualChanged?.(node); changed = true }
      }
    }
  }

  // 3. Resolve click target and dispatch
  const clickTarget = resolveClickTarget(bag, justPressed, justReleased, pressedThisFrame, hoveredPressTarget)
  if (justReleased) bag.pressOriginSet = false

  if (clickTarget) {
    dispatchPress(clickTarget)
    if (syncFocusStateAfterClick(bag, currentFocusId)) changed = true
  }

  // 4. Cleanup
  bag.prevActiveNode = newActiveNode
  if (justReleased && bag.capturedNodeId !== 0) bag.capturedNodeId = 0
  bag.pointerDirty = false
  if (changed) bag.onChanged()

  return !!clickTarget
}
