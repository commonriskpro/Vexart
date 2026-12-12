//! Devtools: inspect and drive a running app from outside the process, for a developer or an AI
//! agent working from a shell. Behind the `devtools` cargo feature (off by default: without it none
//! of this is compiled, the run loop is the plain one and no socket exists).
//!
//! The app listens on a local Unix domain socket (never TCP), created with mode 0600 inside a
//! directory only its owner can enter. A client sends one JSON object per line and gets one JSON
//! object per line back, matched by the request's `id`:
//!
//! ```text
//! -> {"id":1,"op":"tree","depth":3}
//! <- {"id":1,"ok":true,"result":{...}}
//! <- {"id":2,"ok":false,"error":"no node 42"}
//! ```
//!
//! # Operations
//!
//! | `op` | arguments | result |
//! | --- | --- | --- |
//! | `hello` | | protocol version, pid, frame size, socket path |
//! | `tree` | `node`?, `depth`? | the element tree: node id, kind, absolute pixel rectangle, text, focus / hover / active, key style, children |
//! | `find` | `text`? (exact), `contains`?, `kind`?, `focusable`?, `limit`? | matching nodes with their centre point |
//! | `node` | `node` (an id from `tree` or `find`), `depth`? | one node (and its subtree to `depth`) |
//! | `state` | `name`? | the values opted in with [`expose`] |
//! | `screenshot` | `path` | writes the current frame as a PNG at `path` |
//! | `key` | `key` (`enter`, `escape`, `f5`, `a`, `ctrl+c`, `shift+tab`...) | injects one key press |
//! | `type` | `text` | injects the characters as key presses |
//! | `mouse` | `kind` (`move`, `down`, `up`, `click`, `wheel`), `x`, `y`, `button`?, `dx`?, `dy`?, `mods`? | injects pointer input at pixel coordinates |
//! | `resize` | `width`, `height` | resizes the frame |
//! | `frame` | `timeout_ms`? | answers after the next frame was produced |
//! | `idle` | `timeout_ms`? | answers when the app has nothing left to do (no dirty tree, no due timer or animation) |
//! | `stats` | | frame times, damage, emitted bytes, memory, node count |
//! | `quit` | | asks the app to exit |
//!
//! Injected input goes through exactly the path real terminal input takes (`App::dispatch_input`), so
//! handlers, focus, hover and scrolling behave as they do for a user. `frame` and `idle` are how a
//! client waits for the effect of what it injected.
//!
//! # Turning it on
//!
//! Build the app with the feature and set `VEXART_DEVTOOLS` when running it: `1` picks the default
//! socket path (`$XDG_RUNTIME_DIR` or `/tmp`, then `vexart-<uid>/<pid>.sock`), anything else
//! is the socket path. [`runtime::run`](crate::runtime::run) and
//! [`runtime::run_headless`](crate::runtime::run_headless) start the server from that variable;
//! `vexart dev --devtools` sets it and `vexart inspect` is the client.

pub mod client;
pub mod json;
mod ops;

use crate::app::{App, FrameTimes};
use json::Value;
use std::cell::RefCell;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Version of the line protocol, reported by `hello`.
pub const PROTOCOL: u32 = 1;
/// Environment variable that turns the server on.
pub const ENV: &str = "VEXART_DEVTOOLS";
/// How long a deferred answer (`frame`, `idle`) waits by default.
const DEFAULT_WAIT: Duration = Duration::from_millis(2000);
/// A request line longer than this drops the connection.
const MAX_LINE: usize = 1 << 20;
/// A client that does not read its answer within this long is dropped; the UI never blocks longer.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) type Reader = Box<dyn Fn() -> String>;

static EXPOSED: crate::ctx::Field<RefCell<Vec<(String, Reader)>>> = crate::ctx::Field(|c| &c.exposed);

/// Opt a value in for the `state` operation under `name`: `read` is called (outside reactive
/// tracking, on the app thread) whenever a client asks. Call it from the view; the entry is removed when the
/// scope it was created in is disposed. Registering a name again replaces the earlier reader.
///
/// ```
/// # use vexart_rs::reactive::create_signal;
/// # vexart_rs::reactive::Scope::new(|| {
/// let count = create_signal(0u32);
/// vexart_rs::devtools::expose("count", move || count.get_clone_untracked().to_string());
/// # });
/// ```
pub fn expose(name: &str, read: impl Fn() -> String + 'static) {
    EXPOSED.with_borrow_mut(|list| {
        list.retain(|(n, _)| n != name);
        list.push((name.to_owned(), Box::new(read)));
    });
    let owned = name.to_owned();
    crate::reactive::on_cleanup(move || EXPOSED.with_borrow_mut(|list| list.retain(|(n, _)| *n != owned)));
}

/// Opt a signal in: its value is shown with `Debug`.
pub fn expose_signal<T: std::fmt::Debug + Clone + 'static>(name: &str, signal: crate::reactive::ReadSignal<T>) {
    expose(name, move || format!("{:?}", signal.get_clone_untracked()));
}

/// Opted-in values, in registration order.
fn exposed() -> Vec<(String, String)> {
    EXPOSED.with_borrow(|list| list.iter().map(|(n, read)| (n.clone(), read())).collect())
}

/// What a client is waiting for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    Frame,
    Idle,
}

struct Waiter {
    client: u64,
    id: Value,
    wait: Wait,
    deadline: Instant,
}

struct Client {
    serial: u64,
    stream: UnixStream,
    buf: Vec<u8>,
}

/// Running totals the `stats` operation reports.
#[derive(Default)]
pub(crate) struct Stats {
    frames: u64,
    payload_total: u64,
    last: Option<FrameTimes>,
}

/// The devtools server of one app: the listening socket, its clients and the pending waits.
pub struct Devtools {
    listener: UnixListener,
    path: PathBuf,
    clients: Vec<Client>,
    waiters: Vec<Waiter>,
    next_serial: u64,
    stats: Stats,
    started: Instant,
    /// A request was handled since the last frame: the loop must run once more so `idle` can be told.
    recheck: bool,
}

/// The directory default sockets live in: private to the user.
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join(format!("vexart-{}", unsafe { libc::getuid() }))
}

/// [`default_dir`], created if it does not exist and checked to be private to this user.
pub fn ensure_default_dir() -> std::io::Result<PathBuf> {
    let dir = default_dir();
    private_dir(&dir)?;
    Ok(dir)
}

/// Create `dir` (mode 0700) or check an existing one belongs to this user and is closed to others:
/// a directory someone else made in `/tmp` must not be trusted with a socket.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    let mine = meta.uid() == unsafe { libc::getuid() };
    if !meta.is_dir() || !mine || meta.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} is not a private directory of this user", dir.display())));
    }
    Ok(())
}

impl Devtools {
    /// Start the server if [`ENV`] asks for it. A failure is reported on stderr and leaves the app
    /// running without devtools: a development aid never stops the app.
    pub fn from_env() -> Option<Devtools> {
        let value = std::env::var_os(ENV).filter(|v| !v.is_empty() && v != "0")?;
        let path = if value == "1" { None } else { Some(PathBuf::from(value)) };
        match Devtools::start(path) {
            Ok(server) => Some(server),
            Err(e) => {
                eprintln!("vexart: devtools not started: {e}");
                None
            }
        }
    }

    /// Listen on `path`, or on the default socket of this process.
    pub fn start(path: Option<PathBuf>) -> std::io::Result<Devtools> {
        let path = match path {
            Some(p) => p,
            None => default_dir().join(format!("{}.sock", std::process::id())),
        };
        // sun_path is 104 bytes on macOS, 108 on Linux.
        if path.as_os_str().len() >= 100 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "socket path too long for a Unix socket"));
        }
        // The socket is bound inside a directory only this user can enter and renamed to its final
        // path afterwards, so it is never reachable by anyone else, even in a shared directory
        // (changing the umask would do the same job but is process-wide: it races with every other
        // thread creating files).
        let private = default_dir();
        private_dir(&private)?;
        static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let staging = private.join(format!("{}-{}.tmp", std::process::id(), SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let _ = std::fs::remove_file(&staging);
        let listener = UnixListener::bind(&staging)?;
        let finish = || -> std::io::Result<()> {
            std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o600))?;
            if staging != path {
                let _ = std::fs::remove_file(&path);
                std::fs::rename(&staging, &path)?;
            }
            Ok(())
        };
        if let Err(e) = finish() {
            let _ = std::fs::remove_file(&staging);
            return Err(e);
        }
        listener.set_nonblocking(true)?;
        Ok(Devtools {
            listener,
            path,
            clients: Vec::new(),
            waiters: Vec::new(),
            next_serial: 1,
            stats: Stats::default(),
            started: Instant::now(),
            recheck: false,
        })
    }

    /// The socket path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Add the descriptors the run loop's `poll` must wake for.
    pub fn push_fds(&self, fds: &mut Vec<libc::pollfd>) {
        fds.push(libc::pollfd { fd: self.listener.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        fds.extend(self.clients.iter().map(|c| libc::pollfd { fd: c.stream.as_raw_fd(), events: libc::POLLIN, revents: 0 }));
    }

    /// The longest the run loop may sleep: `Some(0)` right after a request (so `idle` can be
    /// answered), else until the nearest wait gives up; `None` for no limit.
    pub fn timeout_hint(&self, now: Instant) -> Option<Duration> {
        if self.recheck {
            return Some(Duration::ZERO);
        }
        self.waiters.iter().map(|w| w.deadline.saturating_duration_since(now)).min()
    }

    /// Accept connections, read requests and answer them. Call after `poll` returned.
    pub fn service(&mut self, app: &mut App) {
        while let Ok((stream, _)) = self.listener.accept() {
            // An accepted socket may inherit the listener's non-blocking flag (BSD): reads use
            // MSG_DONTWAIT, writes block up to the timeout.
            if stream.set_nonblocking(false).is_err() || stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
                continue;
            }
            let serial = self.next_serial;
            self.next_serial += 1;
            self.clients.push(Client { serial, stream, buf: Vec::new() });
        }
        let mut lines: Vec<(u64, String)> = Vec::new();
        self.clients.retain_mut(|c| read_lines(c, &mut lines));
        for (serial, line) in lines {
            self.recheck = true;
            self.handle(app, serial, &line);
        }
    }

    /// Account for a frame (or the absence of one) the loop just ran and answer the waits it satisfies.
    /// `deferred` is a dirty frame that frame pacing is holding back: the app is not idle.
    pub fn after_frame(&mut self, app: &App, frame: Option<FrameTimes>, deferred: bool) {
        self.record(frame);
        self.recheck = false;
        if self.waiters.is_empty() {
            return;
        }
        let now = Instant::now();
        let busy = frame.is_some()
            || deferred
            || app.frame_requested()
            || app.next_timer_in(now).is_some_and(|d| d.is_zero())
            || app.next_animation_in(now).is_some_and(|d| d.is_zero());
        let mut done = Vec::new();
        self.waiters.retain(|w| {
            let satisfied = match w.wait {
                Wait::Frame => frame.is_some(),
                Wait::Idle => !busy,
            };
            let expired = now >= w.deadline;
            if satisfied || expired {
                let what = if w.wait == Wait::Frame { "frame" } else { "idle" };
                let reply = if satisfied { ok(&w.id, Value::object().with("waited", what)) } else { err(&w.id, &format!("timed out waiting for {what}")) };
                done.push((w.client, reply));
            }
            !(satisfied || expired)
        });
        for (client, reply) in done {
            self.send(client, &reply);
        }
    }

    fn record(&mut self, frame: Option<FrameTimes>) {
        if let Some(t) = frame {
            self.stats.frames += 1;
            self.stats.payload_total += t.payload_bytes;
            self.stats.last = Some(t);
        }
    }

    fn send(&mut self, serial: u64, reply: &Value) {
        let mut line = reply.to_json();
        line.push('\n');
        let Some(at) = self.clients.iter().position(|c| c.serial == serial) else { return };
        if (&self.clients[at].stream).write_all(line.as_bytes()).is_err() {
            self.clients.remove(at);
            self.waiters.retain(|w| w.client != serial);
        }
    }

    fn handle(&mut self, app: &mut App, serial: u64, line: &str) {
        let reply = match Value::parse(line) {
            Err(e) => err(&Value::Null, &format!("bad request: {e}")),
            Ok(req) => {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                match ops::run(self, app, &req) {
                    Ok(ops::Outcome::Now(result)) => ok(&id, result),
                    Ok(ops::Outcome::Wait(wait, timeout)) => {
                        let deadline = Instant::now() + timeout.unwrap_or(DEFAULT_WAIT);
                        self.waiters.push(Waiter { client: serial, id, wait, deadline });
                        return;
                    }
                    Err(e) => err(&id, &e),
                }
            }
        };
        self.send(serial, &reply);
    }
}

impl Drop for Devtools {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn ok(id: &Value, result: Value) -> Value {
    Value::object().with("id", id.clone()).with("ok", true).with("result", result)
}

fn err(id: &Value, message: &str) -> Value {
    Value::object().with("id", id.clone()).with("ok", false).with("error", message)
}

/// Read what the client has sent, append complete lines to `out`. `false`: the connection is gone.
fn read_lines(c: &mut Client, out: &mut Vec<(u64, String)>) -> bool {
    let mut chunk = [0u8; 8192];
    loop {
        let n = unsafe { libc::recv(c.stream.as_raw_fd(), chunk.as_mut_ptr().cast(), chunk.len(), libc::MSG_DONTWAIT) };
        if n == 0 {
            return false;
        }
        if n < 0 {
            let e = std::io::Error::last_os_error();
            match e.kind() {
                std::io::ErrorKind::WouldBlock => break,
                std::io::ErrorKind::Interrupted => continue,
                _ => return false,
            }
        }
        c.buf.extend_from_slice(&chunk[..n as usize]);
        if c.buf.len() > MAX_LINE && !c.buf.contains(&b'\n') {
            return false;
        }
    }
    while let Some(end) = c.buf.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = c.buf.drain(..=end).collect();
        let text = String::from_utf8_lossy(&line[..line.len() - 1]).trim().to_owned();
        if !text.is_empty() {
            out.push((c.serial, text));
        }
    }
    true
}
