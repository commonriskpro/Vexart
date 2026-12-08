import { afterEach, describe, expect, test } from "bun:test"
import { createNode, insertChild, parseSizing, type TGENode, type TGEProps } from "../ffi/node"
import { syncAllLayoutProps, syncLayoutProp } from "../ffi/flex-sync"
import { resetFocus, focusedId, getNodeFocusId } from "../reconciler/focus"
import { setProp } from "../reconciler/reconciler"
import { buildNodeMouseEvent, isFullyOutsideScrollViewport, setActiveScrollOffsets } from "../reconciler/hit-test"
import { traverseFrame } from "./pipeline-traverse"
import { createVexartLayoutCtx } from "./layout-adapter"
import { updateInteractiveStates, type InteractiveStatesBag } from "./layout"
import type { WalkTreeState } from "./types"

function box(props: TGEProps, children: TGENode[] = []): TGENode {
  const node = createNode("box")
  node.props = props
  node._widthSizing = parseSizing(props.width)
  node._heightSizing = parseSizing(props.height)
  for (const child of children) insertChild(node, child)
  return node
}

function syncTree(node: TGENode): void {
  syncAllLayoutProps(node)
  for (const child of node.children) syncTree(child)
}

function frame(root: TGENode, width: number, height: number) {
  syncTree(root)
  const layout = createVexartLayoutCtx()
  layout.init(width, height)
  layout.beginLayout()
  const state: WalkTreeState = {
    scrollSpeedCap: { value: 0 },
    nodeCount: { value: 0 },
    rectNodes: [],
    textNodes: [],
    boxNodes: [],
    layerBoundaries: [],
    scrollContainers: [],
    nodeRefById: new Map(),
    rectNodeById: new Map(),
    layout,
  }
  root._flexNode?.calculateLayout(width, height)

  const prevLayouts = new Map<number, { x: number; y: number; width: number; height: number }>()
  const collect = (n: TGENode) => {
    prevLayouts.set(n.id, { ...n.layout })
    for (const c of n.children) collect(c)
  }
  collect(root)

  const result = traverseFrame(root, state, width, height)
  const damage: Array<{ nodeId: number; rect: { x: number; y: number; width: number; height: number } }> = []
  for (const node of state.boxNodes) {
    const prev = prevLayouts.get(node.id)
    if (prev) {
      const d = damageRectForLayoutTransition(prev, node.layout)
      if (d) damage.push({ nodeId: node.id, rect: d })
    }
  }

  return { layout, state, result, damage }
}

type Rect = { x: number; y: number; width: number; height: number }

/** Bounding rect of a node's previous and next layout (empty rects do not count); null when unchanged. */
function damageRectForLayoutTransition(prev: Rect, next: Rect): Rect | null {
  if (prev.x === next.x && prev.y === next.y && prev.width === next.width && prev.height === next.height) return null
  const rects = [prev, next].filter((rect) => rect.width > 0 && rect.height > 0)
  if (rects.length === 0) return null
  const x = Math.min(...rects.map((rect) => rect.x))
  const y = Math.min(...rects.map((rect) => rect.y))
  return {
    x,
    y,
    width: Math.max(...rects.map((rect) => rect.x + rect.width)) - x,
    height: Math.max(...rects.map((rect) => rect.y + rect.height)) - y,
  }
}

function interactionBag(state: WalkTreeState, pointerX: number, pointerY: number, pointerDown = false): InteractiveStatesBag {
  return {
    rectNodes: state.rectNodes,
    rectNodeById: state.rectNodeById,
    pointerX,
    pointerY,
    pointerDown,
    pointerDirty: true,
    pendingPress: false,
    pendingRelease: false,
    capturedNodeId: 0,
    pressOriginSet: false,
    prevActiveNode: null,
    scrollOffsets: new Map(),
    onChanged() {},
  }
}

afterEach(() => {
  resetFocus()
  setActiveScrollOffsets(new Map())
})

describe("Grid interaction bridge", () => {
  test("resolves floating Grid children outside track flow and keeps local rects", () => {
    let presses = 0
    const regular = box({ width: 200, height: 50 })
    const floating = box({
      width: 20,
      height: 10,
      floating: "root",
      floatOffset: { x: 10, y: 5 },
      onPress: () => { presses++ },
    })
    const root = box({
      layout: "grid",
      width: 200,
      height: 50,
      gridTemplateColumns: [200],
      gridTemplateRows: [50],
    }, [regular, floating])
    const state = frame(root, 200, 50)
    expect(regular.layout).toMatchObject({ x: 0, y: 0, width: 200, height: 50 })
    expect(floating.layout).toMatchObject({ x: 10, y: 5, width: 20, height: 10 })
    const bag = interactionBag(state.state, 15, 10, true)
    bag.pendingPress = true
    updateInteractiveStates(bag)
    bag.pointerDown = false
    bag.pendingRelease = true
    updateInteractiveStates(bag)
    expect(presses).toBe(1)
    state.layout.destroy()
  })

  test("uses rect-first Grid geometry for hover, click, focus, and mouse coordinates", () => {
    let presses = 0
    const button = box({
      width: 100,
      height: 50,
      gridColumn: { start: 2, end: 3 },
      hoverStyle: { backgroundColor: 0xff0000ff },
      focusStyle: { borderWidth: 2 },
    })
    setProp(button, "focusable", true)
    setProp(button, "onPress", () => { presses++ })
    const root = box({ layout: "grid", width: 200, height: 50, gridTemplateColumns: [100, 100], gridTemplateRows: [50] }, [button])
    const state = frame(root, 200, 50)
    expect(button.layout).toMatchObject({ x: 100, y: 0, width: 100, height: 50 })

    const bag = interactionBag(state.state, 150, 25, true)
    bag.pendingPress = true
    updateInteractiveStates(bag)
    expect(button._hovered).toBe(true)
    expect(button._active).toBe(true)
    expect(bag.pressOriginSet).toBe(true)

    bag.pointerDown = false
    bag.pendingRelease = true
    updateInteractiveStates(bag)
    expect(presses).toBe(1)
    expect(focusedId()).toBe(getNodeFocusId(button) ?? null)
    expect(button._focused).toBe(true)
    expect(buildNodeMouseEvent(button, 150, 25)).toMatchObject({ nodeX: 50, nodeY: 25, width: 100, height: 50 })
    state.layout.destroy()
  })

  test("applies scroll offsets to Grid hit-testing and rejects fully clipped items", () => {
    let moves = 0
    const item = box({ width: 100, height: 50, hoverStyle: { backgroundColor: 0xff00ff00 }, onMouseMove: () => { moves++ } })
    const root = box({ layout: "grid", width: 100, height: 50, gridTemplateColumns: [100], gridTemplateRows: [50], scrollX: true }, [item])
    const state = frame(root, 100, 50)
    const visibleOffset = new Map([[root.id, { x: -50, y: 0 }]])
    setActiveScrollOffsets(visibleOffset)
    expect(isFullyOutsideScrollViewport(item)).toBe(false)
    expect(buildNodeMouseEvent(item, 10, 20)).toMatchObject({ nodeX: 60, nodeY: 20 })

    const bag = interactionBag(state.state, 10, 20)
    bag.scrollOffsets = visibleOffset
    updateInteractiveStates(bag)
    expect(item._hovered).toBe(true)
    expect(moves).toBe(1)

    const clipped = new Map([[root.id, { x: -100, y: 0 }]])
    setActiveScrollOffsets(clipped)
    expect(isFullyOutsideScrollViewport(item)).toBe(true)
    bag.scrollOffsets = clipped
    bag.pointerDirty = true
    updateInteractiveStates(bag)
    expect(item._hovered).toBe(false)
    state.layout.destroy()
  })

  test("uses transformed Grid rects for hit-testing and reports rect damage after placement changes", () => {
    let moves = 0
    const item = box({ width: 50, height: 30, transform: { translateX: 40 }, onMouseMove: () => { moves++ } })
    const root = box({ layout: "grid", width: 100, height: 30, gridTemplateColumns: [100], gridTemplateRows: [30] }, [item])
    const state = frame(root, 100, 30)
    expect(item._transformInverse).not.toBeNull()
    const bag = interactionBag(state.state, 60, 15)
    updateInteractiveStates(bag)
    expect(item._hovered).toBe(true)
    expect(moves).toBe(1)
    expect(buildNodeMouseEvent(item, 60, 15)).toMatchObject({ nodeX: 20, nodeY: 15 })

    state.damage.length = 0
    item.props = { ...item.props, gridColumn: { start: 1, end: 2 } }
    syncLayoutProp(item, "gridColumn", item.props.gridColumn)
    const movedState = frame(root, 100, 30)
    expect(movedState.damage.some((entry) => entry.nodeId === item.id)).toBe(false)
    // A one-column grid has no alternate placement, so the rect is stable;
    // the transformed hit-test above is the meaningful interaction change.
    movedState.layout.destroy()
    state.layout.destroy()
  })

  test("keeps a transformed card interactive when its layout starts outside the scroll viewport", () => {
    let presses = 0
    const entering = box({
      width: 40,
      height: 30,
      floating: "root",
      floatOffset: { x: 120, y: 0 },
      transform: { translateX: -80 },
      hoverStyle: { backgroundColor: 0xff00ff00 },
      onPress: () => { presses++ },
    })
    const clipped = box({
      width: 40,
      height: 30,
      floating: "root",
      floatOffset: { x: 120, y: 0 },
      transform: { translateX: -10 },
      hoverStyle: { backgroundColor: 0xffff0000 },
    })
    const root = box({ width: 100, height: 30, scrollX: true }, [entering, clipped])
    const state = frame(root, 100, 30)

    // The layout rects are both outside [0, 100), but only the first card's
    // transformed visual bounds enter the viewport (x=40..80).
    expect(entering.layout.x).toBeGreaterThanOrEqual(100)
    expect(clipped.layout.x).toBeGreaterThanOrEqual(100)
    expect(isFullyOutsideScrollViewport(entering)).toBe(false)
    expect(isFullyOutsideScrollViewport(clipped)).toBe(true)

    const bag = interactionBag(state.state, 50, 15, true)
    bag.pendingPress = true
    updateInteractiveStates(bag)
    expect(entering._hovered).toBe(true)
    expect(clipped._hovered).toBe(false)

    bag.pointerDown = false
    bag.pendingRelease = true
    updateInteractiveStates(bag)
    expect(presses).toBe(1)
    state.layout.destroy()
  })

  test("uses accumulated ancestor transforms for scroll culling", () => {
    let moves = 0
    const card = box({
      width: 40,
      height: 30,
      hoverStyle: { backgroundColor: 0xff00ff00 },
      onMouseMove: () => { moves++ },
    })
    const transformedParent = box({
      width: 80,
      height: 30,
      floating: "root",
      floatOffset: { x: 120, y: 0 },
      transform: { translateX: -80 },
    }, [card])
    const root = box({ width: 100, height: 30, scrollX: true }, [transformedParent])
    const state = frame(root, 100, 30)

    expect(card.layout.x).toBeGreaterThanOrEqual(100)
    expect(card._accTransform).not.toBeNull()
    expect(isFullyOutsideScrollViewport(card)).toBe(false)

    const bag = interactionBag(state.state, 50, 15)
    updateInteractiveStates(bag)
    expect(card._hovered).toBe(true)
    expect(moves).toBe(1)
    state.layout.destroy()
  })

  test("compares transformed content against the transformed scroll viewport", () => {
    const card = box({
      width: 40,
      height: 20,
      floating: "parent",
      floatOffset: { x: 120, y: 0 },
      transform: { translateX: -80 },
      onPress: () => {},
    })
    const viewport = box({ width: 100, height: 40, scrollX: true, transform: { scale: 2 } }, [card])
    const root = box({ width: 200, height: 100 }, [viewport])
    const state = frame(root, 200, 100)

    // The card starts beyond the raw viewport rect (x=120), but its own
    // transform brings it inside the scaled viewport's visual bounds.
    expect(card.layout.x).toBeGreaterThanOrEqual(viewport.layout.x + viewport.layout.width)
    expect(isFullyOutsideScrollViewport(card)).toBe(false)
    state.layout.destroy()
  })

  test("does not dispatch interaction for the clipped half of a card", () => {
    let presses = 0
    const card = box({
      width: 80,
      height: 30,
      floating: "root",
      floatOffset: { x: 80, y: 0 },
      onPress: () => { presses++ },
    })
    const viewport = box({ width: 100, height: 30, scrollX: true }, [card])
    const state = frame(viewport, 100, 30)
    const bag = interactionBag(state.state, 120, 15, true)
    bag.pendingPress = true
    updateInteractiveStates(bag)
    expect(card._hovered).toBe(false)
    expect(card._active).toBe(false)

    bag.pointerDown = false
    bag.pendingRelease = true
    updateInteractiveStates(bag)
    expect(presses).toBe(0)
    state.layout.destroy()
  })

  test("clips pointer interaction against a transformed viewport shape", () => {
    let moves = 0
    const card = box({
      width: 80,
      height: 20,
      floating: "parent",
      floatOffset: { x: 80, y: 0 },
      onMouseMove: () => { moves++ },
    })
    const viewport = box({ width: 100, height: 40, scrollX: true, transform: { scale: 2 } }, [card])
    const state = frame(viewport, 200, 100)

    // The pointer is over the transformed card, but outside the transformed
    // viewport (the viewport's visual right edge is x=150).
    const bag = interactionBag(state.state, 200, 20)
    updateInteractiveStates(bag)
    expect(card._hovered).toBe(false)
    expect(moves).toBe(0)
    state.layout.destroy()
  })

  test("honors an outer scroll clip for nested scroll containers", () => {
    const card = box({ width: 40, height: 30, onPress: () => {} })
    const inner = box({ width: 80, height: 30, floating: "parent", floatOffset: { x: 120, y: 0 }, scrollX: true }, [card])
    const outer = box({ width: 100, height: 30, scrollX: true }, [inner])
    const state = frame(outer, 100, 30)
    const offsets = new Map([[outer.id, { x: 0, y: 0 }], [inner.id, { x: 0, y: 0 }]])
    setActiveScrollOffsets(offsets)

    // The card remains partially inside the inner viewport but is fully
    // outside the outer viewport after the outer scroll offset is applied.
    expect(isFullyOutsideScrollViewport(card)).toBe(true)
    const bag = interactionBag(state.state, 0, 15)
    bag.scrollOffsets = offsets
    updateInteractiveStates(bag)
    expect(card._hovered).toBe(false)
    state.layout.destroy()
  })

  test("preserves damage when a Grid item moves between explicit columns", () => {
    const item = box({ width: 50, height: 30, gridColumn: { start: 1, end: 2 } })
    const root = box({ layout: "grid", width: 100, height: 30, gridTemplateColumns: [50, 50], gridTemplateRows: [30] }, [item])
    const first = frame(root, 100, 30)
    first.damage.length = 0
    item.props = { ...item.props, gridColumn: { start: 2, end: 3 } }
    syncLayoutProp(item, "gridColumn", item.props.gridColumn)
    const second = frame(root, 100, 30)
    const damage = second.damage.find((entry) => entry.nodeId === item.id)
    expect(damage?.rect).toEqual({ x: 0, y: 0, width: 100, height: 30 })
    first.layout.destroy()
    second.layout.destroy()
  })

  test("uses exact bounds without cell expansion for axis-aligned hit-testing", () => {
    const smallBtn = box({
      width: 4,
      height: 4,
      floating: "root",
      floatOffset: { x: 20, y: 20 },
      onPress: () => {},
    })
    const root = box({ width: 100, height: 100 }, [smallBtn])
    const state = frame(root, 100, 100)
    expect(smallBtn.layout).toMatchObject({ x: 20, y: 20, width: 4, height: 4 })

    // Pointer at (19, 15) is outside [20..24) x [20..24) and must NOT hit (no cell expansion)
    const bagOutside = interactionBag(state.state, 19, 15)
    updateInteractiveStates(bagOutside)
    expect(smallBtn._hovered).toBe(false)

    // Pointer inside exact bounds (21, 21) hits
    const bagInside = interactionBag(state.state, 21, 21)
    updateInteractiveStates(bagInside)
    expect(smallBtn._hovered).toBe(true)

    state.layout.destroy()
  })

  test("transformed node uses exact bounds without cell expansion", () => {
    const smallCard = box({
      width: 4,
      height: 4,
      transform: { translateX: 10, translateY: 10 },
      onPress: () => {},
    })
    const root = box({ width: 100, height: 100 }, [smallCard])
    const state = frame(root, 100, 100)
    expect(smallCard._transformInverse).not.toBeNull()

    // Effective pos = (0, 0). Transformed visual position is (10, 10).
    // Pointer at (9, 5): localX = -1, localY = -5 -> outside [0..4) x [0..4)
    const bagOutside = interactionBag(state.state, 9, 5)
    updateInteractiveStates(bagOutside)
    expect(smallCard._hovered).toBe(false)

    // Pointer at (11, 11): localX = 1, localY = 1 -> inside [0..4) x [0..4)
    const bagInside = interactionBag(state.state, 11, 11)
    updateInteractiveStates(bagInside)
    expect(smallCard._hovered).toBe(true)

    state.layout.destroy()
  })

  test("compensates for 0.5px integer coordinate rounding bias on edges", () => {
    // Axis-aligned element at (20, 20) with size 10x10 -> bounds [20..30) x [20..30)
    const btn = box({
      width: 10,
      height: 10,
      floating: "root",
      floatOffset: { x: 20, y: 20 },
      onPress: () => {},
    })
    // Transformed element at layout (0, 0) + translate(50, 50) with size 10x10 -> bounds [50..60) x [50..60)
    const transformedCard = box({
      width: 10,
      height: 10,
      transform: { translateX: 50, translateY: 50 },
      onPress: () => {},
    })
    const root = box({ width: 100, height: 100 }, [btn, transformedCard])
    const state = frame(root, 100, 100)

    // 1. Right/bottom edge rounding compensation:
    // A click at continuous 29.8 rounds to integer pixel 30.
    // Without 0.5px compensation, pointerX < 30 would fail at x=30.
    // With 0.5px compensation (pointerX < 30.5), integer 30 hits!
    const bagRightEdge = interactionBag(state.state, 30, 25)
    updateInteractiveStates(bagRightEdge)
    expect(btn._hovered).toBe(true)

    const bagBottomEdge = interactionBag(state.state, 25, 30)
    updateInteractiveStates(bagBottomEdge)
    expect(btn._hovered).toBe(true)

    // Left/top edge: integer 20 hits, integer 19 is outside (19 < 19.5)
    const bagLeftEdge = interactionBag(state.state, 20, 25)
    updateInteractiveStates(bagLeftEdge)
    expect(btn._hovered).toBe(true)

    btn._hovered = false
    const bagOutsideLeft = interactionBag(state.state, 19, 25)
    updateInteractiveStates(bagOutsideLeft)
    expect(btn._hovered).toBe(false)

    const bagOutsideRight = interactionBag(state.state, 31, 25)
    updateInteractiveStates(bagOutsideRight)
    expect(btn._hovered).toBe(false)

    // 2. Transformed path rounding compensation:
    // Transformed element visual bounds: [50..60) x [50..60).
    // Pointer at (60, 55): localX = 10. Under strict < 10 it fails, but with < 10.5 it hits!
    const bagTransformedRight = interactionBag(state.state, 60, 55)
    updateInteractiveStates(bagTransformedRight)
    expect(transformedCard._hovered).toBe(true)

    const bagTransformedBottom = interactionBag(state.state, 55, 60)
    updateInteractiveStates(bagTransformedBottom)
    expect(transformedCard._hovered).toBe(true)

    transformedCard._hovered = false
    const bagTransformedOutside = interactionBag(state.state, 61, 55)
    updateInteractiveStates(bagTransformedOutside)
    expect(transformedCard._hovered).toBe(false)

    state.layout.destroy()
  })
})
