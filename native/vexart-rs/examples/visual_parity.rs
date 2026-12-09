//! Optional cross-check: renders the scenes of `scripts/visual-test/scenes` (their Rust equivalents live in
//! `tests/scenes`) and compares them with the TypeScript goldens.
//!
//!   cargo run --release -p vexart-rs --example visual_parity -- OUTDIR [scene...]
//!
//! Prints one line per scene (mean channel difference, share of pixels differing by more than 4)
//! and writes `NAME.png` (Rust), `NAME.ref.png` and `NAME.diff.png` to OUTDIR.

#[path = "../tests/scenes/mod.rs"]
mod scenes;
#[path = "common/png.rs"]
mod png_out;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("OUTDIR");
    std::fs::create_dir_all(&dir).unwrap();
    let only: Vec<String> = args.collect();
    for name in scenes::NAMES.iter().filter(|n| only.is_empty() || only.iter().any(|o| o == *n)) {
        let Some((w, h, px, json)) = scenes::render(name) else {
            println!("{name:34} unsupported");
            continue;
        };
        png_out::png(&format!("{dir}/{name}.png"), &px, w as usize, h as usize, 1);
        std::fs::write(format!("{dir}/{name}.json"), json).unwrap();
        let Some((rw, rh, refpx)) = scenes::reference(name) else {
            println!("{name:34} no reference");
            continue;
        };
        if (rw, rh) != (w, h) {
            println!("{name:34} size mismatch {w}x{h} vs {rw}x{rh}");
            continue;
        }
        let (mean, over) = scenes::diff(&px, &refpx, 4);
        println!("{name:34} mean {mean:6.3}  over4 {over:6.2}%");
        png_out::png(&format!("{dir}/{name}.ref.png"), &refpx, w as usize, h as usize, 1);
        let d: Vec<u8> = px.chunks_exact(4).zip(refpx.chunks_exact(4)).flat_map(|(a, b)| {
            let m = (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap();
            let v = m.saturating_mul(4);
            [v, v, v, 255]
        }).collect();
        png_out::png(&format!("{dir}/{name}.diff.png"), &d, w as usize, h as usize, 1);
    }
}
