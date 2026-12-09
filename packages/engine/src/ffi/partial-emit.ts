/**
 * partial-emit.ts — dirty-region emission (Kitty `a=f` patches), ON by default.
 *
 * The native context reads `VEXART_PARTIAL_EMIT` when it is created: unset (or `1`, `true`,
 * `on`) turns the mode on behind the terminal capability probe, `0`, `false` or `off` opt out
 * (whole frames, byte for byte what the engine always sent), `force` skips the probe. The same
 * rule is applied here (`partialEmitMode`), and by the Rust frontend. The mode is also
 * switched with `setPartialEmit`. It is never used inside tmux, where frames go out through the
 * placeholder path. See docs/packages/native-wgpu-boundary.md.
 *
 * LIMITATION: the capability probe is NOT an end-to-end check. It edits a scratch image that
 * is never displayed, so a terminal may answer OK and still not repaint a displayed image
 * after an in-place edit, leaving a frozen or stale screen with the mode "armed". Only a
 * person looking at the screen can tell: run scripts/partial-visual-check.tsx in the terminal;
 * `VEXART_PARTIAL_EMIT=0` is the way out on a terminal where it misbehaves.
 *
 * This module holds the TypeScript half: the pure damage computation (what part of the final
 * frame changed between two compositions) and thin wrappers over the native entry points.
 * The native half owns the retained final target, the scissored recomposition, the regional
 * readback and the patch emission.
 */

import { ptr } from "bun:ffi"
import type { DamageRect, TransformQuad } from "./damage"
import { inTmux } from "../terminal/tmux"
import { openVexartLibrary } from "./vexart-bridge"

/** What the compositor remembers about one layer of the previous composition. */
export type ComposedLayer = {
  key: string
  handle: bigint
  z: number
  x: number
  y: number
  width: number
  height: number
  opacity: number
  /** Serialized subtree transform, "" when none. */
  transform: string
  /** Screen-space bounding box of where the layer lands (the quad's box when transformed). */
  box: DamageRect
}

/** A layer of the composition about to happen. `dirty`: undefined = unknown (whole layer), null = unchanged. */
export type ComposingLayer = Omit<ComposedLayer, "box" | "transform"> & {
  subtreeTransform: TransformQuad | null
  dirty?: DamageRect | readonly DamageRect[] | null
}

export function quadBox(layer: { x: number; y: number; width: number; height: number }, quad: TransformQuad | null): DamageRect {
  if (!quad) return { x: layer.x, y: layer.y, width: layer.width, height: layer.height }
  const xs = [quad.p0.x, quad.p1.x, quad.p2.x, quad.p3.x]
  const ys = [quad.p0.y, quad.p1.y, quad.p2.y, quad.p3.y]
  const x = Math.min(...xs)
  const y = Math.min(...ys)
  return { x, y, width: Math.max(...xs) - x, height: Math.max(...ys) - y }
}

export function quadKey(quad: TransformQuad | null): string {
  if (!quad) return ""
  return `${quad.p0.x},${quad.p0.y},${quad.p1.x},${quad.p1.y},${quad.p2.x},${quad.p2.y},${quad.p3.x},${quad.p3.y}`
}

export function toComposed(layer: ComposingLayer): ComposedLayer {
  return {
    key: layer.key,
    handle: layer.handle,
    z: layer.z,
    x: layer.x,
    y: layer.y,
    width: layer.width,
    height: layer.height,
    opacity: layer.opacity,
    transform: quadKey(layer.subtreeTransform),
    box: quadBox(layer, layer.subtreeTransform),
  }
}

const intersect = (a: { x: number; y: number; width: number; height: number; box?: DamageRect; subtreeTransform?: TransformQuad | null }, b: typeof a): DamageRect | null => {
  const boxA = a.box ?? quadBox(a, a.subtreeTransform ?? null)
  const boxB = b.box ?? quadBox(b, b.subtreeTransform ?? null)
  const x = Math.max(boxA.x, boxB.x)
  const y = Math.max(boxA.y, boxB.y)
  const right = Math.min(boxA.x + boxA.width, boxB.x + boxB.width)
  const bottom = Math.min(boxA.y + boxA.height, boxB.y + boxB.height)
  return right > x && bottom > y ? { x, y, width: right - x, height: bottom - y } : null
}

const sameComposition = (a: ComposedLayer, b: ComposedLayer) =>
  a.handle === b.handle && a.x === b.x && a.y === b.y && a.width === b.width
  && a.height === b.height && a.opacity === b.opacity && a.transform === b.transform

/** Pixels around every damaged box: anti-aliased quad edges and bilinear sampling bleed outward. */
const PAD = 1

function snap(rect: DamageRect, viewportWidth: number, viewportHeight: number): DamageRect | null {
  const x = Math.max(0, Math.floor(rect.x) - PAD)
  const y = Math.max(0, Math.floor(rect.y) - PAD)
  const right = Math.min(viewportWidth, Math.ceil(rect.x + rect.width) + PAD)
  const bottom = Math.min(viewportHeight, Math.ceil(rect.y + rect.height) + PAD)
  if (right <= x || bottom <= y) return null
  return { x, y, width: right - x, height: bottom - y }
}

/**
 * What changed in the final frame between the previous composition and this one, as pixel
 * rectangles clipped to the viewport (not merged: the native side merges under its policy).
 * `null` means "unknown": recompose and send the whole frame. `[]` means nothing changed.
 *
 * A layer contributes its box (before and after) when it appeared, vanished, moved, resized,
 * changed opacity, transform or backing texture (a changed z only matters through the order, below), and its repainted region when only its
 * content changed. Any change of the relative order of surviving layers is unknown damage,
 * since overlap order decides the pixels everywhere two layers meet.
 */
export function computeFinalDamage(
  previous: readonly ComposedLayer[] | null,
  current: readonly ComposingLayer[],
  viewportWidth: number,
  viewportHeight: number,
): DamageRect[] | null {
  if (!previous) return null
  const before = new Map(previous.map((layer) => [layer.key, layer]))
  const after = new Set(current.map((layer) => layer.key))
  const rects: DamageRect[] = []
  const push = (rect: DamageRect) => {
    const snapped = snap(rect, viewportWidth, viewportHeight)
    if (snapped) rects.push(snapped)
  }
  const survivors = previous.filter((layer) => after.has(layer.key))
  const order = current.filter((layer) => before.has(layer.key)).map((layer) => layer.key)
  // A changed stacking order changes the pixels only where the two layers overlap.
  const rank = new Map(order.map((key, index) => [key, index]))
  for (let i = 0; i < survivors.length; i++) {
    for (let j = i + 1; j < survivors.length; j++) {
      const a = survivors[i]!
      const b = survivors[j]!
      if ((rank.get(a.key) ?? 0) < (rank.get(b.key) ?? 0)) continue
      const now = intersect(current.find((layer) => layer.key === a.key)!, current.find((layer) => layer.key === b.key)!)
      const old = intersect(a, b)
      if (now) push(now)
      if (old) push(old)
    }
  }
  for (const layer of previous) if (!after.has(layer.key)) push(layer.box)
  for (const layer of current) {
    const composed = toComposed(layer)
    const old = before.get(layer.key)
    if (!old) {
      push(composed.box)
      continue
    }
    if (!sameComposition(old, composed)) {
      push(old.box)
      push(composed.box)
      continue
    }
    if (layer.dirty === null) continue
    // A transformed layer's content maps through the quad: take its whole box.
    if (layer.dirty === undefined || composed.transform !== "") push(composed.box)
    else if (Array.isArray(layer.dirty)) layer.dirty.forEach(push)
    else push(layer.dirty as DamageRect)
  }
  return rects
}

// ── Native wrappers ────────────────────────────────────────────────────────

/** What the last `setPartialEmit` asked for; `null` until one was made (the environment decides). */
let explicit: boolean | null = null

/**
 * The mode `VEXART_PARTIAL_EMIT` selects, the rule `PartialEmit::from_env` applies natively:
 * `0`, `false`, `off` opt out; `force` skips the probe; anything else, unset and empty
 * included, is on behind the probe. Case and surrounding whitespace do not matter.
 */
export function partialEmitMode(value: string | undefined): "off" | "probe" | "force" {
  const normalized = value?.trim().toLowerCase()
  if (normalized === "0" || normalized === "false" || normalized === "off") return "off"
  return normalized === "force" ? "force" : "probe"
}

/**
 * Whether the mode is wanted: a `setPartialEmit` call decides, else the environment (read
 * natively when the context is created), and never inside tmux. Cheap enough for
 * per-input-chunk checks.
 */
export function partialEmitRequested(): boolean {
  if (explicit !== null) return explicit
  return partialEmitMode(process.env.VEXART_PARTIAL_EMIT) !== "off" && !inTmux()
}

export type PartialEmitStatus = "off" | "unprobed" | "probing" | "armed" | "rejected"

const STATUS_NAMES: PartialEmitStatus[] = ["off", "unprobed", "probing", "armed", "rejected"]

export function partialEmitStatus(context: bigint): PartialEmitStatus {
  const { symbols } = openVexartLibrary()
  if (typeof symbols.vexart_kitty_partial_status !== "function") return "off"
  const status = symbols.vexart_kitty_partial_status(context) as number
  return STATUS_NAMES[status] ?? "off"
}

/** Turn partial emission on or off for a native context (overrides the environment). */
export function setPartialEmit(
  context: bigint,
  options: { enabled: boolean; probe?: boolean; maxRects?: number; maxAreaPercent?: number },
): boolean {
  const { symbols } = openVexartLibrary()
  if (typeof symbols.vexart_kitty_set_partial_emit !== "function") return false
  const flags = (options.enabled ? 1 : 0) | (options.probe === false ? 2 : 0)
  const rc = symbols.vexart_kitty_set_partial_emit(context, flags, options.maxRects ?? 0, options.maxAreaPercent ?? 0) as number
  if (rc === 0) explicit = options.enabled
  return rc === 0
}

/** Hand terminal input to the native mode (probe answers, patch error replies). Observes only. */
export function observePartialEmitInput(context: bigint, data: Uint8Array): void {
  if (data.length === 0) return
  const { symbols } = openVexartLibrary()
  if (typeof symbols.vexart_kitty_partial_observe_input !== "function") return
  symbols.vexart_kitty_partial_observe_input(context, ptr(data), data.length)
}

/**
 * Recompose the final target from the packed layer batch, redoing only `damage` when the
 * native mode allows it. Returns 0 full, 1 damaged, 2 unchanged, or -1 on failure.
 */
export function vexartCompositeRecompose(
  context: bigint,
  target: bigint,
  items: Uint8Array,
  count: number,
  damage: readonly DamageRect[] | null,
): number {
  const { symbols } = openVexartLibrary()
  if (typeof symbols.vexart_composite_recompose !== "function") return -1
  const kind = new Uint32Array(1)
  let rc: number
  if (damage === null) {
    rc = symbols.vexart_composite_recompose(context, target, ptr(items), count, null, 0xffffffff, ptr(kind)) as number
  } else {
    const words = new Uint32Array(Math.max(4, damage.length * 4))
    damage.forEach((rect, index) => {
      words[index * 4] = rect.x
      words[index * 4 + 1] = rect.y
      words[index * 4 + 2] = rect.width
      words[index * 4 + 3] = rect.height
    })
    rc = symbols.vexart_composite_recompose(context, target, ptr(items), count, ptr(words), damage.length, ptr(kind)) as number
  }
  return rc === 0 ? kind[0]! : -1
}
