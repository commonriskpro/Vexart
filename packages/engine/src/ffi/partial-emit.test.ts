import { describe, expect, test } from "bun:test"
import { computeFinalDamage, toComposed, type ComposingLayer } from "./partial-emit"

const layer = (key: string, over: Partial<ComposingLayer> = {}): ComposingLayer => ({
  key, handle: 1n, z: 0, x: 0, y: 0, width: 100, height: 50, opacity: 1, subtreeTransform: null, dirty: null, ...over,
})
const prev = (layers: ComposingLayer[]) => layers.map(toComposed)

describe("computeFinalDamage", () => {
  test("is unknown without a previous composition", () => {
    expect(computeFinalDamage(null, [layer("a")], 200, 100)).toBeNull()
  })
  test("an untouched composition has no damage", () => {
    const layers = [layer("a"), layer("b", { z: 1, x: 50 })]
    expect(computeFinalDamage(prev(layers), layers, 200, 100)).toEqual([])
  })
  test("a repainted region is the damage, padded and clipped to the viewport", () => {
    const before = [layer("a")]
    const now = [layer("a", { dirty: { x: 10, y: 10, width: 20, height: 5 } })]
    expect(computeFinalDamage(prev(before), now, 200, 100)).toEqual([{ x: 9, y: 9, width: 22, height: 7 }])
    const edge = [layer("a", { dirty: { x: 0, y: 45, width: 100, height: 5 } })]
    expect(computeFinalDamage(prev(before), edge, 100, 50)).toEqual([{ x: 0, y: 44, width: 100, height: 6 }])
  })
  test("a moved layer damages where it was and where it is", () => {
    const rects = computeFinalDamage(prev([layer("a")]), [layer("a", { x: 60 })], 400, 100)
    expect(rects).toHaveLength(2)
    expect(rects).toContainEqual({ x: 0, y: 0, width: 101, height: 51 })
    expect(rects).toContainEqual({ x: 59, y: 0, width: 102, height: 51 })
  })
  test("appearing, vanishing, opacity and backing changes damage the layer box", () => {
    const base = [layer("a")]
    expect(computeFinalDamage(prev(base), [layer("a"), layer("b", { z: 1, x: 100, width: 10, height: 10 })], 200, 100)).toEqual([{ x: 99, y: 0, width: 12, height: 11 }])
    expect(computeFinalDamage(prev([layer("a"), layer("b", { z: 1, x: 100, width: 10, height: 10 })]), base, 200, 100)).toEqual([{ x: 99, y: 0, width: 12, height: 11 }])
    expect(computeFinalDamage(prev(base), [layer("a", { opacity: 0.5 })], 200, 100)?.length).toBe(2)
    expect(computeFinalDamage(prev(base), [layer("a", { handle: 2n })], 200, 100)?.length).toBe(2)
  })
  test("a reordered stack damages only where the swapped layers overlap", () => {
    const a = layer("a", { width: 60 }), b = layer("b", { z: 1, x: 40, width: 60 })
    expect(computeFinalDamage(prev([a, b]), [layer("b", { x: 40, width: 60 }), layer("a", { z: 1, width: 60 })], 200, 100))
      .toEqual([{ x: 39, y: 0, width: 22, height: 51 }, { x: 39, y: 0, width: 22, height: 51 }])
    // Same order, new z numbers: nothing changes on screen.
    expect(computeFinalDamage(prev([a, b]), [layer("a", { z: 5, width: 60 }), layer("b", { z: 9, x: 40, width: 60 })], 200, 100)).toEqual([])
  })
  test("a transformed layer takes its whole box", () => {
    const quad = { p0: { x: 10, y: 10 }, p1: { x: 60, y: 20 }, p2: { x: 10, y: 40 }, p3: { x: 60, y: 50 } }
    const t = layer("t", { subtreeTransform: quad, dirty: { x: 12, y: 12, width: 2, height: 2 } })
    expect(computeFinalDamage(prev([t]), [t], 200, 100)).toEqual([{ x: 9, y: 9, width: 52, height: 42 }])
  })
  test("an unknown dirty region means the whole layer", () => {
    const rects = computeFinalDamage(prev([layer("a")]), [layer("a", { dirty: undefined })], 200, 100)
    expect(rects).toEqual([{ x: 0, y: 0, width: 101, height: 51 }])
  })
})
