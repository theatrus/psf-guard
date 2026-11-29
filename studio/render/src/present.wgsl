// Presents the finished picture: Seiza's compositor leaves it in the
// working space, and this pass maps it into the surface's primaries with
// Seiza's display mapping, `to_display`.

struct Present {
    // The working space to the surface's primaries.
    to_display: DisplayMapping,
    // x: 1 when clipped pixels are marked.
    // y: 1 when the surface takes values above SDR white (EDR).
    // z: how many of `panes` are in use. w: the peak outside them.
    display: vec4f,
    // Each pane's scissor: x, y, width and height in surface pixels.
    panes: array<vec4f, 8>,
    // Each pane's peak, four to an entry.
    peaks: array<vec4f, 2>,
    // The part of each pane's scissor its picture covers: left, top, right
    // and bottom in surface pixels.
    pictures: array<vec4f, 8>,
}

@group(0) @binding(0) var<uniform> present: Present;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var finished: texture_2d<f32>;

// How close to its pane's peak a value is clipped to white, as a share of
// the peak, and how close to 0 it is clipped to black: as the histogram
// counts them.
const CLIPPED: f32 = 1.0 / 1024.0;

@vertex
fn present_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn present_fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    // Nothing goes past the pane's peak: SDR white unless HDR Tone lifts it.
    let pane = pane_at(position.xy);
    var peak = present.display.w;
    if pane >= 0 {
        peak = present.peaks[pane / 4][pane % 4];
    }
    let picture = textureLoad(finished, vec2i(position.xy), 0).rgb;
    let color = min(picture, vec3f(peak));
    var shown = to_display(color, present.to_display);
    // Only an EDR surface shows values above SDR white; the extended sRGB
    // curve the picture is on is the one it reads.
    if present.display.y < 0.5 {
        shown = min(shown, vec3f(1.0));
    }
    // Clipping, when it is asked for, inside the picture: red where a
    // channel is at the peak, blue where every channel is at black, and
    // the rest gray and dim, so the two colors are the only ones there.
    if present.display.x > 0.5 && pane >= 0 && inside(position.xy, present.pictures[pane]) {
        if white_near(position.xy, present.pictures[pane], peak) {
            return vec4f(1.0, 0.08, 0.08, 1.0);
        }
        if max(picture.r, max(picture.g, picture.b)) <= CLIPPED {
            return vec4f(0.05, 0.35, 1.0, 1.0);
        }
        let gray = dot(min(shown, vec3f(1.0)), present.to_display.weights.xyz);
        return vec4f(vec3f(0.08 + 0.42 * gray), 1.0);
    }
    return vec4f(shown, 1.0);
}

// Whether `position` is inside `rect`: left, top, right and bottom.
fn inside(position: vec2f, rect: vec4f) -> bool {
    return all(position >= rect.xy) && all(position < rect.zw);
}

// Whether the pixel at `position`, or one of the eight around it inside
// `rect`, has a channel at `peak`. A mark is one pixel wider than what is
// clipped, so a single clipped pixel shows as three by three.
fn white_near(position: vec2f, rect: vec4f, peak: f32) -> bool {
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let near = position + vec2f(f32(dx), f32(dy));
            if !inside(near, rect) {
                continue;
            }
            let value = textureLoad(finished, vec2i(near), 0).rgb;
            if max(value.r, max(value.g, value.b)) >= peak * (1.0 - CLIPPED) {
                return true;
            }
        }
    }
    return false;
}

// Which pane `position` is in, or -1 for none.
fn pane_at(position: vec2f) -> i32 {
    let count = i32(present.display.z);
    for (var index = 0; index < count; index++) {
        let rect = present.panes[index];
        if all(position >= rect.xy) && all(position < rect.xy + rect.zw) {
            return index;
        }
    }
    return -1;
}
