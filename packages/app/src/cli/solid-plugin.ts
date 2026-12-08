import { createJsxTransform } from "./jsx-transform"

/**
 * Transform consumer JSX to Solid's universal renderer for `vexart build`.
 *
 * The published package owns the `vexart/engine` entry point, so generated
 * code uses the same engine module as the unified `vexart` barrel.
 */
export const solidJsxPlugin: Bun.BunPlugin = {
  name: "vexart-solid-jsx",
  target: "bun",
  setup(build) {
    const transform = createJsxTransform({ moduleName: "vexart/jsx-runtime", sourceMaps: "inline" })
    build.onLoad({ filter: /\.[jt]sx$/ }, ({ path }) => ({ contents: transform(path).code, loader: "js" }))
  },
}
