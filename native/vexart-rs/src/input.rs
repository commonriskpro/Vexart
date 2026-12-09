//! Terminal input bytes -> `Input` events. Behaviour ported from the removed TypeScript engine's input parser:
//! plain bytes and UTF-8, Ctrl+letter, Alt+key, CSI/SS3 keys with modifier parameters, the
//! Kitty keyboard protocol (`CSI code;mods u`), xterm modifyOtherKeys, SGR mouse (pixel or
//! cell coordinates), focus in/out and bracketed paste. A sequence split across reads is
//! buffered; the parser allocates only while a paste or an incomplete sequence is pending.

use crate::events::*;

const PASTE_END: &[u8] = b"\x1b[201~";
/// A paste is flushed as soon as it reaches this size, even without its end marker.
const PASTE_LIMIT: usize = 8 << 20;

/// How mouse coordinates arrive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseCoords {
    /// SGR-Pixel (mode 1016): 1-based pixels.
    Pixels,
    /// SGR cells (mode 1006): 1-based cells of the given pixel size.
    Cells {
        /// Cell width in pixels.
        cell_w: f32,
        /// Cell height in pixels.
        cell_h: f32,
    },
}

/// Incremental parser of the terminal input stream (keys, mouse, paste, focus, resize).
pub struct Parser {
    buf: Vec<u8>,
    paste: Option<Vec<u8>>,
    /// How mouse coordinates in the stream are interpreted.
    pub coords: MouseCoords,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new(MouseCoords::Pixels)
    }
}

enum Step {
    /// Consumed this many bytes.
    Done(usize),
    /// Need more bytes.
    Wait,
}

impl Parser {
    /// An empty parser reading mouse coordinates as `coords`.
    pub fn new(coords: MouseCoords) -> Parser {
        Parser { buf: Vec::new(), paste: None, coords }
    }

    /// Bytes buffered while waiting for the rest of a sequence.
    pub fn pending(&self) -> usize {
        self.buf.len() + self.paste.as_ref().map_or(0, Vec::len)
    }

    /// Feed raw stdin bytes; parsed events are appended to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Input>) {
        // Fast path: nothing buffered, parse straight from the caller's slice.
        if self.buf.is_empty() && self.paste.is_none() {
            let used = self.run(bytes, out);
            if used < bytes.len() {
                self.buf.extend_from_slice(&bytes[used..]);
            }
            return;
        }
        self.buf.extend_from_slice(bytes);
        let buf = std::mem::take(&mut self.buf);
        let used = self.run(&buf, out);
        self.buf = buf;
        self.buf.drain(..used);
    }

    fn run(&mut self, data: &[u8], out: &mut Vec<Input>) -> usize {
        let mut pos = 0;
        while pos < data.len() {
            if self.paste.is_some() {
                pos += self.paste_step(&data[pos..], out);
                continue;
            }
            match self.step(&data[pos..], out) {
                Step::Done(n) => pos += n,
                Step::Wait => break,
            }
        }
        pos
    }

    /// Append `data` to the paste in progress; returns how many bytes of `data` were used.
    fn paste_step(&mut self, data: &[u8], out: &mut Vec<Input>) -> usize {
        let Some(paste) = self.paste.as_mut() else { return 0 };
        let old = paste.len();
        paste.extend_from_slice(data);
        // The end marker may straddle the previous chunk.
        let from = old.saturating_sub(PASTE_END.len() - 1);
        if let Some(p) = paste[from..].windows(PASTE_END.len()).position(|w| w == PASTE_END) {
            let at = from + p;
            let end = at + PASTE_END.len();
            let consumed = data.len() - (paste.len() - end);
            paste.truncate(at);
            let taken = self.paste.take().unwrap_or_default();
            out.push(Input::Paste(String::from_utf8_lossy(&taken).into_owned()));
            return consumed;
        }
        if paste.len() >= PASTE_LIMIT {
            let taken = self.paste.take().unwrap_or_default();
            out.push(Input::Paste(String::from_utf8_lossy(&taken).into_owned()));
        }
        data.len()
    }

    fn step(&mut self, d: &[u8], out: &mut Vec<Input>) -> Step {
        let key = |key: Key, mods: Mods| Input::Key(KeyEvent { key, mods });
        let b = d[0];
        if b == 0x1b {
            if d.len() == 1 {
                out.push(key(Key::Escape, Mods::NONE));
                return Step::Done(1);
            }
            return match d[1] {
                b'[' => self.csi(d, out),
                b'O' => {
                    if d.len() < 3 {
                        return Step::Wait;
                    }
                    if let Some(k) = ss3_key(d[2]) {
                        out.push(key(k, Mods::NONE));
                    }
                    Step::Done(3)
                }
                b']' | b'P' | b'_' | b'^' | b'X' => match string_end(d) {
                    Some(n) => Step::Done(n),
                    None if d.len() < 512 => Step::Wait,
                    None => Step::Done(d.len()),
                },
                0x1b => {
                    out.push(key(Key::Escape, Mods::NONE));
                    Step::Done(1)
                }
                _ => {
                    // Alt + key.
                    let mods = Mods { alt: true, ..Mods::NONE };
                    match decode_char(&d[1..]) {
                        Decoded::Char(c, n) => {
                            out.push(alt_key(c, mods));
                            Step::Done(1 + n)
                        }
                        Decoded::Wait => Step::Wait,
                        Decoded::Invalid => Step::Done(2),
                    }
                }
            };
        }
        match b {
            b'\r' => {
                out.push(key(Key::Enter, Mods::NONE));
                Step::Done(if d.get(1) == Some(&b'\n') { 2 } else { 1 })
            }
            b'\n' => {
                out.push(key(Key::Enter, Mods::NONE));
                Step::Done(1)
            }
            b'\t' => {
                out.push(key(Key::Tab, Mods::NONE));
                Step::Done(1)
            }
            0x7f => {
                out.push(key(Key::Backspace, Mods::NONE));
                Step::Done(1)
            }
            0 => {
                out.push(key(Key::Char(' '), Mods { ctrl: true, ..Mods::NONE }));
                Step::Done(1)
            }
            1..=26 => {
                let c = (b + 96) as char;
                out.push(key(Key::Char(c), Mods { ctrl: true, ..Mods::NONE }));
                Step::Done(1)
            }
            27..=31 => Step::Done(1),
            _ => match decode_char(d) {
                Decoded::Char(c, n) => {
                    out.push(key(Key::Char(c), Mods::NONE));
                    Step::Done(n)
                }
                Decoded::Wait => Step::Wait,
                Decoded::Invalid => Step::Done(1),
            },
        }
    }

    /// `ESC [` ... final byte.
    fn csi(&mut self, d: &[u8], out: &mut Vec<Input>) -> Step {
        // Parameter and intermediate bytes, then one final byte.
        let mut end = 2;
        while end < d.len() && (0x20..=0x3f).contains(&d[end]) {
            end += 1;
        }
        if end >= d.len() {
            return if d.len() < 128 { Step::Wait } else { Step::Done(d.len()) };
        }
        let fin = d[end];
        let used = end + 1;
        if !(0x40..=0x7e).contains(&fin) {
            // Malformed: drop the introducer and what we scanned.
            return Step::Done(end.max(2));
        }
        let params = &d[2..end];
        let mut nums = [0u32; 6];
        let mut have = 0usize;
        let mut sgr = false;
        // First parameter byte may be a private marker (`<`, `>`, `?`, `=`).
        let body = match params.first() {
            Some(b'<') => {
                sgr = true;
                &params[1..]
            }
            Some(b'>' | b'?' | b'=') => &params[1..],
            _ => params,
        };
        for part in body.split(|&c| c == b';') {
            if have == nums.len() {
                break;
            }
            // Sub-parameters (`a:b:c`): the first one is the value; the rest are read below.
            let first = part.split(|&c| c == b':').next().unwrap_or(&[]);
            nums[have] = parse_u32(first);
            have += 1;
        }
        let present = |i: usize| i < have && !body.is_empty();
        let mods_param = |i: usize| if present(i) { nums[i] } else { 1 };
        match fin {
            b'M' | b'm' if sgr && have >= 3 => {
                out.push(Input::Mouse(self.mouse(nums[0], nums[1], nums[2], fin == b'm')));
            }
            b'I' if params.is_empty() => out.push(Input::Focus(true)),
            b'O' if params.is_empty() => out.push(Input::Focus(false)),
            b'~' if present(0) && nums[0] == 200 => {
                self.paste = Some(Vec::new());
            }
            b'~' if present(0) && nums[0] == 27 && have >= 3 => {
                // xterm modifyOtherKeys: CSI 27 ; mods ; code ~
                if let Some(k) = codepoint_key(nums[2]) {
                    out.push(Input::Key(KeyEvent { key: k, mods: Mods::from_param(nums[1]) }));
                }
            }
            b'~' if present(0) => {
                if let Some(k) = tilde_key(nums[0]) {
                    out.push(Input::Key(KeyEvent { key: k, mods: Mods::from_param(mods_param(1)) }));
                }
            }
            b'u' if present(0) => {
                // Kitty keyboard: CSI code [: shifted [: base]] ; mods [: event] [; text] u
                let event = body
                    .split(|&c| c == b';')
                    .nth(1)
                    .and_then(|m| m.split(|&c| c == b':').nth(1))
                    .map_or(1, parse_u32);
                // Only presses (and repeats) are input; releases are reported with flag 2 only.
                if event != 3 {
                    if let Some(k) = codepoint_key(nums[0]) {
                        out.push(Input::Key(KeyEvent { key: k, mods: Mods::from_param(mods_param(1)) }));
                    }
                }
            }
            b'Z' => out.push(Input::Key(KeyEvent { key: Key::Tab, mods: Mods { shift: true, ..Mods::NONE } })),
            b'A' | b'B' | b'C' | b'D' | b'H' | b'F' | b'P' | b'Q' | b'R' | b'S' => {
                if let Some(k) = ss3_key(fin) {
                    // `CSI 1 ; mods A`
                    out.push(Input::Key(KeyEvent { key: k, mods: Mods::from_param(mods_param(1)) }));
                }
            }
            _ => {}
        }
        Step::Done(used)
    }

    fn mouse(&self, raw: u32, x: u32, y: u32, release: bool) -> MouseEvent {
        let mods = Mods { shift: raw & 4 != 0, alt: raw & 8 != 0, ctrl: raw & 16 != 0, meta: false };
        let base = raw & !(4 | 8 | 16);
        let (px, py) = match self.coords {
            MouseCoords::Pixels => (x as f32 - 1.0, y as f32 - 1.0),
            MouseCoords::Cells { cell_w, cell_h } => ((x as f32 - 0.5) * cell_w, (y as f32 - 0.5) * cell_h),
        };
        let button = |n: u32| match n & 3 {
            0 => Button::Left,
            1 => Button::Middle,
            _ => Button::Right,
        };
        let kind = if base >= 64 {
            match base {
                64 => MouseKind::Wheel { dx: 0.0, dy: -1.0 },
                65 => MouseKind::Wheel { dx: 0.0, dy: 1.0 },
                66 => MouseKind::Wheel { dx: -1.0, dy: 0.0 },
                _ => MouseKind::Wheel { dx: 1.0, dy: 0.0 },
            }
        } else if release {
            MouseKind::Up(button(if base >= 32 { base - 32 } else { base }))
        } else if base >= 32 {
            MouseKind::Move
        } else {
            MouseKind::Down(button(base))
        };
        MouseEvent { kind, x: px, y: py, mods }
    }
}

fn alt_key(c: char, mods: Mods) -> Input {
    Input::Key(KeyEvent { key: Key::Char(c), mods })
}

fn parse_u32(s: &[u8]) -> u32 {
    s.iter().fold(0u32, |a, &c| if c.is_ascii_digit() { a.saturating_mul(10).saturating_add((c - b'0') as u32) } else { a })
}

fn ss3_key(c: u8) -> Option<Key> {
    Some(match c {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'P' => Key::F(1),
        b'Q' => Key::F(2),
        b'R' => Key::F(3),
        b'S' => Key::F(4),
        _ => return None,
    })
}

fn tilde_key(n: u32) -> Option<Key> {
    Some(match n {
        1 | 7 => Key::Home,
        2 => Key::Insert,
        3 => Key::Delete,
        4 | 8 => Key::End,
        5 => Key::PageUp,
        6 => Key::PageDown,
        11..=15 => Key::F((n - 10) as u8),
        17..=21 => Key::F((n - 11) as u8),
        23 | 24 => Key::F((n - 12) as u8),
        _ => return None,
    })
}

/// A Kitty / modifyOtherKeys code point as a key.
fn codepoint_key(code: u32) -> Option<Key> {
    Some(match code {
        9 => Key::Tab,
        10 | 13 => Key::Enter,
        27 => Key::Escape,
        127 | 8 => Key::Backspace,
        // Functional keys the protocol assigns private-use code points.
        57376..=57398 => Key::F((code - 57376 + 13) as u8),
        _ => {
            let c = char::from_u32(code)?;
            // Private-use and control code points are not text.
            if (0xe000..=0xf8ff).contains(&code) || c.is_control() {
                return None;
            }
            Key::Char(c)
        }
    })
}

enum Decoded {
    Char(char, usize),
    Wait,
    Invalid,
}

fn decode_char(d: &[u8]) -> Decoded {
    let len = match d[0] {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Decoded::Invalid,
    };
    if d.len() < len {
        return Decoded::Wait;
    }
    match std::str::from_utf8(&d[..len]) {
        Ok(s) => s.chars().next().map_or(Decoded::Invalid, |c| Decoded::Char(c, len)),
        Err(_) => Decoded::Invalid,
    }
}

/// Length of an OSC/DCS/APC/PM string up to and including its BEL or ST terminator.
fn string_end(d: &[u8]) -> Option<usize> {
    let mut i = 2;
    while i < d.len() {
        match d[i] {
            0x07 => return Some(i + 1),
            0x1b if d.get(i + 1) == Some(&b'\\') => return Some(i + 2),
            _ => i += 1,
        }
    }
    None
}
