/**
 * partial-scenarios.tsx — the scenes the partial-emission harnesses replay (EXPERIMENTAL
 * feature, see docs/packages/native-wgpu-boundary.md). Shared by `partial-equivalence.tsx`
 * (correctness: what the terminal shows must equal a full recomposition, step by step) and
 * `partial-sweep.tsx` (cost: what each scenario sends with the mode off and on).
 *
 * A scenario is deterministic: every change is made by a signal write or an explicit pointer
 * move, never by a clock, so two runs of one scenario render the same frames.
 */

import { mkdtempSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSignal, Show } from "solid-js"

/** What a scenario's `run` can do. `step` mutates, renders one frame of whatever changed and verifies it. */
export type ScenarioContext = {
  step: (label: string, mutate?: () => void | Promise<void>) => Promise<void>
  hover: (label: string, x: number, y: number) => Promise<void>
  resize: (label: string, width: number, height: number) => Promise<void>
  /** Frames of an async image decode: renders until nothing is in flight. */
  settleImages: () => Promise<void>
  /** Scroll offset of a `scrollId` container (non-positive). */
  size: () => { width: number; height: number }
}

export type Scenario = {
  name: string
  width: number
  height: number
  view: () => unknown
  run: (ctx: ScenarioContext, frames: number) => Promise<void>
}

const W = 960
const H = 540

const lineText = (i: number, n: number) => `${String(i + 1).padStart(2, "0")} line #${n}`

export function createScenarios(): Scenario[] {
  const scenarios: Scenario[] = []
  const add = (scenario: Scenario) => scenarios.push(scenario)

  add((() => {
    const [frame, setFrame] = createSignal(0)
    return {
      name: "animated-dashboard", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x141414ff} direction="column" gap={12} padding={24}>
          <box direction="row" gap={12} width="100%" height={56}>
            <box width={56} height={56} backgroundColor={0x4eaed0ff} cornerRadius={28} shadow={{ x: 0, y: 4, blur: 12, color: 0x00000060 }} />
            <box width={200} height={56} backgroundColor={0x1000a0ff + ((frame() * 0x05030100) & 0x7f7f7f00)} cornerRadius={12} padding={12}>
              <text color={0xfafafaff} fontSize={16}>{`Frame ${frame()}`}</text>
            </box>
          </box>
          <box width="100%" height="grow" gradient={{ type: "linear", from: 0x1a1a2eff, to: 0x0a0a0fff, angle: 135 }} cornerRadius={14} padding={16} direction="column" gap={6}>
            {Array.from({ length: 8 }, (_, i) => (
              <box width="100%" height={30} backgroundColor={i % 2 === 0 ? 0xffffff08 : 0x00000000} cornerRadius={4} padding={6} direction="row" gap={8}>
                <text color={0x6b7280ff} fontSize={12}>{String(i + 1).padStart(2, "0")}</text>
                <box width={`${32 + ((i + frame()) % 9) * 7}%`} height={16} backgroundColor={0x4eaed020} cornerRadius={4} />
              </box>
            ))}
          </box>
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= frames; n++) await ctx.step(`${n}`, () => setFrame(n))
      },
    }
  })())

  add((() => {
    const lines = Array.from({ length: 24 }, (_, i) => createSignal(lineText(i, 0)))
    return {
      name: "text-heavy", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x101014ff} padding={16} direction="column" gap={3}>
          {lines.map(([line]) => <text color={0xd4d4d4ff} fontSize={14}>{line()}</text>)}
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= frames; n++) await ctx.step(`${n}`, () => lines[n % lines.length]![1](lineText(n % lines.length, n)))
      },
    }
  })())

  add((() => {
    const [which, setWhich] = createSignal(0)
    return {
      name: "swap-large-damage", width: W, height: H,
      view: () => which() % 2 === 0
        ? (
          <box width={W} height={H} backgroundColor={0x101830ff} padding={40} direction="column" gap={10}>
            <box width="100%" height={120} backgroundColor={0x4eaed0ff} cornerRadius={20} />
            <box width="60%" height={200} backgroundColor={0xa78bfaff} cornerRadius={20} />
          </box>
        )
        : (
          <box width={W} height={H} backgroundColor={0x301810ff} padding={20} direction="row" gap={10}>
            <box width="30%" height="100%" backgroundColor={0xfbbf24ff} cornerRadius={10} />
            <box width="grow" height="70%" backgroundColor={0x34d399ff} cornerRadius={10} />
          </box>
        ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= frames; n++) await ctx.step(`${n}`, () => (n % 6 === 0 ? setWhich(n) : undefined))
      },
    }
  })())

  add({
    name: "hover-small-change", width: W, height: H,
    view: () => (
      <box width={W} height={H} backgroundColor={0x101014ff} padding={48} direction="row" gap={24}>
        <box width={220} height={80} focusable backgroundColor={0x262626ff} hoverStyle={{ backgroundColor: 0x3a3a4aff, borderWidth: 2, borderColor: 0x4eaed0ff }} cornerRadius={12} padding={18}>
          <text color={0xfafafaff} fontSize={18}>Hover A</text>
        </box>
        <box width={220} height={80} focusable backgroundColor={0x262626ff} hoverStyle={{ backgroundColor: 0x3a3a4aff, borderWidth: 2, borderColor: 0x4eaed0ff }} cornerRadius={12} padding={18}>
          <text color={0xfafafaff} fontSize={18}>Hover B</text>
        </box>
      </box>
    ),
    run: async (ctx, frames) => {
      for (let n = 1; n <= frames; n++) await ctx.hover(`${n}`, n % 2 === 0 ? 100 : 380, 90)
    },
  })

  // One line of text changes per frame (a log tail).
  add((() => {
    const [text, setText] = createSignal("status: idle")
    return {
      name: "text-one-line", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x101014ff} padding={32} direction="column" gap={10}>
          <text color={0xa3a3a3ff} fontSize={14}>header line that never changes</text>
          <text color={0xfafafaff} fontSize={18}>{text()}</text>
          <text color={0xa3a3a3ff} fontSize={14}>footer line that never changes</text>
        </box>
      ),
      run: async (ctx, frames) => {
        const words = ["status: idle", "status: connecting to the upstream service", "ok", "status: 42 jobs queued, 7 running", "x"]
        for (let n = 1; n <= frames; n++) await ctx.step(`${n}`, () => setText(words[n % words.length]!))
      },
    }
  })())

  // A ticking counter in a small box next to static content.
  add((() => {
    const [count, setCount] = createSignal(0)
    return {
      name: "counter", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x0f172aff} padding={40} direction="row" gap={30}>
          <box width={300} height={300} gradient={{ type: "radial", from: 0x1e3a8aff, to: 0x0f172aff }} cornerRadius={20} />
          <box width={180} height={72} backgroundColor={0x1e293bff} cornerRadius={14} padding={16}>
            <text color={0xf8fafcff} fontSize={28}>{String(count())}</text>
          </box>
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= frames; n++) await ctx.step(`${n}`, () => setCount(n * (n % 3 === 0 ? 1111 : 1)))
      },
    }
  })())

  // A glow wider than any pad, and a large shadow blur, switched on and off.
  add((() => {
    const [on, setOn] = createSignal(false)
    return {
      name: "glow-shadow-hover", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x0b0b10ff} padding={120} direction="row" gap={160}>
          <box width={120} height={90} focusable backgroundColor={0x1f2937ff} cornerRadius={16}
            glow={on() ? { radius: 56, color: 0x22d3eeff, intensity: 80 } : undefined} />
          <box width={120} height={90} focusable backgroundColor={0x1f2937ff} cornerRadius={16}
            shadow={on() ? { x: 0, y: 24, blur: 72, color: 0x000000e0 } : undefined} />
          <box width={120} height={90} focusable backgroundColor={0x1f2937ff} cornerRadius={16}
            hoverStyle={{ glow: { radius: 48, color: 0xf472b6ff, intensity: 90 } }} />
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(6, frames / 4); n++) await ctx.step(`toggle${n}`, () => setOn(n % 2 === 1))
        await ctx.hover("hover-in", 660, 200)
        await ctx.hover("hover-out", 20, 20)
      },
    }
  })())

  // An element that moves (old and new position both change), by layout and by float offset.
  add((() => {
    const [left, setLeft] = createSignal(40)
    const [fx, setFx] = createSignal(300)
    return {
      name: "move-element", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x111827ff} padding={30} direction="column" gap={20}>
          <box direction="row" height={80} width="100%">
            <box width={left()} height={80} />
            <box width={90} height={80} backgroundColor={0xf59e0bff} cornerRadius={14} shadow={{ x: 4, y: 6, blur: 14, color: 0x00000090 }} />
          </box>
          <box width="100%" height={200} backgroundColor={0x1f2937ff} cornerRadius={12}>
            <box floating="parent" floatOffset={{ x: fx(), y: 40 }} width={70} height={70} backgroundColor={0x10b981ff} cornerRadius={35} />
          </box>
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(8, frames / 3); n++) {
          await ctx.step(`layout${n}`, () => setLeft(40 + n * 53))
          await ctx.step(`float${n}`, () => setFx(300 + ((n * 97) % 500)))
        }
      },
    }
  })())

  // Two overlapping boxes swap their stacking order.
  add((() => {
    const [top, setTop] = createSignal(true)
    return {
      name: "z-order", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x18181bff}>
          <box floating="parent" floatOffset={{ x: 200, y: 120 }} zIndex={top() ? 2 : 1} width={260} height={180} backgroundColor={0xef4444ff} cornerRadius={20} shadow={{ x: 0, y: 8, blur: 20, color: 0x000000a0 }} />
          <box floating="parent" floatOffset={{ x: 320, y: 200 }} zIndex={top() ? 1 : 2} width={260} height={180} backgroundColor={0x3b82f6ff} cornerRadius={20} shadow={{ x: 0, y: 8, blur: 20, color: 0x000000a0 }} />
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(6, frames / 4); n++) await ctx.step(`swap${n}`, () => setTop(n % 2 === 0))
      },
    }
  })())

  // An element is inserted and removed; a shadowed one disappears over a gradient.
  add((() => {
    const [shown, setShown] = createSignal(true)
    const [extra, setExtra] = createSignal(false)
    return {
      name: "remove-insert", width: W, height: H,
      view: () => (
        <box width={W} height={H} gradient={{ type: "linear", from: 0x1e1b4bff, to: 0x0f172aff, angle: 90 }} padding={50} direction="column" gap={20}>
          <Show when={shown()}>
            <box width={300} height={100} backgroundColor={0xfacc15ff} cornerRadius={18} shadow={{ x: 0, y: 12, blur: 40, color: 0x000000c0 }} glow={{ radius: 30, color: 0xfacc15ff, intensity: 60 }} />
          </Show>
          <box width={200} height={60} backgroundColor={0x334155ff} cornerRadius={10} />
          <Show when={extra()}>
            <box width={400} height={50} backgroundColor={0x22c55eff} cornerRadius={10} />
          </Show>
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(6, frames / 4); n++) {
          await ctx.step(`shown${n}`, () => setShown(n % 2 === 0))
          await ctx.step(`extra${n}`, () => setExtra(n % 2 === 1))
        }
      },
    }
  })())

  // Scrolling inside a container next to static content.
  add((() => {
    const id = "partial-scroll"
    return {
      name: "scroll-container", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x0a0a0aff} padding={30} direction="row" gap={30}>
          <box scrollY scrollId={id} width={360} height={400} backgroundColor={0x18181bff} cornerRadius={12} padding={12} gap={8} direction="column">
            {Array.from({ length: 30 }, (_, index) => (
              <box width="100%" height={28} flexShrink={0} backgroundColor={index % 2 === 0 ? 0x27272aff : 0x3f3f46ff} cornerRadius={6} padding={6}>
                <text color={0xe4e4e7ff} fontSize={12}>{`Row ${index + 1}`}</text>
              </box>
            ))}
          </box>
          <box width={200} height={100} backgroundColor={0x1d4ed8ff} cornerRadius={14} />
        </box>
      ),
      run: async (ctx, frames) => {
        const { createScrollHandle } = await import("../packages/engine/src/loop/scroll")
        for (let n = 1; n <= Math.max(8, frames / 3); n++) await ctx.step(`scroll${n}`, () => createScrollHandle(id).scrollTo(-(n * 41) % 500))
      },
    }
  })())

  // A translucent panel over content that changes underneath it.
  add((() => {
    const [count, setCount] = createSignal(0)
    return {
      name: "translucent-overlay", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x111111ff} padding={60}>
          <box width={400} height={200} backgroundColor={0x7c3aedff} cornerRadius={16} padding={20}>
            <text color={0xffffffff} fontSize={40}>{`value ${count()}`}</text>
          </box>
          <box floating="parent" floatOffset={{ x: 200, y: 120 }} zIndex={5} width={420} height={220} backgroundColor={0xffffff40} cornerRadius={24} borderColor={0xffffff80} borderWidth={2} shadow={{ x: 0, y: 10, blur: 30, color: 0x00000080 }} />
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(6, frames / 4); n++) await ctx.step(`${n}`, () => setCount(n * 7))
      },
    }
  })())

  // A backdrop blur panel that samples content changing around it (its blur reads outside its rect).
  add((() => {
    const [color, setColor] = createSignal(0xef4444ff)
    const [count, setCount] = createSignal(0)
    return {
      name: "backdrop-blur", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x0f172aff}>
          <box floating="parent" floatOffset={{ x: 40, y: 40 }} width={300} height={200} backgroundColor={color()} cornerRadius={10} />
          <box floating="parent" floatOffset={{ x: 360, y: 60 }} width={200} height={100} backgroundColor={0x22c55eff}>
            <text color={0xffffffff} fontSize={30}>{`n=${count()}`}</text>
          </box>
          <box floating="parent" floatOffset={{ x: 200, y: 120 }} zIndex={3} width={300} height={180} backgroundColor={0xffffff18} backdropBlur={16} cornerRadius={20} borderColor={0xffffff30} borderWidth={1} />
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(6, frames / 4); n++) {
          await ctx.step(`under${n}`, () => setColor(0xef4444ff - n * 0x11000000 + n * 0x1100))
          await ctx.step(`beside${n}`, () => setCount(n))
        }
      },
    }
  })())

  // Opacity and transform animated.
  add((() => {
    const [step, setStep] = createSignal(0)
    return {
      name: "opacity-transform", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x18181bff} padding={60} direction="row" gap={80}>
          <box width={160} height={160} backgroundColor={0x06b6d4ff} cornerRadius={20} opacity={1 - (step() % 8) * 0.12} />
          <box width={160} height={160} backgroundColor={0xf97316ff} cornerRadius={20} transform={{ rotate: step() * 17, scale: 1 + (step() % 4) * 0.1 }} />
          <box width={120} height={120} backgroundColor={0xa855f7ff} cornerRadius={20} opacity={0.5 + (step() % 3) * 0.2} transform={{ rotate: -step() * 9 }} />
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(8, frames / 2); n++) await ctx.step(`${n}`, () => setStep(n))
      },
    }
  })())

  // Two small changes at opposite corners of the frame.
  add((() => {
    const [a, setA] = createSignal(0)
    const [b, setB] = createSignal(0)
    return {
      name: "two-distant", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x0c0a09ff} padding={20} direction="column" justifyContent="space-between">
          <box width="100%" height={40} direction="row" justifyContent="space-between">
            <box width={60} height={40} backgroundColor={0x57534eff + a() * 0x01000000} cornerRadius={8} />
            <box width={60} height={40} backgroundColor={0x57534eff + b() * 0x01010000} cornerRadius={8} />
          </box>
          <box width="100%" height={40} direction="row" justifyContent="space-between">
            <box width={60} height={40} backgroundColor={0x44403cff + b() * 0x00010000} cornerRadius={8} />
            <box width={60} height={40} backgroundColor={0x44403cff + a() * 0x00000100} cornerRadius={8} />
          </box>
        </box>
      ),
      run: async (ctx, frames) => {
        for (let n = 1; n <= Math.max(8, frames / 3); n++) await ctx.step(`${n}`, () => { setA(n); setB(n * 2) })
        for (let n = 1; n <= 4; n++) await ctx.step(`solo${n}`, () => (n % 2 ? setA(n * 9) : setB(n * 9)))
      },
    }
  })())

  // A resize in the middle of a run.
  add((() => {
    const [count, setCount] = createSignal(0)
    return {
      name: "resize-mid-run", width: W, height: H,
      view: () => (
        <box width="100%" height="100%" backgroundColor={0x1c1917ff} padding={30} direction="column" gap={20}>
          <box width="100%" height={80} backgroundColor={0x292524ff} cornerRadius={12} padding={20}>
            <text color={0xfafaf9ff} fontSize={22}>{`count ${count()}`}</text>
          </box>
          <box width="100%" height="grow" gradient={{ type: "linear", from: 0x0ea5e9ff, to: 0x1e1b4bff, angle: 45 }} cornerRadius={16} />
        </box>
      ),
      run: async (ctx) => {
        await ctx.step("a", () => setCount(1))
        await ctx.step("b", () => setCount(2))
        await ctx.resize("grow", 1100, 640)
        await ctx.step("c", () => setCount(3))
        await ctx.resize("shrink", 700, 400)
        await ctx.step("d", () => setCount(4))
        await ctx.step("e", () => setCount(5))
      },
    }
  })())

  // An image that appears after its async decode.
  add((() => {
    const dir = mkdtempSync(join(tmpdir(), "vexart-partial-img-"))
    const file = join(dir, "pattern.png")
    const [src, setSrc] = createSignal<string | null>(null)
    return {
      name: "image-async", width: W, height: H,
      view: () => (
        <box width={W} height={H} backgroundColor={0x0a0a0aff} padding={40} direction="row" gap={30}>
          <box width={200} height={120} backgroundColor={0x262626ff} cornerRadius={10} />
          <Show when={src()}>{(path) => <img src={path()} width={256} height={256} />}</Show>
        </box>
      ),
      run: async (ctx) => {
        const sharp = (await import("sharp")).default
        const raw = Buffer.alloc(64 * 64 * 4)
        for (let y = 0; y < 64; y++) for (let x = 0; x < 64; x++) raw.writeUInt32BE(((x * 4) << 24 | (y * 4) << 16 | 0x80ff) >>> 0, (y * 64 + x) * 4)
        await sharp(raw, { raw: { width: 64, height: 64, channels: 4 } }).png().toFile(file)
        await ctx.step("before")
        await ctx.step("request", () => setSrc(file))
        await ctx.settleImages()
        await ctx.step("after")
        await ctx.step("removed", () => setSrc(null))
      },
    }
  })())

  return scenarios
}
