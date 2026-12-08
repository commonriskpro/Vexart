import { describe, expect, test } from "bun:test"
import { openDsrChannel, type DsrInput } from "./dsr-channel"
import { DSR_QUERY, DSR_REPLY } from "./terminal-standin"

/** A tty stand-in: records the mode changes and lets the test push bytes as if the terminal wrote them. */
function fakeInput() {
  const listeners = new Set<(chunk: Uint8Array | string) => void>()
  const modes: boolean[] = []
  const input: DsrInput = {
    isTTY: true,
    isRaw: false,
    setRawMode: (mode) => { modes.push(mode); return input },
    resume: () => input,
    pause: () => input,
    on: (_event, listener) => { listeners.add(listener); return input },
    off: (_event, listener) => { listeners.delete(listener); return input },
  }
  return { input, modes, listeners, push: (text: string) => listeners.forEach((listener) => listener(Buffer.from(text, "latin1"))) }
}

describe("DSR channel", () => {
  test("sends the query and resolves when the reply arrives, even split across reads", async () => {
    const tty = fakeInput()
    const written: string[] = []
    const channel = openDsrChannel({ input: tty.input, write: (text) => written.push(text) })
    const done = channel.send()
    expect(written).toEqual([DSR_QUERY])
    let resolved = false
    void done.then(() => { resolved = true })
    tty.push(DSR_REPLY.slice(0, 2))
    await Bun.sleep(5)
    expect(resolved).toBe(false)
    tty.push(DSR_REPLY.slice(2))
    await done
    expect(resolved).toBe(true)
    channel.close()
  })

  test("replies resolve queries in order, one reply per query", async () => {
    const tty = fakeInput()
    const channel = openDsrChannel({ input: tty.input, write: () => {} })
    const first = channel.send()
    const second = channel.send()
    const order: number[] = []
    void first.then(() => order.push(1))
    void second.then(() => order.push(2))
    tty.push(`noise${DSR_REPLY}`)
    await first
    expect(order).toEqual([1])
    tty.push(DSR_REPLY)
    await second
    expect(order).toEqual([1, 2])
    channel.close()
  })

  test("raw mode is set while open and restored on close, which is idempotent", () => {
    const tty = fakeInput()
    const channel = openDsrChannel({ input: tty.input, write: () => {} })
    expect(tty.modes).toEqual([true])
    channel.close()
    channel.close()
    expect(tty.modes).toEqual([true, false])
    expect(tty.listeners.size).toBe(0)
  })

  test("a terminal that never answers is a timeout, not a hang", async () => {
    const tty = fakeInput()
    const channel = openDsrChannel({ input: tty.input, write: () => {}, timeoutMs: 20 })
    await expect(channel.send()).rejects.toThrow("no reply to the DSR status query")
    channel.close()
  })

  test("Ctrl-C arriving as a raw byte restores the tty before exiting", () => {
    const tty = fakeInput()
    let interrupted = false
    const channel = openDsrChannel({ input: tty.input, write: () => {}, onInterrupt: () => { interrupted = true; channel.close() } })
    tty.push("\x03")
    expect(interrupted).toBe(true)
    expect(tty.modes).toEqual([true, false])
  })

  test("refuses stdin that is not a terminal", () => {
    const tty = fakeInput()
    tty.input.isTTY = false
    expect(() => openDsrChannel({ input: tty.input, write: () => {} })).toThrow("not a terminal")
  })
})
