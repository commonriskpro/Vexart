//! Background tasks, `use_query` / `use_mutation` and asynchronous form validators.

mod common;

use common::app;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use vexart_rs::data::{use_mutation, use_query, MutationOptions, Query, QueryOptions};
use vexart_rs::headless::form::{form, Form};
use vexart_rs::tasks::{self, Deferred};
use vexart_rs::{boxed, App};

fn wait(a: &App) {
    assert!(a.in_root(|| tasks::wait_idle(3000)), "tasks finished");
}

#[test]
fn test_spawn_delivers_on_the_app_thread() {
    let got = Rc::new(Cell::new(0));
    let g = got.clone();
    let a = app(10, 10, || {
        tasks::spawn(|| 6 * 7, move |v| g.set(v));
        boxed()
    });
    wait(&a);
    assert_eq!(got.get(), 42);
    assert_eq!(a.in_root(tasks::active), 0);
}

#[test]
fn test_deferred_resolves_once_and_runs_late_callbacks_immediately() {
    let (d, done) = Deferred::<u32>::pending();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    d.then(move |v| s.borrow_mut().push(*v));
    done(5);
    done(9);
    let s = seen.clone();
    d.then(move |v| s.borrow_mut().push(*v + 100));
    assert_eq!(*seen.borrow(), vec![5, 105]);
    assert_eq!(d.get(), Some(5));
}

#[test]
fn test_query_loads_data_and_reports_errors_and_retries() {
    let q: Rc<RefCell<Option<Query<u32>>>> = Rc::default();
    let q2 = q.clone();
    let tries = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let t2 = tries.clone();
    let a = app(10, 10, move || {
        *q2.borrow_mut() = Some(use_query(
            move || {
                let n = t2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if n < 2 { Err(format!("fail {n}")) } else { Ok(7) }
            },
            QueryOptions { retry: 2, retry_delay: Duration::from_millis(5), ..QueryOptions::default() },
        ));
        boxed()
    });
    let q = q.borrow_mut().take().unwrap();
    assert!(a.in_root(|| q.loading.get_untracked()), "loading starts at once");
    // Retries come from timers: pump tasks and timers until done.
    let start = std::time::Instant::now();
    while a.in_root(|| q.data.get_clone_untracked()).is_none() && start.elapsed() < Duration::from_secs(3) {
        a.in_root(|| {
            tasks::run_ready();
            vexart_rs::timers::run_due(std::time::Instant::now());
        });
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(a.in_root(|| q.data.get_clone_untracked()), Some(7));
    assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 3, "two failures were retried");
    assert!(a.in_root(|| !q.loading.get_untracked() && q.error.get_clone_untracked().is_none()));
}

#[test]
fn test_query_error_without_retries() {
    let q: Rc<RefCell<Option<Query<u32>>>> = Rc::default();
    let q2 = q.clone();
    let a = app(10, 10, move || {
        *q2.borrow_mut() = Some(use_query(|| Err("boom".to_owned()), QueryOptions::default()));
        boxed()
    });
    wait(&a);
    let q = q.borrow_mut().take().unwrap();
    assert_eq!(a.in_root(|| q.error.get_clone_untracked()), Some("boom".to_owned()));
    assert!(a.in_root(|| q.data.get_clone_untracked().is_none()));
}

#[test]
fn test_mutation_optimistic_update_rolls_back_on_error() {
    let m: Rc<RefCell<Option<vexart_rs::data::Mutation<i32, i32>>>> = Rc::default();
    let m2 = m.clone();
    let settled = Rc::new(Cell::new(0));
    let s = settled.clone();
    let a = app(10, 10, move || {
        let opts = MutationOptions {
            on_mutate: Some(Rc::new(|v: &i32| Some(*v))),
            on_settled: Some(Rc::new(move |_, _, _| s.set(s.get() + 1))),
            ..MutationOptions::default()
        };
        *m2.borrow_mut() = Some(use_mutation(|v: i32| if v < 0 { Err("negative".to_owned()) } else { Ok(v * 2) }, opts));
        boxed()
    });
    let m = m.borrow_mut().take().unwrap();
    a.in_root(|| m.mutate(4));
    assert_eq!(a.in_root(|| m.data.get_clone_untracked()), Some(4), "optimistic value first");
    wait(&a);
    assert_eq!(a.in_root(|| m.data.get_clone_untracked()), Some(8));
    a.in_root(|| m.mutate(-1));
    wait(&a);
    assert_eq!(a.in_root(|| m.data.get_clone_untracked()), Some(8), "rolled back to the previous data");
    assert_eq!(a.in_root(|| m.error.get_clone_untracked()), Some("negative".to_owned()));
    assert_eq!(settled.get(), 2);
}

fn build_form(submitted: Rc<RefCell<Vec<String>>>) -> Form {
    form()
        .validated("name", "ada", |v, _| v.is_empty().then(|| "required".to_owned()))
        .validated_async("name", |v, _| {
            let v = v.to_owned();
            Deferred::spawn(move || {
                std::thread::sleep(Duration::from_millis(10));
                (v == "taken").then(|| "already taken".to_owned())
            })
        })
        .build(move |vals| submitted.borrow_mut().push(vals["name"].clone()))
}

#[test]
fn test_async_validator_blocks_submit_with_its_error_and_allows_a_good_value() {
    let out = Rc::new(RefCell::new(Vec::new()));
    let f: Rc<RefCell<Option<Form>>> = Rc::default();
    let (f2, o2) = (f.clone(), out.clone());
    let a = app(10, 10, move || {
        *f2.borrow_mut() = Some(build_form(o2));
        boxed()
    });
    let f = f.borrow_mut().take().unwrap();
    a.in_root(|| {
        f.set_value("name", "taken");
        f.submit();
    });
    assert!(a.in_root(|| f.submitting.get_untracked()), "submitting while the validator runs");
    wait(&a);
    assert_eq!(a.in_root(|| f.field("name").error.get_clone_untracked()), Some("already taken".to_owned()));
    assert!(out.borrow().is_empty());
    assert!(!a.in_root(|| f.submitting.get_untracked()));
    a.in_root(|| {
        f.set_value("name", "free");
        f.field("name").error.set(None);
        f.submit();
    });
    wait(&a);
    assert_eq!(*out.borrow(), vec!["free".to_owned()]);
    assert!(!a.in_root(|| f.submitting.get_untracked()));
}

#[test]
fn test_reset_drops_the_result_of_a_validation_in_flight() {
    let out = Rc::new(RefCell::new(Vec::new()));
    let f: Rc<RefCell<Option<Form>>> = Rc::default();
    let (f2, o2) = (f.clone(), out.clone());
    let a = app(10, 10, move || {
        *f2.borrow_mut() = Some(build_form(o2));
        boxed()
    });
    let f = f.borrow_mut().take().unwrap();
    a.in_root(|| f.submit());
    a.in_root(|| f.reset());
    wait(&a);
    assert!(out.borrow().is_empty(), "the stale validation did not submit");
}

#[test]
fn test_a_panicking_task_reports_an_error_and_releases_its_count() {
    let got: Rc<RefCell<Option<Result<u32, String>>>> = Rc::default();
    let g = got.clone();
    let a = app(10, 10, move || {
        tasks::spawn_result(|| -> u32 { panic!("task blew up") }, move |r| *g.borrow_mut() = Some(r));
        boxed()
    });
    wait(&a);
    let r = got.borrow_mut().take().expect("done ran");
    assert!(r.as_ref().is_err_and(|e| e.contains("task blew up")), "{r:?}");
    assert_eq!(a.in_root(tasks::active), 0, "the count is released");
    // The plain `spawn` stays quiet but is counted as finished too.
    a.in_root(|| tasks::spawn(|| -> u32 { panic!("quiet") }, |_| unreachable!()));
    wait(&a);
    assert_eq!(a.in_root(tasks::active), 0);
    // And the next task still runs.
    let ok = Rc::new(Cell::new(0));
    let o = ok.clone();
    a.in_root(|| tasks::spawn(|| 5, move |v| o.set(v)));
    wait(&a);
    assert_eq!(ok.get(), 5);
}

#[test]
fn test_a_panicking_query_fetch_is_a_query_error_and_a_deferred_can_fall_back() {
    let q: Rc<RefCell<Option<Query<u32>>>> = Rc::default();
    let q2 = q.clone();
    let a = app(10, 10, move || {
        *q2.borrow_mut() = Some(use_query(|| -> Result<u32, String> { panic!("fetch exploded") }, QueryOptions::default()));
        boxed()
    });
    wait(&a);
    let q = q.borrow_mut().take().unwrap();
    assert!(a.in_root(|| q.error.get_clone_untracked()).is_some_and(|e| e.contains("fetch exploded")));
    assert!(!a.in_root(|| q.loading.get_untracked()), "no longer loading");
    let d = a.in_root(|| Deferred::spawn_or(|| -> u32 { panic!("x") }, |_| 99));
    wait(&a);
    assert_eq!(d.get(), Some(99));
}
