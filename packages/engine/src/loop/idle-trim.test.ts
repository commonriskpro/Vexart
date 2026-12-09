import { afterEach, expect, test } from "bun:test"
import { createRenderLoop } from "./loop"
import { setRendererBackend, type RendererBackend } from "../ffi/renderer-backend"
import { unbindLoop } from "../reconciler/pointer"
import { markDirty } from "../reconciler/dirty"

function mockTerminal(width = 200, height = 100) {
  let suspended = false
  let destroyed = false
  let dataCb: ((data: Uint8Array) => void) | null = null
  let resizeCb: ((size: any) => void) | null = null

  const term = {
    kind: "kitty" as const,
    caps: {
      kind: "kitty" as const,
      kittyGraphics: true,
      kittyPlaceholder: false,
      kittyKeyboard: false,
      sixel: false,
      truecolor: true,
      mouse: false,
      mousePixel: false,
      mousePixelOrigin: 1,
      focus: false,
      bracketedPaste: false,
      syncOutput: false,
      tmux: false,
      parentKind: null,
      transmissionMode: "direct" as const,
    },
    size: { cols: Math.ceil(width / 8), rows: Math.ceil(height / 16), pixelWidth: width, pixelHeight: height, cellWidth: 8, cellHeight: 16 },
    write() {},
    rawWrite() {},
    writeBytes() {},
    beginSync() {},
    endSync() {},
    onResize(cb: (size: any) => void) {
      resizeCb = cb
      return () => { resizeCb = null }
    },
    onData(cb: (data: Uint8Array) => void) {
      dataCb = cb
      return () => { dataCb = null }
    },
    bgColor: null,
    fgColor: null,
    isDark: true,
    setTitle() {},
    writeClipboard() {},
    suspend() { suspended = true },
    resume() { suspended = false },
    destroy() { destroyed = true },
    emitData(data: Uint8Array) { dataCb?.(data) },
    emitResize(newW: number, newH: number) {
      term.size = { cols: Math.ceil(newW / 8), rows: Math.ceil(newH / 16), pixelWidth: newW, pixelHeight: newH, cellWidth: 8, cellHeight: 16 }
      resizeCb?.(term.size)
    },
    isSuspended: () => suspended,
    isDestroyed: () => destroyed,
  }
  return term
}

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

function loopWith(idleTrimMs: number) {
  let trims = 0
  const backend: RendererBackend = {
    name: "idle-trim-test-backend",
    paint() { return { output: "skip-present", strategy: "skip-present" } },
    trim() { trims++ },
  }
  const loop = createRenderLoop(mockTerminal() as never, { backend, experimental: { idleTrimMs } })
  return { loop, trims: () => trims }
}

afterEach(() => {
  unbindLoop()
  setRendererBackend(null)
})

test("the backend is trimmed once after the loop has been idle, not before", async () => {
  const { loop, trims } = loopWith(40)
  try {
    markDirty()
    loop.frame()
    expect(trims()).toBe(0)
    await wait(15)
    expect(trims()).toBe(0)
    await wait(80)
    expect(trims()).toBe(1)
    await wait(80)
    expect(trims()).toBe(1)
  } finally {
    loop.destroy()
  }
})

test("a frame inside the idle window postpones the trim", async () => {
  const { loop, trims } = loopWith(60)
  try {
    markDirty()
    loop.frame()
    await wait(35)
    markDirty()
    loop.frame()
    await wait(35)
    expect(trims()).toBe(0)
    await wait(70)
    expect(trims()).toBe(1)
  } finally {
    loop.destroy()
  }
})

test("idleTrimMs: 0 never trims, and destroy cancels a pending trim", async () => {
  const off = loopWith(0)
  markDirty()
  off.loop.frame()
  await wait(40)
  expect(off.trims()).toBe(0)
  off.loop.destroy()
  const pending = loopWith(30)
  markDirty()
  pending.loop.frame()
  pending.loop.destroy()
  await wait(70)
  expect(pending.trims()).toBe(0)
})
