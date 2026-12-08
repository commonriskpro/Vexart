import { describe, expect, test } from "bun:test"
import { budgetFor, deriveBudgets, HEADROOM_FACTOR } from "./frame-breakdown-budgets"

const run = (mins: Record<string, number>, overrides: Record<string, unknown> = {}) => ({
  frames: 300,
  warmup: 60,
  transport: "direct",
  invalidReasons: [],
  consumerKind: "builtin-standin",
  scenarios: Object.entries(mins).map(([name, min]) => ({ name, summary: { totalMs: { min, p50: min * 3, p95: min * 30 } } })),
  ...overrides,
})

describe("budget derivation", () => {
  test("1.3x the worst floor rounded up to 0.1 ms; a flat 1 ms for near-idle scenes", () => {
    expect(HEADROOM_FACTOR).toBe(1.3)
    expect(budgetFor(3.1)).toBe(4.1)
    expect(budgetFor(2.8)).toBe(3.7)
    expect(budgetFor(1)).toBe(1.3)
    expect(budgetFor(6.2)).toBe(8.1)
    expect(budgetFor(0.0004)).toBe(1)
    expect(budgetFor(0.099)).toBe(1)
  })

  test("leaves room for the observed spread of the floor but not for a 1.4x slowdown", () => {
    for (const floor of [1, 2.7, 3.2, 4.4, 6.3, 9]) {
      const budget = budgetFor(floor)
      expect(floor * 1.25).toBeLessThan(budget)
      expect(floor * 1.4).toBeGreaterThanOrEqual(budget)
    }
  })

  test("uses the lowest floor of each scenario (noise only raises a floor) and ignores p50/p95", () => {
    const budgets = deriveBudgets([run({ a: 3, b: 6 }), run({ a: 3.6, b: 5 }), run({ a: 3.1, b: 5.5 })], "direct")
    expect(budgets.scenarios.a.maxMs).toBe(3.9)
    expect(budgets.scenarios.b.maxMs).toBe(6.5)
    expect(budgets.scenarios.a.referenceMinMs).toEqual([3, 3.6, 3.1])
    expect(budgets.minFrames).toBeGreaterThan(0)
  })

  test("accepts a short shm reference run as long as it has enough frames for a floor", () => {
    expect(deriveBudgets([run({ a: 3 }, { frames: 60, transport: "shm" })], "shm").scenarios.a.maxMs).toBe(3.9)
  })

  test("refuses invalid, short, mismatched or incomplete reference runs", () => {
    expect(() => deriveBudgets([run({ a: 1 }, { invalidReasons: ["x"] })], "direct")).toThrow("marked invalid")
    expect(() => deriveBudgets([run({ a: 1 }, { frames: 20 })], "direct")).toThrow("at least")
    expect(() => deriveBudgets([run({ a: 1 }, { transport: "shm" })], "direct")).toThrow("expected direct")
    expect(() => deriveBudgets([run({ a: 1, b: 1 }), run({ a: 1 })], "direct")).toThrow("missing scenario b")
    expect(() => deriveBudgets([], "direct")).toThrow("at least one")
  })

  test.each(["direct", "shm"] as const)("refuses a producer-only %s run: budgets need a consumer attached", (transport) => {
    expect(() => deriveBudgets([run({ a: 1 }, { transport, consumerKind: "none" })], transport)).toThrow("producer-only")
    expect(() => deriveBudgets([run({ a: 1 }, { transport, consumerKind: undefined })], transport)).toThrow("producer-only")
  })
})
