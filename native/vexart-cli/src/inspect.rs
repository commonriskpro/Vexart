//! `vexart inspect`: the client of an app's devtools socket, for a shell or an agent. One
//! invocation is one request (or a find followed by an input and a wait for idle), so every
//! command is scriptable and prints something a person or a model can read; `--json` prints the
//! raw protocol answer instead.

use std::path::PathBuf;
use std::time::Duration;
use vexart_rs::devtools::client::{discover, Client};
use vexart_rs::devtools::json::Value;

pub const USAGE: &str = "\
Usage: vexart inspect [--socket <path>] <command> [options]

Inspect and drive a running app that was started with devtools: `vexart dev --devtools`, or
an app built with the `vexart-rs/devtools` feature and run with `VEXART_DEVTOOLS=1`.

Commands:
  tree [--depth N] [--node ID]     the element tree: id, kind, pixel rectangle, text, flags
  find (--text T | --contains T | --kind K) [--focusable]
                                   nodes by exact text, part of the text, or kind
  state [name]                     the values the app opted in with `devtools::expose`
  screenshot <file.png>            write the current frame as a PNG
  key <spec>                       press a key: enter, escape, tab, f5, a, ctrl+c, shift+tab
  type <text>                      type characters
  click (--text T | --contains T | --node ID | <x> <y>) [--button right|middle]
                                   click the centre of a node, or a pixel position
  scroll <x> <y> <dy> [dx]         wheel ticks at a pixel position (positive: down)
  resize <width> <height>          resize the frame
  idle [--timeout ms]              wait until the app has nothing left to do
  stats                            frame times, damage, emitted bytes, memory, node count
  quit                             ask the app to exit
  sockets                          list the apps that can be inspected

Options:
  --socket <path>   the app's socket (default: the only running app; VEXART_DEVTOOLS_SOCKET)
  --json            print the raw JSON answer
  --no-wait         key, type, click and scroll return at once instead of waiting for idle

Exit status: 0 on success; 1 when the request could not be carried out (no app to inspect, the
socket does not answer, no node matches, the app refused the request); 2 when the command line is
wrong (unknown command or option, missing or malformed argument).
";

/// A request to make, parsed from the command line.
struct Plan {
    op: &'static str,
    args: Value,
    /// Wait for the app to settle after an input.
    settle: bool,
}

/// Why a command did not complete: a wrong command line (exit 2, like every other subcommand) or a
/// request that could not be carried out (exit 1).
enum Fail {
    Usage(String),
    Failed(String),
}

impl From<String> for Fail {
    fn from(message: String) -> Self {
        Fail::Failed(message)
    }
}

impl From<&str> for Fail {
    fn from(message: &str) -> Self {
        Fail::Failed(message.to_owned())
    }
}

pub fn run(args: &[String]) -> i32 {
    match go(args) {
        Ok(()) => 0,
        Err(Fail::Usage(message)) => {
            eprintln!("vexart inspect: {message}");
            2
        }
        Err(Fail::Failed(message)) => {
            eprintln!("vexart inspect: {message}");
            1
        }
    }
}

fn go(args: &[String]) -> Result<(), Fail> {
    let mut socket = std::env::var_os("VEXART_DEVTOOLS_SOCKET").map(PathBuf::from);
    let (mut json, mut wait) = (false, true);
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--socket" => socket = Some(PathBuf::from(it.next().ok_or_else(|| Fail::Usage("--socket needs a path".to_owned()))?)),
            "--json" => json = true,
            "--no-wait" => wait = false,
            _ => rest.push(a.clone()),
        }
    }
    let Some((command, rest)) = rest.split_first() else { return Err(Fail::Usage(format!("missing command\n\n{USAGE}"))) };
    if command == "sockets" {
        for path in discover() {
            println!("{}", path.display());
        }
        return Ok(());
    }
    let plan = plan(command, rest).map_err(Fail::Usage)?;
    let socket = match socket {
        Some(s) => s,
        None => pick()?,
    };
    // Waits are bounded by the app (2 s by default); leave room for them.
    let mut client = Client::connect(&socket, Duration::from_secs(30)).map_err(|e| format!("cannot connect to {}: {e}", socket.display()))?;
    let mut args = plan.args;
    let mut op = plan.op;
    // `click --text` and friends: find the node first, then click its centre.
    if op == "click" {
        args = resolve_click(&mut client, args)?;
        op = "mouse";
    }
    let answer = client.request(op, args)?;
    if plan.settle && wait {
        client.request("idle", Value::object())?;
    }
    if json {
        println!("{}", answer.to_json());
    } else {
        print_answer(op, &answer);
    }
    Ok(())
}

fn pick() -> Result<PathBuf, String> {
    let mut found = discover();
    match found.len() {
        0 => Err("no app with devtools is running (start one with `vexart dev --devtools`)".to_owned()),
        1 => Ok(found.remove(0)),
        _ => Err(format!("several apps are running; choose one with --socket:\n{}", found.iter().map(|p| format!("  {}", p.display())).collect::<Vec<_>>().join("\n"))),
    }
}

fn number(s: &str, what: &str) -> Result<f64, String> {
    s.parse().map_err(|_| format!("{what}: {s:?} is not a number"))
}

/// The value of `--flag value` in `rest`, and the arguments that are not options.
/// `--flag value` pairs, plain arguments, and the switches present.
type Parsed = (Vec<(String, String)>, Vec<String>, Vec<String>);

fn options(rest: &[String], flags: &[&str], switches: &[&str]) -> Result<Parsed, String> {
    let (mut given, mut plain, mut on) = (Vec::new(), Vec::new(), Vec::new());
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        if flags.contains(&a.as_str()) {
            given.push((a.clone(), it.next().ok_or(format!("{a} needs a value"))?.clone()));
        } else if switches.contains(&a.as_str()) {
            on.push(a.clone());
        } else if a.starts_with("--") {
            return Err(format!("unknown option {a}"));
        } else {
            plain.push(a.clone());
        }
    }
    Ok((given, plain, on))
}

fn plan(command: &str, rest: &[String]) -> Result<Plan, String> {
    let now = |op, args| Ok(Plan { op, args, settle: false });
    let input = |op, args| Ok(Plan { op, args, settle: true });
    match command {
        "tree" => {
            let (given, _, _) = options(rest, &["--depth", "--node"], &[])?;
            let mut args = Value::object();
            for (k, v) in given {
                args = args.with(&k[2..], number(&v, &k)?);
            }
            now("tree", args)
        }
        "find" => {
            let (given, _, on) = options(rest, &["--text", "--contains", "--kind"], &["--focusable"])?;
            let mut args = Value::object();
            for (k, v) in given {
                args = args.with(&k[2..], v);
            }
            if !on.is_empty() {
                args = args.with("focusable", true);
            }
            now("find", args)
        }
        "state" => now("state", rest.first().map_or(Value::object(), |n| Value::object().with("name", n.as_str()))),
        "screenshot" => {
            let path = rest.first().ok_or("screenshot needs a file path")?;
            // The app writes the file: hand it an absolute path, its working directory is not ours.
            let abs = std::path::absolute(path).map_err(|e| format!("{path}: {e}"))?;
            now("screenshot", Value::object().with("path", abs.display().to_string()))
        }
        "key" => input("key", Value::object().with("key", rest.first().ok_or("key needs a key spec")?.as_str())),
        "type" => input("type", Value::object().with("text", rest.join(" "))),
        "click" => {
            let (given, plain, _) = options(rest, &["--text", "--contains", "--node", "--button"], &[])?;
            let mut args = Value::object().with("kind", "click");
            for (k, v) in given {
                args = match k.as_str() {
                    "--node" => args.with("node", number(&v, "--node")?),
                    "--button" => args.with("button", v),
                    other => args.with(&format!("find_{}", &other[2..]), v),
                };
            }
            if let [x, y] = plain.as_slice() {
                args = args.with("x", number(x, "x")?).with("y", number(y, "y")?);
            } else if !plain.is_empty() {
                return Err("click takes <x> <y>, or --text/--contains/--node".to_owned());
            }
            input("click", args)
        }
        "scroll" => {
            let [x, y, dy, rest @ ..] = rest else { return Err("scroll needs <x> <y> <dy> [dx]".to_owned()) };
            let dx = rest.first().map_or(Ok(0.0), |d| number(d, "dx"))?;
            input("mouse", Value::object().with("kind", "wheel").with("x", number(x, "x")?).with("y", number(y, "y")?).with("dy", number(dy, "dy")?).with("dx", dx))
        }
        "resize" => {
            let [w, h] = rest else { return Err("resize needs <width> <height>".to_owned()) };
            now("resize", Value::object().with("width", number(w, "width")?).with("height", number(h, "height")?))
        }
        "idle" => {
            let (given, _, _) = options(rest, &["--timeout"], &[])?;
            let args = given.first().map_or(Ok(Value::object()), |(_, v)| number(v, "--timeout").map(|ms| Value::object().with("timeout_ms", ms)))?;
            now("idle", args)
        }
        "stats" => now("stats", Value::object()),
        "quit" => now("quit", Value::object()),
        other => Err(format!("unknown command {other:?}\n\n{USAGE}")),
    }
}

/// Turn a `click` with `find_*` or `node` arguments into a `mouse` request at the node's centre.
fn resolve_click(client: &mut Client, args: Value) -> Result<Value, String> {
    if args.get("x").is_some() {
        return Ok(args);
    }
    let centre = if let Some(node) = args.get("node").cloned() {
        let n = client.request("node", Value::object().with("node", node))?;
        let r: Vec<f64> = n.get("rect").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        let [x, y, w, h] = r.as_slice() else { return Err("the node has no rectangle".to_owned()) };
        (x + w / 2.0, y + h / 2.0)
    } else {
        let mut query = Value::object().with("limit", 1u32);
        for key in ["text", "contains"] {
            if let Some(v) = args.get(&format!("find_{key}")) {
                query = query.with(key, v.clone());
            }
        }
        let found = client.request("find", query)?;
        let first = found.get("nodes").and_then(Value::as_array).and_then(|n| n.first()).ok_or("no node matches")?;
        let c: Vec<f64> = first.get("center").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        let [x, y] = c.as_slice() else { return Err("the node has no rectangle".to_owned()) };
        (*x, *y)
    };
    let mut out = Value::object().with("kind", "click").with("x", centre.0).with("y", centre.1);
    if let Some(b) = args.get("button") {
        out = out.with("button", b.clone());
    }
    Ok(out)
}

fn print_answer(op: &str, v: &Value) {
    match op {
        "tree" => {
            if let Some(root) = v.get("root") {
                print_node(root, 0);
            }
        }
        "node" => print_node(v, 0),
        "find" => {
            for n in v.get("nodes").and_then(Value::as_array).unwrap_or(&[]) {
                print_node(n, 0);
            }
        }
        "state" => {
            if let Value::Obj(members) = v {
                for (k, v) in members {
                    println!("{k} = {}", v.as_str().unwrap_or(""));
                }
            }
        }
        "stats" => print_stats(v),
        "screenshot" => println!("{} ({}x{}, {} bytes)", v.get("path").and_then(Value::as_str).unwrap_or(""), n(v, "width"), n(v, "height"), n(v, "bytes")),
        _ => {}
    }
}

fn n(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0) as u64
}

fn print_node(v: &Value, depth: usize) {
    let r: Vec<i64> = v.get("rect").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).map(|x| x as i64).collect()).unwrap_or_default();
    let mut line = format!("{:indent$}#{} {}", "", n(v, "id"), v.get("kind").and_then(Value::as_str).unwrap_or("?"), indent = depth * 2);
    if let [x, y, w, h] = r.as_slice() {
        line.push_str(&format!(" [{x},{y} {w}x{h}]"));
    }
    if let Some(t) = v.get("text").and_then(Value::as_str) {
        line.push_str(&format!(" {t:?}"));
    }
    for flag in ["focusable", "focus", "hover", "active", "hidden"] {
        if v.get(flag).and_then(Value::as_bool) == Some(true) {
            line.push(' ');
            line.push_str(flag);
        }
    }
    if let Some(bg) = v.get("style").and_then(|s| s.get("bg")).and_then(Value::as_str) {
        line.push_str(&format!(" bg={bg}"));
    }
    println!("{line}");
    for c in v.get("children").and_then(Value::as_array).unwrap_or(&[]) {
        print_node(c, depth + 1);
    }
}

fn print_stats(v: &Value) {
    let f = |o: &Value, k: &str| o.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    println!("frames {}  nodes {}  frame {}x{}  emitted {} B total", n(v, "frames"), n(v, "nodes"), n(v, "width"), n(v, "height"), n(v, "emitted_bytes_total"));
    if let Some(last) = v.get("last_frame").filter(|l| **l != Value::Null) {
        println!(
            "last frame: layout {:.2} ms, build {:.2} ms, submit {:.2} ms, present {:.2} ms; {} changes, {} glyphs, {} B, {} px damaged ({})",
            f(last, "layout_ms"),
            f(last, "build_ms"),
            f(last, "submit_ms"),
            f(last, "present_ms"),
            n(last, "applied"),
            n(last, "glyphs"),
            n(last, "payload_bytes"),
            n(last, "damaged_px"),
            last.get("recomposed").and_then(Value::as_str).unwrap_or("partial emission off"),
        );
    }
    if let Some(m) = v.get("memory") {
        let mb = |k: &str| f(m, k) / 1048576.0;
        println!("memory: resident {:.1} MB, footprint {:.1} MB, peak resident {:.1} MB", mb("resident_bytes"), mb("footprint_bytes"), mb("peak_rss_bytes"));
    }
}
