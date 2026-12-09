import { describe, expect, test } from "bun:test"
import { createNode } from "../ffi/node"
import { effectPadding, nodeEffectBounds } from "./damage-bounds"
import { expandCommandBoundsForEffects } from "./paint-regional"

const placed = (props: Record<string, unknown>, x = 100, y = 100, width = 80, height = 40) => {
  const node = createNode("box")
  Object.assign(node.props, props)
  node.layout = { x, y, width, height }
  return node
}

describe("effect bounds", () => {
  test("a plain node covers exactly its layout rectangle, grown outward to whole pixels", () => {
    expect(nodeEffectBounds(placed({}))).toEqual({ x: 100, y: 100, width: 80, height: 40 })
    expect(nodeEffectBounds(placed({}, 10.4, 20.5, 5.2, 5))).toEqual({ x: 10, y: 20, width: 6, height: 6 })
  })

  test("glow and shadow reach as far as their capture expansion", () => {
    expect(effectPadding({ glow: { radius: 56, color: 1, intensity: 80 } })).toEqual({ left: 112, top: 112, right: 112, bottom: 112 })
    expect(effectPadding({ shadow: { x: 4, y: 24, blur: 36, color: 1 } })).toEqual({ left: 68, top: 48, right: 76, bottom: 96 })
    const node = placed({ glow: { radius: 56, color: 1, intensity: 80 } })
    const bounds = expandCommandBoundsForEffects({ x: 100, y: 100, width: 80, height: 40 } as never, node)
    expect(nodeEffectBounds(node)).toEqual({ x: bounds.minX, y: bounds.minY, width: bounds.maxX - bounds.minX, height: bounds.maxY - bounds.minY })
  })

  test("interactive variants count, since a state change paints one and erases the other", () => {
    const node = placed({ hoverStyle: { glow: { radius: 48, color: 1, intensity: 90 } }, focusStyle: { shadow: { x: 0, y: 0, blur: 50, color: 1 } } })
    expect(nodeEffectBounds(node)).toEqual({ x: 0, y: 0, width: 280, height: 240 })
  })

  test("an isolating node covers the effects of its descendants", () => {
    const parent = placed({ opacity: 0.5 })
    const child = placed({ shadow: { x: 0, y: 0, blur: 10, color: 1 } }, 300, 100, 20, 20)
    child.parent = parent
    parent.children.push(child)
    expect(nodeEffectBounds(parent)).toEqual({ x: 100, y: 80, width: 240, height: 60 })
  })
})
