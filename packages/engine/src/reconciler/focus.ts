/** Focus runtime system. */

import { createSignal, onCleanup } from "solid-js"
import { onInput } from "../loop/input"
import type { InputManager } from "../loop/input"
import type { InputEvent, KeyEvent } from "../input/types"
import { createPressEvent, type TGENode, type PressEvent } from "../ffi/node"
import { useEngineContext } from "../context"

/** @public */
export type FocusEntry = {
  id: string
  onKeyDown?: (event: KeyEvent) => void
  onPress?: (event?: PressEvent) => void
  node?: TGENode
}

/**
 * Tab order is registration order. Removal must be O(1) because clearing N
 * focusables would otherwise cost O(N^2) (indexOf + splice per entry), so a
 * scope keeps removed entries as holes in `slots` and compacts them once, the
 * next time order is read. `byId` keeps id lookups O(1); the list per id only
 * has more than one entry when ids are duplicated, and the earliest slot wins.
 */
type FocusScope = {
  slots: (FocusEntry | null)[]
  slotOf: Map<FocusEntry, number>
  byId: Map<string, FocusEntry[]>
  keyOf: Map<FocusEntry, string>
  holes: number
  previousFocusId: string | null
}

function createScope(previousFocusId: string | null): FocusScope {
  return { slots: [], slotOf: new Map(), byId: new Map(), keyOf: new Map(), holes: 0, previousFocusId }
}

function scopeSize(scope: FocusScope): number {
  return scope.slotOf.size
}

function scopeIndex(scope: FocusScope, id: string, entry: FocusEntry) {
  const list = scope.byId.get(id)
  if (list) list.push(entry)
  else scope.byId.set(id, [entry])
}

function scopeAdd(scope: FocusScope, entry: FocusEntry) {
  scope.slotOf.set(entry, scope.slots.length)
  scope.slots.push(entry)
  scope.keyOf.set(entry, entry.id)
  scopeIndex(scope, entry.id, entry)
}

function scopeUnindex(scope: FocusScope, id: string, entry: FocusEntry) {
  const list = scope.byId.get(id)
  if (!list) return
  if (list.length === 1) {
    scope.byId.delete(id)
    return
  }
  list.splice(list.indexOf(entry), 1)
}

function scopeFind(scope: FocusScope, id: string): FocusEntry | undefined {
  const list = scope.byId.get(id)
  if (!list) return undefined
  if (list.length === 1) return list[0]
  return list.reduce((best, entry) => (scope.slotOf.get(entry)! < scope.slotOf.get(best)! ? entry : best))
}

/**
 * Removes an entry. Returns its position among the entries that preceded the
 * removal, or -1 when absent. The position costs O(N) while holes are pending,
 * so it is only computed when `position` is set (the removed entry held focus).
 */
function scopeRemove(scope: FocusScope, entry: FocusEntry, position: boolean): number {
  const slot = scope.slotOf.get(entry)
  if (slot === undefined) return -1
  const index = !position ? 0 : scope.slots.reduce((count, other, i) => (i < slot && other ? count + 1 : count), 0)
  scope.slotOf.delete(entry)
  scopeUnindex(scope, scope.keyOf.get(entry)!, entry)
  scope.keyOf.delete(entry)
  scope.slots[slot] = null
  scope.holes++
  return index
}

/** Entries in tab order; compacts holes left by removals. */
function scopeEntries(scope: FocusScope): FocusEntry[] {
  if (scope.holes === 0) return scope.slots as FocusEntry[]
  const live = scope.slots.filter((entry): entry is FocusEntry => entry !== null)
  live.forEach((entry, index) => scope.slotOf.set(entry, index))
  scope.slots = live
  scope.holes = 0
  return live
}

function scopeRename(scope: FocusScope, entry: FocusEntry, id: string) {
  scopeUnindex(scope, scope.keyOf.get(entry)!, entry)
  entry.id = id
  scope.keyOf.set(entry, id)
  scopeIndex(scope, id, entry)
}

function scopeClear(scope: FocusScope) {
  scope.slots = []
  scope.slotOf.clear()
  scope.byId.clear()
  scope.keyOf.clear()
  scope.holes = 0
  scope.previousFocusId = null
}

/** @public */
export type FocusHandle = {
  focused: () => boolean
  focus: () => void
  id: string
}

/** @public */
export type FocusManager = {
  readonly focusedId: () => string | null
  setFocusedId: (id: string | null) => void
  clearFocus: () => void
  setFocus: (id: string | null) => void
  pushFocusScope: () => () => void
  getFocusedEntry: () => FocusEntry | undefined
  dispatchFocusInput: (event: InputEvent) => boolean
  useFocus: (opts?: { id?: string; onKeyDown?: (event: KeyEvent) => void; onPress?: () => void }) => FocusHandle
  registerNodeFocusable: (node: TGENode) => () => void
  updateNodeFocusEntry: (node: TGENode) => void
  updateNodeFocusId: (node: TGENode, newFocusId: string) => void
  unregisterNodeFocusable: (node: TGENode) => void
  getNodeFocusId: (node: TGENode) => string | undefined
  resetFocus: () => void
  destroy: () => void
}

/**
 * Factory to create an isolated FocusManager.
 * @public
 */
export function createFocusManager(inputManager?: InputManager): FocusManager {
  const scopes: FocusScope[] = [createScope(null)]
  const [focusedIdSignal, setFocusedIdSignal] = createSignal<string | null>(null)
  let pendingFocusRepair: number | null = null
  let focusRepairQueued = false
  let focusResetGeneration = 0
  let nextId = 0
  const nodeFocusMap = new Map<number, string>()
  let focusInputConnected = false
  let focusInputUnsub: (() => void) | null = null

  function activeScope(): FocusScope { return scopes[scopes.length - 1] }
  function activeRegistry(): FocusEntry[] { return scopeEntries(activeScope()) }

  function ensureFocusInput() {
    if (focusInputConnected) return
    focusInputConnected = true
    if (inputManager) {
      focusInputUnsub = inputManager.onInput(dispatchFocusInput)
    } else {
      focusInputUnsub = onInput(dispatchFocusInput)
    }
  }

  function registerFocusable(entry: FocusEntry): () => void {
    const scope = activeScope()
    scopeAdd(scope, entry)
    if (scopeSize(scope) === 1 && !focusedIdSignal()) setFocusedIdSignal(entry.id)
    return () => {
      const held = focusedIdSignal() === entry.id
      const idx = scopeRemove(scope, entry, held)
      if (idx >= 0 && held) {
        if (scopeSize(activeScope()) > 0) queueFocusRepair(idx)
        else setFocusedIdSignal(null)
      }
    }
  }

  /** Tab-order position of the focused entry in the active scope, or -1. */
  function focusedIndex(): number {
    const current = focusedIdSignal()
    const scope = activeScope()
    const entry = current === null ? undefined : scopeFind(scope, current)
    if (!entry) return -1
    scopeEntries(scope)
    return scope.slotOf.get(entry) ?? -1
  }

  function focusNext() {
    const reg = activeRegistry()
    if (reg.length === 0) return
    const idx = focusedIndex()
    const next = (idx + 1) % reg.length
    setFocusedIdSignal(reg[next].id)
  }

  function focusPrev() {
    const reg = activeRegistry()
    if (reg.length === 0) return
    const idx = focusedIndex()
    const prev = idx <= 0 ? reg.length - 1 : idx - 1
    setFocusedIdSignal(reg[prev].id)
  }

  function repairFocus() {
    const current = focusedIdSignal()
    if (current && scopeFind(activeScope(), current)) {
      pendingFocusRepair = null
      return
    }
    const reg = activeRegistry()
    if (reg.length === 0) {
      setFocusedIdSignal(null)
      pendingFocusRepair = null
      return
    }
    const index = pendingFocusRepair === null ? 0 : Math.min(pendingFocusRepair, reg.length - 1)
    pendingFocusRepair = null
    setFocusedIdSignal(reg[index].id)
  }

  function queueFocusRepair(index: number) {
    pendingFocusRepair = pendingFocusRepair === null ? index : Math.min(pendingFocusRepair, index)
    if (focusRepairQueued) return
    focusRepairQueued = true
    const currentGen = focusResetGeneration
    queueMicrotask(() => {
      if (currentGen !== focusResetGeneration) return
      focusRepairQueued = false
      repairFocus()
    })
  }

  function clearFocus(): void {
    setFocusedIdSignal(null)
  }

  function setFocus(id: string | null) {
    if (id === null) {
      setFocusedIdSignal(null)
      return
    }
    for (const scope of scopes) {
      if (scopeFind(scope, id)) {
        setFocusedIdSignal(id)
        return
      }
    }
  }

  function pushFocusScope(): () => void {
    const scope = createScope(focusedIdSignal())
    scopes.push(scope)
    setFocusedIdSignal(null)
    return () => {
      const idx = scopes.indexOf(scope)
      if (idx > 0) {
        scopes.splice(idx, 1)
        const prevId = scope.previousFocusId
        const targetScope = activeScope()
        if (prevId && scopeFind(targetScope, prevId)) {
          setFocusedIdSignal(prevId)
        } else {
          setFocusedIdSignal(scopeEntries(targetScope)[0]?.id ?? null)
        }
      }
    }
  }

  function getFocusedEntry(): FocusEntry | undefined {
    const current = focusedIdSignal()
    if (!current) return undefined
    const entry = scopeFind(activeScope(), current)
    if (entry) return entry
    for (const scope of scopes) {
      const found = scopeFind(scope, current)
      if (found) return found
    }
    return undefined
  }

  /**
   * Returns true when the event ran a focus entry handler or changed focus
   * (including repair of a removed entry); false when nothing observable
   * happened, so the caller can skip redrawing.
   */
  function dispatchFocusInput(event: InputEvent): boolean {
    if (event.type !== "key") return false
    const before = focusedIdSignal()
    // A second key in the same synchronous burst may arrive before the cleanup
    // microtask; never dispatch it to an entry that was already removed.
    repairFocus()
    if (event.key === "tab") {
      if (event.mods.shift) focusPrev()
      else focusNext()
      return focusedIdSignal() !== before
    }
    if (event.key === "enter" || event.key === " ") {
      const entry = getFocusedEntry()
      if (entry?.onPress) {
        entry.onPress(createPressEvent())
        return true
      }
    }
    const entry = getFocusedEntry()
    if (entry?.onKeyDown) {
      entry.onKeyDown(event)
      return true
    }
    return focusedIdSignal() !== before
  }

  function useFocus(opts: { id?: string; onKeyDown?: (event: KeyEvent) => void; onPress?: () => void } = {}): FocusHandle {
    ensureFocusInput()
    const id = opts.id ?? ("focus-" + (nextId++))
    const unregister = registerFocusable({ id, onKeyDown: opts.onKeyDown, onPress: opts.onPress })
    try { onCleanup(unregister) } catch {}
    return { focused: () => focusedIdSignal() === id, focus: () => setFocusedIdSignal(id), id }
  }

  function registerNodeFocusable(node: TGENode): () => void {
    ensureFocusInput()
    const propsRecord = node.props as Record<string, unknown>
    const id = (node.props.focusId as string | undefined) ?? (propsRecord.id ? String(propsRecord.id) : undefined) ?? ("node-focus-" + node.id)
    nodeFocusMap.set(node.id, id)
    return registerFocusable({
      id,
      onKeyDown: node.props.onKeyDown,
      onPress: node.props.onPress ?? node.props.onClick,
      node,
    })
  }

  function updateNodeFocusEntry(node: TGENode) {
    const focusId = nodeFocusMap.get(node.id)
    if (!focusId) return
    for (const scope of scopes) {
      const entry = scopeFind(scope, focusId)
      if (entry) {
        entry.onKeyDown = node.props.onKeyDown
        entry.onPress = node.props.onPress ?? node.props.onClick
        return
      }
    }
  }

  function updateNodeFocusId(node: TGENode, newFocusId: string) {
    const oldFocusId = nodeFocusMap.get(node.id)
    if (!oldFocusId || oldFocusId === newFocusId) return
    nodeFocusMap.set(node.id, newFocusId)
    for (const scope of scopes) {
      const entry = scopeFind(scope, oldFocusId)
      if (entry) {
        scopeRename(scope, entry, newFocusId)
        break
      }
    }
    if (focusedIdSignal() === oldFocusId) {
      setFocusedIdSignal(newFocusId)
    }
  }

  function unregisterNodeFocusable(node: TGENode) {
    const focusId = nodeFocusMap.get(node.id)
    if (!focusId) return
    nodeFocusMap.delete(node.id)
    for (const scope of scopes) {
      const entry = scopeFind(scope, focusId)
      if (entry) {
        const held = focusedIdSignal() === focusId
        const idx = scopeRemove(scope, entry, held)
        if (held) {
          if (scopeSize(activeScope()) > 0) queueFocusRepair(idx)
          else setFocusedIdSignal(null)
        }
        return
      }
    }
  }

  function getNodeFocusId(node: TGENode): string | undefined {
    return nodeFocusMap.get(node.id)
  }

  function resetFocus() {
    focusResetGeneration++
    scopes.forEach(scopeClear)
    scopes.length = 1
    setFocusedIdSignal(null)
    // Unsubscribe the existing input handler before resetting the flag,
    // otherwise the next ensureFocusInput() adds a SECOND subscriber.
    if (focusInputUnsub) {
      focusInputUnsub()
      focusInputUnsub = null
    }
    focusInputConnected = false
    nextId = 0
    nodeFocusMap.clear()
    pendingFocusRepair = null
    focusRepairQueued = false
  }

  function destroy() {
    resetFocus()
  }

  return {
    focusedId: focusedIdSignal,
    setFocusedId: setFocusedIdSignal,
    clearFocus,
    setFocus,
    pushFocusScope,
    getFocusedEntry,
    dispatchFocusInput,
    useFocus,
    registerNodeFocusable,
    updateNodeFocusEntry,
    updateNodeFocusId,
    unregisterNodeFocusable,
    getNodeFocusId,
    resetFocus,
    destroy,
  }
}

/** Module-level default focus manager for backward compatibility and standalone tests. */
export const defaultFocusManager = createFocusManager()

function resolveFocusManager(node?: TGENode): FocusManager {
  if (node?._engineContext?.focus) return node._engineContext.focus
  return useEngineContext()?.focus ?? defaultFocusManager
}

/** @public */
export function focusedId(): string | null {
  return resolveFocusManager().focusedId()
}

/** @public */
export function setFocusedId(id: string | null): void {
  resolveFocusManager().setFocusedId(id)
}

/** @public Clear active focus. */
export function clearFocus(): void {
  resolveFocusManager().clearFocus()
}

/** @public */
export function setFocus(id: string | null): void {
  resolveFocusManager().setFocus(id)
}

/** @public */
export function pushFocusScope(): () => void {
  return resolveFocusManager().pushFocusScope()
}

/** @public */
export function getFocusedEntry(): FocusEntry | undefined {
  return resolveFocusManager().getFocusedEntry()
}

export function dispatchFocusInput(event: InputEvent): boolean {
  return resolveFocusManager().dispatchFocusInput(event)
}

/** @public */
export function useFocus(opts: { id?: string; onKeyDown?: (event: KeyEvent) => void; onPress?: () => void } = {}): FocusHandle {
  return resolveFocusManager().useFocus(opts)
}

/** @public */
export function registerNodeFocusable(node: TGENode): () => void {
  return resolveFocusManager(node).registerNodeFocusable(node)
}

/** @public */
export function updateNodeFocusEntry(node: TGENode) {
  resolveFocusManager(node).updateNodeFocusEntry(node)
}

/** @public */
export function updateNodeFocusId(node: TGENode, newFocusId: string) {
  resolveFocusManager(node).updateNodeFocusId(node, newFocusId)
}

/** @public */
export function unregisterNodeFocusable(node: TGENode) {
  resolveFocusManager(node).unregisterNodeFocusable(node)
}

/** @public */
export function getNodeFocusId(node: TGENode): string | undefined {
  return resolveFocusManager(node).getNodeFocusId(node)
}

/** @public */
export function resetFocus() {
  resolveFocusManager().resetFocus()
}
