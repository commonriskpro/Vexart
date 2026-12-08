/**
 * The TypeScript side of the wire format's checked-in descriptions.
 *
 * `native/vexart-core/wire/wire-layout.json` and `golden-vectors.json` are generated and
 * verified by the Rust tests (`cargo test -p vexart-core`), which encode the same typed
 * inputs with the Rust `CommandBuffer`. Here the real TypeScript packer (`GeometryStream`
 * and the `gpu-pack` constants) is checked against the same files, so neither language
 * can drift from the other unnoticed.
 */
import { describe, expect, test } from "bun:test"
import { readFileSync } from "node:fs"
import { join } from "node:path"
import { GeometryStream } from "./gpu-composite-ops"
import {
  CMD_GLOW, CMD_IMAGE, CMD_IMAGE_TRANSFORM, CMD_LINEAR_GRADIENT, CMD_RADIAL_GRADIENT,
  CMD_SCISSOR_SET, CMD_SHADOW, CMD_SHAPE_RECT, CMD_SHAPE_RECT_CORNERS, CMD_SHAPE_RECT_EMULATED,
  STRIDE_GLOW, STRIDE_IMAGE, STRIDE_IMAGE_TRANSFORM, STRIDE_LINEAR_GRADIENT, STRIDE_RADIAL_GRADIENT,
  STRIDE_SCISSOR_SET, STRIDE_SHADOW, STRIDE_SHAPE_RECT, STRIDE_SHAPE_RECT_CORNERS,
  writeColorF32,
} from "./gpu-pack"
import { GRAPH_MAGIC, GRAPH_VERSION } from "./vexart-buffer"

const wireDir = join(import.meta.dir, "../../../../native/vexart-core/wire")
const layout = JSON.parse(readFileSync(join(wireDir, "wire-layout.json"), "utf8")) as {
  magic: number
  version: number
  headerBytes: number
  commandPrefixBytes: number
  kinds: { kind: number; name: string; stride: number }[]
}
const golden = JSON.parse(readFileSync(join(wireDir, "golden-vectors.json"), "utf8")) as {
  colorF32Bits: string[]
  vectors: { name: string; ops: { method: string; args: unknown[] }[]; hex: string }[]
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")
}

/** The graph `GeometryStream.flush` would hand to `vexart_paint_dispatch`. */
function packedGraph(stream: GeometryStream): Uint8Array {
  const total = stream.totalBytes
  const out = new Uint8Array(total)
  out.set(stream.u8.subarray(0, total))
  const view = new DataView(out.buffer)
  view.setUint32(0, GRAPH_MAGIC, true)
  view.setUint32(4, GRAPH_VERSION, true)
  view.setUint32(8, stream.commandCount, true)
  view.setUint32(12, total - layout.headerBytes, true)
  return out
}

describe("wire layout", () => {
  test("header constants match the Rust definition", () => {
    expect<number>(GRAPH_MAGIC).toBe(layout.magic)
    expect<number>(GRAPH_VERSION).toBe(layout.version)
    expect(layout.headerBytes).toBe(16)
    expect(layout.commandPrefixBytes).toBe(8)
  })

  test("every command kind and stride the packer defines is in the Rust table", () => {
    const ts: [string, number, number][] = [
      ["shape_rect", CMD_SHAPE_RECT, STRIDE_SHAPE_RECT],
      ["shape_rect_corners", CMD_SHAPE_RECT_CORNERS, STRIDE_SHAPE_RECT_CORNERS],
      ["shape_rect_emulated", CMD_SHAPE_RECT_EMULATED, STRIDE_SHAPE_RECT],
      ["glow", CMD_GLOW, STRIDE_GLOW],
      ["image", CMD_IMAGE, STRIDE_IMAGE],
      ["image_transform", CMD_IMAGE_TRANSFORM, STRIDE_IMAGE_TRANSFORM],
      ["gradient_linear", CMD_LINEAR_GRADIENT, STRIDE_LINEAR_GRADIENT],
      ["gradient_radial", CMD_RADIAL_GRADIENT, STRIDE_RADIAL_GRADIENT],
      ["shadow", CMD_SHADOW, STRIDE_SHADOW],
      ["scissor", CMD_SCISSOR_SET, STRIDE_SCISSOR_SET],
    ]
    for (const [name, kind, stride] of ts) {
      expect(layout.kinds.find((k) => k.kind === kind)).toEqual({ kind, name, stride })
    }
  })

  test("colour channels convert to the same f32 bits for every value", () => {
    const view = new DataView(new ArrayBuffer(16))
    expect(golden.colorF32Bits).toHaveLength(256)
    for (let value = 0; value < 256; value++) {
      writeColorF32(view, 0, ((value << 24) | (value << 16) | (value << 8) | value) >>> 0)
      for (let channel = 0; channel < 4; channel++) {
        expect(view.getUint32(channel * 4, true).toString(16).padStart(8, "0")).toBe(golden.colorF32Bits[value]!)
      }
    }
  })
})

describe("golden vectors", () => {
  for (const vector of golden.vectors) {
    test(vector.name, () => {
      const stream = new GeometryStream()
      const calls = stream as unknown as Record<string, (...args: unknown[]) => void>
      for (const op of vector.ops) {
        const method = calls[op.method]
        if (typeof method !== "function") throw new Error(`GeometryStream has no ${op.method}`)
        method.apply(stream, op.args.map((arg) => (Array.isArray(arg) ? { tl: arg[0], tr: arg[1], br: arg[2], bl: arg[3] } : arg)))
      }
      expect(hex(packedGraph(stream))).toBe(vector.hex)
    })
  }
})
