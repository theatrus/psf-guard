// Draws a slide into the compositor's finished picture: a picture a canvas
// shows in place of the document's, such as a video's frame. The pass's
// viewport is where the slide is shown, and the slide fills it.

@group(0) @binding(0) var slide_sampler: sampler;
@group(0) @binding(1) var slide: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4f,
    // The place in the slide, from its top left corner.
    @location(0) at: vec2f,
}

@vertex
fn slide_vertex(@builtin(vertex_index) index: u32) -> Corner {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Corner;
    out.position = vec4f(corner * 2.0 - 1.0, 0.0, 1.0);
    out.at = vec2f(corner.x, 1.0 - corner.y);
    return out;
}

@fragment
fn slide_fragment(corner: Corner) -> @location(0) vec4f {
    return vec4f(textureSampleLevel(slide, slide_sampler, corner.at, 0.0).rgb, 1.0);
}
