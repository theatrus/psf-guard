// Presents the finished picture: Seiza's compositor leaves it in the
// working space, and this pass maps it into the surface's primaries with
// Seiza's display mapping, `to_display`.

struct Present {
    // The working space to the surface's primaries.
    to_display: DisplayMapping,
    // x: 1 when clipped pixels are marked, 2 when what is above SDR white
    // is, 3 when what is out of gamut is.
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
    // The turn the picture is read through. x, y: the cosine and sine of
    // the angle. z: cell pixels per surface pixel. w: 1 when the picture
    // is turned, and `finished` holds one upright cell for each pane.
    turn: vec4f,
    // For a turned picture, per pane: x, y, the middle of the pane's
    // layout in surface pixels; z, w, the middle of its cell in `finished`.
    cells: array<vec4f, 8>,
    // The crop frame in each pane: left, top, right and bottom in surface
    // pixels, not cut off at the pane's edges.
    frames: array<vec4f, 8>,
    // x: 1 when the crop frame is drawn. y: how bright the picture outside
    // the frame is. z: a line's width in surface pixels. w: how many of
    // `guides` are in use.
    frame: vec4f,
    // Guide lines inside the frame, each from x, y to z, w as shares of the
    // frame's width and height.
    guides: array<vec4f, 64>,
    // For a surface that takes linear light: the display's linear
    // primaries to the surface's, by columns, times the surface value of
    // SDR white. The first column's w is 1 for such a surface.
    to_surface: array<vec4f, 3>,
    // While out-of-gamut pixels are marked: linear working-space light to
    // linear light in the picture's color space, by columns.
    to_output: array<vec4f, 3>,
}

@group(0) @binding(0) var<uniform> present: Present;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var finished: texture_2d<f32>;

// How close to its pane's peak a value is clipped to white, as a share of
// the peak, and how close to 0 it is clipped to black: as the histogram
// counts them.
const CLIPPED: f32 = 1.0 / 1024.0;

// How far below 0 a channel may fall, as a share of the pixel's brightest
// channel, and the pixel still count as in gamut: rounding, not a color the
// space lacks.
const OUT_OF_GAMUT: f32 = 1.0 / 512.0;
// The darkest light whose gamut is marked. Below it the noise of the sky
// has colors no space holds, but too dark to see.
const GAMUT_FLOOR: f32 = 1.0 / 2048.0;

@vertex
fn present_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn present_fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let shown = present_color(position);
    if present.to_surface[0].w < 0.5 {
        return shown;
    }
    // The surface takes linear light: off the display's curve, then into
    // the surface's primaries at the display's SDR white.
    let light = vec3f(
        display_decode(shown.r),
        display_decode(shown.g),
        display_decode(shown.b),
    );
    let to_surface = mat3x3f(
        present.to_surface[0].xyz,
        present.to_surface[1].xyz,
        present.to_surface[2].xyz,
    );
    return vec4f(to_surface * light, 1.0);
}

// The color at a surface position on the display's curve, where 1 is SDR
// white.
fn present_color(position: vec4f) -> vec4f {
    // Nothing goes past the pane's peak: SDR white unless HDR Tone lifts it.
    let pane = pane_at(position.xy);
    var peak = present.display.w;
    if pane >= 0 {
        peak = present.peaks[pane / 4][pane % 4];
    }
    var picture = picture_at(position.xy, pane);
    // Outside the crop frame there is nothing of a turned picture, and a
    // dimmed picture while a person sets the crop. An upright picture that
    // is not being cropped was cut off at its crop when it was drawn.
    let framed = pane >= 0 && (present.turn.w > 0.5 || present.frame.x > 0.5);
    if framed && !inside(position.xy, present.frames[pane]) {
        picture *= select(0.0, present.frame.y, present.frame.x > 0.5);
    }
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
    // Out of gamut, when it is asked for: green where the picture's color
    // space lacks a pixel's color, yellow where the screen lacks it and the
    // picture's space holds it, and the rest gray and dim.
    if present.display.x > 2.5 && pane >= 0 && inside(position.xy, present.pictures[pane]) {
        let light = vec3f(
            display_decode(max(color.r, 0.0)),
            display_decode(max(color.g, 0.0)),
            display_decode(max(color.b, 0.0)),
        );
        if max(light.r, max(light.g, light.b)) > GAMUT_FLOOR {
            let to_output = mat3x3f(
                present.to_output[0].xyz,
                present.to_output[1].xyz,
                present.to_output[2].xyz,
            );
            if out_of_gamut(to_output * light) {
                return vec4f(0.15, 1.0, 0.35, 1.0);
            }
            if out_of_gamut(present.to_display.matrix * light) {
                return vec4f(1.0, 0.85, 0.1, 1.0);
            }
        }
        let gray = dot(min(shown, vec3f(1.0)), present.to_display.weights.xyz);
        return vec4f(vec3f(0.08 + 0.42 * gray), 1.0);
    }
    if present.display.x > 1.5 && pane >= 0 && inside(position.xy, present.pictures[pane]) {
        // What is above SDR white, when that is asked for: amber just
        // above white to magenta at the pane's peak, and the rest gray and
        // dim.
        let brightest = max(picture.r, max(picture.g, picture.b));
        if brightest > 1.0 {
            let into = clamp((brightest - 1.0) / max(peak - 1.0, 1.0e-6), 0.0, 1.0);
            return vec4f(mix(vec3f(1.0, 0.62, 0.0), vec3f(1.0, 0.1, 0.85), into), 1.0);
        }
        let gray = dot(min(shown, vec3f(1.0)), present.to_display.weights.xyz);
        return vec4f(vec3f(0.08 + 0.42 * gray), 1.0);
    }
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
    if present.frame.x > 0.5 && pane >= 0 {
        shown = with_frame_marks(shown, position.xy, present.frames[pane]);
    }
    return vec4f(shown, 1.0);
}

// The finished picture at a surface position in `pane`. An upright picture
// is read pixel for pixel. A turned one is read from the pane's cell, where
// the compositor drew it upright: the position's offset from the middle of
// the pane, turned back by the angle, is its offset from the middle of the
// cell.
fn picture_at(position: vec2f, pane: i32) -> vec3f {
    if present.turn.w < 0.5 {
        return textureLoad(finished, vec2i(position), 0).rgb;
    }
    if pane < 0 {
        return vec3f(0.0);
    }
    let cell = present.cells[pane];
    let offset = position - cell.xy;
    let upright = vec2f(
        offset.x * present.turn.x + offset.y * present.turn.y,
        offset.y * present.turn.x - offset.x * present.turn.y,
    );
    let at = cell.zw + upright * present.turn.z;
    let size = vec2f(textureDimensions(finished));
    return textureSampleLevel(finished, linear_sampler, at / size, 0.0).rgb;
}

// How far `position` is from the line from `a` to `b`.
fn line_distance(position: vec2f, a: vec2f, b: vec2f) -> f32 {
    let along = b - a;
    let share = clamp(dot(position - a, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
    return distance(position, a + along * share);
}

// `shown` with the crop frame drawn over it: the frame's edge, a handle at
// each corner and the middle of each side, and the guide lines inside it.
// Each is white over a dark line a little wider, so it shows on a bright
// picture and on a dark one.
fn with_frame_marks(shown: vec3f, position: vec2f, rect: vec4f) -> vec3f {
    let line = present.frame.z;
    let middle = (rect.xy + rect.zw) / 2.0;
    let half = (rect.zw - rect.xy) / 2.0;
    // The distance to the frame's edge, negative inside.
    let from_edge = abs(position - middle) - half;
    let edge = abs(length(max(from_edge, vec2f(0.0))) + min(max(from_edge.x, from_edge.y), 0.0));
    // The handles: squares on the edge.
    var handle = 1e9;
    for (var index = 0; index < 9; index++) {
        if index == 4 {
            continue;
        }
        let at = middle + half * vec2f(f32(index % 3) - 1.0, f32(index / 3) - 1.0);
        let away = abs(position - at);
        handle = min(handle, max(away.x, away.y));
    }
    // The guides, inside the frame only.
    var guide = 1e9;
    if all(from_edge < vec2f(0.0)) {
        let count = i32(present.frame.w);
        let size = rect.zw - rect.xy;
        for (var index = 0; index < count; index++) {
            let ends = present.guides[index];
            guide = min(
                guide,
                line_distance(position, rect.xy + ends.xy * size, rect.xy + ends.zw * size),
            );
        }
    }
    let grip = 4.0 * line;
    // Dark first, then white over it.
    let dark = max(
        max(coverage(edge, line * 1.5), coverage(guide, line * 1.25) * 0.6),
        coverage(handle, grip + line),
    );
    let white = max(
        max(coverage(edge, line * 0.5) * 0.95, coverage(guide, line * 0.5) * 0.6),
        coverage(handle, grip),
    );
    return mix(mix(shown, vec3f(0.0), dark * 0.55), vec3f(1.0), white);
}

// How much of a pixel `away` from a line's middle the line covers, for a
// line that reaches `reach` each side: 1 inside it, fading over one pixel.
fn coverage(away: f32, reach: f32) -> f32 {
    return clamp(reach + 0.5 - away, 0.0, 1.0);
}

// Whether linear `light` in some space's primaries has a channel below 0:
// a color the space lacks.
fn out_of_gamut(light: vec3f) -> bool {
    let brightest = max(light.r, max(light.g, light.b));
    return min(light.r, min(light.g, light.b)) < -OUT_OF_GAMUT * brightest;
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
            let value = picture_at(near, pane_at(near));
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
