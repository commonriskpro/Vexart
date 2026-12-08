/**
 * frame-breakdown-budgets.ts — derives the per-scenario time budgets the gate
 * enforces from several reference runs, and records where they came from.
 *
 * Usage (3 runs of the same command, then):
 *   bun run scripts/frame-breakdown-budgets.ts --transport=direct \
 *     --reports=/tmp/run1.json,/tmp/run2.json,/tmp/run3.json [--note="..."] [--write]
 *
 * Without --write it prints the derived file. Budgets live in
 * scripts/frame-breakdown-budgets.json and are per machine class: regenerate
 * them after changing hardware, not to hide a regression.
 *
 * Every reference run must have a consumer attached (the built-in stand-in or a
 * real terminal) for both transports: a producer-only direct report (stdout to
 * /dev/null) leaves out the pty transfer and the terminal-side decode, so its
 * totalMs is not a transport measurement. The budgeted statistic stays the
 * producer's totalMs floor; e2e is informational.
 *
 * Statistic: the gate compares the totalMs `min` (fastest measured frame) of a
 * scenario. On a desktop with background apps, p50/p95/p99 of identical runs
 * differ by 2x-4x in a scenario or two per run (preemption lands on whole
 * scenarios or on single frames), so any budget loose enough not to fail on
 * that noise misses a real 30-40% slowdown. Noise only adds time to a frame, so
 * the floor is stable (run-to-run spread of the min over 15 runs: 1.03x-1.25x)
 * while a slowdown of the work shifts every frame, the floor included.
 *
 * Headroom rule: budget = 1 ms when best < 0.1 ms (timer resolution: no ratio
 * means anything), otherwise best x 1.3 rounded up to 0.1 ms, where best is the
 * lowest totalMs min seen across the reference runs (noise only raises a floor,
 * so the lowest run is the closest to the real one; taking the highest would
 * bake one noisy reference run into the budget and blunt it by 5-10%). 1.3
 * covers the widest observed spread (1.25) and stays under a 1.4x slowdown.
 * End-to-end (frame start -> consumer processed it): the e2e `min` is gated the
 * same way (best x 1.3), because over 7 consecutive runs per transport its
 * run-to-run spread (1.03x-1.14x) was as tight as totalMs' (1.04x-1.18x). It
 * is only compared when the report's consumer is the built-in stand-in: against
 * a real terminal the figures mean something else and stay informational.
 * p50/p95/p99 are not
 * gated; a regression that only adds occasional hitches (no shift of the
 * floor) shows in the printed p95 but does not fail the gate.
 */

import { existsSync, readFileSync, writeFileSync } from "node:fs"
import { machineInfo } from "./bench-machine"
import { BUDGETS_PATH, type Transport, type TransportBudgets } from "./frame-breakdown-gate"

export const HEADROOM_FACTOR = 1.3
export const BUDGET_STEP_MS = 0.1
export const BUDGET_FLOOR_MS = 1
/** Below this the floor is timer resolution, not work; such scenes get the flat BUDGET_FLOOR_MS. */
export const NEAR_IDLE_MS = 0.1
/** The floor of fewer frames than this is not a floor (shm gate runs 60 frames, direct 300). */
export const BUDGET_MIN_FRAMES = 50

export const HEADROOM_RULE =
  `budget = ${BUDGET_FLOOR_MS} ms if best < ${NEAR_IDLE_MS} ms, else best x ${HEADROOM_FACTOR} rounded up to ${BUDGET_STEP_MS} ms, where best is the lowest totalMs min (fastest frame) over the reference runs; compared with a strict <`

interface ReferenceReport {
  frames: number
  warmup: number
  transport: string
  invalidReasons?: unknown
  consumerKind?: string
  scenarios: Array<{ name: string; summary: { totalMs: { min: number } }; e2eMs?: { min: number; samples: number } }>
}

export function budgetFor(bestMinMs: number): number {
  if (bestMinMs < NEAR_IDLE_MS) return BUDGET_FLOOR_MS
  // The epsilon keeps 1.3 x 1.0 from rounding up to 1.4 through float error.
  return Number((Math.ceil((bestMinMs * HEADROOM_FACTOR) / BUDGET_STEP_MS - 1e-9) * BUDGET_STEP_MS).toFixed(1))
}

/** Derives the budgets for one transport; every run must be valid and cover the same scenarios. */
export function deriveBudgets(reports: ReferenceReport[], transport: Transport): TransportBudgets & {
  scenarios: Record<string, { maxMs: number; referenceMinMs: number[]; e2eMaxMs?: number; referenceE2eMinMs?: number[] }>
} {
  if (reports.length === 0) throw new Error("need at least one reference report")
  reports.forEach((report, index) => {
    if (report.transport !== transport) throw new Error(`report ${index + 1} is ${report.transport}, expected ${transport}`)
    if (Array.isArray(report.invalidReasons) && report.invalidReasons.length > 0) throw new Error(`report ${index + 1} is marked invalid`)
    if (report.consumerKind !== "builtin-standin" && report.consumerKind !== "real-terminal") {
      throw new Error(`report ${index + 1} is producer-only (consumerKind=${String(report.consumerKind)}); budgets are measured with a consumer attached for both transports`)
    }
    if (report.frames < BUDGET_MIN_FRAMES) throw new Error(`report ${index + 1} has ${report.frames} frames; use at least ${BUDGET_MIN_FRAMES}`)
  })
  const names = reports[0].scenarios.map((scenario) => scenario.name)
  const scenarios = Object.fromEntries(names.map((name) => {
    const found = reports.map((report, index) => {
      const scenario = report.scenarios.find((item) => item.name === name)
      if (!scenario) throw new Error(`report ${index + 1} is missing scenario ${name}`)
      return scenario
    })
    const mins = found.map((scenario) => scenario.summary.totalMs.min)
    // End-to-end budget only for scenes that emit pixels in every reference run (static scenes have no e2e sample).
    const e2eMins = found.every((scenario) => (scenario.e2eMs?.samples ?? 0) > 0) ? found.map((scenario) => scenario.e2eMs!.min) : []
    const round = (value: number) => Number(value.toFixed(3))
    return [name, {
      maxMs: budgetFor(Math.min(...mins)),
      referenceMinMs: mins.map(round),
      ...(e2eMins.length > 0 ? { e2eMaxMs: budgetFor(Math.min(...e2eMins)), referenceE2eMinMs: e2eMins.map(round) } : {}),
    }]
  }))
  return { minFrames: BUDGET_MIN_FRAMES, scenarios }
}

function parseArgs(args: string[]) {
  const value = (key: string) => args.find((arg) => arg.startsWith(`--${key}=`))?.slice(key.length + 3) ?? null
  return {
    transport: (value("transport") ?? "direct") as Transport,
    reports: (value("reports") ?? "").split(",").filter(Boolean),
    note: value("note") ?? "",
    write: args.includes("--write"),
  }
}

function main() {
  const options = parseArgs(process.argv.slice(2))
  if (options.transport !== "direct" && options.transport !== "shm") throw new Error(`invalid --transport: ${options.transport}`)
  const reports = options.reports.map((path) => JSON.parse(readFileSync(path, "utf8")) as ReferenceReport)
  const derived = deriveBudgets(reports, options.transport)
  const existing = existsSync(BUDGETS_PATH)
    ? JSON.parse(readFileSync(BUDGETS_PATH, "utf8")) as { references?: Record<string, unknown>; budgets?: Record<string, unknown> }
    : {}
  const file = {
    rule: HEADROOM_RULE,
    references: {
      ...existing.references,
      [options.transport]: {
        generatedAt: new Date().toISOString(),
        machine: machineInfo(),
        runs: reports.length,
        frames: reports[0].frames,
        warmup: reports[0].warmup,
        note: options.note,
      },
    },
    budgets: { ...existing.budgets, [options.transport]: derived },
  }
  const text = JSON.stringify(file, null, 2) + "\n"
  if (options.write) {
    writeFileSync(BUDGETS_PATH, text)
    console.log(`wrote ${BUDGETS_PATH}`)
  } else {
    console.log(text)
  }
}

if (import.meta.main) main()
