import { afterEach, describe, expect, test } from "bun:test"
import { createEffect, createRoot } from "solid-js"
import { resetCompositorPathState, resetFrameTracking } from "../animation/compositor-path"
import { createSpring, createTransition, easing, hasActiveAnimations, resetActiveAnimations } from "./animation"
import { createRenderLoop, setFrameProfileSink } from "./loop"
import { onGlobalLayoutDirty } from "../reconciler/dirty"
import { bindLoop, unbindLoop } from "../reconciler/pointer"
import { createElement, insertNode, setProp } from "../reconciler/reconciler"
import { resetScrollHandles } from "./scroll"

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

type Harness = ReturnType<typeof setup>

function setup() {
  const paints: number[] = []
  const profiles: Array<Record<string, number>> = []
  const backend = {
    name: "stub",
    beginFrame: () => ({ strategy: "final-frame" }),
    paint: (ctx: { graph: { ops: unknown[] } }) => {
      paints.push(ctx.graph.ops.length)
      return { output: "skip-present", strategy: "final-frame" }
    },
    reuseLayer: () => true,
    endFrame: () => ({ output: "none", strategy: "final-frame" }),
  }
  setFrameProfileSink((p) => profiles.push(p as unknown as Record<string, number>))
  const loop = createRenderLoop(term(), { backend: backend as never })
  bindLoop(loop)
  let layoutMarks = 0
  const unsub = onGlobalLayoutDirty(() => { layoutMarks++ })
  const el = (type: string, props: Record<string, unknown>, parent: unknown) => {
    const n = createElement(type)
    for (const k in props) setProp(n, k, props[k], undefined)
    insertNode(parent as never, n)
    return n
  }
  const app = el("box", { width: W, height: H, backgroundColor: 0x101014ff, direction: "column", gap: 4 }, loop.root)
  const rows = [0, 1, 2, 3].map((i) => el("box", { width: 100, height: 20, backgroundColor: 0x1a1a2eff + i * 0x100 }, app))
  return {
    loop, rows, paints, profiles,
    layoutMarks: () => layoutMarks,
    resetCounters() { paints.length = 0; profiles.length = 0; layoutMarks = 0 },
    dispose() {
      unsub(); unbindLoop(); loop.destroy(); setFrameProfileSink(null); resetScrollHandles()
    },
  }
}

let h: Harness | null = null
afterEach(() => {
  h?.dispose()
  h = null
  resetFrameTracking()
  resetCompositorPathState()
  resetActiveAnimations()
})

async function settle(loop: Harness["loop"]) {
  for (let i = 0; i < 4; i++) loop.frame()
}

async function runFrames(loop: Harness["loop"], until: () => boolean, maxMs = 2000) {
  const start = performance.now()
  let n = 0
  while (!until() && performance.now() - start < maxMs) {
    await Bun.sleep(4)
    loop.frame()
    n++
  }
  return n
}

const rgba = (v: number) => (((Math.round(v) & 0xff) << 24) | 0x0000ffff) >>> 0

describe("animation ticks mark only what the animated prop invalidates", () => {
  test("colour transition: a frame per tick, no layout, one layer repaint, final value painted", async () => {
    h = setup()
    await settle(h.loop)
    const node = h.rows[0]
    let value = () => 0
    let setTarget = (_t: number) => {}
    createRoot(() => {
      const [v, set] = createTransition(0, { duration: 80, easing: easing.linear })
      value = v
      setTarget = set
      createEffect(() => setProp(node, "backgroundColor", rgba(v()), undefined))
    })
    h.loop.frame()
    h.resetCounters()
    setTarget(255)
    const frames = await runFrames(h.loop, () => !hasActiveAnimations())
    expect(frames).toBeGreaterThan(2)
    expect(value()).toBe(255)
    // layout never recomputed, no layout dirtiness at all
    expect(h.layoutMarks()).toBe(0)
    for (const p of h.profiles) expect(p.layoutComputeMs ?? 0).toBe(0)
    // every tick that changed the colour painted exactly once (no doubled paint)
    expect(h.paints.length).toBeGreaterThan(2)
    expect(h.paints.length).toBeLessThanOrEqual(frames)
    // final colour reached the node's paint state
    expect((node as { props: Record<string, unknown> }).props.backgroundColor).toBe(rgba(255))
  })

  test("a signal read by no node prop still drives frames and ends idle", async () => {
    h = setup()
    await settle(h.loop)
    const [v, setTarget] = createTransition(0, { duration: 40, easing: easing.linear })
    setTarget(10)
    h.resetCounters()
    const frames = await runFrames(h.loop, () => !hasActiveAnimations())
    expect(frames).toBeGreaterThan(1)
    expect(v()).toBe(10)
    expect(h.layoutMarks()).toBe(0)
    expect(hasActiveAnimations()).toBe(false)
  })

  test("width transition relayouts every tick and ends at the exact target", async () => {
    h = setup()
    await settle(h.loop)
    const node = h.rows[1]
    let setTarget = (_t: number) => {}
    createRoot(() => {
      const [v, set] = createTransition(100, { duration: 80, easing: easing.linear })
      setTarget = set
      createEffect(() => setProp(node, "width", Math.round(v()), undefined))
    })
    h.loop.frame()
    h.resetCounters()
    const seen: number[] = []
    setTarget(250)
    const frames = await runFrames(h.loop, () => { seen.push(node.layout.width); return !hasActiveAnimations() })
    h.loop.frame()
    expect(node.layout.width).toBe(250)
    expect(h.layoutMarks()).toBeGreaterThanOrEqual(frames - 1)
    expect(new Set(seen).size).toBeGreaterThan(2)
    expect(h.profiles.filter((p) => (p.layoutComputeMs ?? 0) > 0).length).toBeGreaterThan(2)
  })

  test("a signal consumed through a derived layout computation still relayouts", async () => {
    h = setup()
    await settle(h.loop)
    const node = h.rows[2]
    let setTarget = (_t: number) => {}
    createRoot(() => {
      const [v, set] = createTransition(20, { duration: 60, easing: easing.linear })
      setTarget = set
      createEffect(() => setProp(node, "height", Math.max(20, Math.round(v() * 2)), undefined))
    })
    h.loop.frame()
    setTarget(60)
    await runFrames(h.loop, () => !hasActiveAnimations())
    h.loop.frame()
    expect(node.layout.height).toBe(120)
  })

  test("a spring retargeted mid-flight keeps animating to the new target", async () => {
    h = setup()
    await settle(h.loop)
    const [v, setTarget] = createSpring(0, { stiffness: 300, damping: 30 })
    setTarget(100)
    await runFrames(h.loop, () => v() > 20, 1000)
    expect(hasActiveAnimations()).toBe(true)
    setTarget(-50)
    expect(hasActiveAnimations()).toBe(true)
    await runFrames(h.loop, () => !hasActiveAnimations(), 4000)
    expect(v()).toBeCloseTo(-50, 1)
    expect(hasActiveAnimations()).toBe(false)
  })

  test("an animation started on an idle loop wakes it, and the loop idles again afterwards", async () => {
    h = setup()
    await settle(h.loop)
    h.loop.start()
    await Bun.sleep(60) // let the loop go idle
    const node = h.rows[3]
    let setTarget = (_t: number) => {}
    createRoot(() => {
      const [v, set] = createTransition(0, { duration: 80, easing: easing.linear })
      setTarget = set
      createEffect(() => setProp(node, "backgroundColor", rgba(v()), undefined))
    })
    await Bun.sleep(40)
    h.resetCounters()
    setTarget(255) // no manual frame(): only the loop's own timer may run it
    await Bun.sleep(400)
    expect(hasActiveAnimations()).toBe(false)
    expect(h.paints.length).toBeGreaterThan(1)
    expect((node as { props: Record<string, unknown> }).props.backgroundColor).toBe(rgba(255))
    // no perpetual frames once finished
    await Bun.sleep(100)
    h.resetCounters()
    await Bun.sleep(300)
    expect(h.profiles.length).toBe(0)
  })
})
