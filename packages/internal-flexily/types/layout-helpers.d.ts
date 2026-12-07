/**
 * Layout Helper Functions
 *
 * Edge resolution helpers for margins, padding, borders.
 * These are pure functions with no state — safe to extract.
 */
import type { Node } from "./node-zero.js";
import type { Value } from "./types.js";
export { EDGE_LEFT, EDGE_TOP, EDGE_RIGHT, EDGE_BOTTOM } from "./constants.js";
/**
 * Check if flex direction is row-oriented (horizontal main axis).
 */
export declare function isRowDirection(flexDirection: number): boolean;
/**
 * Check if flex direction is reversed.
 */
export declare function isReverseDirection(flexDirection: number): boolean;
/**
 * Resolve logical (START/END) margins/padding to physical values.
 * EDGE_START/EDGE_END always resolve along the inline (horizontal) axis:
 * - LTR: START->left, END->right
 * - RTL: START->right, END->left
 *
 * Physical edges (LEFT/RIGHT/TOP/BOTTOM) are used directly.
 * When both physical and logical are set, logical takes precedence.
 */
export declare function resolveEdgeValue(arr: [Value, Value, Value, Value, Value, Value], physicalIndex: number, // 0=left, 1=top, 2=right, 3=bottom
flexDirection: number, availableSize: number, direction?: number): number;
/**
 * Check if a logical edge margin is set to auto.
 */
export declare function isEdgeAuto(arr: [Value, Value, Value, Value, Value, Value], physicalIndex: number, flexDirection: number, direction?: number): boolean;
/**
 * Resolve logical (START/END) border widths to physical values.
 * Border values are plain numbers (always points), so resolution is simpler
 * than for margin/padding. Uses NaN as the "not set" sentinel for logical slots.
 * When both physical and logical are set, logical takes precedence.
 *
 * EDGE_START/EDGE_END always resolve along the inline (horizontal) axis,
 * regardless of flex direction. Direction (LTR/RTL) determines the mapping:
 * - LTR: START->left, END->right
 * - RTL: START->right, END->left
 */
/**
 * Resolve logical (START/END) position edges to physical values.
 * Returns the resolved Value for a physical position index, considering
 * logical EDGE_START/EDGE_END. Logical takes precedence over physical.
 *
 * EDGE_START/EDGE_END always resolve along the inline (horizontal) axis:
 * - LTR: START->left, END->right
 * - RTL: START->right, END->left
 */
export declare function resolvePositionEdge(arr: [Value, Value, Value, Value, Value, Value], physicalIndex: number, // 0=left, 1=top, 2=right, 3=bottom
direction?: number): Value;
export declare function resolveEdgeBorderValue(arr: [number, number, number, number, number, number], physicalIndex: number, // 0=left, 1=top, 2=right, 3=bottom
_flexDirection: number, direction?: number): number;
/**
 * Record `node.layout` as the node's OWN result of the layout pass that just
 * finished. Call at every site that sets `flex.layoutValid = true`.
 *
 * `node.layout.*` is not a faithful cache by itself: after the node's pass
 * returns, its parent overwrites left/top (and width/height for stretched or
 * flex-sized children). See `restoreOwnLayout`.
 */
export declare function recordOwnLayout(node: Node): void;
/**
 * Fingerprint-hit counterpart of `recordOwnLayout`: put back the node's own
 * result so a reused node is indistinguishable from a freshly laid out one
 * BEFORE its parent applies this pass's overrides. Returns true if `layout`
 * changed (i.e. a stale parent override was undone).
 */
export declare function restoreOwnLayout(node: Node): boolean;
