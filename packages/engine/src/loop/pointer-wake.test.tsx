import { afterEach, describe, expect, test } from "bun:test"
import { createSignal } from "solid-js"
import { mount } from "../mount"
import { setFrameProfileSink } from "./loop"
import { setLegacyPointerWake } from "./pointer-wake"
import { useDrag } from "../reconciler/drag"
import { createGpuRendererBackendForTesting } from "../ffi/gpu-renderer-backend"
import { getRendererBackend, setRendererBackend, type RendererBackend } from "../ffi/renderer-backend"
import type { Terminal } from "../terminal/index"

const W = 320
const H = 240

function createMockTerminal(): { terminal: Terminal; emit: (data: string) => void } {
  const noop = () => {}
  let handler: ((data: Buffer) => void) | null = null
  return {
    terminal: {
      kind: "kitty",
      caps: {
        kind: "kitty", kittyGraphics: true, kittyPlaceholder: false, kittyKeyboard: false, sixel: false,
        truecolor: true, mouse: true, mousePixel: true, mousePixelOrigin: 1, focus: false,
        bracketedPaste: false, syncOutput: false, tmux: false, parentKind: null, transmissionMode: "direct",
      },
      size: { cols: W / 8, rows: H / 16, pixelWidth: W, pixelHeight: H, cellWidth: 8, cellHeight: 16 },
      write: noop, rawWrite: noop, writeBytes: noop, beginSync: noop, endSync: noop,
      onResize: () => noop,
      onData: (next) => { handler = next; return () => { if (handler === next) handler = null } },
      bgColor: null, fgColor: null, isDark: true, setTitle: noop, writeClipboard: noop,
      suspend: noop, resume: noop, destroy: noop,
    },
    emit: (data) => handler?.(Buffer.from(data)),
  }
}

const noopBackend: RendererBackend = {
  name: "noop-test",
  paint: () => ({ output: "skip-present" }),
  endFrame: () => ({ output: "none", strategy: null }),
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))
// SGR pixel mode, origin 1: coordinates are sent +1.
const move = (x: number, y: number) => `\x1b[<35;${x + 1};${y + 1}M`
const press = (x: number, y: number) => `\x1b[<0;${x + 1};${y + 1}M`
const dragTo = (x: number, y: number) => `\x1b[<32;${x + 1};${y + 1}M`
const release = (x: number, y: number) => `\x1b[<0;${x + 1};${y + 1}m`

/*
 * Scene (y ranges): header 0-39 (plain), hover A 40-79 (x 0-199) with nested
 * hover inner (x 20-79), mover 80-119 (onMouseMove), drag 120-159, spacer
 * (signal height) then hover B, plain filler.
 */
type Probe = {
  moves: number
  drags: number
  pressed: number
  hovers: string[]
  setSpacer: (v: number) => void
}

function scene(probe: Probe) {
  const [spacer, setSpacer] = createSignal(0)
  probe.setSpacer = setSpacer
  const drag = useDrag({ onDrag: () => { probe.drags++ } })
  return (
    <box width={W} height={H} direction="column" backgroundColor={0x101820ff}>
      <box width={W} height={40} backgroundColor={0x202020ff} />
      <box
        width={200} height={40} backgroundColor={0x203040ff} direction="row"
        hoverStyle={{ backgroundColor: 0x406080ff }}
        onMouseOver={() => probe.hovers.push("A+")}
        onMouseOut={() => probe.hovers.push("A-")}
      >
        <box width={20} height={30} />
        <box
          width={60} height={30} backgroundColor={0x304050ff}
          hoverStyle={{ backgroundColor: 0x80a0c0ff }}
          onMouseOver={() => probe.hovers.push("I+")}
          onMouseOut={() => probe.hovers.push("I-")}
        />
      </box>
      <box width={200} height={40} backgroundColor={0x302030ff} onMouseMove={() => { probe.moves++ }} />
      <box
        ref={drag.dragProps.ref}
        width={200} height={40} backgroundColor={0x203020ff}
        onMouseDown={drag.dragProps.onMouseDown}
        onMouseMove={drag.dragProps.onMouseMove}
        onMouseUp={drag.dragProps.onMouseUp}
        onPress={() => { probe.pressed++ }}
      />
      <box width={W} height={spacer()} />
      <box
        width={200} height={30} backgroundColor={0x402030ff}
        hoverStyle={{ backgroundColor: 0xc06080ff }}
        onMouseOver={() => probe.hovers.push("B+")}
        onMouseOut={() => probe.hovers.push("B-")}
      />
    </box>
  )
}

type Step = { name: string; events: string[]; expectFrames?: "zero" | "some" }

async function run(legacy: boolean, steps: Step[], onReady?: (probe: Probe) => void) {
  setLegacyPointerWake(legacy)
  const probe: Probe = { moves: 0, drags: 0, pressed: 0, hovers: [], setSpacer: () => {} }
  const { terminal, emit } = createMockTerminal()
  let frames = 0
  setFrameProfileSink(() => { frames++ })
  const handle = mount(() => scene(probe), terminal)
  const log: Array<{ name: string; frames: number; hovers: string; moves: number; drags: number; pressed: number }> = []
  try {
    await sleep(80)
    onReady?.(probe)
    for (const step of steps) {
      await sleep(60)
      frames = 0
      const before = probe.hovers.length
      const movesBefore = probe.moves
      const dragsBefore = probe.drags
      const pressedBefore = probe.pressed
      for (const event of step.events) emit(event)
      await sleep(80)
      log.push({
        name: step.name,
        frames,
        hovers: probe.hovers.slice(before).join(","),
        moves: probe.moves - movesBefore,
        drags: probe.drags - dragsBefore,
        pressed: probe.pressed - pressedBefore,
      })
    }
  } finally {
    handle.destroy()
    setFrameProfileSink(null)
    setLegacyPointerWake(false)
  }
  return log
}

const wiggle = (x0: number, y: number, n: number) => Array.from({ length: n }, (_, i) => move(x0 + (i % 5), y))

describe("pointer wake policy", () => {
  const prev = getRendererBackend()
  afterEach(() => setRendererBackend(prev))

  test("moves over static UI with no hover change run zero frames", async () => {
    setRendererBackend(noopBackend)
    const steps: Step[] = [
      { name: "park", events: [move(260, 200)] },
      { name: "idle-wiggle", events: wiggle(250, 200, 40) },
      { name: "plain-header-wiggle", events: wiggle(100, 10, 40) },
    ]
    const fresh = await run(false, steps)
    const legacy = await run(true, steps)
    expect(fresh[1]!.frames).toBe(0)
    expect(fresh[2]!.frames).toBe(0)
    expect(legacy[1]!.frames).toBeGreaterThan(0)
  })

  test("hover enter/leave wake exactly the frames the legacy policy ran, same order", async () => {
    setRendererBackend(noopBackend)
    const steps: Step[] = [
      { name: "park", events: [move(260, 200)] },
      { name: "enter-A", events: [move(150, 60)] },
      { name: "wiggle-inside-A", events: wiggle(150, 60, 20) },
      { name: "enter-inner", events: [move(40, 60)] },
      { name: "leave-inner-stay-A", events: [move(120, 60)] },
      { name: "leave-A", events: [move(260, 60)] },
      { name: "enter-B-region-none", events: [move(150, 190)] },
    ]
    const fresh = await run(false, steps)
    const legacy = await run(true, steps)
    for (const idx of [1, 3, 4, 5]) {
      expect(fresh[idx]!.hovers).toBe(legacy[idx]!.hovers)
      expect(fresh[idx]!.frames).toBe(legacy[idx]!.frames)
      expect(fresh[idx]!.frames).toBeGreaterThan(0)
    }
    expect(fresh.map((s) => s.hovers)).toEqual(legacy.map((s) => s.hovers))
    expect(fresh[2]!.frames).toBe(0)
    expect(legacy[2]!.frames).toBeGreaterThan(0)
    expect(fresh[3]!.hovers).toBe("I+")
    expect(fresh[4]!.hovers).toBe("I-")
  })

  test("a node with a move handler keeps waking frames and receives every move", async () => {
    setRendererBackend(noopBackend)
    const steps: Step[] = [
      { name: "park", events: [move(260, 200)] },
      { name: "over-mover", events: wiggle(100, 100, 20) },
      { name: "away", events: wiggle(250, 200, 20) },
    ]
    const fresh = await run(false, steps)
    const legacy = await run(true, steps)
    expect(fresh[1]!.moves).toBe(legacy[1]!.moves)
    expect(fresh[1]!.moves).toBeGreaterThan(0)
    expect(fresh[1]!.frames).toBe(legacy[1]!.frames)
    expect(fresh[2]!.frames).toBe(0)
  })

  test("press/drag capture keeps one frame per move and delivers drags", async () => {
    setRendererBackend(noopBackend)
    const steps: Step[] = [
      { name: "park", events: [move(260, 200)] },
      { name: "press", events: [press(100, 140)] },
      { name: "drag", events: [dragTo(110, 140), dragTo(300, 200), dragTo(310, 210)] },
      { name: "release", events: [release(310, 210)] },
      { name: "after", events: wiggle(250, 220, 20) },
    ]
    const fresh = await run(false, steps)
    const legacy = await run(true, steps)
    expect(fresh.map((s) => [s.drags, s.pressed])).toEqual(legacy.map((s) => [s.drags, s.pressed]))
    expect(fresh[2]!.drags).toBeGreaterThan(0)
    expect(fresh[2]!.frames).toBe(legacy[2]!.frames)
    expect(fresh[3]!.frames).toBe(legacy[3]!.frames)
    expect(fresh[4]!.frames).toBe(0)
  })

  test("layout that moves a node under a stationary pointer updates hover on the next move, as before", async () => {
    setRendererBackend(noopBackend)
    // Hover B sits at y=160+spacer. Pointer parked at y=175 (plain area first),
    // then the spacer collapses so... start with spacer pushing B away.
    const steps: Step[] = [
      { name: "park-over-future-B", events: [move(100, 175)] },
      { name: "shift", events: [] },
      { name: "nudge", events: [move(101, 175)] },
      { name: "nudge-again", events: [move(102, 175)] },
    ]
    const setup = (probe: Probe) => probe.setSpacer(60)
    const run2 = async (legacy: boolean) => {
      const log = await run(legacy, steps, setup)
      return log
    }
    // Spacer 60 puts B at y=220-249: pointer at 175 is over the spacer. Shrinking
    // the spacer is done below in a second pass through a step hook.
    const fresh = await run2(false)
    const legacy = await run2(true)
    expect(fresh.map((s) => s.hovers)).toEqual(legacy.map((s) => s.hovers))

    // Now the interesting case: layout change first, no move: stale hover in both.
    const withShift = async (legacyPolicy: boolean) => {
      setLegacyPointerWake(legacyPolicy)
      const probe: Probe = { moves: 0, drags: 0, pressed: 0, hovers: [], setSpacer: () => {} }
      const { terminal, emit } = createMockTerminal()
      const handle = mount(() => scene(probe), terminal)
      const out: string[] = []
      try {
        probe.setSpacer(60)
        await sleep(80)
        emit(move(100, 175)) // over spacer, nothing hovered
        await sleep(80)
        probe.setSpacer(0) // B (y 160-189) now under the stationary pointer
        await sleep(80)
        out.push(probe.hovers.join(","))
        emit(move(101, 175))
        await sleep(80)
        out.push(probe.hovers.join(","))
        emit(move(102, 175))
        await sleep(80)
        out.push(probe.hovers.join(","))
      } finally {
        handle.destroy()
        setLegacyPointerWake(false)
      }
      return out
    }
    expect(await withShift(false)).toEqual(await withShift(true))
    expect((await withShift(false))[1]).toBe("B+")
  })

  test("pixels match the legacy always-wake policy along a scripted pointer path", async () => {
    const prevStrategy = process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"]
    process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"] = "final-frame"
    const path = [
      move(260, 200), move(150, 60), move(152, 62), move(40, 60), move(41, 61), move(120, 60),
      move(100, 100), move(101, 101), press(100, 140), dragTo(120, 150), release(120, 150),
      move(260, 60), move(150, 170), move(260, 230),
    ]
    const capture = async (legacy: boolean) => {
      const gpu = createGpuRendererBackendForTesting()
      setRendererBackend(gpu)
      setLegacyPointerWake(legacy)
      const probe: Probe = { moves: 0, drags: 0, pressed: 0, hovers: [], setSpacer: () => {} }
      const { terminal, emit } = createMockTerminal()
      const handle = mount(() => scene(probe), terminal)
      const shots: Uint8Array[] = []
      try {
        await sleep(100)
        for (const event of path) {
          emit(event)
          await sleep(90)
          const raw = gpu.readbackForTest(W, H)
          shots.push(raw ? new Uint8Array(raw).slice() : new Uint8Array(0))
        }
      } finally {
        handle.destroy()
        setLegacyPointerWake(false)
      }
      return shots
    }
    try {
      const fresh = await capture(false)
      const legacy = await capture(true)
      expect(fresh.length).toBe(legacy.length)
      fresh.forEach((shot, idx) => {
        expect(shot.length).toBeGreaterThan(0)
        expect(Buffer.compare(Buffer.from(shot), Buffer.from(legacy[idx]!)), `step ${idx}`).toBe(0)
      })
      expect(Buffer.compare(Buffer.from(fresh[1]!), Buffer.from(fresh[0]!))).not.toBe(0)
    } finally {
      if (prevStrategy === undefined) delete process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"]
      else process.env["VEXART_GPU_FORCE_LAYER_STRATEGY"] = prevStrategy
    }
  })
})
