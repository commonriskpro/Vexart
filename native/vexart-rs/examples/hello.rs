//! The smallest app: one text node (builds without the `styled` feature; used to track binary size).

use vexart_rs::style::*;
use vexart_rs::term::TermOptions;
use vexart_rs::{boxed, runtime, text, App, AppConfig};

fn main() {
    let mut app = App::new(AppConfig::default(), || boxed().padding(16.0).bg(rgba(0x0a0a0aff)).child(text("hello, vexart-rs").size(18.0).color(rgba(0xffffffff)))).expect("app");
    runtime::run(&mut app, TermOptions::interactive()).expect("run");
}
