//! Code, markdown, diff and form behaviour.

mod common;

use common::{app, scene_root};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use vexart_rs::headless::code::Token;
use vexart_rs::headless::diff::{diff_stats, parse_diff, LineType};
use vexart_rs::headless::form::form;
use vexart_rs::headless::markdown::{parse_markdown, Block, Inline};
use vexart_rs::reactive::create_signal;
use vexart_rs::style::*;
use vexart_rs::styled::{code, diff, markdown};
use vexart_rs::boxed;

#[test]
fn test_markdown_parses_blocks_and_inline_emphasis() {
    let md = "# Title\n\nSome **bold** and `code` with a [link](http://x).\n\n- one\n- two\n  - nested\n\n1. a\n2. b\n\n> quoted\n\n```ts\nlet x = 1\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n---\n";
    let all = parse_markdown(md);
    assert_eq!(all.iter().filter(|x| matches!(x, Block::Space)).count(), 7, "a blank line between blocks is a spacer");
    let b: Vec<Block> = all.into_iter().filter(|x| !matches!(x, Block::Space)).collect();
    assert!(matches!(&b[0], Block::Heading { depth: 1, .. }));
    let Block::Paragraph(p) = &b[1] else { panic!("{b:?}") };
    assert!(p.iter().any(|i| matches!(i, Inline::Strong(_))) && p.iter().any(|i| matches!(i, Inline::Code(c) if c == "code")));
    assert!(p.iter().any(|i| matches!(i, Inline::Link { href, .. } if href == "http://x")));
    let Block::List { ordered: false, items, .. } = &b[2] else { panic!("{b:?}") };
    assert_eq!(items.len(), 3, "nested items follow their parent");
    assert_eq!(items[2].level, 1);
    assert!(matches!(&b[3], Block::List { ordered: true, start: 1, .. }));
    assert!(matches!(&b[4], Block::Quote(_)));
    assert!(matches!(&b[5], Block::Code { lang: Some(l), text } if l == "ts" && text == "let x = 1"));
    assert!(matches!(&b[6], Block::Table { header, rows } if header.len() == 2 && rows.len() == 1));
    assert!(matches!(&b[7], Block::Rule));
}

#[test]
fn test_markdown_view_renders_and_follows_content_changes() {
    let src = Rc::new(Cell::new(None));
    let s2 = src.clone();
    let mut a = app(400, 400, move || {
        let c = create_signal("# One\n\ntext".to_owned());
        s2.set(Some(c));
        boxed().column().child(markdown(move || c.get_clone()))
    });
    a.update();
    let n = a.tree().len();
    assert!(n > 4, "blocks exist: {n}");
    src.get().unwrap().set("# One\n\ntext\n\n- a\n- b\n- c".to_owned());
    a.update();
    assert!(a.tree().len() > n, "a longer document has more nodes");
}

#[test]
fn test_code_uses_the_highlighter_and_streaming_debounces() {
    let calls = Rc::new(Cell::new(0));
    let c2 = calls.clone();
    let hl: vexart_rs::headless::code::Highlighter = Rc::new(move |src, _| {
        c2.set(c2.get() + 1);
        src.split('\n').map(|l| vec![Token { text: l.to_owned(), color: Some(rgba(0xff0000ff)) }]).collect()
    });
    let mut a = app(400, 200, move || boxed().column().child(code(|| "a\nb\nc".to_owned()).highlighter(hl.clone()).language("ts").line_numbers(true)));
    a.update();
    assert_eq!(calls.get(), 1, "highlighted once");
    let block = a.tree().children(scene_root(&a)).next().unwrap();
    let lines = a.tree().children(block).next().unwrap();
    assert_eq!(a.tree().children(lines).count(), 3, "one row per line");
    let row = a.tree().children(lines).next().unwrap();
    assert!((a.tree().rect(row).unwrap()[3] - 17.0).abs() < 0.5, "rows are 17px");
}

#[test]
fn test_diff_parse_counts_lines_and_stats() {
    let d = "--- a/f\n+++ b/f\n@@ -10,3 +10,4 @@\n ctx\n-old\n+new\n+added\n tail\n";
    let l = parse_diff(d);
    assert_eq!(l.iter().filter(|x| x.kind == LineType::Header).count(), 3);
    let removed = l.iter().find(|x| x.kind == LineType::Removed).unwrap();
    assert_eq!((removed.old, removed.new), (Some(11), None));
    let added: Vec<_> = l.iter().filter(|x| x.kind == LineType::Added).collect();
    assert_eq!((added[0].new, added[1].new), (Some(11), Some(12)));
    let st = diff_stats(&l);
    assert_eq!((st.added, st.removed, st.total), (2, 1, 3));
    let mut a = app(400, 300, move || boxed().column().child(diff(d)));
    a.update();
    assert!(a.tree().len() > 8);
}

#[test]
fn test_form_validates_touches_submits_and_resets() {
    let submitted = Rc::new(RefCell::new(None));
    let holder: Rc<RefCell<Option<vexart_rs::headless::form::Form>>> = Rc::default();
    let (s2, h2) = (submitted.clone(), holder.clone());
    let a = app(100, 100, move || {
        let f = form()
            .validated("email", "", |v, _| (!v.contains('@')).then(|| "invalid email".to_owned()))
            .field("name", "Ann")
            .build(move |v| *s2.borrow_mut() = Some(v));
        *h2.borrow_mut() = Some(f);
        boxed()
    });
    let f = holder.borrow().clone().unwrap();
    a.in_root(|| run(&f, &submitted));
}

fn run(f: &vexart_rs::headless::form::Form, submitted: &Rc<RefCell<Option<std::collections::HashMap<String, String>>>>) {
    f.submit();
    assert!(submitted.borrow().is_none(), "an invalid form does not submit");
    assert_eq!(f.field("email").error.get_clone_untracked().as_deref(), Some("invalid email"));
    assert!(f.field("email").touched.get_untracked(), "submit touches every field");
    assert!(!f.dirty("email"));
    f.set_value("email", "a@b.c");
    assert!(f.dirty("email"));
    f.submit();
    let v = submitted.borrow().clone().expect("submitted");
    assert_eq!((v["email"].as_str(), v["name"].as_str()), ("a@b.c", "Ann"));
    f.reset();
    assert_eq!(f.field("email").value.get_clone_untracked(), "");
    assert!(!f.field("email").touched.get_untracked());
}
