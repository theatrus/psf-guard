//! The canvas: Seiza's GPU compositor drawing a picture from the tiles in
//! view, then a present pass that applies the display transform.
//!
//! What a picture is and how it is drawn belong to Seiza
//! (`seiza_compose::gpu`), whose CPU render is the reference an export uses.
//! This file chooses and uploads tiles, lays panes out on the surface,
//! presents the finished picture, and samples it for the stretches resolved
//! from it.

use crate::plan::{plan_frame, plan_sampling, ViewTiles, SAMPLING_TILES_HELD};
use crate::present::{GpuTurn, Presented, Presenter};
use crate::synth::{TileKey, TILE};
use crate::tiles::{GpuTile, TileCache, TileProducer};
use crate::{Pyramid, TileSamples, TileSource};
use bytemuck::{Pod, Zeroable};
use seiza_compose::gpu::{
    DisplayMapping, DrawArea, GpuCompositor, GpuScene, GpuTargets, GpuView, TileDraw,
};
use seiza_compose::picture::Segment;
pub use seiza_compose::space::{Intent, OutputSpace, Proof, WorkingSpace};
use std::sync::Arc;
use std::time::Instant;

/// The compositor's finished picture: float, so the working space's range
/// reaches the present pass and the sampling unclipped.
const FINISHED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The most input tiles one draw reads.
const MAX_TILE_DRAWS: usize = 4096;

/// Where the document sits in the surface.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// The document pixel at the center of the surface.
    pub center: [f64; 2],
    /// Surface pixels per document pixel.
    pub zoom: f64,
}

/// One pane of the canvas: a picture packed for the GPU, and where it is
/// drawn.
pub struct Pane<'a> {
    pub scene: &'a GpuScene,
    /// Changes whenever the scene's tables or masks do, so a pane drawn
    /// again unchanged is not uploaded again. `None` uploads every frame.
    pub version: Option<u64>,
    /// Where the pane's picture is laid out in the surface: x, y, width and
    /// height in pixels. The view's center is at its middle.
    pub viewport: [u32; 4],
    /// The part of the surface the pane draws to. It is the viewport for a
    /// pane of its own, and a part of it for one side of a wipe.
    pub scissor: [u32; 4],
    /// The brightest value the pane's picture shows, its
    /// `seiza_compose::picture::Picture::peak`: 1 for SDR. The present pass
    /// clips the pane's values there.
    pub peak: f32,
}

/// The most panes whose peaks the present pass keeps apart. A surface with
/// more clips every pane at the brightest of their peaks.
const PRESENT_PANES: usize = 8;

pub struct Frame<'a> {
    /// Where the document sits in each pane. The panes share it, so they
    /// pan and zoom together.
    pub view: View,
    /// The panes, each with a viewport of the same size. At least one.
    pub panes: &'a [Pane<'a>],
    /// Strokes shown over the image: a stroke being drawn.
    pub overlay: &'a [Segment],
    /// How strongly the overlay shows, from 0 to 1.
    pub overlay_strength: f32,
    /// The part of the document the picture keeps, as left, top, right and
    /// bottom in document pixels. Nothing outside it is drawn. `None` keeps
    /// the whole document.
    pub crop: Option<[f32; 4]>,
    /// Whether clipped pixels are marked: the picture is drawn gray and
    /// dim, a pixel with a channel at its pane's peak red, and a pixel with
    /// every channel at black blue.
    pub show_clipping: bool,
    /// Whether the pixels brighter than SDR white are marked: the picture
    /// is drawn gray and dim, and a pixel with a channel above white in a
    /// color that goes from amber just above white to magenta at its
    /// pane's peak. Clipping is drawn in its place when both are on.
    pub show_hdr_range: bool,
    /// The picture's color space while out-of-gamut pixels are marked: the
    /// picture is drawn gray and dim, a pixel outside this space in green,
    /// and a pixel inside it but outside the screen's gamut in yellow.
    /// Clipping and HDR range are drawn in its place when they are on.
    pub show_gamut: Option<OutputSpace>,
    /// The file the picture is soft proofed as: the picture is drawn in
    /// the colors that file will have, as the screen shows them.
    pub proof: Option<Proof>,
    /// How a color outside the screen's gamut is brought inside it.
    pub screen_intent: Intent,
    /// How far the picture is turned on the surface, in degrees clockwise
    /// about the view's center: a rotated crop's angle. The crop is then
    /// upright on the surface and the picture is turned under it. 0 draws
    /// the picture upright, as a crop with no angle does.
    pub turn: f32,
    /// The crop frame to draw while a person sets it, or `None`. With it,
    /// the whole document is drawn, dimmed outside `crop`, and the frame's
    /// edge, its handles and its guides are drawn over the picture. They
    /// are only on the surface: no picture sampled or previewed has them.
    pub marks: Option<FrameMarks<'a>>,
    /// Whether everything above is as it was for the canvas's last frame.
    /// The main canvas then keeps that frame, without drawing it again,
    /// unless a tile came in for it or the frame is to be captured: a
    /// sampling of the picture that is under way needs the render thread
    /// to come round, not the canvas drawn each time it does.
    pub still: bool,
    /// A picture the canvas shows in place of the document's, or `None`.
    /// The document's tiles are still asked for, so a sampling of the
    /// picture that is under way carries on.
    pub slide: Option<Slide<'a>>,
}

/// A picture a canvas shows in place of the document's: a video's frame.
/// It is shown as large as fits the surface, in the middle of it.
#[derive(Clone, Copy)]
pub struct Slide<'a> {
    /// The picture's width and height, in pixels.
    pub size: (u32, u32),
    pub pixels: SlidePixels<'a>,
    /// A number that differs for every picture: a slide of the number the
    /// canvas showed last is not uploaded again.
    pub version: u64,
    /// The primaries the pixels are in. They are on the sRGB curve.
    pub space: WorkingSpace,
    /// The brightest value the pixels hold: 1, SDR white, unless the
    /// picture is HDR.
    pub peak: f32,
    /// The color of the surface around the picture: red, green and blue
    /// as the pixels are.
    pub around: [f32; 3],
}

/// A slide's pixels, row by row from the top: red, green, blue and alpha.
#[derive(Clone, Copy)]
pub enum SlidePixels<'a> {
    /// 8 bits each, from black to SDR white.
    Rgba8(&'a [u8]),
    /// The bits of half floats, where 1 is SDR white and an HDR picture's
    /// highlights rise above it.
    Half(&'a [u16]),
}

/// Where a picture of `picture` pixels is shown on a surface of `surface`
/// pixels: as large as fits, in the middle. x, y, width and height.
fn fitted(surface: (u32, u32), picture: (u32, u32)) -> [u32; 4] {
    let surface = (surface.0.max(1), surface.1.max(1));
    let (across, down) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let scale = (f64::from(surface.0) / across).min(f64::from(surface.1) / down);
    let width = ((across * scale).round() as u32).clamp(1, surface.0);
    let height = ((down * scale).round() as u32).clamp(1, surface.1);
    [
        (surface.0 - width) / 2,
        (surface.1 - height) / 2,
        width,
        height,
    ]
}

/// What draws a slide into a canvas's finished picture.
struct SlideParts {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl SlideParts {
    fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slide"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("slide"),
            source: wgpu::ShaderSource::Wgsl(SLIDE_SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slide"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("slide"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("slide_vertex"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("slide_fragment"),
                targets: &[Some(target.into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { layout, pipeline }
    }
}

const SLIDE_SHADER: &str = include_str!("slide.wgsl");

/// The slide a canvas holds on the GPU.
struct SlideTexture {
    texture: wgpu::Texture,
    inputs: wgpu::BindGroup,
    size: (u32, u32),
    /// Whether the texture holds half floats.
    half: bool,
    /// The [`Slide::version`] of the pixels it holds.
    version: Option<u64>,
}

/// What is drawn over the picture while a person sets the crop.
#[derive(Clone, Copy)]
pub struct FrameMarks<'a> {
    /// Guide lines inside the frame, each from one point to another as
    /// shares of the frame's width and height: 0 is its left or top edge
    /// and 1 its right or bottom edge. At most [`crate::MAX_GUIDES`] are
    /// drawn.
    pub guides: &'a [[f32; 4]],
    /// How wide a line is drawn, in surface pixels.
    pub line: f32,
}

/// How bright the picture outside the crop frame is drawn while a person
/// sets the crop, as a share of its brightness.
const OUTSIDE_FRAME: f32 = 0.25;

/// The pixels between two panes.
const PANE_GAP: u32 = 2;

/// Where pane `index` of `count` is in a surface when the panes are a grid
/// of one size: x, y, width and height in pixels. Up to three panes are one
/// row; more are two rows.
pub fn pane_rect(index: usize, count: usize, surface: (u32, u32)) -> [u32; 4] {
    let count = count.max(1);
    let rows = if count > 3 { 2 } else { 1 };
    let columns = count.div_ceil(rows) as u32;
    let rows = rows as u32;
    let width = (surface.0.saturating_sub(PANE_GAP * (columns - 1)) / columns).max(1);
    let height = (surface.1.saturating_sub(PANE_GAP * (rows - 1)) / rows).max(1);
    let (column, row) = (index as u32 % columns, index as u32 / columns);
    let x = (column * (width + PANE_GAP)).min(surface.0.saturating_sub(1));
    let y = (row * (height + PANE_GAP)).min(surface.1.saturating_sub(1));
    [x, y, width.min(surface.0 - x), height.min(surface.1 - y)]
}

/// A rectangle kept inside a surface, so it is a valid viewport or scissor.
fn within_surface(rect: [u32; 4], surface: (u32, u32)) -> [u32; 4] {
    let x = rect[0].min(surface.0.saturating_sub(1));
    let y = rect[1].min(surface.1.saturating_sub(1));
    [
        x,
        y,
        rect[2].clamp(1, surface.0 - x),
        rect[3].clamp(1, surface.1 - y),
    ]
}

/// The part of `scissor` a pane's picture covers: left, top, right and
/// bottom in surface pixels, all 0 when the picture is outside it. The
/// picture is `crop` (left, top, right and bottom in document pixels), or
/// the whole `document` (its width and height), laid out by `view` about
/// the middle of `viewport` and turned by `turn` degrees.
fn picture_on_surface(
    document: [u32; 2],
    crop: Option<[f32; 4]>,
    view: View,
    turn: f32,
    viewport: [u32; 4],
    scissor: [u32; 4],
) -> [f32; 4] {
    let [left, top, right, bottom] =
        crate::turn::frame_on_surface(document, crop, view, turn, viewport);
    let kept = [
        left.max(f64::from(scissor[0])),
        top.max(f64::from(scissor[1])),
        right.min(f64::from(scissor[0] + scissor[2])),
        bottom.min(f64::from(scissor[1] + scissor[3])),
    ];
    if kept[0] >= kept[2] || kept[1] >= kept[3] {
        return [0.0; 4];
    }
    kept.map(|value| value as f32)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// Time spent waiting for the surface's next texture.
    pub acquire_ms: f32,
    /// Time spent choosing tiles, uploading, encoding and submitting.
    pub encode_ms: f32,
    pub level: u8,
    pub tiles_drawn: u32,
    /// Visible tiles drawn from a coarser level because theirs is not loaded.
    pub tiles_coarse: u32,
    /// Visible tiles with nothing to draw at any level.
    pub tiles_blank: u32,
    pub tiles_uploaded: u32,
    pub tiles_in_flight: u32,
    /// Tiles the view asked for that are not loaded yet: the visible
    /// tiles, their coarser fallback and the ring past the view's edge.
    pub tiles_loading_for_view: u32,
    /// Tiles each sampling of the picture waits for, by [`ProbeSlot`].
    pub tiles_loading_for_samplings: [u32; 4],
    /// Tiles the preview waits for.
    pub tiles_loading_for_preview: u32,
    pub cache_tiles: u32,
    pub cache_bytes: u64,
    /// Whether the canvas kept its last frame, and nothing was drawn or
    /// presented: see [`Frame::still`].
    pub kept: bool,
}

/// What the canvas presents to: the surface's format and color space, and
/// the transform from the document's working space to that target.
pub struct Output {
    /// The surface format to use when the surface offers it.
    pub format: Option<wgpu::TextureFormat>,
    /// The color space to set on the surface when the surface offers it.
    pub color_space: wgpu::SurfaceColorSpace,
    /// The working space the picture is composed in.
    pub working: WorkingSpace,
    /// The primaries of the surface's color space: the display transform
    /// maps the picture into them.
    pub display: WorkingSpace,
    /// Whether presenting waits for the display's refresh.
    pub vsync: bool,
    /// Whether the canvas holds its tiles as 32-bit floats where the GPU
    /// can filter them: twice the memory of half floats, and every sample
    /// as the store has it.
    pub float_tiles: bool,
    /// Whether a half-float surface takes linear light in sRGB's primaries
    /// where 1 is 80 nits (scRGB), as a Windows swap chain does. The
    /// present pass then converts `display`'s primaries to sRGB's, which
    /// keeps the colors outside sRGB as values below 0 and above 1.
    pub linear_surface: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            format: None,
            color_space: wgpu::SurfaceColorSpace::Auto,
            working: WorkingSpace::Srgb,
            display: WorkingSpace::Srgb,
            vsync: true,
            float_tiles: false,
            linear_surface: false,
        }
    }
}

/// What the present pass reads besides the finished picture.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PresentUniform {
    /// Linear working-space RGB to linear target RGB, as a std140
    /// `mat3x3f`.
    to_display: DisplayMapping,
    /// x: 1 when clipped pixels are marked, 2 when what is above SDR white
    /// is, 3 when what is out of gamut is.
    /// y: 1 when the surface takes values above SDR white (EDR).
    /// z: how many of `panes` are in use. w: the peak outside them.
    display: [f32; 4],
    /// Each pane's scissor: x, y, width and height in surface pixels.
    panes: [[f32; 4]; PRESENT_PANES],
    /// Each pane's peak, four to an entry.
    peaks: [[f32; 4]; PRESENT_PANES / 4],
    /// The part of each pane's scissor the picture covers: left, top,
    /// right and bottom in surface pixels. Only a pixel inside it can be
    /// clipped to black; the surface around the picture is not.
    pictures: [[f32; 4]; PRESENT_PANES],
    /// The turn the picture is read through. x and y: the cosine and sine
    /// of the angle. z: cell pixels per surface pixel. w: 1 when the
    /// picture is turned, and the finished picture holds one upright cell
    /// for each pane.
    turn: [f32; 4],
    /// For a turned picture, per pane: x and y, the middle of the pane's
    /// layout in surface pixels; z and w, the middle of its cell in the
    /// finished picture.
    cells: [[f32; 4]; PRESENT_PANES],
    /// The crop frame in each pane: left, top, right and bottom in surface
    /// pixels, not cut off at the pane's edges.
    frames: [[f32; 4]; PRESENT_PANES],
    /// x: 1 when the crop frame is drawn. y: how bright the picture
    /// outside the frame is. z: a line's width in surface pixels. w: how
    /// many of `guides` are in use.
    frame: [f32; 4],
    /// Guide lines inside the frame, each from x, y to z, w as shares of
    /// the frame's width and height.
    guides: [[f32; 4]; crate::turn::MAX_GUIDES],
    /// For a surface that takes linear light (scRGB): the display's linear
    /// primaries to the surface's, by columns, times the surface value of
    /// the display's SDR white. The first column's w is 1 for such a
    /// surface and 0 for one that takes values on the display's curve.
    to_surface: [[f32; 4]; 3],
    /// While out-of-gamut pixels are marked: linear working-space light to
    /// linear light in the picture's color space, by columns.
    to_output: [[f32; 4]; 3],
}

/// The matrix from linear light in `working` to linear light in `space`,
/// by columns, as the present pass reads it.
fn to_output(working: WorkingSpace, space: OutputSpace) -> [[f32; 4]; 3] {
    let (from, to) = (space.from_xyz(), working.to_xyz());
    let mut columns = [[0.0; 4]; 3];
    for (column, out) in columns.iter_mut().enumerate() {
        for (row, value) in out.iter_mut().take(3).enumerate() {
            *value = (0..3).map(|at| from[row][at] * to[at][column]).sum();
        }
    }
    columns
}

/// A surface that takes linear light in sRGB's primaries, where 1 is 80
/// nits (scRGB), as a Windows HDR swap chain does.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LinearSurface {
    /// The space the picture is composed in.
    working: WorkingSpace,
    /// The primaries the display transform maps the picture into.
    display: WorkingSpace,
    /// The surface value of the display's SDR white: its SDR white level
    /// over 80 nits.
    white: f32,
}

impl LinearSurface {
    /// The uniform's `to_surface`.
    fn to_surface(self) -> [[f32; 4]; 3] {
        let rows = self.display.matrix_to(WorkingSpace::Srgb);
        let mut columns = [[0.0; 4]; 3];
        for (column, out) in columns.iter_mut().enumerate() {
            for row in 0..3 {
                out[row] = rows[row][column] * self.white;
            }
        }
        columns[0][3] = 1.0;
        columns
    }

    /// A surface color as the display's curve has it, where 1 is SDR
    /// white: what a surface that takes encoded values would hold.
    fn encoded(self, surface: [f32; 3]) -> [f32; 3] {
        let rows = WorkingSpace::Srgb.matrix_to(self.display);
        std::array::from_fn(|row| {
            let light = (0..3)
                .map(|column| rows[row][column] * surface[column])
                .sum::<f32>()
                / self.white;
            if light <= 0.003_130_8 {
                12.92 * light.max(0.0)
            } else {
                1.055 * light.powf(1.0 / 2.4) - 0.055
            }
        })
    }
}

/// The compositor's textures for a turned picture, with one square cell
/// for each pane side by side, and the present pass's inputs that read
/// them.
struct TurnedTargets {
    targets: GpuTargets,
    inputs: wgpu::BindGroup,
    size: (u32, u32),
}

/// One input tile chosen for a draw: the tile whose textures are read, and
/// the rectangle drawn from them.
#[derive(Clone, Copy, Debug)]
struct ChosenTile {
    source: TileKey,
    rect: [f32; 4],
    uv_rect: [f32; 4],
}

/// What the last frame drew, for [`Renderer::offscreen_frame_ms`].
#[derive(Default)]
struct LastFrame {
    scene: Option<GpuScene>,
    /// The first pane's version, so an unchanged scene is not copied again.
    version: Option<u64>,
    view: Option<View>,
    tiles: Vec<ChosenTile>,
    overlay: Vec<Segment>,
    overlay_strength: f32,
}

/// Which of the renderer's canvases a call is about: the main window's, or
/// the second window's while one is open. Both draw the same document from
/// the same tiles; each has its own view, panes, size and display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasId {
    Main,
    Second,
}

impl CanvasId {
    fn index(self) -> usize {
        match self {
            Self::Main => 0,
            Self::Second => 1,
        }
    }
}

/// What every canvas's present pass is made from.
struct PresentParts {
    adapter: wgpu::Adapter,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
}

/// One canvas: what is drawn for one window. The compositor draws its
/// panes into `targets`, the present pass draws them through the display
/// transform into `front`, and the canvas's present thread copies `front`
/// to the window's surface.
struct Screen {
    /// The surface's format, color space and size. A canvas with no
    /// surface, whose frames are captured for the host to draw, has them
    /// too.
    config: wgpu::SurfaceConfiguration,
    /// The surface and its thread, for a canvas that has a surface.
    presenter: Option<Presenter>,
    /// The compositor's textures, the size of the surface.
    targets: GpuTargets,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    /// The present uniform's display transform; each frame adds its panes.
    base: PresentUniform,
    /// The finished picture, the uniform and the display curves, for the
    /// present pass. Made again with the targets.
    inputs: wgpu::BindGroup,
    /// The targets a turned picture is drawn into, while one is shown.
    turned: Option<TurnedTargets>,
    offers: String,
    /// The frame as the display is given it, the size of the surface.
    front: wgpu::Texture,
    /// Changes when `front` is another texture.
    front_generation: u64,
    /// The tiles the canvas's last frame asked for, so a frame of the
    /// other canvas keeps them.
    tiles: ViewTiles,
    /// The `front_generation` of the front the last frame was drawn into,
    /// or `u64::MAX` before any frame: a new front has nothing to keep.
    drawn_front: u64,
    /// The [`Slide::version`] of the slide the front shows, or `None`
    /// while it shows the document.
    front_slide: Option<u64>,
    /// The slide's texture, once one was shown.
    slide: Option<SlideTexture>,
    /// Set to copy the next frame into `captured`.
    capture_next: bool,
    /// The last captured frame.
    captured: Option<Captured>,
    /// Set for a surface that takes linear light.
    linear: Option<LinearSurface>,
    /// The primaries the canvas maps the picture into.
    display: WorkingSpace,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    compositor: GpuCompositor,
    present: PresentParts,
    /// What draws a slide, made when the first one is shown.
    slides: Option<SlideParts>,
    /// The canvases, by [`CanvasId`]. The main one is always there.
    screens: [Option<Screen>; 2],
    /// The primaries the main canvas maps the picture into: the display's
    /// gamut, as far as the canvas shows it ([`Self::display_space`]).
    display: WorkingSpace,
    /// The working space the picture is composed in.
    working: WorkingSpace,
    /// Called after a canvas's frame is presented.
    presented: Presented,
    /// Held while this thread submits work to the GPU, so no surface is
    /// configured meanwhile: see [`GpuTurn`].
    turn: GpuTurn,
    cache: TileCache,
    /// The most bytes of tiles kept on the GPU.
    cache_budget_bytes: u64,
    producer: TileProducer,
    /// The document drawn, kept to make its tiles again at another
    /// precision.
    source: Arc<dyn TileSource>,
    /// Whether the tiles are 32-bit floats on the GPU.
    float_tiles: bool,
    /// The threads that compute tiles.
    workers: usize,
    /// The document's size and levels.
    pyramid: Pyramid,
    frame: u64,
    /// The most tiles uploaded in one frame. Each is 4 MB.
    pub uploads_per_frame: u32,
    last: LastFrame,
    /// The samplings of the picture under way, one per [`ProbeSlot`].
    probes: [Option<PictureProbe>; 4],
    /// The tiles each sampling holds in the cache: those of the patches it
    /// reads next. The ones not loaded are asked for after the view's.
    probe_held: [Vec<TileKey>; 4],
    /// A small picture of the whole document under way.
    preview: Option<PreviewRender>,
    /// The tiles the preview holds in the cache until it is drawn. The
    /// ones not loaded are asked for after the view's.
    preview_held: Vec<TileKey>,
    /// The tiles the last frame asked for, so a preview drawn while the
    /// window shows nothing keeps them when it asks for its own.
    last_wanted: Vec<TileKey>,
}

/// Which of three samplings of the picture a call is about, so a host can
/// sample three scenes at once: the combined picture, the final one, and
/// the pixels under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeSlot {
    First,
    Second,
    Third,
    /// The picture up to a Pixel math step, read whole to measure the
    /// step's result.
    Fourth,
}

impl ProbeSlot {
    fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
            Self::Third => 2,
            Self::Fourth => 3,
        }
    }
}

/// How far [`Renderer::sample_picture`] has got.
#[derive(Clone, Debug, PartialEq)]
pub enum Sampled {
    /// Some patches still wait for their tiles.
    Pending { done: usize, of: usize },
    /// The picture's samples, red, green and blue interleaved, patch after
    /// patch.
    Ready(Vec<f32>),
    /// The sampling stopped: the GPU did not return the patches drawn,
    /// for the reason given. Calls with the same `id` draw nothing more
    /// and give this again; a new `id` starts a new sampling.
    Failed(String),
}

/// How far [`Renderer::preview_picture`] has got.
#[derive(Clone, Debug, PartialEq)]
pub enum Previewed {
    /// Its tiles are being computed, or the GPU is drawing it.
    Pending,
    /// The picture, `width` by `height`, red, green and blue interleaved, in
    /// the working space. A pixel nothing covers is 0.
    Ready {
        width: u32,
        height: u32,
        rgb: Vec<f32>,
    },
}

/// A preview being drawn: its size and, once drawn, the copy being read.
struct PreviewRender {
    id: u64,
    width: u32,
    height: u32,
    targets: GpuTargets,
    reading: Option<PreviewReading>,
}

struct PreviewReading {
    buffer: wgpu::Buffer,
    mapped: Arc<std::sync::Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>,
    row_bytes: u32,
}

/// Marks a preview's scene version, apart from the samplings' and the
/// canvas panes'.
const PREVIEW_VERSION: u64 = 1 << 62;

/// A frame copied from the surface, as the display was given it.
#[derive(Clone, Debug)]
pub struct Captured {
    pub width: u32,
    pub height: u32,
    pub pixels: CapturedPixels,
}

impl Captured {
    /// Puts a frame copied from a linear surface on the display's curve,
    /// where 1 is SDR white, as a frame of every other surface is.
    fn encode(&mut self, surface: LinearSurface) {
        let CapturedPixels::Rgba16Float(halves) = &mut self.pixels else {
            return;
        };
        for pixel in halves.as_chunks_mut::<4>().0 {
            let linear = std::array::from_fn(|i| half::f16::from_bits(pixel[i]).to_f32());
            for (half, value) in pixel.iter_mut().zip(surface.encoded(linear)) {
                *half = half::f16::from_f32(value).to_bits();
            }
        }
    }
}

/// A captured frame's samples, in the surface's own format.
#[derive(Clone, Debug)]
pub enum CapturedPixels {
    /// Blue, green, red and alpha bytes of an 8-bit surface.
    Bgra8(Vec<u8>),
    /// Red, green, blue and alpha halves of an extended surface: values on
    /// the display's curve, above 1 where the picture is brighter than SDR
    /// white.
    Rgba16Float(Vec<u16>),
}

impl Captured {
    /// The frame's red, green and blue as bytes, over `region` (x, y,
    /// width, height, kept within the frame), with a half-float frame's
    /// values divided by `divide` first so values above SDR white can be
    /// seen, and every `step`-th pixel kept.
    pub fn rgb8(&self, region: [u32; 4], divide: f32, step: u32) -> (u32, u32, Vec<u8>) {
        let x0 = region[0].min(self.width.saturating_sub(1));
        let y0 = region[1].min(self.height.saturating_sub(1));
        let width = region[2].clamp(1, self.width - x0);
        let height = region[3].clamp(1, self.height - y0);
        let step = step.max(1);
        let (out_width, out_height) = (width.div_ceil(step), height.div_ceil(step));
        let mut out = Vec::with_capacity((out_width * out_height * 3) as usize);
        let divide = if divide > 0.0 { divide } else { 1.0 };
        for y in (y0..y0 + height).step_by(step as usize) {
            for x in (x0..x0 + width).step_by(step as usize) {
                let at = (y * self.width + x) as usize * 4;
                match &self.pixels {
                    CapturedPixels::Bgra8(bytes) => {
                        out.extend([bytes[at + 2], bytes[at + 1], bytes[at]]);
                    }
                    CapturedPixels::Rgba16Float(halves) => {
                        out.extend(halves[at..at + 3].iter().map(|bits| {
                            let value = half::f16::from_bits(*bits).to_f32() / divide;
                            (value.clamp(0.0, 1.0) * 255.0).round() as u8
                        }));
                    }
                }
            }
        }
        (out_width, out_height, out)
    }

    /// The largest value of a half-float frame over `region`: how far above
    /// SDR white the brightest pixel is drawn. 1 for an 8-bit frame.
    pub fn brightest(&self, region: [u32; 4]) -> f32 {
        let CapturedPixels::Rgba16Float(halves) = &self.pixels else {
            return 1.0;
        };
        let mut brightest = 0.0_f32;
        let x1 = (region[0] + region[2]).min(self.width);
        let y1 = (region[1] + region[3]).min(self.height);
        for y in region[1].min(y1)..y1 {
            for x in region[0].min(x1)..x1 {
                let at = (y * self.width + x) as usize * 4;
                for bits in &halves[at..at + 3] {
                    brightest = brightest.max(half::f16::from_bits(*bits).to_f32());
                }
            }
        }
        brightest
    }
}

/// A sampling of the picture: the patches read so far, and the targets the
/// patches are drawn into.
struct PictureProbe {
    id: u64,
    size: u32,
    samples: Vec<Option<Vec<f32>>>,
    targets: GpuTargets,
    /// Patches drawn and copied out, while the GPU finishes them.
    reading: Option<ProbeReading>,
    readbacks: Readbacks,
}

/// How many times in a row the GPU may fail to return a sampling's patches
/// before the sampling stops. A failed readback is drawn again, which
/// recovers from a failure that does not last.
const READBACK_ATTEMPTS: u32 = 3;

/// How long the GPU may take to return the patches of one readback.
const READBACK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The readbacks of one sampling that failed, so a GPU that never returns
/// the patches does not have them drawn again for ever.
#[derive(Default)]
struct Readbacks {
    failed_in_a_row: u32,
    /// Why the sampling stopped, once it has.
    stopped: Option<String>,
}

impl Readbacks {
    /// Notes that a readback returned its patches.
    fn returned(&mut self) {
        self.failed_in_a_row = 0;
    }

    /// Notes that a readback failed for `reason`. The sampling stops after
    /// [`READBACK_ATTEMPTS`] failures in a row.
    fn failed(&mut self, reason: &str) {
        self.failed_in_a_row += 1;
        if self.failed_in_a_row >= READBACK_ATTEMPTS {
            self.stopped = Some(format!(
                "the GPU did not return the patches drawn, {READBACK_ATTEMPTS} times in a row ({reason})"
            ));
        }
    }
}

/// Patches copied into a buffer that is being mapped for reading. The
/// render thread draws on and takes the samples once the buffer is mapped,
/// so it never waits for the GPU.
struct ProbeReading {
    buffer: wgpu::Buffer,
    /// The patch each part of the buffer holds, in order.
    drawn: Vec<usize>,
    /// Set once the buffer is mapped, or failed to map.
    mapped: Arc<std::sync::Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>,
    /// When the GPU was asked to map the buffer.
    asked: std::time::Instant,
    row_bytes: u32,
    patch_bytes: u64,
}

/// The patches one call of [`Renderer::sample_picture`] draws, at most, so a
/// frame is not held up.
const PROBE_PATCHES_PER_CALL: usize = 8;
/// Marks a sampling's scene version, so it differs from the canvas panes'
/// versions, which count up from 0.
const PROBE_VERSION: u64 = 1 << 63;

/// Takes the samples of the patches `reading` copied out, from its mapped
/// buffer, into `probe`.
fn take_patches(probe: &mut PictureProbe, reading: &ProbeReading, size: u32) {
    {
        let Ok(mapped) = reading.buffer.slice(..).get_mapped_range() else {
            return;
        };
        let patch_bytes = reading.patch_bytes as usize;
        for (place, index) in reading.drawn.iter().enumerate() {
            let Some(slot) = probe.samples.get_mut(*index) else {
                continue;
            };
            let start = place * patch_bytes;
            let patch = &mapped[start..start + patch_bytes];
            let mut samples = Vec::with_capacity(size as usize * size as usize * 3);
            for row in patch.chunks(reading.row_bytes as usize) {
                let pixels: &[u16] = bytemuck::cast_slice(&row[..size as usize * 8]);
                for pixel in pixels.as_chunks::<4>().0 {
                    samples.extend(
                        pixel[..3]
                            .iter()
                            .map(|bits| half::f16::from_bits(*bits).to_f32()),
                    );
                }
            }
            *slot = Some(samples);
        }
    }
    reading.buffer.unmap();
}

/// How a preview of `rect` (left, top, right, bottom in document pixels)
/// fits in `long_side` pixels: the zoom, the image's width and height, and
/// the pyramid level its tiles come from, as the canvas would choose for a
/// view at that zoom. A region smaller than the preview is drawn at full
/// size, not enlarged.
fn preview_fit(rect: [f64; 4], long_side: u32, max_level: u8) -> (f64, u32, u32, u8) {
    let (width, height) = ((rect[2] - rect[0]).max(1.0), (rect[3] - rect[1]).max(1.0));
    let zoom = (f64::from(long_side.max(1)) / width.max(height)).min(1.0);
    let level = ((1.0 / zoom).log2().floor().clamp(0.0, f64::from(max_level))) as u8;
    (
        zoom,
        ((width * zoom).round() as u32).max(1),
        ((height * zoom).round() as u32).max(1),
        level,
    )
}

/// A drawn preview's red, green and blue from its mapped buffer, as
/// floats; a pixel nothing covers is 0.
fn read_preview(reading: &PreviewReading, width: u32, height: u32) -> Vec<f32> {
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    let Ok(mapped) = reading.buffer.slice(..).get_mapped_range() else {
        return vec![0.0; width as usize * height as usize * 3];
    };
    for row in mapped
        .chunks(reading.row_bytes as usize)
        .take(height as usize)
    {
        let pixels: &[u16] = bytemuck::cast_slice(&row[..width as usize * 8]);
        for pixel in pixels.as_chunks::<4>().0 {
            rgb.extend(pixel[..3].iter().map(|bits| {
                let value = half::f16::from_bits(*bits).to_f32();
                if value.is_finite() {
                    value
                } else {
                    0.0
                }
            }));
        }
    }
    rgb
}

impl Screen {
    /// A canvas presenting to `surface`, or captured when there is none.
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        compositor: &GpuCompositor,
        parts: &PresentParts,
        surface: Option<wgpu::Surface<'static>>,
        output: &Output,
        (presented, turn): (Presented, GpuTurn),
    ) -> Self {
        let (format, color_space, surface_offers) = if let Some(surface) = &surface {
            let capabilities = surface.get_capabilities(&parts.adapter);
            // The present pass writes display-referred values.
            let format = output
                .format
                .filter(|format| capabilities.formats.contains(format))
                .or_else(|| {
                    capabilities
                        .formats
                        .iter()
                        .copied()
                        .find(|format| !format.has_srgb_suffix())
                })
                .unwrap_or(capabilities.formats[0]);
            let color_space = output
                .color_space
                .to_color_spaces()
                .filter(|wanted| capabilities.color_spaces(format).contains(*wanted))
                .map_or(wgpu::SurfaceColorSpace::Auto, |_| output.color_space);
            let offers = format!(
                "formats {:?}; color spaces for {format:?}: {:?}",
                capabilities.formats,
                capabilities.color_spaces(format)
            );
            (format, color_space, offers)
        } else {
            (
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::SurfaceColorSpace::Auto,
                "sRGB image in GPUI".into(),
            )
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            // The host gives the size with `resize` once it has laid out.
            width: 1,
            height: 1,
            present_mode: if output.vsync {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            },
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
            color_space,
        };
        if let Some(surface) = &surface {
            surface.configure(device, &config);
        }

        let targets = compositor.targets(config.width, config.height);
        let present_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present"),
            layout: Some(&parts.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &parts.shader,
                entry_point: Some("present_vertex"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &parts.shader,
                entry_point: Some("present_fragment"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        // An extended surface takes values above SDR white (EDR).
        // A half-float surface whose color space was left to the backend
        // is linear where the backend offers that space for it, as
        // DirectX 12 does.
        let linear = (surface.is_some()
            && (color_space == wgpu::SurfaceColorSpace::ExtendedSrgbLinear
                || (color_space == wgpu::SurfaceColorSpace::Auto
                    && format == wgpu::TextureFormat::Rgba16Float
                    && output.linear_surface)))
            .then_some(LinearSurface {
                working: output.working,
                display: output.display,
                white: 1.0,
            });
        let extended = if linear.is_some()
            || matches!(
                color_space,
                wgpu::SurfaceColorSpace::ExtendedSrgb | wgpu::SurfaceColorSpace::ExtendedDisplayP3
            ) {
            1.0
        } else {
            0.0
        };
        let uniform = PresentUniform {
            to_display: DisplayMapping::new(output.working, output.display),
            display: [0.0, extended, 0.0, 1.0],
            to_surface: linear.map_or([[0.0; 4]; 3], LinearSurface::to_surface),
            ..PresentUniform::zeroed()
        };
        let present_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("present"),
            size: size_of::<PresentUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&present_uniform, 0, bytemuck::bytes_of(&uniform));
        let inputs = present_bind_group(
            device,
            &parts.layout,
            &present_uniform,
            &parts.sampler,
            targets.finished_view(),
        );

        let front = front_texture(device, &config);
        let presenter = surface.map(|surface| {
            Presenter::start(
                device.clone(),
                queue.clone(),
                surface,
                config.clone(),
                (presented, turn),
            )
        });
        Self {
            config,
            presenter,
            targets,
            pipeline: present_pipeline,
            uniform: present_uniform,
            base: uniform,
            inputs,
            turned: None,
            offers: surface_offers,
            front,
            front_generation: 0,
            tiles: ViewTiles::default(),
            drawn_front: u64::MAX,
            front_slide: None,
            slide: None,
            capture_next: false,
            captured: None,
            linear,
            display: output.display,
        }
    }

    fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    fn resize(
        &mut self,
        device: &wgpu::Device,
        compositor: &GpuCompositor,
        parts: &PresentParts,
        width: u32,
        height: u32,
    ) {
        // No texture may be larger than the device allows.
        let largest = device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, largest), height.clamp(1, largest));
        if (width, height) == self.size() {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        // The present thread sets its surface to the size of each front.
        self.front = front_texture(device, &self.config);
        self.front_generation += 1;
        self.targets = compositor.targets(width, height);
        self.inputs = present_bind_group(
            device,
            &parts.layout,
            &self.uniform,
            &parts.sampler,
            self.targets.finished_view(),
        );
    }

    /// The present pass: the finished picture through the display
    /// transform, over the whole of `target`.
    fn present(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        turned: bool,
    ) {
        // A turned picture is read from its cells.
        let inputs = match &self.turned {
            Some(cells) if turned => &cells.inputs,
            _ => &self.inputs,
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, inputs, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Makes the targets a turned picture is drawn into, `size` across and
    /// down, unless they are that size already.
    fn turned_targets(
        &mut self,
        device: &wgpu::Device,
        compositor: &GpuCompositor,
        parts: &PresentParts,
        size: (u32, u32),
    ) {
        if self
            .turned
            .as_ref()
            .is_some_and(|turned| turned.size == size)
        {
            return;
        }
        let targets = compositor.targets(size.0, size.1);
        let inputs = present_bind_group(
            device,
            &parts.layout,
            &self.uniform,
            &parts.sampler,
            targets.finished_view(),
        );
        self.turned = Some(TurnedTargets {
            targets,
            inputs,
            size,
        });
    }

    /// A texture of the surface's size and format that can be drawn to.
    fn surface_sized(&self, device: &wgpu::Device, label: &str) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: self.config.width,
                height: self.config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }
}

/// A canvas's front: a texture of the surface's size and format that the
/// present pass draws to, the present thread reads and a capture copies.
fn front_texture(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("front"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

impl Renderer {
    /// A renderer of `source` whose main canvas presents to `surface`, or
    /// is captured when there is none. `presented` is called after a
    /// canvas's frame is presented, or could not be: a host's render
    /// thread waits for it before it draws that canvas again.
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
        cache_budget_bytes: u64,
        workers: usize,
        source: Arc<dyn TileSource>,
        output: Output,
        presented: Presented,
    ) -> Result<Self, String> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface.as_ref(),
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
            .map_err(|error| format!("no GPU adapter: {error}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("studio canvas"),
                required_features: adapter.features() & wgpu::Features::FLOAT32_FILTERABLE,
                // The adapter's own limits: the default caps a texture at
                // 8192 pixels, which a window across two large displays
                // passes.
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|error| format!("no GPU device: {error}"))?;

        let mut compositor = GpuCompositor::new(&device, &queue, FINISHED_FORMAT);
        // The canvas redraws as a person edits, so what is smooth is worked
        // out at a part of the drawn size: smoothed masks, and the wide
        // windows of Tone and multiscale steps.
        compositor.draw_coarsely(true);
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("present"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("present"),
            source: wgpu::ShaderSource::Wgsl(present_source().into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("present"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let present = PresentParts {
            adapter,
            layout,
            pipeline_layout,
            shader,
            sampler,
        };
        let turn = GpuTurn::default();
        let main = Screen::new(
            &device,
            &queue,
            &compositor,
            &present,
            surface,
            &output,
            (presented.clone(), turn.clone()),
        );

        let pyramid = source.pyramid();
        let bands = source.bands().max(1);
        // 32-bit tiles are sampled with a linear filter, which not every
        // GPU does for that format.
        let float_tiles = output.float_tiles
            && device
                .features()
                .contains(wgpu::Features::FLOAT32_FILTERABLE);
        let mut cache = TileCache::new(cache_budget_bytes, bands, float_tiles);
        load_coarsest(
            &mut cache,
            &device,
            &queue,
            compositor.tile_layout(),
            source.as_ref(),
            0,
            float_tiles,
        );
        Ok(Self {
            display: output.display,
            working: output.working,
            device,
            queue,
            compositor,
            present,
            slides: None,
            screens: [Some(main), None],
            presented,
            turn,
            cache,
            cache_budget_bytes,
            producer: TileProducer::new(workers, source.clone(), float_tiles),
            source,
            float_tiles,
            workers,
            pyramid,
            frame: 0,
            uploads_per_frame: 6,
            last: LastFrame::default(),
            probes: [None, None, None, None],
            preview: None,
            preview_held: Vec::new(),
            last_wanted: Vec::new(),
            probe_held: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        })
    }

    /// Draws another document from now on, such as a store that was
    /// prepared again. Every tile of the document before is dropped,
    /// unless the two share their first bands
    /// ([`TileSource::band_ids`]), as a store does with itself once a
    /// plane worked out from it is added: the tiles held then stay, with
    /// those bands' layers copied on the GPU and only the bands after them
    /// read from the new source.
    pub fn replace_source(&mut self, source: Arc<dyn TileSource>) {
        let turn = self.turn.clone();
        let _held = turn.hold();
        // A sampling of the old document's picture is of no use now.
        self.stop_sampling(ProbeSlot::First);
        self.stop_sampling(ProbeSlot::Second);
        self.stop_sampling(ProbeSlot::Third);
        let pyramid = source.pyramid();
        let bands = source.bands().max(1);
        let shared = self
            .source
            .band_ids()
            .iter()
            .zip(source.band_ids())
            .take_while(|(before, now)| **before == *now)
            .count();
        if shared > 0 && pyramid == self.pyramid && self.cache.is_float() == self.float_tiles {
            self.carry_tiles(source.as_ref(), shared);
            self.producer = TileProducer::new(self.workers, source.clone(), self.float_tiles);
            self.source = source;
            self.last = LastFrame::default();
            return;
        }
        let mut cache = TileCache::new(self.cache_budget_bytes, bands, self.float_tiles);
        load_coarsest(
            &mut cache,
            &self.device,
            &self.queue,
            self.compositor.tile_layout(),
            source.as_ref(),
            self.frame,
            self.float_tiles,
        );
        self.cache = cache;
        self.producer = TileProducer::new(self.workers, source.clone(), self.float_tiles);
        self.source = source;
        self.pyramid = pyramid;
        self.last = LastFrame::default();
    }

    /// Moves every tile held to a cache of `source`'s tiles, whose first
    /// `shared` bands are the bands the tiles hold now. The layers after
    /// them are read on a few threads, a batch of tiles at a time, and
    /// each batch's old textures are let go before the next is made, so
    /// the GPU never holds two caches.
    fn carry_tiles(&mut self, source: &dyn TileSource, shared: usize) {
        /// The tiles carried in one batch.
        const BATCH: usize = 8;
        let bands = source.bands().max(1);
        let (tiles, pinned) = self.cache.take_all();
        let mut cache = TileCache::new(self.cache_budget_bytes, bands, self.float_tiles);
        let float = self.float_tiles;
        let mut tiles: Vec<(TileKey, GpuTile)> = tiles.into_iter().collect();
        while !tiles.is_empty() {
            let batch: Vec<(TileKey, GpuTile)> =
                tiles.drain(tiles.len().saturating_sub(BATCH)..).collect();
            // A source with nothing after the shared bands is not read.
            let rest: Vec<TileSamples> = if shared >= bands {
                batch
                    .iter()
                    .map(|_| TileSamples::Half(Vec::new()))
                    .collect()
            } else {
                std::thread::scope(|scope| {
                    let reads: Vec<_> = batch
                        .iter()
                        .map(|(key, _)| scope.spawn(move || source.tile_from(*key, shared, float)))
                        .collect();
                    reads
                        .into_iter()
                        .map(|read| read.join().expect("reading a tile's bands"))
                        .collect()
                })
            };
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            for ((key, before), rest) in batch.iter().zip(&rest) {
                cache.carry(
                    &self.device,
                    &self.queue,
                    self.compositor.tile_layout(),
                    &mut encoder,
                    crate::tiles::CarriedTile {
                        key: *key,
                        before,
                        kept: shared as u32,
                        rest,
                    },
                );
            }
            self.queue.submit([encoder.finish()]);
            drop(batch);
            let _ = self.device.poll(wgpu::PollType::Poll);
        }
        for key in pinned {
            cache.pin(key);
        }
        self.cache = cache;
    }

    /// The main canvas.
    fn main(&self) -> &Screen {
        self.screens[0].as_ref().expect("the main canvas")
    }

    fn screen_mut(&mut self, canvas: CanvasId) -> Option<&mut Screen> {
        self.screens[canvas.index()].as_mut()
    }

    /// The main canvas's size in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.main().size()
    }

    /// Whether `canvas` presents to a surface that shows values above SDR
    /// white.
    pub fn shows_extended(&self, canvas: CanvasId) -> bool {
        self.screens[canvas.index()]
            .as_ref()
            .is_some_and(|screen| screen.presenter.is_some() && screen.base.display[1] > 0.5)
    }

    /// What the platform reports of the display `window` is on, read
    /// through this renderer's adapter. `window` is a surface made from
    /// the window itself: a surface made from a composition handle has no
    /// display of its own to ask.
    pub fn display_hdr_info(&self, window: &wgpu::Surface<'_>) -> wgpu::DisplayHdrInfo {
        window.display_hdr_info(&self.present.adapter)
    }

    /// Sets what is known of the display for every canvas whose surface
    /// takes linear light. The surface's 1 is 80 nits, so SDR white is
    /// drawn at `sdr_white_nits / 80`. `display` is the primaries the
    /// picture is mapped into before it is written in the surface's own.
    /// Returns whether a canvas changed.
    pub fn set_display(&mut self, sdr_white_nits: f32, display: WorkingSpace) -> bool {
        let white = (sdr_white_nits / 80.0).clamp(0.5, 16.0);
        let mut changed = false;
        if self.screens[0]
            .as_ref()
            .is_some_and(|screen| screen.linear.is_some())
        {
            self.display = display;
        }
        for screen in self.screens.iter_mut().flatten() {
            let Some(linear) = &mut screen.linear else {
                continue;
            };
            if (linear.white - white).abs() > 1.0e-3 || linear.display != display {
                linear.white = white;
                linear.display = display;
                screen.display = display;
                screen.base.to_display = DisplayMapping::new(linear.working, display);
                screen.base.to_surface = linear.to_surface();
                changed = true;
            }
        }
        changed
    }

    /// The primaries the main canvas maps the picture into: Display P3 on
    /// a wide-gamut display the canvas can reach, else sRGB. A color
    /// outside them is shown less saturated.
    pub fn display_space(&self) -> WorkingSpace {
        self.display
    }

    pub fn adapter_summary(&self) -> String {
        let config = &self.main().config;
        format!(
            "{:?} in {:?}, {}x{}",
            config.format, config.color_space, config.width, config.height
        )
    }

    /// Opens the second canvas, on `surface` or captured when there is
    /// none, in place of one already open.
    pub fn open_second(&mut self, surface: Option<wgpu::Surface<'static>>, output: &Output) {
        self.screens[1] = Some(Screen::new(
            &self.device,
            &self.queue,
            &self.compositor,
            &self.present,
            surface,
            output,
            (self.presented.clone(), self.turn.clone()),
        ));
    }

    /// Closes the second canvas. Its tiles are kept no longer than any
    /// other tile no view asks for.
    pub fn close_second(&mut self) {
        self.screens[1] = None;
    }

    /// Whether `canvas` is open.
    pub fn has(&self, canvas: CanvasId) -> bool {
        self.screens[canvas.index()].is_some()
    }

    /// Whether a frame of `canvas` is still to be presented. A host draws
    /// the canvas's next frame once it is not, so frames are drawn at the
    /// display's pace.
    pub fn presenting(&self, canvas: CanvasId) -> bool {
        self.screens[canvas.index()]
            .as_ref()
            .and_then(|screen| screen.presenter.as_ref())
            .is_some_and(Presenter::busy)
    }

    /// Why the last frame of `canvas` was not presented, or `None` when it
    /// was: the surface has no texture while its window is covered.
    pub fn present_error(&self, canvas: CanvasId) -> Option<String> {
        self.screens[canvas.index()]
            .as_ref()?
            .presenter
            .as_ref()?
            .error()
    }

    /// Copies the next frame of `canvas` for [`Self::take_captured`], or
    /// not.
    pub fn capture_next(&mut self, canvas: CanvasId, capture: bool) {
        if let Some(screen) = self.screen_mut(canvas) {
            screen.capture_next = capture;
        }
    }

    /// Whether the next frame of `canvas` is copied.
    pub fn captures_next(&self, canvas: CanvasId) -> bool {
        self.screens[canvas.index()]
            .as_ref()
            .is_some_and(|screen| screen.capture_next)
    }

    /// The last frame of `canvas` that was copied.
    pub fn take_captured(&mut self, canvas: CanvasId) -> Option<Captured> {
        self.screen_mut(canvas)?.captured.take()
    }

    /// Holds the tiles as 32-bit floats from now on, where the GPU filters
    /// that format, or as half floats. The tiles are made again; returns
    /// whether the precision changed.
    pub fn set_float_tiles(&mut self, wanted: bool) -> bool {
        let float_tiles = wanted
            && self
                .device
                .features()
                .contains(wgpu::Features::FLOAT32_FILTERABLE);
        if float_tiles == self.float_tiles {
            return false;
        }
        self.float_tiles = float_tiles;
        self.replace_source(self.source.clone());
        true
    }

    /// Whether the canvas holds its tiles as 32-bit floats.
    pub fn float_tiles(&self) -> bool {
        self.float_tiles
    }

    pub fn surface_offers(&self) -> &str {
        &self.main().offers
    }

    /// Sets the main canvas's size in pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.resize_canvas(CanvasId::Main, width, height);
    }

    /// Sets the size of `canvas` in pixels.
    pub fn resize_canvas(&mut self, canvas: CanvasId, width: u32, height: u32) {
        if let Some(screen) = self.screens[canvas.index()].as_mut() {
            screen.resize(&self.device, &self.compositor, &self.present, width, height);
        }
    }

    /// Draws one frame of the main canvas and hands it to be presented.
    pub fn render(&mut self, frame: &Frame) -> Result<FrameStats, String> {
        self.render_on(CanvasId::Main, frame)
    }

    /// Draws one frame of `canvas` and hands it to be presented.
    pub fn render_on(&mut self, canvas: CanvasId, frame: &Frame) -> Result<FrameStats, String> {
        let turn = self.turn.clone();
        let _held = turn.hold();
        // The canvas is taken out while it is drawn, so the draw has the
        // renderer's tiles and compositor beside it.
        let Some(mut screen) = self.screens[canvas.index()].take() else {
            return Err("the canvas is not open".into());
        };
        let stats = self.draw(&mut screen, canvas, frame);
        self.screens[canvas.index()] = Some(screen);
        Ok(stats)
    }

    fn draw(&mut self, screen: &mut Screen, canvas: CanvasId, frame: &Frame) -> FrameStats {
        self.frame += 1;
        let mut stats = FrameStats::default();
        let _ = self.device.poll(wgpu::PollType::Poll);
        stats.acquire_ms = screen.presenter.as_ref().map_or(0.0, Presenter::acquire_ms);
        let encode_started = Instant::now();

        let surface = screen.size();
        // Every pane's viewport is the size of the first.
        let first_rect = frame
            .panes
            .first()
            .map_or([0, 0, surface.0, surface.1], |pane| {
                within_surface(pane.viewport, surface)
            });
        let (width, height) = (first_rect[2] as f64, first_rect[3] as f64);
        let view = frame.view;
        // A turned picture is read through the present pass's cells, which
        // it has for as many panes as it tells apart.
        let turn = if frame.panes.len() <= PRESENT_PANES {
            frame.turn
        } else {
            0.0
        };
        let turned = turn != 0.0;
        // The compositor cuts an upright picture off at its crop. A turned
        // crop, and a crop being set, are cut off or dimmed by the present
        // pass, which knows where the frame is on the surface.
        let clip = if turned || frame.marks.is_some() {
            None
        } else {
            frame.crop
        };

        // Tiles: upload what the workers finished, then choose what to draw.
        stats.tiles_uploaded = self.upload_finished();

        let level = ((1.0 / view.zoom)
            .log2()
            .floor()
            .clamp(0.0, self.pyramid.max_level() as f64)) as u8;
        stats.level = level;
        let half = crate::turn::visible_half((width, height), view.zoom, turn);
        let visible = [
            view.center[0] - half[0],
            view.center[1] - half[1],
            view.center[0] + half[0],
            view.center[1] + half[1],
        ];
        let visible_keys = keys_in(&self.pyramid, level, visible, 0);
        let fallback_level = (level + 3).min(self.pyramid.max_level());
        let fallback = if fallback_level == level {
            Vec::new()
        } else {
            keys_in(&self.pyramid, fallback_level, visible, 0)
        };
        let mut by_distance = visible_keys.clone();
        by_distance.sort_by(|a, b| {
            center_distance(&self.pyramid, *a, view.center).total_cmp(&center_distance(
                &self.pyramid,
                *b,
                view.center,
            ))
        });
        // One ring of tiles past the edge, so a pan finds them loaded.
        let ring = keys_in(&self.pyramid, level, visible, 1)
            .into_iter()
            .filter(|key| !visible_keys.contains(key))
            .collect();
        // The tiles a sampling of the picture or the preview waits for
        // come after the view's. The ring is loaded only into the room
        // the budget has left: see `plan.rs`.
        // The other canvas's tiles are kept and loaded too, after this
        // one's.
        screen.tiles = ViewTiles {
            fallback,
            visible: by_distance,
            ring,
        };
        let mut asked = screen.tiles.clone();
        if let Some(other) = self.screens.iter().flatten().next() {
            asked.fallback.extend_from_slice(&other.tiles.fallback);
            asked.visible.extend_from_slice(&other.tiles.visible);
            asked.ring.extend_from_slice(&other.tiles.ring);
        }
        let plan = plan_frame(
            &asked,
            [
                &self.probe_held[0],
                &self.probe_held[1],
                &self.probe_held[2],
                &self.probe_held[3],
            ],
            &self.preview_held,
            self.cache.pinned(),
            self.cache.budget_tiles(),
            &|key| self.cache.contains(key),
        );
        stats.tiles_loading_for_view = plan.loading_for_view;
        stats.tiles_loading_for_samplings = plan.loading_for_samplings;
        stats.tiles_loading_for_preview = plan.loading_for_preview;
        self.last_wanted.clone_from(&plan.wanted);
        self.producer.set_wanted(plan.wanted.clone());

        let mut chosen: Vec<ChosenTile> = Vec::with_capacity(visible_keys.len());
        for key in visible_keys.iter().take(MAX_TILE_DRAWS) {
            let mut source = *key;
            while !self.cache.contains(source) {
                match self.pyramid.parent(source) {
                    Some(parent) => source = parent,
                    None => break,
                }
            }
            if self.cache.touch(source, self.frame).is_none() {
                stats.tiles_blank += 1;
                continue;
            }
            if source != *key {
                stats.tiles_coarse += 1;
            }
            if let Some(tile) = chosen_tile(&self.pyramid, *key, source, clip) {
                chosen.push(tile);
            }
        }
        stats.tiles_drawn = chosen.len() as u32;

        // A frame that would be the last one again is not drawn. Its tiles
        // were asked for and touched above, as a drawn frame's are.
        if frame.still
            && canvas == CanvasId::Main
            && screen.presenter.is_some()
            && !screen.capture_next
            && screen.drawn_front == screen.front_generation
            && screen.front_slide == frame.slide.map(|slide| slide.version)
            && stats.tiles_uploaded == 0
            && stats.tiles_coarse == 0
            && stats.tiles_blank == 0
        {
            self.cache.evict(self.frame, &plan);
            stats.kept = true;
            stats.encode_ms = encode_started.elapsed().as_secs_f32() * 1000.0;
            stats.tiles_in_flight = self.producer.in_flight() as u32;
            stats.cache_tiles = self.cache.len() as u32;
            stats.cache_bytes = self.cache.bytes();
            return stats;
        }
        screen.drawn_front = screen.front_generation;
        screen.front_slide = frame.slide.map(|slide| slide.version);

        // A slide takes the document's place: nothing of the panes is
        // drawn, and the present pass reads the slide as one pane.
        let turned = turned && frame.slide.is_none();
        if let Some(slide) = &frame.slide {
            self.draw_slide(screen, slide, frame.screen_intent);
        } else {
            // A turned picture's panes are drawn upright, each into its own
            // cell, and the present pass turns them.
            let cells = turned.then(|| {
                let (side, scale) = crate::turn::cell_side(
                    (first_rect[2], first_rect[3]),
                    frame.panes.len(),
                    self.device.limits().max_texture_dimension_2d,
                );
                screen.turned_targets(
                    &self.device,
                    &self.compositor,
                    &self.present,
                    (side * frame.panes.len().max(1) as u32, side),
                );
                (side, scale)
            });
            if cells.is_none() {
                screen.turned = None;
            }
            for (index, pane) in frame.panes.iter().enumerate() {
                let rect = within_surface(pane.viewport, surface);
                let scissor = within_surface(pane.scissor, surface);
                let draws = tile_draws(&self.cache, &chosen);
                let (targets, zoom, area) = match (cells, &screen.turned) {
                    (Some((side, scale)), Some(turned)) => {
                        let cell = [index as u32 * side, 0, side, side];
                        (
                            &turned.targets,
                            view.zoom * scale,
                            DrawArea {
                                viewport: cell,
                                scissor: cell,
                            },
                        )
                    }
                    _ => (
                        &screen.targets,
                        view.zoom,
                        DrawArea {
                            viewport: rect,
                            scissor,
                        },
                    ),
                };
                self.compositor.draw(
                    pane.scene,
                    pane.version,
                    targets,
                    GpuView {
                        center: view.center,
                        zoom,
                    },
                    area,
                    &draws,
                    frame.overlay,
                    frame.overlay_strength,
                    index == 0,
                );
            }

            // Each pane's values are clipped at its picture's peak.
            let mut uniform = screen.base;
            let brightest = frame
                .panes
                .iter()
                .map(|pane| pane.peak)
                .fold(1.0_f32, f32::max);
            let kept = if frame.panes.len() <= PRESENT_PANES {
                frame.panes.len()
            } else {
                0
            };
            for (index, pane) in frame.panes.iter().take(kept).enumerate() {
                uniform.panes[index] =
                    within_surface(pane.scissor, surface).map(|value| value as f32);
                uniform.peaks[index / 4][index % 4] = pane.peak.max(1.0);
                let viewport = within_surface(pane.viewport, surface);
                let document = [self.pyramid.width, self.pyramid.height];
                uniform.pictures[index] = picture_on_surface(
                    document,
                    frame.crop,
                    frame.view,
                    turn,
                    viewport,
                    within_surface(pane.scissor, surface),
                );
                uniform.frames[index] =
                    crate::turn::frame_on_surface(document, frame.crop, frame.view, turn, viewport)
                        .map(|value| value as f32);
                if let Some((side, _)) = cells {
                    uniform.cells[index] = [
                        viewport[0] as f32 + viewport[2] as f32 / 2.0,
                        viewport[1] as f32 + viewport[3] as f32 / 2.0,
                        (index as u32 * side) as f32 + side as f32 / 2.0,
                        side as f32 / 2.0,
                    ];
                }
            }
            if let Some((_, scale)) = cells {
                let (sin, cos) = crate::turn::sin_cos(turn);
                uniform.turn = [cos as f32, sin as f32, scale as f32, 1.0];
            }
            if let Some(marks) = frame.marks {
                let count = marks.guides.len().min(crate::turn::MAX_GUIDES);
                uniform.frame = [1.0, OUTSIDE_FRAME, marks.line.max(1.0), count as f32];
                uniform.guides[..count].copy_from_slice(&marks.guides[..count]);
            }
            uniform.to_display = DisplayMapping::for_screen(
                self.working,
                screen.display,
                frame.screen_intent,
                frame.proof,
            );
            // 1 marks clipping, 2 marks what is above SDR white, 3 marks what
            // is out of gamut.
            uniform.display[0] = if frame.show_clipping {
                1.0
            } else if frame.show_hdr_range {
                2.0
            } else if let Some(space) = frame.show_gamut {
                uniform.to_output = to_output(self.working, space);
                3.0
            } else {
                0.0
            };
            uniform.display[2] = kept as f32;
            uniform.display[3] = brightest;
            self.queue
                .write_buffer(&screen.uniform, 0, bytemuck::bytes_of(&uniform));
        }

        // The present pass draws the frame into the canvas's front, as the
        // display is given it. An 8-bit front is captured as BGRA bytes, a
        // half-float one as its RGBA halves; another format is not
        // captured. A canvas with no surface is captured every frame, for
        // the host to draw.
        let pixel_bytes = match screen.config.format {
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => Some(4),
            wgpu::TextureFormat::Rgba16Float => Some(8),
            _ => None,
        };
        let capture_requested = std::mem::take(&mut screen.capture_next);
        let captures = (capture_requested || screen.presenter.is_none()) && pixel_bytes.is_some();
        let pixel_bytes = pixel_bytes.unwrap_or(4);
        let (width, height) = screen.size();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let front = screen
            .front
            .create_view(&wgpu::TextureViewDescriptor::default());
        screen.present(&mut encoder, &front, turned);
        let capture = captures.then(|| {
            let row_bytes = (width * pixel_bytes).next_multiple_of(256);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("capture"),
                size: row_bytes as u64 * height as u64,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                screen.front.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row_bytes),
                        rows_per_image: None,
                    },
                },
                screen.front.size(),
            );
            (buffer, row_bytes as usize)
        });
        // The front is whole after this one submission, so the present
        // thread's copy of it never reads half a frame.
        self.queue.submit([encoder.finish()]);
        if let Some(presenter) = &screen.presenter {
            presenter.show(&screen.front, screen.front_generation);
        }
        if let Some((buffer, row_bytes)) = capture {
            buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            if let Ok(mapped) = buffer.slice(..).get_mapped_range() {
                let line = width as usize * pixel_bytes as usize;
                let mut bytes = Vec::with_capacity(line * height as usize);
                for row in mapped.chunks(row_bytes) {
                    bytes.extend_from_slice(&row[..line]);
                }
                let pixels = if pixel_bytes == 8 {
                    CapturedPixels::Rgba16Float(bytemuck::pod_collect_to_vec(&bytes))
                } else {
                    CapturedPixels::Bgra8(bytes)
                };
                let mut captured = Captured {
                    width,
                    height,
                    pixels,
                };
                if let Some(linear) = screen.linear {
                    captured.encode(linear);
                }
                screen.captured = Some(captured);
            }
        }

        // The main canvas's first pane is kept for
        // [`Self::offscreen_frame_ms`]; its scene is copied only when it
        // changed.
        if canvas == CanvasId::Main && frame.slide.is_none() {
            let first = frame.panes.first();
            let kept = first.and_then(|pane| pane.version).is_some()
                && first.map(|pane| pane.version) == Some(self.last.version);
            let scene = if kept {
                self.last.scene.take()
            } else {
                first.map(|pane| pane.scene.clone())
            };
            self.last = LastFrame {
                scene,
                version: first.and_then(|pane| pane.version),
                view: Some(view),
                tiles: chosen,
                overlay: frame.overlay.to_vec(),
                overlay_strength: frame.overlay_strength,
            };
        }
        self.cache.evict(self.frame, &plan);
        stats.encode_ms = encode_started.elapsed().as_secs_f32() * 1000.0;
        stats.tiles_in_flight = self.producer.in_flight() as u32;
        stats.cache_tiles = self.cache.len() as u32;
        stats.cache_bytes = self.cache.bytes();
        stats
    }

    /// Draws `slide` into the canvas's finished picture, fitted inside the
    /// surface, and sets the present pass to read it as one pane.
    fn draw_slide(&mut self, screen: &mut Screen, slide: &Slide, intent: Intent) {
        let parts = self
            .slides
            .get_or_insert_with(|| SlideParts::new(&self.device, screen.targets.finished.format()));
        let (pixels, texel, half): (&[u8], u32, bool) = match slide.pixels {
            SlidePixels::Rgba8(bytes) => (bytes, 4, false),
            SlidePixels::Half(values) => (bytemuck::cast_slice(values), 8, true),
        };
        let size = (slide.size.0.max(1), slide.size.1.max(1));
        if screen
            .slide
            .as_ref()
            .is_none_or(|held| held.size != size || held.half != half)
        {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("slide"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: if half {
                    wgpu::TextureFormat::Rgba16Float
                } else {
                    wgpu::TextureFormat::Rgba8Unorm
                },
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let inputs = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("slide"),
                layout: &parts.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Sampler(&self.present.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                ],
            });
            screen.slide = Some(SlideTexture {
                texture,
                inputs,
                size,
                half,
                version: None,
            });
        }
        let [x, y, width, height] = fitted(screen.size(), size).map(|value| value as f32);
        let held = screen.slide.as_mut().expect("the slide's texture");
        // Pixels that are not the slide's size are not uploaded: the
        // texture keeps what it held.
        if held.version != Some(slide.version)
            && pixels.len() == size.0 as usize * size.1 as usize * texel as usize
        {
            self.queue.write_texture(
                held.texture.as_image_copy(),
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size.0 * texel),
                    rows_per_image: None,
                },
                held.texture.size(),
            );
            held.version = Some(slide.version);
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let [red, green, blue] = slide.around.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("slide"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: screen.targets.finished_view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: red,
                            g: green,
                            b: blue,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_viewport(x, y, width, height, 0.0, 1.0);
            pass.set_pipeline(&parts.pipeline);
            pass.set_bind_group(0, &held.inputs, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);

        // The slide is the one pane, clipped at its own peak.
        let peak = slide.peak.max(1.0);
        let mut uniform = screen.base;
        uniform.panes[0] = [x, y, width, height];
        uniform.peaks[0][0] = peak;
        uniform.pictures[0] = [x, y, x + width, y + height];
        uniform.frames[0] = [x, y, x + width, y + height];
        uniform.to_display = DisplayMapping::for_screen(slide.space, screen.display, intent, None);
        uniform.display[0] = 0.0;
        uniform.display[2] = 1.0;
        uniform.display[3] = peak;
        self.queue
            .write_buffer(&screen.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// Samples the picture `scene` draws, from square patches of `size`
    /// document pixels at full resolution whose top-left corners are
    /// `patches`. A scene with no Finish steps gives the combined picture.
    ///
    /// Full resolution, not a reduced level: a reduced level's samples are
    /// means, so its noise is lower than the image's and a stretch resolved
    /// from it would clip the shadows in the wrong place.
    ///
    /// Each call draws the patches whose tiles are loaded, a few at a time,
    /// and asks for the tiles of the others. Calls with the same `id` carry
    /// on one sampling; a new `id` starts again.
    ///
    /// Patches the GPU does not return are drawn again. After
    /// [`READBACK_ATTEMPTS`] such failures in a row the sampling stops with
    /// [`Sampled::Failed`], and further calls with the same `id` draw
    /// nothing.
    pub fn sample_picture(
        &mut self,
        slot: ProbeSlot,
        id: u64,
        scene: &GpuScene,
        crop: Option<[f32; 4]>,
        patches: &[[u32; 2]],
        size: u32,
    ) -> Sampled {
        let turn = self.turn.clone();
        let _held = turn.hold();
        let size = size.max(1);
        let at = slot.index();
        if self.probes[at]
            .as_ref()
            .is_none_or(|probe| probe.id != id || probe.size != size)
        {
            self.probes[at] = Some(PictureProbe {
                id,
                size,
                samples: vec![None; patches.len()],
                targets: self.compositor.targets(size, size),
                reading: None,
                readbacks: Readbacks::default(),
            });
        }
        let mut probe = self.probes[at].take().expect("a sampling");
        if let Some(why) = probe.readbacks.stopped.clone() {
            self.probes[at] = Some(probe);
            return Sampled::Failed(why);
        }
        probe.samples.resize(patches.len(), None);
        // Patches already drawn are taken once the GPU has finished them;
        // until then nothing more is drawn.
        if let Some(reading) = probe.reading.take() {
            let _ = self.device.poll(wgpu::PollType::Poll);
            let mapped = reading.mapped.lock().expect("probe mapping").take();
            match mapped {
                // The GPU has not answered for too long: the readback has
                // failed, and its buffer is dropped.
                None if reading.asked.elapsed() > READBACK_WAIT => {
                    probe.readbacks.failed(&format!(
                        "no answer within {} seconds",
                        READBACK_WAIT.as_secs()
                    ));
                }
                None => {
                    probe.reading = Some(reading);
                    let done = probe
                        .samples
                        .iter()
                        .filter(|samples| samples.is_some())
                        .count();
                    self.probes[at] = Some(probe);
                    return Sampled::Pending {
                        done,
                        of: patches.len(),
                    };
                }
                Some(Ok(())) => {
                    take_patches(&mut probe, &reading, size);
                    probe.readbacks.returned();
                }
                // A buffer that could not be mapped is drawn again, a few
                // times.
                Some(Err(error)) => probe.readbacks.failed(&error.to_string()),
            }
            if let Some(why) = probe.readbacks.stopped.clone() {
                self.probe_held[at].clear();
                self.probes[at] = Some(probe);
                return Sampled::Failed(why);
            }
        }
        // The patches not read yet, each with its tiles. The sampling holds
        // the tiles of the next few in the cache, so a patch's tiles are
        // all there when it is drawn: see `plan.rs`.
        let unread: Vec<(usize, Vec<TileKey>)> = patches
            .iter()
            .enumerate()
            .filter(|(index, _)| probe.samples[*index].is_none())
            .map(|(index, origin)| {
                let rect = [
                    f64::from(origin[0]),
                    f64::from(origin[1]),
                    f64::from(origin[0] + size),
                    f64::from(origin[1] + size),
                ];
                (index, keys_in(&self.pyramid, 0, rect, 0))
            })
            .collect();
        let plan = plan_sampling(unread.iter().cloned(), SAMPLING_TILES_HELD, &|key| {
            self.cache.contains(key)
        });
        self.probe_held[at] = plan.held;
        // The patches drawn in this call are copied into one buffer, which
        // is mapped while the render thread draws on.
        let row_bytes = (size * 8).next_multiple_of(256);
        let patch_bytes = u64::from(row_bytes) * u64::from(size);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture samples"),
            size: patch_bytes * PROBE_PATCHES_PER_CALL as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut drawn: Vec<usize> = Vec::new();
        for index in plan.ready.into_iter().take(PROBE_PATCHES_PER_CALL) {
            let Some((_, keys)) = unread.iter().find(|(known, _)| *known == index) else {
                continue;
            };
            let origin = patches[index];
            for key in keys {
                self.cache.touch(*key, self.frame);
            }
            let chosen: Vec<ChosenTile> = keys
                .iter()
                .filter_map(|key| chosen_tile(&self.pyramid, *key, *key, crop))
                .collect();
            let half = f64::from(size) / 2.0;
            let whole = [0, 0, size, size];
            let draws = tile_draws(&self.cache, &chosen);
            // The sampling's tables and masks go up once for all its
            // patches; they are the same at every place. The canvas's next
            // frame, of another version, puts its own back.
            self.compositor.draw(
                scene,
                Some(id ^ PROBE_VERSION),
                &probe.targets,
                GpuView {
                    center: [f64::from(origin[0]) + half, f64::from(origin[1]) + half],
                    zoom: 1.0,
                },
                DrawArea {
                    viewport: whole,
                    scissor: whole,
                },
                &draws,
                &[],
                0.0,
                true,
            );
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.copy_texture_to_buffer(
                probe.targets.finished.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: patch_bytes * drawn.len() as u64,
                        bytes_per_row: Some(row_bytes),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit([encoder.finish()]);
            drawn.push(index);
        }
        if !drawn.is_empty() {
            let mapped = Arc::new(std::sync::Mutex::new(None));
            let flag = mapped.clone();
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    *flag.lock().expect("probe mapping") = Some(result);
                });
            let _ = self.device.poll(wgpu::PollType::Poll);
            probe.reading = Some(ProbeReading {
                buffer,
                drawn,
                mapped,
                asked: std::time::Instant::now(),
                row_bytes,
                patch_bytes,
            });
        }
        let done = probe
            .samples
            .iter()
            .filter(|samples| samples.is_some())
            .count();
        let result = if done == patches.len() && probe.reading.is_none() {
            self.probe_held[at].clear();
            Sampled::Ready(probe.samples.iter().flatten().flatten().copied().collect())
        } else {
            Sampled::Pending {
                done,
                of: patches.len(),
            }
        };
        self.probes[at] = Some(probe);
        result
    }

    /// Uploads the tiles the workers finished, as many as a frame may.
    /// Returns how many.
    fn upload_finished(&mut self) -> u32 {
        let mut uploaded = 0;
        while uploaded < self.uploads_per_frame {
            let Some((key, samples)) = self.producer.take_finished() else {
                break;
            };
            self.cache.insert(
                &self.device,
                &self.queue,
                self.compositor.tile_layout(),
                key,
                &samples,
                self.frame,
            );
            self.producer.uploaded(key);
            uploaded += 1;
        }
        uploaded
    }

    /// Draws the picture `scene` draws, the whole of `crop` (or of the
    /// document), into a small image whose long side is `long_side` pixels
    /// at most, and reads it back. It is drawn from the pyramid level the
    /// size calls for, as the canvas draws a fitted view.
    ///
    /// Each call asks for the tiles still missing or takes the image once
    /// the GPU has drawn it; it never waits for the GPU. It works while the
    /// window shows nothing, so a covered window still gets its preview.
    /// Calls with the same `id` carry on one preview; a new `id` starts
    /// again.
    pub fn preview_picture(
        &mut self,
        id: u64,
        scene: &GpuScene,
        crop: Option<[f32; 4]>,
        long_side: u32,
    ) -> Previewed {
        let turn = self.turn.clone();
        let _held = turn.hold();
        let (document_width, document_height) = (
            f64::from(self.pyramid.width),
            f64::from(self.pyramid.height),
        );
        let rect = crop.map_or([0.0, 0.0, document_width, document_height], |crop| {
            [
                f64::from(crop[0]).clamp(0.0, document_width),
                f64::from(crop[1]).clamp(0.0, document_height),
                f64::from(crop[2]).clamp(0.0, document_width),
                f64::from(crop[3]).clamp(0.0, document_height),
            ]
        });
        let (zoom, width, height, level) = preview_fit(rect, long_side, self.pyramid.max_level());
        if self.preview.as_ref().is_none_or(|preview| {
            preview.id != id || (preview.width, preview.height) != (width, height)
        }) {
            self.preview = Some(PreviewRender {
                id,
                width,
                height,
                targets: self.compositor.targets(width, height),
                reading: None,
            });
        }
        let mut preview = self.preview.take().expect("a preview");
        if let Some(reading) = preview.reading.take() {
            let _ = self.device.poll(wgpu::PollType::Poll);
            let mapped = reading.mapped.lock().expect("preview mapping").take();
            match mapped {
                None => {
                    preview.reading = Some(reading);
                    self.preview = Some(preview);
                    return Previewed::Pending;
                }
                Some(Ok(())) => {
                    let rgb = read_preview(&reading, width, height);
                    reading.buffer.unmap();
                    self.preview_held.clear();
                    return Previewed::Ready { width, height, rgb };
                }
                // A buffer that could not be mapped is drawn again.
                Some(Err(_)) => {}
            }
        }
        let keys = keys_in(&self.pyramid, level, rect, 0);
        // The window may show nothing, and then no frame uploads tiles.
        self.upload_finished();
        let missing: Vec<TileKey> = keys
            .iter()
            .filter(|key| !self.cache.contains(**key))
            .copied()
            .collect();
        if !missing.is_empty() {
            let mut wanted = self.last_wanted.clone();
            let more: Vec<TileKey> = missing
                .iter()
                .filter(|key| !wanted.contains(key))
                .copied()
                .collect();
            wanted.extend(more);
            wanted.retain(|key| !self.cache.contains(*key));
            self.producer.set_wanted(wanted);
            // Every tile of the preview stays in the cache until the
            // preview is drawn, the loaded ones too.
            self.preview_held.clone_from(&keys);
            self.preview = Some(preview);
            return Previewed::Pending;
        }
        self.preview_held.clear();
        for key in &keys {
            self.cache.touch(*key, self.frame);
        }
        let chosen: Vec<ChosenTile> = keys
            .iter()
            .filter_map(|key| chosen_tile(&self.pyramid, *key, *key, crop))
            .collect();
        let draws = tile_draws(&self.cache, &chosen);
        let whole = [0, 0, width, height];
        self.compositor.draw(
            scene,
            Some(id ^ PREVIEW_VERSION),
            &preview.targets,
            GpuView {
                center: [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0],
                zoom,
            },
            DrawArea {
                viewport: whole,
                scissor: whole,
            },
            &draws,
            &[],
            0.0,
            true,
        );
        let row_bytes = (width * 8).next_multiple_of(256);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("preview"),
            size: u64::from(row_bytes) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            preview.targets.finished.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let mapped = Arc::new(std::sync::Mutex::new(None));
        let flag = mapped.clone();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                *flag.lock().expect("preview mapping") = Some(result);
            });
        let _ = self.device.poll(wgpu::PollType::Poll);
        preview.reading = Some(PreviewReading {
            buffer,
            mapped,
            row_bytes,
        });
        self.preview = Some(preview);
        Previewed::Pending
    }

    /// Stops a preview: asks for no more of its tiles.
    pub fn stop_preview(&mut self) {
        self.preview = None;
        self.preview_held.clear();
    }

    /// Whether a sampling of the picture is kept for `slot`: one under way,
    /// one that is complete, or one that stopped. Each stays until
    /// [`Self::stop_sampling`], and one under way keeps its next tiles in
    /// the cache until then.
    pub fn is_sampling(&self, slot: ProbeSlot) -> bool {
        self.probes[slot.index()].is_some() || !self.probe_held[slot.index()].is_empty()
    }

    /// Stops a sampling of the picture: forgets the patches read and asks
    /// for no more of its tiles.
    pub fn stop_sampling(&mut self, slot: ProbeSlot) {
        self.probes[slot.index()] = None;
        self.probe_held[slot.index()].clear();
    }

    /// Draws the last frame's first pane again `frames` times over the whole
    /// surface, into a texture of the surface's size, and waits for the GPU
    /// to finish, five times over. Returns the time per frame of the fastest
    /// batch, which is the GPU's cost with no display to wait for. 0 when
    /// no frame has been drawn.
    pub fn offscreen_frame_ms(&mut self, frames: u32) -> f32 {
        let turn = self.turn.clone();
        let _held = turn.hold();
        let (Some(scene), Some(view)) = (self.last.scene.take(), self.last.view) else {
            return 0.0;
        };
        let Some(screen) = self.screens[0].take() else {
            return 0.0;
        };
        let texture = screen.surface_sized(&self.device, "offscreen");
        let target = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (width, height) = screen.size();
        let whole = [0, 0, width, height];
        // Other programs use the GPU too. The fastest of several batches is
        // the one they disturbed least.
        let mut best = f32::INFINITY;
        for _ in 0..5 {
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            let started = Instant::now();
            for _ in 0..frames {
                let draws = tile_draws(&self.cache, &self.last.tiles);
                self.compositor.draw(
                    &scene,
                    None,
                    &screen.targets,
                    GpuView {
                        center: view.center,
                        zoom: view.zoom,
                    },
                    DrawArea {
                        viewport: whole,
                        scissor: whole,
                    },
                    &draws,
                    &self.last.overlay,
                    self.last.overlay_strength,
                    true,
                );
                let mut encoder = self
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                screen.present(&mut encoder, &target, false);
                self.queue.submit([encoder.finish()]);
            }
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            best = best.min(started.elapsed().as_secs_f32() * 1000.0 / frames.max(1) as f32);
        }
        self.last.scene = Some(scene);
        self.screens[0] = Some(screen);
        best
    }

    /// The size and levels of the document being drawn.
    pub fn pyramid(&self) -> Pyramid {
        self.pyramid
    }

    /// The mean time a worker took to compute one tile.
    pub fn mean_tile_ms(&self) -> f32 {
        self.producer.mean_tile_ms()
    }
}

/// Loads every tile of the coarsest level and keeps it, so a view never
/// shows a hole.
fn load_coarsest(
    cache: &mut TileCache,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    source: &dyn TileSource,
    frame: u64,
    float: bool,
) {
    let pyramid = source.pyramid();
    let (across, down) = pyramid.tiles_across(pyramid.max_level());
    for y in 0..down as u16 {
        for x in 0..across as u16 {
            let key = TileKey {
                level: pyramid.max_level(),
                x,
                y,
            };
            let samples = crate::TileSamples::read(source, key, float);
            cache.insert(device, queue, layout, key, &samples, frame);
            cache.pin(key);
        }
    }
}

/// The part of `key`'s rectangle inside the crop, drawn from the textures
/// of `source`, which is `key` or a coarser tile that covers it. `None`
/// when no part of it is inside the crop.
fn chosen_tile(
    pyramid: &Pyramid,
    key: TileKey,
    source: TileKey,
    crop: Option<[f32; 4]>,
) -> Option<ChosenTile> {
    let mut rect = pyramid.doc_rect(key);
    if let Some(crop) = crop {
        rect = [
            rect[0].max(crop[0]),
            rect[1].max(crop[1]),
            rect[2].min(crop[2]),
            rect[3].min(crop[3]),
        ];
        if rect[0] >= rect[2] || rect[1] >= rect[3] {
            return None;
        }
    }
    let span = (TILE << source.level) as f32;
    let origin = [source.x as f32 * span, source.y as f32 * span];
    Some(ChosenTile {
        source,
        rect,
        uv_rect: [
            (rect[0] - origin[0]) / span,
            (rect[1] - origin[1]) / span,
            (rect[2] - origin[0]) / span,
            (rect[3] - origin[1]) / span,
        ],
    })
}

/// The chosen tiles as the compositor draws them. A tile evicted since it
/// was chosen is left out.
fn tile_draws<'a>(cache: &'a TileCache, chosen: &[ChosenTile]) -> Vec<TileDraw<'a>> {
    chosen
        .iter()
        .filter_map(|tile| {
            Some(TileDraw {
                inputs: &cache.get(tile.source)?.bind_group,
                rect: tile.rect,
                uv_rect: tile.uv_rect,
            })
        })
        .collect()
}

fn present_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    finished: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("present"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(finished),
            },
        ],
    })
}

/// The present shader's whole source: Seiza's display mapping, then the
/// pass.
fn present_source() -> String {
    format!(
        "{}\n{}",
        seiza_compose::gpu::DISPLAY_SHADER,
        include_str!("present.wgsl")
    )
}

/// The tiles of `level` that touch `rect`, grown by `ring` tiles on each side.
fn keys_in(pyramid: &Pyramid, level: u8, rect: [f64; 4], ring: i64) -> Vec<TileKey> {
    let span = (TILE << level) as f64;
    let (across, down) = pyramid.tiles_across(level);
    let x0 = ((rect[0] / span).floor() as i64 - ring).max(0);
    let y0 = ((rect[1] / span).floor() as i64 - ring).max(0);
    let x1 = ((rect[2] / span).ceil() as i64 + ring).min(across as i64);
    let y1 = ((rect[3] / span).ceil() as i64 + ring).min(down as i64);
    let mut keys = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            keys.push(TileKey {
                level,
                x: x as u16,
                y: y as u16,
            });
        }
    }
    keys
}

fn center_distance(pyramid: &Pyramid, key: TileKey, center: [f64; 2]) -> f64 {
    let rect = pyramid.doc_rect(key);
    let dx = (rect[0] + rect[2]) as f64 / 2.0 - center[0];
    let dy = (rect[1] + rect[3]) as f64 / 2.0 - center[1];
    dx * dx + dy * dy
}

#[cfg(test)]
mod shader_tests {
    use super::{
        fitted, picture_on_surface, present_source, preview_fit, Readbacks, View,
        READBACK_ATTEMPTS, SLIDE_SHADER,
    };

    /// A sampling whose patches the GPU never returns stops, and says why.
    /// A readback that works in between starts the count again.
    #[test]
    fn a_sampling_stops_after_its_readbacks_fail_in_a_row() {
        let mut readbacks = Readbacks::default();
        for _ in 1..READBACK_ATTEMPTS {
            readbacks.failed("the buffer was not mapped");
            assert_eq!(readbacks.stopped, None);
        }
        readbacks.returned();
        for _ in 1..READBACK_ATTEMPTS {
            readbacks.failed("the buffer was not mapped");
            assert_eq!(readbacks.stopped, None);
        }
        readbacks.failed("the buffer was not mapped");
        assert_eq!(
            readbacks.stopped.as_deref(),
            Some(
                "the GPU did not return the patches drawn, 3 times in a row \
                 (the buffer was not mapped)"
            )
        );
    }

    #[test]
    fn a_picture_covers_the_part_of_its_pane_the_view_puts_it_on() {
        let view = View {
            center: [500.0, 250.0],
            zoom: 0.5,
        };
        // A 1000 by 500 picture at half size, in the middle of an 800 by
        // 600 pane that starts 10 pixels across.
        assert_eq!(
            picture_on_surface(
                [1000, 500],
                None,
                view,
                0.0,
                [10, 0, 800, 600],
                [10, 0, 800, 600]
            ),
            [160.0, 175.0, 660.0, 425.0]
        );
        // A crop keeps its own part, and one side of a wipe cuts it off.
        assert_eq!(
            picture_on_surface(
                [1000, 500],
                Some([200.0, 100.0, 800.0, 400.0]),
                view,
                0.0,
                [10, 0, 800, 600],
                [10, 0, 400, 600]
            ),
            [260.0, 225.0, 410.0, 375.0]
        );
        // A picture panned out of the pane covers none of it.
        let away = View {
            center: [9000.0, 250.0],
            zoom: 0.5,
        };
        assert_eq!(
            picture_on_surface(
                [1000, 500],
                None,
                away,
                0.0,
                [10, 0, 800, 600],
                [10, 0, 800, 600]
            ),
            [0.0; 4]
        );
    }

    /// The present shader parses and validates, so a mistake in it is found
    /// by the tests rather than when the canvas starts. Seiza tests its
    /// compositor's shaders.
    #[test]
    fn a_preview_fits_its_long_side_and_draws_from_the_matching_level() {
        // 6000 by 4000 into 1024: a zoom of about 0.17, so level 2.
        let (zoom, width, height, level) = preview_fit([0.0, 0.0, 6000.0, 4000.0], 1024, 6);
        assert!((zoom - 1024.0 / 6000.0).abs() < 1e-9);
        assert_eq!((width, height, level), (1024, 683, 2));
        // A crop is fitted, not the document.
        let (_, width, height, _) = preview_fit([1000.0, 500.0, 2000.0, 3500.0], 1024, 6);
        assert_eq!((width, height), (341, 1024));
        // A small picture is not enlarged.
        assert_eq!(
            preview_fit([0.0, 0.0, 800.0, 600.0], 1024, 6),
            (1.0, 800, 600, 0)
        );
        // The level stops at the pyramid's coarsest.
        assert_eq!(preview_fit([0.0, 0.0, 100_000.0, 100.0], 1024, 3).3, 3);
    }

    #[test]
    fn a_slide_is_shown_as_large_as_fits_in_the_middle_of_the_surface() {
        // Wider than the surface: bars above and below.
        assert_eq!(fitted((1000, 800), (2000, 1000)), [0, 150, 1000, 500]);
        // Taller: bars at the sides.
        assert_eq!(fitted((1000, 800), (500, 1000)), [300, 0, 400, 800]);
        // The surface's own shape fills it, at any size.
        assert_eq!(fitted((1000, 800), (500, 400)), [0, 0, 1000, 800]);
        // A surface or a picture of no size is one of one pixel.
        assert_eq!(fitted((0, 0), (0, 0)), [0, 0, 1, 1]);
    }

    #[test]
    fn the_slide_shader_compiles() {
        let module = naga::front::wgsl::parse_str(SLIDE_SHADER).expect("the slide shader parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("the slide shader is valid");
    }

    #[test]
    fn the_present_shader_compiles() {
        let source = present_source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }
}

#[cfg(test)]
mod linear_surface_tests {
    use super::{LinearSurface, WorkingSpace};

    fn surface(display: WorkingSpace, white: f32) -> LinearSurface {
        LinearSurface {
            working: WorkingSpace::Rec2020,
            display,
            white,
        }
    }

    /// What the present pass writes for a color on the display's curve.
    fn written(linear: LinearSurface, encoded: [f32; 3]) -> [f32; 3] {
        let columns = linear.to_surface();
        let light = encoded.map(|value: f32| {
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        std::array::from_fn(|row| {
            (0..3)
                .map(|column| columns[column][row] * light[column])
                .sum()
        })
    }

    #[test]
    fn sdr_white_is_written_at_the_displays_white_level() {
        let linear = surface(WorkingSpace::Srgb, 2.5);
        for value in written(linear, [1.0; 3]) {
            assert!((value - 2.5).abs() < 1.0e-4, "{value}");
        }
        assert_eq!(linear.to_surface()[0][3], 1.0);
    }

    #[test]
    fn a_display_p3_primary_is_written_outside_srgb() {
        let red = written(surface(WorkingSpace::DisplayP3, 1.0), [1.0, 0.0, 0.0]);
        assert!(red[0] > 1.0 && red[1] < 0.0 && red[2] < 0.0, "{red:?}");
    }

    #[test]
    fn a_capture_reads_back_the_color_on_the_displays_curve() {
        for display in [WorkingSpace::Srgb, WorkingSpace::DisplayP3] {
            let linear = surface(display, 3.0);
            let color = [0.8, 0.25, 0.05];
            let back = linear.encoded(written(linear, color));
            for (back, color) in back.iter().zip(color) {
                assert!((back - color).abs() < 1.0e-3, "{back} for {color}");
            }
        }
    }
}
