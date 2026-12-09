//! Change detection for `vexart dev`: poll file modification times.
//!
//! A snapshot is `(modification time, length)` of every watched file. Polling needs no
//! dependency and behaves the same on every platform, including the cases a notification API
//! gets wrong (editors that save by renaming over the file, network and container mounts,
//! coalesced or dropped event bursts). The cost is a stat per source file per tick, a few
//! milliseconds for a few hundred files, and a latency of at most one tick. Only `.rs` and
//! `.toml` files are watched (not `Cargo.lock`, which cargo itself rewrites), and never `target`,
//! `node_modules` or hidden directories.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// `(modification time in nanoseconds since the epoch, length)` per file.
pub type Snapshot = BTreeMap<PathBuf, (u128, u64)>;

/// A directory to watch. `any_file` watches every file in it (an explicit `--watch`: assets pulled
/// in by `include_bytes!`, say), otherwise only Rust sources and manifests.
#[derive(Debug, Clone)]
pub struct Root {
    pub path: PathBuf,
    pub any_file: bool,
}

fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || name == "target" || name == "node_modules"
}

fn watched(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "rs" || e == "toml")
}

fn stamp(path: &Path) -> Option<(u128, u64)> {
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let nanos = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    Some((nanos, meta.len()))
}

pub fn scan(roots: &[Root]) -> Snapshot {
    let mut seen = Snapshot::new();
    for root in roots {
        if root.path.is_file() {
            seen.extend(stamp(&root.path).map(|s| (root.path.clone(), s)));
            continue;
        }
        let mut dirs = vec![root.path.clone()];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    if !skipped_dir(&entry.file_name().to_string_lossy()) {
                        dirs.push(path);
                    }
                } else if (root.any_file || watched(&path)) && !entry.file_name().to_string_lossy().starts_with('.') {
                    seen.extend(stamp(&path).map(|s| (path, s)));
                }
            }
        }
    }
    seen
}

/// A file that differs between two snapshots (added, removed or modified), if any.
pub fn first_difference(before: &Snapshot, after: &Snapshot) -> Option<PathBuf> {
    after
        .iter()
        .find(|(path, stamp)| before.get(*path) != Some(stamp))
        .map(|(path, _)| path.clone())
        .or_else(|| before.keys().find(|path| !after.contains_key(*path)).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vexart-watch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn roots(dir: &Path, any_file: bool) -> Vec<Root> {
        vec![Root { path: dir.to_path_buf(), any_file }]
    }

    #[test]
    fn sources_and_manifests_are_watched_and_build_output_is_not() {
        let dir = temp("filter");
        for (path, text) in [("src/main.rs", "a"), ("Cargo.toml", "b"), ("Cargo.lock", "c"), ("README.md", "d"), ("target/debug/x.rs", "e"), (".git/hooks/y.rs", "f"), ("node_modules/z.rs", "g")] {
            let file = dir.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let names = |any| scan(&roots(&dir, any)).keys().map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(false), ["Cargo.toml", "src/main.rs"]);
        assert_eq!(names(true), ["Cargo.lock", "Cargo.toml", "README.md", "src/main.rs"], "an explicit watch takes any file, still not target or hidden dirs");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edits_additions_and_removals_are_differences() {
        let dir = temp("diff");
        fs::write(dir.join("a.rs"), "1").unwrap();
        let before = scan(&roots(&dir, false));
        assert_eq!(first_difference(&before, &scan(&roots(&dir, false))), None);
        fs::write(dir.join("a.rs"), "22").unwrap();
        assert_eq!(first_difference(&before, &scan(&roots(&dir, false))), Some(dir.join("a.rs")));
        let edited = scan(&roots(&dir, false));
        fs::write(dir.join("b.rs"), "").unwrap();
        assert_eq!(first_difference(&edited, &scan(&roots(&dir, false))), Some(dir.join("b.rs")));
        let two = scan(&roots(&dir, false));
        fs::remove_file(dir.join("a.rs")).unwrap();
        assert_eq!(first_difference(&two, &scan(&roots(&dir, false))), Some(dir.join("a.rs")));
        fs::remove_dir_all(&dir).unwrap();
    }
}
