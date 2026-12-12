//! Transitions and springs: they move a bound property from frame requests, and leave nothing
//! scheduled once settled.

mod common;

use common::app;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use vexart_rs::anim::{create_spring, create_transition, Animation, Easing, SpringConfig, TransitionConfig};
use vexart_rs::style::*;
use vexart_rs::{boxed, frames, timers};

fn pump(a: &mut vexart_rs::App, ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
    a.run_frame_callbacks(Instant::now());
    a.update();
}

fn slot() -> Rc<RefCell<Option<Animation>>> {
    Rc::new(RefCell::new(None))
}

#[test]
fn test_transition_moves_a_bound_property_then_leaves_nothing_scheduled() {
    let s = slot();
    let s2 = s.clone();
    let mut a = app(100, 100, move || {
        let anim = create_transition(0.0, TransitionConfig { duration: Duration::from_millis(60), easing: Easing::Linear, ..Default::default() });
        *s2.borrow_mut() = Some(anim.clone());
        boxed().width(px(10.0)).height(px(10.0)).bg(rgba(0xffffffff)).opacity(move || anim.get())
    });
    let anim = s.borrow().clone().unwrap();
    a.update();
    assert_eq!(a.in_root(frames::pending_count), 0, "idle before the first target");
    assert!(!a.frame_requested());
    a.in_root(|| anim.set(1.0));
    assert_eq!(a.in_root(frames::pending_count), 1);
    assert!(a.frame_requested());
    assert_eq!(a.in_root(timers::timer_count), 0, "an animation has no timer of its own");
    pump(&mut a, 20);
    let mid = anim.get_untracked();
    assert!(mid > 0.0 && mid < 1.0, "in flight: {mid}");
    pump(&mut a, 80);
    assert_eq!(anim.get_untracked(), 1.0);
    assert_eq!(a.in_root(frames::pending_count), 0, "settled: nothing is requested");
    assert!(!anim.is_animating());
}

#[test]
fn test_spring_settles_on_its_target() {
    let s = slot();
    let s2 = s.clone();
    let mut a = app(50, 50, move || {
        let anim = create_spring(0.0, SpringConfig { stiffness: 600.0, damping: 40.0, ..Default::default() });
        *s2.borrow_mut() = Some(anim);
        boxed()
    });
    let anim = s.borrow().clone().unwrap();
    a.in_root(|| anim.set(10.0));
    let t0 = Instant::now();
    while anim.is_animating() && t0.elapsed() < Duration::from_secs(3) {
        pump(&mut a, 16);
    }
    assert_eq!(anim.get_untracked(), 10.0);
    assert_eq!(a.in_root(frames::pending_count), 0);
}

#[test]
fn test_easing_curves_hit_their_ends() {
    for e in [Easing::Linear, Easing::EaseIn, Easing::EaseOut, Easing::EaseInOut, Easing::EaseInOutCubic, Easing::EaseOutQuart, Easing::CubicBezier(0.4, 0.0, 0.2, 1.0)] {
        assert!(e.apply(0.0).abs() < 1e-3, "{e:?} starts at 0");
        assert!((e.apply(1.0) - 1.0).abs() < 1e-3, "{e:?} ends at 1");
    }
    assert!(Easing::EaseOut.apply(0.5) > 0.5 && Easing::EaseIn.apply(0.5) < 0.5);
}

#[test]
fn test_a_frame_advances_the_animation_by_time_not_by_count() {
    let s = slot();
    let s2 = s.clone();
    let mut a = app(50, 50, move || {
        *s2.borrow_mut() = Some(create_transition(0.0, TransitionConfig { duration: Duration::from_millis(1000), easing: Easing::Linear, ..Default::default() }));
        boxed()
    });
    let anim = s.borrow().clone().unwrap();
    let t0 = Instant::now();
    a.in_root(|| anim.set(1.0));
    // One frame that starts 500 ms later is half way; a request is made for the next one.
    assert_eq!(a.run_frame_callbacks(t0 + Duration::from_millis(500)), 1);
    let half = anim.get_untracked();
    assert!((0.45..0.55).contains(&half), "half way: {half}");
    assert!(anim.is_animating());
    // The next frame, past the end, lands on the target and requests nothing.
    assert_eq!(a.run_frame_callbacks(t0 + Duration::from_millis(1500)), 1);
    assert_eq!(anim.get_untracked(), 1.0);
    assert!(!anim.is_animating() && !a.frame_requested());
    assert_eq!(a.run_frame_callbacks(t0 + Duration::from_millis(2000)), 0);
}

#[test]
fn test_stop_withdraws_the_request_and_frame_drives_the_callbacks() {
    let s = slot();
    let s2 = s.clone();
    let mut a = app(50, 50, move || {
        *s2.borrow_mut() = Some(create_transition(0.0, TransitionConfig { duration: Duration::from_millis(40), easing: Easing::Linear, ..Default::default() }));
        boxed()
    });
    let anim = s.borrow().clone().unwrap();
    a.in_root(|| anim.set(1.0));
    a.in_root(|| anim.stop());
    assert!(!a.frame_requested() && !anim.is_animating());
    // `App::frame` (unpaced, called directly) runs the pending requests itself.
    a.in_root(|| anim.set(1.0));
    let t0 = Instant::now();
    while anim.is_animating() && t0.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(5));
        a.frame().expect("frame");
    }
    assert_eq!(anim.get_untracked(), 1.0);
}
