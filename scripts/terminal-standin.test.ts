import { beforeAll, describe, expect, test } from "bun:test"
import { rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { deflateSync } from "node:zlib"
import { createTerminalStandIn, DSR_QUERY, DSR_REPLY } from "./terminal-standin"

const supported = process.platform === "darwin" || process.platform === "linux"
const apc = (control: string, payload: string) => `\x1b_G${control};${payload}\x1b\\`
const b64 = (bytes: Uint8Array) => Buffer.from(bytes).toString("base64")

/** Splits `wire` into `m=1` ... `m=0` chunks the way the native encoder does (control keys only on the first). */
function chunked(width: number, height: number, wire: Uint8Array, options: { compressed: boolean; size?: number }) {
  const size = options.size ?? 12
  const parts: string[] = []
  for (let at = 0; at < wire.length || at === 0; at += size) {
    const last = at + size >= wire.length
    const control = at === 0
      ? `a=T,f=32,s=${width},v=${height},i=7,p=1,C=1${options.compressed ? ",o=z" : ""},m=${last ? 0 : 1}`
      : `m=${last ? 0 : 1}`
    parts.push(apc(control, b64(wire.subarray(at, at + size))))
  }
  return parts.join("")
}

const pixels = (width: number, height: number) => Uint8Array.from({ length: width * height * 4 }, (_, i) => (i * 31) & 0xff)
const run = (stream: string | Buffer, split = stream.length || 1) => {
  const standin = createTerminalStandIn()
  const bytes = Buffer.from(stream)
  for (let at = 0; at < bytes.length; at += split) standin.feed(bytes.subarray(at, at + split))
  return standin.finish()
}

describe("direct image consumer (synthetic streams)", () => {
  test("reassembles chunks, base64-decodes and inflates a compressed image", () => {
    const raw = pixels(16, 8)
    const summary = run(chunked(16, 8, deflateSync(raw), { compressed: true }))
    expect(summary.failures).toEqual([])
    expect(summary.direct.images).toBe(1)
    expect(summary.direct.imageBytes).toBe(16 * 8 * 4)
    expect(summary.direct.compressedImages).toBe(1)
  })

  test("accepts an uncompressed payload and a single-chunk image", () => {
    const raw = pixels(4, 4)
    const two = run(chunked(4, 4, raw, { compressed: false, size: 24 }) + chunked(4, 4, raw, { compressed: false, size: 4096 }))
    expect(two.failures).toEqual([])
    expect(two.direct.images).toBe(2)
    expect(two.direct.compressedImages).toBe(0)
  })

  test("survives any read boundary, one byte at a time included", () => {
    const stream = `log line\n${chunked(16, 8, deflateSync(pixels(16, 8)), { compressed: true })}\x1b_Ga=d,d=i,i=7,q=2;\x1b\\${chunked(4, 4, pixels(4, 4), { compressed: false })}tail`
    const whole = run(stream)
    for (const split of [1, 2, 3, 5, 7, 64]) {
      const parts = run(stream, split)
      expect(parts.failures).toEqual([])
      expect(parts.direct).toEqual(whole.direct)
      expect(parts.shm.otherCommands).toBe(1)
    }
    expect(whole.direct.images).toBe(2)
  })

  test("counts animation frames (a=f) like images and keeps the chunk flag per image", () => {
    const raw = pixels(8, 8)
    const wire = deflateSync(raw)
    const stream = chunked(8, 8, wire, { compressed: true }).replace("a=T", "a=f")
    expect(run(stream).direct.images).toBe(1)
  })

  test("rejects a payload that inflates to the wrong number of bytes", () => {
    const summary = run(chunked(16, 8, deflateSync(pixels(16, 7)), { compressed: true }))
    expect(summary.direct.images).toBe(0)
    expect(summary.failures.join(" ")).toContain(`decoded ${16 * 7 * 4} bytes, expected ${16 * 8 * 4}`)
  })

  test("rejects an uncompressed payload of the wrong size", () => {
    const summary = run(chunked(4, 4, pixels(4, 3), { compressed: false }))
    expect(summary.failures.join(" ")).toContain("expected 64")
  })

  test("rejects corrupt zlib data", () => {
    const wire = deflateSync(pixels(16, 8))
    wire[wire.length - 6] ^= 0xff
    const summary = run(chunked(16, 8, wire.subarray(0, wire.length - 2), { compressed: true }))
    expect(summary.direct.images).toBe(0)
    expect(summary.failures.join(" ")).toContain("zlib inflate failed")
  })

  test("rejects invalid base64", () => {
    const summary = run(apc("a=T,f=32,s=1,v=1,m=0", "AAA*AAAA"))
    expect(summary.failures.join(" ")).toContain("invalid base64")
    expect(run(apc("a=T,f=32,s=1,v=1,m=0", "AAAAAA")).failures.join(" ")).toContain("invalid base64")
  })

  test("rejects a missing size, an unsupported format and a chunk flag that is not 0 or 1", () => {
    expect(run(apc("a=T,f=32,m=0", "AAAAAA==")).failures.join(" ")).toContain("malformed image command")
    expect(run(apc("a=T,f=24,s=1,v=1,m=0", "AAAA")).failures.join(" ")).toContain("malformed image command")
    expect(run(apc("a=T,f=32,s=1,v=1,m=2", "AAAAAA==")).failures.join(" ")).toContain("malformed chunk flag")
  })

  test("a stream that ends inside an image, or starts another one before m=0, is a failure", () => {
    const stream = chunked(16, 8, deflateSync(pixels(16, 8)), { compressed: true, size: 8 })
    const truncated = stream.slice(0, stream.lastIndexOf("\x1b_G"))
    expect(run(truncated).failures.join(" ")).toContain("never got m=0")
    expect(run(truncated + chunked(4, 4, pixels(4, 4), { compressed: false })).failures.join(" ")).toContain("was not terminated")
  })
})

describe("DSR bracketing", () => {
  test("fires after everything before the query was processed, once per query, even when split", () => {
    const seen: number[] = []
    const standin = createTerminalStandIn({ onMarker: () => seen.push(1) })
    const frame = chunked(4, 4, pixels(4, 4), { compressed: false })
    const stream = Buffer.from(`${frame}\x1b8${DSR_QUERY}${frame}${DSR_QUERY}`)
    for (let at = 0; at < stream.length; at += 3) {
      standin.feed(stream.subarray(at, at + 3))
    }
    expect(seen.length).toBe(2)
    const summary = standin.finish()
    expect(summary.markers).toBe(2)
    expect(summary.direct.images).toBe(2)
  })

  test("a reply is only sent after the preceding frame, not before", () => {
    const order: string[] = []
    const standin = createTerminalStandIn({ onMarker: () => order.push("reply") })
    const frame = chunked(4, 4, pixels(4, 4), { compressed: false })
    standin.feed(Buffer.from(frame))
    order.push("after-frame")
    standin.feed(Buffer.from(DSR_QUERY))
    expect(order).toEqual(["after-frame", "reply"])
    expect(standin.finish().direct.images).toBe(1)
  })

  test("forwards ordinary text untouched and the reply constant answers the query", () => {
    const text: string[] = []
    const standin = createTerminalStandIn({ onText: (bytes) => text.push(Buffer.from(bytes).toString()) })
    standin.feed(Buffer.from(`hello ${DSR_QUERY}world`))
    standin.finish()
    expect(text.join("")).toBe(`hello ${DSR_QUERY}world`)
    expect(DSR_REPLY).toBe("\x1b[0n")
  })
})

describe.skipIf(!supported)("a frame captured from the real engine (direct transport)", () => {
  let stream = Buffer.alloc(0)

  beforeAll(async () => {
    // --consumer=none: nobody answers, the producer just writes its escape stream into this pty.
    const chunks: Buffer[] = []
    const output = join(tmpdir(), `vexart-standin-test-${process.pid}.json`)
    const child = Bun.spawn([
      process.execPath, "--conditions=browser", "run", "scripts/frame-breakdown.tsx",
      "--transport=direct", "--consumer=none", "--frames=3", "--warmup=1", "--scenarios=dashboard-800x600,dirty-region",
      `--output=${output}`,
    ], {
      cwd: `${import.meta.dir}/..`,
      terminal: { cols: 120, rows: 30, data: (_terminal, chunk) => { chunks.push(Buffer.from(chunk)) } },
    })
    await child.exited
    await Bun.sleep(100)
    child.terminal?.close()
    rmSync(output, { force: true })
    stream = Buffer.concat(chunks)
  }, 60_000)

  test("contains banded zlib images that inflate to exactly width x height x 4", () => {
    const summary = run(stream)
    expect(summary.failures).toEqual([])
    expect(summary.direct.images).toBeGreaterThanOrEqual(2)
    expect(summary.direct.compressedImages).toBeGreaterThan(0)
    expect(summary.direct.imageBytes).toBeGreaterThan(summary.direct.wireBytes)
  })

  test("decodes identically however the pty read boundaries fall", () => {
    const whole = run(stream)
    // Deterministic pseudo-random split sizes, including 1-byte reads across escape sequences.
    const standin = createTerminalStandIn()
    let seed = 12345
    for (let at = 0; at < stream.length;) {
      seed = (seed * 1103515245 + 12345) & 0x7fffffff
      const size = 1 + (seed % 9000)
      standin.feed(stream.subarray(at, at + size))
      at += size
    }
    const split = standin.finish()
    expect(split.failures).toEqual([])
    expect(split.direct).toEqual(whole.direct)
  })

  test("a damaged copy of the real stream is rejected", () => {
    const damaged = Buffer.from(stream)
    const first = damaged.indexOf("\x1b_Ga=T")
    const at = damaged.indexOf(";", first) + 40
    damaged[at] = damaged[at] === 0x41 ? 0x42 : 0x41
    const summary = run(damaged)
    expect(summary.failures.length).toBeGreaterThan(0)
  })
})

describe("image model (a=f,r=1 edits)", () => {
  const image = (id: number, width: number, height: number, raw: Uint8Array) =>
    apc(`a=T,f=32,s=${width},v=${height},i=${id},m=0`, b64(raw))
  const edit = (id: number, x: number, y: number, width: number, height: number, raw: Uint8Array, extra = "X=1,q=1") =>
    apc(`a=f,f=32,s=${width},v=${height},i=${id},r=1,x=${x},y=${y},${extra},m=0`, b64(raw))

  test("an edit replaces exactly its rectangle of the root frame", () => {
    const base = pixels(8, 6)
    const patch = new Uint8Array(3 * 2 * 4).fill(0xee)
    const standin = createTerminalStandIn({ trackImages: true })
    standin.feed(Buffer.from(image(5, 8, 6, base) + edit(5, 2, 3, 3, 2, patch)))
    const summary = standin.finish()
    expect(summary.failures).toEqual([])
    expect(summary.patches).toBe(1)
    expect(summary.patchPixels).toBe(6)
    const expected = Uint8Array.from(base)
    for (let row = 0; row < 2; row++) expected.set(patch.subarray(row * 12, row * 12 + 12), ((3 + row) * 8 + 2) * 4)
    expect(Buffer.from(standin.images.get(5)!.pixels).equals(Buffer.from(expected))).toBe(true)
    expect(standin.lastImageId()).toBe(5)
  })

  test("a rectangle outside the image, an edit without X=1 and an unknown image are reported", () => {
    const standin = createTerminalStandIn({ trackImages: true })
    standin.feed(Buffer.from(image(5, 4, 4, pixels(4, 4)) + edit(5, 3, 3, 2, 2, new Uint8Array(16)) + edit(5, 0, 0, 1, 1, new Uint8Array(4), "q=1") + edit(9, 0, 0, 1, 1, new Uint8Array(4))))
    const summary = standin.finish()
    expect(summary.failures).toHaveLength(3)
    expect(summary.patches).toBe(0)
  })

  test("replies per q, and refuses edits when told to", () => {
    const replies: string[] = []
    const standin = createTerminalStandIn({ trackImages: true, answerProbes: true, reply: (text) => replies.push(text), rejectPatches: true })
    standin.feed(Buffer.from(image(5, 4, 4, pixels(4, 4)) + edit(5, 0, 0, 2, 2, new Uint8Array(16)) + apc("a=t,f=32,s=1,v=1,i=8,q=0,m=0", b64(new Uint8Array(4)))))
    const summary = standin.finish()
    expect(summary.patchesRefused).toBe(1)
    expect(replies).toHaveLength(3)
    expect(replies[0]).toBe("\x1b_Gi=5;OK\x1b\\") // q defaults to 0: the upload is acknowledged
    expect(replies[1]).toContain("i=5")
    expect(replies[1]).toContain("EINVAL")
    expect(replies[2]).toBe("\x1b_Gi=8;OK\x1b\\")
  })
})
