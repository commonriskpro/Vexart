import { describe, expect, test } from "bun:test"
import { createNode, createTextNode, insertChild, parseSizing, removeChild } from "./node"
import type { TGENode, TGEProps } from "./node"
import { syncAllLayoutProps } from "./flex-sync"

function box(props: TGEProps = {}): TGENode {
  const node = createNode("box")
  node.props = props
  node._widthSizing = parseSizing(node.props.width)
  node._heightSizing = parseSizing(node.props.height)
  syncAllLayoutProps(node)
  return node
}

function item(id: number): TGENode {
  return box({ height: 10 + (id % 17), width: 20 + (id % 5) })
}

function makeParent(): TGENode {
  return box({ direction: "column", width: 400, height: 4000, gap: 1 })
}

/** Structural + layout invariants of `parent` against a tree built fresh in the same order. */
function expectMatchesFresh(parent: TGENode, expected: TGENode[]) {
  expect(parent.children).toEqual(expected)
  const flex = parent._flexNode!
  expect(flex.getChildCount()).toBe(expected.length)
  expected.forEach((child, i) => {
    expect(child.parent).toBe(parent)
    expect(child._siblingIndex).toBe(i)
    expect(child.destroyed).toBe(false)
    expect(flex.getChild(i)).toBe(child._flexNode!)
    expect(child._flexNode!.getParent()).toBe(flex)
  })

  const fresh = makeParent()
  const clones = expected.map((child) => {
    const clone = box({ ...child.props })
    insertChild(fresh, clone)
    return clone
  })
  parent._flexNode!.calculateLayout(400, 4000)
  fresh._flexNode!.calculateLayout(400, 4000)
  expected.forEach((child, i) => {
    const a = child._flexNode!
    const b = clones[i]._flexNode!
    expect([a.getComputedLeft(), a.getComputedTop(), a.getComputedWidth(), a.getComputedHeight()]).toEqual([
      b.getComputedLeft(),
      b.getComputedTop(),
      b.getComputedWidth(),
      b.getComputedHeight(),
    ])
  })
}

describe("children order invariants", () => {
  test("insert at start / middle / end, with and without anchor", () => {
    const parent = makeParent()
    const a = item(1), b = item(2), c = item(3), d = item(4), e = item(5), f = item(6)
    insertChild(parent, a)
    expectMatchesFresh(parent, [a])
    insertChild(parent, b, a)
    expectMatchesFresh(parent, [b, a])
    insertChild(parent, c, a)
    expectMatchesFresh(parent, [b, c, a])
    insertChild(parent, d)
    expectMatchesFresh(parent, [b, c, a, d])
    insertChild(parent, e, b)
    expectMatchesFresh(parent, [e, b, c, a, d])
    // anchor that is not a child appends
    insertChild(parent, f, item(99))
    expectMatchesFresh(parent, [e, b, c, a, d, f])
  })

  test("remove front, middle, back and the last child", () => {
    const parent = makeParent()
    const kids = [1, 2, 3, 4, 5, 6].map(item)
    for (const k of kids) insertChild(parent, k)
    removeChild(parent, kids[0])
    expectMatchesFresh(parent, kids.slice(1))
    removeChild(parent, kids[3])
    expectMatchesFresh(parent, [kids[1], kids[2], kids[4], kids[5]])
    removeChild(parent, kids[5])
    expectMatchesFresh(parent, [kids[1], kids[2], kids[4]])
    expect(kids[0].parent).toBeNull()
    expect(kids[0].destroyed).toBe(true)
    expect(kids[0]._flexNode).toBeNull()
    for (const k of [kids[1], kids[2], kids[4]]) removeChild(parent, k)
    expectMatchesFresh(parent, [])
    // removing a non-child is a no-op
    removeChild(parent, kids[0])
    expectMatchesFresh(parent, [])
  })

  test("move / reorder within a parent and across parents", () => {
    const parent = makeParent()
    const other = makeParent()
    const kids = [1, 2, 3, 4, 5].map(item)
    for (const k of kids) insertChild(parent, k)
    insertChild(parent, kids[4], kids[0]) // end -> start
    expectMatchesFresh(parent, [kids[4], kids[0], kids[1], kids[2], kids[3]])
    insertChild(parent, kids[0]) // middle -> end
    expectMatchesFresh(parent, [kids[4], kids[1], kids[2], kids[3], kids[0]])
    insertChild(parent, kids[2], kids[2]) // self-anchor no-op
    expectMatchesFresh(parent, [kids[4], kids[1], kids[2], kids[3], kids[0]])
    insertChild(other, kids[1]) // reparent
    expectMatchesFresh(parent, [kids[4], kids[2], kids[3], kids[0]])
    expectMatchesFresh(other, [kids[1]])
    insertChild(other, kids[3], kids[1])
    expectMatchesFresh(parent, [kids[4], kids[2], kids[0]])
    expectMatchesFresh(other, [kids[3], kids[1]])
  })

  test("replace: remove one child and insert another at the same slot", () => {
    const parent = makeParent()
    const kids = [1, 2, 3].map(item)
    for (const k of kids) insertChild(parent, k)
    const repl = item(9)
    insertChild(parent, repl, kids[1])
    removeChild(parent, kids[1])
    expectMatchesFresh(parent, [kids[0], repl, kids[2]])
  })

  test("sibling indices are correct when read between mutations, and nextSibling lookups work", () => {
    const parent = makeParent()
    const kids = Array.from({ length: 50 }, (_, i) => item(i))
    for (const k of kids) insertChild(parent, k)
    for (let i = 0; i < 25; i++) {
      removeChild(parent, kids[i * 2])
      const live = parent.children
      const probe = live[live.length >> 1]
      expect(probe._siblingIndex).toBe(live.length >> 1)
      expect(parent.children[probe._siblingIndex + 1]).toBe(live[(live.length >> 1) + 1])
    }
  })

  test("seeded randomized insert/remove/move/replace sequences", () => {
    for (const seed of [1, 7, 42, 20260612]) {
      let s = seed
      const rnd = () => {
        s = (s * 1664525 + 1013904223) >>> 0
        return s / 0x100000000
      }
      const parent = makeParent()
      const model: TGENode[] = []
      let nextId = 0
      for (let step = 0; step < 400; step++) {
        const r = rnd()
        if (r < 0.35 || model.length === 0) {
          const n = item(nextId++)
          const anchor = model.length && rnd() < 0.7 ? model[Math.floor(rnd() * model.length)] : undefined
          insertChild(parent, n, anchor)
          model.splice(anchor ? model.indexOf(anchor) : model.length, 0, n)
        } else if (r < 0.6) {
          const n = model.splice(Math.floor(rnd() * model.length), 1)[0]
          removeChild(parent, n)
          expect(n.parent).toBeNull()
          expect(n._flexNode).toBeNull()
        } else if (r < 0.85) {
          const n = model[Math.floor(rnd() * model.length)]
          const anchor = rnd() < 0.7 ? model[Math.floor(rnd() * model.length)] : undefined
          insertChild(parent, n, anchor)
          if (anchor !== n) {
            model.splice(model.indexOf(n), 1)
            model.splice(anchor ? model.indexOf(anchor) : model.length, 0, n)
          }
        } else {
          const at = Math.floor(rnd() * model.length)
          const old = model[at]
          const n = item(nextId++)
          insertChild(parent, n, old)
          removeChild(parent, old)
          model.splice(at, 1, n)
        }
        if (step % 25 === 0) expectMatchesFresh(parent, model)
      }
      expectMatchesFresh(parent, model)
    }
  })

  test("removing a subtree releases the whole subtree and keeps siblings consistent", () => {
    const parent = makeParent()
    const group = box({ direction: "column", width: 50, height: 40 })
    const inner = [item(1), item(2)]
    for (const n of inner) insertChild(group, n)
    const text = createTextNode("hello")
    insertChild(group, text)
    const before = item(3)
    const after = item(4)
    insertChild(parent, before)
    insertChild(parent, group)
    insertChild(parent, after)
    removeChild(parent, group)
    expectMatchesFresh(parent, [before, after])
    expect(group.destroyed).toBe(true)
    expect(group._flexNode).toBeNull()
    for (const n of [...inner, text]) {
      expect(n.destroyed).toBe(true)
      expect(n._flexNode).toBeNull()
    }
    // the detached subtree can be re-mounted and is fully rebuilt
    insertChild(parent, group, after)
    expectMatchesFresh(parent, [before, group, after])
    expect(group.children).toEqual([...inner, text])
    group.children.forEach((n, i) => expect(n._siblingIndex).toBe(i))
  })

  test("focusable counts follow children through insert, move and remove", () => {
    const parent = makeParent()
    const a = item(1), b = item(2)
    a._focusableCount = 1
    b._focusableCount = 2
    insertChild(parent, a)
    insertChild(parent, b)
    expect(parent._focusableCount).toBe(3)
    insertChild(parent, b, a)
    expect(parent._focusableCount).toBe(3)
    removeChild(parent, b)
    expect(parent._focusableCount).toBe(1)
    removeChild(parent, a)
    expect(parent._focusableCount).toBe(0)
  })
})
