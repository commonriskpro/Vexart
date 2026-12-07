/**
 * Incremental layout invariance tests.
 *
 * Invariant under test: after ANY sequence of mutations, recomputing the
 * retained tree incrementally (dirty flags, constraint fingerprints, sizing
 * caches, no whole-tree cache wipe) yields exactly the same left/top/width/
 * height for every visible node as laying out a freshly built tree from the
 * same description. A stale cached layout must never be served.
 *
 * The tree is described by a plain `Spec` (source of truth). The "live" tree is
 * built once and mutated through targeted setters; the "fresh" tree is rebuilt
 * from the spec on every comparison.
 */
import { describe, expect, it } from "bun:test"
import * as C from "./constants.js"
import { Node } from "./node-zero.js"

type Dim = number | "auto" | `${number}%`

interface Spec {
  w: Dim
  h: Dim
  grow: number
  shrink: number
  dir: number
  wrap: number
  alignItems: number
  justify: number
  pad: number
  margin: number
  gap: number
  display: number
  abs: boolean
  /** Text leaf: measured size depends on available width (wraps). */
  text?: { tw: number; th: number }
  /** Grid container (`setLayoutMode("grid")`). Only the structural stress toggles it. */
  grid?: boolean
  children: Spec[]
}

function spec(over: Partial<Spec> = {}): Spec {
  return {
    w: "auto",
    h: "auto",
    grow: 0,
    shrink: 1,
    dir: C.FLEX_DIRECTION_COLUMN,
    wrap: C.WRAP_NO_WRAP,
    alignItems: C.ALIGN_STRETCH,
    justify: C.JUSTIFY_FLEX_START,
    pad: 0,
    margin: 0,
    gap: 0,
    display: C.DISPLAY_FLEX,
    abs: false,
    children: [],
    ...over,
  }
}

type PropKey = Exclude<keyof Spec, "children" | "text">

function setDim(node: Node, axis: "w" | "h", v: Dim): void {
  if (v === "auto") return axis === "w" ? node.setWidthAuto() : node.setHeightAuto()
  if (typeof v === "string") {
    const pct = Number.parseFloat(v)
    return axis === "w" ? node.setWidthPercent(pct) : node.setHeightPercent(pct)
  }
  return axis === "w" ? node.setWidth(v) : node.setHeight(v)
}

/** The single place that maps a spec property to a Node setter. */
function setProp<K extends PropKey>(node: Node, key: K, v: Spec[K]): void {
  switch (key) {
    case "w":
    case "h":
      return setDim(node, key, v as Dim)
    case "grow":
      return node.setFlexGrow(v as number)
    case "shrink":
      return node.setFlexShrink(v as number)
    case "dir":
      return node.setFlexDirection(v as number)
    case "wrap":
      return node.setFlexWrap(v as number)
    case "alignItems":
      return node.setAlignItems(v as number)
    case "justify":
      return node.setJustifyContent(v as number)
    case "pad":
      return node.setPadding(C.EDGE_ALL, v as number)
    case "margin":
      return node.setMargin(C.EDGE_ALL, v as number)
    case "gap":
      return node.setGap(C.GUTTER_ALL, v as number)
    case "display":
      return node.setDisplay(v as number)
    case "abs":
      node.setPositionType(v ? C.POSITION_TYPE_ABSOLUTE : C.POSITION_TYPE_RELATIVE)
      // The spec property fully describes the node, so leaving absolute mode
      // must also unset the offsets (they would otherwise act as relative offsets).
      node.setPosition(C.EDGE_LEFT, v ? 2 : NaN)
      node.setPosition(C.EDGE_TOP, v ? 3 : NaN)
      return
  }
}

const PROP_KEYS: PropKey[] = [
  "w", "h", "grow", "shrink", "dir", "wrap", "alignItems", "justify", "pad", "margin", "gap", "display", "abs",
]

function build(s: Spec): Node {
  const node = Node.create()
  for (const k of PROP_KEYS) setProp(node, k, s[k])
  if (s.text) {
    // Reads the spec lazily so a text mutation only needs markDirty().
    node.setMeasureFunc((w) => {
      const t = s.text!
      const lines = Number.isFinite(w) && w > 0 ? Math.max(1, Math.ceil(t.tw / w)) : 1
      return { width: Number.isFinite(w) ? Math.min(t.tw, w) : t.tw, height: t.th * lines }
    })
  }
  s.children.forEach((c, i) => node.insertChild(build(c), i))
  // After the children: a fresh tree sets the mode on a node whose parent link does
  // not exist yet, a live toggle sets it on an attached node; both must agree.
  if (s.grid) node.setLayoutMode("grid")
  return node
}

function clone(s: Spec): Spec {
  return { ...s, text: s.text ? { ...s.text } : undefined, children: s.children.map(clone) }
}

interface Box { l: number; t: number; w: number; h: number }

/** Preorder boxes of visible nodes (display:none subtrees are not laid out and carry no contract). */
function boxes(node: Node, s: Spec, out: Box[] = []): Box[] {
  out.push({ l: node.getComputedLeft(), t: node.getComputedTop(), w: node.getComputedWidth(), h: node.getComputedHeight() })
  if (s.display === C.DISPLAY_NONE) return out
  s.children.forEach((c, i) => {
    if (c.display === C.DISPLAY_NONE) {
      out.push({ l: 0, t: 0, w: 0, h: 0 })
      return
    }
    boxes(node.getChild(i)!, c, out)
  })
  return out
}

interface Harness {
  root: Spec
  live: Node
  size: { w: number; h: number }
}

function harness(root: Spec, w = 400, h = 300): Harness {
  const hs: Harness = { root, live: build(root), size: { w, h } }
  hs.live.calculateLayout(w, h)
  return hs
}

/** Debug aid: spec of the nodes on the path to preorder index `target` (visible nodes only). */
function describeChain(root: Spec, target: number): string {
  let n = 0
  let found = null as Spec[] | null
  const walk = (s: Spec, chain: Spec[]): void => {
    if (found) return
    if (n++ === target) return void (found = [...chain, s])
    if (s.display === C.DISPLAY_NONE) return
    for (const c of s.children) {
      if (c.display === C.DISPLAY_NONE) {
        if (n++ === target) return void (found = [...chain, s, c])
        continue
      }
      walk(c, [...chain, s])
    }
  }
  walk(root, [])
  return JSON.stringify((found ?? []).map((x) => ({ ...x, children: x.children.length })))
}

/** Recompute the live tree incrementally and compare with a from-scratch layout. */
function expectMatchesFresh(hs: Harness, label = ""): void {
  hs.live.calculateLayout(hs.size.w, hs.size.h)
  const fresh = build(clone(hs.root))
  fresh.calculateLayout(hs.size.w, hs.size.h)
  const a = boxes(hs.live, hs.root)
  const b = boxes(fresh, hs.root)
  expect(a.length).toBe(b.length)
  for (let i = 0; i < a.length; i++) {
    if (!Object.is(a[i]!.l, b[i]!.l) || !Object.is(a[i]!.t, b[i]!.t) || !Object.is(a[i]!.w, b[i]!.w) || !Object.is(a[i]!.h, b[i]!.h)) {
      const chain = describeChain(hs.root, i)
      throw new Error(`${label} node #${i} ${chain}: incremental ${JSON.stringify(a[i])} != fresh ${JSON.stringify(b[i])}`)
    }
  }
}

function at(s: Spec, path: number[]): Spec {
  return path.reduce((cur, i) => cur.children[i]!, s)
}
function liveAt(n: Node, path: number[]): Node {
  return path.reduce((cur, i) => cur.getChild(i)!, n)
}
function mutate<K extends PropKey>(hs: Harness, path: number[], key: K, v: Spec[K]): void {
  at(hs.root, path)[key] = v
  setProp(liveAt(hs.live, path), key, v)
}

/** column root > [header, list(column) > 6 rows(row, pad) each with a text leaf, footer] */
function sample(): Spec {
  const row = (i: number) =>
    spec({ h: 20 + i, pad: 2, dir: C.FLEX_DIRECTION_ROW, children: [spec({ grow: 1, text: { tw: 30 + i * 7, th: 8 } })] })
  return spec({
    w: 400,
    h: 300,
    children: [
      spec({ h: 30 }),
      spec({ grow: 1, gap: 3, children: [0, 1, 2, 3, 4, 5].map(row) }),
      spec({ h: 20, dir: C.FLEX_DIRECTION_ROW, children: [spec({ grow: 1 }), spec({ w: 50 })] }),
    ],
  })
}

describe("incremental layout equals fresh layout", () => {
  it("no-op recompute is stable", () => {
    const hs = harness(sample())
    expectMatchesFresh(hs)
    expectMatchesFresh(hs)
  })

  it("changing a leaf size (row height, early and last)", () => {
    const hs = harness(sample())
    mutate(hs, [1, 2], "h", 41)
    expectMatchesFresh(hs, "row2")
    mutate(hs, [1, 5], "h", 7)
    expectMatchesFresh(hs, "last row")
  })

  it("changing text measure content", () => {
    const hs = harness(sample())
    at(hs.root, [1, 3, 0]).text = { tw: 500, th: 9 }
    liveAt(hs.live, [1, 3, 0]).markDirty()
    expectMatchesFresh(hs)
  })

  it("changing a container's padding", () => {
    const hs = harness(sample())
    mutate(hs, [1], "pad", 9)
    expectMatchesFresh(hs, "list pad")
    mutate(hs, [1, 1], "pad", 6.5)
    expectMatchesFresh(hs, "row pad fractional")
  })

  it("adding and removing children", () => {
    const hs = harness(sample())
    const extra = spec({ h: 13, children: [spec({ text: { tw: 40, th: 8 } })] })
    hs.root.children[1]!.children.splice(2, 0, extra)
    liveAt(hs.live, [1]).insertChild(build(extra), 2)
    expectMatchesFresh(hs, "insert middle")
    hs.root.children[1]!.children.pop()
    liveAt(hs.live, [1]).removeChild(liveAt(hs.live, [1]).getChild(liveAt(hs.live, [1]).getChildCount() - 1)!)
    expectMatchesFresh(hs, "remove last")
    hs.root.children[1]!.children.splice(0, 1)
    liveAt(hs.live, [1]).removeChild(liveAt(hs.live, [1, 0]))
    expectMatchesFresh(hs, "remove first")
  })

  it("changing the root size", () => {
    const hs = harness(sample())
    hs.size = { w: 321, h: 217 }
    expectMatchesFresh(hs, "smaller")
    hs.size = { w: 800, h: 600 }
    expectMatchesFresh(hs, "larger")
    mutate(hs, [], "w", "100%")
    mutate(hs, [], "h", "100%")
    hs.size = { w: 333, h: 111 }
    expectMatchesFresh(hs, "percent root")
  })

  it("changing flex-grow on one sibling", () => {
    const hs = harness(sample())
    mutate(hs, [2, 0], "grow", 0)
    expectMatchesFresh(hs, "footer grow 0")
    mutate(hs, [2, 1], "grow", 3)
    expectMatchesFresh(hs, "footer grow 3")
    mutate(hs, [1], "grow", 0)
    expectMatchesFresh(hs, "list grow 0")
  })

  it("toggling display none on and off", () => {
    const hs = harness(sample())
    mutate(hs, [1, 2], "display", C.DISPLAY_NONE)
    expectMatchesFresh(hs, "hide row")
    // Mutate inside the hidden subtree: must not be lost when it is shown again.
    mutate(hs, [1, 2, 0], "grow", 4)
    at(hs.root, [1, 2, 0]).text = { tw: 90, th: 12 }
    liveAt(hs.live, [1, 2, 0]).markDirty()
    expectMatchesFresh(hs, "mutate hidden")
    mutate(hs, [1, 2], "display", C.DISPLAY_FLEX)
    expectMatchesFresh(hs, "show row")
    mutate(hs, [1], "display", C.DISPLAY_NONE)
    expectMatchesFresh(hs, "hide list")
    mutate(hs, [1, 4], "h", 99)
    mutate(hs, [1], "display", C.DISPLAY_FLEX)
    expectMatchesFresh(hs, "show list")
  })

  it("nested dirty in two unrelated subtrees", () => {
    const hs = harness(sample())
    mutate(hs, [1, 1, 0], "grow", 2)
    mutate(hs, [2, 1], "w", 80)
    mutate(hs, [1, 4], "pad", 5)
    expectMatchesFresh(hs, "three dirty chains")
    mutate(hs, [1, 0], "h", 3)
    expectMatchesFresh(hs, "one more")
  })

  it("change then revert returns to the original layout", () => {
    const hs = harness(sample())
    const before = boxes(hs.live, hs.root)
    mutate(hs, [1, 2], "h", 55)
    mutate(hs, [1], "gap", 9)
    expectMatchesFresh(hs, "changed")
    mutate(hs, [1, 2], "h", 22)
    mutate(hs, [1], "gap", 3)
    expectMatchesFresh(hs, "reverted")
    expect(boxes(hs.live, hs.root)).toEqual(before)
  })

  it("whole-pixel shifts of fractional-phase subtrees keep Yoga edge rounding", () => {
    // Fractional gaps/percent widths put edges on sub-pixel phases; growing an
    // early sibling by a whole pixel shifts the later ones by an integer.
    const rows = Array.from({ length: 8 }, (_, i) =>
      spec({ w: "33.3%", h: 10.4 + (i % 3) * 0.5, pad: 0.5, children: [spec({ text: { tw: 17, th: 5 } })] }),
    )
    const hs = harness(spec({ w: 300, h: 200, gap: 0.5, children: rows }))
    expectMatchesFresh(hs)
    for (const h of [11.4, 12.4, 10.9, 12.5, 10.4]) {
      mutate(hs, [1], "h", h)
      expectMatchesFresh(hs, `h=${h}`)
    }
  })
})

// ---------------------------------------------------------------------------
// Minimal regressions (shrunk from the randomized seeds; each failed on the
// engine before the fixes described in UPSTREAM.md)
// ---------------------------------------------------------------------------

describe("regressions: reused layout must equal a fresh layout", () => {
  it("wrap: per-line state read after recursing into a nested wrap container (fresh layout)", () => {
    // W is a wrapping row: line 0 = [F], line 1 = [x, y] (F fills the row).
    // F contains a wrapping row H that itself breaks into TWO lines. Laying out
    // H used to overwrite the shared per-line scratch that W still read for the
    // length of its line 1, so the gap between x and y was dropped.
    const mk = (w: number, h: number, parent: Node, i: number): Node => {
      const n = Node.create()
      n.setWidth(w)
      n.setHeight(h)
      parent.insertChild(n, i)
      return n
    }
    const wrap = Node.create()
    wrap.setFlexDirection(C.FLEX_DIRECTION_ROW)
    wrap.setFlexWrap(C.WRAP_WRAP)
    wrap.setWidth(100)
    wrap.setGap(C.GUTTER_COLUMN, 5)
    const f = mk(100, 20, wrap, 0)
    const h = Node.create()
    h.setFlexDirection(C.FLEX_DIRECTION_ROW)
    h.setFlexWrap(C.WRAP_WRAP)
    h.setWidth(30)
    f.insertChild(h, 0)
    mk(20, 5, h, 0)
    mk(20, 5, h, 1)
    const x = mk(10, 10, wrap, 1)
    const y = mk(10, 10, wrap, 2)
    wrap.calculateLayout(100, 100)
    expect([x.getComputedLeft(), x.getComputedTop()]).toEqual([0, 20])
    expect([y.getComputedLeft(), y.getComputedTop()]).toEqual([15, 20])
  })

  it("wrap: re-dirtying a leaf under nested wrapping containers (incremental vs fresh)", () => {
    const H = spec({ h: "33.3%", wrap: 1, children: [spec({ margin: 1 }), spec({ margin: 2.5 })] })
    const F = spec({ h: 20.5, children: [spec(), H] })
    const W = spec({ wrap: 1, margin: 7.5, gap: 2, children: [F, spec(), spec()] })
    const Q = spec({ grow: 2, dir: C.FLEX_DIRECTION_ROW, children: [W] })
    const hs = harness(spec({ w: 400, h: 300, children: [spec({ children: [Q] })] }))
    expectMatchesFresh(hs)
    liveAt(hs.live, [0, 0, 0, 0, 0]).markDirty()
    expectMatchesFresh(hs, "redirty leaf")
  })

  it("fingerprint hit restores the child's own size, not the previous parent override", () => {
    // A (w 20.5) sits at absolute x = 7.5. As a column item its width is the
    // parent's cross-axis override round(20.5) = 21; as a row item the parent
    // does not override and A's own edge-rounded width is round(28) - round(7.5) = 20.
    // A's fingerprint is unchanged by the direction flip, so it is a hit.
    const hs = harness(spec({ w: 400, h: 300, children: [spec({ margin: 7.5, children: [spec({ w: 20.5, children: [spec()] })] })] }))
    expectMatchesFresh(hs)
    mutate(hs, [0], "dir", C.FLEX_DIRECTION_ROW)
    expectMatchesFresh(hs, "column -> row")
    mutate(hs, [0], "dir", C.FLEX_DIRECTION_COLUMN)
    expectMatchesFresh(hs, "row -> column")
  })

  it("absolute child: leaving and re-entering absolute mode with a reused subtree", () => {
    // Guards the absolute path of the hit logic (position comes from the
    // containing block's current pass; width/height from the node's own result).
    // Toggling `abs` also unsets the offsets: they would otherwise act as
    // relative-position offsets (that stale-offset mismatch was a test-harness
    // defect, not an engine one).
    const child = spec({ w: 20.5, abs: true, pad: 2, children: [spec({ h: 7.5, text: { tw: 40, th: 6 } }), spec({ grow: 1 })] })
    const hs = harness(spec({ w: 400, h: 300, pad: 3, margin: 2.5, children: [spec({ h: 10.5 }), child, spec({ h: 12 })] }))
    expectMatchesFresh(hs)
    mutate(hs, [0], "h", 11.5)
    expectMatchesFresh(hs, "sibling resize shifts the containing block content")
    mutate(hs, [1], "abs", false)
    expectMatchesFresh(hs, "abs -> relative")
    mutate(hs, [1], "abs", true)
    expectMatchesFresh(hs, "relative -> abs")
    mutate(hs, [], "pad", 5.5)
    expectMatchesFresh(hs, "containing block padding")
    mutate(hs, [], "justify", C.JUSTIFY_CENTER)
    expectMatchesFresh(hs, "containing block justify")
  })
})

// ---------------------------------------------------------------------------
// Seeded randomized differential test
// ---------------------------------------------------------------------------

function rng(seed: number): () => number {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

const pick = <T>(r: () => number, xs: readonly T[]): T => xs[Math.floor(r() * xs.length)]!

const DIMS: Dim[] = ["auto", "auto", 0, 5, 12, 20.5, 33, 47.25, 80, "25%", "50%", "33.3%", "100%"]
/** Probability that a generated/mutated node is absolutely positioned (set per run). */
let absProb = 0
const NUMS = [0, 0, 1, 2, 2.5, 4, 7.5]

function randomValue(r: () => number, key: PropKey): Spec[PropKey] {
  switch (key) {
    case "w":
    case "h":
      return pick(r, DIMS)
    case "grow":
      return pick(r, [0, 0, 1, 2, 0.5])
    case "shrink":
      return pick(r, [0, 1, 1, 2])
    case "dir":
      return pick(r, [0, 1, 2, 3])
    case "wrap":
      return pick(r, [0, 0, 1])
    case "alignItems":
      return pick(r, [C.ALIGN_STRETCH, C.ALIGN_FLEX_START, C.ALIGN_CENTER, C.ALIGN_FLEX_END])
    case "justify":
      return pick(r, [0, 1, 2, 3, 4, 5])
    case "pad":
    case "margin":
    case "gap":
      return pick(r, NUMS)
    case "display":
      return r() < 0.15 ? C.DISPLAY_NONE : C.DISPLAY_FLEX
    case "abs":
      return r() < absProb
  }
}

function randomSpec(r: () => number, depth: number): Spec {
  const s = spec()
  for (const k of PROP_KEYS) {
    if (r() < 0.5) (s as unknown as Record<string, unknown>)[k] = randomValue(r, k)
  }
  s.display = r() < 0.06 ? C.DISPLAY_NONE : C.DISPLAY_FLEX
  if (depth <= 0 || r() < 0.3) {
    if (r() < 0.6) s.text = { tw: 5 + Math.floor(r() * 80), th: 4 + Math.floor(r() * 10) }
  } else {
    const n = Math.floor(r() * 5)
    for (let i = 0; i < n; i++) s.children.push(randomSpec(r, depth - 1))
  }
  return s
}

function allPaths(s: Spec, p: number[] = [], out: number[][] = []): number[][] {
  out.push(p)
  s.children.forEach((c, i) => allPaths(c, [...p, i], out))
  return out
}

function randomStep(r: () => number, hs: Harness): void {
  const paths = allPaths(hs.root)
  const path = pick(r, paths)
  const target = at(hs.root, path)
  const roll = r()
  if (roll < 0.55) {
    const key = pick(r, PROP_KEYS)
    // The root keeps a definite size so the scenario stays meaningful.
    if (path.length === 0 && (key === "display" || key === "abs")) return
    mutate(hs, path, key, randomValue(r, key) as never)
  } else if (roll < 0.65 && target.text) {
    target.text = { tw: 5 + Math.floor(r() * 120), th: 4 + Math.floor(r() * 14) }
    liveAt(hs.live, path).markDirty()
  } else if (roll < 0.77 && !target.text) {
    const idx = Math.floor(r() * (target.children.length + 1))
    const child = randomSpec(r, 2)
    target.children.splice(idx, 0, child)
    liveAt(hs.live, path).insertChild(build(child), idx)
  } else if (roll < 0.87 && target.children.length > 0) {
    const idx = Math.floor(r() * target.children.length)
    target.children.splice(idx, 1)
    const live = liveAt(hs.live, path)
    live.removeChild(live.getChild(idx)!)
  } else if (roll < 0.93) {
    hs.size = { w: 150 + Math.floor(r() * 400) + (r() < 0.3 ? 0.5 : 0), h: 100 + Math.floor(r() * 300) }
  } else if (path.length > 0) {
    // revert-style: re-set the same value (must be a no-op for the result)
    const key = pick(r, PROP_KEYS)
    setProp(liveAt(hs.live, path), key, target[key] as never)
  }
}

/**
 * Every seed runs in two modes: without absolutely positioned nodes and with
 * ~10% of nodes absolute (containing-block / padding-box positioning). The same
 * seed in both modes yields a different tree, so they are independent cases.
 *
 * History: these seeds used to expose three pre-existing Flexily defects, see
 * the regression tests above and UPSTREAM.md: (1) a fingerprint hit kept the
 * parent's stale overrides in `layout.*`, (2) nested layouts clobbered the
 * per-line scratch arrays a parent still read, so a fresh layout depended on
 * which children were recomputed, (3) the test harness itself left stale
 * position offsets when toggling `abs` off.
 */
const SEEDS = Array.from({ length: 150 }, (_, i) => i + 1)

function runSeed(seed: number, abs: number, steps: number): void {
  absProb = abs
  const r = rng(seed * 7919)
  const root = randomSpec(r, 3)
  root.w = 400
  root.h = 300
  root.display = C.DISPLAY_FLEX
  root.abs = false
  const hs = harness(root)
  expectMatchesFresh(hs, `seed ${seed} initial`)
  for (let step = 0; step < steps; step++) {
    // Batches of 1-3 mutations between recomputes cover several dirty chains.
    const batch = 1 + Math.floor(r() * 3)
    for (let b = 0; b < batch; b++) randomStep(r, hs)
    expectMatchesFresh(hs, `seed ${seed} step ${step}`)
  }
}

describe("randomized differential: incremental vs fresh", () => {
  // Budget: the whole file runs in ~20 s. The plain mode is the stricter one
  // (most original failures only showed up after 250+ mutation batches), so it
  // gets the full 300 steps; the absolute-children mode runs every seed for 150.
  for (const [name, abs, steps] of [
    ["no absolute children", 0, 300],
    ["with absolute children", 0.1, 150],
  ] as const) {
    describe(name, () => {
      for (const seed of SEEDS) it(`seed ${seed}`, () => runSeed(seed, abs, steps))
    })
  }
})


// ---------------------------------------------------------------------------
// Structural-mutation stress: bulk insert / remove / reorder / re-parent,
// interleaved with style mutations and grid containers appearing/disappearing,
// always compared against a freshly built tree.
// ---------------------------------------------------------------------------

type Order = "front" | "back" | "middle" | "random"

function orderedIndex(r: () => number, order: Order, len: number, inserting: boolean): number {
  const max = inserting ? len : len - 1
  switch (order) {
    case "front":
      return 0
    case "back":
      return max
    case "middle":
      return Math.floor(max / 2)
    case "random":
      return Math.floor(r() * (max + 1))
  }
}

function insertSpecAt(hs: Harness, path: number[], idx: number, child: Spec): void {
  at(hs.root, path).children.splice(idx, 0, child)
  liveAt(hs.live, path).insertChild(build(child), idx)
}

function removeSpecAt(hs: Harness, path: number[], idx: number): void {
  at(hs.root, path).children.splice(idx, 1)
  const live = liveAt(hs.live, path)
  live.removeChild(live.getChild(idx)!)
}

/** Move the node at `from` under the container at `to` (index `idx`, clamped after detaching), keeping the live node. */
function moveNode(hs: Harness, from: number[], to: number[], idx: number): void {
  const parentPath = from.slice(0, -1)
  const childIdx = from[from.length - 1]!
  // `to` is addressed before the move; re-address it after the old parent loses the child.
  const toAfter = to.slice()
  if (parentPath.length <= toAfter.length && parentPath.every((v, i) => v === toAfter[i]) && toAfter.length > parentPath.length) {
    if (toAfter[parentPath.length]! > childIdx) toAfter[parentPath.length]!--
  }
  const liveChild = liveAt(hs.live, from)
  const liveTarget = liveAt(hs.live, to)
  const specChild = at(hs.root, parentPath).children.splice(childIdx, 1)[0]!
  const target = at(hs.root, toAfter)
  const clamped = Math.max(0, Math.min(idx, target.children.length))
  target.children.splice(clamped, 0, specChild)
  liveTarget.insertChild(liveChild, idx) // detaches from the old parent first, then clamps like the spec
}

function structuralStep(r: () => number, hs: Harness, gridProb: number): void {
  const paths = allPaths(hs.root)
  const containers = paths.filter((p) => !at(hs.root, p).text)
  // Prefer the wide parents so lists stay long enough for shifts to matter.
  const container = r() < 0.6 ? [] : pick(r, containers)
  const target = at(hs.root, container)
  const order = pick(r, ["front", "back", "middle", "random"] as const)
  const roll = r()
  if (roll < 0.26) {
    const n = 1 + Math.floor(r() * 6)
    for (let i = 0; i < n; i++) insertSpecAt(hs, container, orderedIndex(r, order, target.children.length, true), randomSpec(r, 1))
  } else if (roll < 0.5) {
    const n = 1 + Math.floor(r() * 6)
    for (let i = 0; i < n && target.children.length > 0; i++) removeSpecAt(hs, container, orderedIndex(r, order, target.children.length, false))
  } else if (roll < 0.62) {
    // reorder inside one parent
    if (target.children.length > 1) {
      const from = [...container, Math.floor(r() * target.children.length)]
      moveNode(hs, from, container, orderedIndex(r, order, target.children.length - 1, true))
    }
  } else if (roll < 0.72) {
    // re-parent a random non-root node under a container outside its own subtree
    const movable = paths.filter((p) => p.length > 0)
    if (movable.length === 0) return
    const from = pick(r, movable)
    const dest = pick(r, containers.filter((p) => !(p.length >= from.length && from.every((v, i) => v === p[i]))))
    const destLen = at(hs.root, dest).children.length
    moveNode(hs, from, dest, orderedIndex(r, order, destLen, true))
  } else if (roll < 0.9) {
    const path = pick(r, paths)
    const key = pick(r, PROP_KEYS)
    if (path.length === 0 && (key === "display" || key === "abs")) return
    mutate(hs, path, key, randomValue(r, key) as never)
  } else if (roll < 0.95 && gridProb > 0) {
    const path = pick(r, containers)
    const spec = at(hs.root, path)
    spec.grid = !spec.grid
    liveAt(hs.live, path).setLayoutMode(spec.grid ? "grid" : "flex")
  } else {
    hs.size = { w: 150 + Math.floor(r() * 400), h: 100 + Math.floor(r() * 300) }
  }
}

function runStructuralSeed(seed: number, gridProb: number, steps: number): void {
  absProb = 0.08
  const r = rng(seed * 104729)
  const root = spec({ w: 400, h: 300, dir: pick(r, [0, 0, 1, 2, 3]), wrap: pick(r, [0, 1]), gap: pick(r, NUMS) })
  const n = 12 + Math.floor(r() * 20)
  for (let i = 0; i < n; i++) root.children.push(randomSpec(r, 1))
  if (gridProb > 0) {
    for (const c of root.children) if (!c.text && r() < gridProb) c.grid = true
    if (r() < 0.3) root.grid = true
  }
  const hs = harness(root)
  expectMatchesFresh(hs, `structural seed ${seed} initial`)
  for (let step = 0; step < steps; step++) {
    const batch = 1 + Math.floor(r() * 3)
    for (let b = 0; b < batch; b++) structuralStep(r, hs, gridProb)
    expectMatchesFresh(hs, `structural seed ${seed} step ${step}`)
  }
}

describe("structural mutation stress: incremental vs fresh", () => {
  const rows = (n: number) =>
    Array.from({ length: n }, (_, i) =>
      spec({ h: 10.4 + (i % 4) * 0.7, pad: 0.5, grow: i % 7 === 0 ? 1 : 0, children: i % 2 ? [spec({ text: { tw: 17 + i, th: 5 } })] : [] }),
    )
  const listHarness = (n: number, over: Partial<Spec> = {}) => harness(spec({ w: 300, h: 200, gap: 0.5, children: rows(n), ...over }))
  const newRow = (i: number) => spec({ h: 9.5 + (i % 3), grow: i % 5 === 0 ? 2 : 0, children: [spec({ text: { tw: 30, th: 6 } })] })

  for (const order of ["front", "back", "middle", "random"] as const) {
    it(`bulk insert at ${order}, then bulk remove ${order}-first`, () => {
      const r = rng(order.length * 31)
      const hs = listHarness(24)
      for (let i = 0; i < 20; i++) {
        insertSpecAt(hs, [], orderedIndex(r, order, hs.root.children.length, true), newRow(i))
        if (i % 3 === 0) expectMatchesFresh(hs, `${order} insert ${i}`)
      }
      expectMatchesFresh(hs, `${order} inserted`)
      for (let i = 0; i < 30; i++) {
        removeSpecAt(hs, [], orderedIndex(r, order, hs.root.children.length, false))
        if (i % 4 === 0) expectMatchesFresh(hs, `${order} remove ${i}`)
      }
      expectMatchesFresh(hs, `${order} removed`)
    })
  }

  it("remove everything front-first then back-first, recomputing at every step", () => {
    for (const order of ["front", "back"] as const) {
      const hs = listHarness(16, { dir: C.FLEX_DIRECTION_ROW, wrap: C.WRAP_WRAP })
      while (hs.root.children.length > 0) {
        removeSpecAt(hs, [], order === "front" ? 0 : hs.root.children.length - 1)
        expectMatchesFresh(hs, `${order}-first, ${hs.root.children.length} left`)
      }
      for (let i = 0; i < 6; i++) {
        insertSpecAt(hs, [], 0, newRow(i))
        expectMatchesFresh(hs, `${order} refill ${i}`)
      }
    }
  })

  it("reorder: move children within and between parents", () => {
    const hs = harness(spec({ w: 300, h: 200, children: [spec({ children: rows(10) }), spec({ children: rows(6) }), spec({ h: 20 })] }))
    expectMatchesFresh(hs)
    moveNode(hs, [0, 0], [0], 9)
    expectMatchesFresh(hs, "first to last")
    moveNode(hs, [0, 9], [0], 0)
    expectMatchesFresh(hs, "last to first")
    moveNode(hs, [0, 3], [1], 2)
    expectMatchesFresh(hs, "into sibling list")
    moveNode(hs, [1, 0], [0], 5)
    expectMatchesFresh(hs, "back to first list")
    moveNode(hs, [2], [0], 0)
    expectMatchesFresh(hs, "container before its siblings, into a list")
    mutate(hs, [0, 0], "h", 31)
    expectMatchesFresh(hs, "style change after reorder")
  })

  it("grid containers and grid children appear and disappear", () => {
    const hs = harness(spec({ w: 300, h: 200, children: [spec({ children: rows(6) }), spec({ children: rows(4) }), spec({ h: 20 })] }))
    expectMatchesFresh(hs)
    const steps: [number[], boolean][] = [[[0], true], [[1], true], [[0], false], [[1], false]]
    for (const [path, on] of steps) {
      at(hs.root, path).grid = on
      liveAt(hs.live, path).setLayoutMode(on ? "grid" : "flex")
      expectMatchesFresh(hs, `grid ${on} at ${path}`)
      insertSpecAt(hs, path, 1, newRow(path[0]!))
      expectMatchesFresh(hs, `insert into ${on ? "grid" : "flex"}`)
      removeSpecAt(hs, path, 0)
      expectMatchesFresh(hs, `remove from ${on ? "grid" : "flex"}`)
    }
    // A grid container inserted into / removed from a list
    const g = spec({ grid: true, children: rows(3) })
    insertSpecAt(hs, [0], 2, g)
    expectMatchesFresh(hs, "insert grid container")
    removeSpecAt(hs, [0], 2)
    expectMatchesFresh(hs, "remove grid container")
  })

  for (const [name, gridProb, steps] of [
    ["flex only", 0, 120],
    ["with grid containers", 0.15, 80],
  ] as const) {
    describe(name, () => {
      for (let seed = 1; seed <= 40; seed++) it(`seed ${seed}`, () => runStructuralSeed(seed, gridProb, steps))
    })
  }
})
