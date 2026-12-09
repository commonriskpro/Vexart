//! Images and canvases.
//!
//! An `image(src)` node decodes its file on one worker thread (PNG, JPEG, GIF's first frame):
//! the frame loop never waits for it. When a decode finishes the worker writes a byte to a wake
//! pipe (the run loop polls it), `App::update` uploads the pixels to the GPU on the main thread,
//! sets the node's natural size and marks it dirty, so the next frame lays it out and draws it.
//! The CPU copy of the pixels is dropped right after the upload; textures are shared between
//! nodes with the same `src` and freed when the last of them goes away.
//!
//! A `canvas(w, h, draw)` node is the same node with pixels produced by a user callback instead
//! of a decoder: `draw` runs inside a reactive effect (it re-runs when a signal it read changes),
//! fills a `Pixmap`, and the result is uploaded like a decoded image.

use crate::tree::NodeId;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use vexart_core::{Color, ImageId};

/// How an image fits its layout box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    /// Scaled to fit inside the box, keeping the aspect ratio (letterboxed).
    #[default]
    Contain,
    /// Scaled to cover the box, keeping the aspect ratio (cropped).
    Cover,
    /// Stretched to the box.
    Fill,
    /// Natural size, centred (cropped when larger than the box).
    None,
}

/// Where the pixels of an image node come from and what became of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A file path loaded asynchronously.
    File,
    /// Pixels produced by a canvas callback.
    Canvas,
}

/// Load state of an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing requested yet (or the source is empty).
    Empty,
    /// The decode is in flight.
    Loading,
    /// Decoded: natural size known; `id` is the GPU texture (None when no GPU is available).
    Ready,
    /// Decoding failed (missing file or unsupported data).
    Failed,
}

/// Per-node image data (lives in `Ext`).
pub struct ImageData {
    /// Where the pixels come from.
    pub source: Source,
    /// File path of a `Source::File` image (empty for canvases).
    pub src: String,
    /// How the image is fitted into its box.
    pub fit: Fit,
    /// Current load state.
    pub state: State,
    /// Natural size in pixels.
    pub size: [u32; 2],
    /// GPU texture, once uploaded.
    pub id: Option<ImageId>,
    /// Canvas pixels waiting for upload.
    pub pixels: Option<Rc<Vec<u8>>>,
    /// Counts every texture assigned to the node, so that a texture replaced by another one that
    /// reuses the same GPU handle is still a change (frame damage compares it).
    pub(crate) rev: u32,
}

impl ImageData {
    /// An image loaded from the file `src`.
    pub fn file(src: String, fit: Fit) -> Self {
        let state = if src.is_empty() { State::Empty } else { State::Loading };
        Self { source: Source::File, src, fit, state, size: [0; 2], id: None, pixels: None, rev: 0 }
    }

    /// A canvas of `w` x `h` pixels (ready immediately, no pixels yet).
    pub fn canvas(w: u32, h: u32, fit: Fit) -> Self {
        Self { source: Source::Canvas, src: String::new(), fit, state: State::Ready, size: [w, h], id: None, pixels: None, rev: 0 }
    }
}

/// A canvas' pixel buffer (straight-alpha RGBA8) and a few drawing helpers.
pub struct Pixmap {
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
    /// Pixels, row-major, 4 bytes per pixel.
    pub rgba: Vec<u8>,
}

impl Pixmap {
    /// A transparent `w` x `h` pixmap.
    pub fn new(w: u32, h: u32) -> Self {
        Self { w, h, rgba: vec![0; w as usize * h as usize * 4] }
    }

    /// Fill every pixel with `c`.
    pub fn clear(&mut self, c: Color) {
        for px in self.rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }

    /// Source-over a pixel (clipped to the pixmap).
    pub fn blend(&mut self, x: i32, y: i32, c: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let a = c.a as f32 / 255.0 * coverage.clamp(0.0, 1.0);
        let o = (y as usize * self.w as usize + x as usize) * 4;
        let dst = &mut self.rgba[o..o + 4];
        let da = dst[3] as f32 / 255.0;
        let out = a + da * (1.0 - a);
        if out <= 0.0 {
            return;
        }
        for (i, s) in [c.r, c.g, c.b].into_iter().enumerate() {
            dst[i] = ((s as f32 * a + dst[i] as f32 * da * (1.0 - a)) / out).round() as u8;
        }
        dst[3] = (out * 255.0).round() as u8;
    }

    /// Fill the rectangle at `(x, y)` of `w` x `h` pixels with `c`, clipped to the pixmap.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Color) {
        for yy in y.max(0)..(y + h).min(self.h as i32) {
            for xx in x.max(0)..(x + w).min(self.w as i32) {
                self.blend(xx, yy, c, 1.0);
            }
        }
    }

    /// An anti-aliased filled circle.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        let (x0, x1) = ((cx - r - 1.0).floor() as i32, (cx + r + 1.0).ceil() as i32);
        let (y0, y1) = ((cy - r - 1.0).floor() as i32, (cy + r + 1.0).ceil() as i32);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                self.blend(x, y, c, (r - d + 0.5).clamp(0.0, 1.0));
            }
        }
    }

    /// A line of `width` pixels with round-ish ends (a row of circles; fine for plots).
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: Color) {
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()) * 2.0).ceil().max(1.0) as i32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.fill_circle(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, width / 2.0, c);
        }
    }
}

/// A canvas' pixels on their way to the GPU (compared by identity, so an effect can queue it).
#[derive(Clone)]
pub struct PixelBuf(pub Rc<Vec<u8>>);

impl PartialEq for PixelBuf {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for PixelBuf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PixelBuf({} bytes)", self.0.len())
    }
}

/// Pending canvas pixels, the canvas size and the texture they replace.
pub type CanvasTake = (Rc<Vec<u8>>, [u32; 2], Option<ImageId>);

/// A texture the app must free.
#[derive(Debug, Clone, PartialEq)]
pub enum Release {
    /// The last node using the decoded file `src` is gone.
    Src(String),
    /// A texture owned by a canvas.
    Id(ImageId),
}

/// The signed crop/inset fractions (`fit` of the engine's image quad: positive crops the source
/// along that axis, negative insets the destination) of a `natural` sized image in a box.
pub fn fit_quad(fit: Fit, natural: [f32; 2], bw: f32, bh: f32) -> [f32; 2] {
    let (iw, ih) = (natural[0].max(1.0), natural[1].max(1.0));
    let (ia, ba) = (iw / ih, bw / bh.max(0.001));
    match fit {
        Fit::Fill => [0.0; 2],
        Fit::Contain => {
            if ia > ba {
                // Full width, letterboxed vertically.
                let used = (bw / ia) / bh;
                [0.0, -(1.0 - used) / 2.0]
            } else {
                let used = (bh * ia) / bw;
                [-(1.0 - used) / 2.0, 0.0]
            }
        }
        Fit::Cover => {
            if ia > ba {
                // Source is wider: crop the sides.
                let seen = ba / ia;
                [(1.0 - seen) / 2.0, 0.0]
            } else {
                let seen = ia / ba;
                [0.0, (1.0 - seen) / 2.0]
            }
        }
        Fit::None => {
            // Natural pixels: where it is smaller than the box it is inset, where larger cropped.
            let fx = bw / iw;
            let fy = bh / ih;
            let ax = if fx >= 1.0 { -(1.0 - 1.0 / fx) / 2.0 } else { (1.0 - fx) / 2.0 };
            let ay = if fy >= 1.0 { -(1.0 - 1.0 / fy) / 2.0 } else { (1.0 - fy) / 2.0 };
            [ax, ay]
        }
    }
}

/// A finished decode: the source and its RGBA pixels with size, or the error.
pub type Done = (String, std::result::Result<(Vec<u8>, u32, u32), String>);

/// A decode request / result between the main thread and the worker.
struct Job {
    src: String,
}

struct Decoded {
    src: String,
    result: Result<(Vec<u8>, u32, u32), String>,
}

/// Decoded images shared by `src`.
pub struct Entry {
    /// GPU texture, `None` when no GPU is available.
    pub id: Option<ImageId>,
    /// Natural size in pixels.
    pub size: [u32; 2],
    /// Number of nodes using the entry.
    pub users: u32,
}

/// The decode worker, the `src` -> texture cache and the nodes waiting for a decode.
pub struct Loader {
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Decoded>>,
    wake: [i32; 2],
    /// Requests that could not reach a worker, reported as failed decodes by `poll`.
    failed: Vec<Done>,
    /// Decoded images by `src`.
    pub cache: HashMap<String, Entry>,
    /// Nodes waiting for the decode of each `src`.
    pub waiting: HashMap<String, Vec<NodeId>>,
}

impl Default for Loader {
    fn default() -> Self {
        Loader { tx: None, rx: None, wake: [-1, -1], failed: Vec::new(), cache: HashMap::new(), waiting: HashMap::new() }
    }
}

impl Loader {
    /// The read end of the wake pipe (readable when a decode finished); `-1` before the first request.
    pub fn wake_fd(&self) -> i32 {
        self.wake[0]
    }

    /// Drain the wake pipe.
    pub fn drain_wake(&self) {
        if self.wake[0] >= 0 {
            let mut sink = [0u8; 64];
            while unsafe { libc::read(self.wake[0], sink.as_mut_ptr() as *mut _, sink.len()) } > 0 {}
        }
    }

    /// Whether any decode is outstanding.
    pub fn busy(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Start the worker unless it runs. `Err` carries why it could not start.
    fn start(&mut self) -> Result<(), String> {
        if self.tx.is_some() {
            return Ok(());
        }
        let mut fds = [-1i32; 2];
        if self.wake[0] < 0 && unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
            for fd in fds {
                unsafe {
                    let fl = libc::fcntl(fd, libc::F_GETFL);
                    libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }
            }
            self.wake = fds;
        }
        let (jtx, jrx) = channel::<Job>();
        let (rtx, rrx) = channel::<Decoded>();
        let wake_w = self.wake[1];
        let _worker = std::thread::Builder::new()
            .name("vexart-image-decode".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                while let Ok(job) = jrx.recv() {
                    let result = decode_contained(&job.src, decode);
                    if rtx.send(Decoded { src: job.src, result }).is_err() {
                        return;
                    }
                    if wake_w >= 0 {
                        let one = 1u8;
                        unsafe { libc::write(wake_w, &one as *const u8 as *const _, 1) };
                    }
                }
            })
            .map_err(|e| format!("cannot start the image decode thread: {e}"))?;
        self.tx = Some(jtx);
        self.rx = Some(rrx);
        Ok(())
    }

    /// Queue a decode of `src` (the caller checked the cache and the waiting list).
    pub fn request(&mut self, src: &str) {
        let sent = match self.start() {
            Ok(()) => self.tx.as_ref().ok_or_else(|| "no image decode thread".to_owned()).and_then(|tx| tx.send(Job { src: src.to_owned() }).map_err(|_| "the image decode thread ended".to_owned())),
            Err(e) => Err(e),
        };
        if let Err(e) = sent {
            // The waiting entry must not stay forever: report the image as failed.
            self.failed.push((src.to_owned(), Err(format!("{src}: {e}"))));
            if self.wake[1] >= 0 {
                let one = 1u8;
                unsafe { libc::write(self.wake[1], &one as *const u8 as *const _, 1) };
            }
        }
    }

    /// Finished decodes, if any (non-blocking).
    pub fn poll(&mut self) -> Option<Done> {
        if let Some(done) = self.failed.pop() {
            return Some(done);
        }
        let d = self.rx.as_ref()?.try_recv().ok()?;
        Some((d.src, d.result))
    }

    /// Wait up to `ms` milliseconds for a finished decode.
    pub fn wait(&mut self, ms: u64) -> Option<Done> {
        if let Some(done) = self.failed.pop() {
            return Some(done);
        }
        let d = self.rx.as_ref()?.recv_timeout(std::time::Duration::from_millis(ms)).ok()?;
        Some((d.src, d.result))
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Closing the job channel ends the worker.
        self.tx = None;
        for fd in self.wake {
            if fd >= 0 {
                unsafe { libc::close(fd) };
            }
        }
    }
}

fn decode(src: &str) -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::open(src).map_err(|e| format!("{src}: {e}"))?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Ok((rgba.into_raw(), w, h))
}

/// Decode with `decode`, and report a panic in it as a failed decode: the worker thread keeps
/// serving the next request, and the app never sees the image stay pending.
fn decode_contained(src: &str, decode: impl FnOnce(&str) -> Result<(Vec<u8>, u32, u32), String>) -> Result<(Vec<u8>, u32, u32), String> {
    crate::term::contain(|| decode(src)).unwrap_or_else(|e| Err(format!("{src}: decoder {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_panicking_decode_is_a_failed_decode() {
        let r = decode_contained("a.png", |_| panic!("boom"));
        let e = r.expect_err("failed");
        assert!(e.contains("a.png") && e.contains("boom"), "{e}");
        // The same worker goes on.
        assert_eq!(decode_contained("b.png", |_| Ok((vec![1, 2, 3, 4], 1, 1))).expect("ok").1, 1);
    }

    #[test]
    fn test_a_request_that_cannot_reach_a_worker_fails_instead_of_waiting() {
        let mut l = Loader::default();
        l.start().expect("worker");
        // The worker is gone: the job channel has no receiver.
        l.tx = {
            let (tx, rx) = channel::<Job>();
            drop(rx);
            Some(tx)
        };
        l.request("x.png");
        let (src, r) = l.poll().expect("the failure is reported");
        assert_eq!(src, "x.png");
        assert!(r.is_err());
    }
}
