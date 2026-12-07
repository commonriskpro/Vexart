import { describe, expect, test } from "bun:test"
import { createNode, insertChild, type TGENode } from "../ffi/node"
import { setProp } from "../reconciler/reconciler"
import { renderNodeToBufferAfterInteractions } from "./render-to-buffer"

// A transformed box is painted from a cached sprite whose native image is owned
// by a GpuRasterImage registered in a FinalizationRegistry. The cache keeps only
// the handle across frames, so unless the cache entry also keeps the owner
// reachable, a GC between two frames frees the image and the sprite vanishes.

const WIDTH = 200
const HEIGHT = 120
const COLORS = [0xff4040ff, 0x40ff40ff, 0x4040ffff, 0xffc020ff]

function node(type: "box", props: Record<string, unknown>, children: TGENode[] = []) {
  const result = createNode(type)
  for (const key in props) setProp(result, key, props[key])
  for (const child of children) insertChild(result, child)
  return result
}

const scene = () => node("box", { width: WIDTH, height: HEIGHT, backgroundColor: 0x203040ff, padding: 10, direction: "column", gap: 4 },
  COLORS.map((color, index) => node("box", { width: 90, height: 20, flexShrink: 0, backgroundColor: color, transform: index % 2 ? { translateX: 20 } : { rotate: 5 } })))

const collect = async () => {
  Bun.gc(true)
  // Finalization callbacks are delivered on a later event-loop turn.
  await new Promise<void>((resolve) => setTimeout(resolve, 0))
  Bun.gc(true)
  await new Promise<void>((resolve) => setTimeout(resolve, 0))
}

describe("transformed sprites survive garbage collection between frames", () => {
  test("a collection between two frames does not change the pixels", async () => {
    const steady = await renderNodeToBufferAfterInteractions(scene(), WIDTH, HEIGHT, async (helpers) => {
      await helpers.frame()
    }, 2)
    const collected = await renderNodeToBufferAfterInteractions(scene(), WIDTH, HEIGHT, async (helpers) => {
      await collect()
      await helpers.frame()
    }, 2)
    const painted = steady.pixels.some((value, index) => index % 4 === 0 && value === 0xff)
    expect(painted).toBe(true)
    expect(Buffer.compare(Buffer.from(collected.pixels), Buffer.from(steady.pixels))).toBe(0)
  })
})
