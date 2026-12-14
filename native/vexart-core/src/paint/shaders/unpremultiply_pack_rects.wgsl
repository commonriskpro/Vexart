// unpremultiply_pack_rects.wgsl
// GPU compute shader: read several rectangles of a premultiplied RGBA target, convert them to
// straight-alpha RGBA and pack them, one after the other and without row padding, into one
// contiguous output buffer, in one dispatch.
//
//
// The target is read in 16x16 tiles, as the full-frame pass does, because a texture is stored
// in small 2D blocks and a row-by-row walk would fetch each block once per row. Workgroup g
// handles tile g - rects[r].tile_start of the rectangle r that owns it (found by binary search
// over the rectangles' first tile; the search is uniform across the workgroup), and thread
// (lx, ly) one pixel of the tile. Rectangle r occupies output pixels
// [rects[r].start, rects[r].start + w * h), stored row by row, so a tile's pixels land in
// 16 short runs.

struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    // First output pixel of the rectangle: the pixels of the rectangles before it.
    start: u32,
    // First tile of the rectangle: the tiles of the rectangles before it.
    tile_start: u32,
    tiles_per_row: u32,
    pad: u32,
}

struct Params {
    // Number of rectangles.
    count: u32,
    // Total tiles (the sum of the rectangles' tile counts).
    tiles: u32,
    pad0: u32,
    pad1: u32,
}

@group(0) @binding(0) var t_input: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> output_buffer: array<u32>;
@group(0) @binding(2) var<storage, read> rects: array<Rect>;
@group(0) @binding(3) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn cs_main(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    // Workgroups are laid out in rows of `groups.x`: one dispatch dimension is limited to
    // 65535 groups, which a large target exceeds.
    let tile = group.y * groups.x + group.x;
    if (tile >= params.tiles) {
        return;
    }

    // Last rectangle whose first tile is at or before `tile`.
    var lo = 0u;
    var hi = params.count;
    while (hi - lo > 1u) {
        let mid = (lo + hi) / 2u;
        if (rects[mid].tile_start <= tile) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let rect = rects[lo];
    let within = tile - rect.tile_start;
    let px = (within % rect.tiles_per_row) * 16u + local.x;
    let py = (within / rect.tiles_per_row) * 16u + local.y;
    if (px >= rect.w || py >= rect.h) {
        return;
    }
    let coord = vec2<i32>(i32(rect.x + px), i32(rect.y + py));
    let i = rect.start + py * rect.w + px;

    let pixel = textureLoad(t_input, coord, 0);
    let a = pixel.a;
    let rgb = select(
        vec3<f32>(0.0),
        clamp(pixel.rgb / max(a, 0.000001), vec3<f32>(0.0), vec3<f32>(1.0)),
        a > 0.000001,
    );

    let r = u32(clamp(rgb.r * 255.0 + 0.5, 0.0, 255.0));
    let g = u32(clamp(rgb.g * 255.0 + 0.5, 0.0, 255.0));
    let b = u32(clamp(rgb.b * 255.0 + 0.5, 0.0, 255.0));
    let a_u32 = u32(clamp(a * 255.0 + 0.5, 0.0, 255.0));

    output_buffer[i] = r | (g << 8u) | (b << 16u) | (a_u32 << 24u);
}
