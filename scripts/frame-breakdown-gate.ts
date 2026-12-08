import { existsSync, readFileSync } from "node:fs"
import { join } from "node:path"
import {
  DEFAULT_FRAME_BREAKDOWN_REPORT_PATH,
  emissionProblem,
  FRAME_BREAKDOWN_REPORT_VERSION,
  FULL_FRAME_PRESENTATION_PATH,
  CONSUMER_KINDS,
  MEASUREMENT_SCOPE,
  SCENARIO,
  SCENARIO_EMISSION,
  TRANSPORT_OBSERVATION,
  type ConsumerKind,
  type ScenarioName,
  type TransmissionMode,
} from "./frame-breakdown-contract"

export type Transport = TransmissionMode

const TRANSPORTS: readonly Transport[] = ["direct", "shm"]
// Only these scenarios are gated. Any other scenario in a report (scaling,
// animated, scroll, ...) is accepted and ignored.
const REQUIRED_SCENARIOS = [
  SCENARIO.DASHBOARD_1080P,
  SCENARIO.DIRTY_REGION,
  SCENARIO.COMPOSITOR_ONLY,
  SCENARIO.NOOP_RETAINED,
] as const
export type Scenario = (typeof REQUIRED_SCENARIOS)[number]

/**
 * PRD 7.3 targets. They are machine-independent product goals, reported next to
 * every shm run but NOT pass/fail: the p95/p99 of a 60-frame run is the 3rd
 * worst sample, so one scheduler hiccup on a busy desktop moves it by 2x-4x
 * while the code did not change. Pass/fail uses the per-scenario floor (min)
 * against the budgets file, for every transport.
 */
export const PRD_THRESHOLDS = {
  [SCENARIO.DASHBOARD_1080P]: { percentile: "p95", maxMs: 10 },
  [SCENARIO.DIRTY_REGION]: { percentile: "p95", maxMs: 5 },
  [SCENARIO.COMPOSITOR_ONLY]: { percentile: "p95", maxMs: 8.33 },
  [SCENARIO.NOOP_RETAINED]: { percentile: "p99", maxMs: 1 },
} as const satisfies Record<Scenario, { percentile: "p95" | "p99"; maxMs: number }>

/**
 * Time budgets for a transport, derived from reference runs on a known machine
 * (see frame-breakdown-budgets.ts). `maxMs` is compared against the scenario's
 * totalMs `min` (the fastest measured frame): scheduler preemption and desktop
 * load only ever add time to a frame, so the floor moves with the code and not
 * with the machine's mood, while p50/p95/p99 swing 2x-4x between identical
 * runs. A real slowdown of the work shifts every frame, floor included. A
 * budget is an upper bound with headroom, not a target.
 */
export interface TransportBudgets {
  /** Reports with fewer measured frames are rejected: the floor of a handful of frames is not a floor. */
  minFrames: number
  scenarios: Record<string, { maxMs: number; e2eMaxMs?: number }>
}

export const BUDGETS_PATH = join(import.meta.dir, "frame-breakdown-budgets.json")

export function loadBudgets(transport: Transport, path = BUDGETS_PATH): TransportBudgets | null {
  if (!existsSync(path)) return null
  const file = JSON.parse(readFileSync(path, "utf8")) as { budgets?: Partial<Record<Transport, TransportBudgets>> }
  return file.budgets?.[transport] ?? null
}

type Percentile = "p50" | "p95" | "p99" | "avg" | "min" | "max"

/** The statistic the time budgets are compared against. */
export const GATED_STATISTIC = "min" satisfies Percentile

interface PercentileSummary {
  [key: string]: unknown
}

interface ScenarioReport {
  name: string
  width: number
  height: number
  framesRequested: number
  framesMeasured: number
  framesEmitted?: unknown
  framesSkipped?: unknown
  framesNotPresented?: unknown
  summary: Record<string, unknown>
  e2eMs?: unknown
  compositorTransformValues?: unknown
  compositorTransformChanged?: unknown
}

interface BenchmarkReport {
  version: number
  transport: Transport
  frames: number
  warmup: number
  nativePresentation: boolean
  measurementScope: string
  visibleTerminalLatencyMeasured: boolean
  presentationPath: string
  transportObservation: string
  consumerKind: ConsumerKind
  invalidReasons: unknown
  scenarios: ScenarioReport[]
}

export interface ReportValidation {
  report: BenchmarkReport | null
  errors: string[]
}

export interface ScenarioGateResult {
  scenario: string
  statistic: typeof GATED_STATISTIC
  valueMs: number
  maxMs: number
  passed: boolean
  /** Informational: not part of pass/fail. */
  p50Ms: number
  p95Ms: number
  /** Informational end-to-end figures (producer frame start -> consumer processed the frame); null when no frame was emitted. */
  e2e: { minMs: number; p50Ms: number; p95Ms: number; samples: number } | null
  source: "time budget"
}

/** End-to-end floor against its budget; only compared for the built-in stand-in consumer (other consumers: informational). */
export interface E2eGateResult {
  scenario: string
  valueMs: number
  maxMs: number
  passed: boolean
}

/** PRD 7.3 target vs the measured percentile; informational, never fails the gate. */
export interface PrdTargetResult {
  scenario: Scenario
  percentile: "p95" | "p99"
  valueMs: number
  maxMs: number
  met: boolean
}

export interface SupplementalStageResult {
  scenario: Scenario
  stage: string
  p95Ms: number
  maxMs: number
  passed: boolean
}

export interface GateResult {
  passed: boolean
  transport: Transport | null
  /** Who consumed the frames of the gated report (null when the report was rejected before that was known). */
  consumerKind: ConsumerKind | null
  /** True when no time threshold applied (direct without a budgets file). */
  compatibilityOnly: boolean
  errors: string[]
  checks: ScenarioGateResult[]
  e2eChecks: E2eGateResult[]
  prd: PrdTargetResult[]
  supplemental: SupplementalStageResult[]
}

interface SupplementalStageGate {
  scenario: Scenario
  stage: string
  maxMs: number
}

// Historical stage budgets remain useful diagnostics, but are deliberately not
// release gates. The per-scenario time budgets (totalMs floor) are the only
// pass/fail thresholds.
const SUPPLEMENTAL_STAGE_GATES: Partial<Record<Transport, readonly SupplementalStageGate[]>> = {
  shm: [
    { scenario: SCENARIO.DASHBOARD_1080P, stage: "layoutMs", maxMs: 2 },
    { scenario: SCENARIO.DASHBOARD_1080P, stage: "walkTreeMs", maxMs: 1 },
    { scenario: SCENARIO.DASHBOARD_1080P, stage: "layoutComputeMs", maxMs: 1 },
    { scenario: SCENARIO.DASHBOARD_1080P, stage: "relayoutMs", maxMs: 1.5 },
    { scenario: SCENARIO.DASHBOARD_1080P, stage: "paintRenderGraphMs", maxMs: 1 },
    { scenario: SCENARIO.DASHBOARD_1080P, stage: "paintBackendPaintMs", maxMs: 4 },
    { scenario: SCENARIO.DIRTY_REGION, stage: "layoutMs", maxMs: 1.5 },
    { scenario: SCENARIO.DIRTY_REGION, stage: "relayoutMs", maxMs: 1 },
    { scenario: SCENARIO.DIRTY_REGION, stage: "interactionMs", maxMs: 0.5 },
  ],
}

export interface CliOptions {
  report: string
  transport: string | null
}

export function parseCli(args = process.argv.slice(2)): CliOptions {
  let report = DEFAULT_FRAME_BREAKDOWN_REPORT_PATH
  let transport: string | null = null

  for (let i = 0; i < args.length; i++) {
    const arg = args[i]
    if (arg === "--report") report = args[++i] ?? ""
    else if (arg.startsWith("--report=")) report = arg.slice("--report=".length)
    else if (arg === "--transport") transport = args[++i] ?? ""
    else if (arg.startsWith("--transport=")) transport = arg.slice("--transport=".length)
  }

  return { report, transport }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

function isFiniteNonnegative(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0
}

function isPositiveInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value > 0
}

function isNonnegativeInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0
}

function isTransport(value: unknown): value is Transport {
  return typeof value === "string" && TRANSPORTS.includes(value as Transport)
}

function hasRequiredTransformChange(values: number[]): boolean {
  return values.length >= 2 && values.some((value, index) => index > 0 && value !== values[index - 1])
}

function validateScenario(value: unknown, index: number, errors: string[]): ScenarioReport | null {
  if (!isRecord(value)) {
    errors.push(`scenarios[${index}] must be an object`)
    return null
  }

  const name = value.name
  if (typeof name !== "string") {
    errors.push(`scenarios[${index}].name is missing or invalid`)
    return null
  }

  return value as unknown as ScenarioReport
}

function validatePercentile(summary: PercentileSummary, scenario: Scenario, percentile: Percentile, errors: string[]) {
  const value = summary[percentile]
  if (!isFiniteNonnegative(value)) errors.push(`${scenario}.summary.totalMs.${percentile} must be finite and nonnegative`)
}

export function validateReport(
  value: unknown,
  requestedTransport: string | null = null,
  budgets: TransportBudgets | null = null,
): ReportValidation {
  const errors: string[] = []
  if (!isRecord(value)) return { report: null, errors: ["report must be a JSON object"] }

  if (value.version !== FRAME_BREAKDOWN_REPORT_VERSION) {
    errors.push(`report.version must be ${FRAME_BREAKDOWN_REPORT_VERSION}`)
  }
  if (!isPositiveInteger(value.frames)) errors.push("report.frames must be a positive integer")
  if (!isNonnegativeInteger(value.warmup)) errors.push("report.warmup must be a nonnegative integer")
  if (!isTransport(value.transport)) errors.push("report.transport is missing or invalid")
  if (requestedTransport !== null && !isTransport(requestedTransport)) {
    errors.push(`--transport is invalid: ${requestedTransport || "<missing value>"}`)
  }
  if (isTransport(value.transport) && isTransport(requestedTransport) && value.transport !== requestedTransport) {
    errors.push(`transport mismatch: report=${value.transport}, requested=${requestedTransport}`)
  }
  if (value.nativePresentation !== true && value.nativePresentation !== false) {
    errors.push("report.nativePresentation must be a boolean")
  }
  if (value.measurementScope !== MEASUREMENT_SCOPE) errors.push(`report.measurementScope must be ${MEASUREMENT_SCOPE}`)
  if (value.visibleTerminalLatencyMeasured !== false) errors.push("report.visibleTerminalLatencyMeasured must be false")
  if (value.presentationPath !== FULL_FRAME_PRESENTATION_PATH) errors.push(`report.presentationPath must be ${FULL_FRAME_PRESENTATION_PATH}`)
  if (value.transportObservation !== TRANSPORT_OBSERVATION) errors.push(`report.transportObservation must be ${TRANSPORT_OBSERVATION}`)
  if (!CONSUMER_KINDS.includes(value.consumerKind as ConsumerKind)) {
    errors.push("report.consumerKind is missing or invalid")
  } else if (value.consumerKind === "none" || value.producerOnly !== false || value.e2eMeasured !== true) {
    errors.push(
      "report is producer-only (no terminal consumed the stream): its totalMs is not a transport measurement and direct and shm cannot be compared; "
      + "rerun with --consumer=auto or --consumer=builtin (the default)",
    )
  }

  if (!Array.isArray(value.invalidReasons)) {
    errors.push("report.invalidReasons must be an array")
  } else {
    value.invalidReasons.forEach((reason) => errors.push(`report marked invalid by the benchmark: ${String(reason)}`))
  }
  if (budgets && isPositiveInteger(value.frames) && value.frames < budgets.minFrames) {
    errors.push(`report.frames=${value.frames} is below the ${budgets.minFrames} frames needed for a time budget`)
  }

  const scenariosValue = value.scenarios
  if (!Array.isArray(scenariosValue)) return { report: null, errors: [...errors, "report.scenarios must be an array"] }

  const scenarios: ScenarioReport[] = []
  const names = new Set<string>()
  scenariosValue.forEach((item, index) => {
    const scenario = validateScenario(item, index, errors)
    if (!scenario) return
    if (names.has(scenario.name)) errors.push(`duplicate scenario: ${scenario.name}`)
    names.add(scenario.name)
    scenarios.push(scenario)
  })

  // Emission counts are re-derived here so a hand-edited or stale report cannot
  // pass on timings taken while frames were silently not emitted.
  scenarios.forEach((scenario) => {
    if (!(scenario.name in SCENARIO_EMISSION)) return
    const counts = [scenario.framesEmitted, scenario.framesSkipped, scenario.framesNotPresented]
    if (!counts.every(isNonnegativeInteger)) {
      errors.push(`${scenario.name} emission counts (framesEmitted/framesSkipped/framesNotPresented) are missing or invalid`)
      return
    }
    if (!isPositiveInteger(scenario.framesMeasured)) return
    const problem = emissionProblem(scenario.name as ScenarioName, {
      framesMeasured: scenario.framesMeasured,
      framesEmitted: scenario.framesEmitted as number,
      framesSkipped: scenario.framesSkipped as number,
      framesNotPresented: scenario.framesNotPresented as number,
    })
    if (problem) errors.push(problem)
  })

  const budgeted = Object.keys(budgets?.scenarios ?? {}).filter((name) => !(REQUIRED_SCENARIOS as readonly string[]).includes(name))
  budgeted.forEach((name) => {
    const scenario = scenarios.find((item) => item.name === name)
    if (!scenario) {
      errors.push(`missing scenario: ${name}`)
      return
    }
    if (!isPositiveInteger(scenario.framesMeasured)) errors.push(`${name}.framesMeasured must be a positive integer`)
    const total = isRecord(scenario.summary) && isRecord(scenario.summary.totalMs) ? scenario.summary.totalMs : null
    if (!total) errors.push(`${name}.summary.totalMs is missing or invalid`)
    else {
      validatePercentile(total as PercentileSummary, name as Scenario, GATED_STATISTIC, errors)
      validatePercentile(total as PercentileSummary, name as Scenario, "p50", errors)
      validatePercentile(total as PercentileSummary, name as Scenario, "p95", errors)
    }
    if (budgets?.scenarios[name]?.e2eMaxMs !== undefined && !e2eSummary(scenario)) errors.push(`${name}.e2eMs is missing or invalid`)
  })

  REQUIRED_SCENARIOS.forEach((name) => {
    const matches = scenarios.filter((scenario) => scenario.name === name)
    if (matches.length === 0) {
      errors.push(`missing scenario: ${name}`)
      return
    }

    // Duplicate names have already been diagnosed. Validate the first entry so
    // one malformed duplicate cannot hide a valid scenario or vice versa.
    const scenario = matches[0]
    if (scenario.width !== 1920 || scenario.height !== 1080) {
      errors.push(`${name} dimensions must be 1920×1080 (got ${String(scenario.width)}×${String(scenario.height)})`)
    }
    if (!isPositiveInteger(scenario.framesRequested)) errors.push(`${name}.framesRequested must be a positive integer`)
    if (!isPositiveInteger(scenario.framesMeasured)) errors.push(`${name}.framesMeasured must be a positive integer`)
    if (isPositiveInteger(scenario.framesRequested) && isPositiveInteger(scenario.framesMeasured)) {
      if (scenario.framesMeasured !== scenario.framesRequested) {
        errors.push(`${name} sample count mismatch: requested=${scenario.framesRequested}, measured=${scenario.framesMeasured}`)
      }
      if (isPositiveInteger(value.frames) && scenario.framesRequested !== value.frames) {
        errors.push(`${name}.framesRequested must match report.frames (${value.frames})`)
      }
    }

    const summary = isRecord(scenario.summary) ? scenario.summary : null
    const total = summary && isRecord(summary.totalMs) ? summary.totalMs as PercentileSummary : null
    if (!summary) {
      errors.push(`${name}.summary is missing or invalid`)
    } else if (!total) {
      errors.push(`${name}.summary.totalMs is missing or invalid`)
    } else {
      validatePercentile(total, name, GATED_STATISTIC, errors)
      validatePercentile(total, name, "p50", errors)
      validatePercentile(total, name, "p95", errors)
      validatePercentile(total, name, "p99", errors)
    }

    const e2e = e2eSummary(scenario)
    if (!e2e) errors.push(`${name}.e2eMs is missing or invalid`)
    else if (e2e.samples === 0 && isNonnegativeInteger(scenario.framesEmitted) && scenario.framesEmitted > 0) {
      errors.push(`${name}.e2eMs has no samples although ${scenario.framesEmitted} frames were emitted`)
    }

    if (name === SCENARIO.COMPOSITOR_ONLY) {
      const values = scenario.compositorTransformValues
      if (!Array.isArray(values)) {
        errors.push(`${name}.compositorTransformValues is missing or invalid`)
      } else {
        if (isPositiveInteger(scenario.framesMeasured) && values.length !== scenario.framesMeasured) {
          errors.push(`${name}.compositorTransformValues length must match framesMeasured`)
        }
        const numericValues = values.filter((item): item is number => typeof item === "number" && Number.isFinite(item))
        if (numericValues.length !== values.length) errors.push(`${name}.compositorTransformValues must contain finite numbers`)
        if (!hasRequiredTransformChange(numericValues)) errors.push(`${name}.compositorTransformValues must change between measured frames`)
      }
      if (scenario.compositorTransformChanged !== true) errors.push(`${name}.compositorTransformChanged must be true`)
    }
  })

  const report: BenchmarkReport = {
    version: value.version as number,
    transport: value.transport as Transport,
    frames: value.frames as number,
    warmup: value.warmup as number,
    nativePresentation: value.nativePresentation as boolean,
    measurementScope: value.measurementScope as string,
    visibleTerminalLatencyMeasured: value.visibleTerminalLatencyMeasured as boolean,
    presentationPath: value.presentationPath as string,
    transportObservation: value.transportObservation as string,
    consumerKind: value.consumerKind as ConsumerKind,
    invalidReasons: value.invalidReasons,
    scenarios,
  }
  return { report, errors }
}

interface E2eFigures {
  min: number
  p50: number
  p95: number
  samples: number
}

function e2eSummary(scenario: ScenarioReport): E2eFigures | null {
  const value = scenario.e2eMs
  if (!isRecord(value)) return null
  const { min, p50, p95, samples } = value
  if (!isFiniteNonnegative(min) || !isFiniteNonnegative(p50) || !isFiniteNonnegative(p95) || !isNonnegativeInteger(samples)) return null
  return { min, p50, p95, samples }
}

function scenarioByName(report: BenchmarkReport, name: Scenario): ScenarioReport | null {
  return report.scenarios.find((scenario) => scenario.name === name) ?? null
}

function supplementalResults(report: BenchmarkReport): SupplementalStageResult[] {
  const stageGates = SUPPLEMENTAL_STAGE_GATES[report.transport] ?? []
  return stageGates.flatMap((stageGate) => {
    const scenario = scenarioByName(report, stageGate.scenario)
    if (!scenario || !isRecord(scenario.summary)) return []
    const summary = scenario.summary[stageGate.stage]
    if (!isRecord(summary) || !isFiniteNonnegative(summary.p95)) return []
    return [{
      scenario: stageGate.scenario,
      stage: stageGate.stage,
      p95Ms: summary.p95,
      maxMs: stageGate.maxMs,
      passed: summary.p95 < stageGate.maxMs,
    }]
  })
}

function prdResults(report: BenchmarkReport): PrdTargetResult[] {
  if (report.transport !== "shm") return []
  return REQUIRED_SCENARIOS.map((scenario) => {
    const target = PRD_THRESHOLDS[scenario]
    const total = scenarioByName(report, scenario)!.summary.totalMs as Record<string, unknown>
    const valueMs = total[target.percentile] as number
    return { scenario, percentile: target.percentile, valueMs, maxMs: target.maxMs, met: valueMs < target.maxMs }
  })
}

export function evaluateReport(
  value: unknown,
  requestedTransport: string | null = null,
  budgetsFor: (transport: Transport) => TransportBudgets | null = (transport) => loadBudgets(transport),
): GateResult {
  const reportTransport = isRecord(value) && isTransport(value.transport) ? value.transport : null
  const budgets = reportTransport ? budgetsFor(reportTransport) : null
  const validation = validateReport(value, requestedTransport, budgets)
  if (!validation.report || validation.errors.length > 0) {
    return {
      passed: false,
      transport: isTransport(validation.report?.transport) ? validation.report.transport : null,
      consumerKind: CONSUMER_KINDS.includes(validation.report?.consumerKind as ConsumerKind) ? validation.report!.consumerKind : null,
      compatibilityOnly: false,
      errors: validation.errors,
      checks: [],
      e2eChecks: [],
      prd: [],
      supplemental: [],
    }
  }

  const report = validation.report
  const supplemental = supplementalResults(report)
  const prd = prdResults(report)
  // Without a budgets file there is no time threshold: the run only has to be a valid report.
  if (!budgets) return { passed: true, transport: report.transport, consumerKind: report.consumerKind, compatibilityOnly: true, errors: [], checks: [], e2eChecks: [], prd, supplemental }

  const checks = Object.entries(budgets.scenarios).map(([name, budget]) => {
    const found = report.scenarios.find((scenario) => scenario.name === name)!
    const total = found.summary.totalMs as Record<string, unknown>
    const valueMs = total[GATED_STATISTIC] as number
    const e2e = e2eSummary(found)
    return {
      scenario: name,
      statistic: GATED_STATISTIC,
      valueMs,
      maxMs: budget.maxMs,
      passed: valueMs < budget.maxMs,
      p50Ms: total.p50 as number,
      p95Ms: total.p95 as number,
      e2e: e2e && e2e.samples > 0 ? { minMs: e2e.min, p50Ms: e2e.p50, p95Ms: e2e.p95, samples: e2e.samples } : null,
      source: "time budget" as const,
    }
  })
  // The e2e budgets were measured with the stand-in consumer; a real terminal's figures are not comparable with them.
  const e2eChecks = report.consumerKind !== "builtin-standin" ? [] : Object.entries(budgets.scenarios).flatMap(([name, budget]) => {
    if (budget.e2eMaxMs === undefined) return []
    const e2e = e2eSummary(report.scenarios.find((scenario) => scenario.name === name)!)
    if (!e2e || e2e.samples === 0) return []
    return [{ scenario: name, valueMs: e2e.min, maxMs: budget.e2eMaxMs, passed: e2e.min < budget.e2eMaxMs }]
  })
  const errors = [
    ...checks.filter((check) => !check.passed).map((check) => (
      `${check.scenario}.summary.totalMs.${check.statistic}=${check.valueMs.toFixed(2)}ms must be < ${check.maxMs.toFixed(2)}ms (time budget)`
    )),
    ...e2eChecks.filter((check) => !check.passed).map((check) => (
      `${check.scenario}.e2eMs.min=${check.valueMs.toFixed(2)}ms must be < ${check.maxMs.toFixed(2)}ms (end-to-end time budget, stand-in consumer)`
    )),
  ]
  return { passed: errors.length === 0, transport: report.transport, consumerKind: report.consumerKind, compatibilityOnly: false, errors, checks, e2eChecks, prd, supplemental }
}

export function loadReport(path: string): unknown {
  if (!existsSync(path)) throw new Error(`Frame breakdown report not found: ${path}`)
  return JSON.parse(readFileSync(path, "utf8")) as unknown
}

export function runCli(args = process.argv.slice(2)): number {
  const options = parseCli(args)
  let report: unknown
  try {
    report = loadReport(options.report)
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error))
    return 1
  }

  const result = evaluateReport(report, options.transport)
  const transportLabel = result.transport ?? options.transport ?? "invalid"
  console.log(`\n🚦 Vexart frame breakdown gate — transport=${transportLabel} consumer=${result.consumerKind ?? "unknown"}`)
  console.log("   gated: totalMs floor = producer frame time; e2e floor = frame start -> built-in stand-in consumer processed it (a stand-in, not a terminal; e2e is informational against a real terminal)")
  result.errors.forEach((error) => console.error(`❌ ${error}`))
  result.checks.forEach((check) => {
    const status = check.passed ? "✅" : "❌"
    console.log(`  ${status} ${check.scenario.padEnd(26)} ${check.statistic}=${check.valueMs.toFixed(2)}ms budget<${check.maxMs.toFixed(2)}ms (p50=${check.p50Ms.toFixed(2)} p95=${check.p95Ms.toFixed(2)} informational)${check.e2e ? ` e2e min=${check.e2e.minMs.toFixed(2)} p50=${check.e2e.p50Ms.toFixed(2)} p95=${check.e2e.p95Ms.toFixed(2)} (informational)` : " e2e n/a (no emitted frame)"}`)
  })
  result.e2eChecks.forEach((check) => {
    const status = check.passed ? "✅" : "❌"
    console.log(`  ${status} ${check.scenario.padEnd(26)} e2e min=${check.valueMs.toFixed(2)}ms budget<${check.maxMs.toFixed(2)}ms (frame start -> stand-in consumer processed it)`)
  })
  result.prd.forEach((target) => {
    const status = target.met ? "✅" : "⚠️"
    console.log(`  ${status} PRD 7.3 ${target.scenario.padEnd(18)} ${target.percentile}=${target.valueMs.toFixed(2)}ms target<${target.maxMs.toFixed(2)}ms (diagnostic; not a gate)`)
  })
  result.supplemental.forEach((stage) => {
    const status = stage.passed ? "✅" : "⚠️"
    console.log(`  ${status} supplemental ${stage.scenario.padEnd(18)} ${stage.stage.padEnd(24)} p95=${stage.p95Ms.toFixed(2)}ms threshold=${stage.maxMs.toFixed(2)}ms (diagnostic; not a gate)`)
  })

  if (!result.passed) {
    console.error("\n❌ frame breakdown gate failed")
    return 1
  }
  if (result.compatibilityOnly) {
    console.log(`\n✅ ${result.transport} transport is compatibility-only; no budgets found, so no time threshold applied`)
  } else {
    console.log("\n✅ frame breakdown gate passed")
  }
  return 0
}

if (import.meta.main) process.exitCode = runCli()
