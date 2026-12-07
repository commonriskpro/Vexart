import { describe, expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createFocusManager } from "./focus"
import { NO_MODS } from "../input/types"
import type { InputEvent } from "../input/types"

function tab(shift: boolean): InputEvent {
  return { type: "key", key: "tab", mods: { ...NO_MODS, shift } } as InputEvent
}

function rng(seed: number) {
  let state = seed
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0
    return state / 4294967296
  }
}

/** Reference model: a plain ordered array with the original linear semantics. */
function model() {
  const order: string[] = []
  let focused: string | null = null
  let repair: number | null = null
  return {
    add(id: string) {
      order.push(id)
      if (order.length === 1 && !focused) focused = id
    },
    remove(id: string) {
      const idx = order.indexOf(id)
      order.splice(idx, 1)
      if (focused === id) {
        if (order.length > 0) repair = repair === null ? idx : Math.min(repair, idx)
        else focused = null
      }
    },
    flush() {
      if (focused && order.includes(focused)) return void (repair = null)
      if (order.length === 0) {
        focused = null
        repair = null
        return
      }
      focused = order[repair === null ? 0 : Math.min(repair, order.length - 1)]
      repair = null
    },
    tab(shift: boolean) {
      this.flush()
      if (order.length === 0) return
      const idx = order.indexOf(focused as string)
      focused = shift ? order[idx <= 0 ? order.length - 1 : idx - 1] : order[(idx + 1) % order.length]
    },
    get focused() {
      return focused
    },
  }
}

describe("focus registry", () => {
  test("random register / unregister / tab matches linear reference", async () => {
    for (const seed of [1, 2, 3, 4, 5, 6, 7, 8]) {
      const next = rng(seed)
      const manager = createFocusManager()
      const ref = model()
      const live = new Map<string, () => void>()
      let counter = 0
      for (let step = 0; step < 400; step++) {
        const roll = next()
        if (roll < 0.4 || live.size === 0) {
          const id = "e" + counter++
          createRoot((dispose) => {
            manager.useFocus({ id })
            live.set(id, dispose)
          })
          ref.add(id)
        } else if (roll < 0.75) {
          const ids = [...live.keys()]
          const id = ids[Math.floor(next() * ids.length)]
          live.get(id)!()
          live.delete(id)
          ref.remove(id)
        } else if (roll < 0.9) {
          const shift = next() < 0.5
          manager.dispatchFocusInput(tab(shift))
          ref.tab(shift)
        } else {
          await Promise.resolve()
          ref.flush()
        }
        if (step % 25 === 0) {
          await Promise.resolve()
          ref.flush()
          expect(manager.focusedId()).toBe(ref.focused)
        }
      }
      await Promise.resolve()
      ref.flush()
      expect(manager.focusedId()).toBe(ref.focused)
      live.forEach((dispose) => dispose())
      manager.destroy()
    }
  })

  test("clearing many entries front to back leaves the registry empty and refocuses a new entry", async () => {
    const manager = createFocusManager()
    const disposers: (() => void)[] = []
    for (let i = 0; i < 2000; i++) createRoot((dispose) => { manager.useFocus({ id: "n" + i }); disposers.push(dispose) })
    expect(manager.focusedId()).toBe("n0")
    disposers.forEach((dispose) => dispose())
    await Promise.resolve()
    expect(manager.focusedId()).toBeNull()
    createRoot(() => manager.useFocus({ id: "fresh" }))
    expect(manager.focusedId()).toBe("fresh")
    manager.destroy()
  })
})
