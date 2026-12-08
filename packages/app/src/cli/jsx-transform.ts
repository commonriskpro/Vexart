/**
 * Cached Solid-universal JSX transform shared by every Vexart Bun plugin
 * (workspace preload, published preload, `vexart build`, `build:dist`).
 *
 * The transform itself is Babel (`babel-preset-solid` universal + TypeScript
 * preset). Babel costs ~100 ms to load/initialise and ~5 ms per file, and the
 * same unchanged files used to be re-transformed on every start. Results are
 * therefore persisted on disk, content-addressed, and Babel is only loaded
 * on the first cache miss.
 *
 * Safety model: an entry is addressed by a SHA-256 over everything the output
 * depends on (see `fingerprint` and `entryKey`), so a change in source, path,
 * options or any Babel/preset package version produces a different key and can
 * never be served stale. Entries carry a length+checksum header; anything that
 * fails verification is a miss and is rewritten.
 *
 * Cache location:
 * - `VEXART_JSX_CACHE=0|off|false|disable` turns the cache off.
 * - `VEXART_JSX_CACHE=<dir>` relocates it.
 * - otherwise `<project>/node_modules/.cache/vexart-jsx` (project = nearest
 *   ancestor of the cwd that has a `node_modules`), else the OS cache dir.
 *
 * The cache is best-effort: an unwritable directory degrades to "always miss",
 * it never changes the transformed output.
 */

import { mkdirSync, readFileSync, readdirSync, realpathSync, renameSync, statSync, unlinkSync, utimesSync, writeFileSync, existsSync } from "node:fs"
import { homedir } from "node:os"
import { dirname, join } from "node:path"

type BabelModule = {
  transformSync: (source: string, options: Record<string, unknown>) => { code?: string | null } | null
}

export type JsxTransformOptions = {
  /** `moduleName` handed to babel-preset-solid (`vexart/jsx-runtime`, ...). */
  moduleName: string
  /** `"inline"` appends an inline source map; `false` omits `sourceMaps`. */
  sourceMaps: "inline" | false
  /** Override the cache directory; `false` disables the cache. Default: env/auto. */
  cacheDir?: string | false
}

export type JsxTransformResult = { code: string; cached: boolean }

/** Bump when the cache entry layout or the options passed to Babel change. */
const FORMAT = 1
const HEADER = "vexart-jsx-cache"
const PRUNE_MARKER = ".pruned"
const DAY = 24 * 60 * 60 * 1000
const MAX_AGE = 30 * DAY
const MAX_BYTES = 64 * 1024 * 1024
const PRUNE_TARGET = 48 * 1024 * 1024
const TOUCH_AFTER = DAY
const PRUNE_EVERY = DAY

const ROOT_CONFIGS = ["babel.config.js", "babel.config.cjs", "babel.config.mjs", "babel.config.cts", "babel.config.mts", "babel.config.json"]
const RC_CONFIGS = [".babelrc", ".babelrc.js", ".babelrc.cjs", ".babelrc.mjs", ".babelrc.cts", ".babelrc.json"]

function read(path: string) {
  try {
    return readFileSync(path, "utf8")
  } catch {
    return undefined
  }
}

/**
 * name@version of Babel, the presets and their whole `dependencies` closure,
 * resolved the way Node resolution would (nearest node_modules, following
 * symlinks into the package store). `babel-plugin-jsx-dom-expressions` and the
 * TypeScript plugin shape the output, so a transitive bump must invalidate.
 */
function fingerprint(corePaths: string, presetPaths: string) {
  const seen = new Set<string>()
  const found: string[] = []
  const walk = (name: string, from: string) => {
    const hit = (() => {
      for (let dir = from; ; dir = dirname(dir)) {
        const pkg = join(dir, "node_modules", name)
        const text = read(join(pkg, "package.json"))
        if (text !== undefined) return { pkg, text }
        if (dirname(dir) === dir) return undefined
      }
    })()
    if (!hit) return
    const real = realpathSync(hit.pkg)
    if (seen.has(real)) return
    seen.add(real)
    const meta = JSON.parse(hit.text) as { name?: string; version?: string; dependencies?: Record<string, string> }
    found.push(`${meta.name}@${meta.version}`)
    Object.keys(meta.dependencies ?? {}).forEach((dep) => walk(dep, real))
  }
  walk("@babel/core", corePaths)
  walk("babel-preset-solid", presetPaths)
  walk("@babel/preset-typescript", presetPaths)
  return found.sort().join(",")
}

function osCacheDir() {
  if (process.platform === "darwin") return join(homedir(), "Library", "Caches", "vexart", "jsx")
  if (process.platform === "win32") return join(process.env.LOCALAPPDATA ?? join(homedir(), "AppData", "Local"), "vexart", "jsx")
  return join(process.env.XDG_CACHE_HOME ?? join(homedir(), ".cache"), "vexart", "jsx")
}

/** Resolve the cache directory from options/env; `undefined` means disabled. */
export function resolveJsxCacheDir(override?: string | false) {
  if (override === false) return undefined
  if (override) return override
  const env = process.env.VEXART_JSX_CACHE
  if (env && ["0", "off", "false", "disable", "disabled"].includes(env.toLowerCase())) return undefined
  if (env) return env
  for (let dir = process.cwd(); ; dir = dirname(dir)) {
    if (existsSync(join(dir, "node_modules"))) return join(dir, "node_modules", ".cache", "vexart-jsx")
    if (dirname(dir) === dir) return osCacheDir()
  }
}

/**
 * Create a transformer. Babel and the toolchain fingerprint are loaded lazily:
 * a run where every file hits the cache never imports `@babel/core`.
 */
export function createJsxTransform(options: JsxTransformOptions) {
  const dir = resolveJsxCacheDir(options.cacheDir)
  const moduleDir = import.meta.dir
  const babelConfigDirs = new Map<string, boolean>()
  let babel: BabelModule | undefined
  let toolchain: string | undefined
  let usable = dir !== undefined

  const optionsKey = JSON.stringify({ moduleName: options.moduleName, sourceMaps: options.sourceMaps, typescript: { onlyRemoveTypeImports: true } })

  const transform = (path: string, source: string) => {
    babel ??= require("@babel/core") as BabelModule
    const result = babel.transformSync(source, {
      filename: path,
      presets: [
        ["babel-preset-solid", { generate: "universal", moduleName: options.moduleName }],
        ["@babel/preset-typescript", { onlyRemoveTypeImports: true }],
      ],
      ...(options.sourceMaps ? { sourceMaps: options.sourceMaps } : {}),
    })
    return result?.code
  }

  // A Babel config file (babel.config.*, .babelrc*, package.json#babel) can
  // change the output in ways the key does not capture, so such projects keep
  // the uncached behaviour instead of risking a stale entry.
  const hasBabelConfig = (path: string) => {
    const root = process.cwd()
    const rootHit = babelConfigDirs.get(root) ?? ROOT_CONFIGS.some((name) => existsSync(join(root, name)))
    babelConfigDirs.set(root, rootHit)
    if (rootHit) return true
    const visited: string[] = []
    const settle = (hit: boolean) => {
      visited.forEach((visit) => babelConfigDirs.set(visit, hit))
      return hit
    }
    for (let current = dirname(path); ; current = dirname(current)) {
      const known = babelConfigDirs.get(current)
      if (known !== undefined) return settle(known)
      visited.push(current)
      const pkg = read(join(current, "package.json"))
      const hit = RC_CONFIGS.some((name) => existsSync(join(current, name))) || (pkg !== undefined && "babel" in (JSON.parse(pkg) as object))
      if (hit) return settle(true)
      // .babelrc lookup stops at the nearest package.json.
      if (pkg !== undefined || dirname(current) === current) return settle(false)
    }
  }

  const entryKey = (path: string, source: string) => {
    toolchain ??= fingerprint(moduleDir, process.cwd())
    return new Bun.CryptoHasher("sha256")
      .update(`${HEADER}\0${FORMAT}\0${optionsKey}\0${toolchain}\0${path}\0`)
      .update(source)
      .digest("hex")
  }

  const lookup = (file: string) => {
    const text = read(file)
    if (text === undefined) return undefined
    const split = text.indexOf("\n")
    if (split < 0) return undefined
    const header = text.slice(0, split).split(" ")
    const body = text.slice(split + 1)
    const valid = header[0] === HEADER && header[1] === String(FORMAT) && header[2] === String(Buffer.byteLength(body)) && header[3] === Bun.hash(body).toString(16)
    if (!valid) return undefined
    return body
  }

  const touch = (file: string) => {
    try {
      if (Date.now() - statSync(file).mtimeMs > TOUCH_AFTER) utimesSync(file, new Date(), new Date())
    } catch {
      // Entry pruned concurrently or read-only cache: the hit is still valid.
    }
  }

  const store = (file: string, body: string) => {
    const tmp = `${file}.${process.pid}.${Math.random().toString(36).slice(2)}.tmp`
    mkdirSync(dirname(file), { recursive: true })
    try {
      writeFileSync(tmp, `${HEADER} ${FORMAT} ${Buffer.byteLength(body)} ${Bun.hash(body).toString(16)}\n${body}`)
      renameSync(tmp, file)
    } catch (error) {
      rmQuiet(tmp)
      throw error
    }
  }

  return (path: string, source: string = readFileSync(path, "utf8")): JsxTransformResult => {
    const caching = usable && dir !== undefined && !hasBabelConfig(path)
    const file = caching ? join(dir!, `${entryKey(path, source)}.js`) : undefined
    if (file) {
      const hit = lookup(file)
      if (hit !== undefined) {
        // Refresh "last used" at most once a day so pruning is LRU-ish
        // without a syscall per hit.
        touch(file)
        return { code: hit, cached: true }
      }
    }
    const code = transform(path, source)
    if (code === null || code === undefined) return { code: source, cached: false }
    if (file) {
      try {
        store(file, code)
        prune(dir!)
      } catch {
        // Read-only or full disk: run uncached for the rest of the process.
        usable = false
      }
    }
    return { code, cached: false }
  }
}

function rmQuiet(file: string) {
  try {
    unlinkSync(file)
  } catch {
    // Already removed by a concurrent process.
  }
}

/**
 * Bound cache growth. Runs after a write (the only way the cache grows) and at
 * most once per day: drops entries unused for 30 days, then oldest-first until
 * the directory is under the size cap. Safe against concurrent processes:
 * removing an entry another process is reading just makes it a miss.
 */
export function prune(dir: string, now = Date.now(), limits = { maxAge: MAX_AGE, maxBytes: MAX_BYTES, target: PRUNE_TARGET, every: PRUNE_EVERY }) {
  const marker = join(dir, PRUNE_MARKER)
  const last = (() => {
    try {
      return statSync(marker).mtimeMs
    } catch {
      return 0
    }
  })()
  if (now - last < limits.every) return false
  writeFileSync(marker, "")
  const entries = readdirSync(dir)
    .filter((name) => name.endsWith(".js") || name.endsWith(".tmp"))
    .flatMap((name) => {
      try {
        const info = statSync(join(dir, name))
        return [{ name, mtime: info.mtimeMs, size: info.size }]
      } catch {
        return []
      }
    })
  const expired = entries.filter((entry) => now - entry.mtime > (entry.name.endsWith(".tmp") ? DAY : limits.maxAge))
  expired.forEach((entry) => rmQuiet(join(dir, entry.name)))
  const left = entries.filter((entry) => !expired.includes(entry)).sort((a, b) => a.mtime - b.mtime)
  const total = left.reduce((sum, entry) => sum + entry.size, 0)
  if (total <= limits.maxBytes) return true
  left.reduce((size, entry) => {
    if (size <= limits.target) return size
    rmQuiet(join(dir, entry.name))
    return size - entry.size
  }, total)
  return true
}
