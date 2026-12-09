/**
 * partial-equivalence.tsx — does partial (dirty-region) emission leave the terminal showing
 * exactly what a full-frame emission would? EXPERIMENTAL feature, see
 * docs/packages/native-wgpu-boundary.md.
 *
 * Two independent oracles, both against a stand-in terminal (terminal-standin.ts) that keeps
 * every image and applies `a=f,r=1` edits per the Kitty spec:
 *   1. transport: after every step the stand-in's image must equal the final target read back
 *      from the producer (what a full-frame emission would have sent).
 *   2. damage (differential): the same steps are replayed by a second producer with the mode
 *      off and every layer repainted every frame (no retained target, no cached layer), and the
 *      stand-in's image of the partial run must equal that run's image at every step. The
 *      retained target alone cannot judge damage: pixels left stale by under-approximated
 *      damage sit in the target and in the terminal alike.
 * Scenes: the visual-test scenes plus the scripted scenarios of partial-scenarios.tsx.
 *
 *   bun --conditions=browser scripts/partial-equivalence.tsx [--transport=direct|shm] [--scene=<substring>]
 *       [--probe=answer|silent|refuse] [--frames=<animated frames>] [--coverage] [--truth=off|plain]
 *       [--scenes=off] [--diff]
 *
 * `--probe=silent` plays a terminal that cannot edit frames (patches must never appear);
 * `--probe=refuse` one that answers the probe but rejects real patches with an error (the mode
 * must fall back to full frames for good, still showing the right image).
 */

import { appendFileSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { basename, dirname, join } from "node:path"
import { fileURLToPath } from "node:url"
import { openDsrChannel } from "./dsr-channel"
import { createTextRelay } from "./shm-consumer"
import { createTerminalStandIn, DSR_REPLY, type StandInImage } from "./terminal-standin"

const CHILD_ENV = "VEXART_PARTIAL_EQUIVALENCE_CHILD"
const LOG_ENV = "VEXART_PARTIAL_EQUIVALENCE_LOG"
const MODE_ENV = "VEXART_PARTIAL_EQUIVALENCE_MODE"
const here = dirname(fileURLToPath(import.meta.url))
const SCENES_DIR = join(here, "visual-test", "scenes")

const arg = (name: string) => process.argv.find((value) => value.startsWith(`--${name}=`))?.slice(name.length + 3)
const transport = (arg("transport") ?? "direct") as "direct" | "shm"
const sceneFilter = arg("scene")
const probeMode = (arg("probe") ?? "answer") as "answer" | "silent" | "refuse"
const animatedFrames = Number(arg("frames") ?? 40)
const keepPixels = process.argv.includes("--diff") // keep each step's pixels to say where a mismatch is
const truthMode = arg("truth") !== "off" // --truth=plain: reference run keeps the engine's layer caching
const timeoutSeconds = Number(arg("timeout") ?? 1500)

// ── Producer ────────────────────────────────────────────────────────────────

/** `truth`: no retained state anywhere (mode off, every layer repainted every frame). `partial`: the mode under test. */
const MODE = process.env[MODE_ENV] ?? "partial"

async function producer() {
  const { renderToBufferAfterInteractions } = await import("../packages/engine/src/testing/render-to-buffer")
  const { getRendererBackend } = await import("../packages/engine/src/ffi/renderer-backend")
  const { waitForTmuxPresentationForTest } = await import("../packages/engine/src/ffi/gpu-renderer-backend")
  const { openKittyShmSymbols } = await import("../packages/engine/src/ffi/vexart-bridge")
  const { partialEmitStatus } = await import("../packages/engine/src/ffi/partial-emit")
  const { settleImageLoads } = await import("../packages/engine/src/loop/image")
  const { createScenarios } = await import("./partial-scenarios")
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

  const options = {
    presentation: transport === "shm" ? "shm" as const : "direct" as const,
    // The truth run repaints every layer every frame: no cached layer, no retained target.
    forceLayerRepaint: MODE === "truth",  // "plain": the mode off with the engine's own layer caching
    keepLayerStrategy: true,
    onData,
  }

  const sceneFiles = readdirSync(SCENES_DIR).filter((file) => file.endsWith(".tsx")).sort()
    .filter((file) => arg("scenes") !== "off" && (!sceneFilter || file.includes(sceneFilter)))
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
      // Press and focus transitions run on the wall clock: judge the settled state, which is
      // the same in every run (the frames in between were still presented and patched).
      const settled = async () => {
        await new Promise<void>((resolve) => setTimeout(resolve, 700))
        await helpers.settleFrame!()
        await helpers.settleFrame!()
      }
      await helpers.keyPress("tab")
      await settled()
      await verify(`${name}:tab`, width, height)
      await helpers.clickAt(Math.floor(width / 2), Math.floor(height / 2))
      await settled()
      await verify(`${name}:click`, width, height)
    }, 2, options)
    console.log(`  ok ${name}`)
  }

  // Scripted scenarios (scripts/partial-scenarios.tsx): one kind of change per frame.
  for (const scenario of createScenarios().filter((candidate) => !sceneFilter || candidate.name.includes(sceneFilter))) {
    let size = { width: scenario.width, height: scenario.height }
    await renderToBufferAfterInteractions(() => scenario.view(), size.width, size.height, async (helpers: Helpers) => {
      await verify(`${scenario.name}:first`, size.width, size.height)
      await scenario.run({
        step: async (label, mutate) => {
          await mutate?.()
          await helpers.settleFrame!()
          await verify(`${scenario.name}:${label}`, size.width, size.height)
        },
        hover: async (label, x, y) => {
          await helpers.pointerMoveTracked!(x, y)
          await verify(`${scenario.name}:${label}`, size.width, size.height)
        },
        resize: async (label, width, height) => {
          size = { width, height }
          await helpers.resize!(width, height)
          await verify(`${scenario.name}:${label}`, size.width, size.height)
        },
        settleImages: async () => {
          while (await settleImageLoads()) await helpers.settleFrame!()
          await helpers.settleFrame!()
        },
        size: () => size,
      }, animatedFrames)
    }, 2, options)
    console.log(`  ok ${scenario.name}`)
  }
  return finish()

  function finish() {
    channel.close()
  }
}

// ── Consumer / judge ────────────────────────────────────────────────────────

type Step = { label: string; terminal: string | null; target: string; patches: number; image: StandInImage | null }
type Run = { steps: Step[]; summary: ReturnType<ReturnType<typeof createTerminalStandIn>["finish"]>; code: number; problems: string[] }

/** Plays the producer in `mode` behind a pty and a stand-in terminal; the stand-in's image is hashed at every step. */
async function runChild(mode: "truth" | "plain" | "partial"): Promise<Run> {
  const dir = mkdtempSync(join(tmpdir(), "vexart-partial-"))
  const log = join(dir, "frames.log")
  writeFileSync(log, "")
  const relay = createTextRelay((text) => process.stdout.write(text))
  const markers: Array<{ hash: string | null; patches: number; image: StandInImage | null }> = []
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
      const id = standin.lastImageId()
      const image = id === null ? undefined : standin.images.get(id)
      markers.push({ hash: hashOf(id), patches: standin.patchCount(), image: keepPixels && image ? { ...image, pixels: image.pixels.slice() } : null })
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
      [MODE_ENV]: mode,
      // "0" is the explicit opt-out: unset or empty is the default, which is on.
      VEXART_PARTIAL_EMIT: mode === "partial" ? "1" : "0",
      // The presenter, not an env override, picks the layer strategy: keep the engine's own.
      VEXART_GPU_FORCE_LAYER_STRATEGY: "",
    },
  })
  const limit = setTimeout(() => {
    console.error(`${mode} producer still running after ${timeoutSeconds}s: killing it (the steps verified so far are still judged)`)
    child.kill()
  }, timeoutSeconds * 1000)
  const code = await child.exited
  clearTimeout(limit)
  await drained
  child.terminal?.close()
  const summary = standin.finish()
  relay.flush()
  const steps = readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line, at) => {
    const [, label, size, hash] = line.split(" ")
    const marker = markers[at]
    return { label: label!, terminal: marker?.hash ?? null, target: `${size} ${hash}`, patches: (marker?.patches ?? 0) - (markers[at - 1]?.patches ?? 0), image: marker?.image ?? null }
  })
  rmSync(dir, { recursive: true, force: true })
  const problems = [...summary.failures]
  if (code !== 0) problems.push(`${mode} producer exited with ${code}`)
  if (steps.length === 0) problems.push(`${mode}: no steps were verified`)
  if (markers.length !== steps.length) problems.push(`${mode}: ${markers.length} DSR markers for ${steps.length} verified steps`)
  return { steps, summary, code, problems }
}

async function main() {
  if (process.env[CHILD_ENV] === "1") {
    await producer()
    return
  }
  const truth = truthMode ? await runChild(arg("truth") === "plain" ? "plain" : "truth") : null
  const partial = await runChild("partial")
  const problems = [...partial.problems, ...(truth?.problems ?? [])]
  const report = (kind: string, label: string, got: string | null, want: string, seen: { count: number }, where = "") => {
    seen.count++
    if (seen.count <= 10) console.error(`${kind} ${label}: terminal image ${got ?? "none"}, expected ${want}${where}`)
  }
  /** Bounding box and count of the pixels two images disagree on (needs --diff). */
  const whereDiffer = (a: StandInImage | null, b: StandInImage | null) => {
    if (!a || !b || a.width !== b.width || a.height !== b.height) return ""
    let x0 = a.width, y0 = a.height, x1 = -1, y1 = -1, count = 0
    for (let y = 0; y < a.height; y++) for (let x = 0; x < a.width; x++) {
      const at = (y * a.width + x) * 4
      if (a.pixels[at] === b.pixels[at] && a.pixels[at + 1] === b.pixels[at + 1] && a.pixels[at + 2] === b.pixels[at + 2] && a.pixels[at + 3] === b.pixels[at + 3]) continue
      count++
      x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y)
    }
    return ` [${count} px differ within x ${x0}..${x1}, y ${y0}..${y1}]`
  }
  // (1) transport integrity: what the stand-in holds equals the target the producer read back.
  const transport_ = { count: 0 }
  partial.steps.forEach((step) => step.terminal !== step.target && report("MISMATCH(target)", step.label, step.terminal, step.target, transport_))
  // (2) damage correctness: the stand-in of the partial run equals the stand-in of a run with no retained state.
  const differential = { count: 0 }
  if (truth) {
    if (truth.steps.length !== partial.steps.length) problems.push(`truth run verified ${truth.steps.length} steps, partial run ${partial.steps.length}`)
    partial.steps.forEach((step, at) => {
      const reference = truth.steps[at]
      if (!reference || reference.label !== step.label) return void problems.push(`step ${at}: labels differ (${reference?.label} vs ${step.label})`)
      if (reference.terminal !== reference.target) report("TRUTH-INCONSISTENT", step.label, reference.terminal, reference.target, differential)
      else if (step.terminal !== reference.terminal) report("MISMATCH(truth)", step.label, step.terminal, reference.terminal!, differential, whereDiffer(step.image, reference.image))
    })
  }
  const { summary } = partial
  if (probeMode === "silent" && summary.patches !== 0) problems.push(`a terminal without edit support received ${summary.patches} patches`)
  if (probeMode === "answer" && summary.patches === 0) problems.push("no patch was ever sent: the partial path was not exercised")
  if (probeMode === "refuse" && summary.patchesRefused > 1) problems.push(`${summary.patchesRefused} patches were refused: the mode must stop at the first error`)

  // Coverage: steps and patches per scenario.
  const groups = new Map<string, { steps: number; patches: number; sent: number; mismatches: number }>()
  partial.steps.forEach((step, at) => {
    const group = step.label.split(":")[0]!
    const entry = groups.get(group) ?? { steps: 0, patches: 0, sent: 0, mismatches: 0 }
    entry.steps++
    entry.patches += step.patches
    if (step.patches > 0) entry.sent++
    const reference = truth?.steps[at]
    if (step.terminal !== step.target || (reference && step.terminal !== reference.terminal)) entry.mismatches++
    groups.set(group, entry)
  })
  if (process.argv.includes("--coverage") || sceneFilter) {
    console.log("\ncoverage (scenario: steps, steps that sent patches, patches, mismatching steps)")
    groups.forEach((entry, group) => console.log(`  ${group.padEnd(28)} ${String(entry.steps).padStart(4)} ${String(entry.sent).padStart(4)} ${String(entry.patches).padStart(4)} ${String(entry.mismatches).padStart(4)}`))
  }
  console.log(`\npartial-equivalence transport=${transport} probe=${probeMode}: ${partial.steps.length} steps compared, ` +
    `${transport_.count} target mismatches, ${truth ? `${differential.count} differential mismatches` : "differential check skipped"}; ` +
    `${summary.patches} patches (${summary.patchPixels} px), ${summary.patchesRefused} refused, ${summary.direct.images} images, ${summary.shm.segments} shm segments`)
  problems.forEach((problem) => console.error(`FAIL ${problem}`))
  process.exitCode = transport_.count > 0 || differential.count > 0 || problems.length > 0 ? 1 : 0
}

await main()
