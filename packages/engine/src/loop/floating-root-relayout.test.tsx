import { expect, test } from "bun:test"
import { createSignal, Show } from "solid-js"
import { renderToBufferAfterInteractions } from "../testing/render-to-buffer"

// A root-floating overlay sized in percent must resolve against the viewport
// every frame. Content that appears inside it later (a toast, for instance)
// relays it out through its padded parent first; the viewport pass that
// follows must not be skipped as "unchanged".
test("a root-floating overlay keeps its viewport size when its content changes", async () => {
  const layouts: Record<string, { x: number; y: number; width: number; height: number }> = {}
  const [shown, setShown] = createSignal(false)
  await renderToBufferAfterInteractions(
    () => (
      <box width={640} height={360} backgroundColor={0x09090bff} padding={24} direction="column" gap={16}>
        <text color={0xffffffff}>content</text>
        <box ref={(h: any) => { layouts.overlay = h.layout }} layer floating="root" width="100%" height="100%" alignX="right" alignY="bottom" padding={16}>
          <box width="fit" direction="column">
            <Show when={shown()}>
              <box ref={(h: any) => { layouts.leaf = h.layout }} width={64} height={41} backgroundColor={0xff0000ff} />
            </Show>
          </box>
        </box>
      </box>
    ),
    640,
    360,
    async ({ frame }) => {
      setShown(true)
      await frame()
      await frame()
    },
    2,
  )
  expect(layouts.overlay).toMatchObject({ x: 0, y: 0, width: 640, height: 360 })
  expect(layouts.leaf).toMatchObject({ x: 640 - 16 - 64, y: 360 - 16 - 41 })
})
