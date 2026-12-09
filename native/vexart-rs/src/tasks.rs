//! Background work that completes on the app's thread: the Rust counterpart of the promises the
//! TypeScript engine's `useQuery`, `useMutation` and async form validators await.
//!
//! [`spawn`] runs `work` on a short-lived thread and queues `done(result)` for the app thread;
//! the run loop polls [`wake_fd`] with stdin, so a finished task wakes it (and an idle app with
//! no tasks still sleeps in the kernel). [`Deferred`] is the single-threaded handle a component
//! can hang callbacks on: resolved by `spawn`, a timer, or by hand.

#![allow(clippy::type_complexity)]

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

type Boxed = Box<dyn Any + Send>;
/// What a task's thread sends back: its result, or why there is none (it panicked, or its thread
/// could not start).
type Outcome = Result<Boxed, String>;

/// The wake pipe of one app. Workers hold a reference while they run, so the descriptors are
/// closed when the app is gone and its last worker has reported, never earlier (a worker writing to a
/// closed descriptor could write to an unrelated file that reused the number).
struct Wake {
    r: i32,
    w: i32,
}

impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: the descriptors were created by `nonblocking_pipe` and are closed only here.
        unsafe {
            libc::close(self.r);
            libc::close(self.w);
        }
    }
}

struct Local {
    rx: Receiver<(u64, Outcome)>,
    tx: Sender<(u64, Outcome)>,
    wake: std::sync::Arc<Wake>,
    next: u64,
    pending: HashMap<u64, Box<dyn FnOnce(Outcome)>>,
}

/// The background tasks of one app: its result queue (created with the first task) and the count of
/// tasks not yet delivered.
#[derive(Default)]
pub(crate) struct Tasks {
    local: RefCell<Option<Local>>,
    active: Cell<usize>,
}

static LOCAL: crate::ctx::Field<RefCell<Option<Local>>> = crate::ctx::Field(|c| &c.tasks.local);
static ACTIVE: crate::ctx::Field<Cell<usize>> = crate::ctx::Field(|c| &c.tasks.active);

fn nonblocking_pipe() -> [i32; 2] {
    let mut fds = [-1i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
        for fd in fds {
            unsafe {
                let fl = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
    }
    fds
}

/// The descriptor the run loop polls: readable when a task finished. `-1` before any task.
pub fn wake_fd() -> i32 {
    LOCAL.with(|l| l.borrow().as_ref().map_or(-1, |l| l.wake.r))
}

/// Number of tasks started and not yet delivered.
pub fn active() -> usize {
    ACTIVE.with(Cell::get)
}

/// Run `work` on a thread and call `done` with its result on the app thread (from
/// [`run_ready`], which the run loop calls when [`wake_fd`] is readable). A task that panics or
/// whose thread cannot start never calls `done`; it is still counted as finished. Use
/// [`spawn_result`] to hear about the failure.
pub fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    spawn_result(work, move |r| {
        if let Ok(v) = r {
            done(v);
        }
    });
}

/// Like [`spawn`], and `done` always runs: with the result, or with the reason there is none (the
/// task panicked, or its thread could not start). The panic is contained: it does not reach the
/// panic hook that restores the terminal, and the app keeps running.
pub fn spawn_result<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(Result<T, String>) + 'static) {
    // A completion made inside an error boundary reports its panics there (see `error`).
    let boundary = crate::error::guard_for_new_closure();
    let done = move |r: Result<T, String>| match boundary {
        None => done(r),
        Some(b) => {
            crate::error::guarded(&b, crate::error::Source::Update, || done(r));
        }
    };
    let (id, tx, wake) = LOCAL.with(|l| {
        let mut l = l.borrow_mut();
        let l = l.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let fds = nonblocking_pipe();
            Local { rx, tx, wake: std::sync::Arc::new(Wake { r: fds[0], w: fds[1] }), next: 1, pending: HashMap::new() }
        });
        let id = l.next;
        l.next += 1;
        l.pending.insert(
            id,
            Box::new(move |outcome: Outcome| {
                done(outcome.and_then(|b| b.downcast::<T>().map(|v| *v).map_err(|_| "task result of an unexpected type".to_owned())));
            }),
        );
        (id, l.tx.clone(), l.wake.clone())
    });
    ACTIVE.with(|a| a.set(a.get() + 1));
    let report = move |outcome: Outcome| {
        let _ = tx.send((id, outcome));
        let b = 1u8;
        unsafe { libc::write(wake.w, &b as *const u8 as *const _, 1) };
    };
    let reply = report.clone();
    let started = std::thread::Builder::new().name("vexart-task".into()).stack_size(512 * 1024).spawn(move || {
        let outcome = crate::term::contain(|| Box::new(work()) as Boxed);
        report(outcome);
    });
    if let Err(e) = started {
        // No thread ran the task: the app thread hears it the way it hears any other finish, so
        // the pending entry and the count are released by `run_ready`.
        reply(Err(format!("cannot start the task thread: {e}")));
    }
}

/// Deliver every finished task's result (drains the wake pipe). Returns how many ran.
pub fn run_ready() -> usize {
    let mut ran = 0;
    loop {
        let next = LOCAL.with(|l| {
            let mut l = l.borrow_mut();
            let l = l.as_mut()?;
            let mut sink = [0u8; 64];
            while unsafe { libc::read(l.wake.r, sink.as_mut_ptr() as *mut _, sink.len()) } > 0 {}
            let (id, b) = l.rx.try_recv().ok()?;
            l.pending.remove(&id).map(|f| (f, b))
        });
        let Some((f, b)) = next else { break };
        f(b);
        ACTIVE.with(|a| a.set(a.get().saturating_sub(1)));
        ran += 1;
    }
    ran
}

/// Block until no task is outstanding or `ms` passed, delivering results (tests and scripts).
pub fn wait_idle(ms: u64) -> bool {
    let start = std::time::Instant::now();
    while active() > 0 {
        run_ready();
        if active() == 0 {
            break;
        }
        if start.elapsed().as_millis() as u64 > ms {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    true
}

enum State<T> {
    Pending(Vec<Box<dyn FnOnce(&T)>>),
    Done(T),
}

/// A value that arrives later, on the app thread: a one-shot, single-threaded promise.
pub struct Deferred<T>(Rc<RefCell<State<T>>>);

impl<T> Clone for Deferred<T> {
    fn clone(&self) -> Self {
        Deferred(self.0.clone())
    }
}

impl<T: 'static> Deferred<T> {
    /// A pending deferred and the function that resolves it (later calls are ignored).
    pub fn pending() -> (Deferred<T>, impl Fn(T) + Clone) {
        let d = Deferred(Rc::new(RefCell::new(State::Pending(Vec::new()))));
        let d2 = d.clone();
        let done = Rc::new(Cell::new(false));
        (d, move |v: T| {
            if done.replace(true) {
                return;
            }
            let cbs = match std::mem::replace(&mut *d2.0.borrow_mut(), State::Pending(Vec::new())) {
                State::Pending(cbs) => cbs,
                State::Done(_) => return,
            };
            let state = State::Done(v);
            *d2.0.borrow_mut() = state;
            if let State::Done(v) = &*d2.0.borrow() {
                for cb in cbs {
                    cb(v);
                }
            }
        })
    }

    /// Already resolved.
    pub fn ready(v: T) -> Deferred<T> {
        Deferred(Rc::new(RefCell::new(State::Done(v))))
    }

    /// Call `f` with the value when it is there (immediately when it already is).
    pub fn then(&self, f: impl FnOnce(&T) + 'static) {
        match &mut *self.0.borrow_mut() {
            State::Pending(cbs) => cbs.push(Box::new(f)),
            State::Done(v) => f(v),
        }
    }

    /// Resolved with the result of `work`, computed on a thread. If `work` panics (or its thread
    /// cannot start) the deferred stays pending; see [`Deferred::spawn_or`].
    pub fn spawn(work: impl FnOnce() -> T + Send + 'static) -> Deferred<T>
    where
        T: Send,
    {
        let (d, done) = Deferred::pending();
        spawn(work, done);
        d
    }

    /// Resolved with the result of `work`, or with `failed(reason)` when `work` panics or its
    /// thread cannot start: a deferred a form or a caller waits on always resolves.
    pub fn spawn_or(work: impl FnOnce() -> T + Send + 'static, failed: impl FnOnce(String) -> T + 'static) -> Deferred<T>
    where
        T: Send,
    {
        let (d, done) = Deferred::pending();
        spawn_result(work, move |r| done(r.unwrap_or_else(failed)));
        d
    }

    /// Resolved with `v` after `after` (a timer: no thread).
    pub fn after(after: std::time::Duration, v: T) -> Deferred<T> {
        let (d, done) = Deferred::pending();
        crate::timers::set_timeout(after, move || done(v));
        d
    }

    /// The value, when resolved.
    pub fn get(&self) -> Option<T>
    where
        T: Clone,
    {
        match &*self.0.borrow() {
            State::Done(v) => Some(v.clone()),
            State::Pending(_) => None,
        }
    }
}
