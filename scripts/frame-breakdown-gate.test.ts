import { describe, expect, test } from "bun:test"
import {
  evaluateReport as evaluateWith,
  GATED_STATISTIC,
  loadBudgets,
  parseCli,
  PRD_THRESHOLDS,
  validateReport,
  type TransportBudgets,
} from "./frame-breakdown-gate"
import {
  FRAME_BREAKDOWN_REPORT_VERSION,
  FULL_FRAME_PRESENTATION_PATH,
  MEASUREMENT_SCOPE,
  SCENARIO,
  TRANSPORT_OBSERVATION,
} from "./frame-breakdown-contract"

type Report = Record<string, unknown> & {
  scenarios: Array<Record<string, unknown>>
}

const required = [
  SCENARIO.DASHBOARD_1080P,
  SCENARIO.DIRTY_REGION,
  SCENARIO.COMPOSITOR_ONLY,
  SCENARIO.NOOP_RETAINED,
] as const

// Fixture floors are far below their budgets while p95/p99 are far above them: a
// pass proves that the gate looks at the floor and not at the noisy tail.
const budgets: TransportBudgets = {
  minFrames: 3,
  scenarios: {
    [SCENARIO.DASHBOARD_1080P]: { maxMs: 4 },
    [SCENARIO.DIRTY_REGION]: { maxMs: 4 },
    [SCENARIO.COMPOSITOR_ONLY]: { maxMs: 3.5 },
    [SCENARIO.NOOP_RETAINED]: { maxMs: 1 },
  },
}

/** Evaluates against the fixture budgets, not the machine-specific committed file. */
function evaluateReport(value: unknown, transport: string | null = null, budgetsFor: (t: "direct" | "shm") => TransportBudgets | null = () => budgets) {
  return evaluateWith(value, transport, budgetsFor)
}

function scenario(name: string, floor: number, p95 = floor * 6, p99 = p95): Record<string, unknown> {
  return {
    name,
    width: 1920,
    height: 1080,
    framesRequested: 3,
    framesMeasured: 3,
    framesEmitted: name === SCENARIO.NOOP_RETAINED ? 0 : 3,
    framesSkipped: 0,
    framesNotPresented: name === SCENARIO.NOOP_RETAINED ? 3 : 0,
    summary: {
      totalMs: { min: floor, p50: floor * 1.1, p95, p99, avg: floor * 1.3 },
      layoutMs: { p95: 0.1 },
    },
    e2eMs: name === SCENARIO.NOOP_RETAINED
      ? { samples: 0, min: 0, p50: 0, p95: 0, p99: 0, max: 0, avg: 0 }
      : { samples: 3, min: floor * 1.2, p50: floor * 1.4, p95: floor * 1.6, p99: floor * 1.6, max: floor * 1.6, avg: floor * 1.4 },
    ...(name === SCENARIO.COMPOSITOR_ONLY
      ? { compositorTransformValues: [-8, 8, -8], compositorTransformChanged: true }
      : {}),
  }
}

function report(): Report {
  return {
    version: FRAME_BREAKDOWN_REPORT_VERSION,
    generatedAt: "2026-09-07T00:00:00.000Z",
    runtime: "bun test",
    platform: "darwin",
    arch: "arm64",
    frames: 3,
    warmup: 1,
    transport: "shm",
    nativePresentation: true,
    measurementScope: MEASUREMENT_SCOPE,
    visibleTerminalLatencyMeasured: false,
    presentationPath: FULL_FRAME_PRESENTATION_PATH,
    transportObservation: TRANSPORT_OBSERVATION,
    deprecatedMetrics: [],
    consumerKind: "builtin-standin",
    producerOnly: false,
    e2eMeasured: true,
    invalidReasons: [],
    scenarios: [
      scenario(SCENARIO.DASHBOARD_1080P, 3.1),
      scenario(SCENARIO.DIRTY_REGION, 2.9),
      scenario(SCENARIO.COMPOSITOR_ONLY, 2.5),
      scenario(SCENARIO.NOOP_RETAINED, 0.001),
    ],
  }
}

function cloneReport(): Report {
  return structuredClone(report())
}

function getScenario(value: Report, name: string): Record<string, unknown> {
  const found = value.scenarios.find((item) => item.name === name)
  if (!found) throw new Error(`fixture missing ${name}`)
  return found
}

describe("frame breakdown gate", () => {
  test("accepts a complete report and gates the floor (min), not the noisy tail", () => {
    const result = evaluateReport(report())
    expect(result.passed).toBe(true)
    expect(GATED_STATISTIC).toBe("min")
    expect(result.checks.map((check) => check.statistic)).toEqual(["min", "min", "min", "min"])
    // p95 is 6x the floor here and over every budget (but the near-idle scene): informational only.
    expect(result.checks.filter((check) => check.scenario !== SCENARIO.NOOP_RETAINED).every((check) => check.p95Ms > check.maxMs)).toBe(true)
  })

  test("a scheduler spike (huge p50/p95/p99/max, normal floor) passes; a shifted floor fails", () => {
    const spiky = cloneReport()
    const spikyTotal = getScenario(spiky, SCENARIO.DIRTY_REGION).summary as Record<string, unknown>
    spikyTotal.totalMs = { min: 2.9, p50: 9, p95: 40, p99: 60, max: 80, avg: 12 }
    expect(evaluateReport(spiky).passed).toBe(true)

    const slower = cloneReport()
    const slowerTotal = getScenario(slower, SCENARIO.DIRTY_REGION).summary as Record<string, unknown>
    slowerTotal.totalMs = { min: 2.9 * 1.4, p50: 3.2 * 1.4, p95: 5, p99: 6, avg: 4 }
    const result = evaluateReport(slower)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("dirty-region.summary.totalMs.min=4.06ms must be < 4.00ms (time budget)")
  })

  test("reports PRD 7.3 targets for shm without gating on them", () => {
    const value = cloneReport()
    const dirty = getScenario(value, SCENARIO.DIRTY_REGION).summary as Record<string, unknown>
    dirty.totalMs = { min: 2.9, p50: 3.2, p95: 7.59, p99: 9, avg: 4 }
    const result = evaluateReport(value)
    expect(result.passed).toBe(true)
    expect(result.prd.map((target) => [target.scenario, target.percentile, target.met])).toEqual([
      [SCENARIO.DASHBOARD_1080P, "p95", false],
      [SCENARIO.DIRTY_REGION, "p95", false],
      [SCENARIO.COMPOSITOR_ONLY, "p95", false],
      [SCENARIO.NOOP_RETAINED, "p99", true],
    ])
    const direct = cloneReport()
    direct.transport = "direct"
    expect(evaluateReport(direct, "direct").prd).toEqual([])
  })

  test("the PRD targets stay the documented 7.3 numbers", () => {
    expect(Object.values(PRD_THRESHOLDS).map((target) => target.maxMs)).toEqual([10, 5, 8.33, 1])
  })

  test("defaults to the shared report path and leaves transport unspecified", () => {
    expect(parseCli([])).toEqual({ report: "/tmp/vexart-frame-breakdown-report.json", transport: null })
    expect(parseCli(["--transport=bogus"])).toEqual({ report: "/tmp/vexart-frame-breakdown-report.json", transport: "bogus" })
  })

  test.each(required)("fails when %s is missing", (name) => {
    const value = cloneReport()
    value.scenarios = value.scenarios.filter((item) => item.name !== name)
    const result = evaluateReport(value)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain(`missing scenario: ${name}`)
  })

  test("fails duplicate scenarios instead of selecting one", () => {
    const value = cloneReport()
    value.scenarios.push(structuredClone(value.scenarios[0]))
    const result = evaluateReport(value)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("duplicate scenario: dashboard-1080p")
  })

  test("fails missing and invalid required total metrics", () => {
    const missing = cloneReport()
    const total = getScenario(missing, SCENARIO.DASHBOARD_1080P).summary as Record<string, unknown>
    total.totalMs = { p99: 2 }
    const missingResult = evaluateReport(missing)
    expect(missingResult.errors.join(" ")).toContain("dashboard-1080p.summary.totalMs.min")
    expect(missingResult.errors.join(" ")).toContain("dashboard-1080p.summary.totalMs.p95")

    const invalid = cloneReport()
    const invalidTotal = getScenario(invalid, SCENARIO.NOOP_RETAINED).summary as Record<string, unknown>
    invalidTotal.totalMs = { min: 0, p50: 0, p95: 0, p99: Number.NaN }
    const invalidResult = evaluateReport(invalid)
    expect(invalidResult.errors.join(" ")).toContain("noop-retained.summary.totalMs.p99")
  })

  test("fails duplicate, incoherent, and non-positive sample counts", () => {
    const value = cloneReport()
    const item = getScenario(value, SCENARIO.DIRTY_REGION)
    item.framesMeasured = 2
    const result = evaluateReport(value)
    expect(result.errors.join(" ")).toContain("dirty-region sample count mismatch")

    item.framesRequested = 0
    const invalidResult = evaluateReport(value)
    expect(invalidResult.errors.join(" ")).toContain("dirty-region.framesRequested must be a positive integer")
  })

  test("requires 1080p dimensions and matching transport", () => {
    const value = cloneReport()
    getScenario(value, SCENARIO.DASHBOARD_1080P).width = 800
    const result = evaluateReport(value, "direct")
    expect(result.errors.join(" ")).toContain("dimensions must be 1920×1080")
    expect(result.errors.join(" ")).toContain("transport mismatch: report=shm, requested=direct")
  })

  test("requires compositor evidence to be present and changing", () => {
    const missing = cloneReport()
    const compositor = getScenario(missing, SCENARIO.COMPOSITOR_ONLY)
    delete compositor.compositorTransformValues
    const missingResult = evaluateReport(missing)
    expect(missingResult.errors.join(" ")).toContain("compositorTransformValues is missing")

    const unchanged = cloneReport()
    const unchangedCompositor = getScenario(unchanged, SCENARIO.COMPOSITOR_ONLY)
    unchangedCompositor.compositorTransformValues = [4, 4, 4]
    const unchangedResult = evaluateReport(unchanged)
    expect(unchangedResult.errors.join(" ")).toContain("must change between measured frames")
  })

  test("budget equality fails because the limits are strict", () => {
    for (const name of required) {
      const value = cloneReport()
      const total = getScenario(value, name).summary as Record<string, unknown>
      total.totalMs = { min: budgets.scenarios[name].maxMs, p50: 0, p95: 0, p99: 0 }
      const result = evaluateReport(value)
      expect(result.passed).toBe(false)
      expect(result.errors.join(" ")).toContain("(time budget)")
    }
  })

  test("reports historical stage limits without turning them into PRD gates", () => {
    const value = cloneReport()
    const summary = getScenario(value, SCENARIO.DASHBOARD_1080P).summary as Record<string, unknown>
    summary.layoutMs = { p95: 999 }
    const result = evaluateReport(value)
    expect(result.passed).toBe(true)
    expect(result.supplemental.some((stage) => stage.stage === "layoutMs" && !stage.passed)).toBe(true)
  })

  test.each(["direct", "shm"] as const)("keeps %s compatibility-only when no budgets exist", (transport) => {
    const value = cloneReport()
    value.transport = transport
    const result = evaluateReport(value, transport, () => null)
    expect(result.passed).toBe(true)
    expect(result.compatibilityOnly).toBe(true)
    expect(result.checks).toEqual([])
  })

  test("fails a report the benchmark marked invalid", () => {
    const value = cloneReport()
    value.invalidReasons = ["dirty-region: only 3/60 measured frames were emitted"]
    const result = evaluateReport(value)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("marked invalid by the benchmark")
  })

  test("recomputes emission: a scenario that must emit but did not fails even if not marked invalid", () => {
    const value = cloneReport()
    const dirty = getScenario(value, SCENARIO.DIRTY_REGION)
    dirty.framesEmitted = 1
    dirty.framesNotPresented = 2
    const result = evaluateReport(value)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("dirty-region: only 1/3 measured frames were emitted")
  })

  test("accepts identical-frame skips only for scenarios that may skip", () => {
    const value = cloneReport()
    const dashboard = getScenario(value, SCENARIO.DASHBOARD_1080P)
    dashboard.framesEmitted = 0
    dashboard.framesSkipped = 3
    expect(evaluateReport(value).passed).toBe(true)
    const dirty = getScenario(value, SCENARIO.DIRTY_REGION)
    dirty.framesEmitted = 0
    dirty.framesSkipped = 3
    expect(evaluateReport(value).passed).toBe(false)
  })

  test("rejects reports without emission counts", () => {
    const value = cloneReport()
    delete getScenario(value, SCENARIO.DIRTY_REGION).framesEmitted
    expect(evaluateReport(value).errors.join(" ")).toContain("emission counts")
  })
})

describe("time budgets", () => {
  const scenarioBudgets = {
    minFrames: 3,
    scenarios: {
      [SCENARIO.DASHBOARD_1080P]: { maxMs: 4 },
      [SCENARIO.DIRTY_REGION]: { maxMs: 4 },
      [SCENARIO.COMPOSITOR_ONLY]: { maxMs: 4 },
      [SCENARIO.NOOP_RETAINED]: { maxMs: 1 },
      [SCENARIO.TEXT_HEAVY]: { maxMs: 12 },
    },
  }
  const totals = (min: number) => ({ totalMs: { min, p50: min, p95: min, p99: min, avg: min } })
  const forTransport = (transport: "direct" | "shm") => {
    const value = cloneReport()
    value.transport = transport
    value.scenarios.push(scenario(SCENARIO.TEXT_HEAVY, 6))
    getScenario(value, SCENARIO.DASHBOARD_1080P).summary = totals(3)
    getScenario(value, SCENARIO.DIRTY_REGION).summary = totals(3)
    getScenario(value, SCENARIO.COMPOSITOR_ONLY).summary = totals(3)
    getScenario(value, SCENARIO.NOOP_RETAINED).summary = totals(0)
    return value
  }

  test.each(["direct", "shm"] as const)("%s passes when every budgeted scenario is within its budget", (transport) => {
    const result = evaluateReport(forTransport(transport), transport, () => scenarioBudgets)
    expect(result.errors).toEqual([])
    expect(result.passed).toBe(true)
    expect(result.compatibilityOnly).toBe(false)
    expect(result.checks.length).toBe(5)
  })

  test.each(["direct", "shm"] as const)("%s fails a scenario whose floor is over its budget (equality fails)", (transport) => {
    const value = forTransport(transport)
    getScenario(value, SCENARIO.DASHBOARD_1080P).summary = totals(4)
    const result = evaluateReport(value, transport, () => scenarioBudgets)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("dashboard-1080p.summary.totalMs.min=4.00ms must be < 4.00ms (time budget)")
  })

  test("a 1.4x slowdown of a scenario fails and a 1.2x one passes when the floor sits at the reference", () => {
    const at = (factor: number) => {
      const value = forTransport("direct")
      getScenario(value, SCENARIO.DIRTY_REGION).summary = totals(2.9 * factor)
      return evaluateReport(value, "direct", () => ({ ...scenarioBudgets, scenarios: { ...scenarioBudgets.scenarios, [SCENARIO.DIRTY_REGION]: { maxMs: 3.8 } } }))
    }
    expect(at(1.2).passed).toBe(true)
    expect(at(1.4).passed).toBe(false)
  })

  test("fails when a budgeted scenario is absent instead of skipping it", () => {
    const value = forTransport("direct")
    value.scenarios = value.scenarios.filter((item) => item.name !== SCENARIO.TEXT_HEAVY)
    const result = evaluateReport(value, "direct", () => scenarioBudgets)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("missing scenario: text-heavy-40")
  })

  test("rejects reports with too few frames for a budget", () => {
    const result = evaluateReport(forTransport("direct"), "direct", () => ({ ...scenarioBudgets, minFrames: 100 }))
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("below the 100 frames needed")
  })

  test.each(["direct", "shm"] as const)("the committed budgets file covers every required scenario for %s", (transport) => {
    const committed = loadBudgets(transport)
    expect(committed).not.toBeNull()
    required.forEach((name) => expect(committed!.scenarios[name]?.maxMs).toBeGreaterThan(0))
  })
})

describe("producer-only reports", () => {
  test.each(["direct", "shm"] as const)("a producer-only %s report is not a transport measurement", (transport) => {
    const value = cloneReport()
    value.transport = transport
    value.consumerKind = "none"
    value.producerOnly = true
    value.e2eMeasured = false
    const result = evaluateReport(value, transport)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("producer-only")
    expect(result.errors.join(" ")).toContain("cannot be compared")
  })

  test("a report without consumerKind (older version, hand-edited) is rejected", () => {
    const value = cloneReport()
    delete value.consumerKind
    const result = evaluateReport(value)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("report.consumerKind is missing or invalid")
  })

  test("a real-terminal report is accepted", () => {
    const value = cloneReport()
    value.consumerKind = "real-terminal"
    const result = evaluateReport(value)
    expect(result.passed).toBe(true)
    expect(result.consumerKind).toBe("real-terminal")
  })
})

describe("end-to-end figures", () => {
  test("are reported next to the gated floor but never decide pass/fail", () => {
    const value = cloneReport()
    const dirty = getScenario(value, SCENARIO.DIRTY_REGION)
    dirty.e2eMs = { samples: 3, min: 90, p50: 100, p95: 120, p99: 120, max: 120, avg: 100 }
    const result = evaluateReport(value)
    expect(result.passed).toBe(true)
    const check = result.checks.find((item) => item.scenario === SCENARIO.DIRTY_REGION)!
    expect(check.e2e).toEqual({ minMs: 90, p50Ms: 100, p95Ms: 120, samples: 3 })
    expect(result.checks.find((item) => item.scenario === SCENARIO.NOOP_RETAINED)!.e2e).toBeNull()
  })

  test("a required scenario must carry its e2eMs, with samples when frames were emitted", () => {
    const missing = cloneReport()
    delete getScenario(missing, SCENARIO.DIRTY_REGION).e2eMs
    expect(evaluateReport(missing).errors.join(" ")).toContain("dirty-region.e2eMs is missing or invalid")

    const empty = cloneReport()
    getScenario(empty, SCENARIO.DIRTY_REGION).e2eMs = { samples: 0, min: 0, p50: 0, p95: 0 }
    expect(evaluateReport(empty).errors.join(" ")).toContain("dirty-region.e2eMs has no samples although 3 frames were emitted")
  })
})

describe("end-to-end budgets", () => {
  const e2eBudgets: TransportBudgets = {
    ...budgets,
    scenarios: { ...budgets.scenarios, [SCENARIO.DIRTY_REGION]: { maxMs: 4, e2eMaxMs: 5 } },
  }

  test("the e2e floor is gated against the stand-in consumer: under budget passes, over fails", () => {
    const ok = evaluateReport(report(), null, () => e2eBudgets)
    expect(ok.passed).toBe(true)
    expect(ok.e2eChecks).toEqual([{ scenario: SCENARIO.DIRTY_REGION, valueMs: 2.9 * 1.2, maxMs: 5, passed: true }])

    const slow = cloneReport()
    getScenario(slow, SCENARIO.DIRTY_REGION).e2eMs = { samples: 3, min: 5.5, p50: 6, p95: 7, p99: 7, max: 7, avg: 6 }
    const result = evaluateReport(slow, null, () => e2eBudgets)
    expect(result.passed).toBe(false)
    expect(result.errors.join(" ")).toContain("dirty-region.e2eMs.min=5.50ms must be < 5.00ms (end-to-end time budget, stand-in consumer)")
  })

  test("against a real terminal the e2e figures are informational", () => {
    const value = cloneReport()
    value.consumerKind = "real-terminal"
    getScenario(value, SCENARIO.DIRTY_REGION).e2eMs = { samples: 3, min: 50, p50: 60, p95: 70, p99: 70, max: 70, avg: 60 }
    const result = evaluateReport(value, null, () => e2eBudgets)
    expect(result.passed).toBe(true)
    expect(result.e2eChecks).toEqual([])
  })
})

describe("gate input hygiene", () => {
  test("fails closed on invalid transport and report metadata", () => {
    const value = cloneReport()
    value.transport = "udp"
    const validation = validateReport(value, "bogus")
    expect(validation.errors.join(" ")).toContain("report.transport is missing or invalid")
    expect(validation.errors.join(" ")).toContain("--transport is invalid")
  })
})
