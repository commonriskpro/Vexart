import { describe, expect, test } from "bun:test"
import { computeNodeLocalTransform } from "../packages/engine/src/loop/composite-retained"
import { createNode, resolveProps } from "../packages/engine/src/ffi/node"
import { setProp } from "../packages/engine/src/reconciler/reconciler"
import {
  applyCompositorTransform,
  compositorTransformForFrame,
  compositorTransformValue,
  DEFAULT_FRAME_BREAKDOWN_REPORT_PATH,
  emissionProblem,
  hasChangingCompositorTransforms,
  metricMeanings,
  needsBuiltinConsumer,
  resolveConsumerKind,
  parseFrameBreakdownOptions,
  SCENARIO,
  SCENARIO_EMISSION,
  stdoutIsKittyTerminal,
} from "./frame-breakdown-contract"

describe("frame breakdown options", () => {
  test("defaults to native presentation and an explicit temporary report", () => {
    const options = parseFrameBreakdownOptions([])

    expect(options.nativePresentation).toBe(true)
    expect(options.transport).toBe("shm")
    expect(options.output).toBe(DEFAULT_FRAME_BREAKDOWN_REPORT_PATH)
  })

  test("keeps an explicit native presentation opt-out truthful", () => {
    const options = parseFrameBreakdownOptions(["--no-native-presentation", "--transport=direct"])

    expect(options.nativePresentation).toBe(false)
    expect(options.transport).toBe("direct")
  })
})

describe("compositor workload", () => {
  test("changes a real node prop and its resolved transform matrix", () => {
    const node = createNode("box")
    node.layout.width = 320
    node.layout.height = 180

    const first = applyCompositorTransform(node, (target, name, value) => setProp(target, name, value), 0)
    const firstMatrix = computeNodeLocalTransform(node)
    const firstValue = compositorTransformValue(node)
    const second = applyCompositorTransform(node, (target, name, value) => setProp(target, name, value), 1)
    const secondMatrix = computeNodeLocalTransform(node)
    const secondValue = compositorTransformValue(node)

    expect(first).toEqual(compositorTransformForFrame(0))
    expect(second).toEqual(compositorTransformForFrame(1))
    expect(firstValue).toBe(-8)
    expect(secondValue).toBe(8)
    expect(resolveProps(node).transform).toEqual(second)
    expect(firstMatrix).not.toBeNull()
    expect(secondMatrix).not.toBeNull()
    expect(Array.from(firstMatrix ?? [])).not.toEqual(Array.from(secondMatrix ?? []))
    expect(hasChangingCompositorTransforms([firstValue, secondValue])).toBe(true)
  })

  test("does not claim a change from one sample", () => {
    expect(hasChangingCompositorTransforms([-8])).toBe(false)
    expect(hasChangingCompositorTransforms([-8, -8])).toBe(false)
  })
})

describe("consumer selection", () => {
  const piped = { isTTY: false, env: {} }
  const ghostty = { isTTY: true, env: { TERM_PROGRAM: "ghostty" } }

  test("auto runs the built-in consumer unless stdout is a Kitty-capable terminal, for both transports", () => {
    expect(needsBuiltinConsumer("auto", piped)).toBe(true)
    expect(needsBuiltinConsumer("auto", { isTTY: true, env: { TERM: "xterm-256color" } })).toBe(true)
    expect(needsBuiltinConsumer("auto", ghostty)).toBe(false)
    expect(needsBuiltinConsumer("auto", { isTTY: true, env: { TERM_PROGRAM: "ghostty", TMUX: "/tmp/tmux" } })).toBe(true)
  })

  test("explicit modes override detection", () => {
    expect(needsBuiltinConsumer("builtin", ghostty)).toBe(true)
    expect(needsBuiltinConsumer("none", piped)).toBe(false)
  })

  test("the consumer kind says who processed the frames", () => {
    expect(resolveConsumerKind("auto", piped)).toBe("builtin-standin")
    expect(resolveConsumerKind("auto", ghostty)).toBe("real-terminal")
    expect(resolveConsumerKind("builtin", ghostty)).toBe("builtin-standin")
    expect(resolveConsumerKind("none", ghostty)).toBe("none")
  })

  test("producer-only reports are labelled as such and e2e is not measured", () => {
    expect(metricMeanings("none").totalMs).toContain("PRODUCER-ONLY (no terminal)")
    expect(metricMeanings("none").e2eMs).toBe("not measured")
    expect(metricMeanings("builtin-standin").e2eMs).toContain("stand-in, not a terminal")
    expect(metricMeanings("real-terminal").e2eMs).toContain("real terminal")
  })

  test("a redirected stdout is never a terminal even with Kitty variables set", () => {
    expect(stdoutIsKittyTerminal({ isTTY: false, env: { KITTY_WINDOW_ID: "1" } })).toBe(false)
  })

  test("parses --consumer and ignores unknown values", () => {
    expect(parseFrameBreakdownOptions([]).consumer).toBe("auto")
    expect(parseFrameBreakdownOptions(["--consumer=none"]).consumer).toBe("none")
    expect(parseFrameBreakdownOptions(["--consumer", "builtin"]).consumer).toBe("builtin")
    expect(parseFrameBreakdownOptions(["--consumer=bogus"]).consumer).toBe("auto")
  })
})

describe("emission guard", () => {
  const counts = (framesEmitted: number, framesSkipped: number, framesNotPresented: number) => ({
    framesMeasured: framesEmitted + framesSkipped + framesNotPresented,
    framesEmitted,
    framesSkipped,
    framesNotPresented,
  })

  test("a scenario whose pixels change every frame must emit every frame", () => {
    expect(emissionProblem(SCENARIO.DIRTY_REGION, counts(60, 0, 0))).toBeNull()
    expect(emissionProblem(SCENARIO.DIRTY_REGION, counts(3, 0, 57))).toContain("only 3/60")
    expect(emissionProblem(SCENARIO.DIRTY_REGION, counts(0, 60, 0))).toContain("60 skipped as identical")
  })

  test("static and noop scenarios may skip", () => {
    expect(emissionProblem(SCENARIO.DASHBOARD_1080P, counts(0, 60, 0))).toBeNull()
    expect(emissionProblem(SCENARIO.NOOP_RETAINED, counts(0, 0, 60))).toBeNull()
  })

  test("every scenario has an explicit expectation", () => {
    Object.values(SCENARIO).forEach((name) => expect(SCENARIO_EMISSION[name]).toBeDefined())
  })
})
