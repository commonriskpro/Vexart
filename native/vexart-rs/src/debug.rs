//! Debug controls: the counterparts of the TypeScript engine's `debugDumpTree`, `setDebug` /
//! `toggleDebug` / `isDebugEnabled`, `debugStatsLine` and `getImageCacheStats`.

use crate::app::{App, FrameTimes};
use crate::tree::NodeId;
use std::cell::Cell;
use std::fmt::Write;

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
}

/// Turn the debug overlay flag on or off (the application draws its own overlay from
/// [`stats_line`]; the flag is the shared switch, like the TypeScript one).
pub fn set_debug(on: bool) {
    ENABLED.with(|e| e.set(on));
}

/// Flip the debug flag and return the new value.
pub fn toggle_debug() -> bool {
    ENABLED.with(|e| {
        e.set(!e.get());
        e.get()
    })
}

/// Whether the debug flag is on.
pub fn is_debug_enabled() -> bool {
    ENABLED.with(Cell::get)
}

/// A one-line summary of a frame: phase times, applied changes, glyphs, payload.
pub fn stats_line(t: &FrameTimes) -> String {
    format!(
        "layout {:.2}ms build {:.2}ms submit {:.2}ms present {:.2}ms | {} changes, {} glyphs, {} B",
        t.layout_ns as f64 / 1e6,
        t.build_ns as f64 / 1e6,
        t.submit_ns as f64 / 1e6,
        t.present_ns as f64 / 1e6,
        t.applied,
        t.glyphs,
        t.payload_bytes
    )
}

/// Cache statistics of decoded images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImageCacheStats {
    /// Decoded images held as GPU textures.
    pub entries: usize,
    /// Images still being decoded.
    pub pending: usize,
}

impl App {
    /// An indented dump of the node tree: kind, rectangle, text and flags (`debugDumpTree`).
    pub fn debug_dump_tree(&self) -> String {
        fn walk(app: &App, id: NodeId, depth: usize, out: &mut String) {
            let Some(n) = app.tree().node(id) else { return };
            let r = app.tree().rect(id).unwrap_or([0.0; 4]);
            let _ = write!(out, "{:indent$}{:?} [{:.0},{:.0} {:.0}x{:.0}]", "", n.kind, r[0], r[1], r[2], r[3], indent = depth * 2);
            if n.style.hidden {
                out.push_str(" hidden");
            }
            if n.style.abs.is_some() {
                out.push_str(" abs");
            }
            if !n.text.is_empty() {
                let _ = write!(out, " {:?}", n.text);
            }
            out.push('\n');
            for c in app.tree().children(id) {
                walk(app, c, depth + 1, out);
            }
        }
        let mut out = String::new();
        if let Some(root) = self.tree().root() {
            walk(self, root, 0, &mut out);
        }
        out
    }

    /// Decoded-image cache statistics (`getImageCacheStats`).
    pub fn image_cache_stats(&self) -> ImageCacheStats {
        let (entries, pending) = self.image_counts();
        ImageCacheStats { entries, pending }
    }
}
