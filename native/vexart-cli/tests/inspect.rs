//! `vexart inspect` as a real process against a devtools server: tree, find, click, key, type,
//! state and the error paths. The app lives on a thread of the test (a headless `App`, no GPU:
//! frames are not drawn, the tree is laid out), the `vexart` binary is the client.

mod common;

use common::{Temp, VEXART};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use vexart_core::{Gpu, TransportMode};
use vexart_rs::devtools::Devtools;
use vexart_rs::reactive::create_signal;
use vexart_rs::{boxed, button, text, App, AppConfig, Presentation};

/// A headless app serving devtools on its own thread until dropped.
struct Served {
    socket: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    _dir: Temp,
}

impl Served {
    fn start() -> Served {
        let dir = Temp::new("inspect");
        let socket = dir.0.join("app.sock");
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, wait) = std::sync::mpsc::channel();
        let (path, flag) = (socket.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let config = AppConfig { width: 400, height: 200, gpu: Gpu::Lazy, transport: TransportMode::Direct, presentation: Presentation::Discard, ..AppConfig::default() };
            let mut app = App::new(config, || {
                let count = create_signal(0u32);
                vexart_rs::devtools::expose_signal("count", *count);
                boxed().column().gap(8.0).padding(10.0).child(text(move || format!("clicked {} times", count.get()))).child(button("Add", move || count.set(count.get_untracked() + 1)))
            })
            .expect("a lazy context needs no adapter");
            let mut server = Devtools::start(Some(path)).expect("devtools socket");
            ready.send(()).unwrap();
            while !flag.load(Ordering::Relaxed) {
                app.update();
                server.service(&mut app);
                server.after_frame(&app, None, false);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        wait.recv().unwrap();
        Served { socket: socket.display().to_string(), stop, thread: Some(thread), _dir: dir }
    }

    /// Run `vexart inspect --socket <it> args...`: exit code, stdout, stderr.
    fn inspect(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(VEXART).args(["inspect", "--socket", &self.socket]).args(args).output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.inspect(args);
        assert_eq!(code, 0, "vexart inspect {args:?} failed: {err}");
        out
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[test]
fn tree_find_and_stats_print_what_the_app_shows() {
    let app = Served::start();
    let tree = app.ok(&["tree"]);
    assert!(tree.contains("\"clicked 0 times\"") && tree.contains("\"Add\""), "{tree}");
    assert!(tree.lines().any(|l| l.starts_with("#") && l.contains("box [0,0 400x200]")), "{tree}");
    let shallow = app.ok(&["tree", "--depth", "0"]);
    assert_eq!(shallow.lines().count(), 1);

    let found = app.ok(&["find", "--contains", "clicked"]);
    assert_eq!(found.lines().count(), 1);
    assert!(found.contains("\"clicked 0 times\""));
    let json = app.ok(&["--json", "find", "--text", "Add"]);
    assert!(json.starts_with("{\"count\":1,"), "{json}");

    let stats = app.ok(&["stats"]);
    assert!(stats.contains("nodes") && stats.contains("memory:"), "{stats}");
}

#[test]
fn click_key_type_and_state_drive_the_app() {
    let app = Served::start();
    assert_eq!(app.ok(&["state", "count"]).trim(), "count = 0");
    app.ok(&["click", "--text", "Add"]);
    assert_eq!(app.ok(&["state", "count"]).trim(), "count = 1");
    app.ok(&["key", "tab"]);
    app.ok(&["key", "enter"]);
    assert_eq!(app.ok(&["state"]).trim(), "count = 2");
    // By pixel position: the centre of the button, read from find.
    let at = app.ok(&["--json", "find", "--text", "Add"]);
    let centre: Vec<&str> = at.split("\"center\":[").nth(1).unwrap().split(']').next().unwrap().split(',').collect();
    app.ok(&["click", centre[0], centre[1]]);
    assert_eq!(app.ok(&["state", "count"]).trim(), "count = 3");
    assert!(app.ok(&["tree"]).contains("clicked 3 times"));
    app.ok(&["type", "hello", "world"]);
    app.ok(&["resize", "300", "150"]);
    assert!(app.ok(&["tree", "--depth", "0"]).contains("[0,0 300x150]"));
    app.ok(&["idle"]);
}

#[test]
fn errors_exit_nonzero_with_a_message() {
    let app = Served::start();
    let (code, _, err) = app.inspect(&["click", "--text", "Nonexistent"]);
    assert_eq!((code, err.contains("no node matches")), (1, true), "{err}");
    let (code, _, err) = app.inspect(&["key", "hyper+nope"]);
    assert_eq!((code, err.contains("unknown key")), (1, true), "{err}");
    // A wrong command line exits 2, like every other subcommand.
    let (code, _, err) = app.inspect(&["frobnicate"]);
    assert_eq!((code, err.contains("unknown command")), (2, true), "{err}");
    let (code, _, err) = app.inspect(&["tree", "--bogus"]);
    assert_eq!((code, err.contains("unknown option")), (2, true), "{err}");
    let (code, _, _) = app.inspect(&["resize", "wide", "10"]);
    assert_eq!(code, 2);
    let missing = Command::new(VEXART).arg("inspect").output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    let (code, _, err) = app.inspect(&["state", "missing"]);
    assert!(code == 1 && err.contains("no exposed state"), "{err}");
    let out = Command::new(VEXART).args(["inspect", "--socket", "/nonexistent/x.sock", "tree"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot connect"));
}

#[test]
fn inspect_help_documents_the_exit_codes() {
    let out = Command::new(VEXART).args(["inspect", "--help"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Exit status: 0 on success; 1 ") && text.contains("wrong (unknown command or option"), "{text}");
    let top = Command::new(VEXART).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&top.stdout).contains("Exit status"));
}

#[test]
fn inspect_help_lists_the_commands() {
    let out = Command::new(VEXART).args(["inspect", "--help"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    for word in ["tree", "find", "click", "key", "type", "screenshot", "stats"] {
        assert!(text.contains(word), "{word}");
    }
}

#[test]
fn mcp_serves_the_same_operations_over_stdio() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let app = Served::start();
    let mut child = Command::new(VEXART).args(["mcp", "--socket", &app.socket]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    // A notification has no id and gets no answer: nothing to read.
    let mut ask = |line: &str| -> String {
        writeln!(stdin, "{line}").unwrap();
        let mut answer = String::new();
        if line.contains("\"id\"") {
            out.read_line(&mut answer).unwrap();
        }
        answer
    };
    assert!(ask(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).contains("protocolVersion"));
    assert!(ask(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_empty());
    assert!(ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).contains("vexart_screenshot"));
    let clicked = ask(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vexart_click","arguments":{"text":"Add"}}}"#);
    assert!(clicked.contains("\"isError\":false"), "{clicked}");
    let state = ask(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"vexart_state","arguments":{"name":"count"}}}"#);
    assert!(state.contains("count\\\":\\\"1"), "{state}");
    let missing = ask(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"vexart_click","arguments":{"text":"Nope"}}}"#);
    assert!(missing.contains("\"isError\":true") && missing.contains("no node matches"), "{missing}");
    // The closure's borrow of stdin ends with its last use: closing stdin ends the server.
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
