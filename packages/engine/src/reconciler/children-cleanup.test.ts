import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { createRoot, createSignal } from "solid-js"
import { createComponent, createElement, For, insert, setProp } from "./reconciler"
import type { TGENode } from "../ffi/node"
import { focusedId, getNodeFocusId, resetFocus, setFocusedId } from "./focus"
import { bindLoop, getCapturedNodeId, setPointerCapture, unbindLoop } from "./pointer"
import { createRenderLoop } from "../loop/loop"

const noop = () => {}
const term: any = { kind: "kitty", caps: { kind: "kitty", kittyGraphics: true, truecolor: true, transmissionMode: "direct" }, size: { cols: 80, rows: 24, pixelWidth: 640, pixelHeight: 384, cellWidth: 8, cellHeight: 16 }, write: noop, rawWrite: noop, writeBytes: noop, beginSync: noop, endSync: noop, onResize: () => noop, onData: () => noop, bgColor: null, fgColor: null, isDark: true, setTitle: noop, writeClipboard: noop, suspend: noop, resume: noop, destroy: noop }
const stub: any = { name: "stub", beginFrame: () => ({ strategy: "final-frame" }), paint: () => ({ output: "skip-present", strategy: "final-frame" }), reuseLayer: () => true, endFrame: () => ({ output: "none", strategy: "final-frame" }) }

beforeEach(() => resetFocus())
afterEach(() => resetFocus())

/** Mount `nodes()` under `parent` through the real Solid reconciler path (insertNode/removeNode). */
function mountList(parent: TGENode, initial: TGENode[]) {
  const [nodes, setNodes] = createSignal(initial)
  const dispose = createRoot((d) => {
    insert(parent, createComponent(For as any, { get each() { return nodes() }, children: (n: TGENode) => n }))
    return d
  })
  return { set: setNodes, dispose }
}

function make(focusId?: string) {
  const node = createElement("box")
  setProp(node, "height", 10, undefined)
  if (focusId) {
    setProp(node, "focusId", focusId, undefined)
    setProp(node, "focusable", true, undefined)
  }
  return node
}

describe("reconciler removal cleanup symmetry (through Solid <For>)", () => {
  test("removing a focused node unregisters it from the focus ring", () => {
    const parent = createElement("box")
    const kids = ["c-a", "c-b", "c-c"].map((id) => make(id))
    const m = mountList(parent, kids)
    expect(parent.children).toEqual(kids)
    expect(parent._focusableCount).toBe(3)
    setFocusedId("c-b")
    expect(focusedId()).toBe("c-b")
    m.set([kids[0], kids[2]])
    expect(getNodeFocusId(kids[1])).toBeUndefined()
    expect(getNodeFocusId(kids[0])).toBe("c-a")
    expect(parent._focusableCount).toBe(2)
    expect(parent.children).toEqual([kids[0], kids[2]])
    expect(kids[2]._siblingIndex).toBe(1)
    m.set([])
    expect(parent._focusableCount).toBe(0)
    expect(parent.children).toEqual([])
    m.dispose()
  })

  test("removing a subtree with focusable descendants unregisters every entry", () => {
    const parent = createElement("box")
    const group = createElement("box")
    const f1 = make("deep-1")
    const f2 = make("deep-2")
    mountList(group, [f1, f2])
    const m = mountList(parent, [group])
    expect(parent._focusableCount).toBe(2)
    setFocusedId("deep-2")
    m.set([])
    expect(getNodeFocusId(f2)).toBeUndefined()
    expect(parent._focusableCount).toBe(0)
    expect(group.destroyed && f1.destroyed && f2.destroyed).toBe(true)
    expect(getNodeFocusId(f1)).toBeUndefined()
  })

  test("removing the node that holds pointer capture releases it; others keep it", () => {
    const parent = createElement("box")
    const loop = createRenderLoop(term, { backend: stub })
    bindLoop(loop)
    const a = make(), b = make()
    const m = mountList(parent, [a, b])
    setPointerCapture(a.id)
    m.set([a])
    expect(getCapturedNodeId()).toBe(a.id)
    m.set([])
    expect(getCapturedNodeId()).not.toBe(a.id)
    unbindLoop(loop)
    loop.destroy()
  })

  test("hover flag is untouched and survivors keep valid indices after removals and shuffles", () => {
    const parent = createElement("box")
    const kids = [make(), make(), make(), make()]
    const m = mountList(parent, kids)
    kids[1]._hovered = true
    m.set([kids[0], kids[2], kids[3]])
    expect(parent.children.map((k) => k._siblingIndex)).toEqual([0, 1, 2])
    expect(kids[1]._hovered).toBe(true)
    m.set([kids[3], kids[0], kids[2]])
    expect(parent.children).toEqual([kids[3], kids[0], kids[2]])
    expect(parent.children.map((k) => k._siblingIndex)).toEqual([0, 1, 2])
  })
})
