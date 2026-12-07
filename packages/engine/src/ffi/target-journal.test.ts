import { describe, expect, test, beforeEach } from "bun:test"
import { FFIType, ptr } from "bun:ffi"
import {
  KITTY_PLACEHOLDER_SYMBOLS,
  KITTY_SHM_CLEANUP_SYMBOLS,
  KITTY_SHM_SYMBOLS,
  MSDF_FONT_SYMBOLS,
  MSDF_LEGACY_FONT_SYMBOLS,
  VEXART_SYMBOLS,
} from "./vexart-bridge"
import {
  TARGET_FFI_CLASS,
  activateJournal,
  deactivateJournal,
  guardSymbols,
  hashedSymbolNames,
  journalDigest,
  resetAllJournals,
  setStableImagePredicate,
} from "./target-journal"

const TARGET = 7n
const CTX = 1n

describe("native symbol classification", () => {
  const tables = {
    VEXART_SYMBOLS,
    MSDF_FONT_SYMBOLS,
    MSDF_LEGACY_FONT_SYMBOLS,
    KITTY_PLACEHOLDER_SYMBOLS,
    KITTY_SHM_SYMBOLS,
    KITTY_SHM_CLEANUP_SYMBOLS,
  }

  test("every native symbol is classified (add new symbols to TARGET_FFI_CLASS)", () => {
    const missing = Object.entries(tables).flatMap(([table, symbols]) =>
      Object.keys(symbols).filter((name) => !(name in TARGET_FFI_CLASS)).map((name) => `${table}.${name}`))
    expect(missing).toEqual([])
  })

  test("every classified symbol exists in a bridge table", () => {
    const known = new Set(Object.values(tables).flatMap((symbols) => Object.keys(symbols)))
    expect(Object.keys(TARGET_FFI_CLASS).filter((name) => !known.has(name))).toEqual([])
  })

  test("symbols whose first two args are (ctx, target) are never classified 'none'", () => {
    // `none` means no target handle. The u64,u64 prefix is how the bridge spells (ctx, target).
    const suspicious = Object.entries(VEXART_SYMBOLS)
      .filter(([, def]) => def.args[0] === FFIType.u64 && def.args[1] === FFIType.u64)
      .map(([name]) => name)
      .filter((name) => TARGET_FFI_CLASS[name] === "none")
    // image removal, image filters and asset calls take (ctx, image) and are image-only.
    const imageOnly = new Set([
      "vexart_paint_remove_image",
      "vexart_composite_image_filter_backdrop",
      "vexart_composite_image_mask_rounded_rect",
      "vexart_composite_image_mask_rounded_rect_region",
      "vexart_image_asset_touch",
    ])
    expect(suspicious.filter((name) => !imageOnly.has(name))).toEqual([])
  })

  test("every hashed symbol has a hashing hook and every hook is classified hashed", () => {
    const hashed = Object.entries(TARGET_FFI_CLASS).filter(([, kind]) => kind === "hashed").map(([name]) => name).sort()
    expect(hashedSymbolNames().sort()).toEqual(hashed)
  })
})

describe("target journal", () => {
  const calls: string[] = []
  let rc = 0
  const fake = (name: string) => (..._args: unknown[]) => {
    calls.push(name)
    return rc
  }
  const names = Object.keys(TARGET_FFI_CLASS)
  const guarded = () => guardSymbols(Object.fromEntries(names.map((name) => [name, fake(name)])) as Record<string, (...a: unknown[]) => number>)
  const bytes = (...values: number[]) => new Uint8Array(values)
  const stats = new Uint8Array(32)
  let g = guarded()
  const dispatch = (data: Uint8Array) => g.vexart_paint_dispatch(CTX, TARGET, ptr(data), data.length, ptr(stats))
  const begin = (mode: number) => g.vexart_composite_target_begin_layer(CTX, TARGET, mode, 0)

  beforeEach(() => {
    calls.length = 0
    rc = 0
    resetAllJournals()
    setStableImagePredicate((handle) => handle < 100n)
    g = guarded()
  })

  test("same history gives the same digest; different bytes give a different one", () => {
    activateJournal(TARGET)
    begin(0)
    dispatch(bytes(1, 2, 3))
    const a = journalDigest(TARGET)
    activateJournal(TARGET)
    begin(0)
    dispatch(bytes(1, 2, 3))
    expect(journalDigest(TARGET)).toBe(a)
    activateJournal(TARGET)
    begin(0)
    dispatch(bytes(1, 2, 4))
    expect(journalDigest(TARGET)).not.toBe(a)
    expect(a).not.toBeNull()
  })

  test("call order, scissor state and clear color are part of the digest", () => {
    const run = (setup: () => void) => {
      activateJournal(TARGET)
      setup()
      begin(0)
      dispatch(bytes(9))
      return journalDigest(TARGET)
    }
    const base = run(() => {})
    expect(run(() => {})).toBe(base)
    // The persistent scissor of the target is inherited by the next layer.
    g.vexart_composite_target_set_scissor(CTX, TARGET, 1, 2, 3, 4)
    expect(run(() => {})).not.toBe(base)
    g.vexart_composite_target_reset_scissor(CTX, TARGET)
    expect(run(() => {})).toBe(base)
    activateJournal(TARGET)
    g.vexart_composite_target_begin_layer(CTX, TARGET, 0, 0xff)
    dispatch(bytes(9))
    expect(journalDigest(TARGET)).not.toBe(base)
  })

  test("a history that does not start from a clear has no digest", () => {
    activateJournal(TARGET)
    expect(journalDigest(TARGET)).toBeNull()
    begin(1)
    dispatch(bytes(1))
    expect(journalDigest(TARGET)).toBeNull()
    begin(0)
    expect(journalDigest(TARGET)).not.toBeNull()
  })

  test("an unclassified symbol invalidates every journal", () => {
    const table = guardSymbols({ vexart_future_target_writer: fake("future") } as Record<string, (...a: unknown[]) => number>)
    activateJournal(TARGET)
    begin(0)
    expect(journalDigest(TARGET)).not.toBeNull()
    table.vexart_future_target_writer(CTX, TARGET)
    expect(journalDigest(TARGET)).toBeNull()
    expect(calls).toContain("future")
  })

  test("poison-target symbols invalidate only their target", () => {
    activateJournal(TARGET)
    activateJournal(8n)
    begin(0)
    g.vexart_composite_target_begin_layer(CTX, 8n, 0, 0)
    g.vexart_composite_layers_batch(CTX, TARGET, 0, 0)
    expect(journalDigest(TARGET)).toBeNull()
    expect(journalDigest(8n)).not.toBeNull()
  })

  test("image draws require an immutable (live) image handle", () => {
    activateJournal(TARGET)
    begin(0)
    g.vexart_composite_render_image_layer(CTX, TARGET, 5n, 0, 0, 10, 10, 0, 0)
    const stable = journalDigest(TARGET)
    expect(stable).not.toBeNull()
    g.vexart_composite_render_image_layer(CTX, TARGET, 500n, 0, 0, 10, 10, 0, 0)
    expect(journalDigest(TARGET)).toBeNull()
    activateJournal(TARGET)
    begin(0)
    g.vexart_composite_render_image_layer(CTX, TARGET, 6n, 0, 0, 10, 10, 0, 0)
    expect(journalDigest(TARGET)).not.toBe(stable)
  })

  test("a native error invalidates the journal", () => {
    activateJournal(TARGET)
    begin(0)
    rc = -3
    dispatch(bytes(1))
    expect(journalDigest(TARGET)).toBeNull()
  })

  test("inactive targets are not hashed and destroying a target or context drops the journal", () => {
    begin(0)
    dispatch(bytes(1))
    expect(journalDigest(TARGET)).toBeNull()
    activateJournal(TARGET)
    begin(0)
    g.vexart_composite_target_destroy(CTX, TARGET)
    expect(journalDigest(TARGET)).toBeNull()
    activateJournal(TARGET)
    begin(0)
    g.vexart_context_destroy(CTX)
    expect(journalDigest(TARGET)).toBeNull()
    deactivateJournal(TARGET)
  })
})
