/**
 * dsr-channel.ts — end-to-end bracket for one frame.
 *
 * The producer sends a DSR status query (`ESC [ 5 n`) right after a frame's
 * escape stream. A terminal answers `ESC [ 0 n` only after it has parsed
 * everything sent before the query, so the time until the reply arrives on
 * stdin is the time until the terminal (or the built-in stand-in, which answers
 * the same way) finished processing that frame.
 *
 * stdin is a tty here: the benchmark's own pty in the stand-in case, the real
 * terminal otherwise. It is switched to raw mode so the reply is neither echoed
 * nor line-buffered, and restored on close, on process exit, on a fatal signal
 * and on Ctrl-C (which raw mode delivers as a byte instead of a signal).
 */

import { writeSync } from "node:fs"
import { DSR_QUERY, DSR_REPLY } from "./terminal-standin"

/** The terminal did not answer the status query in time. */
export class DsrTimeout extends Error {}

export interface DsrInput {
  isTTY?: boolean
  setRawMode?: (mode: boolean) => unknown
  isRaw?: boolean
  resume: () => unknown
  pause: () => unknown
  on: (event: "data", listener: (chunk: Uint8Array | string) => void) => unknown
  off: (event: "data", listener: (chunk: Uint8Array | string) => void) => unknown
}

export interface DsrChannelOptions {
  input?: DsrInput
  /** Writes the query to the stream the frames go to. Defaults to a synchronous write to fd 1. */
  write?: (text: string) => void
  timeoutMs?: number
  /** Called when Ctrl-C arrives while stdin is raw. Defaults to exiting with 130 after restoring the tty. */
  onInterrupt?: () => void
}

export interface DsrChannel {
  /** Sends the query now; resolves when its reply arrives (in order with earlier queries). */
  send: () => Promise<void>
  /** Restores the tty mode and detaches. Idempotent. */
  close: () => void
}

/** A synchronous write to fd 1 that rides out EAGAIN (stdout may be non-blocking after native writes). */
function writeStdout(text: string) {
  const bytes = Buffer.from(text, "latin1")
  let done = 0
  const deadline = performance.now() + 5000
  while (done < bytes.length) {
    try {
      done += writeSync(1, bytes, done)
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EAGAIN" || performance.now() > deadline) throw error
    }
  }
}

export function openDsrChannel(options: DsrChannelOptions = {}): DsrChannel {
  const input = options.input ?? (process.stdin as unknown as DsrInput)
  const write = options.write ?? writeStdout
  const timeoutMs = options.timeoutMs ?? 10_000
  if (input.isTTY === false) throw new Error("stdin is not a terminal: cannot read the DSR reply")

  const wasRaw = input.isRaw === true
  input.setRawMode?.(true)
  input.resume()

  let sent = 0
  let replied = 0
  let held = ""
  let closed = false
  const waiting: Array<{ index: number; resolve: () => void; reject: (error: Error) => void; timer: ReturnType<typeof setTimeout> }> = []

  const close = () => {
    if (closed) return
    closed = true
    input.off("data", onData)
    input.pause()
    input.setRawMode?.(wasRaw)
    process.off("exit", close)
    signals.forEach((signal) => process.off(signal, onSignal))
    waiting.splice(0).forEach((entry) => clearTimeout(entry.timer))
  }
  const interrupt = options.onInterrupt ?? (() => {
    close()
    process.exit(130)
  })
  const onSignal = () => {
    close()
    process.exit(143)
  }
  const signals = ["SIGINT", "SIGTERM", "SIGHUP"] as const

  function onData(chunk: Uint8Array | string) {
    const text = held + (typeof chunk === "string" ? chunk : Buffer.from(chunk).toString("latin1"))
    if (text.includes("\x03")) return interrupt()
    let from = 0
    for (let at = text.indexOf(DSR_REPLY); at >= 0; at = text.indexOf(DSR_REPLY, from)) {
      from = at + DSR_REPLY.length
      replied++
      while (waiting.length > 0 && waiting[0].index <= replied) {
        const entry = waiting.shift()!
        clearTimeout(entry.timer)
        entry.resolve()
      }
    }
    held = text.slice(Math.max(from, text.length - (DSR_REPLY.length - 1)))
  }

  input.on("data", onData)
  process.on("exit", close)
  signals.forEach((signal) => process.on(signal, onSignal))

  return {
    send() {
      if (closed) return Promise.reject(new Error("DSR channel is closed"))
      const index = ++sent
      return new Promise<void>((resolve, reject) => {
        const timer = setTimeout(() => {
          reject(new DsrTimeout(`no reply to the DSR status query within ${timeoutMs} ms: nothing is answering ESC[5n on stdin (terminal without DSR support, or the consumer stalled)`))
        }, timeoutMs)
        waiting.push({ index, resolve, reject, timer })
        write(DSR_QUERY)
      })
    },
    close,
  }
}
