// Frame caching, xxHash comparison, and animation frame tracking for Kitty transport.

#[cfg(test)]
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use xxhash_rust::xxh3::xxh3_64_with_seed;

use crate::kitty::band_zlib::BandHashes;

#[cfg(test)]
thread_local! {
    // Test-only counter used to prove a digest is scanned once per output
    // attempt even though the result is consumed by both cache operations.
    pub(crate) static RGBA_HASH_SCANS: Cell<usize> = const { Cell::new(0) };
    // Test-only animation support override keeps transport tests independent of
    // the host terminal environment.
    pub(crate) static FORCE_ANIMATION_SUPPORT: Cell<Option<bool>> = const { Cell::new(None) };
}

/// What the terminal currently shows for each live Kitty image id.
///
/// Owned by one `Transport`: two contexts never share frame state.
#[derive(Debug, Default)]
pub(crate) struct FrameCache {
    // Next animation frame number for each live Kitty image id. A missing
    // entry means the image has not been transmitted by this context yet.
    frames: HashMap<u32, u32>,
    // Last direct-transport payload for each live Kitty image id. The render
    // loop can revisit an unchanged target many times; avoid flooding the sink
    // with identical animation frames while still allowing real pixels to
    // update immediately.
    hashes: HashMap<u32, u64>,
    // Image ids whose latest full-frame attempt was identical to the recorded payload (so
    // skipped): the next one is likely to repeat, which decides the order of hash and copy.
    repeats: HashSet<u32>,
    // Dimensions of the root canvas last transmitted for each live Kitty image
    // id. Kitty animation frames belong to that root canvas; a target resize
    // therefore requires a fresh image transmit rather than an animation
    // update with a different `s`/`v` pair.
    geometries: HashMap<u32, (u32, u32)>,
    // The target whose pixels the terminal's copy of each image was last transmitted from
    // (partial emission only). A patch is a delta over exactly that image, so it is valid
    // only for this target at this size.
    patch_bases: HashMap<u32, (u64, u32, u32)>,
}

impl FrameCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn image_frame(&self, image_id: u32) -> Option<u32> {
        self.frames.get(&image_id).copied()
    }

    pub(crate) fn record_image_frame(&mut self, image_id: u32, target_frame: Option<u32>) {
        let next = match target_frame {
            Some(1) => 3,
            Some(2) => 2,
            Some(_) => 3,
            None => 1,
        };
        self.frames.insert(image_id, next);
    }

    pub(crate) fn forget_image_frame(&mut self, image_id: u32) {
        self.frames.remove(&image_id);
        self.hashes.remove(&image_id);
        self.repeats.remove(&image_id);
        self.geometries.remove(&image_id);
        self.patch_bases.remove(&image_id);
    }

    pub(crate) fn clear(&mut self) {
        self.frames.clear();
        self.hashes.clear();
        self.repeats.clear();
        self.geometries.clear();
        self.patch_bases.clear();
    }

    /// The terminal's copy of `image_id` now equals `target` (`width` x `height`).
    pub(crate) fn record_patch_base(&mut self, image_id: u32, target: u64, width: u32, height: u32) {
        self.patch_bases.insert(image_id, (target, width, height));
    }

    /// Whether the terminal's copy of `image_id` was transmitted from `target` at this size.
    pub(crate) fn has_patch_base(&self, image_id: u32, target: u64, width: u32, height: u32) -> bool {
        self.patch_bases.get(&image_id) == Some(&(target, width, height)) && self.image_frame(image_id).is_some()
    }

    /// The terminal's copy no longer corresponds to any target (a patch may be half-written).
    pub(crate) fn forget_patch_base(&mut self, image_id: u32) {
        self.patch_bases.remove(&image_id);
    }

    pub(crate) fn image_geometry(&self, image_id: u32) -> Option<(u32, u32)> {
        self.geometries.get(&image_id).copied()
    }

    pub(crate) fn record_image_geometry(&mut self, image_id: u32, width: u32, height: u32) {
        self.geometries.insert(image_id, (width, height));
    }

    pub(crate) fn payload_unchanged(&self, image_id: u32, digest: u64) -> bool {
        self.hashes.get(&image_id).copied() == Some(digest)
    }

    pub(crate) fn record_payload(&mut self, image_id: u32, digest: u64) {
        self.hashes.insert(image_id, digest);
        self.repeats.remove(&image_id);
    }

    /// The latest attempt for `image_id` was identical to the recorded payload.
    pub(crate) fn note_repeat(&mut self, image_id: u32) {
        self.repeats.insert(image_id);
    }

    /// Whether the latest attempt for `image_id` was an identical repeat.
    pub(crate) fn repeated_last(&self, image_id: u32) -> bool {
        self.repeats.contains(&image_id)
    }

    /// Drop only the payload digest: the terminal's copy no longer matches it.
    pub(crate) fn forget_payload(&mut self, image_id: u32) {
        self.hashes.remove(&image_id);
        self.repeats.remove(&image_id);
    }

    pub(crate) fn needs_full_transmit(&self, image_id: u32, width: u32, height: u32) -> bool {
        !animation_supported()
            || self.image_frame(image_id).is_none()
            || self.image_geometry(image_id) != Some((width, height))
    }
}

pub(crate) fn next_animation_frame(existing_frame: Option<u32>) -> (u32, u32, bool) {
    // returns (target_frame, compose_frame, is_replacement)
    match existing_frame {
        None => (1, 1, false),
        Some(1) => (2, 1, false), // Frame 2 is appended (first time)
        Some(2) => (1, 2, true),  // Frame 1 is replaced (r=1)
        Some(_) => (2, 1, true),  // Frame 2 is replaced (r=2)
    }
}

pub(crate) fn animation_supported() -> bool {
    #[cfg(test)]
    if let Some(forced) = FORCE_ANIMATION_SUPPORT.with(|c| c.get()) {
        return forced;
    }
    let vexart_kitty_animation = std::env::var("VEXART_KITTY_ANIMATION").ok();
    animation_supported_from_env(vexart_kitty_animation.as_deref())
}

pub(crate) fn animation_supported_from_env(vexart_kitty_animation: Option<&str>) -> bool {
    vexart_kitty_animation == Some("1")
}

#[cfg(test)]
pub(crate) fn payload_hash(rgba: &[u8], width: u32, height: u32, col: i32, row: i32, z: i32) -> u64 {
    payload_hash_banded(&BandHashes::scan(rgba, width), width, height, col, row, z)
}

/// The payload digest from already-computed band hashes: the one pixel scan a
/// direct emit needs serves both this dedup digest and the band cache.
pub(crate) fn payload_hash_banded(
    bands: &BandHashes,
    width: u32,
    height: u32,
    col: i32,
    row: i32,
    z: i32,
) -> u64 {
    // Placement fields are hashed as one fixed-width record, seeded with the
    // pixel digest, so pixels and geometry both feed the full XXH3 avalanche.
    let mut placement = [0u8; 20];
    placement[0..4].copy_from_slice(&width.to_le_bytes());
    placement[4..8].copy_from_slice(&height.to_le_bytes());
    placement[8..12].copy_from_slice(&col.to_le_bytes());
    placement[12..16].copy_from_slice(&row.to_le_bytes());
    placement[16..20].copy_from_slice(&z.to_le_bytes());
    xxh3_64_with_seed(&placement, bands.pixels_digest())
}
