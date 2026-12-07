/**
 * Layout Tree Traversal Utilities
 *
 * Iterative tree traversal functions that avoid recursion
 * (prevents stack overflow on deep trees).
 * Uses shared traversalStack from utils.ts for zero-allocation.
 */

import type { Node } from "./node-zero.js"
import { traversalStack } from "./utils.js"

/**
 * Finish a layout pass: clear dirty flags (iterative to avoid stack overflow).
 *
 * Only dirty nodes are visited. The tree maintains the invariant
 * "a dirty node's ancestors are dirty" (Node.markDirty stops at the first dirty
 * ancestor precisely because everything above it is already dirty; new/reset
 * nodes start dirty and insertChild marks the parent chain), so a clean node
 * can never have a dirty descendant and the walk may prune at clean nodes.
 * Cost is proportional to the number of dirty nodes plus the children of dirty
 * containers (their flags are inspected), not to the size of the whole tree.
 *
 * Clearing must reach dirty nodes the layout pass itself never visited
 * (display:none subtrees, absolute children skipped by the fingerprint, ...):
 * a stale dirty flag there would make a later markDirty() stop early and leave
 * clean ancestors above it, which would then serve stale layout.
 *
 * `_hasNewLayout` is set on every visited node; nodes that were recomputed
 * without being dirty (constraint change) are flagged by layoutNode itself.
 */
export function markSubtreeLayoutSeen(node: Node): void {
  traversalStack.length = 0
  traversalStack.push(node)
  while (traversalStack.length > 0) {
    const current = traversalStack.pop() as Node
    if (!current["_isDirty"] && current !== node) continue
    current["_isDirty"] = false
    current["_hasNewLayout"] = true
    // A dirty node whose pass never ran (hidden subtree, skipped child) still
    // holds unconsumed dirty bookkeeping: its per-child records are stale.
    if (current["_selfDirty"] || current["_dirtyKidCount"] > 0 || current["_dirtyOverflow"]) {
      current["_flex"].fpValid = false
      current["_selfDirty"] = false
      current["_dirtyKidCount"] = 0
      current["_dirtyOverflow"] = false
    }
    for (const child of current.children) {
      if (child["_isDirty"]) traversalStack.push(child)
    }
  }
}

/**
 * Count total nodes in tree (iterative to avoid stack overflow).
 */
export function countNodes(node: Node): number {
  let count = 0
  traversalStack.length = 0
  traversalStack.push(node)
  while (traversalStack.length > 0) {
    const current = traversalStack.pop() as Node
    count++
    for (const child of current.children) {
      traversalStack.push(child)
    }
  }
  return count
}
