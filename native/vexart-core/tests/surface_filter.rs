//! Surface filters: surfaces finished together are filtered in one batch, each looks as it does
//! filtered alone and as it did through the per-image path (copy, filter, composite), and the
//! passes of a batch do not depend on how many surfaces it holds.

mod common;

use common::*;
use vexart_core::{BackdropFilter, Color, CommandBuffer, Context, ImageQuad, LoadMode, Radii, Rect, ShapeRect, Size, SurfaceFilter, SurfaceFilterStats, TargetId};

const W: u32 = 240;
const H: u32 = 160;

/// Cells of pseudo-random colour: high frequency, so a blur and a resampling edge both show.
fn pattern(w: u32, h: u32, seed: u32) -> CommandBuffer {
    let mut commands = CommandBuffer::new();
    let (cw, ch) = (5u32, 4u32);
    for cy in 0..h.div_ceil(ch) {
        for cx in 0..w.div_ceil(cw) {
            let hash = (cx * 7919 + cy * 104_729 + cx * cy * 31 + seed * 977).wrapping_mul(2_654_435_761);
            // Some cells stay transparent: the surfaces are not opaque.
            let alpha = if hash & 0x70 == 0 { 0x00 } else { 0xff };
            let fill = Color::from_rgba_u32(((hash >> 8) & 0xffffff) << 8 | alpha);
            commands
                .push_shape_rect(&ShapeRect {
                    rect: Rect::from_pixels((cx * cw) as f64, (cy * ch) as f64, cw as f64, ch as f64, w as f64, h as f64),
                    size: Size { w: cw as f32, h: ch as f32 },
                    radii: Radii::Uniform(0.0),
                    fill,
                    stroke: Color::TRANSPARENT,
                    stroke_width: 0.0,
                    emulated_clip: false,
                })
                .expect("shape");
        }
    }
    commands
}

/// A finished `w` x `h` surface holding the pattern.
fn surface(context: &mut Context, w: u32, h: u32, seed: u32) -> TargetId {
    let target = context.create_target(w, h).expect("surface");
    context.begin_layer(target, LoadMode::Clear(Color::TRANSPARENT)).expect("begin");
    context.submit(target, &pattern(w, h, seed)).expect("pattern");
    context.end_layer(target).expect("end");
    target
}

/// The destination parent: a flat colour with a layer open.
fn parent(context: &mut Context) -> TargetId {
    let target = context.create_target(W, H).expect("parent");
    context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(0x203040ff))).expect("begin");
    let mut flat = CommandBuffer::new();
    flat.push_shape_rect(&ShapeRect {
        rect: Rect::from_pixels(0.0, 0.0, W as f64, H as f64, W as f64, H as f64),
        size: Size { w: W as f32, h: H as f32 },
        radii: Radii::Uniform(0.0),
        fill: Color::from_rgba_u32(0x203040ff),
        stroke: Color::TRANSPARENT,
        stroke_width: 0.0,
        emulated_clip: false,
    })
    .expect("shape");
    context.submit(target, &flat).expect("flat");
    target
}

fn finish(context: &mut Context, target: TargetId) -> Vec<u8> {
    context.end_layer(target).expect("end");
    let pixels = readback(context, target, W, H);
    context.destroy_target(target).expect("destroy");
    pixels
}

/// The quad that puts a `w` x `h` surface at (`x`, `y`) of the parent, turned by `degrees` about
/// its centre.
fn quad(x: f32, y: f32, w: f32, h: f32, degrees: f32, opacity: f32) -> ImageQuad {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let ndc = |px: f32, py: f32| {
        let (dx, dy) = (px - cx, py - cy);
        let (rx, ry) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
        [rx / W as f32 * 2.0 - 1.0, 1.0 - ry / H as f32 * 2.0]
    };
    ImageQuad { corners: [ndc(x, y), ndc(x + w, y), ndc(x, y + h), ndc(x + w, y + h)], opacity, fit: [0.0; 2], radius: 0.0 }
}

fn blur(radius: f32) -> BackdropFilter {
    BackdropFilter { blur: radius, ..BackdropFilter::IDENTITY }
}

fn max_difference(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
}

fn since(before: SurfaceFilterStats, context: &Context) -> SurfaceFilterStats {
    let now = context.surface_filter_stats();
    SurfaceFilterStats {
        calls: now.calls - before.calls,
        batches: now.batches - before.batches,
        surfaces: now.surfaces - before.surfaces,
        passes: now.passes - before.passes,
        draws: now.draws - before.draws,
    }
}

/// What each test draws: size, filter, where, how it is turned and faded.
#[derive(Clone, Copy)]
struct Item {
    size: (u32, u32),
    filter: BackdropFilter,
    at: (f32, f32),
    degrees: f32,
    opacity: f32,
}

/// Every kind of work, overlapping each other, one turned, one faded.
fn items() -> Vec<Item> {
    let it = |size: (u32, u32), filter, at: (f32, f32), degrees, opacity| Item { size, filter, at, degrees, opacity };
    vec![
        it((64, 48), blur(6.0), (6.0, 6.0), 0.0, 1.0),
        it((80, 60), blur(16.0), (50.0, 20.0), 0.0, 0.7),
        it((50, 70), BackdropFilter { brightness: 140.0, ..BackdropFilter::IDENTITY }, (150.0, 8.0), 0.0, 1.0),
        it((70, 50), BackdropFilter { blur: 10.0, saturate: 30.0, ..BackdropFilter::IDENTITY }, (20.0, 90.0), 15.0, 1.0),
        it((64, 64), BackdropFilter { grayscale: 100.0, invert: 20.0, ..BackdropFilter::IDENTITY }, (100.0, 85.0), 0.0, 1.0),
        it((37, 29), blur(32.0), (180.0, 100.0), 0.0, 1.0),
    ]
}

/// The pixels of `items` drawn with the batch path, filtering `per_call` surfaces per call.
fn render_batched(context: &mut Context, items: &[Item], per_call: usize) -> Vec<u8> {
    let seeds: Vec<u32> = (0..items.len() as u32).collect();
    render_seeded(context, items, &seeds, per_call)
}

/// `render_batched` with the pattern of each surface chosen (`seeds[i]` for `items[i]`).
fn render_seeded(context: &mut Context, items: &[Item], seeds: &[u32], per_call: usize) -> Vec<u8> {
    let surfaces: Vec<TargetId> = items.iter().zip(seeds).map(|(item, &seed)| surface(context, item.size.0, item.size.1, seed)).collect();
    let parent = parent(context);
    for (chunk, kids) in items.chunks(per_call).zip(surfaces.chunks(per_call)) {
        let jobs: Vec<SurfaceFilter> = chunk.iter().zip(kids).map(|(item, &target)| SurfaceFilter { target, filter: item.filter }).collect();
        let set = context.filter_surfaces(&jobs).expect("filter");
        // The snapshot copied the surfaces whole: they are no longer needed.
        for &kid in kids {
            context.destroy_target(kid).expect("destroy surface");
        }
        for (index, item) in chunk.iter().enumerate() {
            let q = quad(item.at.0, item.at.1, item.size.0 as f32, item.size.1 as f32, item.degrees, item.opacity);
            context.draw_filtered_surface(parent, set, index, &q).expect("draw");
        }
        context.release_backdrops(set).expect("release");
    }
    finish(context, parent)
}

/// The same through the per-image path: copy the surface, filter the copy, composite it.
fn render_per_image(context: &mut Context, items: &[Item]) -> Vec<u8> {
    let parent = parent(context);
    for (i, item) in items.iter().enumerate() {
        let target = surface(context, item.size.0, item.size.1, i as u32);
        let copy = context.copy_region_to_image(target, 0, 0, item.size.0, item.size.1).expect("copy");
        let filtered = context.filter_backdrop(copy, item.filter).expect("filter");
        context.remove_image(copy).expect("remove");
        let q = quad(item.at.0, item.at.1, item.size.0 as f32, item.size.1 as f32, item.degrees, item.opacity);
        context.render_image_transform_layer(parent, filtered, &q, Color::TRANSPARENT).expect("composite");
        context.destroy_target(target).expect("destroy");
        context.remove_image(filtered).expect("remove");
    }
    finish(context, parent)
}

#[test]
fn surfaces_filtered_together_look_like_surfaces_filtered_alone_and_one_by_one() {
    let Some(mut context) = gpu() else { return };
    let items = items();

    let before = context.surface_filter_stats();
    let together = render_batched(&mut context, &items, items.len());
    let batch = since(before, &context);
    // One batch: snapshot, first blur pass, the Gaussian on the grid (two passes: blurs of 16 and
    // 32 px run on a coarser grid, see `BlurPlan`), last blur pass, colour pass.
    assert_eq!((batch.calls, batch.batches, batch.surfaces, batch.passes, batch.draws), (1, 1, 6, 6, 6), "{batch:?}");

    let before = context.surface_filter_stats();
    let alone = render_batched(&mut context, &items, 1);
    let apart = since(before, &context);
    assert_eq!((apart.calls, apart.surfaces, apart.draws), (6, 6, 6), "{apart:?}");
    assert!(apart.passes > batch.passes);

    let one_by_one = render_per_image(&mut context, &items);

    // The picture is not the unfiltered one (the comparison is not vacuous) ...
    let untouched = {
        let parent = parent(&mut context);
        finish(&mut context, parent)
    };
    assert!(max_difference(&together, &untouched) > 40);
    // ... and batching changes nothing, not even by a level (see
    // `a_surface_filters_to_the_same_bytes_wherever_it_sits_in_the_atlas`).
    assert_eq!(together, alone, "batched and alone differ by {}", max_difference(&together, &alone));
    assert!(max_difference(&together, &one_by_one) <= 2, "batched and the per-image path differ by {}", max_difference(&together, &one_by_one));
}

#[test]
fn the_passes_of_a_batch_do_not_depend_on_the_number_of_surfaces() {
    let Some(mut context) = gpu() else { return };
    for count in [1usize, 2, 12, 24] {
        let kids: Vec<TargetId> = (0..count).map(|i| surface(&mut context, 24, 20, i as u32)).collect();
        let before = context.surface_filter_stats();
        let jobs: Vec<SurfaceFilter> = kids.iter().map(|&target| SurfaceFilter { target, filter: blur(7.0) }).collect();
        let set = context.filter_surfaces(&jobs).expect("filter");
        let batch = since(before, &context);
        assert_eq!((batch.calls, batch.batches, batch.surfaces, batch.passes), (1, 1, count as u64, 2), "{count} surfaces: {batch:?}");
        context.release_backdrops(set).expect("release");
        // A blur on a coarser grid is four passes (box average, the Gaussian in two, upsample), and
        // a batch that mixes both kinds is those four, whatever the number of surfaces.
        for filters in [[16.0f32, 24.0], [16.0, 5.0]] {
            let before = context.surface_filter_stats();
            let jobs: Vec<SurfaceFilter> = kids.iter().enumerate().map(|(i, &target)| SurfaceFilter { target, filter: blur(filters[i % 2]) }).collect();
            let set = context.filter_surfaces(&jobs).expect("filter");
            let batch = since(before, &context);
            assert_eq!((batch.batches, batch.passes), (1, 4), "{count} surfaces, blurs {filters:?}: {batch:?}");
            context.release_backdrops(set).expect("release");
        }
        for kid in kids {
            context.destroy_target(kid).expect("destroy");
        }
    }
}

/// What the grid of a wide blur must not do: let a region see its neighbour in the atlas (the
/// box average, the Gaussian and the upsample all clamp inside the region, whatever the factor),
/// or depend on the region's size. Regions that are odd, smaller than the grid factor in one or
/// both directions, and one texel, each filtered next to others that are very different (a
/// contrasting colour fills the rest of the atlas) look as they do filtered alone.
#[test]
fn grid_blurs_of_odd_and_tiny_surfaces_do_not_see_their_neighbours() {
    let Some(mut context) = gpu() else { return };
    let it = |size: (u32, u32), filter, at: (f32, f32)| Item { size, filter, at, degrees: 0.0, opacity: 1.0 };
    // One blur per grid factor (2 at 9 px, 3 at 12, 4 at 16, 5 at 20, 6 at 24, 7 at 28, 8 at 32),
    // sizes in every relation to it.
    let items = vec![
        it((37, 29), blur(9.0), (4.0, 4.0)),
        it((1, 1), blur(12.0), (60.0, 4.0)),
        it((3, 2), blur(16.0), (70.0, 4.0)),
        it((5, 41), blur(20.0), (80.0, 4.0)),
        it((61, 7), blur(24.0), (90.0, 20.0)),
        it((13, 13), blur(28.0), (4.0, 60.0)),
        it((7, 33), blur(32.0), (30.0, 60.0)),
        it((100, 61), blur(32.0), (100.0, 80.0)),
        it((9, 9), blur(6.0), (50.0, 100.0)),
    ];
    let together = render_batched(&mut context, &items, items.len());
    let alone = render_batched(&mut context, &items, 1);
    let pairs = render_batched(&mut context, &items, 2);
    assert_eq!(together, alone, "batched and alone differ by {}", max_difference(&together, &alone));
    assert_eq!(pairs, alone, "batched in pairs and alone differ by {}", max_difference(&pairs, &alone));
    let one_by_one = render_per_image(&mut context, &items);
    assert!(max_difference(&together, &one_by_one) <= 2, "batched and the per-image path differ by {}", max_difference(&together, &one_by_one));
}

/// The invariant the frame's partial recomposition rests on: the pixels of a filtered surface
/// depend on that surface alone, not on which others are filtered with it, so a surface the damage
/// does not mention comes out the same whatever else changed in its batch. The blur reads its
/// source with fractional offsets (the taps, the upsample), and a sampler that did that in the
/// coordinates of the whole atlas would round the position differently for each placement, size of
/// atlas and neighbour: a level here and there, in pixels nothing had touched. Atlases and
/// placements of every shape (the neighbours' sizes change both), blurs of every factor, and the
/// bytes must be equal.
#[test]
fn a_surface_filters_to_the_same_bytes_wherever_it_sits_in_the_atlas() {
    let Some(mut context) = gpu() else { return };
    let it = |size: (u32, u32), filter, at: (f32, f32)| Item { size, filter, at, degrees: 0.0, opacity: 1.0 };
    let crop = |pixels: &[u8]| -> Vec<u8> {
        let (x, y, w, h) = (19usize, 19usize, 46usize, 40usize);
        (y..y + h).flat_map(|row| pixels[(row * W as usize + x) * 4..(row * W as usize + x + w) * 4].to_vec()).collect()
    };
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |n: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as u32 % n
    };
    for subject_blur in [2.2f32, 5.3, 7.9, 11.4, 18.5, 27.3] {
        let subject = it((43, 37), BackdropFilter { blur: subject_blur, brightness: 120.0, ..BackdropFilter::IDENTITY }, (20.37, 20.61));
        let reference = crop(&render_seeded(&mut context, &[subject], &[7], 1));
        assert!(max_difference(&reference, &crop(&render_seeded(&mut context, &[], &[], 1))) > 20, "the subject is drawn");
        // Neighbours of every size and blur, before and after it: they decide where the subject
        // is placed in each atlas and how big the atlases are. Away from the subject's box.
        for _ in 0..150 {
            let mut items = vec![subject];
            let mut seeds = vec![7u32];
            for k in 0..1 + next(8) {
                let size = (1 + next(120), 1 + next(150));
                let radius = [1.7, 3.3, 9.6, 16.4, 24.8, 32.0, 6.1][next(7) as usize];
                // Away from the subject's box; they may overlap each other, which is harmless.
                let neighbour = it(size, blur(radius), (110.0, 90.0));
                let position = if next(2) == 0 { items.len() } else { 0 };
                items.insert(position, neighbour);
                seeds.insert(position, 1 + k);
            }
            let subject_at = seeds.iter().position(|&s| s == 7).expect("subject");
            let got = crop(&render_seeded(&mut context, &items, &seeds, items.len()));
            assert_eq!(got, reference, "blur {subject_blur}, subject {subject_at} of {}: differs by {}", items.len(), max_difference(&got, &reference));
        }
    }
}

#[test]
fn a_filtered_surface_inside_a_filtered_surface_filters_inside_out() {
    let Some(mut context) = gpu() else { return };
    let (iw, ih, ow, oh) = (50u32, 40u32, 110u32, 90u32);
    let inner_filter = BackdropFilter { grayscale: 100.0, ..BackdropFilter::IDENTITY };

    // Batch path: the inner surface is filtered, drawn into the outer one, which is finished
    // and filtered in turn.
    let inner = surface(&mut context, iw, ih, 5);
    let outer = context.create_target(ow, oh).expect("outer");
    context.begin_layer(outer, LoadMode::Clear(Color::from_rgba_u32(0x884422ff))).expect("begin");
    let set = context.filter_surfaces(&[SurfaceFilter { target: inner, filter: inner_filter }]).expect("inner");
    context.destroy_target(inner).expect("destroy");
    let into_outer = ImageQuad {
        corners: [[-0.5, 0.5], [0.4, 0.5], [-0.5, -0.4], [0.4, -0.4]],
        opacity: 1.0,
        fit: [0.0; 2],
        radius: 0.0,
    };
    context.draw_filtered_surface(outer, set, 0, &into_outer).expect("draw inner");
    context.release_backdrops(set).expect("release");
    context.end_layer(outer).expect("end");
    let set = context.filter_surfaces(&[SurfaceFilter { target: outer, filter: blur(5.0) }]).expect("outer");
    context.destroy_target(outer).expect("destroy");
    let parent_a = parent(&mut context);
    context.draw_filtered_surface(parent_a, set, 0, &quad(40.0, 30.0, ow as f32, oh as f32, 0.0, 1.0)).expect("draw outer");
    context.release_backdrops(set).expect("release");
    let nested = finish(&mut context, parent_a);

    // Per-image path.
    let inner = surface(&mut context, iw, ih, 5);
    let outer = context.create_target(ow, oh).expect("outer");
    context.begin_layer(outer, LoadMode::Clear(Color::from_rgba_u32(0x884422ff))).expect("begin");
    let copy = context.copy_region_to_image(inner, 0, 0, iw, ih).expect("copy");
    let gray = context.filter_backdrop(copy, inner_filter).expect("filter");
    context.render_image_transform_layer(outer, gray, &into_outer, Color::TRANSPARENT).expect("composite");
    context.end_layer(outer).expect("end");
    let copy2 = context.copy_region_to_image(outer, 0, 0, ow, oh).expect("copy");
    let blurred = context.filter_backdrop(copy2, blur(5.0)).expect("filter");
    let parent_b = parent(&mut context);
    context.render_image_transform_layer(parent_b, blurred, &quad(40.0, 30.0, ow as f32, oh as f32, 0.0, 1.0), Color::TRANSPARENT).expect("composite");
    let reference = finish(&mut context, parent_b);

    assert!(max_difference(&nested, &reference) <= 2, "nested batches differ from the per-image path by {}", max_difference(&nested, &reference));
}

#[test]
fn a_surface_filter_that_cannot_run_is_an_error_and_changes_nothing() {
    let Some(mut context) = gpu() else { return };
    let kid = surface(&mut context, 20, 20, 1);
    let before = context.surface_filter_stats();
    assert!(context.filter_surfaces(&[]).is_err(), "nothing to filter");
    assert!(context.filter_surfaces(&[SurfaceFilter { target: kid, filter: BackdropFilter::IDENTITY }]).is_err(), "a filter that applies nothing");
    assert!(BackdropFilter::IDENTITY.is_identity() && !blur(1.0).is_identity());
    assert!(BackdropFilter { blur: f32::NAN, ..BackdropFilter::IDENTITY }.is_identity(), "an absent field is the identity");
    let open = context.create_target(20, 20).expect("target");
    context.begin_layer(open, LoadMode::Clear(Color::TRANSPARENT)).expect("begin");
    assert!(context.filter_surfaces(&[SurfaceFilter { target: kid, filter: blur(3.0) }, SurfaceFilter { target: open, filter: blur(3.0) }]).is_err(), "a surface whose layer is open");
    assert_eq!(context.surface_filter_stats(), before, "nothing ran");
    context.end_layer(open).expect("end");

    let set = context.filter_surfaces(&[SurfaceFilter { target: kid, filter: blur(3.0) }]).expect("filter");
    let rested = parent(&mut context);
    assert!(context.draw_filtered_surface(rested, set, 1, &quad(0.0, 0.0, 20.0, 20.0, 0.0, 1.0)).is_err(), "no such surface");
    context.end_layer(rested).expect("end");
    assert!(context.draw_filtered_surface(rested, set, 0, &quad(0.0, 0.0, 20.0, 20.0, 0.0, 1.0)).is_err(), "no open layer");
    context.release_backdrops(set).expect("release");
    let target = parent(&mut context);
    assert!(context.draw_filtered_surface(target, set, 0, &quad(0.0, 0.0, 20.0, 20.0, 0.0, 1.0)).is_err(), "a released set");
    context.end_layer(target).expect("end");
}

#[test]
fn a_set_released_while_its_layer_is_open_keeps_its_textures_until_the_layer_ends() {
    let Some(mut context) = gpu() else { return };
    let items = [Item { size: (64, 48), filter: blur(10.0), at: (20.0, 20.0), degrees: 0.0, opacity: 1.0 }];
    let reference = render_batched(&mut context, &items, 1);

    // Work that takes textures of the surface's size from the pool before the layer is submitted:
    // were the atlas already back in the pool it would be overwritten.
    let kid = surface(&mut context, 64, 48, 0);
    let parent = parent(&mut context);
    let set = context.filter_surfaces(&[SurfaceFilter { target: kid, filter: blur(10.0) }]).expect("filter");
    context.destroy_target(kid).expect("destroy");
    context.draw_filtered_surface(parent, set, 0, &quad(20.0, 20.0, 64.0, 48.0, 0.0, 1.0)).expect("draw");
    context.release_backdrops(set).expect("release");
    let other = surface(&mut context, 64, 48, 9);
    let busy = context.filter_surfaces(&[SurfaceFilter { target: other, filter: blur(3.0) }]).expect("another");
    context.release_backdrops(busy).expect("release");
    context.destroy_target(other).expect("destroy");
    assert_eq!(finish(&mut context, parent), reference);
}

/// Every grid factor of the blur (1 to 5: radius 6, 12, 20, 28 and 32), on sizes that are not
/// multiples of it, matches the per-image path, which reads straight alpha texel by texel.
#[test]
fn every_blur_factor_matches_the_per_image_path() {
    let Some(mut context) = gpu() else { return };
    let it = |size: (u32, u32), radius, at: (f32, f32)| Item { size, filter: blur(radius), at, degrees: 0.0, opacity: 1.0 };
    let items = vec![
        it((41, 33), 6.0, (4.0, 4.0)),
        it((43, 31), 12.0, (60.0, 6.0)),
        it((47, 35), 20.0, (120.0, 4.0)),
        it((53, 29), 28.0, (4.0, 70.0)),
        it((37, 37), 32.0, (80.0, 70.0)),
        it((5, 3), 24.0, (150.0, 80.0)),
    ];
    let batched = render_batched(&mut context, &items, items.len());
    let one_by_one = render_per_image(&mut context, &items);
    assert!(max_difference(&batched, &one_by_one) <= 2, "the batch and the per-image path differ by {}", max_difference(&batched, &one_by_one));
}

/// A flat `w` x `h` surface of one colour (fully transparent for alpha 0).
fn flat_surface(context: &mut Context, w: u32, h: u32, color: u32) -> TargetId {
    let target = context.create_target(w, h).expect("surface");
    context.begin_layer(target, LoadMode::Clear(Color::from_rgba_u32(color))).expect("begin");
    context.end_layer(target).expect("end");
    target
}

/// Surfaces that sit next to each other in the batch's atlases never mix: a flat opaque surface
/// stays its colour to its edge however much it is blurred, and a transparent one beside a bright
/// one stays transparent.
#[test]
fn neighbours_in_a_batch_do_not_bleed_into_each_other() {
    let Some(mut context) = gpu() else { return };
    let sizes = [(48u32, 40u32), (48, 40), (48, 40), (48, 40)];
    let colours = [0xff0000ffu32, 0x00000000, 0x0000ffff, 0x00000000];
    let radii = [20.0f32, 28.0, 32.0, 6.0];
    let kids: Vec<TargetId> = sizes.iter().zip(colours).map(|(&(w, h), c)| flat_surface(&mut context, w, h, c)).collect();
    let jobs: Vec<SurfaceFilter> = kids.iter().zip(radii).map(|(&target, r)| SurfaceFilter { target, filter: blur(r) }).collect();
    let set = context.filter_surfaces(&jobs).expect("filter");
    let parent = parent(&mut context);
    let at = |i: usize| (4.0 + 56.0 * (i % 4) as f32, 10.0);
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let (x, y) = at(i);
        context.draw_filtered_surface(parent, set, i, &quad(x, y, w as f32, h as f32, 0.0, 1.0)).expect("draw");
    }
    context.release_backdrops(set).expect("release");
    for kid in kids {
        context.destroy_target(kid).expect("destroy");
    }
    let pixels = finish(&mut context, parent);
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let (x0, y0) = (at(i).0 as u32, at(i).1 as u32);
        // Every pixel of the surface, its first and last column and row included.
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let got = px(x, y);
                let want: [u8; 4] = match colours[i] {
                    0xff0000ff => [255, 0, 0, 255],
                    0x0000ffff => [0, 0, 255, 255],
                    _ => [0x20, 0x30, 0x40, 255],
                };
                assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2), "surface {i} at ({x}, {y}): {got:?}, wanted {want:?}");
            }
        }
    }
}
