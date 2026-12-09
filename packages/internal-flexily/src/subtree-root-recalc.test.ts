/**
 * A node that is laid out as its own root (`calculateLayout(w, h)` on a child,
 * as the engine does for root-floating overlays) must not skip that pass when
 * its parent's pass recomputed it with different constraints in between, even
 * though the node is clean and the arguments equal the previous top-level call.
 */
import { expect, it } from "bun:test"
import * as C from "./constants.js"
import { Node } from "./node-zero.js"

it("a top-level pass on a child is not skipped after the parent's pass relaid it out", () => {
  const root = Node.create()
  root.setWidth(640)
  root.setHeight(360)
  root.setPadding(C.EDGE_ALL, 24)
  const overlay = Node.create()
  overlay.setPositionType(C.POSITION_TYPE_ABSOLUTE)
  overlay.setWidthPercent(100)
  overlay.setHeightPercent(100)
  const leaf = Node.create()
  leaf.setWidth(10)
  leaf.setHeight(10)
  overlay.insertChild(leaf, 0)
  root.insertChild(overlay, 0)

  root.calculateLayout(640, 360, C.DIRECTION_LTR)
  overlay.calculateLayout(640, 360, C.DIRECTION_LTR)
  expect(overlay.getComputedWidth()).toBe(640)

  // Dirtying the overlay's subtree makes the parent pass recompute it against
  // its own (padded) content box.
  leaf.setWidth(20)
  root.calculateLayout(640, 360, C.DIRECTION_LTR)
  expect(overlay.getComputedWidth()).toBe(592)
  overlay.calculateLayout(640, 360, C.DIRECTION_LTR)
  expect(overlay.getComputedWidth()).toBe(640)
  expect(overlay.getComputedHeight()).toBe(360)
})
