import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test"
import { createNode, createTextNode, insertChild, type TGENode, type TGENodeKind } from "../ffi/node"
import {
  BACKDROP_CACHE_MIN_WORK,
  backdropCacheCounters,
  backdropCacheLive,
  createBackdropResultCache,
  resetBackdropCacheCounters,
  setBackdropCacheEnabledForTesting,
  setBackdropCacheMinWorkForTesting,
  type BackdropResultRecord,
} from "../ffi/backdrop-result-cache"
import { activeImageHandles } from "../ffi/gpu-composite-ops"
import { setProp } from "../reconciler/reconciler"
import { renderNodeToBufferAfterInteractions } from "./render-to-buffer"

function record(key: string, target: bigint, handle: bigint, bytes = 100): BackdropResultRecord {
  return { key, target, frameId: 0, bounds: { left: 0, top: 0, right: 1, bottom: 1 }, handle, width: 5, height: 5, masked: false, bytes }
}

describe("backdrop result cache ownership", () => {
  test("releases every handle exactly once: eviction, replacement, purge, clear", () => {
    const released: bigint[] = []
    const cache = createBackdropResultCache({ budgetBytes: 250, release: (handle) => released.push(handle) })
    const base = { ...backdropCacheLive }
    cache.set(record("a", 1n, 10n))
    cache.set(record("b", 1n, 11n))
    cache.set(record("c", 2n, 12n))
    expect(cache.bytes).toBe(300)
    cache.get("a", 1) // a is now most recent: b is the oldest
    cache.trim()
    expect(released).toEqual([11n])
    cache.set(record("a", 1n, 13n)) // replacement frees the old handle
    expect(released).toEqual([11n, 10n])
    cache.purgeTarget(1n)
    expect(released).toEqual([11n, 10n, 13n])
    expect(cache.size).toBe(1)
    cache.clear()
    expect(released).toEqual([11n, 10n, 13n, 12n])
    expect(cache.size).toBe(0)
    expect(cache.bytes).toBe(0)
    expect(backdropCacheLive).toEqual(base)
  })

  test("admission: a key is retained only on its second sighting", () => {
    const cache = createBackdropResultCache({ release: () => {} })
    expect(cache.admit("k")).toBe(false)
    expect(cache.admit("k")).toBe(true)
    expect(cache.admit("k")).toBe(false)
    expect(cache.admit("other")).toBe(false)
  })

  test("trim keeps everything while the budget holds and never frees a hit record twice", () => {
    const released: bigint[] = []
    const cache = createBackdropResultCache({ budgetBytes: 1000, release: (handle) => released.push(handle) })
    cache.set(record("a", 1n, 10n))
    cache.trim()
    expect(cache.get("a", 5)?.handle).toBe(10n)
    expect(released).toEqual([])
    cache.clear()
    cache.clear()
    expect(released).toEqual([10n])
  })
})

const WIDTH = 480
const HEIGHT = 320

function node(type: TGENodeKind, props: Record<string, unknown>, children: TGENode[] = []) {
  const result = createNode(type)
  for (const key in props) setProp(result, key, props[key])
  for (const child of children) insertChild(result, child)
  return result
}

function scene() {
  const text = node("text", { color: 0xffffffff, fontSize: 14 })
  insertChild(text, createTextNode("behind the glass"))
  const strip = node("box", { width: WIDTH, height: 250, backgroundColor: 0x203a60ff }, [text])
  const inner = node("box", { width: 100, height: 30, backgroundColor: 0xff0000ff })
  const panel = node("box", { width: 300, height: 160, marginLeft: 90, marginTop: -200, backgroundColor: 0xffffff30, backdropBlur: 10, cornerRadius: 14 }, [inner])
  const root = node("box", { width: WIDTH, height: HEIGHT, direction: "column", backgroundColor: 0x000000ff }, [strip, panel])
  return { root, inner, strip }
}

async function frames(enabled: boolean, gc: boolean, changing = false) {
  setBackdropCacheEnabledForTesting(enabled)
  resetBackdropCacheCounters()
  const { root, inner, strip } = scene()
  const out: Uint8Array[] = []
  let retained = 0
  let before = 0
  await renderNodeToBufferAfterInteractions(root, WIDTH, HEIGHT, async (helpers) => {
    // The harness's two warm-up frames are identical, so they may retain one sprite.
    before = backdropCacheLive.records
    for (let i = 0; i < 40; i++) {
      setProp(inner, "backgroundColor", i % 2 ? 0xff0000ff : 0x00ff00ff)
      if (changing) setProp(strip, "backgroundColor", (0x203a60ff + (i + 1) * 0x10000) >>> 0)
      await helpers.frame()
      if (gc) {
        // The cache must be the owner of its sprites: collecting every
        // unreachable object between frames must not free a handle in use.
        Bun.gc(true)
        await new Promise<void>((resolve) => setTimeout(resolve, 0))
        Bun.gc(true)
      }
      out.push(helpers.readPixels!()!)
    }
    retained = backdropCacheLive.records - before
  }, 2)
  return { out, hits: backdropCacheCounters.hits, retained }
}

beforeAll(() => setBackdropCacheMinWorkForTesting(0))
// Restore the production gate: Bun runs every file of a directory in one process.
afterAll(() => setBackdropCacheMinWorkForTesting(BACKDROP_CACHE_MIN_WORK))
afterEach(() => setBackdropCacheEnabledForTesting(true))

describe("backdrop cache lifecycle", () => {
  test("a backdrop that changes every frame retains nothing", async () => {
    const result = await frames(true, false, true)
    expect(result.hits).toBe(0)
    expect(result.retained).toBe(0)
  })

  test("forced GC between frames never frees a cached sprite; everything is released at destroy", async () => {
    const baseHandles = activeImageHandles.size
    const baseLive = { ...backdropCacheLive }
    const reference = await frames(false, false)
    const cached = await frames(true, true)
    expect(cached.hits).toBeGreaterThan(30)
    for (let i = 0; i < reference.out.length; i++) {
      expect(Buffer.compare(Buffer.from(reference.out[i]), Buffer.from(cached.out[i]))).toBe(0)
    }
    // The loop (and its target manager) is destroyed: no sprite, source or
    // masked copy may remain, and the cache owns nothing.
    expect(backdropCacheLive).toEqual(baseLive)
    expect(activeImageHandles.size).toBe(baseHandles)
  })
})
