//! `vexart mcp`: the devtools operations as a Model Context Protocol server on stdio, so an agent
//! that speaks MCP can inspect and drive a running app without a shell.
//!
//! It is a thin adapter, not a second implementation: MCP is JSON-RPC 2.0 with one message per
//! line on stdio, and the four methods a tool server needs (`initialize`, `ping`, `tools/list`,
//! `tools/call`) are answered here with the JSON type the devtools protocol already uses. Every
//! tool call opens a connection to the app's socket, sends the same request `vexart inspect`
//! would, and returns the answer as text (the screenshot as an image), so the app can be restarted
//! by `vexart dev` between calls.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;
use vexart_rs::devtools::client::{discover, Client};
use vexart_rs::devtools::json::Value;

pub const USAGE: &str = "\
Usage: vexart mcp [--socket <path>]

Serve the devtools operations (tree, find, state, screenshot, key, type, click, scroll, resize,
stats, idle, quit) as an MCP server on stdin/stdout. Register it with an agent as the command
`vexart mcp`. The app is found like `vexart inspect` does: --socket, VEXART_DEVTOOLS_SOCKET, or the
only running app started with devtools (`vexart dev --devtools`).
";

const PROTOCOL: &str = "2025-06-18";

pub fn run(args: &[String]) -> i32 {
    let mut socket = std::env::var_os("VEXART_DEVTOOLS_SOCKET").map(PathBuf::from);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--socket" => match it.next() {
                Some(p) => socket = Some(PathBuf::from(p)),
                None => {
                    eprintln!("vexart mcp: --socket needs a path");
                    return 2;
                }
            },
            other => {
                eprintln!("vexart mcp: unknown option {other}\n\n{USAGE}");
                return 2;
            }
        }
    }
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle(&line, socket.as_deref()) {
            if writeln!(out, "{}", reply.to_json()).and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    0
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    Value::object().with("jsonrpc", "2.0").with("id", id).with("error", Value::object().with("code", code).with("message", message))
}

fn rpc_result(id: Value, result: Value) -> Value {
    Value::object().with("jsonrpc", "2.0").with("id", id).with("result", result)
}

/// Answer one JSON-RPC message; notifications (no `id`) get no answer.
fn handle(line: &str, socket: Option<&std::path::Path>) -> Option<Value> {
    let req = match Value::parse(line) {
        Ok(v) => v,
        Err(e) => return Some(rpc_error(Value::Null, -32700, &format!("parse error: {e}"))),
    };
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => rpc_result(
            id,
            Value::object()
                .with("protocolVersion", PROTOCOL)
                .with("capabilities", Value::object().with("tools", Value::object()))
                .with("serverInfo", Value::object().with("name", "vexart").with("version", env!("CARGO_PKG_VERSION")))
                .with("instructions", "Inspect and drive a running Vexart app: read its element tree, click, type, take screenshots."),
        ),
        "ping" => rpc_result(id, Value::object()),
        "tools/list" => rpc_result(id, Value::object().with("tools", tools())),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(Value::object);
            rpc_result(id, call(name, &args, socket))
        }
        other => rpc_error(id, -32601, &format!("method not found: {other}")),
    })
}

fn schema(props: &[(&str, &str, &str)], required: &[&str]) -> Value {
    let properties = props.iter().fold(Value::object(), |o, (k, ty, desc)| o.with(k, Value::object().with("type", *ty).with("description", *desc)));
    Value::object().with("type", "object").with("properties", properties).with("required", required.iter().map(|r| Value::from(*r)).collect::<Vec<_>>())
}

fn tool(name: &str, description: &str, props: &[(&str, &str, &str)], required: &[&str]) -> Value {
    // Every tool may name the app's socket when several run.
    let mut all = props.to_vec();
    all.push(("socket", "string", "socket of the app (only needed when several apps are running)"));
    Value::object().with("name", name).with("description", description).with("inputSchema", schema(&all, required))
}

fn tools() -> Value {
    Value::Arr(vec![
        tool("vexart_tree", "The element tree of the app: node ids, kind, pixel rectangles, text, focus/hover flags.", &[("depth", "number", "levels of children (default: all)"), ("node", "number", "start at this node id")], &[]),
        tool("vexart_find", "Find nodes by exact text, part of the text, or kind; each result has its centre pixel.", &[("text", "string", "exact text"), ("contains", "string", "part of the text"), ("kind", "string", "box, text or image")], &[]),
        tool("vexart_state", "Values the app opted in to expose (devtools::expose).", &[("name", "string", "one value; default all")], &[]),
        tool("vexart_screenshot", "A PNG of the current frame.", &[], &[]),
        tool("vexart_key", "Press a key: enter, escape, tab, f5, a, ctrl+c, shift+tab.", &[("key", "string", "key spec")], &["key"]),
        tool("vexart_type", "Type text into the focused node.", &[("text", "string", "the characters")], &["text"]),
        tool("vexart_click", "Click the centre of a node (by text or id) or a pixel position.", &[("text", "string", "exact text of the node"), ("contains", "string", "part of the text"), ("node", "number", "node id"), ("x", "number", "pixel x"), ("y", "number", "pixel y"), ("button", "string", "left, middle or right")], &[]),
        tool("vexart_scroll", "Wheel ticks at a pixel position (positive dy scrolls down).", &[("x", "number", "pixel x"), ("y", "number", "pixel y"), ("dy", "number", "vertical ticks"), ("dx", "number", "horizontal ticks")], &["x", "y", "dy"]),
        tool("vexart_resize", "Resize the frame in pixels.", &[("width", "number", "pixels"), ("height", "number", "pixels")], &["width", "height"]),
        tool("vexart_stats", "Frame times, damage, emitted bytes, memory and node count.", &[], &[]),
        tool("vexart_idle", "Wait until the app has nothing left to do.", &[("timeout_ms", "number", "give up after")], &[]),
        tool("vexart_quit", "Ask the app to exit.", &[], &[]),
    ])
}

fn text_content(text: &str, error: bool) -> Value {
    Value::object().with("content", vec![Value::object().with("type", "text").with("text", text)]).with("isError", error)
}

fn call(name: &str, args: &Value, default_socket: Option<&std::path::Path>) -> Value {
    match run_tool(name, args, default_socket) {
        Ok(v) => v,
        Err(e) => text_content(&e, true),
    }
}

fn pass(args: &Value, keys: &[&str]) -> Value {
    keys.iter().fold(Value::object(), |o, k| match args.get(k) {
        Some(v) => o.with(k, v.clone()),
        None => o,
    })
}

fn run_tool(name: &str, args: &Value, default_socket: Option<&std::path::Path>) -> Result<Value, String> {
    let socket = match args.get("socket").and_then(Value::as_str).map(PathBuf::from).or_else(|| default_socket.map(PathBuf::from)) {
        Some(s) => s,
        None => {
            let mut found = discover();
            match found.len() {
                0 => return Err("no app with devtools is running (start one with `vexart dev --devtools`)".to_owned()),
                1 => found.remove(0),
                _ => return Err(format!("several apps are running; pass `socket` (one of: {})", found.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))),
            }
        }
    };
    let mut client = Client::connect(&socket, Duration::from_secs(30)).map_err(|e| format!("cannot connect to {}: {e}", socket.display()))?;
    let answer = |v: Value| Ok(text_content(&v.to_json(), false));
    match name {
        "vexart_tree" => answer(client.request("tree", pass(args, &["depth", "node"]))?),
        "vexart_find" => answer(client.request("find", pass(args, &["text", "contains", "kind"]))?),
        "vexart_state" => answer(client.request("state", pass(args, &["name"]))?),
        "vexart_stats" => answer(client.request("stats", Value::object())?),
        "vexart_resize" => answer(client.request("resize", pass(args, &["width", "height"]))?),
        "vexart_idle" => answer(client.request("idle", pass(args, &["timeout_ms"]))?),
        "vexart_quit" => answer(client.request("quit", Value::object())?),
        "vexart_screenshot" => {
            let path = vexart_rs::devtools::default_dir().join(format!("mcp-{}.png", std::process::id()));
            let path_text = path.display().to_string();
            let info = client.request("screenshot", Value::object().with("path", path_text.as_str()));
            let bytes = std::fs::read(&path);
            let _ = std::fs::remove_file(&path);
            let info = info?;
            let bytes = bytes.map_err(|e| format!("cannot read the screenshot: {e}"))?;
            Ok(Value::object()
                .with("content", vec![
                    Value::object().with("type", "image").with("data", base64(&bytes)).with("mimeType", "image/png"),
                    Value::object().with("type", "text").with("text", info.to_json()),
                ])
                .with("isError", false))
        }
        "vexart_key" | "vexart_type" | "vexart_click" | "vexart_scroll" => {
            let (op, req) = match name {
                "vexart_key" => ("key", pass(args, &["key"])),
                "vexart_type" => ("type", pass(args, &["text"])),
                "vexart_scroll" => ("mouse", pass(args, &["x", "y", "dy", "dx"]).with("kind", "wheel")),
                _ => ("mouse", click_request(&mut client, args)?),
            };
            let result = client.request(op, req)?;
            client.request("idle", Value::object())?;
            answer(result)
        }
        other => Err(format!("unknown tool {other:?}")),
    }
}

/// A `mouse` click request: at the given pixel, or at the centre of the node found by text or id.
fn click_request(client: &mut Client, args: &Value) -> Result<Value, String> {
    let centre = |rect: Option<&Value>| -> Result<(f64, f64), String> {
        let r: Vec<f64> = rect.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        match r.as_slice() {
            [x, y, w, h] => Ok((x + w / 2.0, y + h / 2.0)),
            _ => Err("the node has no rectangle".to_owned()),
        }
    };
    let (x, y) = if let (Some(x), Some(y)) = (args.get("x").and_then(Value::as_f64), args.get("y").and_then(Value::as_f64)) {
        (x, y)
    } else if let Some(node) = args.get("node") {
        centre(client.request("node", Value::object().with("node", node.clone()))?.get("rect"))?
    } else {
        let found = client.request("find", pass(args, &["text", "contains"]).with("limit", 1u32))?;
        let first = found.get("nodes").and_then(Value::as_array).and_then(|n| n.first()).ok_or("no node matches")?;
        centre(first.get("rect"))?
    };
    Ok(pass(args, &["button"]).with("kind", "click").with("x", x).with("y", y))
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    #[test]
    fn the_handshake_lists_tools_and_ignores_notifications() {
        let init = handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, None).unwrap();
        assert_eq!(init.get("id").and_then(Value::as_f64), Some(1.0));
        assert!(init.to_json().contains("\"tools\""));
        assert!(handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, None).is_none());
        let list = handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, None).unwrap().to_json();
        assert!(list.contains("vexart_click") && list.contains("inputSchema"));
        assert!(handle(r#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#, None).unwrap().to_json().contains("-32601"));
        assert!(handle("garbage", None).unwrap().to_json().contains("-32700"));
    }
}
