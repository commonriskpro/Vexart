/**
 * Retained culled children under a layout change must be indistinguishable from
 * a full walk.
 *
 * A frame whose only news is a layout change keeps the retention epoch: culled
 * children of a scroll container that Flexily did not recompute are skipped
 * (and shifted when a sibling above them changed size) instead of being walked
 * again. Differential harness: the same seeded script of mutations runs twice
 * on a real render loop with a recording backend.
 *   - "retained"  : frames run as the engine schedules them.
 *   - "reference" : every frame is preceded by a theme epoch bump, which starts
 *                   a new retention epoch (so the traversal walks every child)
 *                   without damaging anything or changing what gets repainted.
 * After every frame both runs must agree on: the ordered ops (with clip bounds)
 * of every painted layer, every node's layout / layer key / scroll container /
 * depth, the scroll handle geometry of every container (content extents come
 * from the traversal) and the hover result over a grid of points.
 *
 * The scene has fixed-height rows, auto-height text rows, a fixed row whose
 * descendant overflows it, a row-direction row and rows holding a nested scroll
 * container, between a header and a footer whose heights change.
 */

import { afterEach, describe, expect, test } from "bun:test"
import { DISPLAY_FLEX, DISPLAY_NONE } from "flexily"
import { createSignal, For } from "solid-js"
import { resetCompositorPathState, resetFrameTracking } from "../animation/compositor-path"
import { bumpThemeEpoch, type TGENode } from "../ffi/node"
import { createRenderLoop, setFrameProfileSink } from "./loop"
import { markLayoutDirty } from "../reconciler/dirty"
import { bindLoop, unbindLoop } from "../reconciler/pointer"
import { render } from "../reconciler/reconciler"
import { createScrollHandle, resetScrollHandles } from "./scroll"
import { resetActiveAnimations } from "./animation"
import * as traverseModule from "./pipeline-traverse"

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

type Row = {
  id: number
  kind: number
  h: () => number
  setH: (v: number) => void
  color: () => number
  setColor: (v: number) => void
  label: () => string
  setLabel: (v: string) => void
  over: () => number
  setOver: (v: number) => void
}

type Knobs = {
  rows: () => Row[]
  setRows: (v: Row[]) => void
  headerH: () => number
  setHeaderH: (v: number) => void
  footerH: () => number
  setFooterH: (v: number) => void
  appW: () => number
  setAppW: (v: number) => void
  appH: () => number
  setAppH: (v: number) => void
}

function makeRow(next: () => number, id: number, kinds: number[]): Row {
  const ri = (a: number, b: number) => a + Math.floor(next() * (b - a + 1))
  const [h, setH] = createSignal(ri(14, 44))
  const [color, setColor] = createSignal(0x1a1a2eff)
  const [label, setLabel] = createSignal("row " + "x".repeat(ri(1, 30)))
  const [over, setOver] = createSignal(ri(10, 90))
  return { id, kind: kinds[ri(0, kinds.length - 1)], h, setH, color, setColor, label, setLabel, over, setOver }
}

function RowView(props: { r: Row }) {
  const r = props.r
  if (r.kind === 0) {
    return (
      <box width="100%" height={r.h()} backgroundColor={r.color()} cornerRadius={3} padding={2}>
        <text color={0xddddddff} fontSize={11}>{r.label()}</text>
      </box>
    )
  }
  if (r.kind === 1) {
    // Auto height: the wrapped text decides.
    return (
      <box width="100%" backgroundColor={r.color()} padding={3}>
        <text color={0xddddddff} fontSize={11}>{r.label() + " " + r.label() + " " + r.label()}</text>
      </box>
    )
  }
  if (r.kind === 2) {
    // Fixed row; a descendant overflows it and widens the content extents.
    return (
      <box width="100%" height={20} backgroundColor={r.color()}>
        <box width={50} height={r.over()} backgroundColor={0x336699ff} />
      </box>
    )
  }
  if (r.kind === 3) {
    return (
      <box width="100%" height={r.h()} backgroundColor={r.color()} direction="row" gap={4}>
        <box width={60} height="100%" backgroundColor={0x663399ff}><text color={0xffffffff} fontSize={10}>{r.label()}</text></box>
        <box width="grow" height="100%" backgroundColor={0x339966ff} />
      </box>
    )
  }
  return (
    <box width="100%" height={40} backgroundColor={r.color()}>
      <box width={200} height={30} scrollY scrollId={"inner-" + r.id} direction="column">
        <box width="100%" height={15} backgroundColor={0x993333ff} />
        <box width="100%" height={r.over()} backgroundColor={0x999933ff} />
        <box width="100%" height={15} backgroundColor={0x339999ff} />
      </box>
    </box>
  )
}

function Scene(props: { k: Knobs }) {
  const k = props.k
  return (
    <box width={k.appW()} height={k.appH()} backgroundColor={0x101014ff} padding={8} direction="column" gap={4}>
      <box width="100%" height={k.headerH()} backgroundColor={0x222244ff}><text color={0xffffffff} fontSize={12}>header</text></box>
      <box width="100%" height="grow" scrollY scrollId="L" direction="column" gap={2}>
        <For each={k.rows()}>{(r) => <RowView r={r} />}</For>
      </box>
      <box width="100%" height={k.footerH()} backgroundColor={0x224422ff} />
    </box>
  )
}

const GRID_POINTS: Array<[number, number]> = []
for (const x of [10, 60, 140, 250, 390]) for (const y of [5, 25, 60, 95, 140, 190, 215, 255, 290]) GRID_POINTS.push([x, y])

type Mode = "retained" | "reference"
type FrameLog = { skipped: number; shifted: number; layoutOp: boolean }

function run(mode: Mode, seed: number, frames: number, rowCount: number, opts: { fractional: boolean; kinds: number[] }) {
  const next = rng(seed * 7919)
  const ri = (a: number, b: number) => a + Math.floor(next() * (b - a + 1))
  const records: unknown[] = []
  const backend = {
    name: "stub",
    beginFrame: (f: Record<string, unknown>) => { records.push(["begin", f.dirtyLayerCount, f.layerCount, f.fullRepaint]); return { strategy: "final-frame" } },
    paint: (ctx: { graph: { ops: Array<Record<string, unknown>> }; layer: Record<string, unknown> | null; offsetX: number; offsetY: number }) => {
      records.push(["paint", ctx.layer ? [ctx.layer.key, ctx.layer.z, ctx.layer.dirtyRect, ctx.layer.repaintRect, ctx.layer.bounds] : null, ctx.offsetX, ctx.offsetY,
        ctx.graph.ops.map((op) => [op.kind, op.nodeId, op.x, op.y, op.width, op.height, op.color, op.clipBounds ?? null, op.cornerRadius ?? null, (op as { text?: string }).text ?? null])])
      return { output: "skip-present", strategy: "final-frame" }
    },
    reuseLayer: (ctx: { layer: { key: string } }) => { records.push(["reuse", ctx.layer.key]); return true },
    endFrame: () => ({ output: "none", strategy: "final-frame" }),
  }
  const loop = createRenderLoop(term(), { backend: backend as never })
  bindLoop(loop)
  const base = loop.root.id
  const [rows, setRows] = createSignal<Row[]>([])
  const [headerH, setHeaderH] = createSignal(40)
  const [footerH, setFooterH] = createSignal(20)
  const [appW, setAppW] = createSignal(W)
  const [appH, setAppH] = createSignal(H)
  const knobs: Knobs = { rows, setRows, headerH, setHeaderH, footerH, setFooterH, appW, setAppW, appH, setAppH }
  let nextId = 0
  setRows(Array.from({ length: rowCount }, () => makeRow(next, nextId++, opts.kinds)))
  const dispose = render(() => <Scene k={knobs} /> as never, loop.root)

  // Ids are allocated in creation order, identically in both runs.
  const norm = (text: string) => text
    .replace(/layer:(\d+)/g, (_m, id) => "layer:" + (Number(id) - base))
    .replace(/"nodeId":(\d+)/g, (_m, id) => `"nodeId":${Number(id) - base}`)
  const listNode = () => {
    const find = (n: TGENode): TGENode | null => (n.props.scrollId === "L" ? n : n.children.map(find).find((x) => x !== null) ?? null)
    return find(loop.root)!
  }
  const innerIds = () => rows().filter((r) => r.kind === 4).map((r) => "inner-" + r.id)
  const snapshot = () => {
    const lay: string[] = []
    const walk = (n: TGENode) => {
      lay.push(`${n.id - base}:${n.layout.x},${n.layout.y},${n.layout.width},${n.layout.height}:${n._layerKey ?? ""}:${n._scrollContainerId === 0 ? 0 : n._scrollContainerId - base}:${n._depth}:${n._hovered ? 1 : 0}`)
      for (const c of n.children) walk(c)
    }
    walk(loop.root)
    const handles = ["L", ...innerIds()].map((id) => {
      const h = createScrollHandle(id)
      return [id, h.scrollX, h.scrollY, h.contentWidth, h.contentHeight, h.viewportWidth, h.viewportHeight]
    })
    const ops = records.map((r) => (Array.isArray(r) && r[0] === "paint"
      ? [r[0], r[1], r[2], r[3], (r[4] as unknown[][]).map((op) => [op[0], typeof op[1] === "number" ? op[1] - base : op[1], ...op.slice(2)])]
      : r))
    return norm(JSON.stringify({ ops, lay, handles }))
  }

  const frame = () => {
    if (mode === "reference") bumpThemeEpoch()
    records.length = 0
    loop.frame()
  }
  loop.feedPointer(60, 120, false)
  frame()
  frame()

  const out: string[] = []
  const log: FrameLog[] = []
  for (let f = 0; f < frames; f++) {
    let layoutOp = false
    const ops = ri(1, 3)
    for (let n = 0; n < ops; n++) {
      const list = rows()
      // Most row edits land around the rows on screen (so the rows below shift),
      // some anywhere (culled rows change too).
      const first = Math.max(0, Math.min(list.length - 1, Math.floor(-createScrollHandle("L").scrollY / 30)))
      // The last rows decide the content extents, so edits there (an overflowing
      // descendant growing, a row hiding) matter even while they are culled.
      const pickRoll = next()
      const near = pickRoll < 0.55
        ? list[Math.min(list.length - 1, first + ri(0, 8))]
        : pickRoll < 0.75 ? list[list.length - 1 - ri(0, 3)] : list[ri(0, list.length - 1)]
      const frac = opts.fractional && next() < 0.3 ? 0.5 : 0
      const op = ri(0, 21)
      if (op === 0) { near.setH(ri(10, 60) + frac); layoutOp = true }
      else if (op === 1) { near.setLabel("row " + "y".repeat(ri(1, 120))); layoutOp = true }
      else if (op === 2) { near.setOver(ri(10, 120)); layoutOp = true }
      else if (op === 3) { setHeaderH(ri(20, 60) + frac); layoutOp = true }
      else if (op === 4) { setFooterH(ri(10, 40) + frac); layoutOp = true }
      else if (op === 5) near.setColor(((ri(0, 0xffffff) << 8) | 0xff) >>> 0)
      else if (op === 6 || op === 7) loop.feedScroll(0, ri(-300, 300))
      else if (op === 8) {
        const copy = list.slice()
        copy.splice(ri(0, copy.length), 0, makeRow(next, nextId++, opts.kinds))
        setRows(copy)
        layoutOp = true
      } else if (op === 9 && list.length > 50) {
        const copy = list.slice()
        copy.splice(ri(0, copy.length - 1), 1)
        setRows(copy)
        layoutOp = true
      } else if (op === 10) {
        // display: none has no engine prop; toggle it on the Flexily node of the row.
        const flex = listNode().children[list.indexOf(near)]?._flexNode
        if (flex) {
          flex.setDisplay(flex.style.display === DISPLAY_NONE ? DISPLAY_FLEX : DISPLAY_NONE)
          layoutOp = true
        }
      }
      else if (op === 11) { setAppH(ri(220, H)); layoutOp = true }
      else if (op === 12) { setAppW(ri(300, W)); layoutOp = true }
      else if (op === 13) { bumpThemeEpoch(); markLayoutDirty() }
      else if (op === 14) { near.setH(ri(10, 60)); layoutOp = true }
      else if (op === 15) { setHeaderH(ri(20, 60)); layoutOp = true }
      else { near.setH(ri(10, 60) + frac); layoutOp = true }
    }
    frame()
    log.push({ skipped: retentionStats.skippedChildren, shifted: retentionStats.shiftedChildren, layoutOp })
    out.push(snapshot())
    // Hover probe every so often: pointer routing reads the traversal's node lists.
    if (f % 15 === 14) {
      const hovered: unknown[] = []
      for (const [x, y] of GRID_POINTS) {
        loop.feedPointer(x, y, false)
        records.length = 0
        loop.frame()
        const hov: number[] = []
        const walk = (n: TGENode) => { if (n._hovered) hov.push(n.id - base); for (const c of n.children) walk(c) }
        walk(loop.root)
        hovered.push([x, y, hov])
      }
      out.push("probe " + JSON.stringify(hovered))
    }
  }
  dispose()
  unbindLoop()
  loop.destroy()
  setFrameProfileSink(null)
  resetScrollHandles()
  return { out, log }
}

function cleanGlobals() {
  resetFrameTracking()
  resetCompositorPathState()
  resetActiveAnimations()
  resetScrollHandles()
}

afterEach(cleanGlobals)

function expectSame(seed: number, frames: number, rowCount: number, fractional: boolean, kinds: number[]) {
  const retained = run("retained", seed, frames, rowCount, { fractional, kinds })
  cleanGlobals()
  const reference = run("reference", seed, frames, rowCount, { fractional, kinds })
  expect(retained.out.length).toBe(reference.out.length)
  for (let i = 0; i < reference.out.length; i++) {
    if (retained.out[i] === reference.out[i]) continue
    let at = 0
    while (at < retained.out[i].length && retained.out[i][at] === reference.out[i][at]) at++
    const around = (text: string) => text.slice(Math.max(0, at - 200), at + 200)
    expect(`step ${i} @${at}\n${around(retained.out[i])}`).toBe(`step ${i} @${at}\n${around(reference.out[i])}`)
  }
  // The reference really walks every child on every frame.
  for (const entry of reference.log) expect(entry.skipped).toBe(0)
  return retained.log
}

describe("retained children under a layout change equal a full walk", () => {
  const totals = { skipped: 0, shifted: 0, layoutFramesWithSkips: 0, layoutFrames: 0 }

  const tally = (log: FrameLog[]) => {
    for (const entry of log) {
      totals.skipped += entry.skipped
      totals.shifted += entry.shifted
      if (entry.layoutOp) {
        totals.layoutFrames++
        if (entry.skipped > 0) totals.layoutFramesWithSkips++
      }
    }
  }

  // Every kind of row mixed: most layout passes recompute every row (a row
  // whose size depends on its text or content is not shift-safe for Flexily), so
  // this exercises the fall-backs.
  for (let seed = 1; seed <= 8; seed++) {
    test(`mixed rows (seed ${seed}${seed % 2 === 0 ? ", fractional sizes" : ""})`, () => {
      tally(expectSame(seed, 110, seed % 4 === 0 ? 400 : 200, seed % 2 === 0, [0, 1, 2, 3, 4]))
    })
  }

  // Fixed-size rows only: Flexily shifts the rows below an edited one without
  // recomputing them, which is what the shifted skip relies on.
  for (let seed = 11; seed <= 18; seed++) {
    test(`fixed rows (seed ${seed}${seed % 2 === 0 ? ", fractional sizes" : ""})`, () => {
      tally(expectSame(seed, 110, seed % 4 === 0 ? 400 : 200, seed % 2 === 0, [0, 0, 2]))
    })
  }

  // Non-vacuity: the retained path is actually taken under layout changes, in
  // both of its forms (a child skipped in place, a child skipped and shifted).
  // Seeds are fixed, so the totals are deterministic; the bounds sit well below
  // what they produce (about 1600 layout frames, 400 of them with skips, 80k
  // skipped children, 1.4k shifted).
  test("the skip and the shifted skip are exercised", () => {
    expect(totals.layoutFrames).toBeGreaterThan(1000)
    expect(totals.layoutFramesWithSkips).toBeGreaterThan(250)
    expect(totals.skipped).toBeGreaterThan(40000)
    expect(totals.shifted).toBeGreaterThan(800)
  })
})
