//! The devtools server: the protocol driven in-process against a headless app (no GPU), and the
//! `devtools_app` fixture as a real process on its socket (rendering needs a GPU, hence
//! `gpu-tests`): click, read the tree, take a screenshot and decode it.

mod common;

use common::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use vexart_rs::devtools::json::Value;
use vexart_rs::devtools::Devtools;
use vexart_rs::reactive::create_signal;
use vexart_rs::{boxed, button, text, App};

/// A scratch directory removed on drop. Short names: a Unix socket path is limited to ~100 bytes.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = PathBuf::from("/tmp").join(format!("vxdt-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A client sharing the app's thread: the request is written, the server serviced, the answer read.
struct Local {
    stream: BufReader<UnixStream>,
    next: u64,
}

impl Local {
    fn connect(server: &Devtools) -> Local {
        let stream = UnixStream::connect(server.path()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        Local { stream: BufReader::new(stream), next: 1 }
    }

    fn send(&mut self, line: &str) {
        self.stream.get_mut().write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.stream.read_line(&mut line).unwrap();
        Value::parse(line.trim()).unwrap()
    }

    /// One request, answered at once; the `result` or the error text.
    fn ask(&mut self, server: &mut Devtools, app: &mut App, op: &str, args: &str) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let extra = if args.is_empty() { String::new() } else { format!(",{args}") };
        self.send(&format!("{{\"id\":{id},\"op\":\"{op}\"{extra}}}"));
        // A short wait: the connection is accepted on one service call, the request read on the next.
        for _ in 0..3 {
            server.service(app);
        }
        let v = self.read();
        assert_eq!(v.get("id").and_then(Value::as_f64), Some(id as f64));
        match v.get("ok").and_then(Value::as_bool) {
            Some(true) => Ok(v.get("result").cloned().unwrap()),
            _ => Err(v.get("error").and_then(Value::as_str).unwrap().to_owned()),
        }
    }
}

fn counter_app() -> App {
    app(400, 200, || {
        let count = create_signal(0u32);
        vexart_rs::devtools::expose_signal("count", *count);
        boxed().column().gap(8.0).padding(10.0).child(text(move || format!("clicked {} times", count.get()))).child(button("Add", move || count.set(count.get_untracked() + 1)))
    })
}

fn server_in(dir: &Temp) -> Devtools {
    Devtools::start(Some(dir.0.join("s.sock"))).unwrap()
}

#[test]
fn the_socket_is_private_and_removed_on_exit() {
    let dir = Temp::new("perm");
    let server = server_in(&dir);
    let mode = std::fs::metadata(server.path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let path = server.path().to_owned();
    drop(server);
    assert!(!path.exists());
}

#[test]
fn a_default_socket_lives_in_a_private_directory() {
    // Another process-wide env var would race with other tests: only the directory rule is checked.
    let dir = vexart_rs::devtools::default_dir();
    let server = Devtools::start(None).unwrap();
    assert!(server.path().starts_with(&dir));
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode & 0o077, 0, "the directory is closed to other users");
}

#[test]
fn tree_find_and_node_describe_the_app() {
    let dir = Temp::new("tree");
    let (mut server, mut a) = (server_in(&dir), counter_app());
    let mut c = Local::connect(&server);

    let hello = c.ask(&mut server, &mut a, "hello", "").unwrap();
    assert_eq!(hello.get("width").and_then(Value::as_f64), Some(400.0));

    let found = c.ask(&mut server, &mut a, "find", r#""text":"Add""#).unwrap();
    assert_eq!(found.get("count").and_then(Value::as_f64), Some(1.0));
    let node = &found.get("nodes").unwrap().as_array().unwrap()[0];
    assert_eq!(node.get("kind").and_then(Value::as_str), Some("text"));
    let [x, y, w, h] = a.tree().abs_rect(find_text(&a, "Add").unwrap()).unwrap().map(|v| v.round() as f64);
    let rect: Vec<f64> = node.get("rect").unwrap().as_array().unwrap().iter().filter_map(Value::as_f64).collect();
    assert_eq!(rect, [x, y, w, h]);
    let center: Vec<f64> = node.get("center").unwrap().as_array().unwrap().iter().filter_map(Value::as_f64).collect();
    assert_eq!(center, [(x + w / 2.0).round(), (y + h / 2.0).round()]);

    let by_part = c.ask(&mut server, &mut a, "find", r#""contains":"clicked","kind":"text""#).unwrap();
    assert_eq!(by_part.get("count").and_then(Value::as_f64), Some(1.0));
    // A find with no criteria matches nothing rather than everything.
    assert_eq!(c.ask(&mut server, &mut a, "find", "").unwrap().get("count").and_then(Value::as_f64), Some(0.0));

    let id = node.get("id").and_then(Value::as_f64).unwrap();
    let one = c.ask(&mut server, &mut a, "node", &format!("\"node\":{id}")).unwrap();
    assert_eq!(one.get("text").and_then(Value::as_str), Some("Add"));

    let tree = c.ask(&mut server, &mut a, "tree", "").unwrap();
    let json = tree.to_json();
    assert!(json.contains("clicked 0 times") && json.contains("\"children\""), "{json}");
    let shallow = c.ask(&mut server, &mut a, "tree", r#""depth":0"#).unwrap();
    assert!(shallow.get("root").unwrap().get("children").is_none());

    assert_eq!(c.ask(&mut server, &mut a, "node", "\"node\":9999999").unwrap_err(), "no node 9999999");
}

#[test]
fn clicking_by_coordinates_and_typing_drive_the_app_and_state_is_readable() {
    let dir = Temp::new("click");
    let (mut server, mut a) = (server_in(&dir), counter_app());
    let mut c = Local::connect(&server);

    let state = |c: &mut Local, s: &mut Devtools, a: &mut App| c.ask(s, a, "state", r#""name":"count""#).unwrap().get("count").and_then(Value::as_str).map(str::to_owned);
    assert_eq!(state(&mut c, &mut server, &mut a).as_deref(), Some("0"));

    a.update();
    let (x, y) = center(&a, find_text(&a, "Add").unwrap());
    c.ask(&mut server, &mut a, "mouse", &format!("\"kind\":\"click\",\"x\":{x},\"y\":{y}")).unwrap();
    assert_eq!(state(&mut c, &mut server, &mut a).as_deref(), Some("1"));
    a.update();
    assert!(find_text(&a, "clicked 1 times").is_some());

    // Keyboard: focus the button with Tab, press it with Enter.
    c.ask(&mut server, &mut a, "key", r#""key":"tab""#).unwrap();
    c.ask(&mut server, &mut a, "key", r#""key":"enter""#).unwrap();
    assert_eq!(state(&mut c, &mut server, &mut a).as_deref(), Some("2"));
    let all = c.ask(&mut server, &mut a, "state", "").unwrap();
    assert_eq!(all.get("count").and_then(Value::as_str), Some("2"));
    assert!(c.ask(&mut server, &mut a, "state", r#""name":"nope""#).is_err());

    // The focused node shows in the tree.
    let tree = c.ask(&mut server, &mut a, "tree", "").unwrap();
    assert!(tree.get("focused").and_then(Value::as_f64).is_some());
    assert!(tree.to_json().contains("\"focus\":true"));

    c.ask(&mut server, &mut a, "resize", r#""width":300,"height":150"#).unwrap();
    assert_eq!(a.size(), (300, 150));
    assert!(c.ask(&mut server, &mut a, "resize", r#""width":0,"height":5"#).is_err());
}

#[test]
fn bad_requests_get_errors_and_the_connection_survives() {
    let dir = Temp::new("bad");
    let (mut server, mut a) = (server_in(&dir), counter_app());
    let mut c = Local::connect(&server);
    c.send("this is not json");
    for _ in 0..3 {
        server.service(&mut a);
    }
    let v = c.read();
    assert_eq!(v.get("ok").and_then(Value::as_bool), Some(false));
    assert!(v.get("error").and_then(Value::as_str).unwrap().starts_with("bad request"));
    assert!(c.ask(&mut server, &mut a, "nonsense", "").unwrap_err().contains("unknown op"));
    assert!(c.ask(&mut server, &mut a, "key", r#""key":"hyper+nothing""#).is_err());
    assert!(c.ask(&mut server, &mut a, "mouse", r#""kind":"teleport","x":1,"y":1"#).is_err());
    assert!(c.ask(&mut server, &mut a, "screenshot", "").is_err());
    // Still serving.
    assert!(c.ask(&mut server, &mut a, "hello", "").is_ok());
    // A client that goes away does not disturb the others.
    let mut other = Local::connect(&server);
    assert!(other.ask(&mut server, &mut a, "hello", "").is_ok());
    drop(other);
    assert!(c.ask(&mut server, &mut a, "hello", "").is_ok());
}

#[test]
fn idle_and_frame_waits_are_answered_when_their_condition_holds() {
    let dir = Temp::new("wait");
    let (mut server, mut a) = (server_in(&dir), counter_app());
    let mut c = Local::connect(&server);
    c.send(r#"{"id":1,"op":"idle","timeout_ms":500}"#);
    c.send(r#"{"id":2,"op":"frame","timeout_ms":60}"#);
    for _ in 0..3 {
        server.service(&mut a);
    }
    // Nothing answered yet; the run loop must not sleep: a request was just handled.
    assert_eq!(server.timeout_hint(Instant::now()), Some(Duration::ZERO));
    // A frame ran: that answers `frame`, but the app was busy, so `idle` keeps waiting.
    let busy = Some(vexart_rs::FrameTimes::default());
    server.after_frame(&a, busy, false);
    let first = c.read();
    assert_eq!(first.get("id").and_then(Value::as_f64), Some(2.0));
    assert_eq!(first.get("ok").and_then(Value::as_bool), Some(true));
    // The next iteration had nothing to do: idle.
    server.after_frame(&a, None, false);
    let second = c.read();
    assert_eq!(second.get("id").and_then(Value::as_f64), Some(1.0));
    assert_eq!(second.get("ok").and_then(Value::as_bool), Some(true));
    assert_eq!(server.timeout_hint(Instant::now()), None, "no waiter left: the loop may sleep");

    // A frame that never comes times out with an error instead of hanging the client.
    c.send(r#"{"id":3,"op":"frame","timeout_ms":30}"#);
    for _ in 0..3 {
        server.service(&mut a);
    }
    std::thread::sleep(Duration::from_millis(40));
    server.after_frame(&a, None, false);
    let timeout = c.read();
    assert_eq!(timeout.get("ok").and_then(Value::as_bool), Some(false));
    assert!(timeout.get("error").and_then(Value::as_str).unwrap().contains("timed out"));
}

#[test]
fn quit_asks_the_app_to_exit() {
    let dir = Temp::new("quit");
    let (mut server, mut a) = (server_in(&dir), counter_app());
    let mut c = Local::connect(&server);
    c.ask(&mut server, &mut a, "quit", "").unwrap();
    assert!(a.quit_requested());
}

/// The fixture app as a child process, and a client on its socket.
#[cfg(feature = "gpu-tests")]
mod process {
    use super::*;
    use std::process::{Child, Command, Stdio};
    use vexart_rs::devtools::client::Client;

    /// `target/<profile>`: the parent of the `deps` (classic layout) or `build` (cargo's newer
    /// build-dir layout) directory that holds this test executable.
    fn profile_dir() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let marker = exe.ancestors().find(|a| a.file_name().is_some_and(|n| n == "deps" || n == "build")).expect("target/<profile>/{deps,build}");
        marker.parent().unwrap().to_path_buf()
    }

    /// `target/<profile>/examples/devtools_app`, built on demand when a single test target was asked for.
    fn fixture() -> PathBuf {
        let profile = profile_dir();
        static BUILD: std::sync::Once = std::sync::Once::new();
        BUILD.call_once(|| {
            let mut cargo = Command::new(env!("CARGO"));
            cargo.args(["build", "-p", "vexart-rs", "--features", "devtools", "--example", "devtools_app"]);
            // The profile this test binary was built with (`release`, `fast`), so the example lands next to it.
            let name = profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name != "debug" {
                cargo.args(["--profile", &name]);
            }
            assert!(cargo.status().unwrap().success(), "building the fixture");
        });
        profile.join("examples/devtools_app")
    }

    struct App {
        child: Child,
        socket: PathBuf,
        _dir: Temp,
    }

    impl App {
        fn start() -> (App, Client) {
            let dir = Temp::new("proc");
            let socket = dir.0.join("app.sock");
            let child = Command::new(fixture()).env("VEXART_DEVTOOLS", &socket).stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            let client = loop {
                if let Ok(c) = Client::connect(&socket, Duration::from_secs(20)) {
                    break c;
                }
                assert!(Instant::now() < deadline, "the app never opened its socket");
                std::thread::sleep(Duration::from_millis(50));
            };
            (App { child, socket, _dir: dir }, client)
        }
    }

    impl Drop for App {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn num(v: &Value, key: &str) -> f64 {
        v.get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("no number {key} in {}", v.to_json()))
    }

    #[test]
    fn click_a_button_read_the_tree_and_take_a_screenshot() {
        let (mut app, mut c) = App::start();
        let hello = c.request("hello", Value::object()).unwrap();
        assert_eq!(num(&hello, "pid") as u32, app.child.id());
        c.request("idle", Value::object()).unwrap();

        let found = c.request("find", Value::object().with("text", "Click me")).unwrap();
        let node = &found.get("nodes").unwrap().as_array().unwrap()[0];
        let at = node.get("center").unwrap().as_array().unwrap();
        c.request("mouse", Value::object().with("kind", "click").with("x", at[0].as_f64().unwrap()).with("y", at[1].as_f64().unwrap())).unwrap();
        c.request("idle", Value::object()).unwrap();

        let state = c.request("state", Value::object()).unwrap();
        assert_eq!(state.get("count").and_then(Value::as_str), Some("1"));
        let label = c.request("find", Value::object().with("contains", "clicked")).unwrap();
        assert!(label.to_json().contains("clicked 1 times"), "{}", label.to_json());

        let shot = app._dir.0.join("shot.png");
        let answer = c.request("screenshot", Value::object().with("path", shot.display().to_string())).unwrap();
        assert_eq!((num(&answer, "width"), num(&answer, "height")), (640.0, 360.0));
        let img = image::open(&shot).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (640, 360));
        let mut colours = std::collections::HashSet::new();
        img.pixels().for_each(|p| {
            colours.insert(p.0);
        });
        assert!(colours.len() > 8, "the screenshot shows the UI, not a blank frame ({} colours)", colours.len());

        let stats = c.request("stats", Value::object()).unwrap();
        assert!(num(&stats, "frames") >= 2.0);
        assert!(num(stats.get("memory").unwrap(), "footprint_bytes") > 0.0);
        assert!(stats.get("last_frame").unwrap().get("layout_ms").is_some());

        c.request("quit", Value::object()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the app did not quit");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!Path::new(&app.socket).exists(), "the socket was removed on exit");
    }

    #[test]
    fn keyboard_and_a_second_client() {
        let (app, mut c) = App::start();
        c.request("idle", Value::object()).unwrap();
        c.request("key", Value::object().with("key", "tab")).unwrap();
        c.request("key", Value::object().with("key", "enter")).unwrap();
        c.request("idle", Value::object()).unwrap();
        let mut other = Client::connect(&app.socket, Duration::from_secs(20)).unwrap();
        let state = other.request("state", Value::object().with("name", "count")).unwrap();
        assert_eq!(state.get("count").and_then(Value::as_str), Some("1"));
    }
}
