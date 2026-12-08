import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { createJsxTransform, prune, resolveJsxCacheDir } from "./jsx-transform"

const MODULE = resolve(import.meta.dir, "jsx-transform.ts")
const SOURCE = `import type { JSX } from "solid-js"\nexport function View(props: { n: number }): JSX.Element {\n  return <box width={props.n}><text>{props.n}</text></box>\n}\n`
const base = { moduleName: "vexart/jsx-runtime", sourceMaps: "inline" as const }

let root = ""
let src = ""
let cache = ""

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "vexart-jsx-cache-"))
  src = join(root, "view.tsx")
  cache = join(root, "cache")
  writeFileSync(src, SOURCE)
})

afterEach(() => {
  rmSync(root, { recursive: true, force: true })
})

const entries = (dir = cache) => (existsSync(dir) ? readdirSync(dir).filter((name) => name.endsWith(".js")) : [])

describe("jsx transform cache", () => {
  test("hit returns the exact bytes the first transform produced", () => {
    const transform = createJsxTransform({ ...base, cacheDir: cache })
    const first = transform(src)
    const second = createJsxTransform({ ...base, cacheDir: cache })(src)

    expect(first.cached).toBe(false)
    expect(second.cached).toBe(true)
    expect(second.code).toBe(first.code)
    expect(first.code).toContain("vexart/jsx-runtime")
    expect(first.code).toContain("sourceMappingURL=data:application/json")
  })

  test("cached output equals the uncached transform", () => {
    const off = createJsxTransform({ ...base, cacheDir: false })(src)
    createJsxTransform({ ...base, cacheDir: cache })(src)
    const hit = createJsxTransform({ ...base, cacheDir: cache })(src)

    expect(off.cached).toBe(false)
    expect(hit.cached).toBe(true)
    expect(hit.code).toBe(off.code)
    expect(entries()).toHaveLength(1)
  })

  test("source, path, moduleName and sourceMaps changes all miss", () => {
    createJsxTransform({ ...base, cacheDir: cache })(src)
    const copy = join(root, "other.tsx")
    writeFileSync(copy, SOURCE)

    expect(createJsxTransform({ ...base, cacheDir: cache })(copy).cached).toBe(false)
    expect(createJsxTransform({ ...base, moduleName: "@vexart/engine/jsx-runtime", cacheDir: cache })(src).cached).toBe(false)
    expect(createJsxTransform({ ...base, sourceMaps: false, cacheDir: cache })(src).cached).toBe(false)
    writeFileSync(src, SOURCE + "\n// edit\n")
    const edited = createJsxTransform({ ...base, cacheDir: cache })(src)
    expect(edited.cached).toBe(false)
    expect(createJsxTransform({ ...base, cacheDir: cache })(src).code).toBe(edited.code)
    expect(entries()).toHaveLength(5)
  })

  test("a toolchain version change misses", () => {
    const project = join(root, "project")
    const modules = join(project, "node_modules")
    const repo = resolve(import.meta.dir, "../../../..", "node_modules")
    mkdirSync(modules, { recursive: true })
    symlinkSync(join(repo, "@babel"), join(modules, "@babel"))
    // babel-preset-solid: same files, but an editable package.json.
    const preset = join(modules, "babel-preset-solid")
    mkdirSync(preset)
    readdirSync(join(repo, "babel-preset-solid")).filter((name) => name !== "package.json").forEach((name) => symlinkSync(join(repo, "babel-preset-solid", name), join(preset, name)))
    const meta = JSON.parse(readFileSync(join(repo, "babel-preset-solid", "package.json"), "utf8")) as { version: string }
    const write = (version: string) => writeFileSync(join(preset, "package.json"), JSON.stringify({ ...meta, version }))
    const cwd = process.cwd()
    process.chdir(project)
    try {
      write("1.9.0")
      expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(false)
      expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(true)
      write("1.9.1")
      expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(false)
      expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(true)
      write("1.9.0")
      expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(true)
    } finally {
      process.chdir(cwd)
    }
    expect(entries()).toHaveLength(2)
  })

  test("corrupted entries are misses and get rewritten", () => {
    const good = createJsxTransform({ ...base, cacheDir: cache })(src).code
    const file = join(cache, entries()[0]!)
    const original = readFileSync(file, "utf8")
    const damages: Array<(text: string) => string> = [
      (text) => text.slice(0, text.length - 7),
      (text) => text.slice(0, -3) + "zzz",
      (text) => "garbage without header",
      () => "",
      (text) => text + "extra",
      (text) => text.slice(text.indexOf("\n") + 1),
    ]
    damages.forEach((damage) => {
      writeFileSync(file, damage(original))
      const result = createJsxTransform({ ...base, cacheDir: cache })(src)
      expect(result.cached).toBe(false)
      expect(result.code).toBe(good)
      expect(readFileSync(file, "utf8")).toBe(original)
      expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(true)
    })
  })

  test("concurrent processes converge on one valid entry", async () => {
    const script = `const { createJsxTransform } = await import(${JSON.stringify(MODULE)});` +
      `const r = createJsxTransform({ moduleName: "vexart/jsx-runtime", sourceMaps: "inline", cacheDir: ${JSON.stringify(cache)} })(${JSON.stringify(src)});` +
      `process.stdout.write(Bun.hash(r.code).toString(16))`
    const run = () => Bun.spawn(["bun", "-e", script], { cwd: process.cwd(), stdout: "pipe", stderr: "pipe" })
    const procs = Array.from({ length: 8 }, run)
    const outs = await Promise.all(procs.map(async (proc) => ({ out: await new Response(proc.stdout).text(), code: await proc.exited })))

    expect(outs.every((o) => o.code === 0)).toBe(true)
    expect(new Set(outs.map((o) => o.out)).size).toBe(1)
    expect(readdirSync(cache).filter((name) => name.endsWith(".tmp"))).toEqual([])
    expect(entries()).toHaveLength(1)
    expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(true)
  })

  test("a fully cached run never loads @babel/core", async () => {
    createJsxTransform({ ...base, cacheDir: cache })(src)
    const script = `const { createJsxTransform } = await import(${JSON.stringify(MODULE)});` +
      `const r = createJsxTransform({ moduleName: "vexart/jsx-runtime", sourceMaps: "inline", cacheDir: ${JSON.stringify(cache)} })(${JSON.stringify(src)});` +
      `process.stdout.write(JSON.stringify({ cached: r.cached, babel: Object.keys(require.cache).some((k) => k.includes("@babel/core")) }))`
    const proc = Bun.spawn(["bun", "-e", script], { cwd: process.cwd(), stdout: "pipe", stderr: "pipe" })
    const out = JSON.parse(await new Response(proc.stdout).text()) as { cached: boolean; babel: boolean }
    await proc.exited

    expect(out).toEqual({ cached: true, babel: false })
  })

  test("projects with a Babel config bypass the cache", () => {
    const project = join(root, "project")
    mkdirSync(project)
    writeFileSync(join(project, ".babelrc.json"), "{}")
    writeFileSync(join(project, "package.json"), "{}")
    const file = join(project, "view.tsx")
    writeFileSync(file, SOURCE)

    expect(createJsxTransform({ ...base, cacheDir: cache })(file).cached).toBe(false)
    expect(createJsxTransform({ ...base, cacheDir: cache })(file).cached).toBe(false)
    expect(entries()).toHaveLength(0)
  })

  test("an unwritable cache location degrades to uncached output", () => {
    const blocker = join(root, "blocker")
    writeFileSync(blocker, "not a directory")
    const transform = createJsxTransform({ ...base, cacheDir: join(blocker, "cache") })

    expect(transform(src).code).toBe(createJsxTransform({ ...base, cacheDir: false })(src).code)
    expect(transform(src).cached).toBe(false)
  })

  test("VEXART_JSX_CACHE disables or relocates the cache", () => {
    const saved = process.env.VEXART_JSX_CACHE
    try {
      process.env.VEXART_JSX_CACHE = "0"
      expect(resolveJsxCacheDir()).toBeUndefined()
      process.env.VEXART_JSX_CACHE = "off"
      expect(resolveJsxCacheDir()).toBeUndefined()
      process.env.VEXART_JSX_CACHE = cache
      expect(resolveJsxCacheDir()).toBe(cache)
      expect(createJsxTransform(base)(src).cached).toBe(false)
      expect(entries()).toHaveLength(1)
      delete process.env.VEXART_JSX_CACHE
      expect(resolveJsxCacheDir()?.endsWith(join("node_modules", ".cache", "vexart-jsx"))).toBe(true)
      expect(resolveJsxCacheDir(false)).toBeUndefined()
    } finally {
      if (saved === undefined) delete process.env.VEXART_JSX_CACHE
      else process.env.VEXART_JSX_CACHE = saved
    }
  })
})

describe("jsx transform cache pruning", () => {
  const limits = { maxAge: 10_000, maxBytes: 100, target: 50, every: 1000 }
  const seed = (name: string, size: number, mtime: number) => {
    const file = join(cache, name)
    writeFileSync(file, "x".repeat(size))
    utimesSync(file, new Date(mtime), new Date(mtime))
  }

  test("drops entries unused past the max age and stale temp files", () => {
    mkdirSync(cache)
    const now = 1_000_000_000_000
    seed("old.js", 10, now - 20_000)
    seed("fresh.js", 10, now - 1_000)
    seed("stale.1.tmp", 5, now - 2 * 24 * 60 * 60 * 1000)
    seed("racing.2.tmp", 5, now - 1_000)

    expect(prune(cache, now, limits)).toBe(true)
    expect(readdirSync(cache).sort()).toEqual([".pruned", "fresh.js", "racing.2.tmp"])
  })

  test("enforces the size cap oldest-first down to the target", () => {
    mkdirSync(cache)
    const now = 1_000_000_000_000
    seed("a.js", 40, now - 4000)
    seed("b.js", 40, now - 3000)
    seed("c.js", 40, now - 2000)
    seed("d.js", 40, now - 1000)

    prune(cache, now, limits)
    expect(readdirSync(cache).filter((name) => name.endsWith(".js")).sort()).toEqual(["d.js"])
  })

  test("runs at most once per interval", () => {
    mkdirSync(cache)
    const now = Date.now()
    expect(prune(cache, now, limits)).toBe(true)
    seed("old.js", 10, now - 20_000)
    expect(prune(cache, now + 10, limits)).toBe(false)
    expect(existsSync(join(cache, "old.js"))).toBe(true)
    expect(prune(cache, now + 5000, limits)).toBe(true)
    expect(existsSync(join(cache, "old.js"))).toBe(false)
  })

  test("hits refresh the last-used time of old entries", () => {
    createJsxTransform({ ...base, cacheDir: cache })(src)
    const file = join(cache, entries()[0]!)
    const old = new Date(Date.now() - 3 * 24 * 60 * 60 * 1000)
    utimesSync(file, old, old)

    expect(createJsxTransform({ ...base, cacheDir: cache })(src).cached).toBe(true)
    expect(Date.now() - statSync(file).mtimeMs).toBeLessThan(60_000)
  })
})

describe("repo-wide equivalence", () => {
  test("every .tsx under packages/ and examples/ is byte-identical cached vs uncached", async () => {
    const repo = resolve(import.meta.dir, "../../../..")
    const files = (await Promise.all(["packages", "examples"].map((dir) => Array.fromAsync(new Bun.Glob("**/*.tsx").scan({ cwd: join(repo, dir), absolute: true }))))).flat()
      .filter((file) => !file.includes("node_modules"))
    expect(files.length).toBeGreaterThan(20)
    const uncached = createJsxTransform({ ...base, cacheDir: false })
    const writer = createJsxTransform({ ...base, cacheDir: cache })
    const reader = createJsxTransform({ ...base, cacheDir: cache })
    const mismatches = files.filter((file) => {
      const expected = uncached(file).code
      const written = writer(file)
      const read = reader(file)
      return written.cached || !read.cached || written.code !== expected || read.code !== expected
    })
    expect(mismatches).toEqual([])
  })
})
