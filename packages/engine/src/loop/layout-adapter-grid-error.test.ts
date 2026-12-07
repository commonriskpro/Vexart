/**
 * Differential tests for the Grid error scan in layout-adapter.ts.
 *
 * `calculateRoots` must publish exactly the error the exhaustive DFS over every
 * visible retained node would find, on every layout call, whatever the shape of
 * the tree (no Grid at all, Grid nested under Flex, hidden subtrees, several
 * invalid Grids competing for "first error", and trees mutated between calls).
 */

import { describe, expect, test } from "bun:test"
import { DIRECTION_LTR, DISPLAY_NONE, type Node, type GridLayoutError } from "flexily"
import { createNode, insertChild, parseSizing, removeChild, type TGENode, type TGEProps } from "../ffi/node"
import { syncAllLayoutProps } from "../ffi/flex-sync"
import { createVexartLayoutCtx } from "./layout-adapter"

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

/**
 * The original adapter algorithm, kept verbatim as the oracle: calculate the
 * root, then scan every visible retained node for a stored Grid result error.
 * It runs on a twin tree built and mutated by the same operations as the tree
 * under test, so both see an identical sequence of layout calls.
 */
function oracleCalculateRoot(root: Node, width: number, height: number): GridLayoutError | null {
  const result = root.calculateLayout(width, height, DIRECTION_LTR)
  if (result?.error) return result.error
  const stack: Node[] = [root]
  while (stack.length > 0) {
    const node = stack.pop()!
    if (node.style.display === DISPLAY_NONE) continue
    if (node.isGridMode()) {
      const error = node.getGridResult()?.error
      if (error) return error
    }
    for (let index = 0; index < node.getChildCount(); index++) {
      const child = node.getChild(index)
      if (child && child.style.display !== DISPLAY_NONE) stack.push(child)
    }
  }
  return null
}

/** Flexily node ids differ between twin trees; code and path identify the error. */
function sig(error: GridLayoutError | null) {
  return error ? { code: error.code, path: error.path } : null
}

function rng(seed: number) {
  let s = seed >>> 0
  return () => {
    s = (s + 0x6d2b79f5) >>> 0
    let t = s
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

const VALID_GRID: TGEProps = { layout: "grid", width: 60, height: 30, gridTemplateColumns: [30, 30], gridTemplateRows: [30] }
const INVALID_GRID: TGEProps = { layout: "grid", width: 60, height: 30, gridTemplateColumns: [{ percent: 101 }], gridTemplateRows: [30] }
const FLEX: TGEProps = { width: 60, height: 30, direction: "column" }

type Shape = "flex" | "valid" | "invalid"
type Spec = { shape: Shape; children: Spec[] }

function randomSpec(next: () => number, depth: number, pGrid: number): Spec {
  const r = next()
  const shape: Shape = r < pGrid * 0.5 ? "valid" : r < pGrid ? "invalid" : "flex"
  const count = depth <= 0 ? 0 : Math.floor(next() * 4)
  const children: Spec[] = []
  for (let i = 0; i < count; i++) children.push(randomSpec(next, depth - 1, pGrid))
  return { shape, children }
}

function propsFor(shape: Shape): TGEProps {
  return shape === "valid" ? { ...VALID_GRID } : shape === "invalid" ? { ...INVALID_GRID } : { ...FLEX }
}

function materialize(spec: Spec): TGENode {
  const node = box(propsFor(spec.shape), spec.children.map(materialize))
  return node
}

function collect(node: TGENode, out: TGENode[] = []): TGENode[] {
  out.push(node)
  for (const child of node.children) collect(child, out)
  return out
}

function setShape(node: TGENode, shape: Shape): void {
  const next: Record<string, unknown> = { ...node.props }
  delete next.layout
  delete next.gridTemplateColumns
  delete next.gridTemplateRows
  node.props = { ...(next as TGEProps), ...propsFor(shape) }
  syncAllLayoutProps(node)
}

/** A tree under test plus its oracle twin, mutated by identical operations. */
function twins(spec: Spec) {
  const a = materialize(spec)
  const b = materialize(spec)
  syncTree(a)
  syncTree(b)
  const layout = createVexartLayoutCtx()
  layout.init(100, 100)
  const check = () => {
    layout.beginLayout()
    const actual = layout.calculateRoots(a._flexNode)
    const expected = oracleCalculateRoot(b._flexNode!, 100, 100)
    expect(sig(actual)).toEqual(sig(expected))
    expect(sig(layout.getLastLayoutError())).toEqual(sig(expected))
    return expected
  }
  const both = (fn: (root: TGENode) => void) => { fn(a); fn(b) }
  return { a, b, check, both, destroy: () => layout.destroy() }
}

describe("layout adapter Grid error scan", () => {
  test("a tree without any Grid reports no error", () => {
    const t = twins({ shape: "flex", children: [{ shape: "flex", children: [{ shape: "flex", children: [] }] }, { shape: "flex", children: [] }] })
    expect(t.check()).toBeNull()
    expect(t.check()).toBeNull()
    t.destroy()
  })

  test("a deeply nested invalid Grid is reported, and again on every later layout call", () => {
    let spec: Spec = { shape: "invalid", children: [] }
    for (let i = 0; i < 6; i++) spec = { shape: "flex", children: [{ shape: "flex", children: [] }, spec] }
    const t = twins(spec)
    for (let call = 0; call < 4; call++) expect(t.check()).not.toBeNull()
    t.destroy()
  })

  test("an invalid Grid under a hidden subtree is ignored and reported once shown", () => {
    const t = twins({ shape: "flex", children: [{ shape: "flex", children: [{ shape: "invalid", children: [] }] }] })
    t.both((root) => root.children[0]._flexNode!.setDisplay(DISPLAY_NONE))
    expect(t.check()).toBeNull()
    expect(t.check()).toBeNull()
    t.both((root) => root.children[0]._flexNode!.setDisplay(0))
    expect(t.check()).not.toBeNull()
    expect(t.check()).not.toBeNull()
    t.destroy()
  })

  test("introducing, fixing and moving invalid Grids after layout settled is reported on the same call", () => {
    const t = twins({ shape: "flex", children: [{ shape: "flex", children: [] }, { shape: "flex", children: [{ shape: "flex", children: [] }] }] })
    expect(t.check()).toBeNull()
    expect(t.check()).toBeNull()
    t.both((root) => setShape(root.children[1], "invalid"))
    expect(t.check()).not.toBeNull()
    expect(t.check()).not.toBeNull()
    t.both((root) => setShape(root.children[1], "flex"))
    expect(t.check()).toBeNull()
    t.both((root) => {
      const added = materialize({ shape: "invalid", children: [] })
      insertChild(root.children[1], added)
      syncTree(added)
    })
    expect(t.check()).not.toBeNull()
    t.both((root) => removeChild(root.children[1], root.children[1].children[1]))
    expect(t.check()).toBeNull()
    t.destroy()
  })

  for (let seed = 1; seed <= 60; seed++) {
    test(`randomized mutation sequence matches the exhaustive scan (seed ${seed})`, () => {
      const next = rng(seed * 7919)
      const t = twins(randomSpec(next, 4, 0.12 + (seed % 6) * 0.07))
      t.check()
      for (let step = 0; step < 30; step++) {
        const pickIndex = Math.floor(next() * 1000)
        const action = next()
        const shape: Shape = next() < 0.5 ? "flex" : next() < 0.5 ? "valid" : "invalid"
        const fresh = randomSpec(next, 1, 0.4)
        const display = next() < 0.5 ? DISPLAY_NONE : 0
        t.both((root) => {
          const nodes = collect(root)
          const pick = nodes[pickIndex % nodes.length]
          if (action < 0.3) setShape(pick, shape)
          else if (action < 0.45) { if (pick !== root && pick.parent) removeChild(pick.parent, pick) }
          else if (action < 0.65) { const n = materialize(fresh); insertChild(pick, n); syncTree(n) }
          else if (action < 0.8) pick._flexNode?.setDisplay(display)
          // else: no mutation, a further call over an unchanged (possibly clean) tree
        })
        t.check()
        if (next() < 0.3) t.check()
      }
      t.destroy()
    })
  }
})
