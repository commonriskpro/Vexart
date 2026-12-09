/**
 * terminal-standin.ts — what the benchmark plays at the other end of the pty.
 *
 * Combines the two transport consumers behind one byte stream, the way a
 * Kitty-protocol terminal handles whatever its application sends:
 *   - `t=s` commands: map, read and unlink the announced shm segment (shm-consumer.ts)
 *   - direct image commands: reassemble chunks, base64-decode, inflate and
 *     validate the size (kitty-image-consumer.ts)
 *   - a DSR status query (`ESC [ 5 n`): `onMarker` fires once every byte sent
 *     before the query has been fully processed. The caller answers it with
 *     `ESC [ 0 n`, which is how the producer learns that the frame was consumed
 *     (a real terminal answers the same query the same way, in order).
 * Bytes outside APC sequences go to `onText` untouched.
 */

import { inflateSync } from "node:zlib"
import { createImageHandler, createImageSummary, type ImageConsumerSummary } from "./kitty-image-consumer"
import { createApcScanner, createShmHandler, type ShmConsumerSummary } from "./shm-consumer"

/** The status query the producer sends after each frame and the reply that answers it. */
export const DSR_QUERY = "\x1b[5n"
export const DSR_REPLY = "\x1b[0n"

/** One image the stand-in keeps, the way a Kitty terminal keeps the root frame of an image. */
export interface StandInImage {
  width: number
  height: number
  /** RGBA, row-major, `width * height * 4` bytes. */
  pixels: Uint8Array
}

export interface StandInSummary {
  shm: ShmConsumerSummary
  direct: ImageConsumerSummary
  /** DSR queries answered. */
  markers: number
  /** `a=f,r=1` root-frame edits applied (needs `trackImages`). */
  patches: number
  /** Pixels covered by those edits. */
  patchPixels: number
  /** Edits refused because `rejectPatches` was set. */
  patchesRefused: number
  /** Everything that went wrong, shm and direct alike. */
  failures: string[]
}

export interface StandInOptions {
  onText?: (text: Uint8Array) => void
  /** Called, in stream order, after everything before a DSR query was processed. */
  onMarker?: () => void
  /**
   * Keep every image's pixels and apply `a=f,r=1` edits to them as the Kitty spec says: the
   * edit replaces the rectangle `x,y,s,v` of the root frame. Lets a test compare what the
   * terminal would show with what the producer rendered. Costs one copy of each image.
   */
  trackImages?: boolean
  /** Where graphics replies go (the terminal's input). Needed for `answerProbes` and `rejectPatches`. */
  reply?: (text: string) => void
  /**
   * Reply as a terminal does: `OK` to a command that asked for it (`q=0`), an error to one that
   * failed (unless `q=2`). A terminal that does not support frame edits stays silent instead
   * (`supportsEdits: false`).
   */
  answerProbes?: boolean
  /** Terminal without `a=f` edit support: edits are never applied and never answered. */
  supportsEdits?: boolean
  /** Answer every `a=f,r=1` edit of a non-scratch image with an error and do not apply it. */
  rejectPatches?: boolean
}

export interface TerminalStandIn {
  /** The tracked images by id (empty without `trackImages`). */
  images: ReadonlyMap<number, StandInImage>
  /** The id of the image most recently transmitted or edited, or null. */
  lastImageId: () => number | null
  /** `a=f,r=1` edits applied so far (needs `trackImages`). */
  patchCount: () => number
  feed: (chunk: Uint8Array) => void
  /** Flushes held bytes and returns the totals. Call once, at end of stream. */
  finish: () => StandInSummary
}

export function createTerminalStandIn(options: StandInOptions = {}): TerminalStandIn {
  const shm: ShmConsumerSummary = { segments: 0, bytes: 0, otherCommands: 0, failures: [] }
  const direct = createImageSummary()
  let markers = 0
  const model = new Map<number, StandInImage>()
  let touched: number | null = null
  let patches = 0
  let patchPixels = 0
  let patchesRefused = 0
  const modelFailures: string[] = []
  const keyOf = (control: string, name: string) => new RegExp(`(?:^|,)${name}=([^,]*)`).exec(control)?.[1]
  const answer = (control: string, ok: boolean, message: string) => {
    if (!options.answerProbes || !options.reply) return
    const quiet = keyOf(control, "q")
    if (quiet === "2" || (ok && quiet === "1")) return
    const id = keyOf(control, "i")
    if (id === undefined) return
    options.reply(`\x1b_Gi=${id}${ok ? "" : ",r=1"};${ok ? "OK" : message}\x1b\\`)
  }
  const apply = (control: string, data: Uint8Array, alreadyInflated: boolean) => {
    const action = keyOf(control, "a") ?? "t"
    const id = Number(keyOf(control, "i"))
    if (!options.trackImages) {
      // Replies only (a benchmark that must answer the partial-emission probe but keeps no pixels).
      if (action === "f" && keyOf(control, "r") === "1" && options.supportsEdits !== false) answer(control, true, "")
      return
    }
    const pixels = keyOf(control, "o") === "z" && !alreadyInflated ? inflateSync(data) : data
    const width = Number(keyOf(control, "s"))
    const height = Number(keyOf(control, "v"))
    if (action === "f") {
      const frame = keyOf(control, "r")
      if (frame !== "1") return // animation frames other than edits of the root frame are not modelled
      if (options.supportsEdits === false) return
      const image = model.get(id)
      const x = Number(keyOf(control, "x") ?? 0)
      const y = Number(keyOf(control, "y") ?? 0)
      if (options.rejectPatches && image && image.width > 1) {
        patchesRefused++
        answer(control, false, "EINVAL:refused by the stand-in")
        return
      }
      if (!image) return void modelFailures.push(`edit of unknown image ${id}: ${control}`)
      if (keyOf(control, "X") !== "1") return void modelFailures.push(`edit without X=1 (would blend): ${control}`)
      if (x + width > image.width || y + height > image.height) return void modelFailures.push(`edit outside the image: ${control} on ${image.width}x${image.height}`)
      for (let row = 0; row < height; row++) {
        image.pixels.set(pixels.subarray(row * width * 4, (row + 1) * width * 4), ((y + row) * image.width + x) * 4)
      }
      patches++
      patchPixels += width * height
      touched = id
      answer(control, true, "")
      return
    }
    if (action === "t" || action === "T") {
      model.set(id, { width, height, pixels: Uint8Array.from(pixels) })
      touched = id
      answer(control, true, "")
    }
  }
  const handleShm = createShmHandler(shm, { onSegment: (control, bytes) => apply(control, bytes, false) })
  const images = createImageHandler(direct, { onImage: (control, pixels) => apply(control, pixels, true) })
  const query = Buffer.from(DSR_QUERY, "latin1")
  // The last bytes of the previous text piece: the query may be split across reads.
  let tail: Buffer = Buffer.alloc(0)

  const text = (bytes: Uint8Array) => {
    options.onText?.(bytes)
    const joined = Buffer.concat([tail, bytes])
    for (let at = joined.indexOf(query); at >= 0; at = joined.indexOf(query, at + query.length)) {
      markers++
      options.onMarker?.()
    }
    tail = Buffer.from(joined.subarray(Math.max(0, joined.length - (query.length - 1))))
  }

  const scanner = createApcScanner({
    onText: text,
    onCommand: (control, payload) => {
      if (handleShm(control, payload)) return
      if (images.handle(control, payload)) return
      if (options.trackImages && keyOf(control, "a") === "d") model.delete(Number(keyOf(control, "i")))
      shm.otherCommands++
    },
  })

  return {
    images: model,
    lastImageId: () => touched,
    patchCount: () => patches,
    feed: scanner.feed,
    finish() {
      scanner.finish()
      const open = images.unfinished()
      if (open) direct.failures.push(`stream ended inside an image (never got m=0): ${open}`)
      return { shm, direct, markers, patches, patchPixels, patchesRefused, failures: [...shm.failures, ...direct.failures, ...modelFailures] }
    },
  }
}
