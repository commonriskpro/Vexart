//! The operations of the devtools protocol (see the module docs of [`crate::devtools`]).

use super::json::Value;
use super::{exposed, Devtools, Wait, PROTOCOL};
use crate::app::App;
use crate::events::{Button, Input, Key, KeyEvent, Mods, MouseEvent, MouseKind};
use crate::tree::{Kind, NodeId, FLAG_ACTIVE, FLAG_FOCUS, FLAG_HOVER};
use std::time::Duration;
use vexart_core::Color;

/// What an operation produced: an answer now, or an answer once a condition holds.
pub(super) enum Outcome {
    Now(Value),
    Wait(Wait, Option<Duration>),
}

pub(super) fn run(server: &mut Devtools, app: &mut App, req: &Value) -> Result<Outcome, String> {
    // The operations read the app's context (opted-in state) and drive its entry points.
    let _guard = app.enter();
    let op = req.get("op").and_then(Value::as_str).ok_or("missing `op`")?;
    let now = |v: Value| Ok(Outcome::Now(v));
    match op {
        "hello" => now(hello(server, app)),
        "tree" => {
            app.update();
            let root = match req.get("node") {
                Some(_) => node_arg(app, req)?,
                None => app.tree().root().ok_or("the app has no tree")?,
            };
            let depth = req.get("depth").and_then(Value::as_f64).map_or(usize::MAX, |d| d.max(0.0) as usize);
            let mut out = Value::object().with("root", node_json(app, root, depth));
            out = out.with("focused", app.focused().map(|n| n.to_raw())).with("hovered", app.hovered().map(|n| n.to_raw()));
            now(out)
        }
        "node" => {
            app.update();
            let id = node_arg(app, req)?;
            let depth = req.get("depth").and_then(Value::as_f64).map_or(0, |d| d.max(0.0) as usize);
            now(node_json(app, id, depth))
        }
        "find" => {
            app.update();
            now(find(app, req))
        }
        "state" => {
            let all = exposed();
            match req.get("name").and_then(Value::as_str) {
                Some(name) => {
                    let (_, v) = all.into_iter().find(|(n, _)| n == name).ok_or_else(|| format!("no exposed state named {name:?}"))?;
                    now(Value::object().with(name, v))
                }
                None => now(all.into_iter().fold(Value::object(), |o, (n, v)| o.with(&n, v))),
            }
        }
        "screenshot" => now(screenshot(server, app, req)?),
        "key" => {
            let spec = req.get("key").and_then(Value::as_str).ok_or("missing `key`")?;
            let key = parse_key(spec).ok_or_else(|| format!("unknown key {spec:?}"))?;
            app.dispatch_input(Input::Key(key));
            now(Value::object())
        }
        "type" => {
            let text = req.get("text").and_then(Value::as_str).ok_or("missing `text`")?;
            for c in text.chars() {
                let key = if c == '\n' { Key::Enter } else { Key::Char(c) };
                app.dispatch_input(Input::Key(KeyEvent { key, mods: Mods::NONE }));
            }
            now(Value::object().with("typed", text.chars().count()))
        }
        "mouse" => {
            mouse(app, req)?;
            now(Value::object())
        }
        "resize" => {
            let dim = |k: &str| req.get(k).and_then(Value::as_f64).filter(|v| *v >= 1.0 && *v <= 16384.0).map(|v| v as u32).ok_or(format!("`{k}` must be 1..16384"));
            app.resize(dim("width")?, dim("height")?).map_err(|e| format!("resize failed: {e:?}"))?;
            now(Value::object())
        }
        "frame" | "idle" => {
            let timeout = req.get("timeout_ms").and_then(Value::as_f64).map(|ms| Duration::from_millis(ms.max(0.0) as u64));
            Ok(Outcome::Wait(if op == "frame" { Wait::Frame } else { Wait::Idle }, timeout))
        }
        "stats" => now(stats(server, app)),
        "quit" => {
            app.request_quit();
            now(Value::object())
        }
        other => Err(format!("unknown op {other:?}")),
    }
}

fn hello(server: &Devtools, app: &App) -> Value {
    let (w, h) = app.size();
    Value::object()
        .with("protocol", PROTOCOL)
        .with("pid", u64::from(std::process::id()))
        .with("width", w)
        .with("height", h)
        .with("socket", server.path().display().to_string())
}

fn node_arg(app: &App, req: &Value) -> Result<NodeId, String> {
    let raw = req.get("node").and_then(Value::as_f64).filter(|v| *v >= 0.0).ok_or("missing `node`")?;
    let id = NodeId::from_raw(raw as u64);
    app.tree().node(id).map(|_| id).ok_or_else(|| format!("no node {}", raw as u64))
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
}

fn kind_name(k: &Kind) -> &'static str {
    match k {
        Kind::Box => "box",
        Kind::Text => "text",
        Kind::Image => "image",
    }
}

fn rect(r: [f32; 4]) -> Value {
    Value::Arr(r.iter().map(|v| Value::from(v.round())).collect())
}

/// One node as JSON. `depth` is how many levels of children to include (0: none).
fn node_json(app: &App, id: NodeId, depth: usize) -> Value {
    let Some(n) = app.tree().node(id) else { return Value::Null };
    let tree = app.tree();
    let mut o = Value::object().with("id", id.to_raw()).with("kind", kind_name(&n.kind));
    if let Some(r) = tree.abs_rect(id) {
        o = o.with("rect", rect(r));
    }
    if !n.text.is_empty() {
        o = o.with("text", n.text.as_str());
    }
    if n.focusable() {
        o = o.with("focusable", true);
    }
    for (bit, name) in [(FLAG_FOCUS, "focus"), (FLAG_HOVER, "hover"), (FLAG_ACTIVE, "active")] {
        if n.flags & bit != 0 {
            o = o.with(name, true);
        }
    }
    if n.style.hidden {
        o = o.with("hidden", true);
    }
    if n.style.abs.is_some() {
        o = o.with("abs", true);
    }
    let mut style = Value::object();
    match n.kind {
        Kind::Text => {
            style = style.with("color", hex(n.tstyle.color)).with("size", n.tstyle.size).with("weight", u32::from(n.tstyle.weight));
        }
        _ => {
            if n.style.bg.a > 0 {
                style = style.with("bg", hex(n.style.bg));
            }
            style = style.with("dir", format!("{:?}", n.style.dir).to_lowercase());
            if n.style.gap != 0.0 {
                style = style.with("gap", n.style.gap);
            }
            if n.style.padding != [0.0; 4] {
                style = style.with("padding", n.style.padding.to_vec());
            }
            style = style.with("width", format!("{:?}", n.style.width)).with("height", format!("{:?}", n.style.height));
            if n.style.z != 0 {
                style = style.with("z", i64::from(n.style.z));
            }
        }
    }
    o = o.with("style", style);
    let count = tree.children(id).count();
    if depth > 0 {
        o = o.with("children", Value::Arr(tree.children(id).map(|c| node_json(app, c, depth - 1)).collect()));
    } else if count > 0 {
        o = o.with("child_count", count);
    }
    o
}

fn find(app: &App, req: &Value) -> Value {
    let exact = req.get("text").and_then(Value::as_str);
    let contains = req.get("contains").and_then(Value::as_str);
    let kind = req.get("kind").and_then(Value::as_str);
    let focusable = req.get("focusable").and_then(Value::as_bool);
    let limit = req.get("limit").and_then(Value::as_f64).map_or(usize::MAX, |l| l.max(1.0) as usize);
    let mut found = Vec::new();
    let mut stack: Vec<NodeId> = app.tree().root().into_iter().collect();
    // Depth first in tree order: pop the last child first, so push children reversed.
    while let Some(id) = stack.pop() {
        let Some(n) = app.tree().node(id) else { continue };
        let hit = exact.is_none_or(|t| n.text == t)
            && contains.is_none_or(|t| n.text.contains(t))
            && kind.is_none_or(|k| kind_name(&n.kind) == k)
            && focusable.is_none_or(|f| n.focusable() == f)
            && (exact.is_some() || contains.is_some() || kind.is_some() || focusable.is_some());
        if hit {
            let mut v = node_json(app, id, 0);
            if let Some([x, y, w, h]) = app.tree().abs_rect(id) {
                v = v.with("center", vec![(x + w / 2.0).round(), (y + h / 2.0).round()]);
            }
            found.push(v);
            if found.len() >= limit {
                break;
            }
        }
        let children: Vec<NodeId> = app.tree().children(id).collect();
        stack.extend(children.into_iter().rev());
    }
    Value::object().with("count", found.len()).with("nodes", found)
}

fn stats(server: &Devtools, app: &mut App) -> Value {
    let (rss, footprint) = crate::sys::memory();
    let ms = |ns: u64| Value::from(ns as f64 / 1e6);
    let mut last = Value::Null;
    if let Some(t) = server.stats.last {
        last = Value::object()
            .with("layout_ms", ms(t.layout_ns))
            .with("build_ms", ms(t.build_ns))
            .with("submit_ms", ms(t.submit_ns))
            .with("present_ms", ms(t.present_ns))
            .with("applied", t.applied)
            .with("glyphs", t.glyphs)
            .with("payload_bytes", t.payload_bytes)
            .with("damaged_px", t.damaged_px)
            .with("recomposed", t.recomposed.map(|r| format!("{r:?}")));
    }
    let nodes = {
        let tree = app.tree();
        let mut count = 0usize;
        let mut stack: Vec<NodeId> = tree.root().into_iter().collect();
        while let Some(id) = stack.pop() {
            count += 1;
            stack.extend(tree.children(id));
        }
        count
    };
    let (w, h) = app.size();
    Value::object()
        .with("frames", server.stats.frames)
        .with("emitted_bytes_total", server.stats.payload_total)
        .with("last_frame", last)
        .with("nodes", nodes)
        .with("width", w)
        .with("height", h)
        .with("uptime_ms", server.started.elapsed().as_millis() as u64)
        .with("memory", Value::object().with("resident_bytes", rss).with("footprint_bytes", footprint).with("peak_rss_bytes", crate::sys::peak_rss()))
}

fn screenshot(server: &mut Devtools, app: &mut App, req: &Value) -> Result<Value, String> {
    let path = req.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).ok_or("missing `path`")?;
    // The screenshot shows what the terminal is shown: run the pending frame first, and count it.
    let frame = app.frame().map_err(|e| format!("frame failed: {e:?}"))?;
    server.record(frame);
    let (w, h) = app.size();
    let pixels = app.presented_rgba().map_err(|e| format!("readback failed: {e:?}"))?;
    image::save_buffer(path, &pixels, w, h, image::ColorType::Rgba8).map_err(|e| format!("cannot write {path}: {e}"))?;
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(Value::object().with("path", path).with("width", w).with("height", h).with("bytes", bytes))
}

fn mods(spec: Option<&str>) -> Mods {
    let mut m = Mods::NONE;
    for part in spec.unwrap_or("").split('+').map(str::trim) {
        match part {
            "ctrl" => m.ctrl = true,
            "alt" | "opt" | "option" => m.alt = true,
            "shift" => m.shift = true,
            "meta" | "cmd" | "super" => m.meta = true,
            _ => {}
        }
    }
    m
}

/// A key spec such as `enter`, `f5`, `a`, `ctrl+c`, `shift+tab`.
pub(super) fn parse_key(spec: &str) -> Option<KeyEvent> {
    // The key is what follows the last `+`, except for the `+` key itself.
    let (prefix, name) = if spec == "+" {
        ("", "+")
    } else if let Some(p) = spec.strip_suffix("++") {
        (p, "+")
    } else if let Some(at) = spec.rfind('+') {
        (&spec[..at], &spec[at + 1..])
    } else {
        ("", spec)
    };
    let m = mods(Some(prefix));
    let lower = name.to_lowercase();
    let key = match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "escape" | "esc" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" => Key::Insert,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "space" => Key::Char(' '),
        f if f.len() > 1 && f.starts_with('f') && f[1..].chars().all(|c| c.is_ascii_digit()) => Key::F(f[1..].parse().ok().filter(|n| (1..=24).contains(n))?),
        _ => {
            let mut chars = name.chars();
            let c = chars.next().filter(|_| chars.next().is_none())?;
            Key::Char(if m.shift { c.to_uppercase().next().unwrap_or(c) } else { c })
        }
    };
    Some(KeyEvent { key, mods: m })
}

fn mouse(app: &mut App, req: &Value) -> Result<(), String> {
    let num = |k: &str| req.get(k).and_then(Value::as_f64).map(|v| v as f32);
    let kind = req.get("kind").and_then(Value::as_str).ok_or("missing `kind`")?;
    let (x, y) = (num("x").ok_or("missing `x`")?, num("y").ok_or("missing `y`")?);
    let button = match req.get("button").and_then(Value::as_str).unwrap_or("left") {
        "left" => Button::Left,
        "middle" => Button::Middle,
        "right" => Button::Right,
        other => return Err(format!("unknown button {other:?}")),
    };
    let m = mods(req.get("mods").and_then(Value::as_str));
    let kinds: Vec<MouseKind> = match kind {
        "move" => vec![MouseKind::Move],
        "down" => vec![MouseKind::Down(button)],
        "up" => vec![MouseKind::Up(button)],
        // A click is a move to the point first (hover is what a real pointer does), then press and release.
        "click" => vec![MouseKind::Move, MouseKind::Down(button), MouseKind::Up(button)],
        "wheel" => vec![MouseKind::Wheel { dx: num("dx").unwrap_or(0.0), dy: num("dy").unwrap_or(0.0) }],
        other => return Err(format!("unknown mouse kind {other:?}")),
    };
    for kind in kinds {
        app.dispatch_input(Input::Mouse(MouseEvent { kind, x, y, mods: m }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_specs() {
        let k = |s| parse_key(s).map(|e| (e.key, e.mods.ctrl, e.mods.shift));
        assert_eq!(k("enter"), Some((Key::Enter, false, false)));
        assert_eq!(k("ctrl+c"), Some((Key::Char('c'), true, false)));
        assert_eq!(k("shift+tab"), Some((Key::Tab, false, true)));
        assert_eq!(k("F5"), Some((Key::F(5), false, false)));
        assert_eq!(k("+"), Some((Key::Char('+'), false, false)));
        assert_eq!(k("ctrl++"), Some((Key::Char('+'), true, false)));
        assert_eq!(k("x"), Some((Key::Char('x'), false, false)));
        assert_eq!(k("shift+a"), Some((Key::Char('A'), false, true)));
        assert_eq!(k("nope"), None);
        assert_eq!(k("f99"), None);
    }
}
