/**
 * partial-equivalence.tsx — does partial (dirty-region) emission leave the terminal showing
 * exactly what a full-frame emission would? EXPERIMENTAL feature, see
 * docs/packages/native-wgpu-boundary.md.
 *
 * Without a real terminal the check is made against a stand-in (terminal-standin.ts) that
 * keeps every image and applies `a=f,r=1` edits per the Kitty spec. The producer re-runs
 * itself behind a pty with `VEXART_PARTIAL_EMIT` on, replays the visual-test scenes and a few
 * animated scenarios through the real engine and presenter, and after every step reads the
 * final target back (what a full-frame emission would have sent) and logs its hash. The stand-in
 * hashes its image at the same step (a DSR marker orders the two). Every pair must be equal.
 *
 *   bun scripts/partial-equivalence.tsx [--transport=direct|shm] [--scene=<substring>]
 *       [--probe=answer|silent|refuse] [--frames=<animated frames>]
 *
 * `--probe=silent` plays a terminal that cannot edit frames (patches must never appear);
 * `--probe=refuse` one that answers the probe but rejects real patches with an error (the mode
 * must fall back to full frames for good, still showing the right image).
 */

import { appendFileSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { basename, dirname, join } from "node:path"
import { fileURLToPath } from "node:url"
import { createSignal } from "solid-js"
import { openDsrChannel } from "./dsr-channel"
import { createTextRelay } from "./shm-consumer"
import { createTerminalStandIn, DSR_REPLY } from "./terminal-standin"

const CHILD_ENV = "VEXART_PARTIAL_EQUIVALENCE_CHILD"
const LOG_ENV = "VEXART_PARTIAL_EQUIVALENCE_LOG"
const here = dirname(fileURLToPath(import.meta.url))
const SCENES_DIR = join(here, "visual-test", "scenes")

const arg = (name: string) => process.argv.find((value) => value.startsWith(`--${name}=`))?.slice(name.length + 3)
const transport = (arg("transport") ?? "direct") as "direct" | "shm"
const sceneFilter = arg("scene")
const probeMode = (arg("probe") ?? "answer") as "answer" | "silent" | "refuse"
const animatedFrames = Number(arg("frames") ?? 40)
const timeoutSeconds = Number(arg("timeout") ?? 1500)

// ── Producer ────────────────────────────────────────────────────────────────

async function producer() {
  const { renderToBufferAfterInteractions } = await import("../packages/engine/src/testing/render-to-buffer")
  const { getRendererBackend } = await import("../packages/engine/src/ffi/renderer-backend")
  const { waitForTmuxPresentationForTest } = await import("../packages/engine/src/ffi/gpu-renderer-backend")
  const { openKittyShmSymbols } = await import("../packages/engine/src/ffi/vexart-bridge")
  const { partialEmitStatus } = await import("../packages/engine/src/ffi/partial-emit")
  type Helpers = Parameters<Parameters<typeof renderToBufferAfterInteractions>[3]>[0]

  const channel = openDsrChannel()
  const shmSymbols = transport === "shm" ? openKittyShmSymbols() : null
  const stdinHandlers = new Set<(data: Buffer) => void>()
  process.stdin.on("data", (chunk) => stdinHandlers.forEach((handler) => handler(Buffer.from(chunk))))
  const onData = (handler: (data: Buffer) => void) => {
    stdinHandlers.add(handler)
    return () => void stdinHandlers.delete(handler)
  }
  const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 0))
  let steps = 0

  /** Settles the presenter, brackets the frames sent so far with a DSR query and logs the hash of what a full frame is. */
  const verify = async (label: string, width: number, height: number) => {
    const backend = getRendererBackend() as unknown as { readbackForTest?: (w: number, h: number) => Uint8Array | null }
    await waitForTmuxPresentationForTest(backend as object)
    const pending = channel.send()
    await pending
    await tick()
    if (shmSymbols) while ((shmSymbols.vexart_kitty_shm_is_drained() as number) !== 1) await tick()
    const pixels = backend.readbackForTest?.(width, height)
    if (!pixels) throw new Error(`${label}: no readback`)
    appendFileSync(process.env[LOG_ENV]!, `${++steps} ${label} ${width}x${height} ${Bun.hash.xxHash3(pixels).toString(16)}\n`)
    if (process.env.VEXART_PARTIAL_EQUIVALENCE_TRACE) console.log(`  [${label}] partial status: ${partialEmitStatus(1n)}`)
  }

  const options = { presentation: transport === "shm" ? "shm" as const : "direct" as const, forceLayerRepaint: false, keepLayerStrategy: true, onData }

  const sceneFiles = readdirSync(SCENES_DIR).filter((file) => file.endsWith(".tsx")).sort()
    .filter((file) => !sceneFilter || file.includes(sceneFilter))
  for (const file of sceneFiles) {
    const name = basename(file, ".tsx")
    const mod = await import(join(SCENES_DIR, file)) as { width: number; height: number; Scene?: () => unknown; render?: unknown }
    if (typeof mod.Scene !== "function") {
      console.log(`  skip ${name}: no Scene export`)
      continue
    }
    await renderToBufferAfterInteractions(() => mod.Scene!(), mod.width, mod.height, async (helpers: Helpers) => {
      const { width, height } = mod
      await verify(`${name}:first`, width, height)
      await helpers.settleFrame!()
      await verify(`${name}:repeat`, width, height)
      const points = [[0.2, 0.2], [0.5, 0.4], [0.8, 0.7], [0.3, 0.9]]
      for (const [fx, fy] of points) {
        await helpers.pointerMoveTracked!(Math.floor(width * fx!), Math.floor(height * fy!))
        await verify(`${name}:hover@${fx},${fy}`, width, height)
      }
      await helpers.keyPress("tab")
      await verify(`${name}:tab`, width, height)
      await helpers.clickAt(Math.floor(width / 2), Math.floor(height / 2))
      await verify(`${name}:click`, width, height)
    }, 2, options)
    console.log(`  ok ${name}`)
  }
  if (sceneFilter && !sceneFilter.startsWith("animated")) return finish()

  // Animated scenarios: one change per frame (small damage) and a full swap (large damage).
  const W = 960
  const H = 540
  const scenario = async (name: string, build: () => { view: () => unknown; step: (n: number) => void | Promise<void>; moves?: boolean }) => {
    const driver = build()
    await renderToBufferAfterInteractions(() => driver.view(), W, H, async (helpers: Helpers) => {
      await verify(`${name}:first`, W, H)
      for (let n = 1; n <= animatedFrames; n++) {
        await driver.step(n)
        if (driver.moves) await helpers.pointerMoveTracked!(n % 2 === 0 ? 100 : 380, 90)
        else await helpers.settleFrame!()
        await verify(`${name}:${n}`, W, H)
      }
    }, 2, options)
    console.log(`  ok ${name}`)
  }

  await scenario("animated-dashboard", () => {
    const [frame, setFrame] = createSignal(0)
    return {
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
      step: (n) => setFrame(n),
    }
  })

  await scenario("text-heavy", () => {
    const lines = Array.from({ length: 24 }, (_, i) => createSignal(`${String(i + 1).padStart(2, "0")} line #0`))
    return {
      view: () => (
        <box width={W} height={H} backgroundColor={0x101014ff} padding={16} direction="column" gap={3}>
          {lines.map(([line]) => <text color={0xd4d4d4ff} fontSize={14}>{line()}</text>)}
        </box>
      ),
      step: (n) => lines[n % lines.length]![1](`${String((n % lines.length) + 1).padStart(2, "0")} line #${n}`),
    }
  })

  await scenario("swap-large-damage", () => {
    const [which, setWhich] = createSignal(0)
    return {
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
      step: (n) => (n % 6 === 0 ? setWhich(n) : undefined),
    }
  })

  await scenario("hover-small-change", () => ({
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
    step: () => {},
    moves: true,
  }))
  return finish()

  function finish() {
    channel.close()
  }
}

// ── Consumer / judge ────────────────────────────────────────────────────────

async function main() {
  if (process.env[CHILD_ENV] === "1") {
    await producer()
    return
  }
  const dir = mkdtempSync(join(tmpdir(), "vexart-partial-"))
  const log = join(dir, "frames.log")
  writeFileSync(log, "")
  const relay = createTextRelay((text) => process.stdout.write(text))
  const markers: Array<string | null> = []
  const hashOf = (id: number | null) => {
    if (id === null) return null
    const image = standin.images.get(id)
    return image ? `${image.width}x${image.height} ${Bun.hash.xxHash3(image.pixels).toString(16)}` : null
  }
  const standin = createTerminalStandIn({
    onText: relay.write,
    trackImages: true,
    answerProbes: probeMode !== "silent",
    supportsEdits: probeMode !== "silent",
    rejectPatches: probeMode === "refuse",
    reply: (text) => child.terminal?.write(text),
    onMarker: () => {
      markers.push(hashOf(standin.lastImageId()))
      child.terminal?.write(DSR_REPLY)
    },
  })
  let eof: () => void = () => {}
  const drained = new Promise<void>((resolve) => { eof = resolve })
  const child = Bun.spawn([process.execPath, ...process.execArgv, import.meta.path, ...process.argv.slice(2)], {
    terminal: { cols: 200, rows: 50, data: (_terminal, chunk) => standin.feed(chunk), exit: () => eof() },
    env: {
      ...process.env,
      [CHILD_ENV]: "1",
      [LOG_ENV]: log,
      VEXART_PARTIAL_EMIT: probeMode === "silent" || probeMode === "refuse" || probeMode === "answer" ? "1" : "force",
      // The presenter, not an env override, picks the layer strategy: keep the engine's own.
      VEXART_GPU_FORCE_LAYER_STRATEGY: "",
    },
  })
  const limit = setTimeout(() => {
    console.error(`producer still running after ${timeoutSeconds}s: killing it (the steps verified so far are still judged)`)
    child.kill()
  }, timeoutSeconds * 1000)
  const code = await child.exited
  clearTimeout(limit)
  await drained
  child.terminal?.close()
  const summary = standin.finish()
  relay.flush()

  const expected = readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => {
    const [index, label, size, hash] = line.split(" ")
    return { index: Number(index), label: label!, want: `${size} ${hash}` }
  })
  let mismatches = 0
  expected.forEach((entry, at) => {
    const got = markers[at]
    if (got === entry.want) return
    mismatches++
    if (mismatches <= 10) console.error(`MISMATCH step ${entry.index} ${entry.label}: terminal image ${got ?? "none"}, full frame ${entry.want}`)
  })
  rmSync(dir, { recursive: true, force: true })
  const problems = [...summary.failures]
  if (code !== 0) problems.push(`producer exited with ${code}`)
  if (expected.length === 0) problems.push("no steps were verified")
  if (markers.length !== expected.length) problems.push(`${markers.length} DSR markers for ${expected.length} verified steps`)
  if (probeMode === "silent" && summary.patches !== 0) problems.push(`a terminal without edit support received ${summary.patches} patches`)
  if (probeMode === "answer" && summary.patches === 0) problems.push("no patch was ever sent: the partial path was not exercised")
  if (probeMode === "refuse" && summary.patchesRefused > 1) problems.push(`${summary.patchesRefused} patches were refused: the mode must stop at the first error`)
  console.log(`\npartial-equivalence transport=${transport} probe=${probeMode}: ${expected.length} steps compared, ${mismatches} mismatches; ` +
    `${summary.patches} patches (${summary.patchPixels} px), ${summary.patchesRefused} refused, ${summary.direct.images} images, ${summary.shm.segments} shm segments`)
  problems.forEach((problem) => console.error(`FAIL ${problem}`))
  process.exitCode = mismatches > 0 || problems.length > 0 ? 1 : 0
}

await main()
