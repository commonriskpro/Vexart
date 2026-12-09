//! `vexart dev`: build the project, run it, and on every change of its sources stop it, rebuild
//! and run it again.
//!
//! The app owns the terminal while it runs (alternate screen, raw input, mouse modes), so the
//! phases never overlap: a change first stops the app (its group gets SIGTERM, the frontend's
//! handler restores the terminal; SIGKILL after a grace period), then `cargo build` runs on a
//! normal terminal with its output visible, then, only when it succeeded, `cargo run` starts the
//! app. A failed build leaves the compiler errors on screen and waits for the next change.
//! If the app did not restore the terminal itself (it was killed, or crashed hard), `dev` writes
//! the reset sequence for every mode the frontend enables.

use crate::job::{install_signals, left_terminal_restored, quit_code, signalled, Job, Tty};
use crate::watch::{first_difference, scan, Root, Snapshot};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};
use std::time::Duration;
use vexart_rs::term::TermOptions;

pub const USAGE: &str = "\
Usage: vexart dev [cargo options] [--watch <path>]... [--debounce <ms>] [--devtools] [-- <app arguments>]

Build the project in the current directory, run it, and rebuild and restart it whenever a `.rs` or
`.toml` file of the workspace changes. Options before `--` that `dev` does not know go to
`cargo build` and `cargo run` (`--release`, `--example counter`, `-p app`, `--features x`); what
follows `--` goes to the app.

  --watch <path>     also watch this file or directory (any file type; repeatable), for assets
                     compiled in with `include_bytes!` or path dependencies outside the workspace
  --debounce <ms>    wait this long after the last change before rebuilding (default 200)
  --devtools         build the app with `vexart-rs/devtools` and run it with a devtools socket
                     (path printed at start, stable across restarts); `vexart inspect` drives it

The terminal is restored before the compiler's output is shown. A build error keeps `dev` waiting
for the next change; an app that quits (`q`, Ctrl+C) ends `dev`, an app that crashes waits for a
fix. Ctrl+C once stops everything.
";

/// How long an app gets to restore the terminal and exit after SIGTERM.
const GRACE: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_millis(100);

struct Options {
    cargo: Vec<String>,
    app: Vec<String>,
    watch: Vec<PathBuf>,
    debounce: Duration,
    devtools: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let (before, app) = match args.iter().position(|a| a == "--") {
        Some(at) => (&args[..at], args[at + 1..].to_vec()),
        None => (args, Vec::new()),
    };
    let mut options = Options { cargo: Vec::new(), app, watch: Vec::new(), debounce: Duration::from_millis(200), devtools: false };
    let mut it = before.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f @ ("--watch" | "--debounce"), v)) => (f, Some(v.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = |what: &str| inline.clone().or_else(|| it.next().cloned()).ok_or(format!("{flag} needs {what}"));
        match flag {
            "--devtools" => options.devtools = true,
            "--watch" => options.watch.push(PathBuf::from(value("a path")?)),
            "--debounce" => {
                let ms = value("milliseconds")?;
                options.debounce = Duration::from_millis(ms.parse().map_err(|_| format!("--debounce {ms}: not a number of milliseconds"))?);
            }
            _ => options.cargo.push(arg.clone()),
        }
    }
    Ok(options)
}

/// The workspace root directory (`cargo locate-project`), so path dependencies inside it are watched.
fn project_root() -> Result<PathBuf, String> {
    let out = Command::new("cargo")
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .output()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let manifest = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    manifest.parent().map(|p| p.to_path_buf()).ok_or_else(|| "cargo did not name a manifest".to_owned())
}

pub fn run(args: &[String]) -> i32 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("vexart dev: {message}\n\n{USAGE}");
            return 2;
        }
    };
    let root = match project_root() {
        Ok(root) => root,
        Err(message) => {
            eprintln!("vexart dev: {message}");
            return 1;
        }
    };
    let mut roots = vec![Root { path: root.clone(), any_file: false }];
    roots.extend(options.watch.iter().map(|path| Root { path: path.clone(), any_file: true }));
    install_signals();
    let socket = vexart_rs::devtools::default_dir().join(format!("dev-{}.sock", std::process::id()));
    let mut dev = Dev { options, roots, tty: Tty::capture(), socket };
    status(&format!("watching {} (Ctrl+C to quit)", root.display()));
    if dev.options.devtools {
        status(&format!("devtools socket: {} (`vexart inspect --socket {0}`)", dev.socket.display()));
    }
    let code = dev.main_loop();
    dev.tty.reclaim();
    code
}

fn status(message: &str) {
    eprintln!("vexart dev: {message}");
}

struct Dev {
    options: Options,
    roots: Vec<Root>,
    tty: Tty,
    /// The devtools socket path the app is told to listen on (stable across restarts).
    socket: PathBuf,
}

/// What `build` and `run_app` tell the loop to do next.
enum Next {
    /// Sources changed: rebuild.
    Rebuild,
    /// Stop `dev` with this exit code.
    Exit(i32),
}

impl Dev {
    fn main_loop(&mut self) -> i32 {
        loop {
            let snapshot = scan(&self.roots);
            let step = match self.build() {
                Err(next) => next,
                Ok(Some(failed)) => {
                    status(&format!("build failed (cargo {}); waiting for changes", describe(failed)));
                    self.wait_for_change(&snapshot)
                }
                Ok(None) if scan(&self.roots) != snapshot => {
                    status("sources changed during the build");
                    Next::Rebuild
                }
                Ok(None) => self.run_app(&snapshot),
            };
            match step {
                Next::Rebuild => continue,
                Next::Exit(code) => return code,
            }
        }
    }

    fn cargo(&self, subcommand: &str) -> Command {
        let mut cmd = Command::new("cargo");
        cmd.arg(subcommand).args(&self.options.cargo);
        if self.options.devtools {
            // The feature of the app's own `vexart-rs` dependency: no change to the project's manifest.
            cmd.args(["--features", "vexart-rs/devtools"]);
            cmd.env(vexart_rs::devtools::ENV, &self.socket);
        }
        cmd
    }

    /// Run `cargo build` with its output on the terminal. `Ok(None)` when it succeeded, `Ok(Some(status))` when it failed, `Err` to stop.
    fn build(&mut self) -> Result<Option<ExitStatus>, Next> {
        let mut cmd = self.cargo("build");
        cmd.stdin(std::process::Stdio::inherit());
        let mut job = match Job::spawn(cmd, self.tty.is_tty()) {
            Ok(job) => job,
            Err(e) => {
                status(&format!("cannot run cargo: {e}"));
                return Err(Next::Exit(1));
            }
        };
        let status = loop {
            if let Some(status) = job.try_wait() {
                break status;
            }
            if let Some(sig) = signalled() {
                job.stop(GRACE);
                self.tty.reclaim();
                return Err(Next::Exit(128 + sig));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        job.kill_leftovers();
        self.tty.reclaim();
        if quit_code(status).is_some_and(|code| code != 0) {
            // Ctrl+C reached cargo (it is the foreground job): that is the user quitting.
            return Err(Next::Exit(quit_code(status).unwrap_or(130)));
        }
        Ok((!status.success()).then_some(status))
    }

    /// Run the app until it exits or the sources change.
    fn run_app(&mut self, snapshot: &Snapshot) -> Next {
        let mut cmd = self.cargo("run");
        cmd.arg("--quiet").arg("--").args(&self.options.app);
        let mut job = match Job::spawn(cmd, self.tty.is_tty()) {
            Ok(job) => job,
            Err(e) => {
                status(&format!("cannot run cargo: {e}"));
                return Next::Exit(1);
            }
        };
        loop {
            if let Some(exit) = job.try_wait() {
                job.kill_leftovers();
                self.after_exit(exit);
                return match quit_code(exit) {
                    Some(code) => Next::Exit(code),
                    None => {
                        status(&format!("the app {}; waiting for changes", describe(exit)));
                        self.wait_for_change(snapshot)
                    }
                };
            }
            if let Some(sig) = signalled() {
                let exit = job.stop(GRACE);
                self.after_exit(exit);
                return Next::Exit(128 + sig);
            }
            if let Some(changed) = first_difference(snapshot, &scan(&self.roots)) {
                status(&format!("{} changed; restarting", shown(&changed)));
                let exit = job.stop(GRACE);
                self.after_exit(exit);
                self.settle();
                return Next::Rebuild;
            }
            std::thread::sleep(TICK);
        }
    }

    /// Leave the terminal usable after the app is gone: the foreground and the input modes are
    /// reclaimed always, and the output modes are reset unless the app did that itself.
    fn after_exit(&self, exit: ExitStatus) {
        self.tty.reclaim();
        if !self.tty.is_tty() || left_terminal_restored(exit) {
            return;
        }
        let mut reset = TermOptions::interactive().leave_sequence();
        // Cell-coordinate mouse (1006) is the other mode the frontend can enable; and plain attributes.
        reset.extend_from_slice(b"\x1b[?1006l\x1b[0m");
        let mut out = std::io::stdout();
        let _ = out.write_all(&reset).and_then(|_| out.flush());
    }

    /// Block until the sources differ from `snapshot`, then until they have been quiet for the
    /// debounce interval.
    fn wait_for_change(&mut self, snapshot: &Snapshot) -> Next {
        loop {
            if let Some(sig) = signalled() {
                return Next::Exit(128 + sig);
            }
            if let Some(changed) = first_difference(snapshot, &scan(&self.roots)) {
                status(&format!("{} changed", shown(&changed)));
                self.settle();
                return Next::Rebuild;
            }
            std::thread::sleep(TICK);
        }
    }

    /// Wait until a whole debounce interval passes without a further change (an editor saving
    /// several files, a formatter running after a save).
    fn settle(&self) {
        let mut last = scan(&self.roots);
        loop {
            std::thread::sleep(self.options.debounce);
            let now = scan(&self.roots);
            if now == last || signalled().is_some() {
                return;
            }
            last = now;
        }
    }
}

fn shown(path: &std::path::Path) -> String {
    std::env::current_dir().ok().and_then(|cwd| path.strip_prefix(cwd).ok().map(|p| p.display().to_string())).unwrap_or_else(|| path.display().to_string())
}

fn describe(exit: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (exit.code(), exit.signal()) {
        (Some(code), _) => format!("exited with code {code}"),
        (_, Some(sig)) => format!("was killed by signal {sig}"),
        _ => "exited".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_split_between_dev_cargo_and_the_app() {
        let o = parse(&args(&["--release", "--example", "counter", "--watch", "assets", "--debounce=50", "--", "--size", "80x24"])).unwrap();
        assert_eq!(o.cargo, ["--release", "--example", "counter"]);
        assert_eq!(o.app, ["--size", "80x24"]);
        assert_eq!(o.watch, [PathBuf::from("assets")]);
        assert_eq!(o.debounce, Duration::from_millis(50));
        assert!(!o.devtools);
        assert!(parse(&args(&["--devtools", "--release"])).unwrap().devtools);
        assert!(parse(&args(&["--debounce", "soon"])).is_err());
        assert!(parse(&args(&["--watch"])).is_err());
    }
}
