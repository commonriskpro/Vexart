//! Cost of the `El::class` utility-class mapper: a cache hit (the string was parsed before) and
//! a miss (parse, resolve, cache), against the typed builder doing the same styling.
//!
//! cargo run --release -p vexart-rs --example classbench

use std::time::Instant;
use vexart_rs::boxed;
use vexart_rs::framework::class;
use vexart_rs::style::*;

#[cfg(feature = "count-alloc")]
#[global_allocator]
static ALLOC: vexart_rs::alloc_count::Counting = vexart_rs::alloc_count::Counting;

fn allocs() -> u64 {
    #[cfg(feature = "count-alloc")]
    return vexart_rs::alloc_count::snapshot().0;
    #[cfg(not(feature = "count-alloc"))]
    0
}

fn main() {
    let root = vexart_rs::reactive::create_root(run);
    root.dispose();
}

fn run() {
    const N: usize = 20_000;
    let sample = "flex flex-col gap-2 p-4 bg-card text-foreground rounded-lg border border-border w-full h-10 hover:bg-accent";
    // Typed builder baseline.
    let a0 = allocs();
    let t = Instant::now();
    for _ in 0..N {
        std::hint::black_box(boxed().column().gap(8.0).padding(16.0).radius(8.0).border(Border { width: 1.0, color: rgba(0x333333ff) }).width(pct(100.0)).height(40.0).bg(rgba(0x1e1e2eff)).hover_bg(rgba(0x2a2a40ff)));
    }
    let typed = t.elapsed().as_secs_f64() * 1e9 / N as f64;
    let typed_allocs = (allocs() - a0) as f64 / N as f64;
    // Hit: the same string every time.
    class::clear_cache();
    let _ = boxed().class(sample);
    let a0 = allocs();
    let t = Instant::now();
    for _ in 0..N {
        std::hint::black_box(boxed().class(sample));
    }
    let hit = t.elapsed().as_secs_f64() * 1e9 / N as f64;
    let hit_allocs = (allocs() - a0) as f64 / N as f64;
    // Miss: a distinct string each time (the width utility differs), the cache cleared when full.
    let strings: Vec<String> = (0..N).map(|i| format!("flex flex-col gap-2 p-4 bg-card rounded-lg border w-[{}px] h-10 hover:bg-accent", 100 + i)).collect();
    class::clear_cache();
    let a0 = allocs();
    let t = Instant::now();
    for s in &strings {
        std::hint::black_box(boxed().class(s));
    }
    let miss = t.elapsed().as_secs_f64() * 1e9 / N as f64;
    let miss_allocs = (allocs() - a0) as f64 / N as f64;
    println!("typed builder : {typed:>8.0} ns/node  {typed_allocs:>5.1} allocs");
    println!("class (hit)   : {hit:>8.0} ns/node  {hit_allocs:>5.1} allocs");
    println!("class (miss)  : {miss:>8.0} ns/node  {miss_allocs:>5.1} allocs");
}
