//! Node tree, dirty propagation, reactive -> dirty, layout -> commands. No GPU needed:
//! text is measured with the real font system of a lazy-GPU `Context`.

use vexart_core::{Color, CommandBuffer, Context, ContextConfig, Gpu, Output, TransportMode};
use vexart_rs::app::measure_text;
use vexart_rs::paint::PaintScratch;
use vexart_rs::reactive::{self, batch, create_signal, Scope, Signal};
use vexart_rs::tree::{DIRTY_LAYOUT, DIRTY_PAINT};
use vexart_rs::{boxed, px, rgba, text, Change, Dim, NodeId, Tree};

fn core() -> Context {
    Context::new(ContextConfig { gpu: Gpu::Lazy, output: Output::Discard, transport: TransportMode::Direct, ..ContextConfig::default() })
        .expect("a lazy context needs no adapter")
}

fn layout(tree: &mut Tree, core: &mut Context, w: f32, h: f32) {
    tree.compute_layout(w, h, &mut |node, fams, known, avail| measure_text(core, node, fams, known, avail));
}

fn drain(tree: &mut Tree) {
    let mut pending = Vec::new();
    reactive::take_pending(&mut pending);
    for p in pending {
        if let reactive::Pending::Change(id, change) = p {
            tree.apply(id, change);
        }
    }
}

fn plain() -> (Tree, NodeId, NodeId, NodeId) {
    let mut tree = Tree::new();
    let root = tree.create_box(vexart_rs::Style { dir: vexart_rs::Dir::Column, width: Dim::Px(200.0), height: Dim::Px(100.0), ..Default::default() });
    let a = tree.create_box(vexart_rs::Style { width: Dim::Px(50.0), height: Dim::Px(20.0), ..Default::default() });
    let b = tree.create_box(vexart_rs::Style { width: Dim::Px(50.0), height: Dim::Px(20.0), ..Default::default() });
    tree.append(root, a);
    tree.append(root, b);
    tree.set_root(root);
    (tree, root, a, b)
}

#[test]
fn test_handles_are_generational() {
    let (mut tree, _root, a, b) = plain();
    assert_eq!(tree.len(), 3);
    tree.remove(a);
    assert_eq!(tree.len(), 2);
    assert!(tree.node(a).is_none(), "a removed handle is stale");
    assert!(!tree.apply(a, Change::Grow(1.0)), "changes to a stale handle are dropped");
    let c = tree.create_box(Default::default());
    assert_ne!(a, c, "the reused slot carries a new generation");
    assert!(tree.node(b).is_some());
    assert_eq!(tree.len(), 3);
}

#[test]
fn test_remove_frees_the_whole_subtree() {
    let (mut tree, root, a, _b) = plain();
    tree.remove(root);
    assert_eq!(tree.len(), 0);
    assert!(tree.node(a).is_none());
    assert!(tree.root().is_none());
}

#[test]
fn test_paint_change_marks_only_that_node_paint_dirty() {
    let (mut tree, _root, a, b) = plain();
    let mut core = core();
    layout(&mut tree, &mut core, 200.0, 100.0);
    tree.finish_frame();
    assert!(!tree.needs_layout() && !tree.needs_paint());

    assert!(tree.apply(a, Change::Bg(Color::rgba(1, 2, 3, 255))));
    assert_eq!(tree.dirty().collect::<Vec<_>>(), vec![(a, DIRTY_PAINT)]);
    assert!(tree.needs_paint());
    assert!(!tree.needs_layout(), "a colour never needs a layout pass");
    assert_eq!(tree.dirty_bits(b), 0);

    // The same value again changes nothing.
    tree.finish_frame();
    assert!(!tree.apply(a, Change::Bg(Color::rgba(1, 2, 3, 255))));
    assert!(!tree.needs_paint());
    assert_eq!(tree.dirty().count(), 0);
}

#[test]
fn test_layout_change_marks_layout_and_paint_and_moves_siblings() {
    let (mut tree, root, a, b) = plain();
    let mut core = core();
    layout(&mut tree, &mut core, 200.0, 100.0);
    assert_eq!(tree.rect(b).unwrap(), [0.0, 20.0, 50.0, 20.0]);
    tree.finish_frame();

    assert!(tree.apply(a, Change::Height(Dim::Px(30.0))));
    assert_eq!(tree.dirty().collect::<Vec<_>>(), vec![(a, DIRTY_LAYOUT | DIRTY_PAINT)]);
    assert!(tree.needs_layout());
    assert_eq!(tree.dirty_bits(root), 0, "ancestors are re-laid out by taffy, not flagged as changed");
    layout(&mut tree, &mut core, 200.0, 100.0);
    assert_eq!(tree.rect(b).unwrap(), [0.0, 30.0, 50.0, 20.0], "the sibling below moved");
}

#[test]
fn test_clean_frame_skips_layout() {
    let (mut tree, ..) = plain();
    let mut core = core();
    assert!(tree.compute_layout(200.0, 100.0, &mut |n, f, k, a| measure_text(&mut core, n, f, k, a)));
    tree.finish_frame();
    assert!(!tree.compute_layout(200.0, 100.0, &mut |n, f, k, a| measure_text(&mut core, n, f, k, a)), "nothing dirty: taffy is not run");
}

#[test]
fn test_signal_write_marks_exactly_the_bound_nodes() {
    let mut tree = Tree::new();
    let mut ids = None;
    let mut sigs = None;
    let root = Scope::new(|| {
        let color: Signal<u32> = create_signal(0x112233ff);
        let wide: Signal<f32> = create_signal(10.0);
        let el = boxed().width(px(200.0)).height(px(100.0)).children((
            boxed().width(move || px(wide.get())).height(20.0).bg(move || rgba(color.get())),
            boxed().width(px(50.0)).height(20.0).bg(rgba(0x445566ff)),
            text("label"),
        ));
        let id = tree.mount(el);
        sigs = Some((color, wide));
        ids = Some(id);
    });
    let _scope = root.enter();
    let top = ids.unwrap();
    tree.set_root(top);
    let kids: Vec<NodeId> = tree.children(top).collect();
    let (color, wide) = sigs.unwrap();

    // Initial values flow through the queue like any later change.
    drain(&mut tree);
    let mut core = core();
    layout(&mut tree, &mut core, 200.0, 100.0);
    tree.finish_frame();
    assert_eq!(tree.rect(kids[0]).unwrap()[2], 10.0);

    // A colour write: paint-dirty on the one bound node.
    root.run_in(|| color.set(0xaabbccff));
    drain(&mut tree);
    assert_eq!(tree.dirty().collect::<Vec<_>>(), vec![(kids[0], DIRTY_PAINT)]);
    assert!(!tree.needs_layout());
    tree.finish_frame();

    // A width write: layout-dirty on that node only; nothing else is touched.
    root.run_in(|| wide.set(80.0));
    drain(&mut tree);
    assert_eq!(tree.dirty().collect::<Vec<_>>(), vec![(kids[0], DIRTY_LAYOUT | DIRTY_PAINT)]);
    layout(&mut tree, &mut core, 200.0, 100.0);
    assert_eq!(tree.rect(kids[0]).unwrap()[2], 80.0);
    tree.finish_frame();

    // Writing the value it already has queues nothing visible.
    root.run_in(|| wide.set(80.0));
    drain(&mut tree);
    assert_eq!(tree.dirty().count(), 0);
    root.dispose();
}

#[test]
fn test_batched_writes_apply_once() {
    let mut tree = Tree::new();
    let mut made = None;
    let root = Scope::new(|| {
        let n: Signal<f32> = create_signal(1.0);
        let id = tree.mount(boxed().width(px(10.0)).height(move || px(n.get())));
        made = Some((id, n));
    });
    let _scope = root.enter();
    let (id, n) = made.unwrap();
    tree.set_root(id);
    drain(&mut tree);
    tree.finish_frame();
    root.run_in(|| {
        batch(|| {
            for v in 2..10 {
                n.set(v as f32);
            }
        })
    });
    assert_eq!(reactive::pending_len(), 1, "a batch runs the effect once");
    drain(&mut tree);
    assert_eq!(tree.dirty().count(), 1);
    root.dispose();
}

#[test]
fn test_layout_produces_the_expected_commands() {
    // A 200x100 column: a 200x40 red box with 8px radius, then a text node.
    let mut tree = Tree::new();
    let mut top = None;
    let root = Scope::new(|| {
        top = Some(tree.mount(boxed().column().width(px(200.0)).height(px(100.0)).bg(rgba(0x101010ff)).padding(10.0).gap(4.0).children((
            boxed().height(40.0).stretch().bg(rgba(0xff0000ff)).radius(8.0),
            text("hello").size(14.0),
        ))));
    });
    let _scope = root.enter();
    let top = top.unwrap();
    tree.set_root(top);
    drain(&mut tree);
    let mut core = core();
    layout(&mut tree, &mut core, 200.0, 100.0);
    let kids: Vec<NodeId> = tree.children(top).collect();
    assert_eq!(tree.rect(top).unwrap(), [0.0, 0.0, 200.0, 100.0]);
    assert_eq!(tree.rect(kids[0]).unwrap(), [10.0, 10.0, 180.0, 40.0], "stretched across the padded width");
    let label = tree.rect(kids[1]).unwrap();
    assert_eq!((label[0], label[1]), (10.0, 54.0), "below the box plus the 4px gap");
    assert!(label[2] > 0.0 && label[3] == 17.0, "measured text: {label:?}");

    let mut scratch = PaintScratch::default();
    scratch.build(&tree, 200.0, 100.0, &mut |_, _, _, _| (0.0, 0.0));
    // Two shape rects (background, red box): uniform radii -> kind 1. Equal neighbours coalesce.
    let kinds: Vec<(u16, u32)> = scratch.segments()[0].commands.commands().map(|c| (c.kind, c.count)).collect();
    assert_eq!(kinds, vec![(1, 2)]);
    assert_eq!(scratch.segments()[0].texts.len(), 1);
    let buffer: &CommandBuffer = &scratch.segments()[0].commands;
    assert!(!buffer.is_empty());
    root.dispose();
}

#[test]
fn test_per_corner_radii_and_gradient_choose_their_kinds() {
    let mut tree = Tree::new();
    let mut top = None;
    let root = Scope::new(|| {
        top = Some(tree.mount(boxed().column().width(px(100.0)).height(px(100.0)).children((
            boxed().height(30.0).stretch().bg(rgba(0x00ff00ff)).radii([8.0, 8.0, 0.0, 0.0]),
            boxed().height(30.0).stretch().gradient(Some(vexart_rs::LinearGradient { from: rgba(0x000000ff), to: rgba(0xffffffff), angle: 90.0 })),
            boxed().height(30.0).stretch().shadow(Some(vexart_rs::BoxShadow { dx: 0.0, dy: 2.0, blur: 6.0, color: rgba(0x00000080) })).bg(rgba(0x333333ff)),
        ))));
    });
    let _scope = root.enter();
    tree.set_root(top.unwrap());
    drain(&mut tree);
    let mut core = core();
    layout(&mut tree, &mut core, 100.0, 100.0);
    let mut scratch = PaintScratch::default();
    scratch.build(&tree, 100.0, 100.0, &mut |_, _, _, _| (0.0, 0.0));
    let kinds: Vec<u16> = scratch.segments()[0].commands.commands().map(|c| c.kind).collect();
    assert_eq!(kinds, vec![2, 12, 20, 1], "corners, gradient, shadow then its box");
    root.dispose();
}

#[test]
fn test_paint_scratch_reuses_its_allocations() {
    let (tree, ..) = {
        let (mut tree, root, a, b) = plain();
        let mut core = core();
        layout(&mut tree, &mut core, 200.0, 100.0);
        tree.apply(a, Change::Bg(Color::rgba(9, 9, 9, 255)));
        tree.apply(b, Change::Bg(Color::rgba(8, 8, 8, 255)));
        (tree, root)
    };
    let mut scratch = PaintScratch::default();
    scratch.build(&tree, 200.0, 100.0, &mut |_, _, _, _| (0.0, 0.0));
    let cap = scratch.segments()[0].commands.staged_bytes();
    scratch.build(&tree, 200.0, 100.0, &mut |_, _, _, _| (0.0, 0.0));
    assert_eq!(scratch.segments()[0].commands.staged_bytes(), cap, "a rebuild produces the same bytes");
}

#[test]
fn test_removing_the_last_absolute_child_of_an_empty_container_does_not_leave_a_stale_layout_list() {
    use vexart_rs::Style;
    let mut c = core();
    let mut tree = Tree::new();
    let root = tree.create_box(Style { width: Dim::Px(200.0), height: Dim::Px(100.0), ..Default::default() });
    // A container whose only child is absolute, laid out once, then emptied.
    let holder = tree.create_box(Style { width: Dim::Px(50.0), height: Dim::Px(50.0), ..Default::default() });
    let abs = tree.create_box(Style { abs: Some([5.0, 5.0]), width: Dim::Px(10.0), height: Dim::Px(10.0), ..Default::default() });
    tree.append(holder, abs);
    tree.append(root, holder);
    tree.set_root(root);
    layout(&mut tree, &mut c, 200.0, 100.0);
    assert_eq!(tree.rect(abs).map(|r| [r[0], r[1]]), Some([5.0, 5.0]));
    tree.remove(abs);
    layout(&mut tree, &mut c, 200.0, 100.0);
    assert_eq!(tree.rect(holder).map(|r| [r[2], r[3]]), Some([50.0, 50.0]));
    // And again after refilling, and when the container is hidden before the child goes away.
    let abs2 = tree.create_box(Style { abs: Some([1.0, 1.0]), width: Dim::Px(4.0), height: Dim::Px(4.0), ..Default::default() });
    tree.append(holder, abs2);
    layout(&mut tree, &mut c, 200.0, 100.0);
    assert_eq!(tree.rect(abs2).map(|r| [r[0], r[1]]), Some([1.0, 1.0]));
    tree.apply(holder, Change::Hidden(true));
    tree.remove(abs2);
    layout(&mut tree, &mut c, 200.0, 100.0);
    tree.apply(holder, Change::Hidden(false));
    layout(&mut tree, &mut c, 200.0, 100.0);
    assert_eq!(tree.layout_node_count(), tree.len(), "no layout node leaks");
}
