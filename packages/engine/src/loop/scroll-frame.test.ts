/**
 * Scroll frames must be indistinguishable from frames that recompute everything.
 *
 * Differential harness: the same seeded script of scroll / layout / structure /
 * prop / pointer steps runs twice on a real render loop with a recording
 * backend.
 *   - "scroll"    : frames run as the engine schedules them (scroll-only frames
 *                   may reuse retained scroll-container bookkeeping).
 *   - "reference" : every frame is preceded by a global layout-dirty mark, which
 *                   forces the complete layout + traversal path.
 * After every step both runs must agree on: each node's content-space rect and
 * effective (scrolled) rect, traversal-assigned scroll container / layer / depth,
 * the ordered render commands of every painted layer, the damage rects handed to
 * the backend, scroll handle geometry (content size / viewport) and the pointer
 * hit-test (hover) result over a grid of points.
 */

import { afterEach, describe, expect, test } from "bun:test"
import { resetCompositorPathState, resetFrameTracking } from "../animation/compositor-path"
import { createRenderLoop, setFrameProfileSink } from "./loop"
import { markDirty, markLayoutDirty, onGlobalDirty, onGlobalLayoutDirty } from "../reconciler/dirty"
import { bindLoop, unbindLoop } from "../reconciler/pointer"
import { createElement, insertNode, setProp, solidCreateTextNode } from "../reconciler/reconciler"
import { getEffectivePosition } from "../reconciler/hit-test"
import { removeChild, type TGENode } from "../ffi/node"
import { createScrollHandle, resetScrollHandles } from "./scroll"
import { resetActiveAnimations } from "./animation"
import * as traverseModule from "./pipeline-traverse"

// Namespace access so the file still loads against an engine without retention stats.
const retentionStats = (traverseModule as unknown as { retentionStats: { skippedChildren: number; shiftedChildren: number } }).retentionStats

const W = 400
const H = 300

function term() {
  const noop = () => {}
  return {
    kind: "kitty",
    caps: { kind: "kitty", kittyGraphics: true, kittyPlaceholder: false, kittyKeyboard: false, sixel: false, truecolor: true, mouse: false, mousePixel: false, mousePixelOrigin: 1, focus: false, bracketedPaste: false, syncOutput: false, tmux: false, parentKind: null, transmissionMode: "direct" },
    size: { cols: W / 8, rows: Math.ceil(H / 16), pixelWidth: W, pixelHeight: H, cellWidth: 8, cellHeight: 16 },
    write: noop, rawWrite: noop, writeBytes: noop, beginSync: noop, endSync: noop,
    onResize: () => noop, onData: () => noop, bgColor: null, fgColor: null, isDark: true,
    setTitle: noop, writeClipboard: noop, suspend: noop, resume: noop, destroy: noop,
  } as never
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

type Env = {
  loop: ReturnType<typeof createRenderLoop>
  names: Map<number, string>
  nodes: Map<string, TGENode>
  rows: TGENode[]
  list: TGENode
  el: (name: string, type: string, props: Record<string, unknown>, parent: TGENode) => TGENode
  text: (name: string, content: string, parent: TGENode) => TGENode
  scrollIds: string[]
  nextRow: number
  marks: () => number
  resetMarks: () => void
}

type Step = { label: string; run: (env: Env) => void; probe?: boolean; scroll?: boolean }

// ── Scene ──────────────────────────────────────────────────────────────────

function buildScene(env: Env, rowCount: number, opts: { nested: boolean; horizontal: boolean }) {
  const { el, text } = env
  const app = el("app", "box", { width: W, height: H, backgroundColor: 0x101014ff, direction: "column", gap: 4 }, env.loop.root)
  el("header", "box", { width: W, height: 20, backgroundColor: 0x202030ff }, app)
  const list = el("list", "box", { width: 300, height: 200, backgroundColor: 0x181820ff, scrollY: true, scrollId: "list", direction: "column", gap: 2 }, app)
  env.list = list
  env.scrollIds.push("list")
  for (let i = 0; i < rowCount; i++) addRow(env, list, i, opts.nested && i % 11 === 5)
  if (opts.horizontal) {
    const strip = el("strip", "box", { width: 300, height: 30, scrollX: true, scrollId: "strip", direction: "row", gap: 3 }, app)
    env.scrollIds.push("strip")
    for (let i = 0; i < 40; i++) {
      const cell = el("cell" + i, "box", { width: 50, height: 24, backgroundColor: 0x30303aff + i * 0x1000 }, strip)
      text("cellt" + i, "c" + i, cell)
    }
  }
  return app
}

function addRow(env: Env, list: TGENode, i: number, withInner: boolean) {
  const { el, text } = env
  const id = env.nextRow++
  const row = el("row" + id, "box", {
    width: "100%", height: 24 + (i % 3) * 4, backgroundColor: 0x1a1a2eff + (i % 7) * 0x100, cornerRadius: 3,
    padding: 3, direction: "column", hoverStyle: { backgroundColor: 0x3a3a4aff }, onClick: () => {},
  }, list)
  text("rowt" + id, "Row " + id, row)
  if (withInner) {
    const innerId = "inner" + id
    const inner = el("inner" + id, "box", { width: 100, height: 40, scrollY: true, scrollId: innerId, direction: "column", backgroundColor: 0x222233ff }, row)
    env.scrollIds.push(innerId)
    for (let k = 0; k < 9; k++) {
      const item = el("in" + id + "_" + k, "box", { width: 90, height: 14, backgroundColor: 0x44445aff + k * 0x1000 }, inner)
      text("int" + id + "_" + k, "i" + k, item)
    }
  }
  env.rows.push(row)
  return row
}

// ── Recording backend + snapshots ─────────────────────────────────────────

type Rec = unknown[]

function makeEnv() {
  const frameRecs: Rec = []
  const env = {
    names: new Map<number, string>(),
    nodes: new Map<string, TGENode>(),
    rows: [] as TGENode[],
    scrollIds: [] as string[],
    nextRow: 0,
  } as unknown as Env
  const backend = {
    name: "stub",
    beginFrame: (f: Record<string, unknown>) => { frameRecs.push(["begin", f.dirtyLayerCount, f.layerCount, f.fullRepaint]); return { strategy: "final-frame" } },
    paint: (ctx: { graph: { ops: Array<Record<string, unknown>> }; layer: Record<string, unknown> | null; offsetX: number; offsetY: number }) => {
      frameRecs.push(["paint", ctx.layer ? [ctx.layer.key, ctx.layer.z, ctx.layer.dirtyRect, ctx.layer.repaintRect, ctx.layer.bounds, ctx.layer.allowRegionalRepaint] : null, ctx.offsetX, ctx.offsetY,
        ctx.graph.ops.map((op) => [op.kind, op.nodeId, op.x, op.y, op.width, op.height, op.color, op.clipBounds ?? null, op.cornerRadius ?? null, (op as { text?: string }).text ?? null])])
      return { output: "skip-present", strategy: "final-frame" }
    },
    reuseLayer: (ctx: { layer: { key: string } }) => { frameRecs.push(["reuse", ctx.layer.key]); return true },
    endFrame: () => ({ output: "none", strategy: "final-frame" }),
  }
  const loop = createRenderLoop(term(), { backend: backend as never })
  bindLoop(loop)
  env.loop = loop
  let marks = 0
  const unsubMarks = onGlobalDirty(() => { marks++ })
  env.marks = () => marks
  env.resetMarks = () => { marks = 0 }
  env.el = (name, type, props, parent) => {
    const n = createElement(type)
    for (const k in props) setProp(n, k, props[k], undefined)
    insertNode(parent, n)
    env.names.set(n.id, name)
    env.nodes.set(name, n)
    return n
  }
  env.text = (name, content, parent) => {
    const t = createElement("text")
    setProp(t, "color", 0xd4d4d4ff, undefined)
    setProp(t, "fontSize", 11, undefined)
    insertNode(parent, t)
    insertNode(t, solidCreateTextNode(content))
    env.names.set(t.id, name)
    env.nodes.set(name, t)
    return t
  }
  return { env, frameRecs, dispose() { unsubMarks(); unbindLoop(); loop.destroy(); setFrameProfileSink(null); resetScrollHandles() } }
}

function normalize(env: Env, value: unknown): unknown {
  const text = JSON.stringify(value)
  return text
    .replace(/layer:(\d+)/g, (_m, id) => "layer:" + (env.names.get(Number(id)) ?? "?" + id))
    // op.nodeId inside the serialized paint arrays: map ids through the registry
    .replace(/"nodeId":(\d+)/g, (_m, id) => `"nodeId":"${env.names.get(Number(id)) ?? id}"`)
}

function mapOpNodeIds(env: Env, recs: Rec): Rec {
  // paint records carry op arrays [kind, nodeId, ...]; rewrite ids to stable names
  return recs.map((r) => {
    if (Array.isArray(r) && r[0] === "paint") {
      const ops = (r[4] as unknown[][]).map((op) => [op[0], typeof op[1] === "number" ? (env.names.get(op[1]) ?? op[1]) : op[1], ...op.slice(2)])
      return [r[0], r[1], r[2], r[3], ops]
    }
    return r
  })
}

function nodeState(env: Env, name: string, node: TGENode) {
  const eff = getEffectivePosition(node)
  return [
    name, node.layout.x, node.layout.y, node.layout.width, node.layout.height, eff.x, eff.y,
    env.names.get(node._scrollContainerId) ?? node._scrollContainerId, node._layerKey ? normalize(env, node._layerKey) : null,
    node._depth, node._hovered ? 1 : 0,
  ]
}

function snapshot(env: Env, frameRecs: Rec): string {
  const nodes: unknown[] = []
  for (const [name, node] of env.nodes) nodes.push(nodeState(env, name, node))
  const handles = env.scrollIds.map((id) => {
    const h = createScrollHandle(id)
    return [id, h.scrollX, h.scrollY, h.contentWidth, h.contentHeight, h.viewportWidth, h.viewportHeight]
  })
  const out = { frame: mapOpNodeIds(env, frameRecs), nodes, handles }
  return normalize(env, out) as string
}

// ── Steps ──────────────────────────────────────────────────────────────────

function park(env: Env, x: number, y: number) {
  env.loop.feedPointer(x, y, false)
}

const wheel = (dy: number): Step => ({ label: `wheel ${dy}`, scroll: true, run: (env) => { park(env, 50, 90); env.loop.feedScroll(0, dy) } })
const wheelX = (dx: number): Step => ({ label: `wheelX ${dx}`, scroll: true, run: (env) => { park(env, 50, 260); env.loop.feedScroll(dx, 0) } })
const scrollTo = (id: string, y: number): Step => ({ label: `scrollTo ${id} ${y}`, scroll: true, run: () => createScrollHandle(id).scrollTo(y) })
const scrollBy = (id: string, dy: number): Step => ({ label: `scrollBy ${id} ${dy}`, scroll: true, run: () => createScrollHandle(id).scrollBy(dy) })
const noop: Step = { label: "noop", run: () => markDirty({ kind: "frame-request" }) }
const probe: Step = { label: "probe", run: () => {}, probe: true }

function layoutStep(i: number, h: number): Step {
  return { label: `rowHeight ${i} ${h}`, run: (env) => setProp(env.rows[i % env.rows.length], "height", h, undefined) }
}
function propStep(i: number, prop: string, value: unknown): Step {
  return { label: `prop ${i} ${prop}`, run: (env) => setProp(env.rows[i % env.rows.length], prop, value, undefined) }
}
function insertRowStep(): Step {
  return { label: "insertRow", run: (env) => { addRow(env, env.list, env.rows.length, false) } }
}
function removeRowStep(i: number): Step {
  return {
    label: `removeRow ${i}`,
    run: (env) => {
      if (env.rows.length < 20) return
      const row = env.rows.splice(i % env.rows.length, 1)[0]
      removeChild(env.list, row)
      markLayoutDirty()
      markDirty()
    },
  }
}
function listHeightStep(h: number): Step {
  return { label: `listHeight ${h}`, run: (env) => setProp(env.list, "height", h, undefined) }
}

const GRID_POINTS: Array<[number, number]> = []
for (const x of [10, 60, 140, 250, 295]) for (const y of [5, 25, 60, 95, 140, 190, 215, 255, 290]) GRID_POINTS.push([x, y])

/** Effective (scrolled) position of every node: changes iff some visible container moved. */
function positionSignature(env: Env): string {
  const parts: number[] = []
  for (const node of env.nodes.values()) { const p = getEffectivePosition(node); parts.push(p.x, p.y) }
  return parts.join(",")
}

/**
 * `forceMask[i]` (reference run only): the step's frame is forced through the
 * complete layout + traversal path. The mask comes from the scroll run: steps
 * that moved something on screen. (A wheel event that scrolls nothing, e.g.
 * pointer outside every container or already at the limit, or a scroll of a
 * container that is itself culled, used to force that full path and repaint
 * the scrolled layers anyway; it no longer does. Pixels are unaffected.)
 */
function runScript(
  mode: "scroll" | "reference",
  scene: { rows: number; nested: boolean; horizontal: boolean },
  steps: Step[],
  forceMask: boolean[] = [],
): { out: string[]; scrolled: boolean[] } {
  const h = makeEnv()
  const { env, frameRecs } = h
  // The reference run forces the complete layout + traversal path on frames
  // produced by scroll steps only (what scrolling did before scroll frames got
  // their own path); every other frame is scheduled identically in both runs.
  const frame = (force = false) => {
    if (mode === "reference" && force) markLayoutDirty()
    env.loop.frame()
  }
  buildScene(env, scene.rows, scene)
  markDirty()
  frame()
  frame()
  const out: string[] = []
  const scrolled: boolean[] = []
  for (let index = 0; index < steps.length; index++) {
    const step = steps[index]
    frameRecs.length = 0
    if (step.probe) {
      const hovered: unknown[] = []
      for (const [x, y] of GRID_POINTS) {
        env.loop.feedPointer(x, y, false)
        frame()
        const hov: string[] = []
        for (const [name, node] of env.nodes) if (node._hovered) hov.push(name)
        hovered.push([x, y, hov])
      }
      out.push(step.label + " " + normalize(env, [hovered, mapOpNodeIds(env, frameRecs)]))
      scrolled.push(false)
      frameRecs.length = 0
      continue
    }
    env.resetMarks()
    const before = positionSignature(env)
    step.run(env)
    frame(!!step.scroll && forceMask[index] === true)
    scrolled.push(positionSignature(env) !== before)
    out.push(step.label + " " + snapshot(env, frameRecs))
  }
  h.dispose()
  return { out, scrolled }
}

function expectSame(scene: { rows: number; nested: boolean; horizontal: boolean }, steps: Step[]) {
  const scrollRun = runScript("scroll", scene, steps)
  cleanGlobals()
  const reference = runScript("reference", scene, steps, scrollRun.scrolled).out
  const actual = scrollRun.out
  expect(actual.length).toBe(reference.length)
  for (let i = 0; i < reference.length; i++) {
    if (actual[i] !== reference[i]) {
      // Report the first diverging step, with the divergence located, for diagnosability.
      let at = 0
      while (at < actual[i].length && actual[i][at] === reference[i][at]) at++
      const around = (text: string) => text.slice(Math.max(0, at - 160), at + 160)
      expect(`step ${i} ${steps[i].label} @${at}\n${around(actual[i])}`).toBe(`step ${i} ${steps[i].label} @${at}\n${around(reference[i])}`)
    }
  }
}

function cleanGlobals() {
  resetFrameTracking()
  resetCompositorPathState()
  resetActiveAnimations()
  resetScrollHandles()
}

afterEach(cleanGlobals)

const BASIC = { rows: 120, nested: false, horizontal: false }
const FULL = { rows: 120, nested: true, horizontal: true }

describe("scroll frames equal full-recompute frames", () => {
  test("wheel down and up, clamping at both ends", () => {
    const steps: Step[] = [wheel(-1), wheel(-30), wheel(-30), wheel(-200), probe, wheel(-5000), wheel(-5000), wheel(30), probe, wheel(5000), wheel(5000), wheel(-1), noop]
    expectSame(BASIC, steps)
  })

  test("programmatic scrollTo / scrollBy including out-of-range values", () => {
    const steps: Step[] = [
      scrollTo("list", -120), scrollBy("list", -33), probe, scrollBy("list", -1e6), scrollTo("list", 1e6), scrollBy("list", -7), scrollTo("list", -2500), probe, scrollTo("list", 0),
    ]
    expectSame(BASIC, steps)
  })

  test("nested scroll containers and a horizontal strip", () => {
    const steps: Step[] = [
      wheel(-60), probe, scrollTo("inner5", -40), wheel(-100), scrollTo("inner16", -30), wheelX(-60), wheelX(-9999), probe,
      scrollTo("inner5", -9999), wheel(-300), scrollBy("inner27", -12), scrollTo("list", -100), probe, wheelX(9999), scrollTo("list", 0),
    ]
    expectSame(FULL, steps)
  })

  test("scroll, then layout change inside and outside the viewport, then scroll", () => {
    const steps: Step[] = [
      wheel(-120), layoutStep(2, 40), wheel(-50), layoutStep(90, 60), wheel(-50), probe, layoutStep(3, 10), scrollBy("list", -400), layoutStep(119, 80),
      scrollBy("list", -1e6), probe, layoutStep(0, 90), wheel(500), listHeightStep(120), wheel(-40), listHeightStep(260), wheel(-40), probe,
    ]
    expectSame(BASIC, steps)
  })

  test("scroll while content size changes (rows inserted / removed)", () => {
    const steps: Step[] = [
      wheel(-200), insertRowStep(), wheel(-100), insertRowStep(), insertRowStep(), scrollBy("list", -1e6), insertRowStep(), wheel(40),
      removeRowStep(3), wheel(-20), removeRowStep(100), scrollBy("list", -1e6), probe, removeRowStep(0), removeRowStep(0), wheel(60), noop, probe,
    ]
    expectSame(FULL, steps)
  })

  test("prop changes that affect culling or ordering on off-screen rows", () => {
    const steps: Step[] = [
      wheel(-100),
      propStep(60, "transform", { translateY: -2000 }),  // offscreen row translated into view
      wheel(-30), probe, wheel(-30),
      propStep(60, "transform", undefined), wheel(-30),
      propStep(80, "backgroundColor", 0xff0000ff), wheel(-100), wheel(100),
      propStep(70, "floating", "parent"), wheel(-50),
      propStep(70, "floating", undefined), wheel(-50), probe,
    ]
    expectSame(BASIC, steps)
  })

  test("hover over a row, then scroll under a stationary pointer", () => {
    const steps: Step[] = [
      { label: "hover", run: (env) => env.loop.feedPointer(50, 90, false) }, wheel(-24), wheel(-24), wheel(-24), probe, wheel(48), wheel(-1000),
    ]
    expectSame(BASIC, steps)
  })

  for (let seed = 1; seed <= 12; seed++) {
    test(`randomized sequence (seed ${seed})`, () => {
      const next = rng(seed * 104729)
      const scene = seed % 3 === 0 ? FULL : seed % 3 === 1 ? BASIC : { rows: 60 + seed * 7, nested: true, horizontal: false }
      const innerIds = ["inner5", "inner16", "inner27", "inner38", "inner49"]
      const steps: Step[] = []
      for (let n = 0; n < 60; n++) {
        const r = next()
        const dir = next() < 0.55 ? -1 : 1
        if (r < 0.34) steps.push(wheel(dir * Math.floor(next() * 150)))
        else if (r < 0.46) steps.push(scrollBy("list", dir * Math.floor(next() * 400)))
        else if (r < 0.52) steps.push(scrollTo("list", dir < 0 ? -Math.floor(next() * 3000) : 0))
        else if (r < 0.57) steps.push(scrollBy("list", dir * 1e7))
        else if (r < 0.63 && scene.nested) steps.push(scrollBy(innerIds[Math.floor(next() * innerIds.length)], dir * Math.floor(next() * 60)))
        else if (r < 0.67 && scene.horizontal) steps.push(wheelX(dir * Math.floor(next() * 200)))
        else if (r < 0.73) steps.push(layoutStep(Math.floor(next() * 200), 8 + Math.floor(next() * 60)))
        else if (r < 0.77) steps.push(insertRowStep())
        else if (r < 0.80) steps.push(removeRowStep(Math.floor(next() * 200)))
        else if (r < 0.84) steps.push(listHeightStep(100 + Math.floor(next() * 180)))
        else if (r < 0.88) steps.push(propStep(Math.floor(next() * 200), "transform", next() < 0.5 ? { translateY: Math.floor(next() * -1500) } : undefined))
        else if (r < 0.91) steps.push(propStep(Math.floor(next() * 200), "backgroundColor", 0x10101000 + Math.floor(next() * 255)))
        else if (r < 0.95) steps.push(probe)
        else steps.push(noop)
      }
      expectSame(scene, steps)
    })
  }
})

// ── Scroll frames do proportionally less work ──────────────────────────────

describe("scroll-only frames", () => {
  function scene(rows: number) {
    const h = makeEnv()
    const profiles: Array<Record<string, number>> = []
    setFrameProfileSink((p) => profiles.push(p as unknown as Record<string, number>))
    buildScene(h.env, rows, { nested: false, horizontal: false })
    park(h.env, 50, 90)
    markDirty()
    h.env.loop.frame()
    h.env.loop.frame()
    return { ...h, profiles }
  }

  test("run no layout pass and mark nothing layout dirty", () => {
    const h = scene(120)
    let layoutMarks = 0
    const unsub = onGlobalLayoutDirty(() => { layoutMarks++ })
    h.profiles.length = 0
    const list = createScrollHandle("list")
    list.scrollBy(-40)
    h.env.loop.frame()
    h.env.loop.feedScroll(0, -30)
    h.env.loop.frame()
    list.scrollTo(-500)
    h.env.loop.frame()
    unsub()
    expect(layoutMarks).toBe(0)
    expect(h.profiles.length).toBe(3)
    for (const p of h.profiles) expect(p.layoutComputeMs).toBe(0)
    expect(list.scrollY).toBe(-500)
    h.dispose()
  })

  test("do not re-walk rows that stay culled, also across a layout change; walk everything again after a structural or prop change", () => {
    const rows = 120
    const h = scene(rows)
    const list = createScrollHandle("list")
    // First frame in a new generation records; the next scroll frames reuse it.
    list.scrollBy(-10)
    h.env.loop.frame()
    list.scrollBy(-10)
    h.env.loop.frame()
    // ~8 rows are visible (200px / ~30px); everything else is skipped untouched.
    expect(retentionStats.skippedChildren).toBeGreaterThan(rows - 20)

    // A layout-only frame (a visible row grows): Flexily shifts the rows below
    // without recomputing them, so they are still skipped, translated.
    setProp(h.env.rows[3], "height", 60, undefined)
    h.env.loop.frame()
    expect(retentionStats.skippedChildren).toBeGreaterThan(rows - 20)
    expect(retentionStats.shiftedChildren).toBeGreaterThan(rows - 20)
    list.scrollBy(-10)
    h.env.loop.frame()
    list.scrollBy(-10)
    h.env.loop.frame()
    expect(retentionStats.skippedChildren).toBeGreaterThan(rows - 20)

    // A structural change starts a new generation.
    addRow(h.env, h.env.list, rows, false)
    h.env.loop.frame()
    expect(retentionStats.skippedChildren).toBe(0)
    list.scrollBy(-10)
    h.env.loop.frame()
    list.scrollBy(-10)
    h.env.loop.frame()
    expect(retentionStats.skippedChildren).toBeGreaterThan(rows - 20)

    // A transform on a culled child invalidates what was recorded for it.
    setProp(h.env.rows[100], "transform", { translateY: -1500 }, undefined)
    list.scrollBy(-10)
    h.env.loop.frame()
    expect(retentionStats.skippedChildren).toBe(0)
    h.dispose()
  })

  test("hover feedback under a stationary pointer does not defeat the reuse", () => {
    const rows = 120
    const h = scene(rows)
    const list = createScrollHandle("list")
    list.scrollBy(-10)
    h.env.loop.frame()
    // Each wheel step moves a different row under the pointer: hover enter / leave.
    let reused = 0
    for (let i = 0; i < 6; i++) {
      h.env.loop.feedScroll(0, -29)
      h.env.loop.frame()
      if (retentionStats.skippedChildren > rows - 20) reused++
    }
    expect(reused).toBe(6)
    h.dispose()
  })

  test("scrolling beyond the content then back reports the same extents as a full pass", () => {
    const h = scene(60)
    const list = createScrollHandle("list")
    const before = [list.contentHeight, list.viewportHeight]
    list.scrollTo(-1e9)
    h.env.loop.frame()
    const maxScroll = list.scrollY
    expect(maxScroll).toBe(-(list.contentHeight - list.viewportHeight))
    list.scrollTo(0)
    h.env.loop.frame()
    expect([list.contentHeight, list.viewportHeight]).toEqual(before)
    h.dispose()
  })
})

// ── Grid errors while scrolled ─────────────────────────────────────────────

describe("Grid errors introduced while scrolled", () => {
  const VALID = [40, 40]
  const INVALID = [{ percent: 101 }]

  function gridScene(gridRow: number) {
    const h = makeEnv()
    buildScene(h.env, 120, { nested: false, horizontal: false })
    const row = h.env.rows[gridRow]
    setProp(row, "direction", undefined, undefined) // Grid rejects a Flex direction
    setProp(row, "layout", "grid", undefined)
    setProp(row, "gridTemplateColumns", VALID, undefined)
    setProp(row, "gridTemplateRows", [20], undefined)
    park(h.env, 50, 90)
    markDirty()
    h.env.loop.frame()
    h.env.loop.frame()
    return { ...h, row }
  }

  for (const [label, gridRow, offsets] of [
    ["a visible Grid row", 2, [-10, -20]],
    ["a Grid row far outside the viewport", 90, [-10, -20]],
    ["a Grid row that was scrolled out of view", 1, [-200, -10]],
  ] as const) {
    test(`${label}: the frame that introduces the error reports it, and the fix recovers`, () => {
      const h = gridScene(gridRow)
      const list = createScrollHandle("list")
      for (const dy of offsets) {
        list.scrollBy(dy)
        h.frameRecs.length = 0
        h.env.loop.frame()
        expect(h.frameRecs.length).toBeGreaterThan(0)
      }
      // introduce the invalid configuration while scrolled
      setProp(h.row, "gridTemplateColumns", INVALID, undefined)
      h.frameRecs.length = 0
      h.env.loop.frame()
      expect(h.frameRecs.length).toBe(0) // layout error: nothing painted
      // scrolling while the error stands changes nothing and keeps reporting it
      list.scrollBy(-15)
      h.env.loop.frame()
      expect(h.frameRecs.length).toBe(0)
      h.env.loop.feedScroll(0, -15)
      h.env.loop.frame()
      expect(h.frameRecs.length).toBe(0)
      // fix: painted again, at the current scroll offset
      setProp(h.row, "gridTemplateColumns", VALID, undefined)
      h.env.loop.frame()
      expect(h.frameRecs.length).toBeGreaterThan(0)
      list.scrollBy(-15)
      h.frameRecs.length = 0
      h.env.loop.frame()
      expect(h.frameRecs.length).toBeGreaterThan(0)
      h.dispose()
    })
  }
})
