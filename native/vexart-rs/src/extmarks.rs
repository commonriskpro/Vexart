//! Extmarks: ranges of a text that carry a style or ghost text and follow edits (the
//! TypeScript `ExtmarkManager`). Offsets are character indices of the buffer.

use std::collections::HashMap;

/// A marked range.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Extmark {
    /// Identifier returned by [`ExtmarkManager::create`].
    pub id: u32,
    /// First character of the range.
    pub start: usize,
    /// One past the last character.
    pub end: usize,
    /// The type registered with [`ExtmarkManager::register_type`] (0 when none).
    pub type_id: u32,
    /// Foreground colour (`0xRRGGBBAA`), if any.
    pub fg: Option<u32>,
    /// Background colour, if any.
    pub bg: Option<u32>,
    /// Painting priority among overlapping marks.
    pub priority: i32,
    /// A ghost mark has no range text (virtual text) and survives an empty range.
    pub ghost: bool,
}

/// Options for [`ExtmarkManager::create`] (an [`Extmark`] without an id).
pub type CreateExtmark = Extmark;

/// A set of extmarks ordered by start.
#[derive(Debug, Default)]
pub struct ExtmarkManager {
    marks: Vec<Extmark>,
    types: HashMap<String, u32>,
    next_id: u32,
    next_type: u32,
}

impl ExtmarkManager {
    /// An empty manager.
    pub fn new() -> Self {
        ExtmarkManager { next_id: 1, next_type: 1, ..Default::default() }
    }

    /// The id of the type `name`, registering it on first use.
    pub fn register_type(&mut self, name: &str) -> u32 {
        if let Some(id) = self.types.get(name) {
            return *id;
        }
        let id = self.next_type;
        self.next_type += 1;
        self.types.insert(name.to_owned(), id);
        id
    }

    /// The id of a registered type, 0 when unknown.
    pub fn type_id(&self, name: &str) -> u32 {
        self.types.get(name).copied().unwrap_or(0)
    }

    /// Add a mark (the `id` field of `mark` is ignored) and return its id.
    pub fn create(&mut self, mark: CreateExtmark) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let at = self.marks.iter().position(|m| m.start > mark.start).unwrap_or(self.marks.len());
        self.marks.insert(at, Extmark { id, ..mark });
        id
    }

    /// Remove a mark; false when it does not exist.
    pub fn remove(&mut self, id: u32) -> bool {
        match self.marks.iter().position(|m| m.id == id) {
            Some(i) => {
                self.marks.remove(i);
                true
            }
            None => false,
        }
    }

    /// A mark by id.
    pub fn get(&self, id: u32) -> Option<&Extmark> {
        self.marks.iter().find(|m| m.id == id)
    }

    /// Every mark of a type.
    pub fn all_for_type(&self, type_id: u32) -> Vec<&Extmark> {
        self.marks.iter().filter(|m| m.type_id == type_id).collect()
    }

    /// Marks overlapping `start..end`.
    pub fn in_range(&self, start: usize, end: usize) -> Vec<&Extmark> {
        self.marks.iter().filter(|m| m.start < end && m.end > start).collect()
    }

    /// Marks overlapping a line `[line_start, line_end)`.
    pub fn for_line(&self, line_start: usize, line_end: usize) -> Vec<&Extmark> {
        self.in_range(line_start, line_end)
    }

    /// The ghost marks.
    pub fn ghost_texts(&self) -> Vec<&Extmark> {
        self.marks.iter().filter(|m| m.ghost).collect()
    }

    /// Remove every mark.
    pub fn clear(&mut self) {
        self.marks.clear();
    }

    /// Remove every mark of a type.
    pub fn clear_type(&mut self, type_id: u32) {
        self.marks.retain(|m| m.type_id != type_id);
    }

    /// Number of marks.
    pub fn count(&self) -> usize {
        self.marks.len()
    }

    /// Shift the marks for an edit that replaced `edit_start..old_end` with text ending at
    /// `new_end`: marks after the edit move, marks inside collapse or stretch, and non-ghost
    /// marks left empty are dropped (the same rules as the TypeScript manager).
    pub fn adjust_for_edit(&mut self, edit_start: usize, old_end: usize, new_end: usize) {
        let delta = new_end as isize - old_end as isize;
        let shift = |v: usize| (v as isize + delta).max(0) as usize;
        for m in &mut self.marks {
            if m.start >= old_end {
                m.start = shift(m.start);
                m.end = shift(m.end);
            } else if m.start >= edit_start {
                if m.end <= old_end {
                    m.start = edit_start;
                    m.end = edit_start;
                } else {
                    m.start = edit_start;
                    m.end = shift(m.end);
                }
            } else if m.end > edit_start {
                if m.end <= old_end {
                    m.end = edit_start;
                } else {
                    m.end = shift(m.end);
                }
            }
        }
        self.marks.retain(|m| m.ghost || m.start < m.end);
    }
}
