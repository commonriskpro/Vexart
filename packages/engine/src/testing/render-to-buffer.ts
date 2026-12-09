/**
 * render-to-buffer.ts — Offscreen render path for visual testing.
 *
 * Renders a JSX scene to a raw RGBA pixel buffer without a terminal.
 * Used by scripts/visual-test/runner.ts for golden-image tests.
 *
 * Strategy:
 *   1. Create a mock Terminal (no I/O, kittyGraphics=true)
 *   2. Wrap the GPU backend to capture RGBA pixels from endFrame
 *   3. Mount the component and run one frame
 *   4. Return the captured pixel buffer
 *
 * The GPU backend is GPU-only and works headlessly — libvexart uses wgpu
 * which initialises without a display via offscreen surface.
 *
 * Important: forces final-frame-raw strategy so the composited frame is
 * always available as a single RGBA buffer from endFrame.
 */

import { createComponent } from "solid-js"
import { render as solidRender } from "../reconciler/reconciler"
import type { TGENode } from "../ffi/node"
import { insertChild, removeChild } from "../ffi/node"
import { createRenderLoop } from "../loop/loop"
import { createDirtyTracker, markDirty } from "../reconciler/dirty"
import {
  createEngineContext,
  EngineSolidContext,
  getActiveEngineContext,
  setActiveEngineContext,
  type EngineContext,
} from "../context"
import { createInputManager } from "../loop/input"
import { settleImageLoads } from "../loop/image"
import { setRendererBackend, getRendererBackend } from "../ffi/renderer-backend"
import {
  createGpuRendererBackendForTerminal,
  createGpuRendererBackendForTesting,
  waitForTmuxPresentationForTest,
  type GpuRendererBackend,
} from "../ffi/gpu-renderer-backend"
import { bindLoop, unbindLoop } from "../reconciler/pointer"
import type { Terminal } from "../terminal/index"
import type { RendererBackend, RendererBackendFrameContext, RendererBackendFrameResult } from "../ffi/renderer-backend"

export type RenderToBufferResult = {
  pixels: Uint8Array
  width: number
  height: number
}

/** Test-only choice of where the native presentation bytes are sent. */
export type RenderToBufferPresentation = "offscreen" | "direct" | "shm" | "tmux-shm"

export interface RenderToBufferOptions {
  /**
   * Keep the default offscreen capture for existing golden tests. The two
   * native choices are used only by the tmux packet/pixel parity harness.
   */
  presentation?: RenderToBufferPresentation
  /** Override layer repainting for retained-layer regression tests. */
  forceLayerRepaint?: boolean
  /** Terminal input for the synthetic terminal (a real terminal's replies to the frames sent). */
  onData?: Terminal["onData"]
  /** Keep the engine's own layer strategy instead of forcing the final frame (presenting harnesses). */
  keepLayerStrategy?: boolean
}

type LoopInstance = ReturnType<typeof createRenderLoop>

export type RenderLoopInteractionHelpers = {
  clickAt: (x: number, y: number) => Promise<void>
  pointerMove: (x: number, y: number) => Promise<void>
  keyPress: (key: string, char?: string) => Promise<void>
  frame: () => Promise<void>
  /**
   * A frame of whatever changed, without marking the whole tree dirty first (`frame` does, which
   * makes every frame a full repaint). What a running app does: reactive updates and pointer
   * moves only. Presenting harnesses use it to exercise the engine's real damage tracking.
   */
  settleFrame?: () => Promise<void>
  /** `pointerMove` without the whole-tree dirty mark. */
  pointerMoveTracked?: (x: number, y: number) => Promise<void>
  /** Copy of the composited target after the frames rendered so far. */
  readPixels?: () => Uint8Array | null
  /** The terminal reports a new pixel size (a resize event); renders the frame it causes. */
  resize?: (width: number, height: number) => Promise<void>
}

// ── Mock terminal ────────────────────────────────────────────────────────────

function createMockTerminal(width: number, height: number, presentation: RenderToBufferPresentation, onData?: Terminal["onData"]): Terminal & { emitResize: (width: number, height: number) => void } {
  const noop = () => {}
  const cellWidth = 8
  const cellHeight = 16
  const resizeHandlers = new Set<Parameters<Terminal["onResize"]>[0]>()
  const size = {
    cols: Math.ceil(width / cellWidth),
    rows: Math.ceil(height / cellHeight),
    pixelWidth: width,
    pixelHeight: height,
    cellWidth,
    cellHeight,
  }

  const tmux = presentation === "tmux-shm"
  const shm = tmux || presentation === "shm"
  return {
    kind: "kitty" as const,
    caps: {
      kind: "kitty" as const,
      kittyGraphics: !tmux,
      kittyPlaceholder: tmux,
      kittyKeyboard: false,
      sixel: false,
      truecolor: true,
      mouse: false,
      mousePixel: false,
      mousePixelOrigin: 1,
      focus: false,
      bracketedPaste: false,
      syncOutput: false,
      tmux,
      parentKind: tmux ? "kitty" as const : null,
      // The tmux route is deliberately SHM-only.  Keeping the synthetic
      // terminal's transport explicit prevents a test from accidentally
      // validating a direct Kitty fallback while it is named tmux.
      transmissionMode: shm ? "shm" as const : "direct" as const,
    },
    size,
    write: noop,
    rawWrite: noop,
    writeBytes: noop,
    beginSync: noop,
    endSync: noop,
    onResize: (handler) => {
      resizeHandlers.add(handler)
      return () => void resizeHandlers.delete(handler)
    },
    emitResize: (nextWidth, nextHeight) => {
      size.pixelWidth = nextWidth
      size.pixelHeight = nextHeight
      size.cols = Math.ceil(nextWidth / cellWidth)
      size.rows = Math.ceil(nextHeight / cellHeight)
      resizeHandlers.forEach((handler) => handler({ ...size }))
    },
    onData: onData ?? (() => noop),
    bgColor: null,
    fgColor: null,
    isDark: true,
    setTitle: noop,
    writeClipboard: noop,
    suspend: noop,
    resume: noop,
    destroy: noop,
  }
}

// ── Capturing backend ────────────────────────────────────────────────────────

/**
 * Wraps the GPU backend to suppress the presentation result during the normal
 * offscreen test render. After all frames are rendered, use
 * gpuBackend.readbackForTest() to capture the final composited pixels.
 */
function createCapturingBackend(gpuBackend: GpuRendererBackend): {
  backend: RendererBackend
  readbackPixels: (width: number, height: number) => Uint8Array | null
} {
  const backend: RendererBackend = {
    name: "capturing",
    beginFrame(ctx) {
      return gpuBackend.beginFrame?.(ctx)
    },
    paint(ctx) {
      return gpuBackend.paint(ctx)
    },
    reuseLayer: (ctx) => gpuBackend.reuseLayer?.(ctx),
    compositeRetainedFrame: (ctx) => gpuBackend.compositeRetainedFrame?.(ctx),
    endFrame(ctx: RendererBackendFrameContext): RendererBackendFrameResult | null {
      const result = gpuBackend.endFrame?.(ctx)
      // Suppress any native output that would write to stdout
      return { output: "none", strategy: result?.strategy ?? null }
    },
    destroy: () => gpuBackend.destroy?.(),
  }

  return {
    backend,
    readbackPixels: (width, height) => {
      const raw = gpuBackend.readbackForTest(width, height)
      return raw ? new Uint8Array(raw) : null
    },
  }
}

// ── Main export ──────────────────────────────────────────────────────────────

/**
 * Render a JSX component once to a raw RGBA pixel buffer.
 *
 * @param component - A zero-argument function returning JSX (SolidJS component)
 * @param width     - Viewport width in pixels
 * @param height    - Viewport height in pixels
 * @param frames    - Number of frames to render (default 2: first initialises, second stabilises)
 * @returns { pixels: Uint8Array, width, height }
 */
export async function renderToBuffer(
  component: () => unknown,
  width: number,
  height: number,
  frames = 2,
  options: RenderToBufferOptions = {},
): Promise<RenderToBufferResult> {
  return captureToBuffer(
    width,
    height,
    frames,
    (loop, engineCtx) => solidRender(
      () => createComponent(EngineSolidContext.Provider, {
        value: engineCtx,
        get children() {
          return createComponent(component as any, {})
        },
      }) as any,
      loop.root,
    ),
    undefined,
    options,
  )
}

export async function renderToBufferAfterInteractions(
  component: () => unknown,
  width: number,
  height: number,
  interact: (helpers: RenderLoopInteractionHelpers) => Promise<void> | void,
  frames = 2,
  options: RenderToBufferOptions = {},
): Promise<RenderToBufferResult> {
  return captureToBuffer(
    width,
    height,
    frames,
    (loop, engineCtx) => solidRender(
      () => createComponent(EngineSolidContext.Provider, {
        value: engineCtx,
        get children() {
          return createComponent(component as any, {})
        },
      }) as any,
      loop.root,
    ),
    async (loop, engineCtx, _readPixels, emitResize) => {
      const nextFrame = async () => {
        await new Promise<void>((resolve) => setTimeout(resolve, 0))
        markDirty(undefined, engineCtx.dirty)
        loop.frame()
        await new Promise<void>((resolve) => setTimeout(resolve, 0))
      }
      const helpers: RenderLoopInteractionHelpers = {
        async clickAt(x, y) {
          loop.feedPointer(x, y, true)
          await nextFrame()
          loop.feedPointer(x, y, false)
          await nextFrame()
        },
        async pointerMove(x, y) {
          loop.feedPointer(x, y, false)
          await nextFrame()
        },
        async keyPress(key, char = "") {
          engineCtx.input.dispatchInput({ type: "key", key, char, mods: { shift: false, alt: false, ctrl: false, meta: false } })
          markDirty(undefined, engineCtx.dirty)
          await nextFrame()
        },
        frame: nextFrame,
        async settleFrame() {
          await new Promise<void>((resolve) => setTimeout(resolve, 0))
          loop.frame()
          await new Promise<void>((resolve) => setTimeout(resolve, 0))
        },
        async pointerMoveTracked(x, y) {
          loop.feedPointer(x, y, false)
          await new Promise<void>((resolve) => setTimeout(resolve, 0))
          loop.frame()
          await new Promise<void>((resolve) => setTimeout(resolve, 0))
        },
        async resize(nextWidth, nextHeight) {
          emitResize(nextWidth, nextHeight)
          // The resize frame renders in a microtask; wait for it and anything it schedules.
          await new Promise<void>((resolve) => setTimeout(resolve, 5))
          loop.frame()
          await new Promise<void>((resolve) => setTimeout(resolve, 0))
        },
      }
      await interact(helpers)
    },
    options,
  )
}

/**
 * Render a pre-built TGENode tree once to a raw RGBA pixel buffer.
 * Useful for low-level tests that want to bypass JSX/Solid compilation.
 */
export async function renderNodeToBuffer(
  node: TGENode,
  width: number,
  height: number,
  frames = 2,
  options: RenderToBufferOptions = {},
): Promise<RenderToBufferResult> {
  return captureToBuffer(width, height, frames, (loop) => {
    insertChild(loop.root, node)
    return () => {
      removeChild(loop.root, node)
    }
  }, undefined, options)
}

export async function renderNodeToBufferAfterInteractions(
  node: TGENode,
  width: number,
  height: number,
  interact: (helpers: RenderLoopInteractionHelpers) => Promise<void> | void,
  frames = 2,
  options: RenderToBufferOptions = {},
): Promise<RenderToBufferResult> {
  return captureToBuffer(width, height, frames, (loop) => {
    insertChild(loop.root, node)
    return () => {
      removeChild(loop.root, node)
    }
  }, async (loop, engineCtx, readPixels) => {
    const nextFrame = async () => {
      loop.frame()
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    }
    const helpers: RenderLoopInteractionHelpers = {
      async clickAt(x, y) {
        loop.feedPointer(x, y, true)
        await nextFrame()
        loop.feedPointer(x, y, false)
        await nextFrame()
      },
      async pointerMove(x, y) {
        loop.feedPointer(x, y, false)
        await nextFrame()
      },
      async keyPress(key, char = "") {
        engineCtx.input.dispatchInput({ type: "key", key, char, mods: { shift: false, alt: false, ctrl: false, meta: false } })
        markDirty(undefined, engineCtx.dirty)
        await nextFrame()
      },
      frame: nextFrame,
      readPixels,
    }
    await interact(helpers)
  }, options)
}

async function captureToBuffer(
  width: number,
  height: number,
  frames: number,
  mountScene: (loop: LoopInstance, engineCtx: EngineContext) => () => void,
  interact?: (loop: LoopInstance, engineCtx: EngineContext, readPixels: () => Uint8Array | null, resize: (width: number, height: number) => void) => Promise<void> | void,
  options: RenderToBufferOptions = {},
): Promise<RenderToBufferResult> {
  // The size the capture reads back: a resize during the interaction changes it.
  let captureW = width
  let captureH = height
  // Force final-frame strategy so the GPU backend composites all layers
  // into a single target that readbackForTest() can capture.
  const prevStrategy = process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"]
  if (!options.keepLayerStrategy) process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"] = "final-frame"

  const presentation = options.presentation ?? "offscreen"
  const term = createMockTerminal(width, height, presentation, options.onData)

  const gpuBackend = presentation === "offscreen"
    ? createGpuRendererBackendForTesting()
    : createGpuRendererBackendForTerminal(term)
  const captured = presentation === "offscreen"
    ? createCapturingBackend(gpuBackend)
    : {
        backend: gpuBackend as RendererBackend,
        readbackPixels: (captureWidth: number, captureHeight: number) => {
          const raw = gpuBackend.readbackForTest(captureWidth, captureHeight)
          return raw ? new Uint8Array(raw) : null
        },
      }
  const { backend, readbackPixels } = captured

  // Save + replace the active backend
  const prevBackend = getRendererBackend()
  setRendererBackend(backend)

  const priorActiveCtx = getActiveEngineContext()
  let loop: LoopInstance | null = null
  let engineCtx: EngineContext | null = null
  let dispose: (() => void) | null = null
  let pixels: Uint8Array | null = null
  try {
    try {
      loop = createRenderLoop(term, {
        experimental: {
          forceLayerRepaint: options.forceLayerRepaint ?? true,
          nativePresentation: presentation !== "offscreen" || undefined,
        },
      })

      const dirtyTracker = loop.root._dirtyTracker ?? createDirtyTracker()
      const inputManager = createInputManager()
      engineCtx = createEngineContext({
        root: loop.root,
        loop,
        dirty: dirtyTracker,
        inputManager,
      })
      setActiveEngineContext(engineCtx)

      bindLoop(loop)
      dispose = mountScene(loop, engineCtx)
      markDirty(undefined, dirtyTracker)

      // Run frames — first frame initialises layout, second stabilises
      for (let i = 0; i < frames; i++) {
        loop.frame()
        // Give SolidJS effects a tick to settle between frames
        await new Promise<void>((resolve) => setTimeout(resolve, 0))
        markDirty(undefined, dirtyTracker)
      }

      // Image files are read and decoded asynchronously; a capture must not
      // depend on whether that finished before the last frame. A frame that
      // follows a publication can itself start a decode (the image generation
      // is module-wide: any loop destroyed meanwhile discards the in-flight
      // publication, and the node requests its image again on the next walk),
      // so settle until a frame leaves nothing in flight.
      const settleImages = async () => {
        while (await settleImageLoads()) {
          markDirty(undefined, dirtyTracker)
          loop!.frame()
          await new Promise<void>((resolve) => setTimeout(resolve, 0))
        }
      }
      await settleImages()

      if (interact) {
        await interact(loop, engineCtx, () => {
          const copy = readbackPixels(captureW, captureH)
          return copy ? copy.slice() : null
        }, (nextWidth, nextHeight) => {
          captureW = nextWidth
          captureH = nextHeight
          term.emitResize(nextWidth, nextHeight)
        })
        await new Promise<void>((resolve) => setTimeout(resolve, 0))
        markDirty(undefined, dirtyTracker)
        loop.frame()
        await new Promise<void>((resolve) => setTimeout(resolve, 0))
      }

      await settleImages()

      // The native tmux presenter owns a POSIX SHM segment until the streamed
      // parity receiver consumes and unlinks it.  Do not read the sidecar or
      // destroy the backend before that final upload has been observed.
      if (presentation === "tmux-shm" || presentation === "shm") await waitForTmuxPresentationForTest(gpuBackend)

      // Capture before destroy: destroying the backend releases the target.
      pixels = readbackPixels(captureW, captureH)
    } finally {
      // Keep the active backend installed while loop.destroy() releases native
      // targets and any placeholder image. Restore process-global state last.
      if (loop) {
        try {
          unbindLoop()
        } finally {
          try {
            dispose?.()
          } finally {
            try {
              engineCtx?.destroy()
              if (getActiveEngineContext() === engineCtx) {
                setActiveEngineContext(priorActiveCtx)
              }
            } finally {
              loop.destroy()
            }
          }
        }
      } else {
        // createRenderLoop can fail before it owns the backend. The factory is
        // lazy, but explicitly releasing here also covers a future eager init.
        backend.destroy?.()
      }
    }
  } finally {
    if (getActiveEngineContext() === engineCtx) {
      setActiveEngineContext(priorActiveCtx)
    }
    setRendererBackend(prevBackend)
    if (prevStrategy === undefined) {
      delete process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"]
    } else {
      process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"] = prevStrategy
    }
  }

  if (!pixels) {
    throw new Error(
      `renderToBuffer: no pixels captured after ${frames} frames. ` +
      `Make sure libvexart is built (cargo build --release) and the scene has visible content.`,
    )
  }

  return { pixels, width: captureW, height: captureH }
}
