//! `vexart doctor`: what this terminal, this machine and this build of the engine can do, for
//! bug reports.
//!
//! Three kinds of evidence, kept apart in the report: what the environment says (the frontend's
//! own inference, `vexart_rs::framework::terminal`), what the terminal answers when asked (live
//! probes, only on a real terminal), and what the engine finds on this machine (GPU adapter,
//! shared memory). A terminal that never answers shows as "no answer", which is also what a
//! terminal that lacks the feature looks like, so the report says so.

use std::io::Write;
use std::time::Duration;
use vexart_core::{Color, Context, ContextConfig, LoadMode, PartialEmit, PartialStatus, ShmMode};
use vexart_rs::framework::terminal::{infer_caps, process_env, Caps, Transmission};

pub const USAGE: &str = "\
Usage: vexart doctor [--no-probe] [--timeout <ms>]

Report what Vexart finds: the terminal as the environment describes it, what the terminal answers
to live queries (Kitty graphics, the partial-emission probe, SGR-pixel mouse), shared memory, and
the GPU adapter. Paste the output into a bug report.

  --no-probe        do not query the terminal (the environment and the machine only)
  --timeout <ms>    how long to wait for the terminal's answers (default 1000; raise it over SSH)

Exit status 1 when something Vexart needs is missing (no GPU, no shared memory, a terminal that
answered the graphics query with an error).
";

/// A reply to a query the terminal may never answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Probe {
    Yes(String),
    No(String),
    Skipped(String),
}

impl Probe {
    fn text(&self) -> String {
        match self {
            Probe::Yes(detail) if detail.is_empty() => "yes".into(),
            Probe::Yes(detail) => format!("yes ({detail})"),
            Probe::No(detail) => format!("no ({detail})"),
            Probe::Skipped(why) => format!("skipped ({why})"),
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let (mut probe, mut timeout) = (true, 1000i32);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--no-probe" => probe = false,
            "--timeout" => match it.next().and_then(|v| v.parse().ok()) {
                Some(ms) => timeout = ms,
                None => return usage_error("--timeout needs a number of milliseconds"),
            },
            other => return usage_error(&format!("unknown option {other}")),
        }
    }
    let mut report = Report::default();
    let env = |name: &str| process_env(name);
    let caps = infer_caps(&env);
    environment_section(&mut report, &caps);

    let interactive = unsafe { libc::isatty(0) == 1 && libc::isatty(1) == 1 };
    let skip = if !probe {
        Some("--no-probe")
    } else if !interactive {
        Some("not a terminal")
    } else {
        None
    };

    // The GPU comes first: the partial-emission probe needs the engine's context.
    let mut context = Context::new(ContextConfig {
        partial_emit: Some(PartialEmit::default()),
        ..ContextConfig::default()
    });

    report.heading("Live probes (answers from the terminal)");
    let live = match skip {
        Some(why) => {
            let skipped = Probe::Skipped(why.into());
            report.row("kitty graphics", skipped.text());
            report.row("partial emission", skipped.text());
            report.row("sgr-pixel mouse", skipped.text());
            None
        }
        None => Some(probe_terminal(&mut report, context.as_mut().ok(), Duration::from_millis(timeout.max(1) as u64))),
    };
    if let Some(Probe::No(_)) = &live {
        report.problem();
    }

    report.heading("Engine (this machine)");
    match &context {
        Ok(ctx) => match ctx.gpu_info() {
            Some(info) => {
                let driver = if info.driver.is_empty() { String::new() } else { format!(", driver {}", info.driver) };
                report.row("gpu", format!("{} ({}, {}{driver})", info.name, info.backend, info.device_type));
            }
            None => report.row("gpu", "not initialised"),
        },
        Err(error) => {
            report.row("gpu", format!("NO: {error}"));
            report.problem();
        }
    }
    match shared_memory() {
        Ok(()) => report.row("shared memory", "ok (a segment can be created, mapped and unlinked)"),
        Err(error) => {
            report.row("shared memory", format!("NO: {error}; frames go through the direct transport"));
            report.problem();
        }
    }

    let problems = report.problems;
    print!("{}", report.text);
    if problems == 0 {
        println!("\nNo problems found.");
        0
    } else {
        println!("\n{problems} problem(s) found: the lines marked NO or `no` above.");
        1
    }
}

fn usage_error(message: &str) -> i32 {
    eprintln!("vexart doctor: {message}\n\n{USAGE}");
    2
}

#[derive(Default)]
struct Report {
    text: String,
    problems: u32,
}

impl Report {
    fn heading(&mut self, title: &str) {
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(title);
        self.text.push('\n');
    }

    fn row(&mut self, label: &str, value: impl AsRef<str>) {
        self.text.push_str(&format!("  {label:<18} {}\n", value.as_ref()));
    }

    fn problem(&mut self) {
        self.problems += 1;
    }
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn environment_section(report: &mut Report, caps: &Caps) {
    report.heading(&format!("vexart {} on {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
    report.heading("Terminal (inferred from the environment)");
    let var = |name: &str| process_env(name).unwrap_or_else(|| "(unset)".into());
    report.row("TERM", var("TERM"));
    report.row("TERM_PROGRAM", var("TERM_PROGRAM"));
    report.row("emulator", format!("{:?}", caps.kind));
    report.row("multiplexer", if caps.tmux { format!("tmux (terminal behind it: {:?})", caps.parent.unwrap_or(caps.kind)) } else { "none".into() });
    let remote = vexart_rs::framework::terminal::is_remote(&|n| process_env(n));
    report.row("session", if remote { "remote (SSH): shared memory cannot reach the terminal" } else { "local" });
    match vexart_rs::term::size() {
        Some(size) if size.px_width > 0 => report.row("size", format!("{}x{} cells, {}x{} px", size.cols, size.rows, size.px_width, size.px_height)),
        Some(size) => report.row("size", format!("{}x{} cells, pixel size not reported", size.cols, size.rows)),
        None => report.row("size", "unknown (not a terminal)"),
    }
    report.row(
        "expects",
        format!(
            "kitty graphics {}, placeholders {}, kitty keyboard {}, sgr-pixel mouse {}, truecolor {}, sixel {}",
            yes_no(caps.kitty_graphics),
            yes_no(caps.kitty_placeholder),
            yes_no(caps.kitty_keyboard),
            yes_no(caps.mouse_pixel),
            yes_no(caps.truecolor),
            yes_no(caps.sixel)
        ),
    );
    report.row("transport", match caps.transmission {
        Transmission::Shm => "shared memory (local terminal with graphics)",
        Transmission::Direct => "direct (base64 in the escape stream)",
    });
}

/// A segment the way the engine makes one for a frame: create, fill, map, unlink.
fn shared_memory() -> Result<(), String> {
    let mut ctx = Context::new(ContextConfig { gpu: vexart_core::Gpu::Lazy, ..ContextConfig::default() }).map_err(|e| e.to_string())?;
    let name = format!("/vx-doctor-{:x}", std::process::id());
    let handle = ctx.shm_prepare(name.as_bytes(), &[0u8; 64], ShmMode::OWNER_ONLY).map_err(|e| e.to_string())?;
    ctx.shm_release(handle, true).map_err(|e| e.to_string())
}

/// Puts the terminal in raw mode and back, so replies are readable and not echoed.
struct Raw(libc::termios);

impl Raw {
    fn enter() -> Option<Raw> {
        // SAFETY: plain termios calls on stdin, which is a terminal here.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) != 0 {
                return None;
            }
            let saved = Raw(t);
            libc::cfmakeraw(&mut t);
            (libc::tcsetattr(0, libc::TCSANOW, &t) == 0).then_some(saved)
        }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: restoring what `enter` read.
        unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &self.0) };
    }
}

/// Ask `query` and a status request (`ESC [ 5 n`); a terminal answers in order, so everything it
/// has to say about `query` arrives before the status reply, and its absence there is a "no".
/// `None` when even the status request got no answer (the terminal is not answering at all).
fn ask(query: &[u8], timeout: Duration) -> Option<Vec<u8>> {
    let mut out = std::io::stdout();
    out.write_all(query).ok()?;
    let mut input = Vec::new();
    vexart_rs::term::dsr_roundtrip_observing(timeout.as_millis() as i32, &mut input).then_some(input)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The decimal after `prefix` in `hay`, for replies such as `ESC [ ? 1016 ; 2 $ y`.
fn number_after(hay: &[u8], prefix: &[u8]) -> Option<u32> {
    let at = hay.windows(prefix.len()).position(|w| w == prefix)? + prefix.len();
    let digits = hay[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    std::str::from_utf8(&hay[at..at + digits]).ok()?.parse().ok()
}

/// Kitty graphics query: a 1x1 RGB image is "transmitted" without display; a terminal with the
/// protocol answers `OK`, one without it says nothing.
const KITTY_QUERY: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";

fn probe_terminal(report: &mut Report, context: Option<&mut Context>, timeout: Duration) -> Probe {
    let Some(_raw) = Raw::enter() else {
        let skipped = Probe::Skipped("cannot set the terminal to raw mode".into());
        report.row("kitty graphics", skipped.text());
        return skipped;
    };

    let kitty = match ask(KITTY_QUERY, timeout) {
        None => Probe::No("the terminal did not answer a status request in time; try --timeout".into()),
        Some(input) if contains(&input, b"\x1b_Gi=31;OK") => Probe::Yes(String::new()),
        Some(input) if contains(&input, b"\x1b_Gi=31;") => Probe::No("the terminal answered the query with an error".into()),
        Some(_) => Probe::No("no answer to the graphics query: the protocol is not supported (or not passed through by a multiplexer)".into()),
    };
    report.row("kitty graphics", kitty.text());

    let partial = match (&kitty, context) {
        (Probe::Yes(_), Some(ctx)) => probe_partial(ctx, timeout),
        (Probe::Yes(_), None) => Probe::Skipped("needs the GPU".into()),
        _ => Probe::Skipped("needs Kitty graphics".into()),
    };
    report.row("partial emission", match &partial {
        Probe::Yes(_) => "armed (the terminal accepts in-place frame edits)".to_owned(),
        other => other.text(),
    });

    let mouse = match ask(b"\x1b[?1016$p", timeout) {
        None => Probe::No("no answer to the status request".into()),
        Some(input) => match number_after(&input, b"\x1b[?1016;") {
            Some(state @ (1 | 2)) => Probe::Yes(format!("mode 1016 is recognised, currently {}", if state == 1 { "set" } else { "reset" })),
            Some(state) => Probe::No(format!("mode 1016 reported as {state}")),
            None => Probe::No("no answer to the mode query".into()),
        },
    };
    report.row("sgr-pixel mouse", mouse.text());
    kitty
}

/// The engine's own probe: present a frame, which sends the probe commands behind it, and see
/// whether the terminal arms the mode, rejects it or stays silent.
fn probe_partial(ctx: &mut Context, timeout: Duration) -> Probe {
    let presented = (|| {
        let target = ctx.create_target(8, 8)?;
        ctx.begin_layer(target, LoadMode::Clear(Color::rgba(0, 0, 0, 255)))?;
        ctx.end_layer(target)?;
        let image_id = 0x7000_0000 + std::process::id() % 0x00ff_ffff;
        ctx.emit_frame(target, image_id)?;
        Ok::<_, vexart_core::Error>((target, image_id))
    })();
    let (target, image_id) = match presented {
        Ok(ids) => ids,
        Err(error) => return Probe::No(error.to_string()),
    };
    let verdict = match ask(b"", timeout) {
        None => Probe::No("no answer to the probe".into()),
        Some(input) => {
            ctx.observe_terminal_input(&input);
            match ctx.partial_emit_status() {
                PartialStatus::Armed => Probe::Yes(String::new()),
                PartialStatus::Rejected => Probe::No("the terminal rejected frame edits: partial emission stays off".into()),
                _ => Probe::No("no answer to the probe: partial emission stays off".into()),
            }
        }
    };
    let _ = ctx.delete_layer(image_id);
    let _ = ctx.destroy_target(target);
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_found_inside_other_terminal_output() {
        let input = b"\x1b[?1016;2$y\x1b[0n";
        assert_eq!(number_after(input, b"\x1b[?1016;"), Some(2));
        assert_eq!(number_after(b"\x1b[0n", b"\x1b[?1016;"), None);
        assert!(contains(b"xx\x1b_Gi=31;OK\x1b\\", b"\x1b_Gi=31;OK"));
    }

    #[test]
    fn a_probe_prints_its_verdict_and_why() {
        assert_eq!(Probe::Yes(String::new()).text(), "yes");
        assert_eq!(Probe::No("x".into()).text(), "no (x)");
        assert_eq!(Probe::Skipped("not a terminal".into()).text(), "skipped (not a terminal)");
    }
}
