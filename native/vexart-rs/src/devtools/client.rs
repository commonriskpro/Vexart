//! The client side of the devtools protocol: connect to an app's socket, send a request, read its
//! answer. Used by `vexart inspect`; any program can do the same with a Unix socket and JSON.

use super::json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A connection to one app.
pub struct Client {
    reader: BufReader<UnixStream>,
    next: u64,
}

impl Client {
    /// Connect to the socket at `path`. `timeout` bounds every read (a `frame` or `idle` request
    /// is answered within its own timeout, so pass something longer).
    pub fn connect(path: &Path, timeout: Duration) -> std::io::Result<Client> {
        let stream = UnixStream::connect(path)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        Ok(Client { reader: BufReader::new(stream), next: 1 })
    }

    /// Send `{"op": op, ...args}` and return the `result` of its answer, or the app's error message.
    pub fn request(&mut self, op: &str, args: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let mut req = Value::object().with("id", id).with("op", op);
        if let Value::Obj(members) = args {
            for (k, v) in members {
                req = req.with(&k, v);
            }
        }
        let mut line = req.to_json();
        line.push('\n');
        self.reader.get_mut().write_all(line.as_bytes()).map_err(|e| format!("cannot send: {e}"))?;
        loop {
            let mut answer = String::new();
            let n = self.reader.read_line(&mut answer).map_err(|e| format!("no answer: {e}"))?;
            if n == 0 {
                return Err("the app closed the connection".to_owned());
            }
            let v = Value::parse(answer.trim())?;
            if v.get("id").and_then(Value::as_f64) != Some(id as f64) {
                continue;
            }
            if v.get("ok").and_then(Value::as_bool) == Some(true) {
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
            return Err(v.get("error").and_then(Value::as_str).unwrap_or("request failed").to_owned());
        }
    }
}

/// The default sockets of running apps: every `*.sock` in the default directory that accepts a
/// connection. Sockets nobody listens on (an app that was killed) are removed.
pub fn discover() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(super::default_dir()) else { return Vec::new() };
    let mut live: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sock"))
        .filter(|p| match UnixStream::connect(p) {
            Ok(_) => true,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::ConnectionRefused {
                    let _ = std::fs::remove_file(p);
                }
                false
            }
        })
        .collect();
    live.sort();
    live
}
