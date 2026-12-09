// native/vexart-core/src/kitty/partial.rs
// Partial (dirty-region) emission: configuration, the capability probe, the terminal reply
// scanner and the state machine that decides whether a frame may be sent as patches.
//
// On by default for an application that reads its configuration from the environment
// (`ContextConfig::from_env`, which the C shim uses, and `AppConfig::from_env`), and off for a
// context built from `ContextConfig::default()`: nothing here runs unless a context was
// configured with a `PartialEmit` (`ContextConfig::partial_emit`, `Context::set_partial_emit`,
// or the `VEXART_PARTIAL_EMIT` environment variable through `PartialEmit::from_env`). With the
// mode off the presentation is byte-for-byte the whole-frame path. With it on, the capability
// probe still gates every patch (see "Failure handling" below).
//
// Wire design (Kitty graphics protocol, "Animation" section):
//
// * The terminal holds the frame as an ordinary image (`a=t`/`a=T`, one frame: the root).
// * A patch is `a=f,i=ID,r=1,x,y,s,v,f=32,X=1`: it EDITS frame 1 (`r=1`: "when specifying the
//   r key the data for an existing frame is edited", frame 1 being the root frame) inside
//   the rectangle `x,y,s,v`, with `X=1` meaning plain overwrite instead of alpha blending,
//   so the pixels equal what a full transmit of the same bytes would show.
// * The protocol says a terminal "must not display anything until the entire sequence is
//   received and validated", so one patch becomes visible atomically. Several rectangles of
//   one frame are wrapped in a synchronized-update bracket (`CSI ? 2026 h/l`) so they are
//   presented together; terminals without 2026 ignore it and show the rectangles in order,
//   each one internally consistent.
// * No ping-pong frames and no `a=a`: with a single frame there is no "current frame" to
//   switch, an in-place edit needs no second frame (a second 8 MB frame in the terminal for
//   nothing), and the edited rectangles already are the minimum data. A second frame would
//   also need the previous frame's damage re-sent to stay in step.
//
// Failure handling: patches are sent with `q=1` (no reply on success, errors are reported).
// The frontend forwards terminal input to `Context::observe_terminal_input`; an error reply
// for a patched image rejects the mode for the rest of the session and the next frame is a
// full transmit, which also repairs whatever the terminal did with a patch it refused.
// Before the first patch a one-pixel functional probe (the same `a=f` edit on a scratch
// image) must be answered `OK`; no answer means the terminal is not known to support the
// edit and frames stay full.

use std::collections::HashSet;

use crate::composite::damage::DamagePolicy;

/// Configuration of the partial-emission mode (`None` in a config means off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartialEmit {
    /// How damage rectangles become patches and when a frame is sent whole instead.
    pub policy: DamagePolicy,
    /// Require the terminal to answer a functional probe before the first patch. Turn
    /// off only where there is no terminal to answer (tests, a capture sink) or when the
    /// terminal is known to support frame edits.
    pub probe: bool,
}

impl Default for PartialEmit {
    fn default() -> Self {
        Self { policy: DamagePolicy::default(), probe: true }
    }
}

impl PartialEmit {
    /// The mode `VEXART_PARTIAL_EMIT` selects. It is ON by default, behind the capability
    /// probe: unset, empty, `1`, `true`, `on` (and any value this function does not know)
    /// give `Some(PartialEmit::default())`; `0`, `false` or `off` opt out (`None`); `force`
    /// skips the probe (only where frame edits are known to work). Case and surrounding
    /// whitespace do not matter. The TypeScript shim (`partialEmitRequested`) applies the
    /// same rule.
    pub fn from_env() -> Option<Self> {
        Self::from_value(std::env::var("VEXART_PARTIAL_EMIT").ok().as_deref())
    }

    pub(crate) fn from_value(value: Option<&str>) -> Option<Self> {
        match value.map(|value| value.trim().to_ascii_lowercase()).as_deref() {
            Some("0" | "false" | "off") => None,
            Some("force") => Some(Self { probe: false, ..Self::default() }),
            _ => Some(Self::default()),
        }
    }
}

/// Where the mode stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartialStatus {
    /// Not configured: every frame is a full frame.
    Off,
    /// Configured, the probe has not been sent yet (it goes out with the next emission).
    Unprobed,
    /// Probe sent, no answer yet: frames stay full.
    Probing,
    /// Patches may be used.
    Armed,
    /// The terminal rejected the probe or a patch: full frames for the rest of the session.
    Rejected,
}

/// The scratch image the probe edits (distinct from any frame image id).
pub(crate) fn probe_image_id() -> u32 {
    0x5000_0000 + (std::process::id() % 0x0fff_ffff)
}

/// The three commands of the probe: upload a 1x1 image without displaying it, edit its root
/// frame the way a patch does and ask for the answer, then delete it. Only the edit is
/// answered (`q=0`).
pub(crate) fn probe_commands() -> String {
    let id = probe_image_id();
    format!(
        "\x1b_Ga=t,f=32,s=1,v=1,i={id},t=d,q=2;AAAAAA==\x1b\\\
         \x1b_Ga=f,f=32,s=1,v=1,i={id},r=1,x=0,y=0,X=1,t=d,q=0;AAAAAA==\x1b\\\
         \x1b_Ga=d,d=I,i={id},q=2;\x1b\\"
    )
}

/// One reply the terminal sent to a graphics command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GraphicsReply {
    pub(crate) image_id: u32,
    /// `OK`, as opposed to an error message.
    pub(crate) ok: bool,
}

/// Longest APC body kept while waiting for its terminator: replies are short, so anything
/// longer is not one and is dropped.
const MAX_PENDING: usize = 4096;

/// Finds `ESC _ G <keys> ; <message> ESC \` replies in terminal input, across any split of
/// the bytes. Everything else (keystrokes, other replies) is ignored, never consumed: the
/// frontend's own input handling still sees every byte.
#[derive(Debug, Default)]
pub(crate) struct ReplyScanner {
    pending: Vec<u8>,
}

impl ReplyScanner {
    pub(crate) fn feed(&mut self, bytes: &[u8], mut on_reply: impl FnMut(GraphicsReply)) {
        self.pending.extend_from_slice(bytes);
        loop {
            let Some(start) = find(&self.pending, b"\x1b_G") else {
                // Keep a possible partial introducer at the end.
                let keep = partial_introducer(&self.pending);
                let cut = self.pending.len() - keep;
                self.pending.drain(..cut);
                return;
            };
            self.pending.drain(..start);
            let Some(end) = find(&self.pending[3..], b"\x1b\\").map(|at| at + 3) else {
                if self.pending.len() > MAX_PENDING {
                    // Not a reply (a transmission echo or noise): resynchronise after its start.
                    self.pending.drain(..3);
                }
                return;
            };
            let body: Vec<u8> = self.pending[3..end].to_vec();
            self.pending.drain(..end + 2);
            if let Some(reply) = parse_reply(&body) {
                on_reply(reply);
            }
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// Length of the longest suffix of `bytes` that is a proper prefix of `ESC _ G`.
fn partial_introducer(bytes: &[u8]) -> usize {
    let intro = b"\x1b_G";
    (1..intro.len()).rev().find(|&len| bytes.len() >= len && bytes[bytes.len() - len..] == intro[..len]).unwrap_or(0)
}

fn parse_reply(body: &[u8]) -> Option<GraphicsReply> {
    let separator = body.iter().position(|&byte| byte == b';')?;
    let (keys, message) = (&body[..separator], &body[separator + 1..]);
    if message.is_empty() || !body.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
        return None;
    }
    let keys = std::str::from_utf8(keys).ok()?;
    let image_id = keys
        .split(',')
        .find_map(|pair| pair.strip_prefix("i="))
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|&id| id > 0)?;
    Some(GraphicsReply { image_id, ok: message == b"OK" })
}

/// The mode's state: configuration, probe progress, the images that were patched (whose
/// error replies matter) and the reply scanner.
#[derive(Debug)]
pub(crate) struct PartialState {
    config: Option<PartialEmit>,
    status: PartialStatus,
    patched: HashSet<u32>,
    scanner: ReplyScanner,
    /// The last (target, image id, ring) this mode presented, to repair the terminal's image
    /// with a whole frame when it rejects a patch (see `Context::observe_terminal_input`).
    last: Option<(u64, u32, bool)>,
}

impl Default for PartialState {
    fn default() -> Self {
        Self { config: None, status: PartialStatus::Off, patched: HashSet::new(), scanner: ReplyScanner::default(), last: None }
    }
}

impl PartialState {
    pub(crate) fn configure(&mut self, config: Option<PartialEmit>) {
        self.config = config;
        self.patched.clear();
        self.status = match config {
            None => PartialStatus::Off,
            Some(config) if config.probe => PartialStatus::Unprobed,
            Some(_) => PartialStatus::Armed,
        };
    }

    pub(crate) fn config(&self) -> Option<PartialEmit> {
        self.config
    }

    pub(crate) fn status(&self) -> PartialStatus {
        self.status
    }

    /// Whether frames are currently planned for patching.
    pub(crate) fn armed(&self) -> bool {
        self.status == PartialStatus::Armed
    }

    /// Whether the mode is on in any state but `Off` (a rejected mode still owns the image
    /// state it has to repair).
    pub(crate) fn enabled(&self) -> bool {
        self.config.is_some()
    }

    pub(crate) fn policy(&self) -> DamagePolicy {
        self.config.map(|config| config.policy).unwrap_or_default()
    }

    /// The probe bytes when one is due; marks it sent.
    pub(crate) fn take_probe(&mut self) -> Option<String> {
        if self.status != PartialStatus::Unprobed {
            return None;
        }
        self.status = PartialStatus::Probing;
        Some(probe_commands())
    }

    pub(crate) fn note_presented(&mut self, target: u64, image_id: u32, ring: bool) {
        self.last = Some((target, image_id, ring));
    }

    pub(crate) fn last_presented(&self) -> Option<(u64, u32, bool)> {
        self.last
    }

    pub(crate) fn note_patched(&mut self, image_id: u32) {
        self.patched.insert(image_id);
    }

    pub(crate) fn reject(&mut self) {
        if self.config.is_some() {
            self.status = PartialStatus::Rejected;
        }
    }

    /// Feed terminal input; replies update the status. Returns whether the mode was rejected
    /// by this input.
    pub(crate) fn observe(&mut self, bytes: &[u8]) -> bool {
        if self.config.is_none() {
            return false;
        }
        let probe = probe_image_id();
        let mut replies = Vec::new();
        self.scanner.feed(bytes, |reply| replies.push(reply));
        let mut rejected = false;
        for reply in replies {
            if reply.image_id == probe {
                if self.status == PartialStatus::Probing {
                    if reply.ok {
                        self.status = PartialStatus::Armed;
                    } else {
                        self.status = PartialStatus::Rejected;
                        rejected = true;
                    }
                }
            } else if !reply.ok && self.patched.contains(&reply.image_id) && self.status != PartialStatus::Rejected {
                self.status = PartialStatus::Rejected;
                rejected = true;
            }
        }
        rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replies(chunks: &[&[u8]]) -> Vec<GraphicsReply> {
        let mut scanner = ReplyScanner::default();
        let mut out = Vec::new();
        for chunk in chunks {
            scanner.feed(chunk, |reply| out.push(reply));
        }
        out
    }

    #[test]
    fn test_env_values_select_the_mode() {
        // On by default, with the probe: unset, empty, explicit on, and anything unknown.
        for on in [None, Some(""), Some("  "), Some("1"), Some("true"), Some("ON"), Some("yes"), Some("garbage")] {
            assert_eq!(PartialEmit::from_value(on), Some(PartialEmit::default()), "{on:?}");
        }
        // The opt-out is explicit.
        for off in ["0", "false", "off", "OFF", " False "] {
            assert_eq!(PartialEmit::from_value(Some(off)), None, "{off:?}");
        }
        assert!(!PartialEmit::from_value(Some("force")).unwrap().probe);
        assert!(!PartialEmit::from_value(Some(" FORCE ")).unwrap().probe);
    }

    #[test]
    fn test_scanner_parses_ok_and_error_replies_split_anywhere() {
        let stream = b"junk\x1b_Gi=7;OK\x1b\\\x1b[Akey\x1b_Gi=9,r=1;ENOENT: image not found\x1b\\";
        let expected = vec![GraphicsReply { image_id: 7, ok: true }, GraphicsReply { image_id: 9, ok: false }];
        assert_eq!(replies(&[stream]), expected);
        for cut in 0..stream.len() {
            assert_eq!(replies(&[&stream[..cut], &stream[cut..]]), expected, "split at {cut}");
        }
    }

    #[test]
    fn test_scanner_ignores_what_is_not_a_reply() {
        assert!(replies(&[b"\x1b_Ga=T,f=32;AAAA\x1b\\"]).is_empty(), "no image id");
        assert!(replies(&[b"\x1b_Gi=0;OK\x1b\\"]).is_empty(), "zero id");
        assert!(replies(&[b"\x1b_Gi=5\x1b\\"]).is_empty(), "no message");
        let flood = vec![b'x'; 3 * MAX_PENDING];
        let mut input = b"\x1b_Gi=5;".to_vec();
        input.extend_from_slice(&flood);
        assert!(replies(&[&input]).is_empty());
        assert_eq!(replies(&[&input, b"\x1b_Gi=8;OK\x1b\\"]), vec![GraphicsReply { image_id: 8, ok: true }]);
    }

    #[test]
    fn test_probe_reply_arms_and_error_rejects_permanently() {
        let mut state = PartialState::default();
        state.configure(Some(PartialEmit::default()));
        assert_eq!(state.status(), PartialStatus::Unprobed);
        assert!(!state.armed());
        let probe = state.take_probe().expect("probe due");
        assert!(probe.contains("a=f") && probe.contains("r=1") && probe.contains("X=1"));
        assert!(state.take_probe().is_none(), "the probe goes out once");
        assert_eq!(state.status(), PartialStatus::Probing);
        let ok = format!("\x1b_Gi={},r=1;OK\x1b\\", probe_image_id());
        assert!(!state.observe(ok.as_bytes()));
        assert!(state.armed());
        state.note_patched(40);
        assert!(!state.observe(b"\x1b_Gi=41;EINVAL: other image\x1b\\"), "errors of unrelated images do not count");
        assert!(state.armed());
        assert!(state.observe(b"\x1b_Gi=40;ENOENT: image not found\x1b\\"));
        assert_eq!(state.status(), PartialStatus::Rejected);
        assert!(!state.observe(ok.as_bytes()), "a rejected mode stays rejected");
        assert_eq!(state.status(), PartialStatus::Rejected);
    }

    #[test]
    fn test_failed_probe_rejects_and_forced_mode_skips_the_probe() {
        let mut state = PartialState::default();
        state.configure(Some(PartialEmit::default()));
        state.take_probe();
        let error = format!("\x1b_Gi={};EINVAL: unsupported\x1b\\", probe_image_id());
        assert!(state.observe(error.as_bytes()));
        assert_eq!(state.status(), PartialStatus::Rejected);

        let mut forced = PartialState::default();
        forced.configure(PartialEmit::from_value(Some("force")));
        assert!(forced.armed());
        assert!(forced.take_probe().is_none());
        let mut off = PartialState::default();
        assert_eq!(off.status(), PartialStatus::Off);
        assert!(!off.observe(error.as_bytes()));
        off.reject();
        assert_eq!(off.status(), PartialStatus::Off);
    }
}
