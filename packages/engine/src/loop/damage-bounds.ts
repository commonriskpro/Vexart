/**
 * damage-bounds.ts — How far a node's paint reaches beyond its layout rectangle.
 *
 * One definition shared by everything that needs "the pixels this node can touch": the capture
 * expansion of isolated subtrees (`expandCommandBoundsForEffects`) and the damage of a visual
 * change (`nodeEffectBounds`). A shadow, glow or self-filter paints outside the layout rect by
 * an amount that depends on the effect, so damage must grow by the same amount or pixels of the
 * effect stay stale.
 */

import type { DamageRect } from "../ffi/damage"
import type { TGENode, TGEProps } from "../ffi/node-types"
import { resolveProps } from "../ffi/node-types"
import { multiply, transformPoint, translate } from "../ffi/matrix"
import { partialEmitRequested } from "../ffi/partial-emit"

/** Pixels an effect reaches past each edge of the layout rectangle. */
export type EffectPadding = { left: number; top: number; right: number; bottom: number }

type ShadowLike = { x?: number; y?: number; offsetX?: number; offsetY?: number; blur?: number }

/** Shadows, glow and self-filter blur of one resolved property set (a shadow also moves by its offset). */
export function effectPadding(props: Pick<TGEProps, "shadow" | "glow" | "filter">): EffectPadding {
  let left = 0
  let top = 0
  let right = 0
  let bottom = 0
  if (props.shadow) {
    const shadows = Array.isArray(props.shadow) ? props.shadow : [props.shadow]
    for (const shadow of shadows as Array<ShadowLike | null | undefined>) {
      if (!shadow || typeof shadow !== "object") continue
      const sx = typeof shadow.x === "number" ? shadow.x : (typeof shadow.offsetX === "number" ? shadow.offsetX : 0)
      const sy = typeof shadow.y === "number" ? shadow.y : (typeof shadow.offsetY === "number" ? shadow.offsetY : 0)
      const pad = Math.ceil(Math.max(0, typeof shadow.blur === "number" ? shadow.blur : 0)) * 2
      left = Math.max(left, pad - sx)
      top = Math.max(top, pad - sy)
      right = Math.max(right, pad + sx)
      bottom = Math.max(bottom, pad + sy)
    }
  }
  if (props.glow && typeof props.glow === "object") {
    const pad = Math.ceil(((props.glow as { radius?: number }).radius ?? 0) * 2)
    left = Math.max(left, pad)
    top = Math.max(top, pad)
    right = Math.max(right, pad)
    bottom = Math.max(bottom, pad)
  }
  return { left, top, right, bottom }
}

/** The same, plus the self-filter blur (the GPU packer pads a filtered element's capture by twice its blur). */
function paintPadding(props: Pick<TGEProps, "shadow" | "glow" | "filter">): EffectPadding {
  const padding = effectPadding(props)
  const blur = props.filter?.blur
  if (typeof blur !== "number" || blur <= 0) return padding
  const pad = blur * 2
  return {
    left: Math.max(padding.left, pad),
    top: Math.max(padding.top, pad),
    right: Math.max(padding.right, pad),
    bottom: Math.max(padding.bottom, pad),
  }
}

const styleVariants = (props: TGEProps) => [props.hoverStyle, props.activeStyle, props.focusStyle]

/**
 * The pixels a visual change of `node` can touch: its layout rectangle grown by the effects of
 * its current resolved style and of every interactive variant (hover, active, focus), since a
 * state change paints one and erases the other. Grown outward to whole pixels. A node whose
 * opacity, filter or transform isolates its subtree also covers the effect bounds of its
 * descendants, which are repainted with it.
 */
export function nodeEffectBounds(node: TGENode): DamageRect {
  const base = node.props
  const resolved = resolveProps(node)
  let padding = paintPadding(resolved)
  for (const variant of [base, ...styleVariants(base)]) {
    if (!variant) continue
    const next = paintPadding(variant as TGEProps)
    padding = {
      left: Math.max(padding.left, next.left),
      top: Math.max(padding.top, next.top),
      right: Math.max(padding.right, next.right),
      bottom: Math.max(padding.bottom, next.bottom),
    }
  }
  const layout = node.layout
  let left = layout.x - padding.left
  let top = layout.y - padding.top
  let right = layout.x + layout.width + padding.right
  let bottom = layout.y + layout.height + padding.bottom
  const isolates = node.kind !== "text" && node.children.length > 0
    && (resolved.opacity !== undefined || resolved.filter !== undefined || resolved.transform !== undefined)
  if (isolates) {
    for (const child of node.children) {
      const inner = nodeEffectBounds(child)
      left = Math.min(left, inner.x)
      top = Math.min(top, inner.y)
      right = Math.max(right, inner.x + inner.width)
      bottom = Math.max(bottom, inner.y + inner.height)
    }
  }
  const x = Math.floor(left)
  const y = Math.floor(top)
  return { x, y, width: Math.ceil(right) - x, height: Math.ceil(bottom) - y }
}

/**
 * The damage rectangle of a visual change of `node`. The default path keeps its historical
 * rectangle (`legacyPad` pixels around the layout box, 0 for none) so that what it repaints, and
 * therefore every pixel it emits, does not depend on this module; only while partial emission is
 * requested, where the final frame is patched from what changed, is the effect-expanded
 * `nodeEffectBounds` used.
 */
export function visualDamageRect(node: TGENode, legacyPad: number): DamageRect {
  if (partialEmitRequested()) return nodeEffectBounds(node)
  const layout = node.layout
  return { x: layout.x - legacyPad, y: layout.y - legacyPad, width: layout.width + legacyPad * 2, height: layout.height + legacyPad * 2 }
}

/**
 * Where `rect`, drawn for `node`, lands on screen once the transforms of the node and its
 * ancestors are applied: the bounding box of the transformed corners, or null when nothing in the
 * chain is transformed. Same convention as `computeSubtreeTransformQuad` (a node's matrix is
 * relative to its own top-left corner).
 */
export function transformedBox(node: TGENode | undefined, rect: DamageRect): DamageRect | null {
  const chain: TGENode[] = []
  for (let current = node; current; current = current.parent ?? undefined) {
    if (current._transforms?.local) chain.push(current)
  }
  if (chain.length === 0) return null
  let x0 = Infinity
  let y0 = Infinity
  let x1 = -Infinity
  let y1 = -Infinity
  for (const [cx, cy] of [[rect.x, rect.y], [rect.x + rect.width, rect.y], [rect.x, rect.y + rect.height], [rect.x + rect.width, rect.y + rect.height]] as const) {
    let point = { x: cx, y: cy }
    for (const target of chain) {
      const absolute = multiply(multiply(translate(target.layout.x, target.layout.y), target._transforms!.local!), translate(-target.layout.x, -target.layout.y))
      point = transformPoint(absolute, point.x, point.y)
    }
    x0 = Math.min(x0, point.x)
    y0 = Math.min(y0, point.y)
    x1 = Math.max(x1, point.x)
    y1 = Math.max(y1, point.y)
  }
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
}

/** Hash of the transform matrices of `node` and its ancestors (0 when none): descendants of a transformed node do not carry the matrix in their own draw ops. */
export function transformSignature(node: TGENode | undefined): number {
  let hash = 0
  for (let current = node; current; current = current.parent ?? undefined) {
    const local = current._transforms?.local
    if (!local) continue
    hash = Math.imul(hash ^ 0x9e3779b1, 0x01000193) | 0
    for (let i = 0; i < local.length; i++) hash = Math.imul(hash ^ Math.round(local[i]! * 4096), 0x01000193) | 0
    hash = Math.imul(hash ^ Math.round(current.layout.x * 64), 0x01000193) | 0
    hash = Math.imul(hash ^ Math.round(current.layout.y * 64), 0x01000193) | 0
  }
  return hash
}
