//! Layout dump for the TypeScript comparison tool: every box and text node with its absolute rect,
//! as a JSON array in tree order (the same shape the TS driver writes).
#![allow(dead_code)]

use vexart_rs::tree::Kind;
use vexart_rs::App;

pub fn layout_json(app: &App) -> String {
    use std::fmt::Write;
    fn walk(app: &App, id: vexart_rs::NodeId, depth: usize, out: &mut String) {
        let Some(n) = app.tree().node(id) else { return };
        let r = app.tree().abs_rect(id).unwrap_or([0.0; 4]);
        if !out.is_empty() && !out.ends_with('[') {
            out.push(',');
        }
        match n.kind {
            Kind::Text => {
                let t = n.text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
                let _ = write!(out, "{{\"t\":\"{t}\",\"x\":{},\"y\":{},\"w\":{},\"h\":{}}}", r[0], r[1], r[2], r[3]);
            }
            _ => {
                let _ = write!(out, "{{\"k\":\"box\",\"x\":{},\"y\":{},\"w\":{},\"h\":{},\"d\":{depth}}}", r[0], r[1], r[2], r[3]);
            }
        }
        for c in app.tree().children(id) {
            walk(app, c, depth + 1, out);
        }
    }
    let mut out = String::from("[");
    if let Some(root) = app.tree().root() {
        walk(app, root, 0, &mut out);
    }
    out.push(']');
    out
}
