//! The README hello world compiles (it is `include`d here) and clicking its button counts.

mod common;
#[path = "../examples/counter.rs"]
mod counter;

use common::*;

#[test]
fn test_readme_counter_counts_clicks() {
    let mut a = app(400, 300, counter::view);
    a.update();
    let find = |a: &vexart_rs::App| {
        let mut texts = Vec::new();
        let mut stack = vec![a.frame_root()];
        while let Some(id) = stack.pop() {
            let n = a.tree().node(id).unwrap();
            if !n.text.is_empty() {
                texts.push((n.text.clone(), a.tree().abs_rect(id).unwrap()));
            }
            stack.extend(a.tree().children(id));
        }
        texts
    };
    assert!(find(&a).iter().any(|t| t.0 == "clicked 0 times"));
    let (_, r) = find(&a).into_iter().find(|t| t.0 == "Click me").unwrap();
    click(&mut a, (r[0] + r[2] / 2.0) as u32, (r[1] + r[3] / 2.0) as u32);
    a.update();
    assert!(find(&a).iter().any(|t| t.0 == "clicked 1 times"));
}
