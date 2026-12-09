//! Counting global allocator (feature `count-alloc`): number of allocation calls and bytes, plus
//! an optional backtrace recorder that attributes every allocation of a measured window to the
//! code that made it.
//!
//! Usage for attribution (needs symbols: build with `CARGO_PROFILE_RELEASE_STRIP=none`):
//! `trace_arm(true)` before the window, `trace_arm(false)` after, then `trace_report(top)`.
//! Frames are captured with `libc::backtrace` into a static buffer (no allocation happens while
//! recording) and symbolised with `dladdr` only when the report is printed.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

/// The counting global allocator: install it with `#[global_allocator]` to read allocation counts.
pub struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

const DEPTH: usize = 24;
const SLOTS: usize = 200_000;
static ARMED: AtomicBool = AtomicBool::new(false);
static USED: AtomicUsize = AtomicUsize::new(0);
static STACKS: [AtomicUsize; SLOTS * DEPTH] = [const { AtomicUsize::new(0) }; SLOTS * DEPTH];
static SIZES: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];

unsafe extern "C" {
    fn backtrace(buf: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
}

thread_local! {
    static RECORDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[inline(never)]
fn record(size: usize) {
    if !ARMED.load(Relaxed) {
        return;
    }
    let busy = RECORDING.try_with(|r| r.replace(true)).unwrap_or(true);
    if busy {
        return;
    }
    let slot = USED.fetch_add(1, Relaxed);
    if slot < SLOTS {
        let mut frames = [std::ptr::null_mut::<libc::c_void>(); DEPTH];
        let n = unsafe { backtrace(frames.as_mut_ptr(), DEPTH as libc::c_int) } as usize;
        for (i, f) in frames.iter().enumerate().take(n) {
            STACKS[slot * DEPTH + i].store(*f as usize, Relaxed);
        }
        SIZES[slot].store(size, Relaxed);
    }
    let _ = RECORDING.try_with(|r| r.set(false));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        LIVE.fetch_add(layout.size() as i64, Relaxed);
        record(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as i64, Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(new_size as u64, Relaxed);
        LIVE.fetch_add(new_size as i64 - layout.size() as i64, Relaxed);
        record(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// `(allocation calls, bytes requested)` since process start.
pub fn snapshot() -> (u64, u64) {
    (ALLOCS.load(Relaxed), BYTES.load(Relaxed))
}

/// Bytes currently allocated through the global allocator (requested sizes, not pages).
pub fn live_bytes() -> i64 {
    LIVE.load(Relaxed)
}

/// Starts or stops recording backtraces of allocations. Arming clears earlier records.
pub fn trace_arm(on: bool) {
    if on {
        USED.store(0, Relaxed);
        // First backtrace call may allocate inside dyld; do it before recording.
        let mut warm = [std::ptr::null_mut::<libc::c_void>(); 4];
        unsafe { backtrace(warm.as_mut_ptr(), 4) };
    }
    ARMED.store(on, Relaxed);
}

/// Demangles a legacy Rust symbol (`_ZN4core3fmt...E`), dropping the hash segment.
fn demangle(sym: &str) -> String {
    let Some(rest) = sym.strip_prefix("_ZN").or_else(|| sym.strip_prefix("__ZN")) else { return sym.to_owned() };
    let mut out: Vec<&str> = Vec::new();
    let mut s = rest;
    while let Some(pos) = s.find(|c: char| !c.is_ascii_digit()) {
        if pos == 0 {
            break;
        }
        let Ok(n) = s[..pos].parse::<usize>() else { break };
        let body = &s[pos..];
        if body.len() < n {
            break;
        }
        out.push(&body[..n]);
        s = &body[n..];
    }
    if out.last().is_some_and(|l| l.starts_with('h') && l.len() == 17) {
        out.pop();
    }
    let mut joined = out.join("::");
    for (from, to) in [("_$LT$", "<"), ("$LT$", "<"), ("$GT$", ">"), ("$u20$", " "), ("$C$", ","), ("$u7b$", "{"), ("$u7d$", "}"), ("$RF$", "&"), ("..", "::")] {
        joined = joined.replace(from, to);
    }
    joined
}

fn symbol(addr: usize) -> String {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    // `addr - 1`: a return address may point past the call into the next function.
    if unsafe { libc::dladdr((addr - 1) as *const libc::c_void, &mut info) } == 0 || info.dli_sname.is_null() {
        return format!("?{addr:x}");
    }
    let name = unsafe { std::ffi::CStr::from_ptr(info.dli_sname) }.to_string_lossy().into_owned();
    demangle(&name)
}

fn owner(sym: &str) -> &'static str {
    const KNOWN: [(&str, &str); 14] = [
        ("vexart_rs", "vexart-rs"),
        ("taffy", "taffy"),
        ("sycamore_reactive", "sycamore-reactive"),
        ("vexart_core", "vexart-core"),
        ("wgpu_core", "wgpu/metal"),
        ("wgpu_hal", "wgpu/metal"),
        ("wgpu_types", "wgpu/metal"),
        ("wgpu", "wgpu/metal"),
        ("naga", "wgpu/metal"),
        ("objc2_metal", "wgpu/metal"),
        ("metal", "wgpu/metal"),
        ("objc2", "wgpu/metal"),
        ("block2", "wgpu/metal"),
        ("objc", "wgpu/metal"),
    ];
    // The earliest known crate named in the symbol (a trait impl names the trait's crate too).
    let mut best: Option<(usize, &'static str)> = None;
    for (name, label) in KNOWN {
        let mut from = 0;
        while let Some(i) = sym[from..].find(name) {
            let at = from + i;
            let before_ok = at == 0 || !sym.as_bytes()[at - 1].is_ascii_alphanumeric() && sym.as_bytes()[at - 1] != b'_';
            let after_ok = sym[at + name.len()..].starts_with("::");
            if before_ok && after_ok {
                if best.is_none_or(|(p, _)| at < p) {
                    best = Some((at, label));
                }
                break;
            }
            from = at + name.len();
        }
    }
    best.map_or("", |b| b.1)
}

/// Prints allocation counts by owner (the innermost frame inside a known crate) and the `top`
/// most frequent stacks (innermost known frames first) to stderr; returns the recorded count.
pub fn trace_report(label: &str, frames: u64, top: usize) -> usize {
    use std::collections::HashMap;
    let n = USED.load(Relaxed).min(SLOTS);
    let mut by_owner: HashMap<&'static str, (u64, u64)> = HashMap::new();
    let mut by_stack: HashMap<String, (u64, u64)> = HashMap::new();
    let mut cache: HashMap<usize, String> = HashMap::new();
    for slot in 0..n {
        let mut chain: Vec<String> = Vec::new();
        for i in 0..DEPTH {
            let a = STACKS[slot * DEPTH + i].load(Relaxed);
            if a == 0 {
                break;
            }
            chain.push(cache.entry(a).or_insert_with(|| symbol(a)).clone());
        }
        let size = SIZES[slot].load(Relaxed) as u64;
        // Skip the recorder and allocator frames.
        let useful: Vec<&String> = chain.iter().filter(|s| !s.contains("alloc_count")).collect();
        let who = useful.iter().map(|s| owner(s)).find(|o| !o.is_empty()).unwrap_or("std/other");
        let e = by_owner.entry(who).or_default();
        e.0 += 1;
        e.1 += size;
        let only = std::env::var("VEXART_ALLOC_OWNER").ok();
        if only.as_deref().is_some_and(|o| o != who) {
            continue;
        }
        let key = useful.iter().filter(|s| !owner(s).is_empty() || only.is_some()).take(if only.is_some() { 9 } else { 5 }).map(|s| s.as_str()).collect::<Vec<_>>().join(" < ");
        let key = if key.is_empty() { useful.iter().take(6).map(|s| s.as_str()).collect::<Vec<_>>().join(" < ") } else { key };
        let e = by_stack.entry(key).or_default();
        e.0 += 1;
        e.1 += size;
    }
    let f = frames.max(1) as f64;
    eprintln!("== alloc trace [{label}]: {n} allocations over {frames} frames ({:.1}/frame){}", n as f64 / f, if USED.load(Relaxed) > SLOTS { " TRUNCATED" } else { "" });
    let mut owners: Vec<_> = by_owner.into_iter().collect();
    owners.sort_by_key(|o| std::cmp::Reverse(o.1.0));
    for (o, (c, b)) in owners {
        eprintln!("  owner {o:<18} {:>8.1}/frame {:>10.0} B/frame", c as f64 / f, b as f64 / f);
    }
    let mut stacks: Vec<_> = by_stack.into_iter().collect();
    stacks.sort_by_key(|o| std::cmp::Reverse(o.1.0));
    for (s, (c, b)) in stacks.into_iter().take(top) {
        eprintln!("  {:>7.1}/frame {:>8.0} B  {s}", c as f64 / f, b as f64 / f);
    }
    n
}
