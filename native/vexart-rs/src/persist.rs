//! State-preserving restart: values an app opts in with [`persist`] survive the restart `vexart
//! dev --keep-state` performs when the sources change. Behind the `hot-restart` cargo feature (off
//! by default); without it none of this is compiled.
//!
//! Why a restart and not live code patching: see `docs/RUST-FRONTEND.md` ("Hot reload"). The
//! restart keeps what the developer is working with, the state of the screen, and costs one
//! incremental build and a process start instead of a lost session.
//!
//! The protocol between `vexart dev` and the app, all through files and one signal:
//!
//! 1. `dev` runs the app with `VEXART_STATE_FILE=<path>`. The run loop writes its pid to
//!    `<path>.pid` and listens for SIGUSR1 (through a self-pipe, so the handler only calls
//!    `write`).
//! 2. A source change: `dev` deletes `<path>`, sends SIGUSR1 to the pid and waits for `<path>` to
//!    appear. The app writes every persisted value to a temporary file and renames it over `<path>`
//!    (atomic: `dev` never sees half a file), then `dev` stops the app, rebuilds and starts the new
//!    one with the same `VEXART_STATE_FILE`.
//! 3. The new app's [`persist`] calls find their key in the file and set the signal before the
//!    first frame. A key that is missing, or whose value no longer parses as the signal's type
//!    (the edit changed it), keeps the signal's initial value.
//!
//! Without `VEXART_STATE_FILE` in the environment, [`persist`] does nothing: the app behaves as
//! if it were not there, so it can stay in the code of a release build that has the feature off,
//! and in one that has it on.

use crate::reactive::{on_cleanup, Signal};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};

/// Environment variable naming the state file; set by `vexart dev --keep-state`.
pub const ENV: &str = "VEXART_STATE_FILE";

/// A value that can be written to the state file and read back.
pub trait Persist: Sized {
    /// The value as text.
    fn to_state(&self) -> String;
    /// The value from [`to_state`](Self::to_state)'s text; `None` when it does not parse (the
    /// type changed since the state was saved).
    fn from_state(text: &str) -> Option<Self>;
}

macro_rules! persist_by_display {
    ($($t:ty),*) => {$(
        impl Persist for $t {
            fn to_state(&self) -> String {
                self.to_string()
            }
            fn from_state(text: &str) -> Option<Self> {
                text.parse().ok()
            }
        }
    )*};
}
persist_by_display!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64, bool, char, String);

impl<T: Persist> Persist for Option<T> {
    fn to_state(&self) -> String {
        match self {
            Some(v) => format!("some:{}", v.to_state()),
            None => "none".to_owned(),
        }
    }
    fn from_state(text: &str) -> Option<Self> {
        match text.strip_prefix("some:") {
            Some(rest) => T::from_state(rest).map(Some),
            None => (text == "none").then_some(None),
        }
    }
}

type Reader = Box<dyn Fn() -> String>;

#[derive(Default)]
pub(crate) struct Store {
    /// What the previous run saved, read at the first [`persist`] call.
    loaded: Option<HashMap<String, String>>,
    readers: Vec<(String, Reader)>,
}

static STORE: crate::ctx::Field<RefCell<Store>> = crate::ctx::Field(|c| &c.persist);

fn path() -> Option<PathBuf> {
    std::env::var_os(ENV).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Keep `signal` across restarts under `key`: set it to the value the previous run saved, if
/// there is one, and save its value when `vexart dev` asks. Call it in the view, right after
/// creating the signal; the key must be unique in the app. The entry goes away when the scope it
/// was called in is disposed.
///
/// ```
/// # vexart_rs::reactive::Scope::new(|| {
/// let count = vexart_rs::reactive::create_signal(0u32);
/// vexart_rs::persist::persist("count", count);
/// # });
/// ```
pub fn persist<T: Persist + Clone + 'static>(key: &str, signal: Signal<T>) {
    let Some(file) = path() else { return };
    let saved = STORE.with_borrow_mut(|s| s.loaded.get_or_insert_with(|| read_file(&file)).get(key).cloned());
    if let Some(value) = saved.as_deref().and_then(T::from_state) {
        signal.set(value);
    }
    STORE.with_borrow_mut(|s| {
        s.readers.retain(|(k, _)| k != key);
        s.readers.push((key.to_owned(), Box::new(move || signal.get_clone_untracked().to_state())));
    });
    let owned = key.to_owned();
    on_cleanup(move || STORE.with_borrow_mut(|s| s.readers.retain(|(k, _)| *k != owned)));
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// The state file's entries; an absent or unreadable file is an empty state (a first run).
fn read_file(file: &Path) -> HashMap<String, String> {
    let Ok(text) = std::fs::read_to_string(file) else { return HashMap::new() };
    text.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (unescape(k), unescape(v))).collect()
}

/// Write every persisted value to the state file (atomically). Called by the run loop on SIGUSR1;
/// public so an app can also save at moments of its own choosing.
pub fn save() -> std::io::Result<()> {
    let Some(file) = path() else { return Ok(()) };
    let body: String = STORE.with_borrow(|s| s.readers.iter().map(|(k, read)| format!("{}\t{}\n", escape(k), escape(&read()))).collect());
    let mut tmp = file.clone().into_os_string();
    tmp.push(".tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, &file)
}

/// The pid file `vexart dev` reads to know whom to signal.
fn pid_file(file: &Path) -> PathBuf {
    let mut p = file.to_path_buf().into_os_string();
    p.push(".pid");
    PathBuf::from(p)
}

/// Write end of the self-pipe the SIGUSR1 handler pokes.
static WAKE_W: AtomicI32 = AtomicI32::new(-1);
static WAKE_R: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_usr1(_: libc::c_int) {
    let fd = WAKE_W.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = 1u8;
        // SAFETY: write(2) is async-signal-safe; a full pipe already holds a wake-up.
        unsafe { libc::write(fd, (&byte as *const u8).cast(), 1) };
    }
}

/// Start listening for the save request when the environment asks for it: returns the descriptor
/// to `poll` (readable when `vexart dev` asked for a save; call [`service`] then), or `-1` (which
/// `poll` ignores) when state is not being preserved. [`runtime::run`](crate::runtime::run) does
/// this itself; an app with its own event loop calls it once and polls the descriptor.
pub fn activate() -> i32 {
    let Some(file) = path() else { return -1 };
    if WAKE_R.load(Ordering::Relaxed) < 0 {
        let mut fds = [-1i32; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return -1;
        }
        for fd in fds {
            unsafe {
                libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK);
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        WAKE_R.store(fds[0], Ordering::Relaxed);
        WAKE_W.store(fds[1], Ordering::Relaxed);
        unsafe { libc::signal(libc::SIGUSR1, on_usr1 as *const () as libc::sighandler_t) };
    }
    let _ = std::fs::write(pid_file(&file), std::process::id().to_string());
    WAKE_R.load(Ordering::Relaxed)
}

/// Answer a save request: drain the pipe, write the state. Call it inside `App::in_root` (the state
/// belongs to the app).
pub fn service() {
    let fd = WAKE_R.load(Ordering::Relaxed);
    let mut sink = [0u8; 16];
    while fd >= 0 && unsafe { libc::read(fd, sink.as_mut_ptr().cast(), sink.len()) } > 0 {}
    if let Err(e) = save() {
        eprintln!("vexart: cannot save the state: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip_through_their_text() {
        assert_eq!(u32::from_state(&7u32.to_state()), Some(7));
        assert_eq!(f64::from_state(&1.5f64.to_state()), Some(1.5));
        assert_eq!(bool::from_state("true"), Some(true));
        assert_eq!(<Option<String>>::from_state(&Some("a\tb".to_owned()).to_state()), Some(Some("a\tb".to_owned())));
        assert_eq!(<Option<u8>>::from_state(&None::<u8>.to_state()), Some(None));
        assert_eq!(u8::from_state("300"), None, "a value that no longer fits is rejected");
        assert_eq!(u32::from_state("text"), None);
    }

    #[test]
    fn escaping_keeps_lines_and_tabs_apart() {
        let s = "a\tb\nc\\d\r";
        assert_eq!(unescape(&escape(s)), s);
        assert!(!escape(s).contains(['\t', '\n', '\r']));
    }
}
