import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test"
import { resolve } from "node:path"
import { CanvasContext } from "../ffi/canvas"
import { createNode, createTextNode, insertChild, type TGENode, type TGENodeKind } from "../ffi/node"
import {
  BACKDROP_CACHE_MIN_WORK,
  backdropCacheCounters,
  resetBackdropCacheCounters,
  setBackdropCacheEnabledForTesting,
  setBackdropCacheMinWorkForTesting,
} from "../ffi/backdrop-result-cache"
import { settleImageLoads } from "../loop/image"
import { createScrollHandle, resetScrollHandles } from "../loop/scroll"
import { setProp } from "../reconciler/reconciler"
import { renderNodeToBufferAfterInteractions } from "./render-to-buffer"

// The backdrop cache may only skip work, never change a pixel. Every variant
// renders the same >=30-frame sequence with the cache disabled and enabled and
// requires every frame's composited bytes to match.

const WIDTH = 480
const HEIGHT = 320
const FRAMES = 32
const imagePath = resolve(import.meta.dir, "../../../../scripts/visual-test/tmux-scenes/fixtures/quadrants.png")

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

type Scene = {
  root: TGENode
  /** Mutates the scene before frame `index` is rendered. */
  step: (index: number) => void | Promise<void>
}

type Options = {
  blur?: number
  panelRadius?: number | Record<string, number>
  panelProps?: Record<string, unknown>
  backdropExtra?: (cells: TGENode[]) => TGENode[]
}

/** Cells, then a blurred panel overlapping them, then a sibling after it. */
function glass(options: Options = {}) {
  const cells = Array.from({ length: 24 }, (_, i) =>
    node("box", { width: 70, height: 50, backgroundColor: ((0x20 + i * 9) << 24 | (0x90 - i * 3) << 16 | 0xc0 << 8 | 0xff) >>> 0, cornerRadius: 6 }, [label(`cell ${i}`)]))
  const extra = options.backdropExtra ? options.backdropExtra(cells) : cells
  // Rows of six: wrapping is not a layout feature, and an op overflowing the
  // target would take the offscreen crop path (a fresh image handle per frame).
  const rows = Array.from({ length: Math.ceil(extra.length / 6) }, (_, r) =>
    node("box", { width: WIDTH - 8, height: 54, direction: "row", gap: 4 }, extra.slice(r * 6, r * 6 + 6)))
  const strip = node("box", { width: WIDTH, height: 250, direction: "column", gap: 4, padding: 4, backgroundColor: 0x101820ff }, rows)
  const inner = node("box", { width: 100, height: 30, backgroundColor: 0xff0000ff }, [label("inside")])
  const panel = node("box", {
    width: 300, height: 160, marginLeft: 90, marginTop: -200, padding: 10,
    backgroundColor: 0xffffff30, backdropBlur: options.blur ?? 10, cornerRadius: options.panelRadius ?? 14,
    ...options.panelProps,
  }, [inner])
  const after = node("box", { width: 60, height: 20, marginLeft: 10, marginTop: 40, backgroundColor: 0x808080ff })
  const root = node("box", { width: WIDTH, height: HEIGHT, direction: "column", backgroundColor: 0x000000ff }, [strip, panel, after])
  return { root, strip, panel, inner, after, cells }
}

async function run(make: () => Scene, enabled: boolean) {
  setBackdropCacheEnabledForTesting(enabled)
  resetBackdropCacheCounters()
  const scene = make()
  const frames: Uint8Array[] = []
  let counters = { ...backdropCacheCounters }
  await renderNodeToBufferAfterInteractions(scene.root, WIDTH, HEIGHT, async (helpers) => {
    // Count only the stepped frames (the harness renders warm-up and trailing frames).
    resetBackdropCacheCounters()
    for (let i = 0; i < FRAMES; i++) {
      await scene.step(i)
      await helpers.frame()
      const pixels = helpers.readPixels?.()
      if (!pixels) throw new Error("readPixels unavailable")
      frames.push(pixels)
    }
    counters = { ...backdropCacheCounters }
  }, 2)
  return { frames, counters }
}

function firstDifference(a: Uint8Array, b: Uint8Array) {
  if (a.length !== b.length) return `length ${a.length} vs ${b.length}`
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return `byte ${i}: ${a[i]} vs ${b[i]}`
  return null
}

async function expectIdentical(name: string, make: () => Scene) {
  const off = await run(make, false)
  const on = await run(make, true)
  expect(off.counters.hits + off.counters.misses).toBe(0)
  for (let i = 0; i < FRAMES; i++) {
    const diff = firstDifference(off.frames[i], on.frames[i])
    if (diff) throw new Error(`${name}: frame ${i} differs with the cache on (${diff})`)
  }
  return on.counters
}

beforeAll(() => {
  // Small scenes sit under the production cost gate; lower it so they exercise the cache.
  setBackdropCacheMinWorkForTesting(0)
})

// Bun runs every file of a directory in one process: restore the production gate
// so later files do not silently exercise the cache.
afterAll(() => setBackdropCacheMinWorkForTesting(BACKDROP_CACHE_MIN_WORK))

afterEach(() => {
  setBackdropCacheEnabledForTesting(true)
  resetScrollHandles()
})

const toggle = (i: number, a: number, b: number) => (i % 2 === 0 ? a : b)

describe("backdrop cache is pixel-identical", () => {
  test("hover inside the panel (backdrop static): hits after the first frame", async () => {
    const counters = await expectIdentical("hover inside", () => {
      const s = glass()
      return { root: s.root, step: (i) => { setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff)) } }
    })
    expect(counters.hits).toBeGreaterThanOrEqual(FRAMES - 4)
  })

  test("sibling painted after the panel changes: hits", async () => {
    const counters = await expectIdentical("later sibling", () => {
      const s = glass()
      return { root: s.root, step: (i) => { setProp(s.after, "backgroundColor", toggle(i, 0x808080ff, 0xff8000ff)) } }
    })
    expect(counters.hits).toBeGreaterThanOrEqual(FRAMES - 4)
  })

  test("backdrop changes every frame: only misses, same pixels", async () => {
    const counters = await expectIdentical("moving backdrop", () => {
      const s = glass()
      return { root: s.root, step: (i) => { setProp(s.cells[5], "backgroundColor", (0x40 + i * 5) << 24 | 0x0080c0ff) } }
    })
    expect(counters.hits).toBe(0)
  })

  test("backdrop changes every fourth frame", async () => {
    const counters = await expectIdentical("occasionally changing backdrop", () => {
      const s = glass()
      return { root: s.root, step: (i) => {
        setProp(s.cells[7], "backgroundColor", (0x40 + Math.floor(i / 4) * 20) << 24 | 0x0080c0ff)
        setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff))
      } }
    })
    expect(counters.hits).toBeGreaterThan(0)
    expect(counters.misses).toBeGreaterThan(1)
  })

  test("text changes in the backdrop", async () => {
    const texts: TGENode[] = []
    const counters = await expectIdentical("backdrop text", () => {
      texts.length = 0
      const s = glass({
        backdropExtra: (cells) => cells.map((cell, i) => {
          const text = node("text", { color: 0xffffffff, fontSize: 14 })
          const content = createTextNode(`text ${i}`)
          insertChild(text, content)
          texts.push(content)
          insertChild(cell, text)
          return cell
        }),
      })
      return {
        root: s.root,
        step: (i) => {
          // Glyphs that were never rasterised before grow the atlas mid-sequence.
          if (i % 3 === 0) setProp(texts[3], "text", `edit ${i} éñü${String.fromCharCode(0x4e00 + i)}`)
          setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff))
        },
      }
    })
    expect(counters.hits).toBeGreaterThan(0)
  })

  test("blur radius and filter params change", async () => {
    await expectIdentical("filter params", () => {
      const s = glass()
      return {
        root: s.root,
        step: (i) => {
          setProp(s.panel, "backdropBlur", 4 + (i % 4) * 4)
          if (i % 5 === 0) setProp(s.panel, "backdropBrightness", 1 + (i % 2) * 0.3)
        },
      }
    })
  })

  test("panel moves and resizes", async () => {
    await expectIdentical("moving panel", () => {
      const s = glass()
      return {
        root: s.root,
        step: (i) => {
          setProp(s.panel, "marginLeft", 60 + (i % 6) * 10)
          if (i % 7 === 0) setProp(s.panel, "width", 260 + (i % 3) * 20)
          if (i % 9 === 0) setProp(s.panel, "height", 140 + (i % 2) * 20)
        },
      }
    })
  })

  test("per-corner radii", async () => {
    const counters = await expectIdentical("corner radii", () => {
      const s = glass({ panelRadius: { tl: 4, tr: 24, br: 8, bl: 30 } })
      return { root: s.root, step: (i) => { setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff)) } }
    })
    expect(counters.hits).toBeGreaterThan(0)
  })

  test("stacked blurs: lower one changes, upper one static", async () => {
    await expectIdentical("stacked", () => {
      const s = glass()
      const upper = node("box", {
        width: 200, height: 100, marginLeft: 140, marginTop: -150,
        backgroundColor: 0xffffff20, backdropBlur: 6, cornerRadius: 10,
      })
      insertChild(s.root, upper)
      return { root: s.root, step: (i) => { setProp(s.panel, "backgroundColor", (0x20 + (i % 5) * 8) << 24 | 0xffffff) } }
    })
  })

  test("ancestor transform and opacity", async () => {
    await expectIdentical("ancestor transform", () => {
      const s = glass()
      const wrap = node("box", { width: WIDTH, height: HEIGHT, direction: "column", opacity: 1 }, [s.root])
      return {
        root: wrap,
        step: (i) => {
          setProp(wrap, "opacity", 0.6 + (i % 4) * 0.1)
          setProp(s.root, "transform", { translateX: (i % 5) * 3, translateY: (i % 3) * 2 })
        },
      }
    })
  })

  test("scrolling backdrop", async () => {
    const id = "backdrop-cache-scroll"
    await expectIdentical("scroll", () => {
      const rows = Array.from({ length: 30 }, (_, i) => node("box", { width: "100%", height: 30, flexShrink: 0, backgroundColor: ((i * 40) & 0xff) << 24 | 0x40a0e0ff }, [label(`row ${i}`)]))
      const scroller = node("box", { width: WIDTH, height: 250, scrollY: true, scrollId: id, direction: "column", backgroundColor: 0x203040ff }, rows)
      const panel = node("box", { width: 300, height: 160, marginLeft: 90, marginTop: -200, backgroundColor: 0xffffff30, backdropBlur: 10, cornerRadius: 14 })
      const root = node("box", { width: WIDTH, height: HEIGHT, direction: "column", backgroundColor: 0x000000ff }, [scroller, panel])
      return { root, step: (i) => { createScrollHandle(id).scrollTo(Math.floor(i / 8) * 25) } }
    })
  })

  test("blur panel inside a retained layer", async () => {
    await expectIdentical("layer", () => {
      const s = glass({ panelProps: {} })
      const layer = node("box", { width: WIDTH, height: HEIGHT, direction: "column", layer: true }, [s.root])
      return { root: layer, step: (i) => { setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff)) } }
    })
  })

  test("canvas behind the panel, with and without a display-list hash", async () => {
    for (const stable of [false, true]) {
      await expectIdentical(`canvas stable=${stable}`, () => {
        let tick = 0
        const drawA = (ctx: CanvasContext) => ctx.rect(0, 0, 200, 100, { fill: 0xff8000ff })
        const drawB = (ctx: CanvasContext) => ctx.rect(0, 0, 200, 100, { fill: 0x0080ffff })
        const canvas = node("canvas", { width: 200, height: 100, onDraw: drawA })
        const s = glass({ backdropExtra: (cells) => [canvas, ...cells] })
        return {
          root: s.root,
          step: (i) => {
            tick = stable ? Math.floor(i / 8) : i
            setProp(canvas, "onDraw", tick % 2 === 0 ? drawA : drawB)
            setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff))
          },
        }
      })
    }
  })

  test("image behind the panel loads mid-sequence", async () => {
    await expectIdentical("image load", () => {
      const img = node("img", { width: 120, height: 80 })
      const s = glass({ backdropExtra: (cells) => [img, ...cells] })
      return {
        root: s.root,
        step: async (i) => {
          if (i === 10) setProp(img, "src", imagePath)
          if (i >= 10) await settleImageLoads()
          setProp(s.inner, "backgroundColor", toggle(i, 0xff0000ff, 0x00ff00ff))
        },
      }
    })
  })
})
