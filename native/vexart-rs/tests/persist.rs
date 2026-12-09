//! `persist`: a value saved by one run is restored by the next, and a key that is missing or no
//! longer parses as the signal's type keeps its initial value. One test, because the state file is
//! named by a process-wide environment variable.

mod common;

use common::*;
use vexart_rs::persist::{persist, save, ENV};
use vexart_rs::reactive::{create_signal, Signal};
use vexart_rs::{boxed, button, text, App};

struct Model {
    count: Signal<u32>,
    name: Signal<String>,
    flag: Signal<bool>,
    maybe: Signal<Option<i32>>,
    fresh: Signal<u32>,
}

/// A headless app whose view persists some signals, built on its own thread (an `App` is not `Send`).
fn run<R: Send + 'static>(f: impl FnOnce(&mut App, &Model) -> R + Send + 'static) -> R {
    std::thread::spawn(move || {
        let mut slot = None;
        let mut a = app(300, 120, || {
            let m = Model {
                count: create_signal(0),
                name: create_signal("initial".to_owned()),
                flag: create_signal(false),
                maybe: create_signal(None),
                fresh: create_signal(7),
            };
            persist("count", m.count);
            persist("name", m.name);
            persist("flag", m.flag);
            persist("maybe", m.maybe);
            persist("fresh", m.fresh);
            let count = m.count;
            slot = Some(m);
            boxed().child(text(move || format!("n = {}", count.get()))).child(button("Add", move || count.set(count.get_untracked() + 1)))
        });
        a.update();
        let m = slot.unwrap();
        f(&mut a, &m)
    })
    .join()
    .unwrap()
}

#[test]
fn state_survives_a_restart_and_a_changed_type_falls_back_to_the_initial_value() {
    let dir = std::env::temp_dir().join(format!("vexart-persist-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("state");
    std::env::set_var(ENV, &file);

    // First run: change values through the UI and by hand, then save as SIGUSR1 would.
    run(|a, m| {
        click_text(a, "Add");
        click_text(a, "Add");
        m.name.set("multi\nline\ttext".to_owned());
        m.flag.set(true);
        m.maybe.set(Some(-4));
        a.in_root(save).unwrap();
    });
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("count\t2\n") && saved.contains("name\tmulti\\nline\\ttext\n"), "{saved}");
    assert!(!dir.join("state.tmp").exists(), "the temporary file was renamed away");

    // Second run: restored before the first frame, so the view shows it at once.
    run(|a, m| {
        assert_eq!(m.count.get_clone_untracked(), 2);
        assert_eq!(m.name.get_clone_untracked(), "multi\nline\ttext");
        assert!(m.flag.get_clone_untracked());
        assert_eq!(m.maybe.get_clone_untracked(), Some(-4));
        assert!(find_text(a, "n = 2").is_some(), "the first frame already shows the restored value");
        click_text(a, "Add");
        assert_eq!(m.count.get_clone_untracked(), 3, "and it is live: the restored signal still drives the UI");
        // The edit changed the type of `fresh` in the file below: unparseable text keeps the initial value.
        assert_eq!(m.fresh.get_clone_untracked(), 7);
    });

    // A saved value that does not parse as the signal's type, and a key the file lacks.
    std::fs::write(&file, "count\tnot a number\nname\tkept\n").unwrap();
    run(|_, m| {
        assert_eq!(m.count.get_clone_untracked(), 0, "the type changed since the save");
        assert_eq!(m.name.get_clone_untracked(), "kept");
        assert!(!m.flag.get_clone_untracked(), "a missing key keeps the initial value");
    });

    // No file at all (the first run): everything starts initial and save still works.
    std::fs::remove_file(&file).unwrap();
    run(|_, m| {
        assert_eq!(m.count.get_clone_untracked(), 0);
        assert_eq!(m.fresh.get_clone_untracked(), 7);
    });

    // Without the variable `persist` does nothing at all: no file is written.
    std::env::remove_var(ENV);
    run(|a, m| {
        a.in_root(|| m.count.set(9));
        a.in_root(save).unwrap();
    });
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
