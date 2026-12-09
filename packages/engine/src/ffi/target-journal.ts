/**
 * target-journal.ts — exact content digest of a render target's paint history.
 *
 * A layer target is cleared and then painted by a deterministic sequence of
 * native calls. Two paints that start from a clear and submit byte-identical
 * calls (same packed streams, same text batches, same immutable image handles,
 * same scissor state) produce byte-identical pixels. The journal folds every
 * such call into a 128-bit digest so a consumer (the backdrop blur cache) can
 * prove "the pixels behind this panel are unchanged" without reading them back.
 *
 * Central seam: `guardSymbols` wraps the native symbol tables once, where they
 * are opened, so no call site can skip the digest. Policy is default-deny:
 *   - every known symbol is classified in `TARGET_FFI_CLASS`;
 *   - an unclassified symbol invalidates every journal (it may touch a target);
 *   - a hashed call with an image handle that is not known to be immutable
 *     invalidates its journal;
 *   - a native error invalidates its journal;
 *   - a journal is only valid after `BeginLayer(load=0)` (a clear), so its
 *     content never depends on unhashed history.
 * An invalid journal reports no digest, which disables the cache for that
 * paint. The journal only exists while a paint asked for it (`activate`), so
 * scenes without a cacheable backdrop pay nothing but one Map-size check.
 */

import { toArrayBuffer, type Pointer } from "bun:ffi"

/** How a native symbol relates to render-target pixels. */
export type TargetFfiClass =
  /** Takes no target handle and cannot change target pixels. */
  | "none"
  /** Reads a target (copy, readback, presentation) but never writes it. */
  | "read"
  /** Writes a target; folded into the digest by an explicit hook below. */
  | "hashed"
  /** Writes a target in a way the digest does not model: invalidates it. */
  | "poison-target"
  /** Ends a target's life; its journal and scissor state are dropped. */
  | "destroy"
  /** Drops every journal (the context, and every target in it, is gone). */
  | "reset-all"

/**
 * Classification of every native symbol the engine opens. Enumerated by
 * `target-journal.test.ts`, which fails when a symbol of any bridge table is
 * missing here. An unlisted symbol is treated as potentially mutating.
 */
export const TARGET_FFI_CLASS: Record<string, TargetFfiClass> = {
  vexart_version: "none",
  vexart_context_create: "none",
  vexart_context_destroy: "reset-all",
  vexart_paint_dispatch: "hashed",
  vexart_paint_upload_image: "none",
  vexart_paint_remove_image: "none",
  vexart_composite_target_create: "none",
  vexart_composite_target_destroy: "destroy",
  // Drops pooled textures only; no live target is touched.
  vexart_composite_pool_clear: "none",
  vexart_context_trim: "none",
  vexart_composite_target_begin_layer: "hashed",
  vexart_composite_target_end_layer: "hashed",
  vexart_composite_target_set_scissor: "hashed",
  vexart_composite_target_reset_scissor: "hashed",
  vexart_composite_render_image_layer: "hashed",
  vexart_composite_render_image_transform_layer: "hashed",
  // Reads a per-frame temp target (not a content-stable identity) into `args[1]`:
  // the destination journal cannot be hashed, so it is invalidated.
  vexart_composite_render_clipped_region: "poison-target",
  // Creates and destroys its own targets; touches no engine-owned target.
  vexart_composite_clip_emulation_selftest: "none",
  vexart_composite_update_uniform: "poison-target",
  vexart_composite_layers_batch: "poison-target",
  vexart_composite_recompose: "poison-target",
  vexart_composite_copy_region_to_image: "read",
  vexart_composite_image_filter_backdrop: "none",
  vexart_composite_image_mask_rounded_rect: "none",
  vexart_composite_image_mask_rounded_rect_region: "none",
  vexart_composite_readback_rgba: "read",
  vexart_kitty_set_transport: "none",
  vexart_kitty_set_partial_emit: "none",
  vexart_kitty_partial_observe_input: "none",
  vexart_kitty_partial_status: "none",
  vexart_kitty_shm_prepare: "none",
  vexart_kitty_shm_release: "none",
  vexart_kitty_emit_frame_with_stats: "read",
  vexart_kitty_delete_layer: "none",
  vexart_kitty_delete_placeholder: "none",
  vexart_kitty_emit_frame_shm_ring: "read",
  vexart_kitty_emit_frame_shm_owned: "read",
  vexart_kitty_emit_placeholder_shm_ring: "read",
  vexart_kitty_emit_placeholder_shm_frame: "read",
  vexart_kitty_shm_is_consumed: "none",
  vexart_kitty_shm_is_drained: "none",
  vexart_kitty_shm_cleanup_all: "none",
  vexart_resource_get_stats: "none",
  vexart_resource_set_budget: "none",
  vexart_image_asset_register: "none",
  vexart_image_asset_touch: "none",
  vexart_image_asset_retain: "none",
  vexart_image_asset_release: "none",
  vexart_get_last_error_length: "none",
  vexart_copy_last_error: "none",
  vexart_font_init: "none",
  vexart_font_query: "none",
  vexart_font_render_text: "hashed",
  vexart_font_render_batch: "hashed",
  vexart_font_measure: "none",
  vexart_font_layout_measure: "none",
}

type Journal = { a: bigint; b: bigint; valid: boolean }
type RawFn = (...args: unknown[]) => unknown

const SEED_A = 0x9e3779b97f4a7c15n
const SEED_B = 0xc2b2ae3d27d4eb4fn

const journals = new Map<bigint, Journal>()
/** Persistent hardware-scissor state of every target (`rec.scissor` in native). */
const scissors = new Map<bigint, string>()
let unknownScissorCounter = 0

let stableImage: (handle: bigint) => boolean = () => false
/**
 * Registers the predicate that proves an image handle names immutable
 * content. Native handles come from a monotonic counter and no FFI mutates an
 * image in place, so a handle that is still live is an exact content identity.
 */
export function setStableImagePredicate(fn: (handle: bigint) => boolean): void {
  stableImage = fn
}

const textEncoder = new TextEncoder()
const scratch = new ArrayBuffer(128)
const scratchView = new DataView(scratch)
const scratchBytes = new Uint8Array(scratch)

function foldBytes(journal: Journal, bytes: Uint8Array): void {
  journal.a = Bun.hash.wyhash(bytes, journal.a)
  journal.b = Bun.hash.xxHash3(bytes, journal.b)
}

function foldNative(journal: Journal, tag: number, pointer: unknown, length: unknown): void {
  const size = Number(length)
  scratchView.setUint32(0, tag, true)
  scratchView.setUint32(4, size >>> 0, true)
  foldBytes(journal, scratchBytes.subarray(0, 8))
  if (size === 0) return
  if (typeof pointer !== "number") {
    journal.valid = false
    return
  }
  foldBytes(journal, new Uint8Array(toArrayBuffer(pointer as unknown as Pointer, 0, size)))
}

function foldNumbers(journal: Journal, tag: number, values: readonly (number | bigint)[]): void {
  scratchView.setUint32(0, tag, true)
  let offset = 4
  for (const value of values) {
    if (typeof value === "bigint") scratchView.setBigUint64(offset, value, true)
    else scratchView.setFloat64(offset, value, true)
    offset += 8
  }
  foldBytes(journal, scratchBytes.subarray(0, offset))
}

function invalidateAll(): void {
  for (const journal of journals.values()) journal.valid = false
}

function scissorOf(target: bigint): string {
  return scissors.get(target) ?? "none"
}

const T_DISPATCH = 1
const T_BEGIN = 2
const T_END = 3
const T_IMAGE = 4
const T_IMAGE_XFORM = 5
const T_TEXT = 6
const T_TEXT_BATCH = 7
const T_SCISSOR = 8

const IMAGE_TRANSFORM_INSTANCE_BYTES = 48

/** Folds a call and invalidates the journal when native reported an error. */
function guarded(target: unknown, fold: (journal: Journal) => void, call: () => unknown): unknown {
  const journal = typeof target === "bigint" ? journals.get(target) : undefined
  if (journal && journal.valid) fold(journal)
  const rc = call()
  if (journal && rc !== 0) journal.valid = false
  return rc
}

const HOOKS: Record<string, (fn: RawFn) => RawFn> = {
  vexart_paint_dispatch: (fn) => (ctx, target, data, length, stats) => {
    if (journals.size === 0) return fn(ctx, target, data, length, stats)
    return guarded(target, (j) => foldNative(j, T_DISPATCH, data, length), () => fn(ctx, target, data, length, stats))
  },
  vexart_composite_target_begin_layer: (fn) => (ctx, target, mode, clear) => {
    if (journals.size === 0) return fn(ctx, target, mode, clear)
    const journal = typeof target === "bigint" ? journals.get(target) : undefined
    if (journal && mode === 0) {
      // A clear makes the content independent of all earlier history.
      journal.a = SEED_A
      journal.b = SEED_B
      journal.valid = true
    }
    return guarded(
      target,
      (j) => {
        foldNumbers(j, T_BEGIN, [Number(mode), Number(clear)])
        foldBytes(j, textEncoder.encode(scissorOf(target as bigint)))
      },
      () => fn(ctx, target, mode, clear),
    )
  },
  vexart_composite_target_end_layer: (fn) => (ctx, target) => {
    if (journals.size === 0) return fn(ctx, target)
    return guarded(target, (j) => foldNumbers(j, T_END, []), () => fn(ctx, target))
  },
  // Scissor state persists on the target across paints, so it is tracked even
  // while no journal is active.
  vexart_composite_target_set_scissor: (fn) => (ctx, target, x, y, w, h) => {
    const rc = guarded(
      target,
      (j) => foldNumbers(j, T_SCISSOR, [Number(x), Number(y), Number(w), Number(h)]),
      () => fn(ctx, target, x, y, w, h),
    )
    if (typeof target === "bigint") scissors.set(target, rc === 0 ? `${x},${y},${w},${h}` : `?${unknownScissorCounter++}`)
    return rc
  },
  vexart_composite_target_reset_scissor: (fn) => (ctx, target) => {
    const rc = guarded(target, (j) => foldNumbers(j, T_SCISSOR, []), () => fn(ctx, target))
    if (typeof target === "bigint") scissors.set(target, rc === 0 ? "none" : `?${unknownScissorCounter++}`)
    return rc
  },
  vexart_composite_render_image_layer: (fn) => (ctx, target, image, x, y, w, h, z, clear) => {
    if (journals.size === 0) return fn(ctx, target, image, x, y, w, h, z, clear)
    return guarded(
      target,
      (j) => {
        if (typeof image !== "bigint" || !stableImage(image)) j.valid = false
        else foldNumbers(j, T_IMAGE, [image, Number(x), Number(y), Number(w), Number(h), Number(z), Number(clear)])
      },
      () => fn(ctx, target, image, x, y, w, h, z, clear),
    )
  },
  vexart_composite_render_image_transform_layer: (fn) => (ctx, target, image, data, clear) => {
    if (journals.size === 0) return fn(ctx, target, image, data, clear)
    return guarded(
      target,
      (j) => {
        if (typeof image !== "bigint" || !stableImage(image)) {
          j.valid = false
          return
        }
        foldNumbers(j, T_IMAGE_XFORM, [image, Number(clear)])
        foldNative(j, T_IMAGE_XFORM, data, IMAGE_TRANSFORM_INSTANCE_BYTES)
      },
      () => fn(ctx, target, image, data, clear),
    )
  },
  vexart_font_render_text: (fn) => (ctx, target, text, textLength, params, paramsLength, stats) => {
    if (journals.size === 0) return fn(ctx, target, text, textLength, params, paramsLength, stats)
    return guarded(
      target,
      (j) => {
        foldNative(j, T_TEXT, text, textLength)
        foldNative(j, T_TEXT, params, paramsLength)
      },
      () => fn(ctx, target, text, textLength, params, paramsLength, stats),
    )
  },
  vexart_font_render_batch: (fn) => (ctx, target, data, length, stats) => {
    if (journals.size === 0) return fn(ctx, target, data, length, stats)
    return guarded(target, (j) => foldNative(j, T_TEXT_BATCH, data, length), () => fn(ctx, target, data, length, stats))
  },
}

/**
 * Wraps a native symbol table. Pass-through for symbols that cannot change
 * target pixels; hashing hooks for the allow-listed mutators; invalidation for
 * everything else. Returns a new plain object with the same keys.
 */
export function guardSymbols<T extends object>(symbols: T): T {
  const wrapped: Record<string, unknown> = {}
  for (const [name, value] of Object.entries(symbols)) {
    if (typeof value !== "function") {
      wrapped[name] = value
      continue
    }
    const fn = value as RawFn
    const kind = TARGET_FFI_CLASS[name]
    if (kind === "none" || kind === "read") {
      wrapped[name] = fn
    } else if (kind === "hashed") {
      const hook = HOOKS[name]
      wrapped[name] = hook ? hook(fn) : invalidating(fn)
    } else if (kind === "poison-target") {
      wrapped[name] = (...args: unknown[]) => {
        const journal = typeof args[1] === "bigint" ? journals.get(args[1]) : undefined
        if (journal) journal.valid = false
        return fn(...args)
      }
    } else if (kind === "destroy") {
      wrapped[name] = (...args: unknown[]) => {
        if (typeof args[1] === "bigint") {
          journals.delete(args[1])
          scissors.delete(args[1])
        }
        return fn(...args)
      }
    } else if (kind === "reset-all") {
      wrapped[name] = (...args: unknown[]) => {
        resetAllJournals()
        return fn(...args)
      }
    } else {
      wrapped[name] = invalidating(fn)
    }
  }
  return wrapped as T
}

function invalidating(fn: RawFn): RawFn {
  return (...args) => {
    if (journals.size > 0) invalidateAll()
    return fn(...args)
  }
}

/** Starts journaling a target. Invalid until its next clearing BeginLayer. */
export function activateJournal(target: bigint): void {
  journals.set(target, { a: SEED_A, b: SEED_B, valid: false })
}

/** Stops journaling a target (its next paint pays no hashing cost). */
export function deactivateJournal(target: bigint): void {
  journals.delete(target)
}

/** Digest of everything painted into the target since its last clear, or null. */
export function journalDigest(target: bigint): string | null {
  const journal = journals.get(target)
  if (!journal || !journal.valid) return null
  return journal.a.toString(36) + "." + journal.b.toString(36)
}

/** Drops every journal and scissor record (context destroyed). */
export function resetAllJournals(): void {
  journals.clear()
  scissors.clear()
}

/** Test seam: whether a journal exists and is currently valid. */
export function hasJournal(target: bigint): boolean {
  return journals.has(target)
}

/** Names with an explicit hashing hook; the classification test cross-checks it. */
export function hashedSymbolNames(): string[] {
  return Object.keys(HOOKS)
}
