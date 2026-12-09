/**
 * kitty-image-consumer.ts — terminal stand-in for the Kitty `t=d` (direct,
 * escape-stream) transport.
 *
 * Over `direct` the pixels travel inside the escape stream: every frame is a
 * zlib stream (banded by the native encoder), base64-encoded and cut into
 * chunks (`m=1` ... `m=0`). A terminal has to read all of it from the pty,
 * reassemble the chunks, base64-decode and inflate before it can upload the
 * image. That work is the cost `direct` pays and `shm` does not, so a benchmark
 * that sends the stream to /dev/null does not measure it.
 *
 * This handler does the same for every image command it is given and then
 * discards the pixels, validating that each image has exactly the number of
 * bytes `s` x `v` x 4 announces. It is a stand-in (Bun's zlib and base64, one
 * thread), not a terminal: absolute numbers differ from a real terminal's.
 */

import { inflateSync } from "node:zlib"

export interface ImageConsumerSummary {
  /** Completed images (`a=T`, `a=t` or `a=f` ending with `m=0`). */
  images: number
  /** Decoded pixel bytes, summed over completed images. */
  imageBytes: number
  /** Base64 characters received as payload (what travelled over the pty). */
  wireBytes: number
  /** Images whose payload was zlib-compressed (`o=z`). */
  compressedImages: number
  failures: string[]
}

interface Pending {
  control: string
  width: number
  height: number
  compressed: boolean
  parts: Buffer[]
}

const BASE64 = /^[A-Za-z0-9+/]*={0,2}$/
const key = (control: string, name: string) => new RegExp(`(?:^|,)${name}=([^,]*)`).exec(control)?.[1]

export function createImageSummary(): ImageConsumerSummary {
  return { images: 0, imageBytes: 0, wireBytes: 0, compressedImages: 0, failures: [] }
}

/**
 * Handler for pixel commands. `handle` returns false for commands it does not own
 * (anything with `t=s`, which belongs to the shm handler, and commands that
 * are not image transmissions) so the caller can count them elsewhere.
 */
export interface ImageHandlerHooks {
  /** A complete image command's pixels (inflated when `o=z`), with the control keys of its first chunk. */
  onImage?: (control: string, pixels: Uint8Array) => void
}

export function createImageHandler(summary: ImageConsumerSummary, hooks: ImageHandlerHooks = {}) {
  let pending: Pending | null = null

  const fail = (message: string) => {
    summary.failures.push(message)
    pending = null
  }

  const finish = (image: Pending) => {
    const wire = Buffer.concat(image.parts)
    const pixels = image.compressed ? inflated(wire) : wire
    if (typeof pixels === "string") return fail(`${image.control}: ${pixels}`)
    const expected = image.width * image.height * 4
    if (pixels.length !== expected) {
      return fail(`${image.control}: decoded ${pixels.length} bytes, expected ${expected} (${image.width}x${image.height}x4)`)
    }
    summary.images++
    summary.imageBytes += pixels.length
    if (image.compressed) summary.compressedImages++
    pending = null
    hooks.onImage?.(image.control, pixels)
  }

  const handle = (control: string, payload: Buffer) => {
    const action = key(control, "a")
    const more = key(control, "m")
    // Later chunks carry only m (and q); chunks of an animation frame also repeat a=f, per the spec.
    const continuation = pending !== null && key(control, "i") === undefined && (action === undefined || action === "f")
    if (!continuation) {
      if (key(control, "t") === "s" || (action !== "T" && action !== "f" && action !== "t")) return false
      if (pending) fail(`image ${pending.control} was not terminated (m=0) before the next command`)
      const width = Number(key(control, "s"))
      const height = Number(key(control, "v"))
      const format = key(control, "f")
      if (format !== "32" || !Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
        fail(`unsupported or malformed image command: ${control}`)
        return true
      }
      pending = { control, width, height, compressed: key(control, "o") === "z", parts: [] }
    }
    if (more !== "0" && more !== "1" && !(more === undefined && !continuation)) {
      fail(`malformed chunk flag in: ${control}`)
      return true
    }
    const image = pending!
    const text = payload.toString("latin1")
    if (text.length % 4 !== 0 || !BASE64.test(text)) {
      fail(`${image.control}: invalid base64 chunk (${text.length} chars)`)
      return true
    }
    summary.wireBytes += text.length
    image.parts.push(Buffer.from(text, "base64"))
    if (more !== "1") finish(image)
    return true
  }
  return {
    handle,
    /** Control keys of an image still waiting for its `m=0` chunk; nonzero at end of stream means truncation. */
    unfinished: () => (pending as Pending | null)?.control ?? null,
  }
}

function inflated(wire: Buffer): Buffer | string {
  try {
    return inflateSync(wire)
  } catch (error) {
    return `zlib inflate failed: ${error instanceof Error ? error.message : String(error)}`
  }
}
