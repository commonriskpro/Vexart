/**
 * shm-consumer.ts — terminal stand-in for the Kitty `t=s` (POSIX shared memory) transport.
 *
 * A real Kitty-protocol terminal reads each announced segment and then
 * `shm_unlink`s it; the producer's 3-slot ring only frees a slot once that
 * happens. Without a consumer the ring fills after ~3 frames and every later
 * emit is refused, so any shm timing taken that way is meaningless.
 *
 * This module parses the APC stream a producer writes to stdout and does what a
 * terminal does for every `t=s` command: open + map + read the segment, then
 * unlink it. Bytes outside APC sequences (ordinary log text) are passed to
 * `onText` untouched so a benchmark can keep printing to the same stdout.
 */

import { dlopen, FFIType, ptr, toArrayBuffer } from "bun:ffi"
import { StringDecoder } from "node:string_decoder"

const APC_START = Buffer.from("\x1b_G", "latin1")
const APC_END = Buffer.from("\x1b\\", "latin1")

const O_RDONLY = 0
const PROT_READ = 1
const MAP_SHARED = 1

export interface ShmConsumerSummary {
  /** `t=s` segments opened, read and unlinked. */
  segments: number
  /** Sum of the announced segment sizes. */
  bytes: number
  /** Other Kitty graphics commands (delete, place, ...). */
  otherCommands: number
  /** Segments that could not be opened or mapped, or lacked a size. */
  failures: string[]
}

export interface ShmConsumer {
  feed: (chunk: Uint8Array) => void
  /** Flushes held bytes and returns the totals. Call once, at end of stream. */
  finish: () => ShmConsumerSummary
}

export interface ShmConsumerOptions {
  /** Receives every byte that is not part of an APC sequence. */
  onText?: (text: Uint8Array) => void
}

function openLibc() {
  const symbols = {
    shm_open: { args: [FFIType.ptr, FFIType.i32, FFIType.u32], returns: FFIType.i32 },
    shm_unlink: { args: [FFIType.ptr], returns: FFIType.i32 },
    mmap: { args: [FFIType.ptr, FFIType.u64, FFIType.i32, FFIType.i32, FFIType.i32, FFIType.i64], returns: FFIType.ptr },
    munmap: { args: [FFIType.ptr, FFIType.u64], returns: FFIType.i32 },
    close: { args: [FFIType.i32], returns: FFIType.i32 },
  } as const
  const candidates = process.platform === "darwin"
    ? ["/usr/lib/libSystem.B.dylib"]
    : process.platform === "linux"
      ? ["libc.so.6", "librt.so.1"]
      : []
  for (const path of candidates) {
    const lib = (() => {
      try { return dlopen(path, symbols) } catch { return null }
    })()
    if (lib) return lib.symbols
  }
  throw new Error(`shm consumer is not supported on ${process.platform}`)
}

const cstr = (value: string) => Buffer.from(value + "\0")

/** Number of trailing bytes of `buf` that could be the beginning of an APC start. */
function partialStartLength(buf: Buffer) {
  for (let keep = Math.min(APC_START.length - 1, buf.length); keep > 0; keep--) {
    if (buf.subarray(buf.length - keep).equals(APC_START.subarray(0, keep))) return keep
  }
  return 0
}

export interface ApcScanner {
  feed: (chunk: Uint8Array) => void
  /** Flushes held bytes. Call once, at end of stream. */
  finish: () => void
}

export interface ApcScannerOptions {
  /** Called for every complete Kitty graphics command: the control keys and the (still base64) payload. */
  onCommand: (control: string, payload: Buffer) => void
  /** Receives every byte that is not part of an APC sequence. */
  onText?: (text: Uint8Array) => void
}

/**
 * Splits a byte stream into Kitty graphics commands (`ESC _ G <control> ; <payload> ESC \`)
 * and everything else, which may arrive split across reads at any byte.
 */
export function createApcScanner(options: ApcScannerOptions): ApcScanner {
  let pending: Buffer = Buffer.alloc(0)
  const forward = (bytes: Buffer) => {
    if (bytes.length > 0) options.onText?.(bytes)
  }
  const command = (body: Buffer) => {
    const semi = body.indexOf(0x3b)
    if (semi < 0) return options.onCommand(body.toString("latin1"), Buffer.alloc(0))
    options.onCommand(body.subarray(0, semi).toString("latin1"), body.subarray(semi + 1))
  }
  return {
    feed(chunk) {
      pending = pending.length === 0 ? Buffer.from(chunk) : Buffer.concat([pending, chunk])
      for (;;) {
        const start = pending.indexOf(APC_START)
        if (start < 0) {
          const keep = partialStartLength(pending)
          forward(pending.subarray(0, pending.length - keep))
          pending = pending.subarray(pending.length - keep)
          return
        }
        const end = pending.indexOf(APC_END, start + APC_START.length)
        if (end < 0) {
          forward(pending.subarray(0, start))
          pending = pending.subarray(start)
          return
        }
        forward(pending.subarray(0, start))
        command(pending.subarray(start + APC_START.length, end))
        pending = pending.subarray(end + APC_END.length)
      }
    },
    finish() {
      forward(pending)
      pending = Buffer.alloc(0)
    },
  }
}

/**
 * Handler for `t=s` commands: opens, maps, reads and unlinks the announced
 * segment, like a terminal does. Returns false for any other command.
 */
export interface ShmHandlerHooks {
  /** The segment's bytes (valid only during the call) with the command's control keys, before it is unlinked. */
  onSegment?: (control: string, bytes: Uint8Array) => void
}

export function createShmHandler(summary: ShmConsumerSummary, hooks: ShmHandlerHooks = {}) {
  const libc = openLibc()
  // Reused sink for segment contents: a terminal reads every byte (it uploads
  // them to the GPU); doing the same keeps memory traffic realistic without
  // allocating 8 MB per frame in the consumer.
  let scratch = new Uint8Array(0)

  const consume = (name: string, size: number, control: string) => {
    const fd = libc.shm_open(ptr(cstr(name)), O_RDONLY, 0)
    if (fd < 0) {
      summary.failures.push(`shm_open failed for ${name}`)
      return
    }
    const map = libc.mmap(null, size, PROT_READ, MAP_SHARED, fd, 0)
    if (map) {
      if (scratch.byteLength < size) scratch = new Uint8Array(size)
      scratch.set(new Uint8Array(toArrayBuffer(map, 0, size)))
      libc.munmap(map, size)
      hooks.onSegment?.(control, scratch.subarray(0, size))
    } else {
      summary.failures.push(`mmap failed for ${name} (${size} bytes)`)
    }
    libc.close(fd)
    libc.shm_unlink(ptr(cstr(name)))
    if (!map) return
    summary.segments++
    summary.bytes += size
  }

  return (control: string, payload: Buffer) => {
    if (!/(?:^|,)t=s(?:,|$)/.test(control)) return false
    const name = Buffer.from(payload.toString("latin1"), "base64").toString()
    const size = Number(/(?:^|,)S=(\d+)/.exec(control)?.[1])
    if (!name || !Number.isFinite(size) || size <= 0) {
      summary.failures.push(`malformed t=s command: ${control}`)
      return true
    }
    consume(name, size, control)
    return true
  }
}

export function createShmConsumer(options: ShmConsumerOptions = {}): ShmConsumer {
  const summary: ShmConsumerSummary = { segments: 0, bytes: 0, otherCommands: 0, failures: [] }
  const shm = createShmHandler(summary)
  const scanner = createApcScanner({
    onText: options.onText,
    onCommand: (control, payload) => {
      if (!shm(control, payload)) summary.otherCommands++
    },
  })
  return {
    feed: scanner.feed,
    finish() {
      scanner.finish()
      return summary
    },
  }
}

// Cursor save/restore, cursor position and autowrap toggles the native emitter
// wraps around every frame so a real terminal does not scroll or move the cursor.
// They are meaningless in a log, so the relay drops them.
const CURSOR_PARK = /\x1b[78]|\x1b\[\d+;\d+H|\x1b\[\?7[lh]|\x1b\[5n|\r(?=\n)/g

/**
 * Line-buffered relay for the text a shm consumer passes through: removes the
 * per-frame cursor park sequences (which may arrive split across reads) and
 * decodes UTF-8 across chunk boundaries before writing whole lines.
 */
export function createTextRelay(write: (text: string) => void) {
  const decoder = new StringDecoder("utf8")
  let line = ""
  return {
    write(bytes: Uint8Array) {
      line += decoder.write(Buffer.from(bytes))
      const end = line.lastIndexOf("\n")
      if (end < 0) return
      write(line.slice(0, end + 1).replace(CURSOR_PARK, ""))
      line = line.slice(end + 1)
    },
    flush() {
      line += decoder.end()
      if (line) write(line.replace(CURSOR_PARK, ""))
      line = ""
    },
  }
}
