//! Keyboard navigation over an indexed list (port of the TypeScript `useListNavigation`): arrows
//! (and `hjkl`), Home/End and PageUp/PageDown with optional wrap-around and disabled items.

use crate::events::{Key, KeyEvent};

/// Which arrow keys move the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    /// Up/Down (and `j`/`k`).
    #[default]
    Vertical,
    /// Left/Right (and `h`/`l`).
    Horizontal,
    /// All four arrows.
    Both,
}

/// Keyboard navigation settings for an indexed list.
#[derive(Debug, Clone, Copy)]
pub struct Nav {
    /// Which arrow keys apply.
    pub orientation: Orientation,
    /// Wrap around at the ends.
    pub looping: bool,
    /// `j`/`k`/`h`/`l` move too (on by default, like the TypeScript library).
    pub vim: bool,
    /// Items a PageUp/PageDown jump covers (default 5).
    pub page: usize,
}

impl Default for Nav {
    fn default() -> Self {
        Nav { orientation: Orientation::Vertical, looping: false, vim: true, page: 5 }
    }
}

impl Nav {
    /// Default settings with horizontal orientation.
    pub fn horizontal() -> Nav {
        Nav { orientation: Orientation::Horizontal, ..Nav::default() }
    }

    /// First index below `count` that is not disabled (`off`).
    pub fn first(count: usize, off: &dyn Fn(usize) -> bool) -> Option<usize> {
        (0..count).find(|&i| !off(i))
    }

    /// Last index below `count` that is not disabled (`off`).
    pub fn last(count: usize, off: &dyn Fn(usize) -> bool) -> Option<usize> {
        (0..count).rev().find(|&i| !off(i))
    }

    /// Next enabled index after `cur` (wrapping when `looping`), `None` if there is none.
    pub fn next(&self, count: usize, cur: Option<usize>, off: &dyn Fn(usize) -> bool) -> Option<usize> {
        if count == 0 {
            return None;
        }
        if self.looping {
            let start = cur.map_or(0, |c| (c + 1) % count);
            return (0..count).map(|k| (start + k) % count).find(|&i| !off(i));
        }
        let start = cur.map_or(0, |c| c + 1);
        (start..count).find(|&i| !off(i))
    }

    /// Previous enabled index before `cur` (wrapping when `looping`), `None` if there is none.
    pub fn prev(&self, count: usize, cur: Option<usize>, off: &dyn Fn(usize) -> bool) -> Option<usize> {
        if count == 0 {
            return None;
        }
        if self.looping {
            let start = match cur {
                Some(c) if c > 0 => c - 1,
                _ => count - 1,
            };
            return (0..count).map(|k| (start + count - k) % count).find(|&i| !off(i));
        }
        let c = cur.unwrap_or(0);
        (0..c).rev().find(|&i| !off(i))
    }

    fn page_to(&self, count: usize, cur: Option<usize>, off: &dyn Fn(usize) -> bool, down: bool) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let base = cur.unwrap_or(0);
        let target = if down { (base + self.page).min(count - 1) } else { base.saturating_sub(self.page) };
        if !off(target) {
            return Some(target);
        }
        let (a, b): (Vec<usize>, Vec<usize>) = if down {
            ((target + 1..count).collect(), (base + 1..target).rev().collect())
        } else {
            ((0..target).rev().collect(), (target + 1..base).collect())
        };
        a.into_iter().chain(b).find(|&i| !off(i))
    }

    /// The new index for key `k`, or `None` when the key is not a navigation key (or there is
    /// nowhere to go: the selection then stays and the key is still ours, see `handles`).
    pub fn key(&self, k: KeyEvent, count: usize, cur: Option<usize>, off: &dyn Fn(usize) -> bool) -> Option<usize> {
        if count == 0 || k.mods.ctrl || k.mods.alt || k.mods.meta {
            return None;
        }
        let v = matches!(self.orientation, Orientation::Vertical | Orientation::Both);
        let h = matches!(self.orientation, Orientation::Horizontal | Orientation::Both);
        let c = match k.key {
            Key::Char(c) => c.to_ascii_lowercase(),
            _ => '\0',
        };
        match k.key {
            Key::Down if v => self.next(count, cur, off),
            Key::Up if v => self.prev(count, cur, off),
            Key::Right if h => self.next(count, cur, off),
            Key::Left if h => self.prev(count, cur, off),
            Key::Char(_) if self.vim && v && c == 'j' => self.next(count, cur, off),
            Key::Char(_) if self.vim && v && c == 'k' => self.prev(count, cur, off),
            Key::Char(_) if self.vim && h && c == 'l' => self.next(count, cur, off),
            Key::Char(_) if self.vim && h && c == 'h' => self.prev(count, cur, off),
            Key::Home => Nav::first(count, off),
            Key::End => Nav::last(count, off),
            Key::PageDown => self.page_to(count, cur, off, true),
            Key::PageUp => self.page_to(count, cur, off, false),
            _ => None,
        }
    }

    /// Whether `k` is a key this navigation owns (so a component can stop its propagation even
    /// when the selection cannot move).
    pub fn handles(&self, k: KeyEvent) -> bool {
        if k.mods.ctrl || k.mods.alt || k.mods.meta {
            return false;
        }
        let v = matches!(self.orientation, Orientation::Vertical | Orientation::Both);
        let h = matches!(self.orientation, Orientation::Horizontal | Orientation::Both);
        match k.key {
            Key::Down | Key::Up => v,
            Key::Right | Key::Left => h,
            Key::Home | Key::End | Key::PageDown | Key::PageUp => true,
            Key::Char(c) => {
                self.vim && ((v && matches!(c.to_ascii_lowercase(), 'j' | 'k')) || (h && matches!(c.to_ascii_lowercase(), 'h' | 'l')))
            }
            _ => false,
        }
    }
}
