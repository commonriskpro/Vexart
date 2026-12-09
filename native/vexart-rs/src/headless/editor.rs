//! The text editing core behind `input` and `textarea`: a pure document (text, caret, selection
//! anchor) and the key bindings that edit it. No signals and no tree here, so the behaviour is
//! unit-testable; the components wrap it with signals, undo history and rendering.

use crate::events::{Key, KeyEvent};

/// Editable text: `cursor` and `anchor` are character indices. A selection exists when `anchor`
/// is `Some` and differs from `cursor`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Doc {
    /// The whole text.
    pub text: String,
    /// Caret position, as a character index.
    pub cursor: usize,
    /// The other end of the selection, as a character index; `None` when nothing is anchored.
    pub anchor: Option<usize>,
}

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    /// The key belongs to the editor (the component stops its propagation).
    pub handled: bool,
    /// The text changed (a history entry is due before the change).
    pub edited: bool,
    /// The selection should be copied to the clipboard (and removed when `cut`).
    pub copy: bool,
    /// With `copy`: also remove the selection.
    pub cut: bool,
    /// Undo was requested.
    pub undo: bool,
    /// Redo was requested.
    pub redo: bool,
}

fn byte_at(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Doc {
    /// A document holding `text`, with the caret at the end and no selection.
    pub fn new(text: &str) -> Doc {
        Doc { text: text.to_owned(), cursor: text.chars().count(), anchor: None }
    }

    /// Length in characters.
    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    /// `true` when the text is empty.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The selected range in order, if any.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.cursor).then(|| (a.min(self.cursor), a.max(self.cursor)))
    }

    /// The selected text, empty when there is no selection.
    pub fn selected_text(&self) -> String {
        self.selection().map(|(s, e)| self.text.chars().skip(s).take(e - s).collect()).unwrap_or_default()
    }

    fn chars(&self) -> Vec<char> {
        self.text.chars().collect()
    }

    /// Start of the line containing char index `i` and its column.
    pub fn line_col(&self, i: usize) -> (usize, usize) {
        let mut line = 0;
        let mut start = 0;
        for (n, c) in self.text.chars().enumerate() {
            if n >= i {
                break;
            }
            if c == '\n' {
                line += 1;
                start = n + 1;
            }
        }
        (line, i - start)
    }

    /// Lines of the text (`split('\n')`: always at least one).
    pub fn lines(&self) -> Vec<&str> {
        self.text.split('\n').collect()
    }

    /// Char index of `(line, col)`, clamped to the line.
    pub fn index_of(&self, line: usize, col: usize) -> usize {
        let mut start = 0;
        for (n, l) in self.text.split('\n').enumerate() {
            let len = l.chars().count();
            if n == line {
                return start + col.min(len);
            }
            start += len + 1;
        }
        self.len()
    }

    fn line_range(&self, i: usize) -> (usize, usize) {
        let (line, col) = self.line_col(i);
        let start = i - col;
        let len = self.text.split('\n').nth(line).map_or(0, |l| l.chars().count());
        (start, start + len)
    }

    /// Remove the selected text and put the caret at its start; `false` when there was no selection.
    pub fn delete_selection(&mut self) -> bool {
        let Some((s, e)) = self.selection() else {
            self.anchor = None;
            return false;
        };
        let (bs, be) = (byte_at(&self.text, s), byte_at(&self.text, e));
        self.text.replace_range(bs..be, "");
        self.cursor = s;
        self.anchor = None;
        true
    }

    /// Insert `s` at the caret, replacing the selection if any.
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let at = byte_at(&self.text, self.cursor);
        self.text.insert_str(at, s);
        self.cursor += s.chars().count();
    }

    /// Select the whole text (anchor at the start, caret at the end).
    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.len();
    }

    fn word_left(&self, from: usize) -> usize {
        let cs = self.chars();
        let mut i = from.min(cs.len());
        while i > 0 && !is_word(cs[i - 1]) {
            i -= 1;
        }
        while i > 0 && is_word(cs[i - 1]) {
            i -= 1;
        }
        i
    }

    fn word_right(&self, from: usize) -> usize {
        let cs = self.chars();
        let mut i = from.min(cs.len());
        while i < cs.len() && !is_word(cs[i]) {
            i += 1;
        }
        while i < cs.len() && is_word(cs[i]) {
            i += 1;
        }
        i
    }

    fn remove(&mut self, s: usize, e: usize) {
        let (bs, be) = (byte_at(&self.text, s), byte_at(&self.text, e));
        self.text.replace_range(bs..be, "");
        self.cursor = s;
    }

    /// Move the caret (extending the selection when `extend`).
    fn go(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to;
    }

    /// Apply one key. `multiline` lets Enter insert a newline and Up/Down move between lines
    /// (otherwise they are left to the parents).
    pub fn key(&mut self, k: KeyEvent, multiline: bool) -> Outcome {
        let (shift, ctrl, alt, meta) = (k.mods.shift, k.mods.ctrl, k.mods.alt, k.mods.meta);
        let handled = Outcome { handled: true, ..Outcome::default() };
        let edit = Outcome { handled: true, edited: true, ..Outcome::default() };
        let len = self.len();
        let word = ctrl || alt;
        match k.key {
            Key::Char(c) if (ctrl || meta) && !alt => match c.to_ascii_lowercase() {
                'a' if meta || shift => {
                    self.select_all();
                    handled
                }
                'a' => {
                    let (s, _) = self.line_range(self.cursor);
                    self.go(s, false);
                    handled
                }
                'e' => {
                    let (_, e) = self.line_range(self.cursor);
                    self.go(e, false);
                    handled
                }
                'u' => {
                    let (s, _) = self.line_range(self.cursor);
                    if self.cursor > s {
                        self.remove(s, self.cursor);
                        self.anchor = None;
                        return edit;
                    }
                    handled
                }
                'k' => {
                    let (_, e) = self.line_range(self.cursor);
                    if self.cursor < e {
                        self.remove(self.cursor, e);
                        self.anchor = None;
                        return edit;
                    }
                    handled
                }
                'w' => {
                    if self.delete_selection() {
                        return edit;
                    }
                    let s = self.word_left(self.cursor);
                    if s < self.cursor {
                        self.remove(s, self.cursor);
                        return edit;
                    }
                    handled
                }
                'c' => Outcome { copy: true, ..handled },
                'x' => {
                    if self.selection().is_some() {
                        Outcome { copy: true, cut: true, ..edit }
                    } else {
                        handled
                    }
                }
                'z' if shift => Outcome { redo: true, ..handled },
                'z' => Outcome { undo: true, ..handled },
                'y' => Outcome { redo: true, ..handled },
                _ => Outcome::default(),
            },
            Key::Char(c) if !alt && !meta => {
                self.insert(c.encode_utf8(&mut [0; 4]));
                edit
            }
            Key::Enter if multiline && !ctrl => {
                self.insert("\n");
                edit
            }
            Key::Backspace => {
                if self.delete_selection() {
                    return edit;
                }
                if self.cursor == 0 {
                    return handled;
                }
                let s = if word { self.word_left(self.cursor) } else { self.cursor - 1 };
                self.remove(s, self.cursor);
                edit
            }
            Key::Delete => {
                if self.delete_selection() {
                    return edit;
                }
                if self.cursor >= len {
                    return handled;
                }
                let e = if word { self.word_right(self.cursor) } else { self.cursor + 1 };
                self.remove(self.cursor, e);
                edit
            }
            Key::Left => {
                match (self.selection(), shift) {
                    (Some((s, _)), false) => self.go(s, false),
                    _ => self.go(if word { self.word_left(self.cursor) } else { self.cursor.saturating_sub(1) }, shift),
                }
                handled
            }
            Key::Right => {
                match (self.selection(), shift) {
                    (Some((_, e)), false) => self.go(e, false),
                    _ => self.go(if word { self.word_right(self.cursor) } else { (self.cursor + 1).min(len) }, shift),
                }
                handled
            }
            Key::Home => {
                let to = if ctrl { 0 } else { self.line_range(self.cursor).0 };
                self.go(to, shift);
                handled
            }
            Key::End => {
                let to = if ctrl { len } else { self.line_range(self.cursor).1 };
                self.go(to, shift);
                handled
            }
            Key::Up | Key::Down if multiline => {
                let (line, col) = self.line_col(self.cursor);
                let last = self.text.split('\n').count() - 1;
                let up = k.key == Key::Up;
                if (up && line == 0) || (!up && line == last) {
                    // At the first / last line the caret goes to the text's edge on a selection
                    // extension, otherwise the key is left to the parents.
                    if shift {
                        self.go(if up { 0 } else { len }, true);
                        return handled;
                    }
                    return Outcome::default();
                }
                let to = self.index_of(if up { line - 1 } else { line + 1 }, col);
                self.go(to, shift);
                handled
            }
            _ => Outcome::default(),
        }
    }
}

/// Byte offset of the code point before `pos` in `s` (`previousCodePointOffset`); 0 at the start.
/// `pos` is a byte offset and is clamped to the nearest char boundary at or below it.
pub fn previous_code_point_offset(s: &str, pos: usize) -> usize {
    let mut p = pos.min(s.len());
    while p > 0 && !s.is_char_boundary(p) {
        p -= 1;
    }
    s[..p].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// Byte offset just after the code point starting at `pos` (`nextCodePointOffset`); the length
/// at the end.
pub fn next_code_point_offset(s: &str, pos: usize) -> usize {
    let mut p = pos.min(s.len());
    while p < s.len() && !s.is_char_boundary(p) {
        p += 1;
    }
    s[p..].chars().next().map_or(s.len(), |c| p + c.len_utf8())
}

/// What a [`KeyBinding`] makes the editor do (the TypeScript `KEY_BINDING_ACTION`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// One character left.
    CursorLeft,
    /// One character right.
    CursorRight,
    /// One line up.
    CursorUp,
    /// One line down.
    CursorDown,
    /// Start of the line.
    LineStart,
    /// End of the line.
    LineEnd,
    /// Start of the text.
    BufferStart,
    /// End of the text.
    BufferEnd,
    /// One page up.
    PageUp,
    /// One page down.
    PageDown,
    /// Delete before the caret.
    DeleteBack,
    /// Delete after the caret.
    DeleteForward,
    /// Select everything.
    SelectAll,
    /// Insert a line break.
    NewLine,
    /// Submit the value (`on_submit`).
    Submit,
}

/// A key combination mapped to an editor action. Like the TypeScript bindings it matches when
/// `ctrl` is the same and every other modifier set here is held (`shift` is also passed on, so a
/// shifted movement extends the selection).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyBinding {
    /// The key.
    pub key: Key,
    /// Modifiers that must be held.
    pub mods: crate::events::Mods,
    /// What it does.
    pub action: KeyAction,
}

impl KeyBinding {
    /// A binding of `key` (no modifiers) to `action`.
    pub fn new(key: Key, action: KeyAction) -> Self {
        Self { key, mods: crate::events::Mods::NONE, action }
    }

    /// Require Ctrl.
    pub fn ctrl(mut self) -> Self {
        self.mods.ctrl = true;
        self
    }

    /// Require Alt.
    pub fn alt(mut self) -> Self {
        self.mods.alt = true;
        self
    }

    /// Require Shift.
    pub fn shift(mut self) -> Self {
        self.mods.shift = true;
        self
    }

    /// Require Meta.
    pub fn meta(mut self) -> Self {
        self.mods.meta = true;
        self
    }

    /// Whether the key event triggers this binding.
    pub fn matches(&self, k: KeyEvent) -> bool {
        k.key == self.key
            && k.mods.ctrl == self.mods.ctrl
            && (!self.mods.shift || k.mods.shift)
            && (!self.mods.alt || k.mods.alt)
            && (!self.mods.meta || k.mods.meta)
    }

    /// The built-in key the action stands for (`None` for [`KeyAction::Submit`], which the
    /// editor handles itself); `shift` is kept from the pressed key.
    pub fn canonical(&self, pressed: KeyEvent) -> Option<KeyEvent> {
        use crate::events::Mods;
        let shift = Mods { shift: pressed.mods.shift, ..Mods::NONE };
        let ctrl = Mods { ctrl: true, shift: pressed.mods.shift, ..Mods::NONE };
        let (key, mods) = match self.action {
            KeyAction::CursorLeft => (Key::Left, shift),
            KeyAction::CursorRight => (Key::Right, shift),
            KeyAction::CursorUp => (Key::Up, shift),
            KeyAction::CursorDown => (Key::Down, shift),
            KeyAction::LineStart => (Key::Home, shift),
            KeyAction::LineEnd => (Key::End, shift),
            KeyAction::BufferStart => (Key::Home, ctrl),
            KeyAction::BufferEnd => (Key::End, ctrl),
            KeyAction::PageUp => (Key::PageUp, shift),
            KeyAction::PageDown => (Key::PageDown, shift),
            KeyAction::DeleteBack => (Key::Backspace, Mods::NONE),
            KeyAction::DeleteForward => (Key::Delete, Mods::NONE),
            KeyAction::SelectAll => (Key::Char('a'), Mods { meta: true, ..Mods::NONE }),
            KeyAction::NewLine => (Key::Enter, Mods::NONE),
            KeyAction::Submit => return None,
        };
        Some(KeyEvent { key, mods })
    }
}
