/**
 * Bun preload plugin for Vexart consumers.
 *
 * Transforms .tsx/.jsx files through babel-preset-solid with
 * { generate: "universal", moduleName: "vexart/jsx-runtime" }.
 *
 * Transformed output is cached on disk (see jsx-transform.ts).
 *
 * Setup in your bunfig.toml:
 *   preload = ["vexart/solid-plugin"]
 */

import { plugin } from "bun"
import { createJsxTransform } from "./jsx-transform.ts"

const transform = createJsxTransform({ moduleName: "vexart/jsx-runtime", sourceMaps: "inline" })

plugin({
  name: "vexart-solid-jsx",
  setup(build) {
    // Babel is loaded lazily, only for files missing from the on-disk cache
    // (VEXART_JSX_CACHE=0 disables it, VEXART_JSX_CACHE=<dir> relocates it).
    build.onLoad({ filter: /\.[jt]sx$/ }, (args) => ({
      contents: transform(args.path).code,
      loader: "js",
    }))
  },
})
