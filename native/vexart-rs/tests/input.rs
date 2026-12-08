//! Terminal input parsing: keys (plain, Ctrl, Alt, CSI/SS3, Kitty protocol, modifyOtherKeys),
//! SGR mouse in pixels and cells, focus reports, bracketed paste, split reads.

use vexart_rs::events::{Button, Input, Key, KeyEvent, Mods, MouseKind};
use vexart_rs::input::{MouseCoords, Parser};

fn parse(bytes: &[u8]) -> Vec<Input> {
    let mut p = Parser::default();
    let mut out = Vec::new();
    p.feed(bytes, &mut out);
    assert_eq!(p.pending(), 0, "everything consumed");
    out
}

fn key(k: Key) -> Input {
    Input::Key(KeyEvent { key: k, mods: Mods::NONE })
}

fn mods(shift: bool, alt: bool, ctrl: bool) -> Mods {
    Mods { shift, alt, ctrl, meta: false }
}

#[test]
fn test_plain_keys_and_utf8() {
    assert_eq!(parse(b"a"), vec![key(Key::Char('a'))]);
    assert_eq!(parse("é".as_bytes()), vec![key(Key::Char('é'))]);
    assert_eq!(parse("日本".as_bytes()), vec![key(Key::Char('日')), key(Key::Char('本'))]);
    assert_eq!(parse(b"\r"), vec![key(Key::Enter)]);
    assert_eq!(parse(b"\r\n"), vec![key(Key::Enter)], "CRLF is one Enter");
    assert_eq!(parse(b"\t"), vec![key(Key::Tab)]);
    assert_eq!(parse(b"\x7f"), vec![key(Key::Backspace)]);
    assert_eq!(parse(b"\x1b"), vec![key(Key::Escape)]);
    assert_eq!(parse(b" "), vec![key(Key::Char(' '))]);
}

#[test]
fn test_ctrl_and_alt() {
    assert_eq!(parse(b"\x03"), vec![Input::Key(KeyEvent { key: Key::Char('c'), mods: mods(false, false, true) })]);
    assert_eq!(parse(b"\x00"), vec![Input::Key(KeyEvent { key: Key::Char(' '), mods: mods(false, false, true) })]);
    assert_eq!(parse(b"\x1bx"), vec![Input::Key(KeyEvent { key: Key::Char('x'), mods: mods(false, true, false) })]);
    assert_eq!(parse(b"\x1b\x1b"), vec![key(Key::Escape), key(Key::Escape)]);
}

#[test]
fn test_csi_and_ss3_keys() {
    assert_eq!(parse(b"\x1b[A\x1b[B\x1b[C\x1b[D"), vec![key(Key::Up), key(Key::Down), key(Key::Right), key(Key::Left)]);
    assert_eq!(parse(b"\x1bOA\x1bOH\x1bOF"), vec![key(Key::Up), key(Key::Home), key(Key::End)]);
    assert_eq!(parse(b"\x1bOP\x1b[15~\x1b[24~"), vec![key(Key::F(1)), key(Key::F(5)), key(Key::F(12))]);
    assert_eq!(parse(b"\x1b[3~\x1b[5~\x1b[6~\x1b[1~\x1b[4~"), vec![key(Key::Delete), key(Key::PageUp), key(Key::PageDown), key(Key::Home), key(Key::End)]);
    // Modifier parameter: 1 + bitmask. 6 = shift + ctrl.
    assert_eq!(parse(b"\x1b[1;6C"), vec![Input::Key(KeyEvent { key: Key::Right, mods: mods(true, false, true) })]);
    assert_eq!(parse(b"\x1b[3;3~"), vec![Input::Key(KeyEvent { key: Key::Delete, mods: mods(false, true, false) })]);
    assert_eq!(parse(b"\x1b[Z"), vec![Input::Key(KeyEvent { key: Key::Tab, mods: mods(true, false, false) })]);
}

#[test]
fn test_kitty_keyboard_protocol_and_modify_other_keys() {
    assert_eq!(parse(b"\x1b[97u"), vec![key(Key::Char('a'))]);
    assert_eq!(parse(b"\x1b[27u"), vec![key(Key::Escape)]);
    assert_eq!(parse(b"\x1b[13u"), vec![key(Key::Enter)]);
    assert_eq!(parse(b"\x1b[9;2u"), vec![Input::Key(KeyEvent { key: Key::Tab, mods: mods(true, false, false) })]);
    assert_eq!(parse(b"\x1b[99;5u"), vec![Input::Key(KeyEvent { key: Key::Char('c'), mods: mods(false, false, true) })]);
    // With alternate keys and an event type: `code:shifted;mods:event`. A release is dropped.
    assert_eq!(parse(b"\x1b[97:65;2:1u"), vec![Input::Key(KeyEvent { key: Key::Char('a'), mods: mods(true, false, false) })]);
    assert_eq!(parse(b"\x1b[97;1:3u"), vec![]);
    // Private-use code points are functional keys, not text.
    assert_eq!(parse(b"\x1b[57376u"), vec![key(Key::F(13))]);
    assert_eq!(parse(b"\x1b[57358u"), vec![], "caps lock is not a key we model");
    assert_eq!(parse(b"\x1b[27;5;97~"), vec![Input::Key(KeyEvent { key: Key::Char('a'), mods: mods(false, false, true) })]);
    assert_eq!(parse(b"\x1b[1114112u"), vec![], "out of range is dropped");
}

#[test]
fn test_sgr_mouse_in_pixels_and_cells() {
    let ev = parse(b"\x1b[<0;101;51M");
    let Input::Mouse(m) = &ev[0] else { panic!("{ev:?}") };
    assert_eq!((m.kind, m.x, m.y), (MouseKind::Down(Button::Left), 100.0, 50.0), "pixel coordinates are 1-based");
    let ev = parse(b"\x1b[<2;5;6m");
    let Input::Mouse(m) = &ev[0] else { panic!() };
    assert_eq!(m.kind, MouseKind::Up(Button::Right));
    let ev = parse(b"\x1b[<35;10;10M\x1b[<32;10;10M");
    assert!(ev.iter().all(|e| matches!(e, Input::Mouse(m) if m.kind == MouseKind::Move)));
    let ev = parse(b"\x1b[<64;1;1M\x1b[<65;1;1M\x1b[<66;1;1M\x1b[<67;1;1M\x1b[<65;1;1;M");
    let kinds: Vec<_> = ev.iter().filter_map(|e| if let Input::Mouse(m) = e { Some(m.kind) } else { None }).collect();
    assert_eq!(
        kinds[..4],
        [
            MouseKind::Wheel { dx: 0.0, dy: -1.0 },
            MouseKind::Wheel { dx: 0.0, dy: 1.0 },
            MouseKind::Wheel { dx: -1.0, dy: 0.0 },
            MouseKind::Wheel { dx: 1.0, dy: 0.0 }
        ]
    );
    // Modifier bits: shift 4, alt 8, ctrl 16.
    let ev = parse(b"\x1b[<20;1;1M");
    let Input::Mouse(m) = &ev[0] else { panic!() };
    assert!(m.mods.shift && m.mods.ctrl && !m.mods.alt);
    assert_eq!(m.kind, MouseKind::Down(Button::Left));
    // Cell coordinates map to the cell centre in pixels.
    let mut p = Parser::new(MouseCoords::Cells { cell_w: 10.0, cell_h: 20.0 });
    let mut out = Vec::new();
    p.feed(b"\x1b[<0;3;2M", &mut out);
    let Input::Mouse(m) = &out[0] else { panic!() };
    assert_eq!((m.x, m.y), (25.0, 30.0));
}

#[test]
fn test_focus_and_paste() {
    assert_eq!(parse(b"\x1b[I\x1b[O"), vec![Input::Focus(true), Input::Focus(false)]);
    assert_eq!(parse(b"\x1b[200~hello\nworld\x1b[201~"), vec![Input::Paste("hello\nworld".into())]);
    // Keys after the end marker in the same read are still parsed.
    assert_eq!(parse(b"\x1b[200~ab\x1b[201~c"), vec![Input::Paste("ab".into()), key(Key::Char('c'))]);
    // Escape sequences inside a paste are text.
    assert_eq!(parse(b"\x1b[200~\x1b[A\x1b[201~"), vec![Input::Paste("\x1b[A".into())]);
}

#[test]
fn test_sequences_split_across_reads_are_reassembled() {
    let mut p = Parser::default();
    let mut out = Vec::new();
    for chunk in [&b"\x1b"[..], b"[", b"<0;10", b";20M", b"\x1b[200", b"~pa", b"ste\x1b[20", b"1~", "é".as_bytes().get(..1).unwrap(), "é".as_bytes().get(1..).unwrap()] {
        p.feed(chunk, &mut out);
    }
    // A lone ESC at the end of a read is Escape (as in the TypeScript parser), so the first
    // chunk emits it; the rest of the sequence then arrives as plain bytes.
    assert!(out.contains(&Input::Paste("paste".into())), "{out:?}");
    assert!(out.contains(&key(Key::Char('é'))));
    let mut p = Parser::default();
    let mut out = Vec::new();
    for chunk in [&b"\x1b[<0;10"[..], b";20M", b"\x1b[1;", b"5A"] {
        p.feed(chunk, &mut out);
    }
    assert_eq!(out.len(), 2);
    assert!(matches!(out[0], Input::Mouse(m) if m.x == 9.0 && m.y == 19.0));
    assert_eq!(out[1], Input::Key(KeyEvent { key: Key::Up, mods: mods(false, false, true) }));
}

#[test]
fn test_unknown_sequences_are_dropped_without_eating_what_follows() {
    // An OSC reply and an unknown CSI, then a key.
    assert_eq!(parse(b"\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?62;c\x1b[99;99mA"), vec![key(Key::Char('A'))]);
    assert_eq!(parse(b"\x1b_Gi=1;OK\x1b\\x"), vec![key(Key::Char('x'))]);
}
