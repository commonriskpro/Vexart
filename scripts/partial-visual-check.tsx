/**
 * partial-visual-check.tsx — look at partial (dirty-region) emission in a REAL terminal.
 *
 * Why this exists: the capability probe edits an image that is never shown, so a terminal can
 * answer `OK` to it and still fail to repaint a displayed image after an in-place edit. A
 * program cannot observe what the terminal draws, so no automatic check can tell. Only a person
 * looking at the screen can. This scene makes the three failure modes obvious.
 *
 *   bun --conditions=browser scripts/partial-visual-check.tsx [--mode=partial|force|full] [--seconds=30]
 *
 *   --mode=partial  (default) the engine's default (VEXART_PARTIAL_EMIT unset or 1): patches after the
 *                   terminal answered the probe.
 *   --mode=force    VEXART_PARTIAL_EMIT=force: patches without the probe (see what a terminal that
 *                   cannot edit frames does).
 *   --mode=full     VEXART_PARTIAL_EMIT=0, the mode off: the reference to compare the screen with.
 *
 * Run it in the terminal you want to validate (Ghostty, Kitty, WezTerm; not over tmux). Press
 * q or ctrl+c to leave; it prints the mode's status and the frame counts when it exits.
 */

const arg = (name: string) => process.argv.find((value) => value.startsWith(`--${name}=`))?.slice(name.length + 3)
const mode = arg("mode") ?? "partial"
const seconds = Number(arg("seconds") ?? 0)
process.env.VEXART_PARTIAL_EMIT = mode === "full" ? "0" : mode === "force" ? "force" : "1"

const { createApp, createSignal, onCleanup, useTerminalDimensions, useAppTerminal } = await import("vexart")
const { partialEmitStatus } = await import("../packages/engine/src/ffi/partial-emit")

let lastStatus = "off"
let ticks = 0

function App() {
  const terminal = useAppTerminal()
  const dims = useTerminalDimensions(terminal)
  const [x, setX] = createSignal(0)
  const [count, setCount] = createSignal(0)
  const [status, setStatus] = createSignal("off")
  const track = () => Math.max(200, dims.width() - 120)
  // A box that bounces (a moving element: the old position must be erased), a counter (text that
  // changes in place) and a status line, all driven by one timer.
  const timer = setInterval(() => {
    ticks++
    setX((position) => {
      const next = position + 9
      return next > track() ? 0 : next
    })
    if (ticks % 3 === 0) setCount((value) => value + 1)
    if (ticks % 15 === 0) {
      lastStatus = partialEmitStatus(1n)
      setStatus(lastStatus)
    }
  }, 33)
  onCleanup(() => clearInterval(timer))

  const line = (text: string, color = 0xa3a3a3ff, size = 14) => <text color={color} fontSize={size}>{text}</text>
  return (
    <box width={dims.width()} height={dims.height()} backgroundColor={0x0b0b10ff} padding={24} direction="column" gap={14}>
      <text color={0xfafafaff} fontSize={22}>Partial emission: visual check</text>
      {line(`mode requested: ${mode}    status: ${status()}    (armed = patches are being sent)`, 0x4eaed0ff)}

      <box width="100%" height={70} backgroundColor={0x18181bff} cornerRadius={12}>
        <box floating="parent" floatOffset={{ x: x() + 10, y: 10 }} width={50} height={50} cornerRadius={10} backgroundColor={0xf59e0bff} shadow={{ x: 0, y: 4, blur: 16, color: 0x000000b0 }} />
      </box>

      <box direction="row" gap={18} alignY="center">
        <box width={170} height={64} backgroundColor={0x1e293bff} cornerRadius={12} padding={14}>
          <text color={0xf8fafcff} fontSize={30}>{String(count())}</text>
        </box>
        <box width={200} height={64} focusable backgroundColor={0x262626ff} cornerRadius={12} padding={20}
          hoverStyle={{ backgroundColor: 0x16a34aff, glow: { radius: 26, color: 0x22c55eff, intensity: 70 } }}>
          <text color={0xfafafaff} fontSize={16}>Hover me</text>
        </box>
      </box>

      <box direction="column" gap={4} backgroundColor={0x111118ff} cornerRadius={12} padding={16}>
        {line("CORRECT: the amber box glides left to right and wraps, with a clean background behind it;", 0x86efacff)}
        {line("the counter above counts up (digits never overlap); Hover me turns green with a soft glow and back.", 0x86efacff)}
        {line("FROZEN: the picture stops changing while the status says armed (the terminal accepted the edits but does not redraw).", 0xfca5a5ff)}
        {line("STALE: amber ghosts stay behind the box, old counter digits show through new ones, the glow never fully clears.", 0xfca5a5ff)}
        {line("Compare with --mode=full (same scene, whole frames). If partial differs from full, report it and do not use the mode.", 0xfde68aff)}
      </box>
      {line("q or ctrl+c to leave", 0x6b7280ff, 12)}
    </box>
  )
}

// createApp's quit keys call process.exit: report from the exit event, after the terminal is restored.
process.on("exit", () => console.log(`partial-visual-check: mode=${mode} final status=${lastStatus} ticks=${ticks}`))
const app = await createApp(() => <App />, { quit: ["q", "ctrl+c"] })
if (seconds > 0) {
  setTimeout(() => {
    app.destroy()
    process.exit(0)
  }, seconds * 1000)
}
