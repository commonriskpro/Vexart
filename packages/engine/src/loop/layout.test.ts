import { describe, expect, test } from "bun:test"
import { createNode, insertChild } from "../ffi/node"
import { sortNodesByStackingPaintOrder } from "./layout"

describe("sortNodesByStackingPaintOrder", () => {
  test("keeps descendant z-index scoped to its parent context", () => {
    const root = createNode("box")
    const upper = createNode("box")
    const upperChild = createNode("box")
    const lower = createNode("box")
    const escapingChild = createNode("box")

    upper.props = { floating: "parent", zIndex: 20 }
    lower.props = { floating: "parent", zIndex: 10 }
    escapingChild.props = { floating: "parent", zIndex: 999 }

    insertChild(root, upper)
    insertChild(root, lower)
    insertChild(upper, upperChild)
    insertChild(lower, escapingChild)

    expect(sortNodesByStackingPaintOrder([upperChild, escapingChild, upper, lower])).toEqual([
      lower,
      escapingChild,
      upper,
      upperChild,
    ])
  })
})
