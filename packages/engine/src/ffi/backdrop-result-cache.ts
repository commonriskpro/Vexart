/**
 * backdrop-result-cache.ts — cross-frame cache of finished backdrop sprites.
 *
 * A backdrop sprite (region copy -> blur/filter -> mask) is a pure function of
 * the pixels behind the panel. `target-journal.ts` proves those pixels
 * unchanged with an exact digest of the target's paint history, so a repaint
 * whose key matches can reuse the sprite and skip the copy and the blur
 * passes. The pixels drawn are the same image the miss path would build.
 *
 * Ownership: every record owns one raw native image handle (output of the
 * filter/mask FFI, never a GpuRasterImage). `release` is the only place that
 * frees it, and it runs on eviction, target destruction and `clear`.
 * Eviction is LRU under a byte budget and only runs through `trim()`, which
 * the owner calls when no paint is in progress (a handle may still be queued
 * for a deferred draw while a paint is running, and paints can nest).
 */

import type { IntBounds } from "./gpu-helpers"
import type { VexartImageHandle } from "./gpu-composite-ops"

export type BackdropResultRecord = {
  key: string
  /** Layer target whose pixels the sprite was built from. */
  target: bigint
  /** Frame generation of the most recent use. */
  frameId: number
  bounds: IntBounds
  handle: VexartImageHandle
  width: number
  height: number
  /** True when the per-corner mask is already applied to `handle`. */
  masked: boolean
  bytes: number
}

export type BackdropCacheCounters = {
  /** Cacheable lookups that reused a sprite. */
  hits: number
  /** Cacheable lookups that built (and stored) a sprite. */
  misses: number
  /** Backdrop ops that bypassed the cache: journal invalid or below the cost gate. */
  bypassed: number
  evictions: number
}

export const backdropCacheCounters: BackdropCacheCounters = { hits: 0, misses: 0, bypassed: 0, evictions: 0 }

export function resetBackdropCacheCounters(): void {
  backdropCacheCounters.hits = 0
  backdropCacheCounters.misses = 0
  backdropCacheCounters.bypassed = 0
  backdropCacheCounters.evictions = 0
}

/** Records and bytes currently owned by every cache instance (leak check for tests). */
export const backdropCacheLive = { records: 0, bytes: 0 }

let enabled = true

/** Test seam: disable the cache so the miss path can be compared byte for byte. */
export function setBackdropCacheEnabledForTesting(value: boolean): void {
  enabled = value
}

export function isBackdropCacheEnabled(): boolean {
  return enabled
}

/** Default byte budget of the cache. */
export const BACKDROP_CACHE_BUDGET_BYTES = 64 * 1024 * 1024

/**
 * Cost gate. A backdrop op is only journaled and cached when
 * `area * max(blur, 1)` reaches this value; below it the blur costs less than
 * the digest bookkeeping (see docs/perf-audit-2026-12.md). It changes which
 * path runs, never the pixels either path produces.
 */
export const BACKDROP_CACHE_MIN_WORK = 1_500_000

let minWork = BACKDROP_CACHE_MIN_WORK

/** Test seam: lower the gate so small scenes exercise the cache. */
export function setBackdropCacheMinWorkForTesting(value: number): void {
  minWork = value
}

/** True when the op's region and radius are large enough to cache. */
export function backdropWorthCaching(width: number, height: number, blur: number | null | undefined): boolean {
  return backdropCacheWork(width, height, blur) >= minWork
}

export function backdropCacheWork(width: number, height: number, blur: number | null | undefined): number {
  return Math.max(0, width) * Math.max(0, height) * Math.max(1, blur ?? 0)
}

const MAX_SEEN_KEYS = 256

export type BackdropResultCache = {
  get(key: string, frameId: number): BackdropResultRecord | undefined
  /**
   * Admission control: true when `key` was already seen by an earlier miss.
   * A sprite is only retained on its second sighting, so a backdrop that
   * changes every frame never holds a texture beyond the paint that made it
   * (the same allocation pattern as an uncached paint).
   */
  admit(key: string): boolean
  /** Stores a record; the cache now owns `record.handle`. */
  set(record: BackdropResultRecord): void
  /** Evicts least recently used records until the byte budget holds. */
  trim(): void
  /** Frees every record built from `target`. */
  purgeTarget(target: bigint): void
  clear(): void
  readonly size: number
  readonly bytes: number
}

export function createBackdropResultCache(options: {
  budgetBytes?: number
  release: (handle: VexartImageHandle) => void
}): BackdropResultCache {
  const budget = options.budgetBytes ?? BACKDROP_CACHE_BUDGET_BYTES
  // Map order is recency order: oldest first.
  const records = new Map<string, BackdropResultRecord>()
  let total = 0
  // Digests seen once. Small strings, insertion-ordered, bounded.
  const seen = new Set<string>()

  const drop = (record: BackdropResultRecord) => {
    records.delete(record.key)
    total -= record.bytes
    backdropCacheLive.records -= 1
    backdropCacheLive.bytes -= record.bytes
    options.release(record.handle)
  }

  const trim = () => {
    if (total <= budget) return
    for (const record of [...records.values()]) {
      if (total <= budget) return
      drop(record)
      backdropCacheCounters.evictions += 1
    }
  }

  return {
    admit(key) {
      if (seen.delete(key)) return true
      seen.add(key)
      if (seen.size > MAX_SEEN_KEYS) seen.delete(seen.values().next().value as string)
      return false
    },
    get(key, frameId) {
      const record = records.get(key)
      if (!record) return undefined
      records.delete(key)
      records.set(key, record)
      record.frameId = frameId
      return record
    },
    set(record) {
      const existing = records.get(record.key)
      if (existing && existing.handle !== record.handle) drop(existing)
      else if (existing) {
        // Same handle re-stored: it is the same owned record, not a second one.
        records.delete(record.key)
        total -= existing.bytes
        backdropCacheLive.records -= 1
        backdropCacheLive.bytes -= existing.bytes
      }
      records.set(record.key, record)
      total += record.bytes
      backdropCacheLive.records += 1
      backdropCacheLive.bytes += record.bytes
    },
    trim,
    purgeTarget(target) {
      for (const record of [...records.values()]) {
        if (record.target === target) drop(record)
      }
    },
    clear() {
      for (const record of [...records.values()]) drop(record)
      seen.clear()
    },
    get size() { return records.size },
    get bytes() { return total },
  }
}
