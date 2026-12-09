import { describe, expect, test } from "bun:test"
import type { RenderGraphOp } from "../ffi/render-graph"
import { createContentDamageTracker } from "./content-damage"

const BOUNDS = { x: 0, y: 0, width: 400, height: 300 }

const rect = (nodeId: number, x: number, y: number, width: number, height: number, color = 0xff0000ff, extra: Partial<RenderGraphOp> = {}) => ({
  kind: "rectangle", renderObjectId: null, type: 1, x, y, width, height, color, cornerRadius: 0, extra1: 0, extra2: 0,
  radius: 0, image: null, canvas: null, effect: null, nodeId, ...extra,
}) as unknown as RenderGraphOp

const effect = (nodeId: number, x: number, y: number, width: number, height: number, config: Record<string, unknown>) => ({
  kind: "effect", renderObjectId: null, type: 1, x, y, width, height, color: 0, cornerRadius: 0, extra1: 0, extra2: 0, nodeId,
  effect: { color: 0, ...config }, backdrop: null, rect: rect(nodeId, x, y, width, height),
}) as unknown as RenderGraphOp

const backdrop = (nodeId: number, x: number, y: number, width: number, height: number, blur: number) => ({
  ...effect(nodeId, x, y, width, height, { backdropBlur: blur }),
  backdrop: { sampleBounds: { x: x - blur, y: y - blur, width: width + blur * 2, height: height + blur * 2 }, outputBounds: { x, y, width, height } },
}) as unknown as RenderGraphOp

const union = (rects: Array<{ x: number; y: number; width: number; height: number }> | null | undefined) => {
  if (!rects) return rects
  const x0 = Math.min(...rects.map((r) => r.x)), y0 = Math.min(...rects.map((r) => r.y))
  return { x: x0, y: y0, width: Math.max(...rects.map((r) => r.x + r.width)) - x0, height: Math.max(...rects.map((r) => r.y + r.height)) - y0 }
}

describe("content damage tracker", () => {
  test("has no baseline on the first frame, none when nothing changed", () => {
    const tracker = createContentDamageTracker()
    const ops = [rect(1, 0, 0, 50, 50), rect(2, 100, 0, 50, 50)]
    expect(tracker.diff("bg", ops, BOUNDS)).toBeUndefined()
    expect(tracker.diff("bg", ops.map((op) => ({ ...op })), BOUNDS)).toBeNull()
  })

  test("a changed op damages its old and new box, a moved one both places", () => {
    const tracker = createContentDamageTracker()
    tracker.diff("bg", [rect(1, 0, 0, 50, 50), rect(2, 100, 0, 50, 50)], BOUNDS)
    expect(tracker.diff("bg", [rect(1, 0, 0, 50, 50, 0x00ff00ff), rect(2, 100, 0, 50, 50)], BOUNDS)).toEqual([{ x: 0, y: 0, width: 50, height: 50 }])
    expect(union(tracker.diff("bg", [rect(1, 0, 0, 50, 50, 0x00ff00ff), rect(2, 200, 100, 50, 50)], BOUNDS))).toEqual({ x: 100, y: 0, width: 150, height: 150 })
  })

  test("appearing and vanishing ops are damaged where they are", () => {
    const tracker = createContentDamageTracker()
    tracker.diff("bg", [rect(1, 0, 0, 10, 10)], BOUNDS)
    expect(tracker.diff("bg", [rect(1, 0, 0, 10, 10), rect(2, 300, 200, 20, 20)], BOUNDS)).toEqual([{ x: 300, y: 200, width: 20, height: 20 }])
    expect(tracker.diff("bg", [rect(1, 0, 0, 10, 10)], BOUNDS)).toEqual([{ x: 300, y: 200, width: 20, height: 20 }])
  })

  test("two distant changes stay two rectangles", () => {
    const tracker = createContentDamageTracker()
    tracker.diff("bg", [rect(1, 0, 0, 10, 10), rect(2, 380, 280, 10, 10)], BOUNDS)
    expect(tracker.diff("bg", [rect(1, 0, 0, 10, 10, 1), rect(2, 380, 280, 10, 10, 2)], BOUNDS)).toHaveLength(2)
  })

  test("shadows and glows reach past the layout rectangle by their own extent", () => {
    const tracker = createContentDamageTracker()
    tracker.diff("bg", [effect(1, 100, 100, 50, 50, { glow: { radius: 5, color: 1, intensity: 50 } })], BOUNDS)
    expect(tracker.diff("bg", [effect(1, 100, 100, 50, 50, { glow: { radius: 30, color: 1, intensity: 50 } })], BOUNDS))
      .toEqual([{ x: 40, y: 40, width: 170, height: 170 }])
    const blurred = createContentDamageTracker()
    blurred.diff("bg", [effect(1, 100, 100, 50, 50, {})], BOUNDS)
    expect(blurred.diff("bg", [effect(1, 100, 100, 50, 50, { shadow: { x: 0, y: 24, blur: 36, color: 1 } })], BOUNDS))
      .toEqual([{ x: 28, y: 52, width: 194, height: 194 }])
  })

  test("a backdrop op that samples damaged pixels is damaged too, transitively", () => {
    const tracker = createContentDamageTracker()
    const frame = (color: number) => [
      rect(1, 0, 0, 100, 100, color),
      backdrop(2, 105, 0, 50, 50, 8),
      backdrop(3, 150, 40, 50, 50, 8),
      rect(4, 300, 250, 10, 10),
    ]
    tracker.diff("bg", frame(1), BOUNDS)
    const damage = union(tracker.diff("bg", frame(2), BOUNDS))
    expect(damage).toEqual({ x: 0, y: 0, width: 200, height: 100 })
    // The far rect is untouched: the changed region has no reader there.
    expect(tracker.diff("bg", frame(2), BOUNDS)).toBeNull()
  })

  test("swapped painting order damages only where the two ops overlap", () => {
    const tracker = createContentDamageTracker()
    const a = (order: number) => rect(1, 0, 0, 60, 60, 1, { nodeId: 1 })
    tracker.diff("bg", [a(0), rect(2, 40, 0, 60, 60, 2)], BOUNDS)
    expect(tracker.diff("bg", [rect(2, 40, 0, 60, 60, 2), a(0)], BOUNDS)).toEqual([{ x: 40, y: 0, width: 20, height: 60 }])
  })

  test("layers that stop being drawn lose their baseline", () => {
    const tracker = createContentDamageTracker()
    tracker.diff("a", [rect(1, 0, 0, 10, 10)], BOUNDS)
    tracker.retain(new Set())
    expect(tracker.diff("a", [rect(1, 0, 0, 10, 10)], BOUNDS)).toBeUndefined()
  })

  test("damage is clipped to the layer bounds", () => {
    const tracker = createContentDamageTracker()
    tracker.diff("l", [rect(1, 0, 0, 50, 50)], { x: 0, y: 0, width: 20, height: 20 })
    expect(tracker.diff("l", [rect(1, 0, 0, 50, 50, 5)], { x: 0, y: 0, width: 20, height: 20 })).toEqual([{ x: 0, y: 0, width: 20, height: 20 }])
  })
})
