/**
 * Differential tests for the one-dirty-child pass (layout-zero.ts, "incremental
 * child pass").
 *
 * A flex container whose last pass left per-child records revisits only the
 * children that turned dirty and moves the siblings after them by the change in
 * main-axis extent instead of recomputing them. The contract is exact: after any
 * mutation sequence the retained tree must hold, for every visible node and
 * every field, the SAME numbers (Object.is) as a from-scratch layout of an
 * identical fresh tree.
 *
 * Seeded random trees cover the gated fast path (nowrap / flex-start / nothing
 * flexing / integer sizes) and everything that must fall back: wrap, grow and
 * shrink, every justify-content, align-content, gaps, reverse directions, baseline
 * alignment, percent sizes, min/max, flex-basis, auto margins, absolute and hidden
 * children, fractional sizes, RTL, text that depends on the available width.
 */
import { describe, expect, it } from "bun:test"
import * as C from "./constants.js"
import { Node } from "./node-zero.js"
import { layoutIncrementalPasses, layoutNodeCalls } from "./layout-stats.js"

type Dim = number | "auto" | `${number}%`

interface Spec {
  w: Dim
  h: Dim
  minW?: number
  maxW?: number
  minH?: number
  maxH?: number
  grow: number
  shrink: number
  basis?: number
  dir: number
  wrap: number
  justify: number
  alignItems: number
  alignSelf: number
  alignContent: number
  gap: number
  pad: number
  margin: number
  /** 0 none, 1 left auto, 2 top auto, 3 right auto, 4 bottom auto. */
  mAuto: number
  display: number
  abs: boolean
  text?: { tw: number; th: number }
  children: Spec[]
}

function spec(over: Partial<Spec> = {}): Spec {
  return {
    w: "auto",
    h: "auto",
    grow: 0,
    shrink: 0,
    dir: C.FLEX_DIRECTION_COLUMN,
    wrap: C.WRAP_NO_WRAP,
    justify: C.JUSTIFY_FLEX_START,
    alignItems: C.ALIGN_STRETCH,
    alignSelf: C.ALIGN_AUTO,
    alignContent: C.ALIGN_FLEX_START,
    gap: 0,
    pad: 0,
    margin: 0,
    mAuto: 0,
    display: C.DISPLAY_FLEX,
    abs: false,
    children: [],
    ...over,
  }
}

type PropKey = Exclude<keyof Spec, "children" | "text">

function dim(node: Node, axis: "w" | "h", v: Dim): void {
  if (v === "auto") return axis === "w" ? node.setWidthAuto() : node.setHeightAuto()
  if (typeof v === "string") {
    const pct = Number.parseFloat(v)
    return axis === "w" ? node.setWidthPercent(pct) : node.setHeightPercent(pct)
  }
  return axis === "w" ? node.setWidth(v) : node.setHeight(v)
}

/** The single place that maps a spec property to Node setters. */
function setProp(node: Node, key: PropKey, s: Spec): void {
  switch (key) {
    case "w":
    case "h":
      return dim(node, key, s[key])
    case "minW":
      return void (s.minW !== undefined && node.setMinWidth(s.minW))
    case "maxW":
      return void (s.maxW !== undefined && node.setMaxWidth(s.maxW))
    case "minH":
      return void (s.minH !== undefined && node.setMinHeight(s.minH))
    case "maxH":
      return void (s.maxH !== undefined && node.setMaxHeight(s.maxH))
    case "grow":
      return node.setFlexGrow(s.grow)
    case "shrink":
      return node.setFlexShrink(s.shrink)
    case "basis":
      return void (s.basis !== undefined && node.setFlexBasis(s.basis))
    case "dir":
      return node.setFlexDirection(s.dir)
    case "wrap":
      return node.setFlexWrap(s.wrap)
    case "justify":
      return node.setJustifyContent(s.justify)
    case "alignItems":
      return node.setAlignItems(s.alignItems)
    case "alignSelf":
      return node.setAlignSelf(s.alignSelf)
    case "alignContent":
      return node.setAlignContent(s.alignContent)
    case "gap":
      return node.setGap(C.GUTTER_ALL, s.gap)
    case "pad":
      return node.setPadding(C.EDGE_ALL, s.pad)
    case "margin":
    case "mAuto": {
      node.setMargin(C.EDGE_ALL, s.margin)
      if (s.mAuto === 1) node.setMarginAuto(C.EDGE_LEFT)
      if (s.mAuto === 2) node.setMarginAuto(C.EDGE_TOP)
      if (s.mAuto === 3) node.setMarginAuto(C.EDGE_RIGHT)
      if (s.mAuto === 4) node.setMarginAuto(C.EDGE_BOTTOM)
      return
    }
    case "display":
      return node.setDisplay(s.display)
    case "abs":
      node.setPositionType(s.abs ? C.POSITION_TYPE_ABSOLUTE : C.POSITION_TYPE_RELATIVE)
      node.setPosition(C.EDGE_LEFT, s.abs ? 2 : NaN)
      node.setPosition(C.EDGE_TOP, s.abs ? 3 : NaN)
      return
  }
}

const PROP_KEYS: PropKey[] = [
  "w", "h", "minW", "maxW", "minH", "maxH", "grow", "shrink", "basis", "dir", "wrap", "justify",
  "alignItems", "alignSelf", "alignContent", "gap", "pad", "margin", "display", "abs",
]

function build(s: Spec): Node {
  const node = Node.create()
  for (const k of PROP_KEYS) setProp(node, k, s)
  if (s.mAuto) setProp(node, "mAuto", s)
  if (s.text) {
    // Reads the spec lazily so a text mutation only needs markDirty().
    node.setMeasureFunc((w) => {
      const t = s.text!
      const lines = Number.isFinite(w) && w > 0 ? Math.max(1, Math.ceil(t.tw / w)) : 1
      return { width: Number.isFinite(w) ? Math.min(t.tw, w) : t.tw, height: t.th * lines }
    })
  }
  s.children.forEach((c, i) => node.insertChild(build(c), i))
  return node
}

function clone(s: Spec): Spec {
  return { ...s, text: s.text ? { ...s.text } : undefined, children: s.children.map(clone) }
}

interface Box { l: number; t: number; w: number; h: number }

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

// ---------------------------------------------------------------------------
// Seeded PRNG and generators
// ---------------------------------------------------------------------------

function mulberry32(seed: number): () => number {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

interface Rng {
  next: () => number
  int: (n: number) => number
  chance: (p: number) => boolean
  pick: <T>(xs: readonly T[]) => T
}

function rng(seed: number): Rng {
  const next = mulberry32(seed)
  const int = (n: number) => Math.floor(next() * n)
  return { next, int, chance: (p) => next() < p, pick: (xs) => xs[int(xs.length)]! }
}

const DIRS = [C.FLEX_DIRECTION_COLUMN, C.FLEX_DIRECTION_ROW, C.FLEX_DIRECTION_COLUMN_REVERSE, C.FLEX_DIRECTION_ROW_REVERSE]
const JUSTIFIES = [
  C.JUSTIFY_FLEX_START, C.JUSTIFY_CENTER, C.JUSTIFY_FLEX_END, C.JUSTIFY_SPACE_BETWEEN, C.JUSTIFY_SPACE_AROUND,
  C.JUSTIFY_SPACE_EVENLY,
]
const ALIGNS = [C.ALIGN_STRETCH, C.ALIGN_FLEX_START, C.ALIGN_CENTER, C.ALIGN_FLEX_END, C.ALIGN_BASELINE]
const ALIGN_CONTENTS = [
  C.ALIGN_FLEX_START, C.ALIGN_STRETCH, C.ALIGN_SPACE_BETWEEN, C.ALIGN_CENTER, C.ALIGN_FLEX_END, C.ALIGN_SPACE_AROUND,
  C.ALIGN_SPACE_EVENLY,
]

function randomDim(r: Rng, wild: boolean): Dim {
  const k = r.int(10)
  if (k < 5) return r.int(60) + 4
  if (k < 7) return "auto"
  if (k < 8) return `${(r.int(10) + 1) * 10}%`
  return wild ? r.int(600) / 10 + 4 : r.int(60) + 4
}

function maybeLimits(r: Rng, s: Spec): void {
  if (r.chance(0.12)) s.minW = r.int(40)
  if (r.chance(0.12)) s.maxW = r.int(80) + 20
  if (r.chance(0.12)) s.minH = r.int(40)
  if (r.chance(0.12)) s.maxH = r.int(80) + 20
}

/** A child of a list: box with a text leaf, plain box, text leaf, or small subtree. */
function genItem(r: Rng, wild: boolean, depth: number, tame = false): Spec {
  if (tame) {
    // Integer point sizes, no direct text leaf: shapes the gated fast path serves.
    const row = spec({
      w: r.chance(0.5) ? "100%" : r.int(60) + 4,
      h: r.int(50) + 4,
      pad: r.chance(0.3) ? r.int(8) : 0,
      margin: r.chance(0.2) ? r.int(5) : 0,
      dir: r.pick([C.FLEX_DIRECTION_COLUMN, C.FLEX_DIRECTION_ROW]),
    })
    if (r.chance(0.7)) row.children = [spec({ text: { tw: r.int(200) + 10, th: r.int(12) + 6 }, grow: r.chance(0.3) ? 1 : 0 })]
    else if (depth > 0 && r.chance(0.5)) row.children = Array.from({ length: 1 + r.int(3) }, () => genItem(r, false, depth - 1, true))
    return row
  }
  const k = r.int(10)
  const base = spec({
    w: randomDim(r, wild),
    h: randomDim(r, wild),
    pad: r.chance(0.3) ? r.int(8) : 0,
    margin: r.chance(0.2) ? r.int(5) : 0,
    dir: r.pick(DIRS),
  })
  if (wild) {
    base.grow = r.chance(0.2) ? r.int(3) : 0
    base.shrink = r.chance(0.25) ? r.int(3) : 0
    if (r.chance(0.1)) base.basis = r.int(50)
    if (r.chance(0.15)) base.alignSelf = r.pick(ALIGNS)
    if (r.chance(0.08)) base.mAuto = 1 + r.int(4)
    if (r.chance(0.06)) base.display = C.DISPLAY_NONE
    if (r.chance(0.07)) base.abs = true
    maybeLimits(r, base)
  }
  if (k < 4) {
    base.children = [spec({ text: { tw: r.int(200) + 10, th: r.int(12) + 6 }, grow: wild && r.chance(0.3) ? 1 : 0 })]
  } else if (k < 5) {
    base.text = { tw: r.int(200) + 10, th: r.int(12) + 6 }
  } else if (k < 7 && depth > 0) {
    base.children = Array.from({ length: 1 + r.int(4) }, () => genItem(r, wild, depth - 1))
  }
  return base
}

/** Container knobs. `eligible` biases toward the gated fast path; the rest is the general case. */
function genContainer(r: Rng, eligible: boolean, depth: number): Spec {
  const wild = !eligible
  const count = eligible ? 3 + r.int(30) : 1 + r.int(14)
  const s = spec({
    w: eligible ? (r.chance(0.5) ? "100%" : "auto") : randomDim(r, wild),
    h: eligible ? (r.chance(0.5) ? "auto" : 120 + r.int(200)) : randomDim(r, wild),
    dir: eligible ? r.pick([C.FLEX_DIRECTION_COLUMN, C.FLEX_DIRECTION_ROW]) : r.pick(DIRS),
    gap: r.chance(0.5) ? r.int(6) : 0,
    pad: r.chance(0.3) ? r.int(8) : 0,
    margin: r.chance(0.2) ? r.int(4) : 0,
    alignItems: eligible ? r.pick([C.ALIGN_STRETCH, C.ALIGN_FLEX_START, C.ALIGN_CENTER]) : r.pick(ALIGNS),
  })
  if (!eligible) {
    s.wrap = r.pick([C.WRAP_NO_WRAP, C.WRAP_WRAP, C.WRAP_WRAP_REVERSE])
    s.justify = r.pick(JUSTIFIES)
    s.alignContent = r.pick(ALIGN_CONTENTS)
    if (r.chance(0.5)) s.gap = r.int(6) + r.int(2) / 2
    s.grow = r.chance(0.3) ? 1 : 0
    maybeLimits(r, s)
  }
  const tame = eligible && r.chance(0.85)
  s.children = Array.from({ length: count }, () => genItem(r, wild && r.chance(0.7), depth, tame))
  return s
}

function genTree(r: Rng): Spec {
  if (r.chance(0.2)) {
    // The container is the root with auto main size: its own size comes from the used-main aggregate.
    const c = genContainer(r, true, 1)
    c.w = c.dir === C.FLEX_DIRECTION_ROW ? "auto" : 400
    c.h = c.dir === C.FLEX_DIRECTION_ROW ? 300 : "auto"
    return c
  }
  const eligible = r.chance(0.6)
  const n = 1 + r.int(3)
  const root = spec({ w: 400, h: 300, dir: r.chance(0.8) ? C.FLEX_DIRECTION_COLUMN : C.FLEX_DIRECTION_ROW, pad: r.chance(0.3) ? 4 : 0 })
  root.children = Array.from({ length: n }, (_, i) => {
    const c = genContainer(r, eligible && i === 0 ? true : r.chance(0.3), 1)
    if (i === 0 && eligible) c.alignSelf = C.ALIGN_STRETCH
    return c
  })
  return root
}

// ---------------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------------

function paths(s: Spec, prefix: number[] = [], out: number[][] = []): number[][] {
  out.push(prefix)
  s.children.forEach((c, i) => paths(c, [...prefix, i], out))
  return out
}

function at(s: Spec, path: number[]): Spec {
  return path.reduce((cur, i) => cur.children[i]!, s)
}
function liveAt(n: Node, path: number[]): Node {
  return path.reduce((cur, i) => cur.getChild(i)!, n)
}

interface Harness {
  root: Spec
  live: Node
  size: { w: number; h: number }
  dirTag: number
}

function mutateProp<K extends PropKey>(hs: Harness, path: number[], key: K, v: Spec[K]): void {
  const s = at(hs.root, path)
  s[key] = v
  setProp(liveAt(hs.live, path), key, s)
}

function pickNode(r: Rng, hs: Harness): number[] {
  const all = paths(hs.root).filter((p) => p.length > 0)
  if (all.length === 0) return []
  // Bias toward direct children of containers with many children: the shape the fast path serves.
  if (r.chance(0.55)) {
    const lists = paths(hs.root).filter((p) => at(hs.root, p).children.length >= 3)
    if (lists.length > 0) {
      const list = r.pick(lists)
      const parent = at(hs.root, list)
      return [...list, r.int(parent.children.length)]
    }
  }
  return r.pick(all)
}

function applyMutation(r: Rng, hs: Harness): void {
  const kind = r.int(26)
  const path = pickNode(r, hs)
  if (path.length === 0) return
  const s = at(hs.root, path)
  const live = liveAt(hs.live, path)
  if (kind < 6) {
    // Main/cross size of an item: the headline case.
    const v = r.chance(0.85) ? r.int(70) + 3 : r.int(700) / 10 + 3
    mutateProp(hs, path, r.chance(0.5) ? "h" : "w", v)
  } else if (kind < 9) {
    // Text content (width-dependent wrapping) changes, size may or may not change.
    const target = paths(hs.root).filter((p) => at(hs.root, p).text)
    if (target.length === 0) return
    const tp = r.pick(target)
    at(hs.root, tp).text = { tw: r.int(220) + 10, th: r.chance(0.5) ? at(hs.root, tp).text!.th : r.int(12) + 6 }
    liveAt(hs.live, tp).markDirty()
  } else if (kind < 11) {
    live.markDirty() // dirty but nothing changed
  } else if (kind < 12) {
    mutateProp(hs, path, "pad", r.chance(0.8) ? r.int(8) : r.int(40) / 10)
  } else if (kind < 13) {
    mutateProp(hs, path, "margin", r.chance(0.8) ? r.int(6) : r.int(30) / 10)
  } else if (kind < 14) {
    mutateProp(hs, path, "grow", r.int(3))
  } else if (kind < 15) {
    mutateProp(hs, path, "shrink", r.int(3))
  } else if (kind < 16) {
    mutateProp(hs, path, "display", r.chance(0.5) ? C.DISPLAY_NONE : C.DISPLAY_FLEX)
  } else if (kind < 17) {
    mutateProp(hs, path, "abs", r.chance(0.5))
  } else if (kind < 18) {
    mutateProp(hs, path, "alignSelf", r.chance(0.5) ? C.ALIGN_AUTO : r.pick(ALIGNS))
  } else if (kind < 19) {
    s.mAuto = r.int(5)
    mutateProp(hs, path, "mAuto", s.mAuto)
  } else if (kind < 20) {
    const d = r.pick(["minW", "maxW", "minH", "maxH"] as const)
    mutateProp(hs, path, d, r.int(90))
  } else if (kind < 21) {
    mutateProp(hs, path, "basis", r.int(60))
  } else if (kind < 22 && s.children.length > 0) {
    // Container knobs.
    const k = r.int(7)
    if (k === 0) mutateProp(hs, path, "justify", r.pick(JUSTIFIES))
    else if (k === 1) mutateProp(hs, path, "wrap", r.pick([C.WRAP_NO_WRAP, C.WRAP_WRAP, C.WRAP_WRAP_REVERSE]))
    else if (k === 2) mutateProp(hs, path, "dir", r.pick(DIRS))
    else if (k === 3) mutateProp(hs, path, "alignItems", r.pick(ALIGNS))
    else if (k === 4) mutateProp(hs, path, "alignContent", r.pick(ALIGN_CONTENTS))
    else if (k === 5) mutateProp(hs, path, "gap", r.chance(0.8) ? r.int(8) : r.int(40) / 10)
    else mutateProp(hs, path, "pad", r.int(8))
  } else if (kind < 24 && s.children.length > 0) {
    // Structure: insert or remove a child.
    const idx = r.int(s.children.length + 1)
    if (r.chance(0.6) || s.children.length < 2) {
      const child = genItem(r, r.chance(0.3), 1)
      s.children.splice(idx, 0, child)
      live.insertChild(build(child), idx)
    } else {
      const rm = r.int(s.children.length)
      s.children.splice(rm, 1)
      live.removeChild(live.getChild(rm)!)
    }
  } else if (kind < 25) {
    hs.size = { w: 300 + r.int(200), h: 200 + r.int(200) }
  } else {
    hs.dirTag = hs.dirTag === C.DIRECTION_LTR ? C.DIRECTION_RTL : C.DIRECTION_LTR
  }
}

function describe1(root: Spec, target: number): string {
  let n = 0
  const hit: { chain: Spec[] } = { chain: [] }
  let found = false
  const walk = (s: Spec, chain: Spec[]): void => {
    if (found) return
    if (n++ === target) return void ((found = true), (hit.chain = [...chain, s]))
    if (s.display === C.DISPLAY_NONE) return
    for (const c of s.children) {
      if (c.display === C.DISPLAY_NONE) {
        if (n++ === target) return void ((found = true), (hit.chain = [...chain, s, c]))
        continue
      }
      walk(c, [...chain, s])
    }
  }
  walk(root, [])
  return JSON.stringify(hit.chain.map((x) => ({ ...x, children: x.children.length })))
}

function compare(hs: Harness, label: string): number {
  hs.live.calculateLayout(hs.size.w, hs.size.h, hs.dirTag)
  const passes = layoutIncrementalPasses
  const fresh = build(clone(hs.root))
  fresh.calculateLayout(hs.size.w, hs.size.h, hs.dirTag)
  const a = boxes(hs.live, hs.root)
  const b = boxes(fresh, hs.root)
  if (a.length !== b.length) throw new Error(`${label}: node count ${a.length} != ${b.length}`)
  for (let i = 0; i < a.length; i++) {
    const x = a[i]!
    const y = b[i]!
    if (!Object.is(x.l, y.l) || !Object.is(x.t, y.t) || !Object.is(x.w, y.w) || !Object.is(x.h, y.h)) {
      throw new Error(`${label} node #${i} ${describe1(hs.root, i)}: incremental ${JSON.stringify(x)} != fresh ${JSON.stringify(y)}`)
    }
  }
  return passes
}

/**
 * Run `seeds` random trees, `steps` mutation rounds each (1-3 mutations per
 * round, so several dirty children of one container are exercised too).
 * Returns how many container passes took the one-dirty-child path.
 */
function runSeeds(from: number, seeds: number, steps: number): number {
  let incremental = 0
  for (let seed = from; seed < from + seeds; seed++) {
    const r = rng(seed * 7919 + 13)
    const root = genTree(r)
    const hs: Harness = { root, live: build(root), size: { w: 400, h: 300 }, dirTag: C.DIRECTION_LTR }
    hs.live.calculateLayout(400, 300, hs.dirTag)
    for (let step = 0; step < steps; step++) {
      const burst = 1 + (r.chance(0.3) ? r.int(3) : 0)
      for (let m = 0; m < burst; m++) applyMutation(r, hs)
      incremental += compare(hs, `seed ${seed} step ${step}`)
    }
  }
  return incremental
}

describe("one-dirty-child pass equals fresh layout", () => {
  it("random trees, random mutations (general + gated shapes)", () => {
    const passes = runSeeds(1, 1500, 8)
    // The fast path must actually be exercised, or the comparison proves nothing.
    expect(passes).toBeGreaterThan(3000)
  })

  it("more seeds, longer sequences", () => {
    const passes = runSeeds(10_001, 600, 20)
    expect(passes).toBeGreaterThan(2000)
  })

  it("touches only the dirty child's path, not its siblings", () => {
    const rows = 4000
    const list = spec({ h: 200, gap: 4, children: Array.from({ length: rows }, () => spec({ h: 30, pad: 6, children: [spec({ text: { tw: 80, th: 10 } })] })) })
    const root = spec({ w: 400, h: 300, children: [list] })
    const hs: Harness = { root, live: build(root), size: { w: 400, h: 300 }, dirTag: C.DIRECTION_LTR }
    hs.live.calculateLayout(400, 300)

    const first = 7
    for (const [name, apply] of [
      ["no change", () => liveAt(hs.live, [0, first]).markDirty()],
      ["size unchanged after remeasure", () => {
        at(root, [0, first, 0]).text = { tw: 90, th: 10 }
        liveAt(hs.live, [0, first, 0]).markDirty()
      }],
      ["main size changes", () => mutateProp(hs, [0, first], "h", 54)],
      ["main size changes back", () => mutateProp(hs, [0, first], "h", 30)],
    ] as const) {
      apply()
      hs.live.calculateLayout(400, 300)
      // root, list, the row and its text, plus a handful of bookkeeping calls: nowhere near `rows`.
      expect(layoutNodeCalls).toBeLessThan(20)
      expect(layoutIncrementalPasses).toBeGreaterThan(0)
      compare(hs, name)
    }
    // Last and first child, and two dirty children at once.
    mutateProp(hs, [0, rows - 1], "h", 11)
    hs.live.calculateLayout(400, 300)
    expect(layoutNodeCalls).toBeLessThan(20)
    compare(hs, "last child")
    mutateProp(hs, [0, 0], "h", 12)
    mutateProp(hs, [0, 2000], "h", 13)
    mutateProp(hs, [0, 2001], "h", 14)
    hs.live.calculateLayout(400, 300)
    expect(layoutNodeCalls).toBeLessThan(40)
    compare(hs, "three dirty children")
  })

  it("falls back to the full pass when a precondition does not hold", () => {
    const row = () => spec({ h: 30, children: [spec({ text: { tw: 80, th: 10 } })] })
    const cases: Array<[string, (l: Spec) => void]> = [
      ["wrap", (l) => (l.wrap = C.WRAP_WRAP)],
      ["justify center", (l) => (l.justify = C.JUSTIFY_CENTER)],
      ["align-content center", (l) => (l.alignContent = C.ALIGN_CENTER)],
      ["reverse", (l) => (l.dir = C.FLEX_DIRECTION_COLUMN_REVERSE)],
      ["grow child", (l) => (l.children[3]!.grow = 1)],
      ["shrink child", (l) => (l.children[3]!.shrink = 1)],
      ["fractional gap", (l) => (l.gap = 2.5)],
      ["fractional child", (l) => (l.children[3]!.h = 30.5)],
      ["absolute child", (l) => (l.children[3]!.abs = true)],
      ["hidden child", (l) => (l.children[3]!.display = C.DISPLAY_NONE)],
      ["baseline child", (l) => (l.children[3]!.alignSelf = C.ALIGN_BASELINE)],
      ["auto margin", (l) => (l.children[3]!.mAuto = 2)],
    ]
    for (const [name, tweak] of cases) {
      const list = spec({ h: 200, gap: 4, children: Array.from({ length: 12 }, row) })
      tweak(list)
      const root = spec({ w: 400, h: 300, children: [list] })
      const hs: Harness = { root, live: build(root), size: { w: 400, h: 300 }, dirTag: C.DIRECTION_LTR }
      hs.live.calculateLayout(400, 300)
      mutateProp(hs, [0, 5], "h", 44)
      compare(hs, name)
      mutateProp(hs, [0, 5], "h", 30)
      compare(hs, `${name} back`)
    }
  })
})
