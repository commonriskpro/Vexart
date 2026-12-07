import { describe, expect, test } from "bun:test"
import { dlopen, FFIType, ptr, toArrayBuffer } from "bun:ffi"
import { createShmConsumer, createTextRelay } from "./shm-consumer"

const supported = process.platform === "darwin" || process.platform === "linux"
const O_RDWR = 2
const O_CREAT = process.platform === "darwin" ? 0x200 : 0x40
const PROT_RW = 3
const MAP_SHARED = 1

const libcPath = process.platform === "darwin" ? "/usr/lib/libSystem.B.dylib" : "libc.so.6"
const U32 = FFIType.u32

// shm_open is variadic: `mode` is only read when O_CREAT is set. On Apple arm64
// variadic arguments are passed on the stack, so the creator declares the call
// with six filler arguments to place `mode` where the callee looks for it.
const creator = supported
  ? dlopen(libcPath, {
      shm_open: process.platform === "darwin"
        ? { args: [FFIType.ptr, FFIType.i32, U32, U32, U32, U32, U32, U32, U32], returns: FFIType.i32 }
        : { args: [FFIType.ptr, FFIType.i32, U32], returns: FFIType.i32 },
    }).symbols
  : null

const libc = supported
  ? dlopen(libcPath, {
      shm_open: { args: [FFIType.ptr, FFIType.i32, FFIType.u32], returns: FFIType.i32 },
      shm_unlink: { args: [FFIType.ptr], returns: FFIType.i32 },
      ftruncate: { args: [FFIType.i32, FFIType.i64], returns: FFIType.i32 },
      mmap: { args: [FFIType.ptr, FFIType.u64, FFIType.i32, FFIType.i32, FFIType.i32, FFIType.i64], returns: FFIType.ptr },
      munmap: { args: [FFIType.ptr, FFIType.u64], returns: FFIType.i32 },
      close: { args: [FFIType.i32], returns: FFIType.i32 },
    }).symbols
  : null

const cstr = (value: string) => Buffer.from(value + "\0")
let counter = 0

/** Creates a real POSIX shm segment filled with `fill`, like the native emitter does. */
function createSegment(size: number, fill: number) {
  const name = `/vx-test-${process.pid}-${counter++}`
  const fd = process.platform === "darwin"
    ? (creator!.shm_open as (...args: number[]) => number)(ptr(cstr(name)) as unknown as number, O_RDWR | O_CREAT, 0, 0, 0, 0, 0, 0, 0o600)
    : (creator!.shm_open as (...args: number[]) => number)(ptr(cstr(name)) as unknown as number, O_RDWR | O_CREAT, 0o600)
  expect(fd).toBeGreaterThanOrEqual(0)
  expect(libc!.ftruncate(fd, size)).toBe(0)
  const map = libc!.mmap(null, size, PROT_RW, MAP_SHARED, fd, 0)
  new Uint8Array(toArrayBuffer(map!, 0, size)).fill(fill)
  libc!.munmap(map, size)
  libc!.close(fd)
  return name
}

function exists(name: string) {
  const fd = libc!.shm_open(ptr(cstr(name)), 0, 0)
  if (fd < 0) return false
  libc!.close(fd)
  return true
}

const command = (name: string, size: number) =>
  `\x1b_Ga=T,f=32,s=4,v=4,t=s,S=${size},q=2;${Buffer.from(name).toString("base64")}\x1b\\`

describe.skipIf(!supported)("shm consumer", () => {
  test("consumes and unlinks every announced segment, passing other text through", () => {
    const text: string[] = []
    const consumer = createShmConsumer({ onText: (bytes) => text.push(Buffer.from(bytes).toString()) })
    const a = createSegment(4096, 1)
    const b = createSegment(8192, 2)
    expect(exists(a)).toBe(true)
    consumer.feed(Buffer.from(`hello\n${command(a, 4096)}\x1b_Ga=d,d=i,i=7,q=2;\x1b\\mid\n${command(b, 8192)}tail\n`))
    const summary = consumer.finish()
    expect(summary.segments).toBe(2)
    expect(summary.bytes).toBe(4096 + 8192)
    expect(summary.otherCommands).toBe(1)
    expect(summary.failures).toEqual([])
    expect(exists(a)).toBe(false)
    expect(exists(b)).toBe(false)
    expect(text.join("")).toBe("hello\nmid\ntail\n")
  })

  test("handles commands split across arbitrary chunk boundaries", () => {
    const text: string[] = []
    const consumer = createShmConsumer({ onText: (bytes) => text.push(Buffer.from(bytes).toString()) })
    const name = createSegment(4096, 3)
    const stream = Buffer.from(`before ${command(name, 4096)} after`)
    for (let i = 0; i < stream.length; i += 3) consumer.feed(stream.subarray(i, i + 3))
    const summary = consumer.finish()
    expect(summary.segments).toBe(1)
    expect(summary.failures).toEqual([])
    expect(exists(name)).toBe(false)
    expect(text.join("")).toBe("before  after")
  })

  test("reports a segment that does not exist instead of ignoring it", () => {
    const consumer = createShmConsumer()
    consumer.feed(Buffer.from(command(`/vx-test-missing-${process.pid}`, 4096)))
    const summary = consumer.finish()
    expect(summary.segments).toBe(0)
    expect(summary.failures.length).toBe(1)
  })

  test("reports a t=s command without a size", () => {
    const consumer = createShmConsumer()
    consumer.feed(Buffer.from(`\x1b_Ga=T,t=s;${Buffer.from("/vx-x").toString("base64")}\x1b\\`))
    expect(consumer.finish().failures.length).toBe(1)
  })
})

describe("text relay", () => {
  test("drops cursor park sequences even when split across reads, keeps whole UTF-8 lines", () => {
    const out: string[] = []
    const relay = createTextRelay((text) => out.push(text))
    const bytes = Buffer.from("\x1b7\x1b[1;1H\x1b8🔬 line one\n\x1b7\x1b[12;3H\x1b8partial")
    for (let i = 0; i < bytes.length; i += 4) relay.write(bytes.subarray(i, i + 4))
    expect(out.join("")).toBe("🔬 line one\n")
    relay.flush()
    expect(out.join("")).toBe("🔬 line one\npartial")
  })
})
