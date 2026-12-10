//! Headless test helpers for a ported app: build the view without a terminal or GPU, find a node
//! by its text, click it, press keys. Copy this into your crate's `tests/common/mod.rs`.
#![allow(dead_code)]

use vexart_rs::{App, AppConfig, El, NodeId};

/// An app with no terminal and no GPU: layout, input and tree logic only.
pub fn app(w: u32, h: u32, view: impl FnOnce() -> El) -> App {
    App::new(AppConfig::headless(w, h), view).expect("a lazy context needs no adapter")
}

/// The first node (depth first) whose text is `needle`.
pub fn find_text(a: &App, needle: &str) -> Option<NodeId> {
    let mut stack = vec![a.tree().root()?];
    while let Some(n) = stack.pop() {
        if a.tree().node(n)?.text == needle {
            return Some(n);
        }
        stack.extend(a.tree().children(n));
    }
    None
}

/// An SGR-pixel mouse press and release at the centre of `node`, then one update.
pub fn click(a: &mut App, node: NodeId) {
    let r = a.tree().abs_rect(node).expect("laid out");
    let (x, y) = ((r[0] + r[2] / 2.0) as u32 + 1, (r[1] + r[3] / 2.0) as u32 + 1);
    a.feed(format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m").as_bytes());
    a.update();
}

/// Type text and press keys: `press(&mut a, b"abc")`, `b"\t"` Tab, `b"\r"` Enter, `b"\x1b[B"` Down.
pub fn press(a: &mut App, bytes: &[u8]) {
    a.feed(bytes);
    a.update();
}
