/**
 * perf-baseline.ts — Performance regression baseline for Vexart.
 *
 * Renders a standard multi-element scene offscreen and measures frame times
 * (median of repeated samples, reference recorded with the machine it came from).
 *
 * Usage:
 *   bun --conditions=browser run scripts/perf-baseline.ts          ← save baseline
 *   bun --conditions=browser run scripts/perf-baseline.ts --check  ← compare vs saved baseline
 *
 * Saves/reads: scripts/perf-baseline.json
 *
 * Exit code:
 *   0 — baseline saved, or check passed
 *   1 — check failed (regression detected)
 */

import { existsSync, readFileSync, writeFileSync } from "node:fs"
import { join, dirname } from "node:path"
import { fileURLToPath } from "node:url"
import { renderToBuffer } from "../packages/engine/src/testing/render-to-buffer"
import { machineInfo } from "./bench-machine"

const __dirname = dirname(fileURLToPath(import.meta.url))
const BASELINE_FILE = join(__dirname, "perf-baseline.json")

// ── Scene definition ─────────────────────────────────────────────────────────

/**
 * Standard benchmark scene: dashboard-style layout with shadows, gradient,
 * rounded rects, and text — representative of a real-world app frame.
 */
function BenchScene() {
  return (
    <box
      width={800}
      height={600}
      backgroundColor={0x141414ff}
      direction="column"
      gap={16}
      padding={24}
    >
      {/* Header row */}
      <box direction="row" gap={12} width="100%" height={48}>
        <box
          width={48}
          height={48}
          backgroundColor={0x4eaed0ff}
          cornerRadius={24}
          shadow={{ x: 0, y: 4, blur: 12, color: 0x00000060 }}
        />
        <box
          height={48}
          width="grow"
          backgroundColor={0x262626ff}
          cornerRadius={8}
          padding={12}
        >
          <text color={0xfafafaff} fontSize={14}>Vexart Performance Benchmark</text>
        </box>
      </box>

      {/* Card grid */}
      <box direction="row" gap={12} width="100%">
        {[0x4eaed0ff, 0xa78bfaff, 0x34d399ff, 0xfbbf24ff].map((color) => (
          <box
            width="grow"
            height={80}
            backgroundColor={0x1e1e2eff}
            cornerRadius={12}
            padding={16}
            shadow={{ x: 0, y: 2, blur: 8, color: 0x00000040 }}
          >
            <box width={24} height={24} backgroundColor={color} cornerRadius={6} />
            <text color={0xa3a3a3ff} fontSize={11}>Metric</text>
          </box>
        ))}
      </box>

      {/* Content area with gradient + blur */}
      <box
        width="100%"
        height="grow"
        gradient={{ type: "linear", from: 0x1a1a2eff, to: 0x0a0a0fff, angle: 135 }}
        cornerRadius={16}
        padding={20}
        direction="column"
        gap={8}
      >
        {Array.from({ length: 8 }, (_, i) => (
          <box
            width="100%"
            height={32}
            backgroundColor={i % 2 === 0 ? 0xffffff08 : 0x00000000}
            cornerRadius={4}
            padding={8}
            direction="row"
            gap={8}
          >
            <text color={0x6b7280ff} fontSize={11}>{String(i + 1).padStart(2, "0")}</text>
            <box
              width={`${40 + i * 8}%` as any}
              height={16}
              backgroundColor={0x4eaed020}
              cornerRadius={3}
            />
            <text color={0xfafafaff} fontSize={11}>Item {i + 1}</text>
          </box>
        ))}
      </box>
    </box>
  )
}

// ── Measurement ──────────────────────────────────────────────────────────────

/**
 * One sample renders FRAMES_PER_SAMPLE frames through a fresh offscreen loop and
 * is expressed in ms per frame (setup included, as before: the number is a
 * relative regression signal, not an absolute frame time). A round is the median
 * of SAMPLES samples, which is stable against a stray slow sample; the reference
 * stores one round per baseline run so its noise is visible.
 */
const WARMUP_SAMPLES = 3
const SAMPLES = 15
const FRAMES_PER_SAMPLE = 5
const BASELINE_ROUNDS = 3
// Headroom: the check fails only above HEADROOM_FACTOR x the slowest baseline round.
const HEADROOM_FACTOR = 1.5

type Measurement = {
  roundMedianMs: number
  samplesMs: number[]
}

type Baseline = {
  version: string
  date: string
  scene: string
  /** Frames rendered per sample. */
  frameCount: number
  samples: number
  /** Median round, ms per frame. */
  avgFrameMs: number
  /** Median of each baseline round. */
  roundMedianMs: number[]
  thresholdMs: number
  rule: string
  machine: ReturnType<typeof machineInfo>
}

function median(values: number[]) {
  const sorted = values.slice().sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2
}

async function measureRound(): Promise<Measurement> {
  for (let i = 0; i < WARMUP_SAMPLES; i++) await renderToBuffer(BenchScene, 800, 600, FRAMES_PER_SAMPLE)
  const samplesMs: number[] = []
  for (let i = 0; i < SAMPLES; i++) {
    const start = performance.now()
    await renderToBuffer(BenchScene, 800, 600, FRAMES_PER_SAMPLE)
    samplesMs.push((performance.now() - start) / FRAMES_PER_SAMPLE)
  }
  return { roundMedianMs: median(samplesMs), samplesMs }
}

// ── Main ─────────────────────────────────────────────────────────────────────

const CHECK_MODE = process.argv.includes("--check")
const RULE = `threshold = ${HEADROOM_FACTOR} x the slowest of ${BASELINE_ROUNDS} baseline rounds; each round is the median of ${SAMPLES} samples of ${FRAMES_PER_SAMPLE} frames`

console.log(`\n🔬 Vexart perf ${CHECK_MODE ? "check" : "baseline"} — ${CHECK_MODE ? 1 : BASELINE_ROUNDS} round(s) x ${SAMPLES} samples x ${FRAMES_PER_SAMPLE} frames, 800×600\n`)
console.log("   Warming up...")

if (CHECK_MODE) {
  if (!existsSync(BASELINE_FILE)) {
    console.error("❌ No baseline file found. Run without --check first to save a baseline.")
    process.exit(1)
  }
  const saved = JSON.parse(readFileSync(BASELINE_FILE, "utf8")) as Baseline
  const current = await measureRound()
  const diff = current.roundMedianMs - saved.avgFrameMs
  const diffPct = (diff / saved.avgFrameMs) * 100
  const here = machineInfo()

  console.log(`\n   Saved baseline: ${saved.avgFrameMs.toFixed(2)} ms/frame median (${saved.date}, ${saved.machine?.cpu ?? "unknown machine"})`)
  console.log(`   Current       : ${current.roundMedianMs.toFixed(2)} ms/frame median (min ${Math.min(...current.samplesMs).toFixed(2)}, max ${Math.max(...current.samplesMs).toFixed(2)})`)
  console.log(`   Delta         : ${diff >= 0 ? "+" : ""}${diff.toFixed(2)} ms (${diffPct >= 0 ? "+" : ""}${diffPct.toFixed(1)}%)`)
  console.log(`   Threshold     : ${saved.thresholdMs.toFixed(2)} ms (${saved.rule ?? "legacy rule"})\n`)
  if (saved.machine?.cpu && saved.machine.cpu !== here.cpu) {
    console.warn(`⚠️  baseline was measured on "${saved.machine.cpu}", this machine is "${here.cpu}": regenerate it with \`bun run perf:baseline\`\n`)
  }

  if (current.roundMedianMs > saved.thresholdMs) {
    console.error(`❌ REGRESSION: ${current.roundMedianMs.toFixed(2)} ms > ${saved.thresholdMs.toFixed(2)} ms threshold`)
    console.error(`   Run \`bun run perf:baseline\` to save a new baseline if this is intentional.`)
    process.exit(1)
  }

  console.log("✅ perf check passed — no regression detected")
} else {
  const rounds: Measurement[] = []
  for (let i = 0; i < BASELINE_ROUNDS; i++) {
    rounds.push(await measureRound())
    console.log(`   round ${i + 1}: ${rounds[i].roundMedianMs.toFixed(2)} ms/frame median`)
  }
  const roundMedianMs = rounds.map((round) => round.roundMedianMs)
  const thresholdMs = Math.max(...roundMedianMs) * HEADROOM_FACTOR

  const baseline: Baseline = {
    version: "0.9.0-preview",
    date: new Date().toISOString(),
    scene: "dashboard-800x600",
    frameCount: FRAMES_PER_SAMPLE,
    samples: SAMPLES,
    avgFrameMs: median(roundMedianMs),
    roundMedianMs,
    thresholdMs,
    rule: RULE,
    machine: machineInfo(),
  }

  writeFileSync(BASELINE_FILE, JSON.stringify(baseline, null, 2) + "\n")

  console.log(`\n✅ Baseline saved to scripts/perf-baseline.json`)
  console.log(`   Regression threshold: ${thresholdMs.toFixed(2)} ms/frame (${HEADROOM_FACTOR}x the slowest round)`)
  console.log(`   Run with --check to compare future measurements.\n`)
}
