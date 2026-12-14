//! Which backdrop boxes share a snapshot. No GPU needed: this is the plan the builder makes, and
//! the rule is "a box joins the open group only if nothing painted since the group's first box
//! touches it" (`paint::OpenGroup`). `src/app.rs` checks the same rule against pixels.

use vexart_core::{Context, ContextConfig, Gpu, Output, TransportMode};
use vexart_rs::app::measure_text;
use vexart_rs::paint::{Op, PaintScratch};
use vexart_rs::reactive::Scope;
use vexart_rs::{boxed, px, rgba, text, El, Tree};

/// The groups of the plan of `scene` as lists of box rectangles `[x, y, w, h]`, and the order the
/// backdrop operations appear in as `(group, index)`.
fn plan(scene: impl FnOnce() -> El) -> (Vec<Vec<[u32; 4]>>, Vec<(u32, u32)>) {
    let mut core = Context::new(ContextConfig { gpu: Gpu::Lazy, output: Output::Discard, transport: TransportMode::Direct, ..ContextConfig::default() }).expect("a lazy context needs no adapter");
    let mut tree = Tree::new();
    let mut root = None;
    let scope = Scope::new(|| root = Some(tree.mount(scene())));
    let _entered = scope.enter();
    tree.set_root(root.expect("mounted"));
    let mut pending = Vec::new();
    vexart_rs::reactive::take_pending(&mut pending);
    for p in pending {
        if let vexart_rs::reactive::Pending::Change(id, change) = p {
            tree.apply(id, change);
        }
    }
    tree.compute_layout(300.0, 200.0, &mut |node, fams, known, avail| measure_text(&mut core, node, fams, known, avail));
    let mut scratch = PaintScratch::default();
    scratch.build(&tree, 300.0, 200.0, &mut |_, _, _, _| (0.0, 0.0));
    let groups = (0..scratch.backdrop_groups() as u32).map(|g| scratch.backdrop_group(g).iter().map(|b| [b.rect.x, b.rect.y, b.rect.w, b.rect.h]).collect()).collect();
    let order = scratch.segments().iter().filter_map(|s| if let Op::Backdrop { group, index } = s.op { Some((group, index)) } else { None }).collect();
    scope.dispose();
    (groups, order)
}

fn root(children: Vec<El>) -> El {
    boxed().width(px(300.0)).height(px(200.0)).bg(rgba(0x101018ff)).children(children)
}

fn glass(x: f32, y: f32, w: f32, h: f32) -> El {
    boxed().absolute(x, y).width(w).height(h).radius(8.0).bg(rgba(0xffffff22)).backdrop_blur(8.0)
}

fn solid(x: f32, y: f32, w: f32, h: f32) -> El {
    boxed().absolute(x, y).width(w).height(h).bg(rgba(0xfacc15ff))
}

#[test]
fn boxes_that_touch_nothing_painted_since_the_first_share_its_group() {
    let (groups, order) = plan(|| root(vec![glass(10.0, 10.0, 80.0, 60.0), glass(110.0, 10.0, 80.0, 60.0), glass(210.0, 10.0, 80.0, 60.0), glass(10.0, 100.0, 80.0, 60.0)]));
    assert_eq!(groups, vec![vec![[10, 10, 80, 60], [110, 10, 80, 60], [210, 10, 80, 60], [10, 100, 80, 60]]]);
    assert_eq!(order, vec![(0, 0), (0, 1), (0, 2), (0, 3)], "drawn in paint order");
}

#[test]
fn a_box_that_overlaps_an_earlier_one_starts_a_new_group() {
    let (groups, order) = plan(|| root(vec![glass(10.0, 10.0, 100.0, 80.0), glass(60.0, 50.0, 100.0, 80.0), glass(200.0, 10.0, 80.0, 60.0)]));
    // The third does not touch the second (the open one), but the second's own region counts as
    // painted: only boxes that miss everything since the second's snapshot may join it.
    assert_eq!(groups, vec![vec![[10, 10, 100, 80]], vec![[60, 50, 100, 80], [200, 10, 80, 60]]]);
    assert_eq!(order, vec![(0, 0), (1, 0), (1, 1)]);
}

#[test]
fn a_boxes_edge_pixel_counts_as_touching() {
    // The first ends at x = 100.5: its anti-aliased edge lives in pixel 100, which the second starts at.
    let (groups, _) = plan(|| root(vec![glass(10.0, 10.0, 90.5, 60.0), glass(100.0, 100.0, 50.0, 50.0), glass(100.0, 10.0, 50.0, 50.0)]));
    assert_eq!(groups.len(), 2, "{groups:?}");
    let (groups, _) = plan(|| root(vec![glass(10.0, 10.0, 90.0, 60.0), glass(100.0, 10.0, 50.0, 60.0)]));
    assert_eq!(groups.len(), 1, "boxes that merely touch along an edge share: {groups:?}");
}

#[test]
fn what_is_painted_between_two_boxes_splits_them_only_when_it_reaches_the_second() {
    let (groups, _) = plan(|| root(vec![glass(10.0, 10.0, 80.0, 60.0), solid(205.0, 20.0, 30.0, 30.0), glass(200.0, 10.0, 80.0, 60.0)]));
    assert_eq!(groups.len(), 2, "a shape on the second box");
    let (groups, _) = plan(|| root(vec![glass(10.0, 10.0, 80.0, 60.0), solid(100.0, 120.0, 30.0, 30.0), glass(200.0, 10.0, 80.0, 60.0)]));
    assert_eq!(groups.len(), 1, "a shape clear of it");
    let (groups, _) = plan(|| root(vec![glass(10.0, 10.0, 80.0, 60.0), text("words over the second box").size(14.0).absolute(205.0, 30.0), glass(200.0, 10.0, 80.0, 60.0)]));
    assert_eq!(groups.len(), 2, "text on the second box");
    // The part of a box's own shadow that falls on the second one is painted too.
    let shadowed = || boxed().absolute(150.0, 100.0).width(40.0).height(40.0).bg(rgba(0x222222ff)).shadow(Some(vexart_rs::BoxShadow { dx: 0.0, dy: 0.0, blur: 40.0, color: rgba(0x000000aa) }));
    let (groups, _) = plan(|| root(vec![glass(10.0, 10.0, 80.0, 60.0), shadowed(), glass(150.0, 60.0, 100.0, 60.0)]));
    assert_eq!(groups.len(), 2, "a shadow reaching the second box");
}

#[test]
fn an_offscreen_surface_has_its_own_groups_and_counts_as_painted_where_it_lands() {
    let faded = |children: Vec<El>| boxed().absolute(20.0, 20.0).width(200.0).height(100.0).opacity(0.5).bg(rgba(0x1e293bff)).children(children);
    let (groups, order) = plan(|| {
        root(vec![
            glass(10.0, 150.0, 60.0, 40.0),
            faded(vec![glass(10.0, 10.0, 60.0, 60.0), glass(110.0, 10.0, 60.0, 60.0)]),
            glass(230.0, 150.0, 60.0, 40.0), // clear of the surface: shares with the first
            glass(100.0, 60.0, 60.0, 40.0),  // under the composited surface: its own group
        ])
    });
    assert_eq!(groups.len(), 3, "{groups:?}");
    assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 2, 1]);
    // The surface's boxes are in a group of their own, in the middle of the parent's.
    assert_eq!(order, vec![(0, 0), (1, 0), (1, 1), (0, 1), (2, 0)]);
}
