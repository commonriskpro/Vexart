#!/usr/bin/env bun
/**
 * kitty-animation-probe.ts - does this terminal support the Kitty graphics
 * animation-frame command (a=f) for patching a sub-rectangle of an image it
 * already holds? Run by hand in a real terminal (Ghostty, Kitty, WezTerm):
 *
 *   bun scripts/kitty-animation-probe.ts [--no-wait] [--help]
 *
 * Spec keys used (https://sw.kovidgoyal.net/kitty/graphics-protocol/):
 *   a=f  x,y,s,v = rectangle that receives data; c = 1-based base frame (default
 *        transparent black); r = 1-based frame to EDIT (default: create a new frame);
 *        X=1 overwrite composition (default: alpha blend); z = gap ms.
 *   a=a  c = frame to make current; s = animation state.
 *   q=0 (default) replies, q=1 hides OK, q=2 hides errors. We never rely on q:
 *   every command runs with q=0 and a primary-DA (ESC [ c) sentinel follows it.
 */
import { writeSync } from "node:fs"

const ESC = "\x1b"
const HELP = `kitty-animation-probe: checks Kitty a=f (animation frame) sub-rectangle patching.
Usage: bun scripts/kitty-animation-probe.ts [--no-wait] [--help]
  --no-wait  do not keep the images on screen waiting for a key press
Exit code: 0 a=f supported, 1 not supported or partial, 3 unknown (no replies), 2 refused (not a TTY).
Needs an interactive terminal; run it by hand and report the summary (and a screenshot).`
const args = process.argv.slice(2)
if (args.includes("--help") || args.includes("-h")) {
  console.log(HELP)
  process.exit(0)
}
if (!process.stdout.isTTY || !process.stdin.isTTY) {
  console.error("kitty-animation-probe: stdin and stdout must both be a TTY (it reads terminal replies in raw mode). Run it in a terminal.")
  process.exit(2)
}
const nowait = args.includes("--no-wait")

// ---- reply parsing: tolerant of partial / interleaved APC sequences and other input ----
type Reply = { id: number; code: string; msg: string }
const replies: Reply[] = []
let buf = ""
let junk = ""
let da1 = 0
const cell = { w: 9, h: 18 }

function pump() {
  for (;;) {
    const a = buf.indexOf(ESC + "_G")
    const e = a >= 0 ? buf.indexOf(ESC + "\\", a + 3) : -1
    const d = /\x1b\[\?[\d;:]*c/.exec(buf)
    const s = /\x1b\[6;(\d+);(\d+)t/.exec(buf)
    const hits = [
      e >= 0 ? { at: a, len: e + 2 - a, kind: "apc" } : undefined,
      d ? { at: d.index, len: d[0].length, kind: "da1" } : undefined,
      s ? { at: s.index, len: s[0].length, kind: "size" } : undefined,
    ].filter((h) => h !== undefined)
    const hit = hits.sort((x, y) => x.at - y.at)[0]
    if (!hit || (a >= 0 && e < 0 && hit.at > a)) break
    junk += buf.slice(0, hit.at)
    const text = buf.slice(hit.at, hit.at + hit.len)
    buf = buf.slice(hit.at + hit.len)
    if (hit.kind === "da1") da1++
    if (hit.kind === "size" && s) {
      cell.h = Number(s[1]) || cell.h
      cell.w = Number(s[2]) || cell.w
    }
    if (hit.kind === "apc") {
      const body = text.slice(3, -2)
      const semi = body.indexOf(";")
      const msg = semi < 0 ? "" : body.slice(semi + 1)
      const id = Number(/(?:^|,)i=(\d+)/.exec(semi < 0 ? body : body.slice(0, semi))?.[1] ?? 0)
      replies.push({ id, msg, code: msg.split(":")[0] ?? "" })
    }
  }
  const a = buf.indexOf(ESC + "_G")
  const k = buf.lastIndexOf(ESC)
  const keep = a >= 0 ? a : k >= 0 && buf.length - k < 32 ? k : buf.length
  junk += buf.slice(0, keep)
  buf = buf.slice(keep)
  if (buf.length > 1 << 20) buf = ""
  if (junk.includes("\x03")) abort()
}

// ---- output ----
function out(text: string) {
  const bytes = Buffer.from(text, "latin1")
  let off = 0
  while (off < bytes.length) {
    const n = (() => {
      try {
        return writeSync(1, bytes, off)
      } catch {
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2) // EAGAIN: tty buffer full
        return 0
      }
    })()
    off += n
  }
}
const at = (row: number, col: number, text = "") => `${ESC}[${row};${col}H${text}`
const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))
async function until(pred: () => boolean, ms: number) {
  const end = Date.now() + ms
  while (!pred() && Date.now() < end) await sleep(4)
  return pred()
}
/** Sentinel: the terminal answers primary DA after having processed everything before it. */
async function sync(ms: number) {
  const n = da1
  out(`${ESC}[c`)
  return until(() => da1 > n, ms)
}
/** Send a command, wait for the sentinel (or timeout), return the replies carrying `id`. */
async function exec(id: number, cmd: string, ms = 700) {
  const mark = replies.length
  out(cmd)
  const synced = await sync(ms)
  return { reps: replies.slice(mark).filter((r) => r.id === id), synced }
}

// ---- protocol helpers ----
const IDS = { A: 41001, B: 41002, C: 41003, D: 41004, Q: 41099 }
const GREY: Rgba = [40, 40, 40, 255]
type Rgba = [number, number, number, number]
const solid = (w: number, h: number, c: Rgba) => {
  const px = new Uint8Array(w * h * 4)
  for (let i = 0; i < w * h; i++) px.set(c, i * 4)
  return px
}
/** Uncompressed RGBA (f=32) split into base64 chunks of <= 4096 bytes (m=1 ... m=0). */
function chunked(ctrl: string, rgba: Uint8Array, cont = "") {
  const b64 = Buffer.from(rgba).toString("base64")
  let s = ""
  for (let o = 0; o < b64.length; o += 4096) {
    const more = o + 4096 < b64.length ? 1 : 0
    s += `${ESC}_G${o === 0 ? ctrl + "," : cont}m=${more};${b64.slice(o, o + 4096)}${ESC}\\`
  }
  return s
}
const base = (id: number, w: number, h: number) => chunked(`a=T,i=${id},f=32,s=${w},v=${h},C=1`, solid(w, h, GREY))
const patch = (id: number, x: number, y: number, w: number, h: number, extra: string, rgba: Uint8Array) =>
  chunked(`a=f,i=${id},f=32,x=${x},y=${y},s=${w},v=${h},${extra}`, rgba, "a=f,")

// ---- POSIX shm via bun:ffi (shm_open + ftruncate + mmap; no new deps) ----
let shmName = ""
async function shmWrite(name: string, data: Uint8Array) {
  const { dlopen, FFIType, ptr, toArrayBuffer } = await import("bun:ffi")
  const t = FFIType
  const stackMode = process.platform === "darwin" && process.arch === "arm64"
  const lib = dlopen(process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6", {
    // Darwin arm64 passes the variadic `mode` of shm_open on the stack: declare 6 dummy register args so it lands there.
    shm_open: { args: stackMode ? [t.ptr, t.i32, ...Array(6).fill(t.i32), t.i32] : [t.ptr, t.i32, t.i32], returns: t.i32 },
    shm_unlink: { args: [t.ptr], returns: t.i32 },
    ftruncate: { args: [t.i32, t.i64], returns: t.i32 },
    mmap: { args: [t.ptr, t.u64, t.i32, t.i32, t.i32, t.i64], returns: t.ptr },
    munmap: { args: [t.ptr, t.u64], returns: t.i32 },
    close: { args: [t.i32], returns: t.i32 },
  }).symbols
  const cname = Buffer.from(name + "\0")
  lib.shm_unlink(ptr(cname))
  const open = lib.shm_open as (...a: unknown[]) => number
  const flags = process.platform === "darwin" ? 0x202 : 0x42 // O_RDWR|O_CREAT
  const fd = stackMode ? open(ptr(cname), flags, 0, 0, 0, 0, 0, 0, 0o600) : open(ptr(cname), flags, 0o600)
  if (fd < 0) throw new Error("shm_open failed")
  shmName = name
  if (lib.ftruncate(fd, BigInt(data.length)) !== 0) throw new Error("ftruncate failed")
  // macOS refuses write() on shm fds, so map it (PROT_READ|PROT_WRITE, MAP_SHARED) and copy.
  const map = lib.mmap(null, BigInt(data.length), 3, 1, fd, 0n)
  if (!map) throw new Error("mmap failed")
  new Uint8Array(toArrayBuffer(map, 0, data.length)).set(data)
  lib.munmap(map, BigInt(data.length))
  lib.close(fd)
  // Variadic FFI calls are fragile: prove the terminal (same user) can open it read-only.
  const again = stackMode ? open(ptr(cname), 0, 0, 0, 0, 0, 0, 0, 0) : open(ptr(cname), 0, 0)
  if (again < 0) throw new Error("shm object not readable")
  lib.close(again)
}
async function shmUnlink() {
  if (!shmName) return
  const { dlopen, FFIType, ptr } = await import("bun:ffi")
  const lib = dlopen(process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6", {
    shm_unlink: { args: [FFIType.ptr], returns: FFIType.i32 },
  }).symbols
  lib.shm_unlink(ptr(Buffer.from(shmName + "\0")))
  shmName = ""
}

// ---- terminal state ----
let rawOn = false
let cleaned = false
function cleanup() {
  if (cleaned) return
  cleaned = true
  const dels = Object.values(IDS).map((id) => `${ESC}_Ga=d,d=I,i=${id},q=2;${ESC}\\`).join("")
  out(`${dels}${ESC}[0m${ESC}[?25h${ESC}[?1049l`)
  if (rawOn) process.stdin.setRawMode(false)
  rawOn = false
  void shmUnlink()
}
function abort(): never {
  cleanup()
  console.error("aborted")
  process.exit(130)
}
process.on("SIGINT", abort)
process.on("SIGTERM", abort)
process.on("exit", cleanup)
process.on("uncaughtException", (err) => {
  cleanup()
  console.error(err)
  process.exit(1)
})

// ---- results ----
type Row = { test: string; sent: string; reply: string; see: string; status: "ok" | "none" | "skip" | string; err?: string }
const rows: Row[] = []
const describe = (reps: Reply[]) => {
  if (reps.length === 0) return { text: "no reply", status: "none" }
  const bad = reps.find((r) => r.code !== "OK")
  if (bad) return { text: bad.msg, status: bad.code }
  return { text: reps.length > 1 ? `OK x${reps.length}` : "OK", status: "ok" }
}
function record(test: string, sent: string, reps: Reply[], see: string, extra = "") {
  const d = describe(reps)
  rows.push({ test, sent, reply: d.text + extra, see, status: d.status, err: d.status === "ok" || d.status === "none" ? undefined : d.text })
}

async function main() {
  process.stdin.setRawMode(true)
  rawOn = true
  process.stdin.resume()
  process.stdin.on("data", (d: Buffer) => {
    buf += d.toString("latin1")
    pump()
  })
  out(`${ESC}[?1049h${ESC}[?25l${ESC}[2J${ESC}[H`)

  // 2. identification + basic graphics query
  await exec(0, `${ESC}[16t`, 500) // cell size in pixels
  const q = await exec(IDS.Q, `${ESC}_Gi=${IDS.Q},s=1,v=1,a=q,t=d,f=24;AAAA${ESC}\\`, 500)
  const basic = q.reps.some((r) => r.code === "OK")
    ? "yes (a=q replied OK)"
    : q.reps.length > 0
      ? `no (a=q replied ${q.reps[0]?.msg})`
      : q.synced
        ? "no (terminal answered DA1 but not the graphics query)"
        : "unknown (no reply to anything)"
  const env = (k: string) => process.env[k] ?? "(unset)"
  const idLines = [
    `TERM=${env("TERM")}  TERM_PROGRAM=${env("TERM_PROGRAM")}  TERM_PROGRAM_VERSION=${env("TERM_PROGRAM_VERSION")}`,
    `basic Kitty graphics: ${basic}   cell=${cell.w}x${cell.h}px   screen=${process.stdout.columns}x${process.stdout.rows}`,
    process.env.TMUX ? "WARNING: inside tmux; graphics need allow-passthrough, results may be wrong" : "",
  ]
  out(at(1, 1, "kitty-animation-probe: a=f sub-rectangle patch test") + idLines.map((l, i) => at(2 + i, 1, l)).join(""))

  // layout: A (T0-T2) and B (T3) on one row, C (T4) and D (T5) below
  const rowsFor = (px: number) => Math.ceil(px / cell.h)
  const colB = Math.max(Math.ceil(320 / cell.w) + 3, 46)
  const rowA = 8
  const rowC = rowA + rowsFor(160) + 3
  const place = (row: number, col: number, label: string, cmd: string) => out(at(row - 1, col, label) + at(row, col) + cmd)
  const status = (text: string) => out(at(6, 1, `${ESC}[2K${text}`))

  // T0 baseline
  status("T0 baseline...")
  out(at(rowA - 1, 1, "A: T0 grey | T1 red | T2 green(blend)") + at(rowA, 1))
  const t0 = await exec(IDS.A, base(IDS.A, 320, 160))
  record("T0 a=T baseline", `a=T,i=${IDS.A},f=32,s=320,v=160,C=1,m=1/0 (grey)`, t0.reps, "dark grey 320x160 box labelled A")

  // T1 in-place patch, replace composition
  status("T1 in-place patch (r=1, X=1)...")
  const t1 = await exec(IDS.A, at(rowA, 1) + patch(IDS.A, 32, 32, 64, 64, "r=1,X=1", solid(64, 64, [255, 0, 0, 255])))
  record("T1 a=f r=1 X=1", `a=f,i=${IDS.A},r=1,x=32,y=32,s=64,v=64,f=32,X=1,m=1/0 (red)`, t1.reps, "red square inside grey box A (left)")

  // T2 alpha blend with half-transparent green
  status("T2 alpha-blend patch (r=1, no X)...")
  const t2 = await exec(IDS.A, at(rowA, 1) + patch(IDS.A, 128, 32, 64, 64, "r=1", solid(64, 64, [0, 255, 0, 128])))
  record("T2 a=f r=1 blend", `a=f,i=${IDS.A},r=1,x=128,y=32,s=64,v=64,f=32,m=1/0 (green a=128, default blend)`, t2.reps, "green-tinted (about 50% over grey) square right of the red one in A")

  // T3 two-frame ping-pong
  status("T3 new frame from frame 1 + a=a...")
  place(rowA, colB, "B: T3 frame2 = frame1 + blue, then a=a", base(IDS.B, 320, 160))
  const b0 = await exec(IDS.B, "") // flush the base transmission
  const t3f = await exec(IDS.B, at(rowA, colB) + patch(IDS.B, 224, 32, 64, 64, "c=1,X=1", solid(64, 64, [0, 0, 255, 255])))
  const t3a = await exec(IDS.B, `${ESC}_Ga=a,i=${IDS.B},c=2;${ESC}\\`)
  record(
    "T3 a=f c=1 + a=a c=2",
    `a=f,i=${IDS.B},c=1,x=224,y=32,s=64,v=64,f=32,X=1,m=1/0 (blue, new frame 2); then a=a,i=${IDS.B},c=2`,
    [...b0.reps.filter((r) => r.code !== "OK"), ...t3f.reps],
    "blue square inside grey box B (right side) after frame 2 becomes current",
    `; a=a reply: ${describe(t3a.reps).text}`,
  )

  // T4 repeat patch stress: a yellow square sweeping right, each patch also erases the previous position
  status("T4 30 patches, 30 ms apart...")
  place(rowC, 1, "C: T4 yellow square sweeps left to right", base(IDS.C, 320, 32))
  const c0 = await exec(IDS.C, "")
  const mark = replies.length
  const t4start = Date.now()
  for (let i = 0; i < 30; i++) {
    const x0 = i === 0 ? 0 : (i - 1) * 10
    const w = i === 0 ? 16 : 26
    const px = solid(w, 16, GREY)
    for (let y = 0; y < 16; y++)
      for (let x = 0; x < w; x++) if (x0 + x >= i * 10 && x0 + x < i * 10 + 16) px.set([255, 220, 0, 255], (y * w + x) * 4)
    out(at(rowC, 1) + patch(IDS.C, x0, 8, w, 16, "r=1,X=1", px))
    await sleep(30)
  }
  const sent = Date.now() - t4start
  await sync(1500)
  const t4 = replies.slice(mark).filter((r) => r.id === IDS.C)
  const ok4 = t4.filter((r) => r.code === "OK").length
  const bad4 = t4.find((r) => r.code !== "OK")
  rows.push({
    test: "T4 30x a=f r=1 X=1",
    sent: `a=f,i=${IDS.C},r=1,x=<0..290>,y=8,s=16..26,v=16,f=32,X=1 (30 patches, 30 ms apart)`,
    reply: `${ok4}/30 OK${bad4 ? `, error ${bad4.msg}` : ""}; sent in ${sent} ms, all replies after ${Date.now() - t4start} ms`,
    see: "yellow square moved live left to right (no flicker, no trail); final: one square at far right of C",
    status: bad4 ? bad4.code : ok4 > 0 ? "ok" : "none",
    err: bad4?.msg,
  })
  void c0

  // T5 patch through POSIX shared memory (t=s)
  status("T5 shm patch...")
  const red = solid(64, 64, [255, 0, 0, 255])
  const name = `/vxprobe-${process.pid}`
  const shmOk = await shmWrite(name, red).then(() => true, () => false)
  place(rowC, colB, "D: T5 patch via shm (t=s)", base(IDS.D, 320, 160))
  await exec(IDS.D, "")
  if (!shmOk) {
    rows.push({ test: "T5 a=f t=s", sent: "-", reply: "skipped (shm_open via bun:ffi unavailable)", see: "-", status: "skip" })
  } else {
    const ctrl = `a=f,i=${IDS.D},r=1,x=32,y=32,s=64,v=64,f=32,X=1,t=s,S=${red.length}`
    const t5 = await exec(IDS.D, at(rowC, colB) + `${ESC}_G${ctrl};${Buffer.from(name).toString("base64")}${ESC}\\`)
    record("T5 a=f t=s", `${ctrl};<base64 "${name}">`, t5.reps, "red square inside grey box D (left)")
  }

  // verdict
  const fRows = rows.filter((r) => r.test.includes("a=f") && r.status !== "skip")
  const errs = fRows.filter((r) => r.status !== "ok" && r.status !== "none")
  const oks = fRows.filter((r) => r.status === "ok")
  const verdict =
    errs.length > 0 && oks.length === 0
      ? `a=f NOT SUPPORTED (replied ${errs[0]?.err})`
      : errs.length > 0
        ? `a=f PARTIAL (OK: ${oks.map((r) => r.test.slice(0, 2)).join(",")}; errors: ${errs.map((r) => `${r.test.slice(0, 2)} ${r.err}`).join("; ")})`
        : oks.length > 0
          ? "a=f SUPPORTED"
          : "a=f UNKNOWN (no replies; judge visually)"
  const bar = `VERDICT: ${verdict}`
  status(bar)
  out(at(process.stdout.rows || 40, 1, `${ESC}[2K${nowait ? "(--no-wait)" : "Screenshot now. Press any key to finish (not Ctrl+C)..."}`))
  if (!nowait) {
    junk = ""
    await until(() => junk.length > 0 || (buf.length > 0 && !buf.startsWith(ESC + "_")), 10 * 60 * 1000)
  }
  cleanup()

  // summary (plain text, on the normal screen after the images were deleted)
  const lines = [
    "",
    "kitty-animation-probe summary",
    ...idLines.filter(Boolean),
    "",
    ...rows.flatMap((r) => [`${r.test.padEnd(22)} reply: ${r.reply}`, `${"".padEnd(22)} sent:  ${r.sent}`, `${"".padEnd(22)} SEE:   ${r.see}`]),
    "",
    bar,
    "Replies show what the terminal accepted; a reply of OK with no visible change would still mean it ignores the patch, so confirm the SEE lines visually.",
  ]
  console.log(lines.join("\n"))
  process.exit(verdict.includes("NOT SUPPORTED") || verdict.includes("PARTIAL") ? 1 : verdict.includes("UNKNOWN") ? 3 : 0)
}

await main()
