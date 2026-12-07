import { describe, expect, test } from "bun:test"
import { onCleanup } from "solid-js"
import { mount } from "./mount"
import { onPostScroll } from "./reconciler/pointer"
import { onGlobalDirty } from "./reconciler/dirty"
import { createElement, insertNode, setProp } from "./reconciler/reconciler"
import { focusedId } from "./reconciler/focus"
import { onInput, useKeyboard } from "./loop/input"
import { setFrameProfileSink } from "./loop/loop"
import { createSignal } from "solid-js"
import { createNode, createTextNode, insertChild, parseSizing, type TGENode, type TGEProps } from "./ffi/node"
import { getRendererBackend, setRendererBackend, type RendererBackend } from "./ffi/renderer-backend"
import type { Terminal } from "./terminal/index"

function box(props: TGEProps, kids: TGENode[] = []) {
  const node = createNode("box")
  node.props = props
  node._widthSizing = parseSizing(props.width)
  node._heightSizing = parseSizing(props.height)
  kids.forEach((kid) => insertChild(node, kid))
  return node
}

function text(value: string, props: TGEProps = {}) {
  const node = createNode("text")
  node.props = props
  insertChild(node, createTextNode(value))
  return node
}

function createMockTerminal(width: number, height: number): { terminal: Terminal; emit: (data: string) => void } {
  const noop = () => {}
  const cellWidth = 8
  const cellHeight = 16
  const size = {
    cols: Math.ceil(width / cellWidth),
    rows: Math.ceil(height / cellHeight),
    pixelWidth: width,
    pixelHeight: height,
    cellWidth,
    cellHeight,
  }

  let onDataHandler: ((data: Buffer) => void) | null = null

  return {
    terminal: {
      kind: "kitty",
      caps: {
        kind: "kitty",
        kittyGraphics: true,
        kittyPlaceholder: false,
        kittyKeyboard: false,
        sixel: false,
        truecolor: true,
        mouse: true,
        mousePixel: true,
        mousePixelOrigin: 1,
        focus: false,
        bracketedPaste: false,
        syncOutput: false,
        tmux: false,
        parentKind: null,
        transmissionMode: "direct",
      },
      size,
      write: noop,
      rawWrite: noop,
      writeBytes: noop,
      beginSync: noop,
      endSync: noop,
      onResize: () => noop,
      onData: (handler) => {
        onDataHandler = handler
        return () => {
          if (onDataHandler === handler) onDataHandler = null
        }
      },
      bgColor: null,
      fgColor: null,
      isDark: true,
      setTitle: noop,
      writeClipboard: noop,
      suspend: noop,
      resume: noop,
      destroy: noop,
    },
    emit(data: string) {
      onDataHandler?.(Buffer.from(data))
    },
  }
}

const noopBackend: RendererBackend = {
  name: "noop-test",
  paint() {
    return { output: "skip-present" }
  },
  endFrame() {
    return { output: "none", strategy: null }
  },
}

function sleep(ms: number) {
  return new Promise<void>((resolve) => setTimeout(resolve, ms))
}

describe("mount scroll subscriptions", () => {
  test("components can subscribe to onPostScroll during mount render", async () => {
    const prevBackend = getRendererBackend()
    setRendererBackend(noopBackend)

    const { terminal, emit } = createMockTerminal(240, 120)
    let scrollHits = 0

    const handle = mount(() => {
      const unsub = onPostScroll(() => {
        scrollHits += 1
      })
      onCleanup(() => unsub())

      return box({ width: 120, height: 60, scrollY: true }, [
        box({ width: 120, height: 300, backgroundColor: 0x1a1a2eff }, [
          text("content", { color: 0xffffffff }),
        ]),
      ])
    }, terminal)

    try {
      await sleep(20)
      scrollHits = 0

      emit("\x1b[<65;2;2M")
      await sleep(20)

      expect(scrollHits).toBeGreaterThan(0)
    } finally {
      handle.destroy()
      setRendererBackend(prevBackend)
    }
  })
})

describe("mount mouse coordinates (Defect 15)", () => {
  test("clicking a 1-row element at row 0 triggers onPress and onMouseDown centered at cellHeight * 0.5", async () => {
    const prevBackend = getRendererBackend()
    setRendererBackend(noopBackend)

    const cellWidth = 8
    const cellHeight = 16
    const cols = 10
    const rows = 5
    const width = cols * cellWidth
    const height = rows * cellHeight

    const { terminal, emit } = createMockTerminal(width, height)
    let pressedCount = 0
    let mouseDownCount = 0
    let receivedNodeY = -1

    const handle = mount(() => {
      return box({ width, height, direction: "column" }, [
        box({
          width,
          height: cellHeight,
          onPress: () => {
            pressedCount += 1
          },
          onMouseDown: (e) => {
            mouseDownCount += 1
            receivedNodeY = e.nodeY
          },
        }),
      ])
    }, terminal)

    try {
      await sleep(20)

      const targetY = Math.round(cellHeight * 0.5)
      // Emit SGR-Pixel mouse press at row 0 centroid (1-based pixel coordinates)
      emit(`\x1b[<0;1;${targetY + 1}M`)
      await sleep(20)

      expect(mouseDownCount).toBe(1)
      expect(receivedNodeY).toBe(cellHeight * 0.5)

      // Emit SGR-Pixel mouse release at row 0 centroid
      emit(`\x1b[<0;1;${targetY + 1}m`)
      await sleep(20)

      expect(pressedCount).toBe(1)
    } finally {
      handle.destroy()
      setRendererBackend(prevBackend)
    }
  })

  test("clicking an element at the bottom row triggers interaction with centered nodeY", async () => {
    const prevBackend = getRendererBackend()
    setRendererBackend(noopBackend)

    const cellWidth = 8
    const cellHeight = 16
    const cols = 10
    const rows = 5
    const width = cols * cellWidth
    const height = rows * cellHeight

    const { terminal, emit } = createMockTerminal(width, height)
    let bottomPressedCount = 0
    let bottomMouseDownCount = 0
    let bottomNodeY = -1

    const handle = mount(() => {
      return box({ width, height, direction: "column" }, [
        box({ width, height: (rows - 1) * cellHeight }),
        box({
          width,
          height: cellHeight,
          onPress: () => {
            bottomPressedCount += 1
          },
          onMouseDown: (e) => {
            bottomMouseDownCount += 1
            bottomNodeY = e.nodeY
          },
        }),
      ])
    }, terminal)

    try {
      await sleep(20)

      const bottomTargetY = Math.round((rows - 0.5) * cellHeight)
      // Emit SGR-Pixel mouse press at bottom row centroid (1-based pixel coordinates)
      emit(`\x1b[<0;1;${bottomTargetY + 1}M`)
      await sleep(20)

      expect(bottomMouseDownCount).toBe(1)
      expect(bottomNodeY).toBe(cellHeight * 0.5)

      // Emit SGR-Pixel mouse release at bottom row centroid
      emit(`\x1b[<0;1;${bottomTargetY + 1}m`)
      await sleep(20)

      expect(bottomPressedCount).toBe(1)
    } finally {
      handle.destroy()
      setRendererBackend(prevBackend)
    }
  })
})

describe("mount focus events", () => {
  test("focus in/out events do not trigger markDirty or key interaction", async () => {
    const prevBackend = getRendererBackend()
    setRendererBackend(noopBackend)

    const { terminal, emit } = createMockTerminal(80, 40)
    let dirtyCount = 0

    const handle = mount(() => {
      // A subscriber makes the key "handled", which keeps the full dirty mark.
      const stop = onInput(() => {})
      onCleanup(() => stop())
      return box({ width: 80, height: 40 })
    }, terminal)

    try {
      await sleep(20)
      const unsub = onGlobalDirty(() => {
        dirtyCount += 1
      })

      // Emit focus in (\x1b[I) and focus out (\x1b[O)
      emit("\x1b[I")
      await sleep(20)
      emit("\x1b[O")
      await sleep(20)

      expect(dirtyCount).toBe(0)

      // Emit a key to verify onGlobalDirty is indeed triggered on actual key events
      emit("a")
      await sleep(20)
      expect(dirtyCount).toBeGreaterThan(0)

      unsub()
    } finally {
      handle.destroy()
      setRendererBackend(prevBackend)
    }
  })
})

describe("mount key dispatch dirty contract (T4)", () => {
  async function withMount<T>(
    build: () => TGENode,
    run: (ctx: { emit: (d: string) => void; dirty: () => number; frames: () => number }) => Promise<T>,
  ) {
    const prevBackend = getRendererBackend()
    setRendererBackend(noopBackend)
    let frames = 0
    setFrameProfileSink(() => { frames += 1 })
    const { terminal, emit } = createMockTerminal(80, 40)
    let dirtyCount = 0
    const handle = mount(build, terminal)
    try {
      await sleep(30)
      const unsub = onGlobalDirty(() => { dirtyCount += 1 })
      try {
        return await run({ emit, dirty: () => dirtyCount, frames: () => frames })
      } finally {
        unsub()
      }
    } finally {
      handle.destroy()
      setFrameProfileSink(null)
      setRendererBackend(prevBackend)
    }
  }

  function focusableBox(props: TGEProps) {
    const node = createElement("box")
    setProp(node, "width", 40)
    setProp(node, "height", 20)
    for (const [k, v] of Object.entries(props)) setProp(node, k, v)
    setProp(node, "focusable", true)
    return node
  }

  test("a key handled by a node onKeyDown handler marks dirty and draws a frame", async () => {
    let hits = 0
    await withMount(() => focusableBox({ onKeyDown: () => { hits += 1 } }), async ({ emit, dirty, frames }) => {
      const f0 = frames()
      emit("a")
      await sleep(40)
      expect(hits).toBe(1)
      expect(dirty()).toBeGreaterThan(0)
      expect(frames()).toBeGreaterThan(f0)
    })
  })

  test("a key consumed by a global onInput subscriber marks dirty", async () => {
    let seen = 0
    await withMount(() => {
      const unsub = onInput((e) => { if (e.type === "key") seen += 1 })
      onCleanup(() => unsub())
      return box({ width: 40, height: 20 })
    }, async ({ emit, dirty, frames }) => {
      const f0 = frames()
      emit("a")
      await sleep(40)
      expect(seen).toBe(1)
      expect(dirty()).toBeGreaterThan(0)
      expect(frames()).toBeGreaterThan(f0)
    })
  })

  test("a key read through useKeyboard marks dirty", async () => {
    await withMount(() => {
      const kb = useKeyboard()
      const node = box({ width: 40, height: 20 })
      Object.defineProperty(node.props, "probe", { get: () => { kb.key(); return 0 }, enumerable: true })
      return node
    }, async ({ emit, dirty }) => {
      emit("z")
      await sleep(40)
      expect(dirty()).toBeGreaterThan(0)
    })
  })

  test("Tab that changes focus marks dirty and moves focus", async () => {
    let first!: TGENode
    let second!: TGENode
    await withMount(() => {
      first = focusableBox({ focusId: "t4-a" })
      second = focusableBox({ focusId: "t4-b" })
      const root = createElement("box")
      insertNode(root, first)
      insertNode(root, second)
      return root
    }, async ({ emit, dirty, frames }) => {
      expect(focusedId()).toBe("t4-a")
      const f0 = frames()
      emit("\t")
      await sleep(40)
      expect(focusedId()).toBe("t4-b")
      expect(dirty()).toBeGreaterThan(0)
      expect(frames()).toBeGreaterThan(f0)
    })
  })

  test("a handler mutating plain state read by a canvas draw callback is painted on the next frame", async () => {
    let plain = 0
    const seenByDraw: number[] = []
    await withMount(() => {
      const node = focusableBox({
        onKeyDown: () => { plain += 1 },
      })
      const canvas = createElement("canvas")
      setProp(canvas, "width", 20)
      setProp(canvas, "height", 10)
      setProp(canvas, "onDraw", () => { seenByDraw.push(plain) })
      insertNode(node, canvas)
      return node
    }, async ({ emit }) => {
      seenByDraw.length = 0
      emit("a")
      await sleep(60)
      expect(seenByDraw.length).toBeGreaterThan(0)
      expect(seenByDraw[seenByDraw.length - 1]).toBe(1)
    })
  })

  test("a key with no handler anywhere and no focus change marks nothing and schedules no frame", async () => {
    await withMount(() => box({ width: 40, height: 20 }), async ({ emit, dirty, frames }) => {
      const f0 = frames()
      emit("a")
      await sleep(60)
      expect(dirty()).toBe(0)
      expect(frames()).toBe(f0)
    })
  })

  test("Tab with a single focusable (focus does not change) and no handler marks nothing", async () => {
    await withMount(() => focusableBox({ focusId: "t4-only" }), async ({ emit, dirty, frames }) => {
      const f0 = frames()
      emit("\t")
      await sleep(60)
      expect(dirty()).toBe(0)
      expect(frames()).toBe(f0)
    })
  })

  test("a key that no focused handler consumes (focusable without onKeyDown) marks nothing", async () => {
    await withMount(() => focusableBox({ focusId: "t4-plain" }), async ({ emit, dirty }) => {
      emit("x")
      await sleep(60)
      expect(dirty()).toBe(0)
    })
  })
})
