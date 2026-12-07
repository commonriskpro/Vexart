import { afterEach, describe, expect, test } from "bun:test"
import { resolve } from "node:path"
import { createNode, createTextNode, insertChild, type TGENode, type TGENodeKind } from "../ffi/node"
import { setScissorClipEnabledForTesting } from "../ffi/gpu-op-packer"
import { createScrollHandle, resetScrollHandles } from "../loop/scroll"
import { setProp } from "../reconciler/reconciler"
import { renderNodeToBufferAfterInteractions } from "./render-to-buffer"

// Ops that straddle a scroll clip take one of two paths: an in-stream hardware
// scissor, or an offscreen crop-and-composite. The scissor path is only allowed
// where it is byte-identical, so every scene here must render the same bytes
// with the scissor path enabled and force-disabled, including the scenes whose
// ops must stay on the offscreen path (translucent, rounded, text, images).

const imagePath = resolve(import.meta.dir, "../../../../scripts/visual-test/tmux-scenes/fixtures/quadrants.png")
const WIDTH = 340
const HEIGHT = 240
const OFFSETS = [0, -7, -22.5, -47.25, -100, -1000]
const COLORS = [0xff4040ff, 0x40ff40ff, 0x4040ffff, 0xffc020ff]

function node(type: TGENodeKind, props: Record<string, unknown>, children: TGENode[] = []) {
  const result = createNode(type)
  for (const key in props) setProp(result, key, props[key])
  for (const child of children) insertChild(result, child)
  return result
}

function label(value: string) {
  const text = node("text", { color: 0xf0f0f0ff, fontSize: 12 })
  insertChild(text, createTextNode(value))
  return text
}

function rows(count: number, make: (index: number) => TGENode) {
  return Array.from({ length: count }, (_, index) => make(index))
}

function scroller(id: string, children: TGENode[], props: Record<string, unknown> = {}) {
  return node("box", { width: WIDTH, height: HEIGHT, backgroundColor: 0x203040ff, padding: 20 }, [
    node("box", { width: 300, height: 200, scrollY: true, scrollId: id, direction: "column", gap: 3, backgroundColor: 0x30405aff, ...props }, children),
  ])
}

function seeded(seed: number) {
  let state = seed
  const next = () => {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0
    return state >>> 8
  }
  const color = (alpha?: number) => (((next() & 0xff) << 24) | ((next() & 0xff) << 16) | ((next() & 0xff) << 8) | (alpha ?? 255)) >>> 0
  return { next, color }
}

const flat = (props: Record<string, unknown>, height = 30) => (index: number) =>
  node("box", { width: "100%", height, flexShrink: 0, backgroundColor: COLORS[index % 4], ...props })

const scenes: Record<string, (id: string) => TGENode> = {
  "opaque fills": (id) => scroller(id, rows(12, flat({}))),
  "opaque fills at fractional layout": (id) => scroller(id, rows(12, flat({}, 27.3)), { gap: 2.6, padding: 0.5 }),
  "opaque random cells": (id) => {
    const random = seeded(4242)
    return scroller(id, rows(30, () => node("box", { width: "100%", height: 21.4, flexShrink: 0, direction: "row", backgroundColor: random.color() },
      rows(40, () => node("box", { width: 7.3, height: 21.4, flexShrink: 0, backgroundColor: random.color(255) })))), { gap: 0.7 })
  },
  "opaque borders": (id) => scroller(id, rows(12, (index) => node("box", { width: "100%", height: 30, flexShrink: 0, borderColor: COLORS[index % 4], borderWidth: 2 }))),
  "opaque per-side borders": (id) => scroller(id, rows(12, (index) => node("box", { width: "100%", height: 30, flexShrink: 0, backgroundColor: 0x405070ff, borderColor: COLORS[index % 4], borderLeft: 3, borderTop: 1, borderBottom: 2 }))),
  "opaque gradients": (id) => {
    const random = seeded(31337)
    return scroller(id, rows(14, (index) => node("box", { width: "100%", height: 34, flexShrink: 0, gradient: index % 2
      ? { type: "linear", from: random.color(255), to: random.color(255), angle: random.next() % 360 }
      : { type: "radial", from: random.color(255), to: random.color(255) } })))
  },
  "translucent fills": (id) => {
    const random = seeded(12345)
    return scroller(id, rows(30, () => node("box", { width: "100%", height: 22, flexShrink: 0, direction: "row", backgroundColor: random.color() },
      rows(40, () => node("box", { width: 7, height: 22, flexShrink: 0, backgroundColor: random.color(1 + (random.next() % 254)) })))), { gap: 0 })
  },
  "translucent gradients": (id) => scroller(id, rows(12, () => node("box", { width: "100%", height: 34, flexShrink: 0, gradient: { type: "linear", from: 0xff000080, to: 0x0000ff40, angle: 20 } }))),
  "rounded fills": (id) => scroller(id, rows(12, (index) => flat({ cornerRadius: [4, 12, 15, 999][index % 4] })(index))),
  "per-corner radii": (id) => scroller(id, rows(12, flat({ cornerRadii: { tl: 14, tr: 2, br: 14, bl: 2 } }))),
  "rounded borders": (id) => scroller(id, rows(12, () => node("box", { width: "100%", height: 30, flexShrink: 0, cornerRadius: 8, borderColor: 0xffffffcc, borderWidth: 2, backgroundColor: 0x40506080 }))),
  "text": (id) => scroller(id, rows(14, (index) => label(`Row ${index} The quick brown fox 0123456789`))),
  "text on opaque fills": (id) => scroller(id, rows(10, (index) => node("box", { width: "100%", height: 30, flexShrink: 0, backgroundColor: COLORS[index % 4], padding: 6 }, [label(`Label ${index} abcXYZ`)]))),
  "images": (id) => scroller(id, rows(8, (index) => node("img", { src: imagePath, width: 120, height: 40 + (index % 2) * 10, flexShrink: 0, objectFit: ["fill", "cover", "contain", "none"][index % 4] }))),
  "shadows": (id) => scroller(id, rows(8, (index) => node("box", { width: 200, height: 30, flexShrink: 0, margin: 8, backgroundColor: COLORS[index % 4], cornerRadius: 6, shadow: { x: 2, y: 4, blur: 8, color: 0x000000a0 } }))),
  "flush shadows": (id) => scroller(id, rows(8, flat({ shadow: { x: 0, y: 3, blur: 6, color: 0x000000a0 } }))),
  "glow": (id) => scroller(id, rows(8, () => node("box", { width: 200, height: 30, flexShrink: 0, margin: 10, backgroundColor: 0x102030ff, cornerRadius: 6, glow: { radius: 8, color: 0x40ffd0ff, intensity: 70 } }))),
  "leaf opacity": (id) => scroller(id, rows(12, flat({ opacity: 0.5 }))),
  "group opacity": (id) => scroller(id, rows(8, (index) => node("box", { width: "100%", height: 40, flexShrink: 0, backgroundColor: COLORS[index % 4], opacity: 0.6, padding: 6 }, [node("box", { width: 100, height: 28, backgroundColor: 0xffffffff })]))),
  "backdrop blur": (id) => scroller(id, rows(8, () => node("box", { width: "100%", height: 36, flexShrink: 0, backgroundColor: 0xffffff30, backdropBlur: 6, cornerRadius: 8 }))),
  "transforms": (id) => scroller(id, rows(8, (index) => node("box", { width: 150, height: 30, flexShrink: 0, backgroundColor: COLORS[index % 4], transform: index % 2 ? { translateX: 20 } : { rotate: 5 } }))),
  "rows wider than the viewport": (id) => scroller(id, rows(10, (index) => node("box", { width: 420, height: 30, flexShrink: 0, backgroundColor: COLORS[index % 4], borderColor: 0xffffffff, borderWidth: 1 }, [label(`wide row text that runs past the right edge ${index}`)]))),
  "rounded scroll container": (id) => scroller(id, rows(12, (index) => node("box", { width: "100%", height: 30, flexShrink: 0, backgroundColor: COLORS[index % 4] }, [label(`r${index}`)])), { cornerRadius: 24 }),
  "layer scroll container": (id) => scroller(id, rows(12, (index) => node("box", { width: "100%", height: 30, flexShrink: 0, backgroundColor: COLORS[index % 4], borderColor: 0xffffff80, borderWidth: 1 }, [label(`L${index}`)])), { layer: true }),
  "nested scroll containers": (id) => scroller(id, [
    ...rows(3, flat({})),
    node("box", { width: "100%", height: 90, flexShrink: 0, scrollY: true, scrollId: `${id}-inner`, direction: "column", gap: 3, backgroundColor: 0x502030ff },
      rows(10, (index) => node("box", { width: "100%", height: 25, flexShrink: 0, backgroundColor: COLORS[(index + 1) % 4], borderColor: 0xffffffff, borderWidth: 1 }, [label(`in ${index}`)]))),
    ...rows(6, flat({})),
  ]),
  "ops past the target edge": () => node("box", { width: WIDTH, height: HEIGHT, backgroundColor: 0x203040ff }, [
    node("box", { width: 400, height: 40, backgroundColor: 0xff4040ff, marginLeft: -30, marginTop: -10 }),
    node("box", { width: 500, height: 200, backgroundColor: 0x40ff40ff, borderColor: 0xffffffff, borderWidth: 2 }, [label("box past the target edge")]),
  ]),
}

async function render(name: string, offset: number, scissor: boolean) {
  const id = `clip-${name}-${offset}-${scissor}`
  setScissorClipEnabledForTesting(scissor)
  try {
    return await renderNodeToBufferAfterInteractions(scenes[name](id), WIDTH, HEIGHT, async (helpers) => {
      for (const target of [id, `${id}-inner`]) createScrollHandle(target).scrollTo(offset)
      await helpers.frame()
    }, 2)
  } finally {
    setScissorClipEnabledForTesting(true)
    resetScrollHandles()
  }
}

afterEach(() => {
  setScissorClipEnabledForTesting(true)
  resetScrollHandles()
})

describe("scissor clipping matches the offscreen crop path", () => {
  for (const name of Object.keys(scenes)) {
    test(name, async () => {
      for (const offset of OFFSETS) {
        const offscreen = await render(name, offset, false)
        const scissored = await render(name, offset, true)
        expect(scissored.pixels.length).toBe(offscreen.pixels.length)
        expect(Buffer.compare(Buffer.from(scissored.pixels), Buffer.from(offscreen.pixels)), `${name} @ ${offset}`).toBe(0)
      }
    })
  }

  test("scrolling changes the pixels, so the comparison is not vacuous", async () => {
    const top = await render("opaque fills", 0, true)
    const scrolled = await render("opaque fills", -47.25, true)
    expect(Buffer.compare(Buffer.from(top.pixels), Buffer.from(scrolled.pixels))).not.toBe(0)
  })
})
