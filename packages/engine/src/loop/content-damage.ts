/**
 * content-damage.ts — What changed in a layer's drawing between two frames.
 *
 * EXPERIMENTAL partial emission needs, per layer, the pixels whose value may differ from the
 * previous frame. The legacy per-layer damage (set by whoever marked a node dirty) is a hint
 * for the repaint, not a statement of what changed: it is padded, unioned, or the whole layer
 * after any layout change. This tracker answers the question from the drawing itself. It keeps,
 * per layer, one signature and one bounding box per draw op of the last frame, and on the next
 * frame reports the union of the old and new effect-expanded bounds of every op that appeared,
 * vanished or changed, plus every backdrop op that samples a damaged pixel.
 *
 * Only paid when partial emission is requested; the default path never builds a tracker.
 */

import type { DamageRect } from "../ffi/damage"
import { intersectRect, unionRect } from "../ffi/damage"
import type { EffectConfig, RenderGraphOp } from "../ffi/render-graph"
import type { TGENode } from "../ffi/node-types"
import { effectPadding, transformedBox, transformSignature } from "./damage-bounds"

type Snapshot = {
  keys: string[]
  sigs: Int32Array
  /** x0, y0, x1, y1 per op: the pixels the op can touch (effects, clip applied). */
  boxes: Float64Array
  /** Pixels a backdrop op reads (its sample bounds), x0, y0, x1, y1; NaN for ops that read none. */
  reads: Float64Array
}

/** What `diff` reports: pixels that may differ, none, or "cannot tell" (no previous frame to compare). */
export type ContentDamage = DamageRect[] | null | undefined

export type ContentDamageTracker = {
  /** Record this frame's drawing of layer `key` and return how it differs from the previous one. */
  diff: (key: string, ops: readonly RenderGraphOp[] | undefined, bounds: DamageRect, nodeOf?: (id: number) => TGENode | undefined) => ContentDamage
  /** Forget layers that are no longer drawn: a layer that returns later starts without a baseline. */
  retain: (keys: ReadonlySet<string>) => void
  clear: () => void
}

// ── Hashing ────────────────────────────────────────────────────────────────

const identities = new WeakMap<object, number>()
let nextIdentity = 1
const identityOf = (value: object) => {
  let id = identities.get(value)
  if (id === undefined) {
    id = nextIdentity++
    identities.set(value, id)
  }
  return id
}

const SKIPPED_KEYS = new Set(["_node", "_transformBuf", "renderObjectId", "onDraw", "displayListCommands"])
/** Typed arrays up to this many elements (transform matrices) are hashed by value, larger ones (pixel buffers) by identity. */
const VALUE_ARRAY_LIMIT = 32
let frameSalt = 0

const mix = (hash: number, value: number) => Math.imul(hash ^ value, 0x01000193) | 0

function hashString(hash: number, text: string): number {
  let next = mix(hash, text.length)
  for (let i = 0; i < text.length; i++) next = mix(next, text.charCodeAt(i))
  return next
}

const scratch = new Float64Array(1)
const scratchWords = new Int32Array(scratch.buffer)

function hashNumber(hash: number, value: number): number {
  if (Number.isInteger(value) && value >= -0x80000000 && value <= 0x7fffffff) return mix(hash, value)
  scratch[0] = value
  return mix(mix(hash, scratchWords[0]!), scratchWords[1]!)
}

function hashValue(hash: number, value: unknown, depth: number): number {
  switch (typeof value) {
    case "number": return hashNumber(mix(hash, 1), value)
    case "string": return hashString(mix(hash, 2), value)
    case "boolean": return mix(mix(hash, 3), value ? 1 : 0)
    case "bigint": return hashString(mix(hash, 4), value.toString())
    case "undefined": return mix(hash, 5)
    case "function": return hash
    default:
  }
  if (value === null) return mix(hash, 6)
  if (depth > 6) return mix(hash, 7)
  if (ArrayBuffer.isView(value)) {
    const view = value as unknown as ArrayLike<number>
    if (view.length > VALUE_ARRAY_LIMIT) return mix(mix(hash, 8), identityOf(value))
    let next = mix(hash, 9)
    for (let i = 0; i < view.length; i++) next = hashNumber(next, view[i]!)
    return next
  }
  if (Array.isArray(value)) {
    let next = mix(hash, 10 + value.length)
    for (const item of value) next = hashValue(next, item, depth + 1)
    return next
  }
  let next = mix(hash, 11)
  for (const key of Object.keys(value as object)) {
    if (SKIPPED_KEYS.has(key)) continue
    next = hashValue(hashString(next, key), (value as Record<string, unknown>)[key], depth + 1)
  }
  return next
}

/**
 * Signature of everything that decides the pixels an op paints. A canvas whose drawing callback
 * has no display-list hash cannot be compared: it counts as changed every frame.
 */
export function opSignature(op: RenderGraphOp): number {
  let hash = hashValue(0x811c9dc5 | 0, op, 0)
  const canvas = (op as { canvas?: { displayListHash?: string | null; onDraw?: unknown } | null }).canvas
  if (canvas && typeof canvas.onDraw === "function" && !canvas.displayListHash) hash = mix(hash, ++frameSalt)
  return hash
}

// ── Bounds ─────────────────────────────────────────────────────────────────

function opBox(op: RenderGraphOp, out: Float64Array, at: number, nodeOf?: (id: number) => TGENode | undefined) {
  const effect = (op as { effect?: EffectConfig | null }).effect
  let x0 = op.x
  let y0 = op.y
  let x1 = op.x + op.width
  let y1 = op.y + op.height
  if (effect) {
    const padding = effectPadding(effect)
    const blur = effect.filter?.blur
    const filterPad = typeof blur === "number" && blur > 0 ? blur * 2 : 0
    x0 -= Math.max(padding.left, filterPad)
    y0 -= Math.max(padding.top, filterPad)
    x1 += Math.max(padding.right, filterPad)
    y1 += Math.max(padding.bottom, filterPad)
  }
  // A transformed node (or a descendant of one) lands where its ancestors' matrices put it.
  const node = op.nodeId !== undefined ? nodeOf?.(op.nodeId) : undefined
  const moved = node ? transformedBox(node, { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }) : null
  if (moved) {
    x0 = Math.min(x0, moved.x)
    y0 = Math.min(y0, moved.y)
    x1 = Math.max(x1, moved.x + moved.width)
    y1 = Math.max(y1, moved.y + moved.height)
  }
  const clip = op.clipBounds
  if (clip) {
    x0 = Math.max(x0, clip.x)
    y0 = Math.max(y0, clip.y)
    x1 = Math.min(x1, clip.x + clip.width)
    y1 = Math.min(y1, clip.y + clip.height)
  }
  out[at] = Math.floor(x0)
  out[at + 1] = Math.floor(y0)
  out[at + 2] = Math.ceil(Math.max(x1, x0))
  out[at + 3] = Math.ceil(Math.max(y1, y0))
}

function opRead(op: RenderGraphOp, out: Float64Array, at: number) {
  const backdrop = op.kind === "effect" ? op.backdrop : null
  if (!backdrop) {
    out[at] = out[at + 1] = out[at + 2] = out[at + 3] = Number.NaN
    return
  }
  const sample = backdrop.sampleBounds
  out[at] = Math.floor(sample.x)
  out[at + 1] = Math.floor(sample.y)
  out[at + 2] = Math.ceil(sample.x + sample.width)
  out[at + 3] = Math.ceil(sample.y + sample.height)
}

function capture(ops: readonly RenderGraphOp[], nodeOf?: (id: number) => TGENode | undefined): Snapshot {
  const count = ops.length
  const keys = new Array<string>(count)
  const sigs = new Int32Array(count)
  const boxes = new Float64Array(count * 4)
  const reads = new Float64Array(count * 4)
  const seen = new Map<string, number>()
  for (let i = 0; i < count; i++) {
    const op = ops[i]!
    const base = `${op.kind}:${op.nodeId ?? "-"}`
    const ordinal = seen.get(base) ?? 0
    seen.set(base, ordinal + 1)
    keys[i] = `${base}:${ordinal}`
    const node = op.nodeId !== undefined ? nodeOf?.(op.nodeId) : undefined
    sigs[i] = mix(opSignature(op), transformSignature(node))
    opBox(op, boxes, i * 4, nodeOf)
    opRead(op, reads, i * 4)
  }
  return { keys, sigs, boxes, reads }
}

// ── Diff ───────────────────────────────────────────────────────────────────

/** Past this many surviving ops a reordered layer is damaged whole instead of comparing pairs. */
const MAX_ORDER_COMPARE = 256
/** Past this many rectangles the list collapses into its bounding box. */
const MAX_RECTS = 32

/** Add `rect` to `list`, absorbing every rectangle it overlaps or touches. */
function addRect(list: DamageRect[], rect: DamageRect) {
  let grown = rect
  for (let i = list.length - 1; i >= 0; i--) {
    const other = list[i]!
    const touches = grown.x <= other.x + other.width && other.x <= grown.x + grown.width
      && grown.y <= other.y + other.height && other.y <= grown.y + grown.height
    if (!touches) continue
    grown = unionRect(grown, other)
    list.splice(i, 1)
    i = list.length
  }
  list.push(grown)
  if (list.length > MAX_RECTS) {
    const all = list.reduce((acc, item) => unionRect(acc, item))
    list.length = 0
    list.push(all)
  }
}

/** Add the part of two ops' boxes that overlap. */
function meet(list: DamageRect[], boxes: Float64Array, a: number, b: number) {
  const x0 = Math.max(boxes[a * 4]!, boxes[b * 4]!)
  const y0 = Math.max(boxes[a * 4 + 1]!, boxes[b * 4 + 1]!)
  const x1 = Math.min(boxes[a * 4 + 2]!, boxes[b * 4 + 2]!)
  const y1 = Math.min(boxes[a * 4 + 3]!, boxes[b * 4 + 3]!)
  if (x1 > x0 && y1 > y0) addRect(list, { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
}

export function createContentDamageTracker(): ContentDamageTracker {
  const previous = new Map<string, Snapshot>()

  const diff: ContentDamageTracker["diff"] = (key, ops, bounds, nodeOf) => {
    if (!ops) {
      previous.delete(key)
      return undefined
    }
    const now = capture(ops, nodeOf)
    const before = previous.get(key)
    previous.set(key, now)
    if (!before) return undefined

    const damage: DamageRect[] = []
    const add = (source: Float64Array, at: number) => {
      const w = source[at + 2]! - source[at]!
      const h = source[at + 3]! - source[at + 1]!
      if (w <= 0 || h <= 0) return
      addRect(damage, { x: source[at]!, y: source[at + 1]!, width: w, height: h })
    }

    const oldIndex = new Map<string, number>()
    before.keys.forEach((opKey, index) => oldIndex.set(opKey, index))
    const matched = new Uint8Array(before.keys.length)
    // Surviving ops in painting order, as indices into the previous frame.
    const survivors: Array<{ now: number; was: number }> = []
    for (let i = 0; i < now.keys.length; i++) {
      const j = oldIndex.get(now.keys[i]!)
      if (j === undefined) {
        add(now.boxes, i * 4)
        continue
      }
      matched[j] = 1
      survivors.push({ now: i, was: j })
      if (before.sigs[j] !== now.sigs[i]) {
        add(before.boxes, j * 4)
        add(now.boxes, i * 4)
      }
    }
    for (let j = 0; j < matched.length; j++) if (!matched[j]) add(before.boxes, j * 4)

    // Painting order decides the pixels where ops overlap: two ops that swapped places change
    // them where their boxes meet, and nowhere else.
    if (survivors.some((entry, at) => at > 0 && entry.was < survivors[at - 1]!.was)) {
      if (survivors.length > MAX_ORDER_COMPARE) return [bounds]
      for (let a = 0; a < survivors.length; a++) {
        for (let b = a + 1; b < survivors.length; b++) {
          if (survivors[a]!.was < survivors[b]!.was) continue
          meet(damage, now.boxes, survivors[a]!.now, survivors[b]!.now)
          meet(damage, before.boxes, survivors[a]!.was, survivors[b]!.was)
        }
      }
    }

    // A backdrop op repaints whatever it samples: if a damaged pixel lies in what it reads, its
    // own output changes too, and that may be read by the next backdrop op. Run to a fixed point.
    if (damage.length > 0) {
      let grew = true
      const done = new Uint8Array(now.keys.length)
      while (grew) {
        grew = false
        for (let i = 0; i < now.keys.length; i++) {
          if (done[i] || Number.isNaN(now.reads[i * 4]!)) continue
          const read = { x: now.reads[i * 4]!, y: now.reads[i * 4 + 1]!, width: now.reads[i * 4 + 2]! - now.reads[i * 4]!, height: now.reads[i * 4 + 3]! - now.reads[i * 4 + 1]! }
          if (!damage.some((rect) => intersectRect(rect, read))) continue
          done[i] = 1
          grew = true
          add(now.boxes, i * 4)
        }
      }
    }

    const clipped = damage.flatMap((rect) => intersectRect(rect, bounds) ?? [])
    return clipped.length > 0 ? clipped : null
  }

  return {
    diff,
    retain: (keys) => {
      for (const key of previous.keys()) if (!keys.has(key)) previous.delete(key)
    },
    clear: () => previous.clear(),
  }
}
