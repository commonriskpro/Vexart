//! Data hooks: [`use_query`] and [`use_mutation`], the counterparts of the TypeScript engine's
//! `useQuery` / `useMutation`. The fetcher runs on a worker thread ([`crate::tasks`]); results
//! arrive on the app thread and land in signals, so views read `data`, `loading` and `error`
//! like any other signal. Both hooks must be called inside a reactive scope: leaving the scope
//! (a route, a `show` branch) cancels interval refetches and drops late results.

#![allow(clippy::type_complexity)]

use crate::reactive::{create_signal, on_cleanup, Signal};
use crate::tasks;
use crate::timers;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Options of [`use_query`] (same fields as the TypeScript `QueryOptions`).
#[derive(Clone, Copy, Debug)]
pub struct QueryOptions {
    /// Fetch right away (default true); with false only `refetch` fetches.
    pub enabled: bool,
    /// Refetch every this often.
    pub refetch_interval: Option<Duration>,
    /// Extra attempts after a failure.
    pub retry: u32,
    /// Wait between attempts.
    pub retry_delay: Duration,
}

impl Default for QueryOptions {
    fn default() -> Self {
        QueryOptions { enabled: true, refetch_interval: None, retry: 0, retry_delay: Duration::from_millis(1000) }
    }
}

/// The reactive state of a query.
pub struct Query<T: 'static> {
    /// The last successful result.
    pub data: Signal<Option<T>>,
    /// A fetch is in flight (including retries).
    pub loading: Signal<bool>,
    /// The error of the last failed fetch (cleared when a new fetch starts).
    pub error: Signal<Option<String>>,
    refetch: Rc<dyn Fn()>,
}

impl<T: 'static> Query<T> {
    /// Fetch again now (a fetch already in flight is superseded: its result is dropped).
    pub fn refetch(&self) {
        (self.refetch)()
    }

    /// Replace the data by hand (an optimistic update).
    pub fn mutate(&self, f: impl FnOnce(Option<&T>) -> T) {
        let next = self.data.with_untracked(|d| f(d.as_ref()));
        self.data.set(Some(next));
    }
}

/// Run `fetch` on a worker thread and expose the outcome as signals.
pub fn use_query<T: Clone + Send + 'static>(fetch: impl Fn() -> Result<T, String> + Send + Sync + 'static, options: QueryOptions) -> Query<T> {
    let fetch = std::sync::Arc::new(fetch);
    let data: Signal<Option<T>> = create_signal(None);
    let loading = create_signal(false);
    let error: Signal<Option<String>> = create_signal(None);
    let mounted = Rc::new(Cell::new(true));
    let generation = Rc::new(Cell::new(0u64));
    // Held so cleanup can cancel a pending retry.
    let retry_timer: Rc<Cell<Option<timers::TimerId>>> = Rc::new(Cell::new(None));

    type Attempt = Rc<std::cell::RefCell<Option<Rc<dyn Fn(u32)>>>>;
    let attempt: Attempt = Rc::new(std::cell::RefCell::new(None));
    let run: Rc<dyn Fn(u32)> = {
        let (mounted, generation, fetch, retry_timer, attempt) = (mounted.clone(), generation.clone(), fetch.clone(), retry_timer.clone(), attempt.clone());
        Rc::new(move |n: u32| {
            let my = generation.get();
            let (f, m, g, rt, at) = (fetch.clone(), mounted.clone(), generation.clone(), retry_timer.clone(), attempt.clone());
            tasks::spawn_result(move || f(), move |res| {
                // A fetch that panicked is an error of the query like any other.
                let res = res.and_then(|r| r);
                if !m.get() || g.get() != my {
                    return;
                }
                match res {
                    Ok(v) => {
                        data.set(Some(v));
                        loading.set(false);
                    }
                    Err(e) if n < options.retry => {
                        let again = at.borrow().clone();
                        let (m2, g2) = (m.clone(), g.clone());
                        rt.set(Some(timers::set_timeout(options.retry_delay, move || {
                            if m2.get() && g2.get() == my {
                                if let Some(a) = again {
                                    a(n + 1);
                                }
                            }
                        })));
                        let _ = e;
                    }
                    Err(e) => {
                        error.set(Some(e));
                        loading.set(false);
                    }
                }
            });
        })
    };
    *attempt.borrow_mut() = Some(run.clone());
    let start: Rc<dyn Fn()> = {
        let (mounted, generation, run, retry_timer) = (mounted.clone(), generation.clone(), run, retry_timer.clone());
        Rc::new(move || {
            if !mounted.get() {
                return;
            }
            if let Some(t) = retry_timer.take() {
                timers::clear_timer(t);
            }
            generation.set(generation.get() + 1);
            loading.set(true);
            error.set(None);
            run(0);
        })
    };
    if options.enabled {
        start();
    }
    let interval = options.refetch_interval.filter(|d| !d.is_zero()).map(|d| {
        let s = start.clone();
        timers::set_interval(d, move || s())
    });
    on_cleanup({
        let (mounted, retry_timer, attempt) = (mounted, retry_timer, attempt);
        move || {
            mounted.set(false);
            if let Some(t) = retry_timer.take() {
                timers::clear_timer(t);
            }
            if let Some(i) = interval {
                timers::clear_timer(i);
            }
            // Break the Rc cycle attempt -> closure -> attempt.
            attempt.borrow_mut().take();
        }
    });
    Query { data, loading, error, refetch: start }
}

/// Callbacks of [`use_mutation`] (the TypeScript `MutationOptions`).
pub struct MutationOptions<T, V> {
    /// Before the request: return a value to show optimistically.
    pub on_mutate: Option<Rc<dyn Fn(&V) -> Option<T>>>,
    /// After success.
    pub on_success: Option<Rc<dyn Fn(&T, &V)>>,
    /// After failure, with the data from before the optimistic update.
    pub on_error: Option<Rc<dyn Fn(&str, &V, Option<&T>)>>,
    /// After either outcome.
    pub on_settled: Option<Rc<dyn Fn(Option<&T>, Option<&str>, &V)>>,
}

impl<T, V> Default for MutationOptions<T, V> {
    fn default() -> Self {
        MutationOptions { on_mutate: None, on_success: None, on_error: None, on_settled: None }
    }
}

/// The reactive state of a mutation.
pub struct Mutation<T: 'static, V: 'static> {
    /// The last result (also the optimistic value while in flight).
    pub data: Signal<Option<T>>,
    /// A request is in flight.
    pub loading: Signal<bool>,
    /// The last error.
    pub error: Signal<Option<String>>,
    run: Rc<dyn Fn(V)>,
    reset: Rc<dyn Fn()>,
}

impl<T: 'static, V: 'static> Mutation<T, V> {
    /// Send `variables` through the mutator.
    pub fn mutate(&self, variables: V) {
        (self.run)(variables)
    }
    /// Clear data, error and loading.
    pub fn reset(&self) {
        (self.reset)()
    }
}

/// Run `mutator` on a worker thread for each [`Mutation::mutate`] call.
pub fn use_mutation<T: Clone + Send + 'static, V: Clone + Send + 'static>(
    mutator: impl Fn(V) -> Result<T, String> + Send + Sync + 'static,
    options: MutationOptions<T, V>,
) -> Mutation<T, V> {
    let mutator = std::sync::Arc::new(mutator);
    let data: Signal<Option<T>> = create_signal(None);
    let loading = create_signal(false);
    let error: Signal<Option<String>> = create_signal(None);
    let mounted = Rc::new(Cell::new(true));
    let opts = Rc::new(options);
    let m2 = mounted.clone();
    on_cleanup(move || m2.set(false));
    let run: Rc<dyn Fn(V)> = {
        let mounted = mounted.clone();
        Rc::new(move |v: V| {
            if !mounted.get() {
                return;
            }
            loading.set(true);
            error.set(None);
            let previous = data.get_clone_untracked();
            if let Some(f) = &opts.on_mutate {
                if let Some(opt) = f(&v) {
                    data.set(Some(opt));
                }
            }
            let (mu, o, mt, vv) = (mutator.clone(), opts.clone(), mounted.clone(), v.clone());
            tasks::spawn_result(move || mu(v), move |res| {
                let res = res.and_then(|r| r);
                if !mt.get() {
                    return;
                }
                loading.set(false);
                match res {
                    Ok(t) => {
                        data.set(Some(t.clone()));
                        if let Some(f) = &o.on_success {
                            f(&t, &vv);
                        }
                        if let Some(f) = &o.on_settled {
                            f(Some(&t), None, &vv);
                        }
                    }
                    Err(e) => {
                        data.set(previous.clone());
                        error.set(Some(e.clone()));
                        if let Some(f) = &o.on_error {
                            f(&e, &vv, previous.as_ref());
                        }
                        if let Some(f) = &o.on_settled {
                            f(None, Some(&e), &vv);
                        }
                    }
                }
            });
        })
    };
    let reset: Rc<dyn Fn()> = Rc::new(move || {
        data.set(None);
        error.set(None);
        loading.set(false);
    });
    Mutation { data, loading, error, run, reset }
}
