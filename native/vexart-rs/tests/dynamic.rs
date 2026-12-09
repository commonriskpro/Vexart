//! `show` / `each`: structure follows signals, and everything a removed child owned (arena
//! slots, layout nodes, reactive scopes) is released.

mod common;

use common::*;
use std::cell::Cell;
use std::rc::Rc;
use vexart_rs::reactive::{self, create_effect, create_signal, on_cleanup, Signal};
use vexart_rs::{boxed, each, px, rgba, show, text, App, El, NodeId};

/// Counts live items: +1 when built, -1 when its scope is disposed.
#[derive(Clone, Default)]
struct Live(Rc<Cell<i64>>);

impl Live {
    fn item(&self, label: String, local: Signal<String>) -> El {
        self.0.set(self.0.get() + 1);
        let c = self.0.clone();
        on_cleanup(move || c.set(c.get() - 1));
        // An effect of the item's own (a reactive prop), and a nested signal read.
        let seen = create_signal(0);
        create_effect(move || {
            let _ = local.get_clone();
            seen.set(seen.get_untracked() + 1);
        });
        boxed().height(20.0).bg(rgba(0x333333ff)).child(text(move || format!("{label}:{}", local.get_clone())))
    }

    fn count(&self) -> i64 {
        self.0.get()
    }
}

struct Harness {
    app: App,
    list: Signal<Vec<u32>>,
    live: Live,
}

fn harness(initial: Vec<u32>) -> Harness {
    let live = Live::default();
    let mut list = None;
    let l2 = live.clone();
    let mut app = app(300, 400, || {
        let sig = create_signal(initial);
        list = Some(sig);
        let shared = create_signal("v".to_string());
        boxed().column().width(px(300.0)).height(px(400.0)).child(
            each(move || sig.get_clone(), |k| *k, move |k| l2.item(format!("item{k}"), shared)).column().gap(2.0),
        )
    });
    app.build_only();
    Harness { app, list: list.unwrap(), live }
}

impl Harness {
    fn set(&mut self, v: Vec<u32>) {
        let list = self.list;
        self.app.in_root(|| list.set(v));
        self.app.build_only();
    }

    fn container(&self) -> NodeId {
        self.app.tree().children(scene_root(&self.app)).next().unwrap()
    }

    fn items(&self) -> Vec<NodeId> {
        self.app.tree().children(self.container()).collect()
    }

    fn labels(&self) -> Vec<String> {
        self.items()
            .iter()
            .map(|&i| {
                let t = self.app.tree().children(i).next().unwrap();
                self.app.tree().node(t).unwrap().text.clone()
            })
            .collect()
    }
}

#[test]
fn test_each_builds_one_child_per_key_in_order() {
    let h = harness(vec![3, 1, 2]);
    assert_eq!(h.labels(), vec!["item3:v", "item1:v", "item2:v"]);
    assert_eq!(h.live.count(), 3);
    // Layout follows: 3 rows of 20 with a 2px gap.
    let ys: Vec<f32> = h.items().iter().map(|&i| h.app.tree().rect(i).unwrap()[1]).collect();
    assert_eq!(ys, vec![0.0, 22.0, 44.0]);
}

#[test]
fn test_each_keeps_children_of_surviving_keys_and_moves_them() {
    let mut h = harness(vec![1, 2, 3, 4]);
    let before = h.items();
    h.set(vec![4, 2, 5, 1]);
    assert_eq!(h.labels(), vec!["item4:v", "item2:v", "item5:v", "item1:v"]);
    let after = h.items();
    assert_eq!(after[0], before[3], "key 4 is the same node, moved");
    assert_eq!(after[1], before[1]);
    assert_eq!(after[3], before[0]);
    assert_ne!(after[2], before[2], "key 5 is new");
    assert_eq!(h.live.count(), 4, "key 3 was destroyed, key 5 built");
    // Layout was updated for the new order.
    assert_eq!(h.app.tree().rect(after[0]).unwrap()[1], 0.0);
    assert_eq!(h.app.tree().rect(after[3]).unwrap()[1], 66.0);
}

#[test]
fn test_each_appends_and_removes_without_rebuilding_neighbours() {
    let mut h = harness(vec![1, 2]);
    let a = h.items();
    h.set(vec![1, 2, 3]);
    assert_eq!(&h.items()[..2], &a[..]);
    h.set(vec![2, 3]);
    assert_eq!(h.items()[0], a[1]);
    assert_eq!(h.live.count(), 2);
    h.set(vec![]);
    assert_eq!(h.items().len(), 0);
    assert_eq!(h.live.count(), 0);
}

#[test]
fn test_each_cycles_return_arena_layout_and_scopes_to_baseline() {
    let mut h = harness(vec![]);
    let (nodes, layout) = (h.app.tree().len(), h.app.tree().layout_node_count());
    assert_eq!(nodes, layout, "arena and taffy agree");
    // A deterministic pseudo-random walk over membership and order.
    let mut x = 12345u32;
    for _ in 0..300 {
        let mut v = Vec::new();
        for k in 0..12u32 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            if x >> 28 < 8 {
                v.push(k);
            }
        }
        // Shuffle a little.
        for i in (1..v.len()).rev() {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            v.swap(i, (x >> 8) as usize % (i + 1));
        }
        let want = v.clone();
        h.set(v);
        let labels: Vec<String> = want.iter().map(|k| format!("item{k}:v")).collect();
        assert_eq!(h.labels(), labels);
        assert_eq!(h.live.count() as usize, want.len());
        assert_eq!(h.app.tree().len(), nodes + want.len() * 2, "item box + its text");
        assert_eq!(h.app.tree().layout_node_count(), h.app.tree().len());
    }
    h.set(vec![]);
    assert_eq!(h.app.tree().len(), nodes);
    assert_eq!(h.app.tree().layout_node_count(), layout);
    assert_eq!(h.live.count(), 0, "every item scope was disposed");
}

#[test]
fn test_removed_items_stop_reacting() {
    let live = Live::default();
    let mut handles = None;
    let l2 = live.clone();
    let mut a = app(200, 100, || {
        let list = create_signal(vec![1u32, 2]);
        let shared = create_signal("a".to_string());
        handles = Some((list, shared));
        boxed().child(each(move || list.get_clone(), |k| *k, move |k| l2.item(format!("i{k}"), shared)))
    });
    a.build_only();
    let (list, shared) = handles.unwrap();
    a.in_root(|| list.set(vec![]));
    a.build_only();
    assert_eq!(live.count(), 0);
    // Writing the signal the dead items read must queue nothing.
    a.in_root(|| shared.set("b".into()));
    assert_eq!(a.in_root(reactive::pending_len), 0, "no effect of a removed item is alive");
}

#[test]
fn test_show_builds_and_destroys_its_child_and_takes_no_space_while_hidden() {
    let live = Live::default();
    let mut on = None;
    let l2 = live.clone();
    let mut a = app(200, 200, || {
        let flag = create_signal(false);
        on = Some(flag);
        let shared = create_signal("s".to_string());
        boxed().column().gap(10.0).children((
            boxed().height(20.0),
            show(move || flag.get(), move || l2.item("shown".into(), shared)),
            boxed().height(20.0),
        ))
    });
    a.build_only();
    let flag = on.unwrap();
    let baseline = (a.tree().len(), a.tree().layout_node_count());
    let kids: Vec<NodeId> = a.tree().children(scene_root(&a)).collect();
    assert_eq!(a.tree().rect(kids[2]).unwrap()[1], 30.0, "hidden: one gap only");
    assert_eq!(live.count(), 0);
    for round in 0..5 {
        a.in_root(|| flag.set(true));
        a.build_only();
        assert_eq!(live.count(), 1, "round {round}");
        assert_eq!(a.tree().rect(kids[2]).unwrap()[1], 60.0, "shown: 20 + gap + 20 + gap");
        assert_eq!(a.tree().len(), baseline.0 + 2);
        a.in_root(|| flag.set(false));
        a.build_only();
        assert_eq!(live.count(), 0);
        assert_eq!((a.tree().len(), a.tree().layout_node_count()), baseline);
        assert_eq!(a.tree().rect(kids[2]).unwrap()[1], 30.0);
    }
}

#[test]
fn test_nested_regions_are_disposed_with_their_parent_item() {
    let live = Live::default();
    let mut sig = None;
    let l2 = live.clone();
    let mut a = app(300, 300, || {
        let outer = create_signal(vec![1u32, 2]);
        let inner = create_signal(vec![10u32, 11, 12]);
        let shared = create_signal("n".to_string());
        sig = Some((outer, inner));
        boxed().column().child(each(move || outer.get_clone(), |k| *k, move |k| {
            let l3 = l2.clone();
            boxed().column().child(text(format!("group {k}"))).child(each(move || inner.get_clone(), |i| *i, move |i| l3.item(format!("g{k}i{i}"), shared)))
        }))
    });
    a.build_only();
    let (outer, inner) = sig.unwrap();
    let base_nodes = a.tree().len();
    assert_eq!(live.count(), 6);
    a.in_root(|| inner.set(vec![10]));
    a.build_only();
    assert_eq!(live.count(), 2);
    a.in_root(|| outer.set(vec![2]));
    a.build_only();
    assert_eq!(live.count(), 1);
    a.in_root(|| outer.set(vec![]));
    a.build_only();
    assert_eq!(live.count(), 0, "nested item scopes went with their group");
    assert!(a.tree().len() < base_nodes);
    assert_eq!(a.tree().layout_node_count(), a.tree().len());
    // Bring everything back: the regions work again after having been emptied.
    a.in_root(|| {
        inner.set(vec![1, 2]);
        outer.set(vec![7]);
    });
    a.build_only();
    assert_eq!(live.count(), 2);
}

#[test]
fn test_new_children_get_their_reactive_values_in_the_same_frame() {
    let mut a = app(200, 100, || {
        let list = create_signal(vec![1u32]);
        let t = create_signal("hello".to_string());
        boxed().column().child(each(move || list.get_clone(), |k| *k, move |_| boxed().height(10.0).child(text(move || t.get_clone()))))
    });
    a.build_only();
    let container = a.tree().children(scene_root(&a)).next().unwrap();
    let row = a.tree().children(container).next().unwrap();
    let label = a.tree().children(row).next().unwrap();
    assert_eq!(a.tree().node(label).unwrap().text, "hello");
    assert!(a.tree().rect(label).unwrap()[2] > 0.0, "measured in the frame it was created");
}
