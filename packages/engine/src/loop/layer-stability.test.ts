/**
 * Layer stability counters: decision equivalence.
 *
 * `_stableFrameCount` / `_unstableFrameCount` are read in exactly one place
 * (pipeline-traverse auto-layer promotion / demotion), and only through the
 * predicates `stable >= 3` and `unstable >= 3`. Layer assignment depends on
 * those predicates, so any optimisation of `updateLayerStabilityCounters` must
 * leave every predicate, for every node, on every frame, unchanged.
 *
 * Two layers of proof:
 *   1. Differential: a verbatim copy of the original algorithm (ORACLE below,
 *      pure functions over a minimal node model) is driven with the same seeded
 *      random event sequence as the real function on real nodes. After every
 *      frame the predicates (and the counters clamped at the threshold) must
 *      match for every node. A deliberately wrong candidate must be caught.
 *   2. End to end: a scripted scene on a real render loop with a recording
 *      backend (changing, stable, scrolled nodes, moving hover) yields a fixed
 *      sequence of layer assignments and render commands, recorded from the
 *      unmodified implementation.
 */

import { afterEach, describe, expect, test } from "bun:test"
import { resetCompositorPathState, resetFrameTracking } from "../animation/compositor-path"
import { createNode, insertChild, type TGENode } from "../ffi/node"
import { intersectRect, type DamageRect } from "../ffi/damage"
import { createRenderLoop, setFrameProfileSink } from "./loop"
import { onGlobalDirty } from "../reconciler/dirty"
import { bindLoop, unbindLoop } from "../reconciler/pointer"
import { createElement, insertNode, setProp, solidCreateTextNode } from "../reconciler/reconciler"
import { createScrollHandle, resetScrollHandles } from "./scroll"
import { resetActiveAnimations } from "./animation"
import { updateLayerStabilityCounters, type PreparedLayerSlot } from "./paint-layer"
import type { LayerBoundary } from "./types"
import { nodeRegistryEpoch } from "./pipeline-types"

const THRESHOLD = 3

// ── ORACLE: verbatim copy of the original algorithm over a minimal model ────

type MNode = {
  id: number
  kind: string
  destroyed: boolean
  layout: DamageRect | undefined
  _layerKey: string | null | undefined
  _scrollContainerId: number
  _stableFrameCount: number
  _unstableFrameCount: number
  _autoLayer: boolean
  parent: MNode | null
}

type MSlot = { isBackground: boolean; key: string; dirtyRect: DamageRect | null }

/** The original `updateLayerStabilityCounters`, unchanged except for the model types. */
function oracleUpdate(slots: MSlot[], boundaryNodeByKey: Map<string, number>, nodeRefById: Map<number, MNode>) {
  for (const prepared of slots) {
    if (prepared.isBackground) {
      const dirty = prepared.dirtyRect
      for (const [, node] of nodeRefById) {
        if (node.destroyed || node.kind === "text" || node.kind === "root") continue
        if (node._layerKey === undefined || node._scrollContainerId !== 0 || (node._layerKey && node._layerKey !== "bg" && node._layerKey !== "root")) continue
        const nodeDirty = dirty !== null && (
          !node.layout ||
          (node.layout.width > 0 && node.layout.height > 0 && intersectRect(node.layout, dirty) !== null)
        )
        if (nodeDirty) {
          node._unstableFrameCount++
          node._stableFrameCount = 0
        } else {
          node._stableFrameCount++
          node._unstableFrameCount = 0
        }
      }
      continue
    }
    const boundaryId = boundaryNodeByKey.get(prepared.key)
    if (boundaryId === undefined) continue
    const node = nodeRefById.get(boundaryId)
    if (!node) continue
    if (prepared.dirtyRect) {
      node._unstableFrameCount++
      node._stableFrameCount = 0
    } else {
      node._stableFrameCount++
      node._unstableFrameCount = 0
    }
  }
}

/** Original reconciler `bumpNodeMutation`. */
function oracleBump(node: MNode) {
  let current: MNode | null = node
  while (current) {
    current._stableFrameCount = 0
    current._unstableFrameCount = Math.max(1, current._unstableFrameCount)
    current = current.parent
  }
}

/** Original traversal reader (demotion / promotion), minus the geometry gates the test drives directly. */
function demoteOrPromote(node: { _autoLayer: boolean; _stableFrameCount: number; _unstableFrameCount: number }, promotable: boolean, budget: { left: number }) {
  if (node._autoLayer === true) {
    if (node._unstableFrameCount >= THRESHOLD) {
      node._autoLayer = false
      node._stableFrameCount = 0
      node._unstableFrameCount = 0
    }
  } else if (node._stableFrameCount >= THRESHOLD && promotable && budget.left > 0) {
    node._autoLayer = true
    budget.left--
  }
}

// ── Seeded random sequence driving model and real nodes ────────────────────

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

type Candidate = (slots: PreparedLayerSlot[], boundaries: Map<string, LayerBoundary>, refs: Map<number, TGENode>) => void

const LAYER_KEYS: Array<string | null | undefined> = ["bg", "root", "", null, undefined, "layer:1", "layer:2"]
const KINDS = ["box", "box", "box", "box", "text", "img", "root"] as const

function randomRect(r: () => number): DamageRect {
  return { x: Math.floor(r() * 90), y: Math.floor(r() * 90), width: Math.floor(r() * 40), height: Math.floor(r() * 40) }
}

/** Runs one seed; returns a description of the first divergence, or null. */
function runSeed(seed: number, frames: number, candidate: Candidate): string | null {
  const r = rng(seed)
  const pick = <T,>(xs: readonly T[]): T => xs[Math.floor(r() * xs.length)]
  const model: MNode[] = []
  const real: TGENode[] = []
  const mRefs = new Map<number, MNode>()
  const rRefs = new Map<number, TGENode>()
  const mBudget = { left: 3 }
  const rBudget = { left: 3 }
  let idSeq = 1

  const addNode = () => {
    const kind = pick(KINDS)
    const parentIdx = model.length === 0 || r() < 0.1 ? -1 : Math.floor(r() * model.length)
    const node = createNode(kind === "root" ? "root" : kind)
    const layout = r() < 0.05 ? undefined : randomRect(r)
    const layerKey = pick(LAYER_KEYS)
    const scroll = r() < 0.15 ? 7 : 0
    const m: MNode = {
      id: node.id, kind: node.kind, destroyed: false, layout, _layerKey: layerKey, _scrollContainerId: scroll,
      _stableFrameCount: 0, _unstableFrameCount: 0, _autoLayer: false, parent: parentIdx < 0 ? null : model[parentIdx],
    }
    node.layout = layout as never
    node._layerKey = layerKey as never
    node._scrollContainerId = scroll
    if (parentIdx >= 0 && real[parentIdx].kind !== "text") insertChild(real[parentIdx], node)
    else m.parent = null
    model.push(m)
    real.push(node)
    if (r() < 0.9) { mRefs.set(node.id, m); rRefs.set(node.id, node) }
  }
  for (let i = 0, n = 6 + Math.floor(r() * 30); i < n; i++) addNode()
  nodeRegistryEpoch.value++

  const mismatch = (frame: number, what: string) => {
    const lines: string[] = []
    for (let i = 0; i < model.length; i++) {
      const m = model[i], n = real[i]
      const same = (m._stableFrameCount >= THRESHOLD) === (n._stableFrameCount >= THRESHOLD)
        && (m._unstableFrameCount >= THRESHOLD) === (n._unstableFrameCount >= THRESHOLD)
        && Math.min(m._stableFrameCount, THRESHOLD) === Math.min(n._stableFrameCount, THRESHOLD)
        && Math.min(m._unstableFrameCount, THRESHOLD) === Math.min(n._unstableFrameCount, THRESHOLD)
        && m._autoLayer === n._autoLayer
      if (!same) lines.push(`node#${i} kind=${m.kind} model(s=${m._stableFrameCount},u=${m._unstableFrameCount},auto=${m._autoLayer}) real(s=${n._stableFrameCount},u=${n._unstableFrameCount},auto=${n._autoLayer})`)
    }
    return lines.length ? `seed ${seed} frame ${frame} (${what}): ${lines.slice(0, 4).join("; ")}` : null
  }

  for (let frame = 0; frame < frames; frame++) {
    // Events between frames. Writes to a registered node's layer key / scroll
    // container, and changes to the registry's membership, are what a traversal
    // does, and a traversal bumps `nodeRegistryEpoch` (the candidate list is
    // cached per epoch), so each such event bumps it here too.
    const events = Math.floor(r() * 4)
    let what = ""
    for (let e = 0; e < events; e++) {
      const k = r()
      const i = Math.floor(r() * model.length)
      if (k < 0.3) {
        // Reconciler mutation on the real node (the real bumpNodeMutation), mirrored by the oracle bump.
        // The real setter path needs a layout object (real nodes always have one).
        const savedLayout = real[i].layout
        if (!savedLayout) real[i].layout = { x: 0, y: 0, width: 0, height: 0 }
        setProp(real[i], "backgroundColor", Math.floor(r() * 0xffffff) * 256 + 255, undefined)
        real[i].layout = savedLayout
        oracleBump(model[i])
        what += "bump "
      } else if (k < 0.4) {
        const key = pick(LAYER_KEYS); model[i]._layerKey = key; real[i]._layerKey = key as never; nodeRegistryEpoch.value++; what += "key "
      } else if (k < 0.5) {
        const sc = r() < 0.5 ? 0 : 7; model[i]._scrollContainerId = sc; real[i]._scrollContainerId = sc; nodeRegistryEpoch.value++; what += "scroll "
      } else if (k < 0.57) {
        const d = !model[i].destroyed; model[i].destroyed = d; real[i].destroyed = d; what += "destroy "
      } else if (k < 0.65) {
        const rect = r() < 0.1 ? undefined : randomRect(r); model[i].layout = rect; real[i].layout = (rect ? { ...rect } : rect) as never; what += "layout "
      } else if (k < 0.72) {
        addNode(); nodeRegistryEpoch.value++; what += "add "
      } else if (k < 0.8) {
        mRefs.delete(model[i].id); rRefs.delete(real[i].id); nodeRegistryEpoch.value++; what += "remove "
      } else if (k < 0.85) {
        if (!mRefs.has(model[i].id)) { mRefs.set(model[i].id, model[i]); rRefs.set(real[i].id, real[i]) }
        nodeRegistryEpoch.value++
        what += "readd "
      } else {
        const a = !model[i]._autoLayer; model[i]._autoLayer = a; real[i]._autoLayer = a; what += "auto "
      }
    }

    // Traversal-side reader (promotion / demotion) on every node, before the update.
    const promotable = r() < 0.7
    mBudget.left = 3; rBudget.left = 3
    for (let i = 0; i < model.length; i++) {
      const p = promotable || i % 2 === 0
      demoteOrPromote(model[i], p, mBudget)
      demoteOrPromote(real[i], p, rBudget)
    }
    const m0 = mismatch(frame, what + "traverse")
    if (m0) return m0

    // The frame: a background slot (maybe) plus layer slots.
    const dirty = r() < 0.2 ? null : randomRect(r)
    const mSlots: MSlot[] = []
    const rSlots: PreparedLayerSlot[] = []
    const mBoundary = new Map<string, number>()
    const rBoundary = new Map<string, LayerBoundary>()
    const push = (isBackground: boolean, key: string, d: DamageRect | null) => {
      mSlots.push({ isBackground, key, dirtyRect: d })
      rSlots.push({ isBackground, slot: { key }, dirtyRect: d ? { ...d } : null } as unknown as PreparedLayerSlot)
    }
    if (r() < 0.9) push(true, "bg", dirty)
    const layerSlots = Math.floor(r() * 3)
    for (let s = 0; s < layerSlots; s++) {
      const i = Math.floor(r() * model.length)
      const key = "layer:" + i
      push(false, key, r() < 0.5 ? randomRect(r) : null)
      if (r() < 0.85) {
        mBoundary.set(key, model[i].id)
        rBoundary.set(key, { nodeId: real[i].id } as LayerBoundary)
      }
    }
    if (r() < 0.1) push(true, "bg2", r() < 0.5 ? null : randomRect(r))
    oracleUpdate(mSlots, mBoundary, mRefs)
    candidate(rSlots, rBoundary, rRefs)
    const m1 = mismatch(frame, what + "update")
    if (m1) return m1
  }
  return null
}

describe("updateLayerStabilityCounters is decision-equivalent to the original algorithm", () => {
  test("200 seeds x 200 frames", () => {
    const failures: string[] = []
    for (let seed = 1; seed <= 200; seed++) {
      const m = runSeed(seed, 200, updateLayerStabilityCounters)
      if (m) failures.push(m)
    }
    expect(failures).toEqual([])
  })

  test("the harness detects deliberately wrong variants", () => {
    // Wrong 1: a clean frame forgets to reset the unstable counter.
    const noUnstableReset: Candidate = (slots, boundaries, refs) => {
      updateLayerStabilityCounters(slots, boundaries, refs)
      for (const node of refs.values()) if (node._stableFrameCount === 1 && node._unstableFrameCount === 0 && node.id % 3 === 0) node._unstableFrameCount = 1
    }
    // Wrong 2: counters saturate one step too early for stability (threshold 2).
    const saturatesAtTwo: Candidate = (slots, boundaries, refs) => {
      updateLayerStabilityCounters(slots, boundaries, refs)
      for (const node of refs.values()) if (node._stableFrameCount >= 3 && node.id % 2 === 0) node._stableFrameCount = 2
    }
    // Wrong 3: ignores eligibility (also updates nodes in scroll containers).
    const ignoresScroll: Candidate = (slots, boundaries, refs) => {
      const saved = new Map<TGENode, number>()
      for (const node of refs.values()) if (node._scrollContainerId !== 0) { saved.set(node, node._scrollContainerId); node._scrollContainerId = 0 }
      updateLayerStabilityCounters(slots, boundaries, refs)
      for (const [node, id] of saved) node._scrollContainerId = id
    }
    // Wrong 4: skips nodes that are already stable even when the dirty rect now covers them.
    const skipsStableNodes: Candidate = (slots, boundaries, refs) => {
      const frozen: Array<[TGENode, number]> = []
      for (const node of refs.values()) if (node._stableFrameCount >= THRESHOLD) frozen.push([node, node._stableFrameCount])
      updateLayerStabilityCounters(slots, boundaries, refs)
      for (const [node, s] of frozen) { node._stableFrameCount = s; node._unstableFrameCount = 0 }
    }
    for (const [name, wrong] of Object.entries({ noUnstableReset, saturatesAtTwo, ignoresScroll, skipsStableNodes })) {
      let caught = 0
      for (let seed = 1; seed <= 30; seed++) if (runSeed(seed, 200, wrong)) caught++
      expect({ name, caught: caught > 0 }).toEqual({ name, caught: true })
    }
  })
})

// ── End to end ─────────────────────────────────────────────────────────────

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

function fnv(text: string): string {
  let h = 0x811c9dc5
  for (let i = 0; i < text.length; i++) { h ^= text.charCodeAt(i); h = Math.imul(h, 0x01000193) >>> 0 }
  return h.toString(16).padStart(8, "0")
}

function recordScene(): { digest: string; autoFrames: number; layerFrames: string[] } {
  const frameRecs: unknown[] = []
  const names = new Map<number, string>()
  const named = new Map<string, TGENode>()
  const backend = {
    name: "stub",
    beginFrame: (f: Record<string, unknown>) => { frameRecs.push(["begin", f.dirtyLayerCount, f.layerCount, f.fullRepaint]); return { strategy: "final-frame" } },
    paint: (ctx: { graph: { ops: Array<Record<string, unknown>> }; layer: Record<string, unknown> | null; offsetX: number; offsetY: number }) => {
      frameRecs.push(["paint", ctx.layer ? [ctx.layer.key, ctx.layer.z, ctx.layer.dirtyRect, ctx.layer.repaintRect, ctx.layer.bounds] : null, ctx.offsetX, ctx.offsetY,
        ctx.graph.ops.map((op) => [op.kind, names.get(op.nodeId as number) ?? op.nodeId, op.x, op.y, op.width, op.height, op.color, op.clipBounds ?? null, op.cornerRadius ?? null, (op as { text?: string }).text ?? null])])
      return { output: "skip-present", strategy: "final-frame" }
    },
    reuseLayer: (ctx: { layer: { key: string } }) => { frameRecs.push(["reuse", ctx.layer.key]); return true },
    endFrame: () => ({ output: "none", strategy: "final-frame" }),
  }
  const loop = createRenderLoop(term(), { backend: backend as never })
  bindLoop(loop)
  const unsub = onGlobalDirty(() => {})
  const el = (name: string, type: string, props: Record<string, unknown>, parent: TGENode) => {
    const n = createElement(type)
    for (const k in props) setProp(n, k, props[k], undefined)
    insertNode(parent, n)
    names.set(n.id, name)
    named.set(name, n)
    return n
  }
  const label = (name: string, content: string, parent: TGENode) => {
    const t = createElement("text")
    setProp(t, "color", 0xd4d4d4ff, undefined)
    setProp(t, "fontSize", 11, undefined)
    insertNode(parent, t)
    insertNode(t, solidCreateTextNode(content))
    names.set(t.id, name)
    named.set(name, t)
  }
  const app = el("app", "box", { width: W, height: H, backgroundColor: 0x101014ff, direction: "column", gap: 4 }, loop.root)
  const top = el("top", "box", { width: W, height: 70, direction: "row", gap: 6 }, app)
  const panels: TGENode[] = []
  for (let i = 0; i < 3; i++) {
    const p = el("panel" + i, "box", { width: 70, height: 70, backgroundColor: 0x20203aff + i * 0x2000, cornerRadius: 4, hoverStyle: { backgroundColor: 0x40406aff } }, top)
    label("panelt" + i, "P" + i, p)
    panels.push(p)
  }
  const ticker = el("ticker", "box", { width: 120, height: 70, backgroundColor: 0x331111ff }, top)
  label("tickert", "tick", ticker)
  const mid = el("mid", "box", { width: W, height: 74, direction: "row", gap: 6 }, app)
  for (let i = 3; i < 9; i++) {
    const p = el("panel" + i, "box", { width: 60 + (i % 2) * 4, height: 74, backgroundColor: 0x20203aff + i * 0x2000, cornerRadius: 4 }, mid)
    label("panelt" + i, "P" + i, p)
    panels.push(p)
  }
  const list = el("list", "box", { width: 300, height: 70, backgroundColor: 0x181820ff, scrollY: true, scrollId: "e2e-list", direction: "column", gap: 2 }, app)
  for (let i = 0; i < 40; i++) {
    const row = el("row" + i, "box", { width: "100%", height: 24, backgroundColor: 0x1a1a2eff + (i % 5) * 0x100, hoverStyle: { backgroundColor: 0x3a3a4aff } }, list)
    label("rowt" + i, "Row " + i, row)
  }

  const frames: string[] = []
  let autoFrames = 0
  const layerFrames: string[] = []
  const step = (f: number) => {
    // Deterministic script: ticker colour changes every frame, one panel every 7th frame,
    // pointer sweeps across panels and rows, scrolling in bursts, occasional idle frames.
    if (f % 40 < 12) setProp(ticker, "backgroundColor", 0x331111ff + (f % 16) * 0x100000, undefined)
    if (f % 23 === 3) setProp(panels[3 + (f % 6)], "backgroundColor", 0x20203aff + (f % 11) * 0x10000, undefined)
    const px = 10 + ((f * 37) % 380), py = f % 17 < 4 ? 160 + ((f * 5) % 60) : 10 + ((f * 53) % 60)
    if (f % 5 !== 4) loop.feedPointer(px, py, false)
    if (f >= 40 && f < 70 && f % 3 === 0) createScrollHandle("e2e-list").scrollBy(-23)
    if (f >= 90 && f < 100) createScrollHandle("e2e-list").scrollBy(17)
    if (f === 120) setProp(panels[4], "width", 80, undefined)
    if (f >= 135 && f < 140) setProp(ticker, "backgroundColor", 0x113311ff + f * 0x1000, undefined)
  }
  for (let f = 0; f < 160; f++) {
    frameRecs.length = 0
    step(f)
    loop.frame()
    const autos: string[] = []
    for (const [name, node] of named) if (node._autoLayer) autos.push(name)
    if (autos.length) autoFrames++
    const rec = JSON.stringify([f, frameRecs, autos]).replace(/layer:(\d+)/g, (_m, id) => "layer:" + (names.get(Number(id)) ?? "?" + id))
    frames.push(rec)
    layerFrames.push(autos.join(","))
  }
  unsub(); unbindLoop(); loop.destroy(); setFrameProfileSink(null); resetScrollHandles()
  return { digest: fnv(frames.join("\n")), autoFrames, layerFrames }
}

function cleanGlobals() {
  resetFrameTracking()
  resetCompositorPathState()
  resetActiveAnimations()
  resetScrollHandles()
}
afterEach(cleanGlobals)

// Recorded from the implementation before the counter loop was optimised
// (RECORD_LAYER_DIGEST=1 prints the current values).
// The digest includes one record per scripted frame. Since pointer moves that
// cannot change anything observable no longer mark the loop dirty, 28 of the 160
// frames (pointer moved over static content, no hover/move-handler change) are
// early-returns and record [] instead of an identical begin/reuse sequence. The
// other 132 frames, and the auto-layer set of every one of the 160 frames, are
// byte-identical to the previous implementation (digest "6afcb79e" under the
// legacy always-wake policy, reproducible with setLegacyPointerWake(true)).
//
// The recorded frames include the per-node damage rectangles. With partial emission opted out
// (VEXART_PARTIAL_EMIT=0, the whole-frame path) they are the historical ones (layout box, plus
// 32 px for pointer/state changes); while partial emission is requested, which is the default,
// they are the node's effect-expanded bounds (loop/damage-bounds.ts), which has its own digest
// below (it also records the extra repaints partial emission makes). The whole-frame digest
// therefore must not move with partial-emission work, and the tests that are about it pin the
// mode explicitly.
const EXPECTED_DIGEST = "c814bbf2"
const EXPECTED_AUTO_FRAMES = 103
const EXPECTED_PARTIAL_DIGEST = "e7eec775"

/** Run `fn` with VEXART_PARTIAL_EMIT set to `value` (`undefined`: unset, the default). */
function withPartialEmit<T>(value: string | undefined, fn: () => T): T {
  const previous = process.env.VEXART_PARTIAL_EMIT
  if (value === undefined) delete process.env.VEXART_PARTIAL_EMIT
  else process.env.VEXART_PARTIAL_EMIT = value
  try {
    return fn()
  } finally {
    if (previous === undefined) delete process.env.VEXART_PARTIAL_EMIT
    else process.env.VEXART_PARTIAL_EMIT = previous
  }
}

describe("scripted scene: layer assignments and render commands", () => {
  test("deterministic across runs", () => {
    const a = recordScene()
    cleanGlobals()
    const b = recordScene()
    expect(b.digest).toBe(a.digest)
    expect(b.layerFrames).toEqual(a.layerFrames)
  })

  test("matches the recording from the unmodified implementation (partial emission opted out)", () => {
    const a = withPartialEmit("0", recordScene)
    if (process.env.RECORD_LAYER_DIGEST) console.log(`RECORDED digest=${a.digest} autoFrames=${a.autoFrames} auto=${[...new Set(a.layerFrames)].join("|")}`)
    expect(a.autoFrames).toBe(EXPECTED_AUTO_FRAMES)
    expect(a.digest).toBe(EXPECTED_DIGEST)
  })

  test("with partial emission requested (the default), damage rectangles are the effect-expanded bounds", () => {
    for (const value of [undefined, "1", "on", "force"]) {
      const a = withPartialEmit(value, recordScene)
      expect(a.autoFrames).toBe(EXPECTED_AUTO_FRAMES)
      expect(a.digest).toBe(EXPECTED_PARTIAL_DIGEST)
      cleanGlobals()
    }
  })

  test("every spelling of the opt-out records the whole-frame digest", () => {
    for (const value of ["0", "false", "OFF", " off "]) {
      expect(withPartialEmit(value, recordScene).digest).toBe(EXPECTED_DIGEST)
      cleanGlobals()
    }
  })
})
