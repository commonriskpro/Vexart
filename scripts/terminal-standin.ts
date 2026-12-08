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

import { createImageHandler, createImageSummary, type ImageConsumerSummary } from "./kitty-image-consumer"
import { createApcScanner, createShmHandler, type ShmConsumerSummary } from "./shm-consumer"

/** The status query the producer sends after each frame and the reply that answers it. */
export const DSR_QUERY = "\x1b[5n"
export const DSR_REPLY = "\x1b[0n"

export interface StandInSummary {
  shm: ShmConsumerSummary
  direct: ImageConsumerSummary
  /** DSR queries answered. */
  markers: number
  /** Everything that went wrong, shm and direct alike. */
  failures: string[]
}

export interface StandInOptions {
  onText?: (text: Uint8Array) => void
  /** Called, in stream order, after everything before a DSR query was processed. */
  onMarker?: () => void
}

export interface TerminalStandIn {
  feed: (chunk: Uint8Array) => void
  /** Flushes held bytes and returns the totals. Call once, at end of stream. */
  finish: () => StandInSummary
}

export function createTerminalStandIn(options: StandInOptions = {}): TerminalStandIn {
  const shm: ShmConsumerSummary = { segments: 0, bytes: 0, otherCommands: 0, failures: [] }
  const direct = createImageSummary()
  let markers = 0
  const handleShm = createShmHandler(shm)
  const images = createImageHandler(direct)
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
      shm.otherCommands++
    },
  })

  return {
    feed: scanner.feed,
    finish() {
      scanner.finish()
      const open = images.unfinished()
      if (open) direct.failures.push(`stream ended inside an image (never got m=0): ${open}`)
      return { shm, direct, markers, failures: [...shm.failures, ...direct.failures] }
    },
  }
}
