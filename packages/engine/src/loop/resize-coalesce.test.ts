import { afterEach, describe, expect, test } from "bun:test"
import { createRenderLoop, setFrameProfileSink } from "./loop"
import { createNode, insertChild, parseSizing } from "../ffi/node"
import { getRendererBackend, setRendererBackend, type RendererBackend } from "../ffi/renderer-backend"
import type { Terminal } from "../terminal/index"

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

const noopBackend: RendererBackend = {
  name: "noop-test",
  paint: () => ({ output: "skip-present" }),
  endFrame: () => ({ output: "none", strategy: null }),
}

function mockTerminal(width: number, height: number) {
  const noop = () => {}
  let resizeCb: ((size: Terminal["size"]) => void) | null = null
  const term = {
    kind: "kitty",
    caps: {
      kind: "kitty", kittyGraphics: true, kittyPlaceholder: false, kittyKeyboard: false, sixel: false,
      truecolor: true, mouse: false, mousePixel: false, mousePixelOrigin: 1, focus: false,
      bracketedPaste: false, syncOutput: false, tmux: false, parentKind: null, transmissionMode: "direct",
    },
    size: { cols: width / 8, rows: height / 16, pixelWidth: width, pixelHeight: height, cellWidth: 8, cellHeight: 16 },
    write: noop, rawWrite: noop, writeBytes: noop, beginSync: noop, endSync: noop,
    onResize: (cb: (size: Terminal["size"]) => void) => { resizeCb = cb; return () => { resizeCb = null } },
    onData: () => noop,
    bgColor: null, fgColor: null, isDark: true, setTitle: noop, writeClipboard: noop,
    suspend: noop, resume: noop, destroy: noop,
  } as unknown as Terminal
  return {
    term,
    resize(w: number, h: number) {
      resizeCb?.({ cols: Math.ceil(w / 8), rows: Math.ceil(h / 16), pixelWidth: w, pixelHeight: h, cellWidth: 8, cellHeight: 16 })
    },
  }
}

function setup() {
  const mock = mockTerminal(200, 100)
  const loop = createRenderLoop(mock.term)
  const child = createNode("box")
  child.props = { width: "grow", height: "grow", backgroundColor: 0x203040ff }
  child._widthSizing = parseSizing("grow")
  child._heightSizing = parseSizing("grow")
  insertChild(loop.root, child)
  const sizes: Array<[number, number]> = []
  setFrameProfileSink(() => { sizes.push([loop.root.props.width as number, loop.root.props.height as number]) })
  loop.start()
  return { mock, loop, sizes }
}

describe("resize coalescing", () => {
  const prev = getRendererBackend()
  afterEach(() => {
    setFrameProfileSink(null)
    setRendererBackend(prev)
  })

  test("a single resize renders synchronously with the new size", async () => {
    setRendererBackend(noopBackend)
    const { mock, loop, sizes } = setup()
    await sleep(40)
    const before = sizes.length
    mock.resize(320, 180)
    await Promise.resolve() // same turn: frame runs in a microtask after all subscribers
    expect(sizes.length).toBe(before + 1)
    expect(sizes[sizes.length - 1]).toEqual([320, 180])
    await sleep(40)
    expect(sizes[sizes.length - 1]).toEqual([320, 180])
    loop.destroy()
  })

  test("a backlog of queued resize events renders the first and the last size only", async () => {
    setRendererBackend(noopBackend)
    const { mock, loop, sizes } = setup()
    await sleep(40)
    const before = sizes.length
    // Queue 60 events as separate macrotasks before any of them runs, like a
    // SIGWINCH backlog behind a slow frame.
    for (let i = 1; i <= 60; i++) setTimeout(() => mock.resize(200 + i * 8, 100 + i * 4), 0)
    await sleep(120)
    const resizeFrames = sizes.slice(before).filter(([w, h]) => w !== 200 || h !== 100)
    const seen = new Set(resizeFrames.map(([w, h]) => `${w}x${h}`))
    expect(seen.has("208x104")).toBe(true)
    expect(seen.has(`${200 + 60 * 8}x${100 + 60 * 4}`)).toBe(true)
    expect(seen.size).toBeLessThanOrEqual(3)
    expect(sizes[sizes.length - 1]).toEqual([200 + 60 * 8, 100 + 60 * 4])
    expect(loop.root.props.width).toBe(200 + 60 * 8)
    loop.destroy()
  })

  test("a synchronous burst renders first immediately and the final size next turn", async () => {
    setRendererBackend(noopBackend)
    const { mock, loop, sizes } = setup()
    await sleep(40)
    const before = sizes.length
    for (let i = 1; i <= 30; i++) mock.resize(200 + i * 8, 100 + i * 4)
    await Promise.resolve()
    expect(sizes.length).toBe(before + 1)
    expect(sizes[sizes.length - 1]).toEqual([208, 104])
    await sleep(40)
    expect(sizes[sizes.length - 1]).toEqual([440, 220])
    expect(new Set(sizes.slice(before).map(([w]) => w)).size).toBeLessThanOrEqual(2)
    loop.destroy()
  })

  test("resizes spaced by a turn each render immediately", async () => {
    setRendererBackend(noopBackend)
    const { mock, loop, sizes } = setup()
    await sleep(40)
    const before = sizes.length
    for (let i = 1; i <= 5; i++) {
      mock.resize(200 + i * 8, 100)
      await Promise.resolve()
      expect(sizes.length).toBeGreaterThan(before + i - 1)
      expect(sizes[sizes.length - 1]).toEqual([200 + i * 8, 100])
      await sleep(5)
    }
    loop.destroy()
  })
})
