import { afterEach, describe, expect, test } from "bun:test"
import { getActiveEngineContext } from "../context"
import { createNode, insertChild, type TGENode } from "../ffi/node"
import { createScrollHandle, resetScrollHandles } from "../loop/scroll"
import { setProp } from "../reconciler/reconciler"
import { renderNodeToBufferAfterInteractions } from "./render-to-buffer"

// A scroll container must show exactly what a fresh mount at the same offset
// shows, including when it returns to the origin offset (0, 0).

const WIDTH = 240
const HEIGHT = 240
const VIEW = 160
const PITCH = 40
const ROWS = 20

function node(props: Record<string, unknown>, children: TGENode[] = []) {
  const result = createNode("box")
  for (const key in props) setProp(result, key, props[key])
  for (const child of children) insertChild(result, child)
  return result
}

function scene() {
  const color = (i: number) => ((0x30 + i * 11) << 24 | (0xe0 - i * 9) << 16 | (0x40 + i * 5) << 8 | 0xff) >>> 0
  const cells = Array.from({ length: ROWS }, (_, i) => node({ width: 200, height: PITCH - 4, backgroundColor: color(i) }))
  const list = node({ width: 200, height: VIEW, scrollY: true, scrollId: "origin-list", direction: "column", gap: 4 }, cells)
  return node({ width: WIDTH, height: HEIGHT, padding: 10, backgroundColor: 0x101014ff }, [list])
}

/** Renders the scene after moving the container through `offsets`; returns the pixels after each move. */
async function sweep(offsets: number[]) {
  const frames: Uint8Array[] = []
  // Scroll state is module-global: a sweep must never leave its offset to the next mount.
  resetScrollHandles()
  try {
    await renderNodeToBufferAfterInteractions(scene(), WIDTH, HEIGHT, async (helpers) => {
      const handle = createScrollHandle("origin-list")
      for (const offset of offsets) {
        handle.scrollTo(offset)
        await helpers.frame()
        const pixels = helpers.readPixels?.()
        if (!pixels) throw new Error("readPixels unavailable")
        frames.push(pixels)
      }
    }, 2, { forceLayerRepaint: false })
  } finally {
    resetScrollHandles()
  }
  return frames
}

function firstDifference(a: Uint8Array, b: Uint8Array) {
  if (a.length !== b.length) return `length ${a.length} vs ${b.length}`
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return `byte ${i} (pixel ${(i >> 2) % WIDTH},${Math.floor(i / 4 / WIDTH)}): ${a[i]} vs ${b[i]}`
  return null
}

async function expectMatchesFreshMounts(offsets: number[]) {
  const moved = await sweep(offsets)
  for (let i = 0; i < offsets.length; i++) {
    const fresh = (await sweep([offsets[i]]))[0]
    const diff = firstDifference(moved[i], fresh)
    if (diff) throw new Error(`step ${i} (offset ${offsets[i]}) differs from a fresh mount: ${diff}`)
  }
  // Guard against a vacuous sweep: distinct offsets must produce distinct pixels.
  const distinct = new Set(offsets).size
  const seen = new Set(moved.map((pixels) => Bun.hash(pixels)))
  expect(seen.size).toBe(distinct)
}

afterEach(() => resetScrollHandles())

describe("scroll container returning to the origin offset", () => {
  test("0 -> -40 -> 0 (row-aligned)", () => expectMatchesFreshMounts([0, -40, 0]))
  test("0 -> -37 -> 0 (clip edge cuts a row)", () => expectMatchesFreshMounts([0, -37, 0]))
  test("starting at -37, then 0, then back", () => expectMatchesFreshMounts([-37, 0, -37, 0]))
  test("long sweep through 0 and past it", () => expectMatchesFreshMounts([-20, -60, -20, 0, -20, -60, 0, -13, 0]))
  test("wheel deltas: down, down, back up to the origin", async () => {
    const frames: Uint8Array[] = []
    resetScrollHandles()
    try {
      await renderNodeToBufferAfterInteractions(scene(), WIDTH, HEIGHT, async (helpers) => {
        const loop = getActiveEngineContext()!.loop
        loop.feedPointer(40, 40, false)
        for (const dy of [-40, -37, 77, 0, -37, 37]) {
          loop.feedScroll(0, dy)
          await helpers.frame()
          frames.push(helpers.readPixels!()!)
        }
      }, 2, { forceLayerRepaint: false })
    } finally {
      resetScrollHandles()
    }
    const expected = [-40, -77, 0, 0, -37, 0]
    for (let i = 0; i < expected.length; i++) {
      const fresh = (await sweep([expected[i]]))[0]
      const diff = firstDifference(frames[i], fresh)
      if (diff) throw new Error(`wheel step ${i} (offset ${expected[i]}) differs from a fresh mount: ${diff}`)
    }
  })
})
