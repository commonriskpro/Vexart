/**
 * Direct tests of tree bookkeeping: child order, parent links, and the
 * maintained Grid-descendant flag (`_hasGridDescendant`), against brute-force
 * recomputation after every random structural mutation.
 */
import { describe, expect, it } from "bun:test"
import { Node } from "./node-zero.js"

function rng(seed: number): () => number {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

/** Brute-force: does any node strictly below `node` run in Grid mode? */
function bruteHasGridDescendant(node: Node): boolean {
  for (let i = 0; i < node.getChildCount(); i++) {
    const c = node.getChild(i)!
    if (c.isGridMode() || bruteHasGridDescendant(c)) return true
  }
  return false
}

function isGridish(n: Node): boolean {
  return n.isGridMode() || bruteHasGridDescendant(n)
}

interface Model {
  /** Expected children of every node, by identity. */
  kids: Map<Node, Node[]>
  pool: Node[]
}

function check(m: Model, label: string): void {
  for (const n of m.pool) {
    const expected = m.kids.get(n)!
    expect(n.getChildCount(), `${label}: child count`).toBe(expected.length)
    expected.forEach((c, i) => {
      expect(n.getChild(i) === c, `${label}: child order`).toBe(true)
      expect(c.getParent() === n, `${label}: parent link`).toBe(true)
    })
    expect(n.hasGridDescendant(), `${label}: hasGridDescendant`).toBe(bruteHasGridDescendant(n))
    // The incremental bookkeeping itself, not just the derived flag.
    expect(n._gridChildCount, `${label}: grid child count`).toBe(expected.filter(isGridish).length)
    expect(n._gridCounted, `${label}: counted in parent`).toBe(n.getParent() !== null && isGridish(n))
  }
}

function isAncestorOrSelf(a: Node, n: Node): boolean {
  for (let cur: Node | null = n; cur !== null; cur = cur.getParent()) if (cur === a) return true
  return false
}

describe("grid descendant flag", () => {
  it("tracks insert, remove and mode flips along a chain", () => {
    const root = Node.create()
    const mid = Node.create()
    const leaf = Node.create()
    root.insertChild(mid, 0)
    mid.insertChild(leaf, 0)
    expect([root.hasGridDescendant(), mid.hasGridDescendant(), leaf.hasGridDescendant()]).toEqual([false, false, false])
    leaf.setLayoutMode("grid")
    expect([root.hasGridDescendant(), mid.hasGridDescendant(), leaf.hasGridDescendant()]).toEqual([true, true, false])
    const other = Node.create()
    other.setLayoutMode("grid")
    root.insertChild(other, 0)
    leaf.setLayoutMode("flex")
    // root still has a grid child, mid no longer has a grid descendant
    expect([root.hasGridDescendant(), mid.hasGridDescendant()]).toEqual([true, false])
    root.removeChild(other)
    expect(root.hasGridDescendant()).toBe(false)
    // A subtree carrying a grid descendant is detached and re-attached.
    leaf.setLayoutMode("grid")
    root.removeChild(mid)
    expect(root.hasGridDescendant()).toBe(false)
    expect(mid.hasGridDescendant()).toBe(true)
    root.insertChild(mid, 0)
    expect(root.hasGridDescendant()).toBe(true)
  })

  it("free() and reset() of a grid-carrying node keep ancestors consistent", () => {
    const root = Node.create()
    const a = Node.create()
    const g = Node.create()
    g.setLayoutMode("grid")
    root.insertChild(a, 0)
    a.insertChild(g, 0)
    expect(root.hasGridDescendant()).toBe(true)
    a.free()
    expect(root.getChildCount()).toBe(0)
    expect(root.hasGridDescendant()).toBe(false)
    expect(a.hasGridDescendant()).toBe(false)
    expect(g.getParent()).toBe(null)
    const b = Node.create()
    const g2 = Node.create()
    g2.setLayoutMode("grid")
    root.insertChild(b, 0)
    b.insertChild(g2, 0)
    g2.reset()
    expect(root.hasGridDescendant()).toBe(false)
    expect(b.hasGridDescendant()).toBe(false)
  })

  for (let seed = 1; seed <= 60; seed++) {
    it(`random structural mutations, seed ${seed}`, () => {
      const r = rng(seed * 2654435761)
      const pick = <T>(xs: readonly T[]): T => xs[Math.floor(r() * xs.length)]!
      const m: Model = { kids: new Map(), pool: [] }
      const make = (): Node => {
        const n = Node.create()
        m.pool.push(n)
        m.kids.set(n, [])
        if (r() < 0.12) n.setLayoutMode("grid")
        return n
      }
      for (let i = 0; i < 24; i++) make()
      const detach = (n: Node): void => {
        const p = n.getParent()
        if (p) m.kids.set(p, m.kids.get(p)!.filter((c) => c !== n))
      }
      for (let step = 0; step < 400; step++) {
        const n = pick(m.pool)
        const roll = r()
        if (roll < 0.4) {
          // insert (or move) under a node that is not inside n's subtree, at front/back/random
          const p = pick(m.pool)
          if (isAncestorOrSelf(n, p)) continue
          detach(n)
          const list = m.kids.get(p)!
          const at = r() < 0.3 ? 0 : r() < 0.5 ? list.length : Math.floor(r() * (list.length + 1))
          list.splice(at, 0, n)
          p.insertChild(n, at)
        } else if (roll < 0.62) {
          const p = n.getParent()
          if (!p) continue
          detach(n)
          p.removeChild(n)
        } else if (roll < 0.8) {
          n.setLayoutMode(n.isGridMode() ? "flex" : "grid")
        } else if (roll < 0.86) {
          // removing a node that is not a child must be a no-op
          const p = pick(m.pool)
          if (n.getParent() !== p) p.removeChild(n)
        } else if (roll < 0.93) {
          // free(): detaches n and orphans its children
          const p = n.getParent()
          if (p) m.kids.set(p, m.kids.get(p)!.filter((c) => c !== n))
          m.kids.set(n, [])
          n.free()
        } else {
          // reset(): same structural effect as free(), plus the mode goes back to flex
          const p = n.getParent()
          if (p) m.kids.set(p, m.kids.get(p)!.filter((c) => c !== n))
          m.kids.set(n, [])
          n.reset()
        }
        check(m, `seed ${seed} step ${step}`)
      }
    })
  }
})
