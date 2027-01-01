use crate::bench::Bench;
use crate::store_tiles::{BandState, BandStretch, Bands};
use crate::studio_model::{turned, Document, Place, Row, Split, StepKind, Stroke, StrokeMode};
use gpui::{
    actions, prelude::*, px, size, App, Bounds, Context, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point, ScrollDelta, ScrollEvent, Window,
    WindowBounds, WindowOptions,
};

actions!(studio, [Undo, Redo, Quit]);

/// How long the window goes without being drawn while nothing it shows
/// changes: the tick draws it again this often for what
/// [`Studio::shown_mark`] does not watch.
const IDLE_REDRAW: Duration = Duration::from_secs(2);
#[cfg(target_os = "macos")]
use gpui::{rgb, Menu, MenuItem, NativeView};
#[cfg(target_os = "macos")]
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::AnyObject,
};
use psf_studio_render::{
    pane_rect, CanvasId, Frame, FrameMarks, FrameStats, Output, Pane, ProbeSlot, Renderer, Sampled,
    View,
};
pub(crate) use psf_studio_scene::scene::{picture_patches, Scene};
#[cfg(target_os = "macos")]
use raw_window_handle::{
    AppKitDisplayHandle, AppKitWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use seiza_compose::gpu::{GpuInput, GpuScene, MAX_LAYERS};
use seiza_compose::picture::{Picture, Segment};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub struct Options {
    pub bench_output: Option<PathBuf>,
    pub bench_frames: u32,
    pub vsync: bool,
    /// The surface to present to: `srgb8` (the default), `p3-8`, `p3-float`
    /// or `p3-extended`.
    pub output: String,
    /// A tile store to open.
    pub open: Option<PathBuf>,
    /// Whether to draw the generated example in place of a picture. The
    /// benchmark draws it too. Without it, and with no store to open,
    /// Studio opens the picture it had open last, or its start page.
    pub example: bool,
    /// A PSF-Studio document to open with the store, in place of PSF
    /// Guard's default flow over the store's inputs.
    pub document: Option<PathBuf>,
    /// Where the benchmark writes PNG captures of selected frames.
    pub capture_prefix: Option<PathBuf>,
    /// Where to write how far the CPU render of the picture's sampled
    /// patches is from the canvas's, once the canvas has sampled them.
    pub parity_report: Option<PathBuf>,
    /// Whether Studio listens on its control socket, for `psf-studio-mcp`.
    pub control: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            control: true,
            bench_output: None,
            bench_frames: 600,
            vsync: true,
            capture_prefix: None,
            open: None,
            example: false,
            document: None,
            output: String::new(),
            parity_report: None,
        }
    }
}

const PANEL_WIDTH: f32 = 348.0;
const STEPS_WIDTH: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool {
    Pan,
    Brush,
    Heal,
    /// Draws the rectangle the picture keeps.
    Crop,
    /// Draws a region the selected background extraction keeps out.
    Protect,
    /// Draws a gradient of the selected row's painted mask.
    Gradient,
    /// Draws a highlight: a note of where a person is pointing.
    Highlight,
}

/// The pixel math a person is typing: a shared mask's expression, or one
/// channel (`red`, `green` or `blue`) of a Pixel math step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MathField {
    Mask(uuid::Uuid),
    Step(uuid::Uuid, &'static str),
}

/// A Pixel math step's result for the render thread to measure on the GPU:
/// the picture up to the step, with the step's result as computed, read
/// back whole, a few patches at a time.
pub(crate) struct RangeRequest {
    /// What the range is kept by: `Scene::range_key`.
    pub key: u64,
    /// The version of the scene the picture was made from, whose inputs
    /// the picture's are: the render thread measures once it draws scenes
    /// of this version.
    pub version: u64,
    pub picture: seiza_compose::picture::Picture,
    /// The part of the document measured: x, y, width and height.
    pub region: [u32; 4],
}

/// A measuring of a [`RangeRequest`] on the render thread.
struct RangeRun {
    key: u64,
    /// The version of the scene the picture measured was made from.
    version: u64,
    scene: GpuScene,
    patches: Vec<[u32; 2]>,
    size: u32,
    /// The patches read so far.
    read: usize,
    extremes: Option<[f32; 2]>,
}

/// How many patches of a range the GPU draws and returns together.
const RANGE_BATCH: usize = 8;

/// The side of a patch a range is read in, in document pixels.
const RANGE_PATCH: u32 = 512;

/// The measuring of a Pixel math step's result that is under way.
#[derive(Default)]
pub(crate) struct RangeTask {
    /// The range's key.
    pub key: u64,
    /// The version of the scene the picture being measured was made from.
    pub version: u64,
    /// Whether the render thread measures it on the GPU. Otherwise a
    /// thread of its own does on the CPU.
    pub on_gpu: bool,
    /// Set once the range is measured and kept.
    pub done: std::sync::atomic::AtomicBool,
    /// How far the measuring is, in thousandths.
    pub progress: std::sync::atomic::AtomicU32,
}

/// A slider in a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SliderId {
    /// One setting of the selected stretch step, by its place in the list
    /// of that stretch's settings.
    StretchParam(usize),
    /// How much of the picture the map of signal to noise covers.
    SignalMap,
    /// The selected layer's opacity.
    Opacity,
    /// The selected layer's hue.
    Hue,
    /// The selected layer's saturation.
    Saturation,
    /// The selected step's amount.
    Amount,
    /// The selected adjustment layer's amount.
    LayerAmount,
    /// How much the selected layer's or group's stars are reduced.
    StarReduction,
    /// The Star stretch's amount, set from the stars it stretches.
    StarStretch,
    /// The Star stretch's Headroom from, in an HDR picture.
    StarHeadroomFrom,
    /// The Star stretch's Headroom amount, in an HDR picture.
    StarHeadroomAmount,
    /// The Star stretch's Preserve highlights.
    StarPreserveHighlights,
    /// The selected star layer's Catalog color.
    StarCatalogColor,
    /// Where the selected input's stack saturates, for continuum
    /// subtraction.
    SaturationLevel,
    /// One setting of continuum subtraction by color.
    ContinuumColor(crate::studio::tools::ContinuumSetting),
    /// One setting of one processing tool of the selected input, by its
    /// place in the list of the input's tool settings.
    ToolParam(usize),
    /// One setting of the selected Deconvolution step, by its place in the
    /// list of its settings.
    DeconvolutionParam(usize),
    /// The weight of one input in the selected Weighted sum step, by the
    /// input's place in [`psf_studio_core::line_sum::inputs`].
    LineSumWeight(usize),
    /// One setting of the selected Background extraction step's multiscale
    /// model, by its place in
    /// [`psf_studio_core::background_method::SETTINGS`].
    BackgroundParam(usize),
    /// One control of the selected Tone and color step, by its place in
    /// [`seiza_compose::tone::CONTROLS`]; of the selected Color mixer or
    /// Color grading step, by its place in
    /// [`crate::color_steps::controls`]; of the selected Multiscale HDR or
    /// HDR to SDR step, by its place in
    /// [`crate::multiscale_step::controls`]; or of the selected Tone curve
    /// step, as [`crate::tone_curve_step::slider`] counts them.
    FinishParam(usize),
    /// One setting of the narrowband balance, by its place in
    /// [`panes::BALANCE_CONTROLS`].
    BalanceParam(usize),
    /// The picture's HDR headroom.
    Headroom,
    /// Where an HDR picture's stretches continue into the headroom.
    HdrKnee,
    RollOffKnee,
    /// The selected stretch step's sky floor, for a stretch with none of
    /// its own.
    SkyFloor,
    /// How much of a bright core's range the selected stretch step's core
    /// compression takes out.
    CoreAmount,
    /// Where it starts, in noise sigmas above the background.
    CoreThreshold,
    /// The size of the structure it compresses, in pixels.
    CoreScale,
    /// One setting of the view stretch, by its place in the list of that
    /// stretch's settings.
    ViewStretchParam(usize),
    /// A new point of the selected Tone curve. It has no slider: only the
    /// eyedropper sets it, at the brightness of a pixel.
    CurvePoint,
    /// The lowest brightness the selected layer's or step's range mask
    /// selects in full.
    RangeLow,
    /// The highest; the far end selects up to the brightest.
    RangeHigh,
    /// How far beyond its edges the range mask fades.
    RangeFeather,
    /// The selected shared mask's reach.
    Reach,
    /// How far the selected shared mask is smoothed.
    Smoothing,
    /// How far the selected shared mask is grown, or shrunk.
    MaskGrow,
    /// How much of each object the selected mask of catalog objects
    /// covers.
    ObjectSize,
    /// How softly that mask ends.
    ObjectSoftness,
    /// One setting of the video's selected stop, by its place in
    /// [`video::STOP_SLIDERS`].
    VideoStop(usize),
    /// One setting of the steps video's selected key frame, by its place
    /// in [`video::KEY_SLIDERS`].
    VideoKey(usize),
    /// The hue in the middle of the range of color the selected shared
    /// mask selects.
    ColorHue,
    /// How many degrees of hue that range covers.
    ColorWidth,
    /// The least saturation that range selects.
    ColorSaturationLow,
    /// The greatest.
    ColorSaturationHigh,
    /// The least brightness that range selects.
    ColorBrightnessLow,
    /// The greatest.
    ColorBrightnessHigh,
    /// How gradually the mask ends past that range.
    ColorSoftness,
    /// The brush's size on screen.
    BrushSize,
    /// The share of the brush's radius over which its edge fades.
    BrushFeather,
    /// How strongly the mask brush paints.
    BrushOpacity,
    /// How far the picture is turned under the crop frame, apart from
    /// quarter turns.
    CropAngle,
    /// The width of the Crop tool's custom ratio.
    CropRatioWidth,
    /// The height of the Crop tool's custom ratio.
    CropRatioHeight,
    /// How far the selected painted mask's strokes are softened.
    MaskBlur,
    /// The feather of a radial gradient of the selected row's mask, by the
    /// gradient's place in the mask.
    GradientFeather(usize),
    /// The strength of a gradient of the selected row's mask, by the
    /// gradient's place in the mask.
    GradientStrength(usize),
    /// The strength the Gradient tool draws its next gradient with.
    NewGradientStrength,
}

#[derive(Clone, Copy)]
enum Drag {
    Slider(SliderId),
    /// A control point of the selected Tone curve step, by its place in
    /// the curve's points.
    CurvePoint(usize),
    Canvas(Point<Pixels>),
    /// The divider of a wipe.
    Divider,
    /// The left edge of the right pane, which sets its width.
    Panel,
    /// The right edge of the left pane, which sets its width.
    Tree,
    /// The color picker's field, for the layer by its id.
    ColorField(uuid::Uuid),
    /// The video's timeline: the frame under the pointer shows.
    VideoTime,
    /// A stop or key frame on the video's timeline: an edge sets one of
    /// its times, and the block itself changes its place.
    VideoBlock(video_view::BlockDrag),
}

/// What the canvas draws: the view, the band settings and the strokes.
///
/// The UI thread owns one copy and edits it. The render thread keeps its own
/// copy and draws from that, so neither waits for the other.
pub struct CanvasState {
    pub view: View,
    /// One per band, in 0..=1: what the benchmark moves to time a stretch
    /// change. A person's sliders write the document instead.
    pub sliders: [f32; MAX_LAYERS],
    /// The document's size in pixels.
    pub document_size: (u32, u32),
    /// The number of bands in the document.
    pub band_count: usize,
    /// Where each tile channel is on the GPU, for Seiza's compositor.
    pub inputs: Arc<Vec<GpuInput>>,
    /// What the document asks the canvas to draw: one scene per pane, left
    /// to right.
    scenes: Arc<Vec<Scene>>,
    /// For a wipe: where the divider is, as a fraction of the surface's
    /// width. The two scenes then share one pane, the first on its left.
    pub wipe: Option<f32>,
    /// Strokes shown over the image: a stroke being drawn, or the selected
    /// step's mask.
    pub strokes: Vec<Segment>,
    /// Counts the times `strokes` was replaced rather than grown, so the
    /// render thread copies all of it then, and only the new tail while a
    /// stroke is drawn.
    pub strokes_replaced: u64,
    pub surface_size: (u32, u32),
    /// The part of the document the picture keeps, as left, top, right and
    /// bottom in document pixels, or `None` for all of it. With a turn, it
    /// is the crop's frame before the picture is turned.
    pub crop: Option<[f32; 4]>,
    /// How far the picture is turned on the canvas, in degrees clockwise:
    /// the angle of a rotated crop. The view's center is the document
    /// point at the middle of a pane at any angle.
    pub turn: f64,
    /// While a crop is being set: the guide lines drawn inside the frame,
    /// each as shares of its width and height, and how wide a line is
    /// drawn in surface pixels. The canvas then draws the whole picture,
    /// dimmed outside `crop`.
    pub crop_marks: Option<(Arc<Vec<[f32; 4]>>, f32)>,
    fitted: bool,
    /// For the second window's canvas: set to fit the picture to a pane
    /// again when its next scenes come.
    pub refit: bool,
    /// The name of a capture to take on the next frame.
    pub capture: Option<String>,
    /// A capture the control socket asked for, by its number.
    pub control_capture: Option<u64>,
    /// A picture to show in place of the document's: a frame of the
    /// video mode's preview, which the preview thread sets.
    pub slide: Option<Arc<video::SlidePicture>>,
    /// Whether the canvas shows `slide`: set while the video mode's
    /// preview is where the canvas is laid out.
    pub slide_shown: bool,
    /// The size of the place the canvas is laid out in while it shows
    /// `slide`, in pixels. `surface_size` stays the size of the canvas's
    /// own place, so the view of the picture is not changed by the video
    /// mode.
    pub slide_size: (u32, u32),
    /// Whether clipped pixels are marked: red at the peak, blue at black,
    /// over the picture in gray.
    pub show_clipping: bool,
    /// Whether the pixels brighter than SDR white are marked, over the
    /// picture in gray: what of an HDR picture is in its headroom.
    pub show_hdr_range: bool,
    /// The picture's color space while out-of-gamut pixels are marked, over
    /// the picture in gray: green outside that space, yellow inside it but
    /// outside the screen's gamut.
    pub show_gamut: Option<psf_studio_render::OutputSpace>,
    /// The file the picture is soft proofed as, while Proof is on: the
    /// picture's color space and intent.
    pub proof: Option<psf_studio_render::Proof>,
    /// How a color outside the screen's gamut is brought inside it.
    pub screen_intent: psf_studio_render::Intent,
    /// The pixels the loupe wants read, while it follows the pointer.
    pub loupe: Option<loupe::LoupeRequest>,
    /// The stacks the loupe reads beside the picture, while it shows their
    /// numbers.
    pub loupe_stacks: Option<Arc<signal_noise::LoupeStacks>>,
    /// The map of a stack's signal to noise drawn over each pane.
    pub signal_map: Option<Arc<signal_noise::SignalMap>>,
    /// Set to measure the GPU's cost of the next frame with no display.
    pub measure_gpu: bool,
    pub gpu_frame_ms: Option<f32>,
    /// The combined picture to sample for the output stretches that Seiza
    /// resolves from the picture, when the document has one.
    probe: Option<Arc<PictureRequest>>,
    /// The final picture to sample for the histogram: the same patches,
    /// with every Finish step drawn by the GPU.
    final_probe: Option<Arc<PictureRequest>>,
    /// A Pixel math step's result to measure on the GPU: see
    /// [`RangeRequest`].
    pub range_probe: Option<Arc<RangeRequest>>,
    /// A small picture of the whole final picture to draw, for the list of
    /// a server's documents.
    pub preview: Option<Arc<PreviewRequest>>,
}

/// A preview of the final picture that the UI asks the render thread for.
pub struct PreviewRequest {
    pub id: u64,
    pub picture: Picture,
    /// The part of the document the picture keeps, or `None` for all of it.
    pub crop: Option<[f32; 4]>,
}

/// A preview the render thread drew: red, green and blue interleaved in the
/// working space.
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<f32>,
}

/// A sampling of the combined picture that the UI asks the render thread
/// for: the scene of the whole picture, and where its patches are.
pub struct PictureRequest {
    /// Changes when anything that changes the combined picture does.
    id: u64,
    scene: Scene,
    source_generation: u64,
    crop: Option<[f32; 4]>,
    /// The top-left corner of each patch, in document pixels.
    patches: Vec<[u32; 2]>,
    /// Each patch's width and height, in document pixels.
    size: u32,
}

struct PictureSamples {
    request: Arc<PictureRequest>,
    nudges: [f64; MAX_LAYERS],
    values: Arc<Vec<f32>>,
}

/// How much of a pane the whole picture takes while a crop is being set.
const CROPPING_FIT: f64 = 0.9;

/// The most a picture is magnified: 800%.
const MOST_ZOOM: f64 = 8.0;

/// `zoom` kept between half of `fit`, the zoom at which the picture fits
/// its pane, and 800%. A picture so small that it fits above 800%, such as
/// the blank picture shown before one opens or a small crop, is allowed up
/// to its fit, so the bounds stay in order. A zoom that is not a number
/// becomes the fit.
pub(crate) fn zoom_within(zoom: f64, fit: f64) -> f64 {
    let fit = if fit.is_finite() && fit > 0.0 {
        fit
    } else {
        1.0
    };
    if !zoom.is_finite() {
        return fit;
    }
    let most = MOST_ZOOM.max(fit);
    let least = (fit * 0.5).min(most);
    zoom.max(least).min(most)
}

impl CanvasState {
    fn new() -> Self {
        Self {
            view: View {
                center: [0.0, 0.0],
                zoom: 1.0,
            },
            // A third of the way is at rest.
            sliders: [1.0 / 3.0; MAX_LAYERS],
            document_size: (1, 1),
            band_count: 0,
            inputs: Arc::default(),
            scenes: Arc::new(vec![Scene::default()]),
            wipe: None,
            strokes: Vec::new(),
            strokes_replaced: 0,
            surface_size: (1, 1),
            crop: None,
            turn: 0.0,
            crop_marks: None,
            fitted: false,
            refit: false,
            capture: None,
            control_capture: None,
            slide: None,
            slide_shown: false,
            slide_size: (1, 1),
            show_clipping: false,
            show_hdr_range: false,
            show_gamut: None,
            proof: None,
            screen_intent: Default::default(),
            loupe: None,
            loupe_stacks: None,
            signal_map: None,
            measure_gpu: false,
            gpu_frame_ms: None,
            probe: None,
            final_probe: None,
            range_probe: None,
            preview: None,
        }
    }

    /// Fits the picture to a pane of this canvas, the second window's,
    /// with the document and the crop of `main`, the main window's.
    pub(super) fn fit_as(&mut self, main: &CanvasState) {
        self.document_size = main.document_size;
        self.crop = main.crop;
        self.turn = main.turn;
        if self.surface_size.0 > 1 {
            self.fit();
        }
    }

    /// A wipe's divider, in surface pixels from the left.
    pub fn divider(&self) -> Option<u32> {
        let fraction = self.wipe.filter(|_| self.scenes.len() == 2)?;
        Some((fraction.clamp(0.02, 0.98) * self.surface_size.0 as f32) as u32)
    }

    /// Where pane `index` is in the surface, each as x, y, width and height
    /// in pixels: where its image is laid out, and the part it draws to.
    /// The two differ for a wipe, whose scenes share one layout.
    pub fn pane_rects(&self, index: usize) -> ([u32; 4], [u32; 4]) {
        let (width, height) = self.surface_size;
        match self.divider() {
            Some(divider) => {
                let whole = [0, 0, width, height];
                let part = if index == 0 {
                    [0, 0, divider.saturating_sub(1), height]
                } else {
                    [divider + 1, 0, width.saturating_sub(divider + 1), height]
                };
                (whole, part)
            }
            None => {
                let rect = pane_rect(index, self.scenes.len(), self.surface_size);
                (rect, rect)
            }
        }
    }

    /// Where pane `index`'s image is laid out in the surface.
    pub fn pane(&self, index: usize) -> [u32; 4] {
        self.pane_rects(index).0
    }

    /// What a fit shows: its centre in the document, and its width and
    /// height as the canvas shows it. It is the crop, or the whole document
    /// when there is none. While a crop is being set it is the whole
    /// document as the turn shows it, so every part of the picture the
    /// frame could take is in view.
    fn fitted(&self) -> ([f64; 2], [f64; 2]) {
        let (width, height) = (self.document_size.0 as f64, self.document_size.1 as f64);
        if self.crop_marks.is_some() {
            let across = turned([width, 0.0], self.turn);
            let down = turned([0.0, height], self.turn);
            return (
                [width / 2.0, height / 2.0],
                [
                    across[0].abs() + down[0].abs(),
                    across[1].abs() + down[1].abs(),
                ],
            );
        }
        match self.crop {
            Some(crop) => {
                let [left, top, right, bottom] = crop.map(f64::from);
                (
                    [(left + right) / 2.0, (top + bottom) / 2.0],
                    [right - left, bottom - top],
                )
            }
            None => ([width / 2.0, height / 2.0], [width, height]),
        }
    }

    pub fn fit_zoom(&self) -> f64 {
        let [_, _, width, height] = self.pane(0);
        let (_, size) = self.fitted();
        let zoom = (width as f64 / size[0].max(1.0)).min(height as f64 / size[1].max(1.0));
        // A crop being set leaves room around the picture for the handles
        // at its edge and for a drag outside it, which turns the picture.
        if self.crop_marks.is_some() {
            zoom * CROPPING_FIT
        } else {
            zoom
        }
    }

    pub fn fit(&mut self) {
        let (center, _) = self.fitted();
        self.view = View {
            center,
            zoom: self.fit_zoom(),
        };
    }

    /// Shows the whole picture, as a fit does, unless the part of the
    /// document that reaches `radii` to each side of `center` is already
    /// all in view in one of `panes` panes. A row that opens a second pane
    /// leaves each pane half as wide at the same zoom, so what the row is
    /// about can lie outside both. `panes` is given because the scenes of
    /// a selection just made have not arrived yet.
    pub fn fit_unless_in_view(&mut self, panes: usize, center: [f64; 2], radii: [f64; 2]) {
        // A wipe lays its two scenes out over the whole surface.
        let wiped = self.wipe.is_some() && panes == 2;
        let [_, _, width, height] = if wiped {
            [0, 0, self.surface_size.0, self.surface_size.1]
        } else {
            pane_rect(0, panes, self.surface_size)
        };
        let (width, height) = (width as f64, height as f64);
        let half = [width, height].map(|side| side / 2.0 / self.view.zoom.max(f64::EPSILON));
        let away = [0, 1].map(|axis| (center[axis] - self.view.center[axis]).abs());
        let in_view = if self.turn == 0.0 {
            (0..2).all(|axis| away[axis] + radii[axis] <= half[axis])
        } else {
            // A turned picture: the circle about the part, in the circle
            // the pane holds whichever way it is turned.
            away[0].hypot(away[1]) + radii[0].max(radii[1]) <= half[0].min(half[1])
        };
        if in_view {
            return;
        }
        let (center, size) = self.fitted();
        self.view = View {
            center,
            zoom: (width / size[0].max(1.0)).min(height / size[1].max(1.0)),
        };
    }

    /// The zoom at which the picture fills its pane: its shorter side
    /// reaches the pane's edges and its longer side runs past them.
    pub fn fill_zoom(&self) -> f64 {
        let [_, _, width, height] = self.pane(0);
        let (_, size) = self.fitted();
        (width as f64 / size[0].max(1.0)).max(height as f64 / size[1].max(1.0))
    }

    /// Fills the pane with the picture, about its middle.
    pub fn fill(&mut self) {
        let (center, _) = self.fitted();
        self.view = View {
            center,
            zoom: self.allowed_zoom(self.fill_zoom()),
        };
    }

    /// Draws the crop as given: `crop`, the frame before the picture is
    /// turned, the picture turned by `turn` degrees, and with `marks` the
    /// frame being set (see [`Self::crop_marks`]). When the turn changes,
    /// the frame's centre stays where it is on the canvas and the picture
    /// turns about it.
    pub fn show_crop(
        &mut self,
        crop: Option<[f32; 4]>,
        turn: f64,
        marks: Option<(Arc<Vec<[f32; 4]>>, f32)>,
    ) {
        if turn != self.turn {
            let about = crop.map_or(self.view.center, |crop| {
                [
                    f64::from(crop[0] + crop[2]) / 2.0,
                    f64::from(crop[1] + crop[3]) / 2.0,
                ]
            });
            let shown = turned(
                [
                    about[0] - self.view.center[0],
                    about[1] - self.view.center[1],
                ],
                self.turn,
            );
            let back = turned(shown, -turn);
            self.view.center = [about[0] - back[0], about[1] - back[1]];
            self.turn = turn;
        }
        self.crop = crop;
        self.crop_marks = marks;
    }

    /// The document point a pane shows `offset` surface pixels across and
    /// down from its middle.
    pub fn document_at(&self, offset: [f64; 2]) -> [f64; 2] {
        let across = turned(
            [offset[0] / self.view.zoom, offset[1] / self.view.zoom],
            -self.turn,
        );
        [
            self.view.center[0] + across[0],
            self.view.center[1] + across[1],
        ]
    }

    /// Moves the view so the picture goes `by` surface pixels across and
    /// down on the canvas.
    pub fn pan_by(&mut self, by: [f64; 2]) {
        let moved = turned([by[0] / self.view.zoom, by[1] / self.view.zoom], -self.turn);
        self.view.center[0] -= moved[0];
        self.view.center[1] -= moved[1];
    }

    /// `zoom` kept within the zooms this canvas allows: see
    /// [`zoom_within`].
    pub fn allowed_zoom(&self, zoom: f64) -> f64 {
        zoom_within(zoom, self.fit_zoom())
    }

    /// Multiplies the zoom by `factor`, between half the fit and 800%,
    /// keeping the document point `anchor` under the pointer.
    pub fn zoom_about(&mut self, anchor: [f64; 2], factor: f64) {
        let zoom = self.allowed_zoom(self.view.zoom * factor);
        let ratio = self.view.zoom / zoom;
        self.view.center[0] = anchor[0] + (self.view.center[0] - anchor[0]) * ratio;
        self.view.center[1] = anchor[1] + (self.view.center[1] - anchor[1]) * ratio;
        self.view.zoom = zoom;
    }

    /// Each pane's scene packed for the GPU, with its stretches: Seiza's
    /// stretch of each layer's band, with the background placed where the
    /// scene says.
    /// Each scene packed for the GPU, with its picture's peak.
    /// With `map`, the map of a stack's signal to noise is drawn over
    /// each, when one is shown.
    fn gpu_scenes(&self, map: bool) -> Vec<(GpuScene, f32)> {
        let map = self.signal_map.as_ref().filter(|_| map);
        self.scenes
            .iter()
            .map(|scene| {
                let mut picture = scene.picture(&self.nudges());
                picture.finish.extend(map.map(|map| map.step.clone()));
                (GpuScene::new(&picture, &self.inputs), picture.peak())
            })
            .collect()
    }

    /// What tells the map drawn from any other, or from none.
    fn map_version(&self) -> Option<u64> {
        self.signal_map.as_ref().map(|map| map.version)
    }

    /// What the benchmark adds to each band's background target, to time a
    /// stretch change: nothing while its slider is at rest, a third of the
    /// way.
    fn nudges(&self) -> [f64; MAX_LAYERS] {
        self.sliders
            .map(|slider| 0.45 * f64::from(slider - 1.0 / 3.0))
    }
}

/// Every tile channel's samples over the whole image, or why not.
type WholeSamples = Result<Vec<Vec<f32>>, String>;

/// Whether Studio prints where its time goes, for finding slow edits: set
/// `PSF_STUDIO_TIMING` to see it.
pub(super) fn timing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PSF_STUDIO_TIMING").is_some())
}

/// How often the window's tick runs when nothing wakes it sooner: it
/// follows work that runs off the UI thread, saves the document and draws
/// the window again when what it shows has changed.
const TICK_BEAT: Duration = Duration::from_millis(250);

/// Runs the window's tick at once, rather than at its next beat, when work
/// off the UI thread has results for it: scenes built, a sampling of the
/// picture read, a plane worked out. Wakes that come before the tick runs
/// are one.
#[derive(Clone)]
pub(crate) struct TickWake(async_channel::Sender<()>);

impl TickWake {
    fn new() -> (Self, async_channel::Receiver<()>) {
        let (sender, receiver) = async_channel::bounded(1);
        (Self(sender), receiver)
    }

    pub(crate) fn wake(&self) {
        let _ = self.0.try_send(());
    }

    /// Wakes the tick for its beat. False once the window's tick has
    /// ended.
    fn beat(&self) -> bool {
        !matches!(
            self.0.try_send(()),
            Err(async_channel::TrySendError::Closed(()))
        )
    }
}

/// How long the render thread waits before it tries the surface again
/// while the surface has no texture, as when the window is covered.
///
/// A preview is drawn without the surface, so the thread keeps its pace
/// while one is under way. A sampling waits for the surface, which may be
/// covered for hours: the thread then looks a few times a second.
fn covered_pause(preview_pending: bool) -> Duration {
    if preview_pending {
        Duration::from_millis(16)
    } else {
        Duration::from_millis(250)
    }
}

/// The most bytes of tiles the canvas keeps on the GPU: 2 GiB. Set
/// `PSF_STUDIO_TILE_CACHE_MB` to try the canvas with a smaller cache.
fn tile_cache_bytes() -> u64 {
    std::env::var("PSF_STUDIO_TILE_CACHE_MB")
        .ok()
        .and_then(|megabytes| megabytes.parse::<u64>().ok())
        .map_or(2 << 30, |megabytes| megabytes << 20)
}

/// A task sampling every band over the whole image.
pub(super) struct WholeSampling {
    done: Arc<Mutex<Option<WholeSamples>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    started: Instant,
}

impl WholeSampling {
    fn start(store: Arc<crate::store_tiles::StoreTiles>, covered: Option<[u32; 4]>) -> Self {
        let done = Arc::new(Mutex::new(None));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (result, halt) = (done.clone(), stop.clone());
        std::thread::Builder::new()
            .name("whole-image samples".into())
            .spawn(move || {
                let samples = store
                    .whole_samples(covered, &|| halt.load(std::sync::atomic::Ordering::Relaxed));
                *result.lock().expect("whole-image samples") = Some(samples);
            })
            .expect("spawning a task");
        Self {
            done,
            stop,
            started: Instant::now(),
        }
    }
}

/// What the render thread reports back for the panel.
#[derive(Default)]
struct Readout {
    stats: FrameStats,
    intervals: VecDeque<f32>,
    input_to_submit_ms: VecDeque<f32>,
    bench: Option<String>,
    error: Option<String>,
    /// How far the sampling for the histogram has got: the patches read
    /// and how many there are. `None` when none is under way.
    histogram_patches: Option<(usize, usize)>,
    /// The sampling of the combined picture that stopped, by its id, and
    /// why: the GPU did not return its patches. `None` once another
    /// sampling is asked for.
    picture_failed: Option<(u64, String)>,
    /// The same for the histogram's sampling of the final picture.
    histogram_failed: Option<(u64, String)>,
    /// What the canvas's Metal layer is set to, read back from AppKit.
    layer: Option<String>,
    /// Whether the canvas holds its tiles as 32-bit floats.
    float_tiles: bool,
    /// Whether the canvas's surface takes values brighter than SDR white.
    layer_extended: bool,
    /// The primaries the canvas maps the picture into, which the color
    /// picker marks colors outside of. `None` until the canvas draws.
    display_space: Option<psf_studio_render::WorkingSpace>,
    /// Whether the display the window is on is in HDR mode, as Windows
    /// reports it.
    #[cfg(not(target_os = "macos"))]
    display_hdr: bool,
}

struct Shared {
    canvas: CanvasState,
    /// A document for the canvas to draw from now on, in place of the one
    /// it has: set by the UI, taken by the render thread.
    new_source: Option<Arc<dyn psf_studio_render::TileSource>>,
    /// The sample precision to hold tiles at from now on, set by the UI
    /// and taken by the render thread.
    float_tiles_wanted: Option<bool>,
    /// Sources with planes worked out from the store, each with the first
    /// scene version built for its channel numbering, oldest first. A
    /// source becomes `new_source` when the scene worker writes scenes of
    /// that version or later: removing a plane renumbers the planes after
    /// it, and the scenes drawn until then read the old numbers.
    held_sources: Vec<(u64, HeldSource)>,
    /// Set by the UI when the canvas changed; cleared by the render thread.
    dirty: bool,
    /// The second window's canvas, while that window is open. It shares
    /// the document, its inputs and its crop with `canvas`; its view, its
    /// scenes and its size are its own.
    second: Option<CanvasState>,
    /// Set by the UI when the second canvas changed; cleared by the render
    /// thread.
    second_dirty: bool,
    /// The window that owns the second canvas.
    second_window: Option<gpui::WindowId>,
    /// Set by the UI, taken by the render thread.
    second_change: Option<SecondCanvasChange>,
    /// When the oldest input not yet drawn arrived.
    input_at: Option<Instant>,
    readout: Readout,
    /// The samples of the combined picture last read, with the id of the
    /// request they answer: set by the render thread, read by the UI.
    picture: Option<Arc<PictureSamples>>,
    /// The samples of the final picture last read, likewise.
    final_picture: Option<(u64, Arc<Vec<f32>>)>,
    /// The range last measured for a [`RangeRequest`], by its key: set by
    /// the render thread, taken by the UI. `None` for a range the GPU
    /// could not measure, which the UI then measures on the CPU.
    range_measured: Option<(u64, Option<[f32; 2]>)>,
    /// How many patches of the range being measured are read, and of how
    /// many.
    range_progress: (usize, usize),
    /// The pixels last read for the loupe: set by the render thread, read
    /// by the UI.
    loupe: Option<Arc<loupe::LoupePixels>>,
    /// Counts the loupe's readings, so the UI draws again after each.
    loupe_readings: u64,
    /// The preview last drawn, with the id of the request it answers.
    preview_image: Option<(u64, PreviewImage)>,
    /// The frame copied for the control socket, with its capture's number.
    control_captured: Option<(u64, psf_studio_render::Captured)>,
    /// What the GPU could not draw of each pane's scene, as Seiza words it,
    /// with the scene's version: set by the render thread, read by the UI.
    gpu_left_out: Vec<(u64, Vec<String>)>,
    /// Runs the window's tick when the render thread has read a sampling.
    tick_wake: TickWake,
}

enum SecondCanvasTarget {
    Surface(wgpu::Surface<'static>),
    #[cfg(not(target_os = "macos"))]
    Image(windows_canvas::FrameSender),
}

enum SecondCanvasChange {
    Open(SecondCanvasTarget),
    Close,
}

impl Shared {
    /// What the GPU could not draw of pane `index`'s scene as it is now.
    fn gpu_left_out(&self, index: usize) -> Vec<String> {
        let version = self.canvas.scenes.get(index).map(|scene| scene.version);
        self.gpu_left_out
            .get(index)
            .filter(|(drawn, _)| Some(*drawn) == version)
            .map(|(_, words)| words.clone())
            .unwrap_or_default()
    }
}

/// A source for the canvas, and where each of its tile channels is on the
/// GPU.
struct HeldSource {
    source: Arc<dyn psf_studio_render::TileSource>,
    inputs: Arc<Vec<GpuInput>>,
}

/// Takes the newest of `held` whose first version is `version` or earlier,
/// and drops the older ones, which newer scenes have replaced. `held` is
/// oldest first.
fn take_held<T>(held: &mut Vec<(u64, T)>, version: u64) -> Option<T> {
    let at = held.iter().rposition(|(from, _)| *from <= version)?;
    held.drain(..=at).last().map(|(_, value)| value)
}

/// The UI thread's side of the canvas.
#[derive(Clone)]
struct CanvasHandle(Arc<(Mutex<Shared>, Condvar)>);

impl CanvasHandle {
    /// Gives the canvas a picture to show in place of the document's
    /// while [`CanvasState::slide_shown`] is set, and wakes the render
    /// thread. The video mode's preview thread calls this for each frame.
    fn show_slide(&self, slide: Arc<video::SlidePicture>) {
        let mut shared = self.0 .0.lock().expect("canvas state");
        shared.canvas.slide = Some(slide);
        shared.dirty = true;
        self.0 .1.notify_one();
    }

    /// Changes the canvas and wakes the render thread.
    fn edit<R>(&self, edit: impl FnOnce(&mut CanvasState) -> R) -> R {
        let mut shared = self.0 .0.lock().expect("canvas state");
        let result = edit(&mut shared.canvas);
        shared.dirty = true;
        shared.input_at.get_or_insert_with(Instant::now);
        self.0 .1.notify_one();
        result
    }

    /// Changes the canvas as [`Self::edit`] does, with scenes of
    /// `version`: a source held for scenes of that version or earlier is
    /// drawn from with them, so the scenes and the source number the tile
    /// channels alike.
    ///
    /// The edit has the second window's canvas too, when that window is
    /// open.
    fn edit_scenes<R>(
        &self,
        version: u64,
        edit: impl FnOnce(&mut CanvasState, Option<&mut CanvasState>) -> R,
    ) -> R {
        let mut shared = self.0 .0.lock().expect("canvas state");
        if let Some(held) = take_held(&mut shared.held_sources, version) {
            shared.canvas.inputs = held.inputs;
            shared.new_source = Some(held.source);
        }
        let shared = &mut *shared;
        let result = edit(&mut shared.canvas, shared.second.as_mut());
        shared.dirty = true;
        shared.second_dirty = true;
        shared.input_at.get_or_insert_with(Instant::now);
        self.0 .1.notify_one();
        result
    }

    /// Changes the second window's canvas and wakes the render thread to
    /// draw it; the main canvas is not drawn again for it. `None` when no
    /// second window is open.
    fn edit_second<R>(&self, edit: impl FnOnce(&mut CanvasState) -> R) -> Option<R> {
        let mut shared = self.0 .0.lock().expect("canvas state");
        let result = edit(shared.second.as_mut()?);
        shared.second_dirty = true;
        self.0 .1.notify_all();
        Some(result)
    }

    /// Opens a canvas for this window, or removes it when the window closes.
    fn set_second(&self, window: gpui::WindowId, target: Option<SecondCanvasTarget>) {
        let mut shared = self.0 .0.lock().expect("canvas state");
        if target.is_none() && shared.second_window != Some(window) {
            return;
        }
        let open = target.is_some();
        shared.second = open.then(CanvasState::new);
        shared.second_window = open.then_some(window);
        shared.second_dirty = open;
        shared.second_change =
            Some(target.map_or(SecondCanvasChange::Close, SecondCanvasChange::Open));
        self.0 .1.notify_all();
    }

    fn read<R>(&self, read: impl FnOnce(&Shared) -> R) -> R {
        read(&self.0 .0.lock().expect("canvas state"))
    }

    /// Reads and changes what the render thread left, without waking it.
    fn read_mut<R>(&self, read: impl FnOnce(&mut Shared) -> R) -> R {
        read(&mut self.0 .0.lock().expect("canvas state"))
    }
}

/// Draws frames until the process exits. wgpu waits for the display here, so
/// the UI thread never does.
/// How long the render thread waits for a canvas's frame to be presented
/// before it draws that canvas again without it.
const UNPRESENTED_WAIT: Duration = Duration::from_millis(250);

/// Where the second canvas's scene versions start, apart from the main
/// canvas's, which count up from 0.
const SECOND_VERSIONS: u64 = 1 << 40;

/// How often the render thread reads the display's state on Windows.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const DISPLAY_READ_EVERY: Duration = Duration::from_secs(1);

/// The surface made from the window, which reports the display it is on,
/// and the window's handle.
#[cfg(not(target_os = "macos"))]
struct WindowSurface {
    surface: wgpu::Surface<'static>,
    /// The window's `HWND`, when the window has one. Only Windows reads it.
    #[cfg_attr(not(windows), allow(dead_code))]
    handle: Option<isize>,
}

/// What Windows reports of the display the window is on.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq)]
struct DisplayState {
    /// Whether the display is in HDR mode.
    hdr: bool,
    /// Whether the display shows Display P3's colors or more.
    wide: bool,
    /// Whether Windows color-manages the display in SDR: advanced color in
    /// its wide-color mode, as Automatic color management turns on.
    managed_sdr: bool,
    /// The luminance of SDR white, which follows Windows' SDR content
    /// brightness setting. 80 for a display that is not in HDR mode: there
    /// the surface's 1 is the display's white.
    sdr_white_nits: f32,
}

#[cfg(not(target_os = "macos"))]
impl DisplayState {
    fn read(info: &wgpu::DisplayHdrInfo, managed_sdr: bool) -> Self {
        let coarse = info.coarse.unwrap_or_default();
        let hdr = coarse.high_dynamic_range == Some(true);
        Self {
            hdr,
            wide: matches!(
                coarse.gamut,
                Some(wgpu::DisplayGamut::DisplayP3 | wgpu::DisplayGamut::Rec2020)
            ),
            managed_sdr,
            sdr_white_nits: info
                .luminance
                .and_then(|luminance| luminance.sdr_white_nits)
                .filter(|nits| hdr && nits.is_finite() && *nits > 0.0)
                .unwrap_or(80.0),
        }
    }

    /// The primaries the picture is mapped into. Windows converts the
    /// surface's colors for the display while the display is in HDR mode,
    /// or in SDR while it color-manages the display. A wide-gamut display
    /// is then given Display P3. In SDR without color management Windows
    /// shows the surface's values as they are, so the picture is given
    /// sRGB, as the rest of the window is.
    fn space(self) -> psf_studio_render::WorkingSpace {
        if self.wide && (self.hdr || self.managed_sdr) {
            psf_studio_render::WorkingSpace::DisplayP3
        } else {
            psf_studio_render::WorkingSpace::Srgb
        }
    }
}

fn render_thread(
    handle: CanvasHandle,
    mut renderer: Renderer,
    options: Options,
    #[cfg(not(target_os = "macos"))] main_frames: windows_canvas::FrameSender,
    #[cfg(not(target_os = "macos"))] window_surface: Option<WindowSurface>,
) {
    let (lock, wake) = &*handle.0;
    // When the display's state was last read, and what it was.
    #[cfg(not(target_os = "macos"))]
    let mut display_read: Option<Instant> = None;
    let mut canvas = CanvasState::new();
    let mut bench = options
        .bench_output
        .is_some()
        .then(|| Bench::new(options.bench_frames));
    let mut last_frame: Option<Instant> = None;
    let mut gpu_scenes: Vec<(GpuScene, f32)> = Vec::new();
    // The scenes without the map drawn over them, which the loupe reads,
    // while a map is shown.
    let mut unmapped_scenes: Option<Vec<(GpuScene, f32)>> = None;
    let mut stretched_for = None;
    let mut stretches_version = 0u64;
    let mut animate = true;
    // Whether the main canvas has a reason of its own to be drawn again:
    // tiles on their way, or a preview. A sampling under way is not one.
    let mut redraw = true;
    // The sampling of the combined picture last delivered, and the scene
    // of the one under way, packed for the GPU.
    let mut sampled: Option<u64> = None;
    let mut probe_scene: Option<(u64, GpuScene, [f64; MAX_LAYERS])> = None;
    let mut final_scene: Option<(u64, GpuScene)> = None;
    let mut final_sampled: Option<u64> = None;
    let mut range_run: Option<RangeRun> = None;
    let mut range_done: Option<(u64, u64)> = None;
    // The samplings that stopped because the GPU did not return their
    // patches, each with why. They are not asked for again.
    let mut picture_failed: Option<(u64, String)> = None;
    let mut histogram_failed: Option<(u64, String)> = None;
    let mut preview_scene: Option<(u64, GpuScene)> = None;
    let mut previewed: Option<u64> = None;
    // The loupe's reading last delivered, by its sampling's id.
    let mut loupe_read: Option<u64> = None;
    // The second window's canvas as this thread draws it, with its scenes
    // packed for the GPU.
    let mut second = CanvasState::new();
    let mut second_scenes: Vec<(GpuScene, f32)> = Vec::new();
    let mut second_packed_for = None;
    let mut second_version = 0u64;
    let mut second_animating = false;
    #[cfg(not(target_os = "macos"))]
    let mut second_frames = None;
    // When each canvas was last drawn.
    let mut main_drawn = Instant::now();
    let mut second_drawn = Instant::now();
    loop {
        // Whether the window changed what the main canvas draws.
        let mut main_changed = false;
        let (input_at, draw_main, draw_second, second_change) = {
            let mut shared = lock.lock().expect("canvas state");
            // A canvas is drawn again once its last frame is presented, so
            // each is drawn at its own display's pace. A canvas whose
            // frame has not been presented a quarter of a second after it
            // was drawn, as while its window is covered, is drawn again
            // all the same: a capture or a sampling may wait for it.
            let (draw_main, draw_second) = loop {
                // The display's SDR white level and gamut change with
                // Windows' settings and with the display the window is on.
                #[cfg(not(target_os = "macos"))]
                if let Some(window_surface) = &window_surface
                    && display_read.is_none_or(|read| read.elapsed() >= DISPLAY_READ_EVERY)
                {
                    display_read = Some(Instant::now());
                    #[cfg(windows)]
                    let managed_sdr = window_surface
                        .handle
                        .is_some_and(windows_display::wide_color_in_sdr);
                    #[cfg(not(windows))]
                    let managed_sdr = false;
                    let display = DisplayState::read(
                        &renderer.display_hdr_info(&window_surface.surface),
                        managed_sdr,
                    );
                    if renderer.set_display(display.sdr_white_nits, display.space()) {
                        shared.dirty = true;
                        shared.second_dirty = shared.second.is_some();
                    }
                    shared.readout.layer_extended = renderer.shows_extended(CanvasId::Main);
                    shared.readout.display_hdr = display.hdr;
                    shared.readout.display_space = Some(renderer.display_space());
                }
                let main_wants = shared.dirty || animate;
                let second_wants =
                    shared.second.is_some() && (shared.second_dirty || second_animating);
                let free = |canvas: CanvasId, drawn: Instant| {
                    !renderer.presenting(canvas) || drawn.elapsed() >= UNPRESENTED_WAIT
                };
                let main = main_wants && free(CanvasId::Main, main_drawn);
                let second = second_wants && free(CanvasId::Second, second_drawn);
                if main || second || shared.second_change.is_some() {
                    break (main, second);
                }
                if main_wants || second_wants {
                    shared = wake
                        .wait_timeout(shared, Duration::from_millis(25))
                        .expect("canvas state")
                        .0;
                } else {
                    // An idle canvas still reads the display's state.
                    #[cfg(not(target_os = "macos"))]
                    let timed = window_surface.is_some();
                    #[cfg(target_os = "macos")]
                    let timed = false;
                    shared = if timed {
                        wake.wait_timeout(shared, DISPLAY_READ_EVERY)
                            .expect("canvas state")
                            .0
                    } else {
                        wake.wait(shared).expect("canvas state")
                    };
                    last_frame = None;
                }
            };
            if draw_main {
                main_changed = shared.dirty;
                shared.dirty = false;
                main_drawn = Instant::now();
            }
            if draw_second {
                second_drawn = Instant::now();
            }
            let second_change = shared.second_change.take();
            if let Some(source) = shared.new_source.take() {
                renderer.replace_source(source);
            }
            // The precision a person chose in Settings, applied at once.
            if let Some(float_tiles) = shared.float_tiles_wanted.take() {
                renderer.set_float_tiles(float_tiles);
            }
            canvas.surface_size = shared.canvas.surface_size;
            canvas.document_size = shared.canvas.document_size;
            canvas.band_count = shared.canvas.band_count;
            canvas.inputs = shared.canvas.inputs.clone();
            canvas.scenes = shared.canvas.scenes.clone();
            canvas.probe = shared.canvas.probe.clone();
            canvas.final_probe = shared.canvas.final_probe.clone();
            canvas.range_probe = shared.canvas.range_probe.clone();
            canvas.preview = shared.canvas.preview.clone();
            canvas.wipe = shared.canvas.wipe;
            canvas.crop = shared.canvas.crop;
            canvas.turn = shared.canvas.turn;
            canvas.crop_marks = shared.canvas.crop_marks.clone();
            canvas.show_clipping = shared.canvas.show_clipping;
            canvas.show_hdr_range = shared.canvas.show_hdr_range;
            canvas.show_gamut = shared.canvas.show_gamut;
            canvas.proof = shared.canvas.proof;
            canvas.screen_intent = shared.canvas.screen_intent;
            canvas.loupe = shared.canvas.loupe;
            canvas.loupe_stacks = shared.canvas.loupe_stacks.clone();
            canvas.signal_map = shared.canvas.signal_map.clone();
            canvas.control_capture = shared.canvas.control_capture.take();
            canvas.slide = shared.canvas.slide.clone();
            canvas.slide_shown = shared.canvas.slide_shown;
            canvas.slide_size = shared.canvas.slide_size;
            if !shared.canvas.fitted && canvas.surface_size.0 > 1 {
                canvas.fit();
                shared.canvas.view = canvas.view;
                shared.canvas.fitted = true;
            } else if bench.is_none() {
                canvas.view = shared.canvas.view;
            }
            if bench.is_none() {
                canvas.sliders = shared.canvas.sliders;
                // Strokes grow while one is drawn; otherwise they are
                // replaced, and copied whole.
                if shared.canvas.strokes_replaced != canvas.strokes_replaced
                    || shared.canvas.strokes.len() < canvas.strokes.len()
                {
                    canvas.strokes.clear();
                    canvas.strokes_replaced = shared.canvas.strokes_replaced;
                }
                let known = canvas.strokes.len();
                canvas
                    .strokes
                    .extend_from_slice(&shared.canvas.strokes[known..]);
            }
            if draw_second {
                shared.second_dirty = false;
                // The second canvas draws the same document.
                second.document_size = canvas.document_size;
                second.band_count = canvas.band_count;
                second.inputs = canvas.inputs.clone();
                second.sliders = canvas.sliders;
                second.crop = canvas.crop;
                second.turn = canvas.turn;
                second.proof = canvas.proof;
                second.screen_intent = canvas.screen_intent;
                second.signal_map = canvas.signal_map.clone();
                if let Some(state) = shared.second.as_mut() {
                    second.surface_size = state.surface_size;
                    second.scenes = state.scenes.clone();
                    second.wipe = state.wipe;
                    second.show_clipping = state.show_clipping;
                    second.show_hdr_range = state.show_hdr_range;
                    second.show_gamut = state.show_gamut;
                    second.control_capture = state.control_capture.take();
                    if !state.fitted && second.surface_size.0 > 1 {
                        second.fit();
                        state.view = second.view;
                        state.fitted = true;
                    } else {
                        second.view = state.view;
                    }
                }
            }
            let input_at = if draw_main {
                shared.input_at.take()
            } else {
                None
            };
            (input_at, draw_main, draw_second, second_change)
        };
        // The second window opened or closed.
        if let Some(change) = second_change {
            second_animating = false;
            second_packed_for = None;
            match change {
                SecondCanvasChange::Open(target) => {
                    let composed = matches!(target, SecondCanvasTarget::Surface(_));
                    match output(&options, composed) {
                        Ok(output) => match target {
                            SecondCanvasTarget::Surface(surface) => {
                                renderer.open_second(Some(surface), &output);
                                // The display's state reaches the new canvas.
                                #[cfg(not(target_os = "macos"))]
                                {
                                    display_read = None;
                                }
                            }
                            #[cfg(not(target_os = "macos"))]
                            SecondCanvasTarget::Image(frames) => {
                                renderer.open_second(None, &output);
                                second_frames = Some(frames);
                            }
                        },
                        Err(error) => {
                            eprintln!("the second window's canvas did not open: {error}")
                        }
                    }
                }
                SecondCanvasChange::Close => {
                    renderer.close_second();
                    #[cfg(not(target_os = "macos"))]
                    {
                        second_frames = None;
                    }
                }
            }
        }
        if draw_second
            && renderer.has(CanvasId::Second)
            && second.surface_size.0 > 1
            && second.surface_size.1 > 1
        {
            renderer.resize_canvas(
                CanvasId::Second,
                second.surface_size.0,
                second.surface_size.1,
            );
            let packed_for = (
                second.sliders,
                second.scenes.first().map_or(0, |scene| scene.version),
                second.scenes.len(),
                second.map_version(),
            );
            if second_packed_for != Some(packed_for) {
                second_scenes = second.gpu_scenes(true);
                second_packed_for = Some(packed_for);
                second_version += 1;
            }
            let panes: Vec<Pane> = second_scenes
                .iter()
                .enumerate()
                .map(|(index, (scene, peak))| {
                    let (viewport, scissor) = second.pane_rects(index);
                    Pane {
                        scene,
                        peak: *peak,
                        // Apart from the main canvas's versions.
                        version: Some(SECOND_VERSIONS + second_version * 16 + index as u64),
                        viewport,
                        scissor,
                    }
                })
                .collect();
            let frame = Frame {
                view: second.view,
                panes: &panes,
                overlay: &[],
                overlay_strength: 0.0,
                crop: second.crop,
                show_clipping: second.show_clipping,
                show_hdr_range: second.show_hdr_range,
                show_gamut: second.show_gamut,
                proof: second.proof,
                screen_intent: second.screen_intent,
                turn: second.turn as f32,
                marks: None,
                still: false,
                slide: None,
            };
            // A capture the control socket asked of this canvas.
            let capture = second.control_capture.take();
            renderer.capture_next(CanvasId::Second, capture.is_some());
            let drawn = renderer.render_on(CanvasId::Second, &frame);
            // On Windows every frame is copied for the window to show, so
            // the control socket takes a copy of its own.
            let copied = renderer.take_captured(CanvasId::Second);
            if let (Some(id), Some(captured)) = (capture, copied.as_ref()) {
                lock.lock().expect("canvas state").control_captured = Some((id, captured.clone()));
            }
            #[cfg(not(target_os = "macos"))]
            if let Some(frames) = &second_frames {
                windows_canvas::publish(frames, copied);
            }
            // Keep drawing this canvas while its tiles arrive.
            second_animating = drawn.is_ok_and(|stats| {
                stats.tiles_coarse > 0
                    || stats.tiles_in_flight > 0
                    || stats.tiles_uploaded > 0
                    || stats.tiles_loading_for_view > 0
            });
        }
        if !draw_main {
            continue;
        }
        let (width, height) = canvas.surface_size;
        if width <= 1 || height <= 1 {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        // While the canvas shows the video mode's preview it is laid out
        // there, and its surface is that place's size.
        let shows_slide = canvas.slide_shown && canvas.slide.is_some();
        if shows_slide && canvas.slide_size.0 > 1 && canvas.slide_size.1 > 1 {
            renderer.resize(canvas.slide_size.0, canvas.slide_size.1);
        } else {
            renderer.resize(width, height);
        }

        if let Some(bench) = &mut bench {
            bench.before_frame(&mut canvas);
        }
        // The scenes are packed again when a slider or the scenes change.
        let version = canvas.scenes.first().map_or(0, |scene| scene.version);
        let stretch_inputs = (canvas.sliders, version, canvas.map_version());
        let repacked = stretched_for != Some(stretch_inputs);
        if repacked {
            let packing = Instant::now();
            gpu_scenes = canvas.gpu_scenes(true);
            unmapped_scenes = None;
            lock.lock().expect("canvas state").gpu_left_out = canvas
                .scenes
                .iter()
                .zip(&gpu_scenes)
                .map(|(scene, (packed, _))| (scene.version, packed.left_out.clone()))
                .collect();
            if timing() {
                eprintln!(
                    "render: packed scenes in {:.1} ms",
                    packing.elapsed().as_secs_f64() * 1e3
                );
            }
            stretched_for = Some(stretch_inputs);
            stretches_version += 1;
        }
        let panes: Vec<Pane> = gpu_scenes
            .iter()
            .enumerate()
            .map(|(index, (scene, peak))| {
                let (viewport, scissor) = canvas.pane_rects(index);
                Pane {
                    scene,
                    peak: *peak,
                    // Each pane's packing is its own. The compositor keeps
                    // one pane's tables and masks, so a single pane uploads
                    // them only when they change; with several panes they
                    // go up for each pane every frame.
                    version: Some(stretches_version * 16 + index as u64),
                    viewport,
                    scissor,
                }
            })
            .collect();
        let frame = Frame {
            view: canvas.view,
            panes: &panes,
            overlay: &canvas.strokes,
            overlay_strength: 1.0,
            crop: canvas.crop,
            show_clipping: canvas.show_clipping,
            show_hdr_range: canvas.show_hdr_range,
            show_gamut: canvas.show_gamut,
            proof: canvas.proof,
            screen_intent: canvas.screen_intent,
            turn: canvas.turn as f32,
            marks: canvas.crop_marks.as_ref().map(|(guides, line)| FrameMarks {
                guides: guides.as_slice(),
                line: *line,
            }),
            still: !main_changed && !redraw && !repacked && bench.is_none(),
            slide: canvas
                .slide
                .as_ref()
                .filter(|_| shows_slide)
                .map(|slide| slide.as_slide()),
        };
        let capture = canvas.capture.take();
        let mut captures = capture.is_some() && options.capture_prefix.is_some();
        let control_capture = canvas.control_capture.take();
        captures |= control_capture.is_some();
        renderer.capture_next(CanvasId::Main, captures);
        let result = renderer.render(&frame);
        // A preview is drawn even while the window shows nothing.
        let mut preview_pending = false;
        match canvas.preview.clone() {
            Some(request) if previewed != Some(request.id) => {
                if preview_scene
                    .as_ref()
                    .is_none_or(|(id, _)| *id != request.id)
                {
                    preview_scene =
                        Some((request.id, GpuScene::new(&request.picture, &canvas.inputs)));
                }
                let scene = &preview_scene.as_ref().expect("the request's scene").1;
                match renderer.preview_picture(
                    request.id,
                    scene,
                    request.crop,
                    export::PREVIEW_SIDE as u32,
                ) {
                    psf_studio_render::Previewed::Ready { width, height, rgb } => {
                        previewed = Some(request.id);
                        preview_scene = None;
                        lock.lock().expect("canvas state").preview_image =
                            Some((request.id, PreviewImage { width, height, rgb }));
                    }
                    psf_studio_render::Previewed::Pending => preview_pending = true,
                }
            }
            Some(_) => {}
            None => {
                if preview_scene.take().is_some() {
                    renderer.stop_preview();
                }
                previewed = None;
            }
        }
        let rendered = renderer.take_captured(CanvasId::Main);
        if let Some(id) = control_capture {
            let mut shared = lock.lock().expect("canvas state");
            match rendered.clone() {
                Some(captured) => shared.control_captured = Some((id, captured)),
                // A frame that was not drawn is captured on the next one.
                None => {
                    shared.canvas.control_capture.get_or_insert(id);
                    shared.dirty = true;
                }
            }
        }
        if let (Some(name), Some(prefix), Some(captured)) =
            (capture, &options.capture_prefix, rendered.as_ref())
        {
            let name: String = name
                .chars()
                .filter(|character| character.is_ascii_alphanumeric())
                .collect();
            let path = format!("{}-{name}.png", prefix.display());
            let (width, height, rgb) =
                captured.rgb8([0, 0, captured.width, captured.height], 1.0, 1);
            if let Err(error) = write_png(&path, width, height, &rgb) {
                eprintln!("could not write {path}: {error}");
            }
        }
        #[cfg(not(target_os = "macos"))]
        windows_canvas::publish(&main_frames, rendered);

        if std::mem::take(&mut canvas.measure_gpu) {
            canvas.gpu_frame_ms = Some(renderer.offscreen_frame_ms(40));
        }
        let now = Instant::now();
        let interval = last_frame
            .replace(now)
            .map(|last| (now - last).as_secs_f32() * 1000.0);

        let stats = match result {
            Ok(stats) => stats,
            Err(error) => {
                // The surface has no texture while the window is covered.
                lock.lock().expect("canvas state").readout.error = Some(error);
                // A sampling asked for while the surface has no texture is
                // read once the surface has one again, which nothing else
                // tells this thread.
                let sampling_waits = canvas
                    .probe
                    .as_ref()
                    .is_some_and(|request| sampled != Some(request.id))
                    || canvas
                        .final_probe
                        .as_ref()
                        .is_some_and(|request| final_sampled != Some(request.id));
                animate |= preview_pending || sampling_waits;
                redraw = true;
                let pause = covered_pause(preview_pending);
                if preview_pending {
                    std::thread::sleep(pause);
                } else {
                    // A new request from the window ends the wait early.
                    let shared = lock.lock().expect("canvas state");
                    if !shared.dirty {
                        drop(wake.wait_timeout(shared, pause).expect("canvas state"));
                    }
                    last_frame = None;
                }
                continue;
            }
        };
        animate = stats.tiles_coarse > 0
            || stats.tiles_in_flight > 0
            || stats.tiles_uploaded > 0
            || stats.tiles_loading_for_view > 0
            || stats.tiles_loading_for_preview > 0
            || stats.tiles_loading_for_samplings != [0; 4]
            || preview_pending;
        redraw = animate;
        // A kept frame is no frame for the pace the window shows, and the
        // thread comes round again as soon as a sampling's patches are
        // read back, so it waits a moment for the GPU.
        let interval = if stats.kept {
            last_frame = None;
            std::thread::sleep(Duration::from_millis(1));
            None
        } else {
            interval
        };
        // A sampling no document asks for any more is stopped.
        if canvas.probe.is_none() && probe_scene.take().is_some() {
            renderer.stop_sampling(ProbeSlot::First);
            sampled = None;
        }
        if canvas.final_probe.is_none() && final_scene.take().is_some() {
            renderer.stop_sampling(ProbeSlot::Second);
            final_sampled = None;
        }
        // The final picture, every Finish step drawn by the GPU, is sampled
        // the same way for the histogram.
        // How far that sampling has got, for the window to show.
        let mut histogram_patches: Option<(usize, usize)> = None;
        if let Some(request) = canvas.final_probe.clone()
            && final_sampled != Some(request.id)
        {
            if final_scene.as_ref().is_none_or(|(id, _)| *id != request.id) {
                let picture = request.scene.picture(&canvas.nudges());
                final_scene = Some((request.id, GpuScene::new(&picture, &canvas.inputs)));
            }
            let scene = &final_scene.as_ref().expect("the request's scene").1;
            let sampling = Instant::now();
            // The patches are inside the request's own crop. The canvas's
            // may be a turned frame or one being set, which is not a
            // rectangle of the document to cut the patches off at.
            let result = renderer.sample_picture(
                ProbeSlot::Second,
                request.id,
                scene,
                request.crop,
                &request.patches,
                request.size,
            );
            if timing() {
                eprintln!(
                    "render: sampled the final picture in {:.1} ms",
                    sampling.elapsed().as_secs_f64() * 1e3
                );
            }
            match result {
                Sampled::Ready(samples) => {
                    final_sampled = Some(request.id);
                    let mut shared = lock.lock().expect("canvas state");
                    shared.final_picture = Some((request.id, Arc::new(samples)));
                    shared.tick_wake.wake();
                }
                Sampled::Pending { done, of } => {
                    histogram_patches = Some((done, of));
                    animate = true;
                }
                // Nothing more is drawn for it. The window says why the
                // histogram is not of this picture.
                Sampled::Failed(why) => {
                    final_sampled = Some(request.id);
                    eprintln!("the picture was not read for the histogram: {why}");
                    histogram_failed = Some((request.id, why));
                }
            }
        }
        // The pixels under the pointer, for the loupe: a square of the
        // pane's own scene at full resolution, read again when the pointer,
        // the scene or a slider moves.
        // The loupe reads the picture, not the map drawn over it.
        let loupe_scenes = if canvas.loupe.is_some() && canvas.signal_map.is_some() {
            &*unmapped_scenes.get_or_insert_with(|| canvas.gpu_scenes(false))
        } else {
            &gpu_scenes
        };
        match canvas
            .loupe
            .and_then(|request| Some((request, loupe_scenes.get(request.pane)?)))
        {
            None => {
                // A reading the pointer left before it was complete is
                // stopped too, so that its tiles are no longer kept.
                loupe_read = None;
                if renderer.is_sampling(ProbeSlot::Third) {
                    renderer.stop_sampling(ProbeSlot::Third);
                }
                let mut shared = lock.lock().expect("canvas state");
                if shared.loupe.take().is_some() {
                    shared.loupe_readings += 1;
                }
            }
            Some((request, (scene, peak))) => {
                // A wider square is drawn than the loupe shows, so a step
                // that reads other pixels has them to read.
                let (origin, size) = loupe::square(request.pixel, canvas.document_size);
                let (drawn_origin, drawn_size) =
                    loupe::drawn_square(request.pixel, canvas.document_size);
                let id = {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    (request, stretches_version).hash(&mut hasher);
                    // Read again when the stacks' numbers are shown.
                    canvas
                        .loupe_stacks
                        .as_ref()
                        .map(Arc::as_ptr)
                        .hash(&mut hasher);
                    canvas
                        .crop
                        .map(|crop| crop.map(f32::to_bits))
                        .hash(&mut hasher);
                    hasher.finish()
                };
                // An upright crop cuts the square read off at its edge. A
                // turned frame, or one being set, is not a rectangle of
                // the document: the whole square is read, and the loupe
                // leaves out the pixels the frame does not hold.
                let cut_off = canvas
                    .crop
                    .filter(|_| canvas.turn == 0.0 && canvas.crop_marks.is_none());
                if loupe_read != Some(id) {
                    match renderer.sample_picture(
                        ProbeSlot::Third,
                        id,
                        scene,
                        cut_off,
                        &[drawn_origin],
                        drawn_size,
                    ) {
                        Sampled::Ready(drawn) => {
                            loupe_read = Some(id);
                            let rgb = loupe::cut(&drawn, drawn_origin, drawn_size, origin, size);
                            let stacks = canvas.loupe_stacks.as_ref().map_or(Vec::new(), |read| {
                                psf_studio_scene::signal_map::read_squares(
                                    &read.store,
                                    &read.stacks,
                                    origin,
                                    size,
                                )
                            });
                            let mut shared = lock.lock().expect("canvas state");
                            shared.loupe = rgb.map(|rgb| {
                                Arc::new(loupe::LoupePixels {
                                    request,
                                    origin,
                                    size,
                                    rgb,
                                    stacks,
                                    peak: *peak,
                                    crop: canvas.crop,
                                    turn: canvas.turn,
                                })
                            });
                            shared.loupe_readings += 1;
                        }
                        Sampled::Pending { .. } => animate = true,
                        // The loupe shows nothing for this reading.
                        Sampled::Failed(_) => {
                            loupe_read = Some(id);
                            let mut shared = lock.lock().expect("canvas state");
                            shared.loupe = None;
                            shared.loupe_readings += 1;
                        }
                    }
                }
            }
        }
        // The combined picture is sampled between frames, a few patches at
        // a time, until every patch is read.
        if let Some(request) = canvas.probe.clone()
            && sampled != Some(request.id)
        {
            if probe_scene
                .as_ref()
                .is_none_or(|(id, _, _)| *id != request.id)
            {
                let nudges = canvas.nudges();
                let combined = request.scene.combined(&nudges);
                probe_scene = Some((request.id, GpuScene::new(&combined, &canvas.inputs), nudges));
            }
            let (_, scene, nudges) = probe_scene.as_ref().expect("the request's scene");
            match renderer.sample_picture(
                ProbeSlot::First,
                request.id,
                scene,
                request.crop,
                &request.patches,
                request.size,
            ) {
                Sampled::Ready(samples) => {
                    sampled = Some(request.id);
                    let mut shared = lock.lock().expect("canvas state");
                    shared.picture = Some(Arc::new(PictureSamples {
                        request,
                        nudges: *nudges,
                        values: Arc::new(samples),
                    }));
                    shared.tick_wake.wake();
                }
                Sampled::Pending { .. } => animate = true,
                // Nothing more is drawn for it. The window says that the
                // picture was not sampled; a change to the picture asks
                // for a new sampling.
                Sampled::Failed(why) => {
                    sampled = Some(request.id);
                    eprintln!("the picture was not sampled: {why}");
                    picture_failed = Some((request.id, why));
                }
            }
        }
        // A Pixel math step's result, read back whole to measure it.
        if canvas.range_probe.is_none() && range_run.take().is_some() {
            renderer.stop_sampling(ProbeSlot::Fourth);
        }
        if let Some(request) = canvas.range_probe.clone()
            && range_done != Some((request.key, request.version))
            && canvas
                .scenes
                .iter()
                .any(|scene| scene.version == request.version)
        {
            if range_run
                .as_ref()
                .is_none_or(|run| (run.key, run.version) != (request.key, request.version))
            {
                let (patches, size) =
                    psf_studio_scene::math_range::patches_over(request.region, RANGE_PATCH);
                range_run = Some(RangeRun {
                    key: request.key,
                    version: request.version,
                    scene: GpuScene::new(&request.picture, &canvas.inputs),
                    patches,
                    size,
                    read: 0,
                    extremes: None,
                });
            }
            let run = range_run.as_mut().expect("the request's measuring");
            // `Some` once the measuring has ended, with the range or with
            // none when the GPU cannot give it.
            let mut ended: Option<Option<[f32; 2]>> = None;
            if !run.scene.left_out.is_empty() {
                // The GPU would draw another picture than the CPU does.
                ended = Some(None);
            } else {
                let batch = &run.patches[run.read..(run.read + RANGE_BATCH).min(run.patches.len())];
                match renderer.sample_picture(
                    ProbeSlot::Fourth,
                    request
                        .key
                        .wrapping_add(request.version)
                        .wrapping_add(run.read as u64),
                    &run.scene,
                    None,
                    batch,
                    run.size,
                ) {
                    Sampled::Ready(samples) => {
                        run.extremes =
                            psf_studio_scene::math_range::extremes_of(&samples, run.extremes);
                        run.read += batch.len();
                        if run.read >= run.patches.len() {
                            ended = Some(Some(run.extremes.unwrap_or([0.0, 0.0])));
                        }
                        animate = true;
                    }
                    Sampled::Pending { .. } => animate = true,
                    Sampled::Failed(why) => {
                        eprintln!("a Pixel math result was not measured on the GPU: {why}");
                        ended = Some(None);
                    }
                }
            }
            let mut state = lock.lock().expect("canvas state");
            state.range_progress = (run.read, run.patches.len());
            if let Some(range) = ended {
                range_done = Some((request.key, request.version));
                state.range_measured = Some((request.key, range));
            }
        }
        if let Some(bench) = &mut bench {
            bench.after_frame(&mut canvas, &stats);
            animate = true;
            if bench.finished {
                let report = bench.report(
                    &canvas,
                    &format!(
                        "{}; surface offers {}",
                        renderer.adapter_summary(),
                        renderer.surface_offers()
                    ),
                    options.vsync,
                    renderer.mean_tile_ms(),
                    lock.lock().expect("canvas state").readout.layer.clone(),
                );
                if let Some(path) = &options.bench_output {
                    let text = serde_json::to_string_pretty(&report).expect("a JSON report");
                    if let Err(error) = std::fs::write(path, text) {
                        eprintln!("could not write {}: {error}", path.display());
                    }
                }
                std::process::exit(0);
            }
        }

        let mut shared = lock.lock().expect("canvas state");
        let readout = &mut shared.readout;
        // The surface has no texture while the window is covered.
        readout.error = renderer.present_error(CanvasId::Main);
        readout.stats = stats;
        readout.histogram_patches = histogram_patches;
        // A failure is of one sampling: it is dropped once the canvas asks
        // for another, or for none.
        let of_request = |failed: &mut Option<(u64, String)>,
                          request: &Option<Arc<PictureRequest>>| {
            let asked = request.as_ref().map(|request| request.id);
            if failed.as_ref().map(|(id, _)| *id) != asked {
                *failed = None;
            }
            failed.clone()
        };
        readout.picture_failed = of_request(&mut picture_failed, &canvas.probe);
        readout.histogram_failed = of_request(&mut histogram_failed, &canvas.final_probe);
        readout.float_tiles = renderer.float_tiles();
        readout.display_space = Some(renderer.display_space());
        readout.bench = bench.as_ref().map(Bench::label);
        if let Some(interval) = interval {
            push(&mut readout.intervals, interval);
        }
        if let Some(input_at) = input_at {
            push(
                &mut readout.input_to_submit_ms,
                (now - input_at).as_secs_f32() * 1000.0,
            );
        }
    }
}

/// A band's brightest sample in its stretch range, as last worked out: the
/// bands it was read from, the band's place in them, the state each
/// band's stretch reads, and the value.
type WhiteReach = (usize, usize, Vec<crate::store_tiles::BandState>, f32);

pub struct Studio {
    #[cfg(target_os = "macos")]
    native_view: NativeView,
    #[cfg(target_os = "macos")]
    /// Keeps the `NSView` that wgpu draws into alive.
    _ns_view: Retained<AnyObject>,
    #[cfg(not(target_os = "macos"))]
    canvas_image: Option<Arc<gpui::RenderImage>>,
    /// The canvas's own surface, where the window has one. Without it the
    /// canvas is drawn as `canvas_image`.
    #[cfg(not(target_os = "macos"))]
    composed: Option<composed_canvas::ComposedCanvas>,
    canvas: CanvasHandle,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where each slider was last drawn, made as a slider is first drawn.
    slider_bounds: RefCell<HashMap<SliderId, Rc<Cell<Bounds<Pixels>>>>>,
    /// Where the Tone curve step's editor was last drawn.
    curve_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// How many presses the curve editor has taken: a press and its drag
    /// are one edit to undo.
    curve_press: u64,
    tool: Tool,
    /// Whether the loupe follows the pointer over the canvas.
    loupe_on: bool,
    /// Whether the loupe shows the stacks' numbers too.
    loupe_numbers: bool,
    /// The map of a stack's signal to noise, as a person chose it.
    signal: signal_noise::SignalView,
    /// The measuring of the open store's stacks, or its result.
    noise: Option<Arc<signal_noise::NoiseTask>>,
    /// Whether the canvas has that result.
    noise_shown: bool,
    /// Where the pointer is while it is over a pane's picture and the
    /// loupe is on.
    loupe_at: Option<Point<Pixels>>,
    drag: Option<Drag>,
    /// The pane a drag on the canvas began in, and the scene under the
    /// pointer there: the drag stays that pane's until the button is let
    /// go, wherever the pointer goes. A split view's other pane has its own
    /// place for every window position, so a drag read there would jump.
    drag_pane: Option<(usize, usize)>,
    /// The tool Space took while it is held to pan
    /// ([`Studio::press_space`]).
    space_tool: Option<Tool>,
    /// The split a wipe or a side-by-side view came from, which its key
    /// goes back to.
    split_before: Option<Split>,
    /// Whether the tree and the inspector are hidden, to give the canvas
    /// the window.
    panels_hidden: bool,
    /// When the work under way began, for the activity mark
    /// ([`Studio::busy_shown`]).
    busy_since: Cell<Option<Instant>>,
    /// The fitted view chosen last, Fit or Fill, which Z goes back to.
    fitted: zoom::Fitted,
    /// The zoom chosen last, which Z comes back to: 100% to begin with.
    zoomed: f64,
    /// The view a double click on the canvas left for 100%: its zoom and
    /// its centre, which the next double click goes back to.
    before_hundred: Option<(f64, [f64; 2])>,
    /// What the window showed of the work under way when the tick last
    /// had it drawn ([`Studio::shown_mark`]), and when that was.
    tick_mark: u64,
    tick_drawn: Instant,
    /// The planes the canvas's scenes wait for and read, as the scene
    /// worker last listed them ([`Studio::scene_planes`]).
    scene_planes: Arc<tools::ScenePlanes>,
    /// When each plane worked out from the whole image was last read, so
    /// one read a moment ago is kept a while.
    plane_reads: Vec<(crate::derived::DerivedKey, Instant)>,
    /// How many measures of a layered stretch's white the store had ended
    /// when the scenes were last built for them
    /// (`StoreTiles::highlights_measured`).
    whites_measured: u64,
    scale_factor: f32,
    /// The document the panes show and edit.
    document: Document,
    /// The selected row of the tree: what the right pane edits, and what
    /// a pane that is not pinned shows.
    selected: Row,
    /// Whether a selected layer is shown without the layers beneath it.
    alone: bool,
    /// Whether the selected row's mask is drawn over the image.
    mask_shown: bool,
    /// Whether the brush takes away from a mask, in place of adding to it.
    brush_removes: bool,
    /// Why the last stroke of the mask brush was not kept, when it was not.
    stroke_refused: Option<String>,
    /// The hue last set on a layer whose color is gray. A gray has no hue
    /// of its own, so the Hue slider keeps its place here until Saturation
    /// is raised.
    gray_hues: HashMap<uuid::Uuid, f32>,
    /// Where the next heal stroke copies from, in document pixels: set by
    /// an Option-click with the Heal tool.
    heal_source: Option<[f64; 2]>,
    /// How far heal strokes copy from, once a source was set: the source
    /// less the first stroke's start, kept for later strokes as a clone
    /// brush keeps it.
    heal_offset: Option<[i64; 2]>,
    /// Whether a heal's copy is matched to the place healed, in place of
    /// copying the source as it is.
    heal_matches: bool,
    /// When the tools run on their own after a change that needs them.
    auto_run: auto_run::AutoRun,
    /// The heal whose source the next click on the picture sets, when a
    /// person asked to pick one.
    heal_pick: Option<heal::HealPick>,
    /// The brush's radius on screen, in points.
    brush_size: f32,
    /// The share of the brush's radius over which a stroke's edge fades,
    /// from 0 (a hard edge) to 1.
    brush_feather: f32,
    /// How strongly the mask brush paints, from 0 to 1: a stroke raises
    /// the mask to this level, or with Erase lowers it by this much.
    brush_opacity: f32,
    /// Where the pointer is over the canvas with a brush in hand, in
    /// document pixels: where the canvas draws the brush's outline.
    brush_at: Option<[f64; 2]>,
    /// The stroke overlay as `refresh_canvas` last built it, without the
    /// brush's outline.
    overlay_base: Vec<Segment>,
    /// The Blur chosen for a row that has no painted mask yet. The row's
    /// first stroke makes the mask with it.
    pending_mask_blur: f32,
    /// The crop being set, while the Crop tool is in hand.
    crop_session: Option<crop_tool::CropSession>,
    /// The ratio the Crop tool keeps the frame to.
    crop_ratio: crop_tool::Ratio,
    /// The width and height of the Crop tool's custom ratio.
    crop_custom: [f64; 2],
    /// The guides the Crop tool draws inside the frame.
    crop_overlay: crop_tool::Overlay,
    /// The golden spiral's orientation, from 0 to 7.
    crop_spiral: u8,
    /// Set when a crop starts or ends, so the next drawing of the canvas
    /// fits the view: to the whole picture when one starts, to the crop
    /// when it ends.
    crop_fit_wanted: bool,
    /// The document's crop when the canvas was last drawn, to fit the view
    /// again when Undo or another picture changes it.
    crop_seen: Option<crate::studio_model::CropRecord>,
    /// Where a protected region being drawn is centred.
    protect_from: Option<[f64; 2]>,
    /// The parts of the picture a person or an assistant pointed at.
    highlights: Vec<highlight::Highlight>,
    /// Where a highlight being drawn is centred.
    highlight_from: Option<[f64; 2]>,
    /// Where the pointer is while a highlight is drawn.
    highlight_edge: Option<[f64; 2]>,
    /// Where a gradient being drawn was pressed.
    gradient_from: Option<[f64; 2]>,
    /// Whether the Gradient tool draws a radial gradient, not a linear one.
    gradient_radial: bool,
    /// Whether the Gradient tool's gradients take away from the mask.
    gradient_removes: bool,
    /// How strongly the next gradient drawn applies, from 0.01 to 1.
    gradient_strength: f32,
    /// Whether the canvas shows the final picture while a mask is selected,
    /// in place of the mask itself.
    mask_shows_picture: bool,
    /// Where a wipe's divider is, as a fraction of the canvas's width.
    wipe: f32,
    /// How the canvas is divided.
    split: Split,
    /// Per pane: the place a pinned pane keeps while the selection moves.
    pins: Vec<Option<Place>>,
    /// What each pane shows now, left to right.
    places: Vec<Place>,
    /// The parts of the tree a person opened or folded.
    folds: crate::studio_model::TreeFolds,
    /// The menu that is open, by its key.
    open_menu: Option<String>,
    /// The window's title as last set.
    window_title: String,
    /// The sections a person folded or unfolded, by their keys.
    toggled: HashSet<&'static str>,
    /// The brush stroke being drawn.
    stroke: Option<Stroke>,
    /// Counts the scenes sent to the canvas.
    scene_version: u64,
    /// The thread that builds the canvas's scenes.
    scene_worker: scene_worker::SceneWorker,
    /// The control socket `psf-studio-mcp` drives Studio through.
    control: Option<control::Control>,
    /// Counts the changes to the bands' samples, so the scene worker makes
    /// its stretch analyses again.
    bands_generation: u64,
    /// Where each band is in a tile, and its samples for the stretch.
    band_info: Arc<Bands>,
    /// The store's bands as opened, without the planes worked out from it.
    base_bands: Arc<Bands>,
    /// Planes worked out from the whole image, and the tasks working out
    /// more.
    derived: Vec<Arc<crate::derived::DerivedPlane>>,
    derive_tasks: Vec<crate::derived::DeriveTask>,
    /// Whether a plane came in, or was dropped, that the canvas does not
    /// draw from yet: the planes are shown together once every task ends.
    derived_unshown: bool,
    /// The measuring of a Pixel math step's result over the whole picture
    /// that is under way: set once it is done.
    range_task: Option<Arc<RangeTask>>,
    /// The range the GPU could not measure, which is measured on the CPU.
    range_not_on_gpu: Option<u64>,
    /// The task that samples every band over the whole image, for the
    /// stretches, while it runs.
    whole_samples: Option<WholeSampling>,
    /// The store being opened, while it is.
    store_opening: Option<tools::StoreOpening>,
    /// Stretch analyses already made, by each band's background strength.
    analysed: Vec<(Vec<BandState>, Arc<Vec<BandStretch>>)>,
    /// The latest samples of the combined picture, with the id of the
    /// sampling they came from, for the output stretches Seiza resolves
    /// from the picture.
    picture_samples: Option<(u64, Arc<Vec<f32>>)>,
    /// The last few samplings of the combined picture, newest first, so a
    /// row selected again draws with its samples at once.
    picture_kept: Vec<(u64, Arc<Vec<f32>>)>,
    /// The id of the sampling last asked for.
    picture_wanted: Option<u64>,
    /// Counts the stores shown, so a sampling of the picture follows a store
    /// that is prepared again.
    source_generation: u64,
    /// Output stretches resolved lately.
    resolved_chains: crate::output_stretch::ResolvedChains,
    /// The measure of the whole picture that corrects what the canvas
    /// resolves from patches of it.
    exact: exact_resolve::ExactResolve,
    /// The histogram of the final picture, while the inspector shows it.
    histogram: Option<Arc<crate::histogram::Histogram>>,
    /// The final picture's samples last read for the histogram, with the
    /// id of the sampling, and the id of the sampling asked for.
    final_samples: Option<(u64, Arc<Vec<f32>>)>,
    final_wanted: Option<u64>,
    /// The version of the scenes that asked for `final_wanted`.
    final_version: u64,
    /// New steps whose starting values wait for a sampling of their
    /// places, the first sampled first.
    measuring: Vec<measured::Measuring>,
    /// The red, green and blue of the sky in the picture the histogram is
    /// of.
    picture_sky: Option<[f32; 3]>,
    /// The brightest value the final picture asked for shows.
    final_peak: f32,
    /// The export of the final picture under way, if any.
    export: Option<Arc<export::ExportRun>>,
    /// Match at the edge under way, if any, and what the last one said.
    edge_match: Option<Arc<edge_match::EdgeMatching>>,
    edge_match_line: String,
    /// The file layers' planes the canvas has, and the files being added,
    /// copied and read for them.
    file_layers: file_layers::FileLayers,
    /// The heals whose match is being measured.
    heal_matching: Vec<heal::Matching>,
    /// The workspace being written or read, if any.
    workspace_task: Option<workspace::WorkspaceTask>,
    /// Imported pictures that are prepared when the run under way ends.
    imported_waiting: workspace::ImportedWaiting,
    /// The PSF Guard panel: servers Studio is connected to, and browsing
    /// them.
    servers: server_panel::ServerPanel,
    /// The open picture's document on a server, when it has one.
    server_save: server_documents::ServerSave,
    /// What the last export said: how far it has got, or how it ended.
    export_line: String,
    /// Why the app chosen under Settings › External editor was not kept,
    /// when it was not.
    editor_line: Option<String>,
    /// The name being typed while the picture is renamed, and the field's
    /// focus.
    renaming: Option<String>,
    /// Whether Setup covers the canvas.
    setup_open: bool,
    /// The one-shot-color stack files the open picture was split from, as
    /// read when Setup was last shown.
    osc_sources: Vec<psf_studio_core::prepare::OscOrigin>,
    /// What the picture's sources folder records about each input's stack,
    /// with the store the folder belongs to, as read when a Stack row was
    /// last selected. `None` until then.
    stack_facts: Option<setup::ReadStackFacts>,
    /// The pictures of the selected Stack row's coverage and rejection
    /// maps, when its stack has maps.
    stack_maps: Option<stack_maps::StackMapPictures>,
    /// The images of map pictures no longer shown, until the window frees
    /// them.
    stale_stack_maps: Vec<Arc<gpui::RenderImage>>,
    /// The Settings page: the catalogs and models Studio reads, and the
    /// installs under way.
    settings: settings::Settings,
    gaia_dr4: gaia_dr4::GaiaDr4,
    rename_focus: Option<gpui::FocusHandle>,
    /// A mask's pixel math while a person types it: the mask, the text so
    /// far, and what is wrong with the text they last tried to apply.
    pub(crate) mask_math: Option<math_editor::MathEdit>,
    mask_math_focus: Option<gpui::FocusHandle>,
    /// The layer, the mask or the step whose trash can a person clicked:
    /// the bar under the inspector asks and waits for Remove or Cancel.
    confirm_remove: Option<uuid::Uuid>,
    /// The recipe a person clicked, by name: Picture setup and the layers
    /// list show what it replaces and wait for Use this recipe or Cancel.
    pub(crate) recipe_asked: Option<&'static str>,
    /// The partial recipe a person clicked, with the changes it would make
    /// to the picture, until they confirm or cancel.
    pub(crate) partial_asked: Option<parts::PartialAsked>,
    /// Whether a TIFF export holds 32-bit floats, in place of 16 bits.
    tiff_float: bool,
    /// Whether a JPEG of an HDR picture is exported as its SDR rendition
    /// alone, with no gain map.
    jpeg_sdr_only: bool,
    /// The long side of an exported file in pixels, for a copy smaller
    /// than the picture. `None` exports the picture's own size.
    export_side: Option<usize>,
    /// The export's format, by extension; `None` is AVIF for an HDR picture
    /// and TIFF otherwise.
    export_format: Option<&'static str>,
    /// The headroom HDR comes back with when it is turned on again.
    last_headroom: f32,
    /// The view stretch: Seiza's stretch, as its settings, that draws a
    /// channel nothing in the view stretches yet. It is for looking only,
    /// so the document does not keep it and no export uses it.
    view_stretch: serde_json::Value,
    /// Whether the inspector shows the view stretch's settings.
    view_stretch_open: bool,
    /// Whether the canvas shows the colors an export has.
    proof: bool,
    /// Whether the Proof panel is open.
    proof_open: bool,
    /// Where the Proof button is in the window.
    proof_button: Rc<Cell<Bounds<Pixels>>>,
    /// Whether the histogram's bars are on a logarithmic scale, which
    /// shows the few bright pixels of a mostly dark picture.
    histogram_log: bool,
    /// Whether the pointer is over the inspector's histogram: the larger
    /// chart shows while it is.
    histogram_hovered: bool,
    /// The setting the next click on the picture sets, while its
    /// eyedropper is armed.
    picking: Option<SliderId>,
    /// The right pane's width, which a drag of its left edge sets.
    panel_width: f32,
    /// The left pane's width, which a drag of its right edge sets.
    tree_width: f32,
    /// Where each slider is, as last drawn or set: a fine drag moves from
    /// there.
    slider_positions: RefCell<HashMap<SliderId, f32>>,
    /// The range of each slider whose value is a number over a straight
    /// scale, as last drawn: a drag lands on its two decimals, and a typed
    /// value is placed in it.
    slider_ranges: RefCell<HashMap<SliderId, sliders::ValueRange>>,
    /// The last band whose brightest sample in its stretch range was
    /// worked out, by the bands it was read from and its place in them,
    /// and the state each band's stretch reads, with that value: where a
    /// stretch's White point reaches.
    white_reach: RefCell<Option<WhiteReach>>,
    /// Where the drag of a slider under way was last anchored.
    slider_grab: Option<sliders::Grab>,
    /// The slider whose value is being typed, with the text so far.
    slider_entry: Option<(SliderId, String)>,
    /// Each slider's label as last drawn, for a slider with no value
    /// range of its own: a typed value is placed where the label shows it.
    slider_labels: RefCell<HashMap<SliderId, String>>,
    /// The search under way for where a slider shows a typed value.
    slider_search: Option<sliders::Search>,
    /// The row and picture the value being typed, and the search, are for.
    slider_owner: Option<sliders::SliderOwner>,
    /// Where the searched slider was before its search started.
    slider_search_from: Option<f32>,
    entry_focus: Option<gpui::FocusHandle>,
    /// Whether a picture has just opened and the canvas has not yet shown
    /// it as the document has it.
    opening: bool,
    /// Whether the list of problems and of what is under way is open.
    problems_open: bool,
    /// The canvas's settings, as chosen: they apply from the next start.
    canvas_settings: canvas_settings::CanvasSettings,
    /// Whether a newer PSF Studio is out.
    update_check: update_notice::UpdateCheck,
    /// Whether the loupe was on before the eyedropper was armed, to put it
    /// back when the pick ends.
    loupe_before_pick: Option<bool>,
    /// Where the View stretch button is in the window, so its panel opens
    /// under it.
    view_stretch_button: Rc<Cell<Bounds<Pixels>>>,
    /// Where to write the parity report, until it is written.
    parity_report: Option<PathBuf>,
    /// The levels in the document's pyramid.
    levels: u8,
    /// The processing tools: which this computer has, and the run in hand.
    tools: tools::Tools,
    /// The document before each edit, for Undo and Redo.
    history: history::History,
    /// The history's changes the file beside the document holds.
    history_kept: u64,
    /// Writes the history's file off the UI thread.
    history_writer: history::HistoryWriter,
    /// Where the tree's rows are scrolled to.
    tree_scroll: gpui::ScrollHandle,
    /// Where the video mode's side panel is scrolled to.
    video_panel_scroll: gpui::ScrollHandle,
    /// Who is editing the document now: a program through the MCP server
    /// while one of its requests is answered, else a person.
    editing: history::Maker,
    /// The edits made through the MCP server, listed over the canvas.
    mcp_feed: mcp_feed::McpFeed,
    /// The picture's snapshots, and how many of their changes their file
    /// holds.
    snapshots: snapshots::Snapshots,
    snapshots_kept: u64,
    /// The snapshot whose × was clicked, which asks before it deletes.
    snapshot_deleting: Option<uuid::Uuid>,
    /// The snapshot being named in its row, and what is typed so far.
    snapshot_renaming: Option<(uuid::Uuid, String)>,
    snapshot_rename_focus: Option<gpui::FocusHandle>,
    /// The input being named in its inspector, with the name typed so
    /// far.
    input_renaming: Option<(String, String)>,
    input_rename_focus: Option<gpui::FocusHandle>,
    /// While a layer or an input's step is dragged: the row of that kind
    /// under the pointer, and whether the pointer is over its lower half,
    /// where a drop places the dragged row below it.
    drop_lower: Option<(uuid::Uuid, bool)>,
    /// The layer or step being dragged while the pointer is over such a
    /// row, for the mark of where it would go.
    drop_dragged: Option<uuid::Uuid>,
    /// The layer whose menu a right click opened, and where.
    layer_menu: Option<(uuid::Uuid, Point<Pixels>)>,
    /// The step whose menu a right click opened: its row, and where.
    step_menu: Option<(Row, Point<Pixels>)>,
    /// The layer whose color picker is open, and where it was opened.
    color_picker: Option<(uuid::Uuid, Point<Pixels>)>,
    /// Where the color picker's field was last drawn.
    color_field_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Counts presses on the color picker's field, so one drag is one step
    /// of Undo.
    color_press: u64,
    /// What the second window shows, and the window while it is open.
    second: second_window::SecondView,
    /// The GPU instance the canvases' surfaces are made from.
    instance: wgpu::Instance,
    /// Where a click on the save mark opened its menu.
    save_menu: Option<Point<Pixels>>,
    /// The window's own focus, so Undo, Redo and other keys reach it when
    /// no control has the keyboard.
    focus: gpui::FocusHandle,
    /// The results of tool steps on layers and the picture the canvas has.
    late: late_tools::Late,
    /// The start page, and the picture remembered for the next launch.
    start: start::Start,
    /// A picture from light frames: the folders chosen on the start page
    /// and what the scan of them found.
    stacking: stacking::Stacking,
    /// The sections of the stacking choices a person opened or closed.
    stack_sections: stack_choices::OpenSections,
    /// How the open picture's stacks stand against its server's, for Setup.
    server_stacks: server_stacks::ServerStacksState,
    new_picture: new_picture::StackFiles,
    /// Setup's list of the open picture's stack files.
    picture_files: new_picture::PictureFiles,
    /// The galaxies, nebulae and clusters of the object catalog on the
    /// open picture.
    sky: sky_objects::PictureObjects,
    /// The search for the open picture's depth planes, while it runs.
    depth_finding: Option<Arc<depth::DepthFinding>>,
    /// How the last search ended, for the control socket.
    depth_searched: Option<depth::DepthSearched>,
    /// The video mode: a fly-through video of the picture, edited as a
    /// timeline of camera stops.
    video: video::VideoMode,
}

impl Studio {
    fn new(mut options: Options, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // What this launch opens: the store given, the example, or the
        // picture open when Studio last ran; with none, the start page.
        let (remembered_row, example) = start::prepare_launch(&mut options);
        // Closing the window quits, once the document is saved here and on
        // its server.
        window.on_window_should_close(cx, |_, cx| {
            server_documents::quit_after_saving(cx);
            false
        });
        let control_wanted = options.control;
        let parity_report = options.parity_report.clone();
        // SAFETY: `NSView` is an AppKit class, windows are opened on the main
        // thread, and the new view is in no other view hierarchy.
        #[cfg(target_os = "macos")]
        let (native_view, ns_view) = unsafe {
            let view: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
            let view: Retained<AnyObject> = msg_send![view, init];
            let native_view = NativeView::new(NonNull::from(&*view).cast(), window, cx)
                .expect("macOS windows composite native views");
            (native_view, view)
        };
        #[cfg(target_os = "macos")]
        native_view.set_background(rgb(0x08080a), cx);

        let (tick_wake, woken) = TickWake::new();
        let canvas = CanvasHandle(Arc::new((
            Mutex::new(Shared {
                tick_wake: tick_wake.clone(),
                canvas: CanvasState::new(),
                new_source: None,
                float_tiles_wanted: None,
                held_sources: Vec::new(),
                dirty: true,
                second: None,
                second_dirty: false,
                second_window: None,
                second_change: None,
                input_at: None,
                readout: Readout::default(),
                picture: None,
                final_picture: None,
                range_measured: None,
                range_progress: (0, 0),
                loupe: None,
                loupe_readings: 0,
                preview_image: None,
                control_captured: None,
                gpu_left_out: Vec::new(),
            }),
            Condvar::new(),
        )));

        let instance = wgpu::Instance::new(canvas_instance_descriptor());
        // SAFETY: the view outlives the surface, because `Studio` holds both
        // and drops the renderer's owner, `canvas`, with itself.
        #[cfg(target_os = "macos")]
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::AppKit(AppKitDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::AppKit(AppKitWindowHandle::new(
                    NonNull::from(&*ns_view).cast(),
                )),
            })
        }
        .map(Some)
        .map_err(|error| error.to_string());
        // The canvas's own surface, unless the launch asked for the sRGB
        // image or the window has none.
        #[cfg(not(target_os = "macos"))]
        let (mut composed, surface, window_surface) = match (options.output != "srgb8")
            .then(|| composed_canvas::open(&instance, window, cx))
        {
            Some(Ok(opened)) => (
                Some(opened.canvas),
                Some(opened.surface),
                opened.window.map(|surface| WindowSurface {
                    surface,
                    handle: opened.window_handle,
                }),
            ),
            Some(Err(error)) => {
                if cfg!(windows) {
                    eprintln!("The canvas is drawn in the window, in SDR: {error}.");
                }
                (None, None, None)
            }
            None => (None, None, None),
        };
        #[cfg(not(target_os = "macos"))]
        let surface: Result<Option<wgpu::Surface<'static>>, String> = Ok(surface);
        #[cfg(not(target_os = "macos"))]
        let main_frames = windows_canvas::frames(window, cx, |studio| &mut studio.canvas_image);
        let workers = std::thread::available_parallelism()
            .map(|count| count.get().saturating_sub(4).max(2))
            .unwrap_or(4);
        // The document the picture keeps: the one given, or the one beside
        // the store. It is read from, and saved to, the same path.
        let document_path = options
            .document
            .clone()
            .or_else(|| Some(options.open.as_ref()?.with_extension("json")));
        let tools = tools::Tools::new(&options);
        // A document that cannot be read is reported and the default flow
        // opens in its place, unsaved, so the file is left as it is. A
        // picture with no document yet gets one.
        let mut unreadable = None;
        let opened = document_path.as_ref().and_then(|path| {
            if !path.exists() {
                return None;
            }
            std::fs::read_to_string(path)
                .map_err(|error| error.to_string())
                .and_then(|text| Document::from_json(&text).map_err(|error| error.to_string()))
                .map_err(|error| unreadable = Some(format!("{}: {error}", path.display())))
                .ok()
        });
        // A store with a readable document beside it opens on a thread of
        // its own, after the window shows: the document's steps show at
        // once, and the canvas draws the store once it is open. A store
        // with no document needs its inputs' names for the default flow
        // first, so it opens before.
        let deferred = options
            .open
            .clone()
            .zip(document_path.clone())
            .filter(|_| opened.is_some());
        let opening = Instant::now();
        let source = match &deferred {
            Some(_) => Ok((
                Arc::new(crate::store_tiles::Blank) as Arc<dyn psf_studio_render::TileSource>,
                Bands::default(),
            )),
            // No picture: the canvas is blank under the start page.
            None if options.open.is_none() && !example => Ok((
                Arc::new(crate::store_tiles::Blank) as Arc<dyn psf_studio_render::TileSource>,
                Bands::default(),
            )),
            None => {
                crate::store_tiles::source(options.open.as_deref(), settings::photometry_source())
            }
        };
        if timing() && deferred.is_none() {
            eprintln!(
                "store: opened in {:.1} ms before the window",
                opening.elapsed().as_secs_f64() * 1e3
            );
        }
        let (source, band_info) = match source {
            Ok((source, bands)) => (Ok(source), Arc::new(bands)),
            Err(error) => (Err(error), Arc::<Bands>::default()),
        };
        let bands = band_info.len();
        let mut levels = 1;
        let renderer = surface
            .and_then(|surface| {
                let output = output(&options, surface.is_some())?;
                Ok((surface, output, source?))
            })
            .and_then(|(surface, output, source)| {
                // A frame presented wakes the render thread, which waits
                // for it before it draws that canvas again.
                let presented: psf_studio_render::Presented = Arc::new({
                    let handle = canvas.clone();
                    move || {
                        let _held = handle.0 .0.lock().expect("canvas state");
                        handle.0 .1.notify_all();
                    }
                });
                // A GPU that cannot present to the canvas's own surface, as
                // one without DirectX 12 cannot, draws the canvas as an
                // image in the window.
                #[cfg(not(target_os = "macos"))]
                let (surface, output) = if surface.is_some() {
                    match pollster::block_on(Renderer::new(
                        &instance,
                        surface,
                        tile_cache_bytes(),
                        workers,
                        source.clone(),
                        output,
                        presented.clone(),
                    )) {
                        Ok(renderer) => return Ok(renderer),
                        Err(error) => {
                            eprintln!("The canvas is drawn in the window, in SDR: {error}.");
                            composed = None;
                            (None, self::output(&options, false)?)
                        }
                    }
                } else {
                    (surface, output)
                };
                pollster::block_on(Renderer::new(
                    &instance,
                    surface,
                    tile_cache_bytes(),
                    workers,
                    source,
                    output,
                    presented,
                ))
            });
        match renderer {
            Ok(renderer) => {
                let pyramid = renderer.pyramid();
                levels = pyramid.levels;
                {
                    let mut shared = canvas.0 .0.lock().expect("canvas state");
                    shared.canvas.document_size = (pyramid.width, pyramid.height);
                    shared.canvas.band_count = bands;
                    shared.canvas.inputs = Arc::new(band_info.gpu_inputs());
                }
                let handle = canvas.clone();
                std::thread::Builder::new()
                    .name("canvas".into())
                    .spawn(move || {
                        render_thread(
                            handle,
                            renderer,
                            options,
                            #[cfg(not(target_os = "macos"))]
                            main_frames,
                            #[cfg(not(target_os = "macos"))]
                            window_surface,
                        )
                    })
                    .expect("spawning the render thread");
            }
            Err(error) => canvas.0 .0.lock().expect("canvas state").readout.error = Some(error),
        }

        // Requests from the control socket are answered within a few
        // frames, as a person's clicks are.
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
            let updated = this.update(cx, |this, cx| {
                this.control.as_ref()?;
                if this.follow_control() {
                    cx.notify();
                }
                this.follow_second_wanted(cx);
                this.control
                    .as_mut()
                    .map(|control| (std::mem::take(&mut control.inputs), control.resize.take()))
            });
            let Ok(asked) = updated else {
                break;
            };
            let (inputs, resize) = asked.unwrap_or_default();
            if let Some([width, height]) = resize {
                let resized = cx.update(|window, _| {
                    window.resize(gpui::size(gpui::px(width), gpui::px(height)));
                });
                if resized.is_err() {
                    break;
                }
            }
            // Sent once Studio is no longer being updated, since the
            // window hands each one to Studio's own listener.
            for input in inputs {
                let sent = cx.update(|window, cx| {
                    window.dispatch_event(input, cx);
                });
                if sent.is_err() {
                    break;
                }
            }
        })
        .detach();

        // The loupe is drawn again as soon as the render thread has read
        // its pixels, not at the panel's pace.
        cx.spawn(async move |this, cx| {
            let mut drawn = 0;
            // With the loupe on, its pixels show within a frame of being
            // read; with it off there is nothing to wait for.
            let mut pause = Duration::from_millis(100);
            loop {
                cx.background_executor().timer(pause).await;
                // Looked at without updating Studio: an update has the
                // window drawn again, and this runs thirty times a second.
                let readings = this.read_with(cx, |this, _| {
                    this.loupe_on
                        .then(|| this.canvas.read(|shared| shared.loupe_readings))
                });
                pause = Duration::from_millis(match readings {
                    Ok(Some(_)) => 8,
                    _ => 100,
                });
                match readings {
                    Ok(Some(readings)) if readings != drawn => {
                        drawn = readings;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        })
        .detach();

        // The render thread draws on its own; the panel's numbers follow it.
        // The tick runs at each beat, and at once when work off the UI
        // thread wakes it.
        let beat = tick_wake.clone();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK_BEAT).await;
            if !beat.beat() {
                break;
            }
        })
        .detach();
        cx.spawn(async move |this, cx| loop {
            if woken.recv().await.is_err() {
                break;
            }
            let updated = this.update(cx, |this, cx| {
                this.follow_tools();
                this.follow_stack_facts();
                this.follow_stacking();
                this.follow_server_stacks();
                this.follow_links();
                // The scenes first: they say which sampling is wanted, and
                // the picture's samples are taken in only for that one.
                this.follow_scenes();
                this.follow_picture();
                this.follow_noise();
                this.follow_exact_resolve();
                this.follow_export();
                this.follow_edge_match();
                this.follow_depth_search();
                this.follow_video();
                this.follow_file_layers();
                this.follow_heal_matches();
                this.follow_workspace();
                this.follow_servers();
                this.follow_server_save();
                // The window in front: this app has the active window.
                this.follow_newer_revision(cx.active_window().is_some());
                this.follow_quit(cx);
                this.follow_derived();
                this.follow_store_opening();
                this.follow_start();
                this.follow_settings();
                this.follow_gaia_dr4();
                this.follow_update_check();
                this.follow_late();
                this.follow_auto_run();
                // Every change is kept: the document is saved as soon as it
                // differs from the file.
                this.save_document();
                this.keep_history();
                this.keep_snapshots();
                #[cfg(target_os = "macos")]
                {
                    // SAFETY: the view is alive and this runs on the main thread.
                    let layer = unsafe { layer_description(&this._ns_view) };
                    let mut shared = this.canvas.0 .0.lock().expect("canvas state");
                    shared.readout.layer_extended =
                        layer.as_ref().is_some_and(|(_, extended)| *extended);
                    shared.readout.layer = layer.map(|(described, _)| described);
                }
                // The window is drawn again when something it shows has
                // changed since it was last drawn, and at a slow beat for
                // anything this does not watch. Drawn at every tick, a
                // window with many rows held a third of a core while
                // nothing on it changed.
                let mark = this.shown_mark();
                let now = Instant::now();
                if mark != this.tick_mark || now.duration_since(this.tick_drawn) >= IDLE_REDRAW {
                    this.tick_mark = mark;
                    this.tick_drawn = now;
                    cx.notify();
                }
            });
            if updated.is_err() {
                break;
            }
        })
        .detach();

        let was_opened = opened.is_some();
        let mut document = opened.unwrap_or_else(|| panes::flow_document(&band_info.names));
        adopt(&mut document);
        let scene_worker = scene_worker::SceneWorker::start(canvas.clone(), tick_wake.clone());
        let video = video::VideoMode::new(tick_wake.clone(), canvas.clone());
        let mut studio = Self {
            #[cfg(target_os = "macos")]
            native_view,
            #[cfg(target_os = "macos")]
            _ns_view: ns_view,
            #[cfg(not(target_os = "macos"))]
            canvas_image: None,
            #[cfg(not(target_os = "macos"))]
            composed,
            canvas,
            canvas_bounds: Rc::default(),
            slider_bounds: RefCell::default(),
            curve_bounds: Rc::default(),
            curve_press: 0,
            tool: Tool::Pan,
            loupe_on: false,
            loupe_numbers: false,
            signal: Default::default(),
            noise: None,
            noise_shown: false,
            loupe_at: None,
            drag: None,
            drag_pane: None,
            space_tool: None,
            split_before: None,
            panels_hidden: false,
            busy_since: Cell::new(None),
            fitted: zoom::Fitted::Fit,
            zoomed: 1.0,
            before_hundred: None,
            tick_mark: 0,
            tick_drawn: Instant::now(),
            scene_planes: Default::default(),
            plane_reads: Vec::new(),
            whites_measured: 0,
            scale_factor: window.scale_factor(),
            document,
            selected: Row::Final,
            alone: false,
            mask_shown: false,
            brush_removes: false,
            stroke_refused: None,
            gray_hues: HashMap::new(),
            heal_source: None,
            heal_offset: None,
            heal_matches: true,
            auto_run: auto_run::AutoRun::default(),
            heal_pick: None,
            brush_size: brush::DEFAULT_SIZE,
            brush_feather: brush::DEFAULT_FEATHER,
            brush_opacity: 1.0,
            brush_at: None,
            overlay_base: Vec::new(),
            pending_mask_blur: 0.0,
            crop_session: None,
            crop_ratio: crop_tool::Ratio::Free,
            crop_custom: [1.0, 1.0],
            crop_overlay: crop_tool::Overlay::Thirds,
            crop_spiral: 0,
            crop_fit_wanted: false,
            crop_seen: None,
            protect_from: None,
            highlights: Vec::new(),
            highlight_from: None,
            highlight_edge: None,
            gradient_from: None,
            gradient_radial: false,
            gradient_removes: false,
            gradient_strength: 1.0,
            mask_shows_picture: false,
            wipe: 0.5,
            split: Split::WithPicture,
            pins: Vec::new(),
            places: Vec::new(),
            folds: Default::default(),
            open_menu: None,
            window_title: String::new(),
            toggled: HashSet::new(),
            stroke: None,
            scene_version: 0,
            scene_worker,
            control: control_wanted.then(control::Control::start).flatten(),
            bands_generation: 0,
            base_bands: band_info.clone(),
            band_info,
            analysed: Vec::new(),
            derived: Vec::new(),
            derive_tasks: Vec::new(),
            derived_unshown: false,
            range_task: None,
            range_not_on_gpu: None,
            whole_samples: None,
            store_opening: None,
            picture_samples: None,
            picture_kept: Vec::new(),
            picture_wanted: None,
            source_generation: 0,
            resolved_chains: Default::default(),
            exact: Default::default(),
            histogram: None,
            final_samples: None,
            picture_sky: None,
            final_wanted: None,
            final_version: 0,
            measuring: Vec::new(),
            final_peak: 1.0,
            export: None,
            edge_match: None,
            edge_match_line: String::new(),
            file_layers: Default::default(),
            heal_matching: Vec::new(),
            workspace_task: None,
            imported_waiting: Default::default(),
            servers: Default::default(),
            server_save: server_documents::ServerSave::new(),
            export_line: String::new(),
            editor_line: None,
            renaming: None,
            setup_open: false,
            osc_sources: Vec::new(),
            stack_facts: None,
            stack_maps: None,
            stale_stack_maps: Vec::new(),
            settings: settings::Settings::new(),
            gaia_dr4: gaia_dr4::GaiaDr4::default(),
            rename_focus: None,
            mask_math: None,
            mask_math_focus: None,
            confirm_remove: None,
            recipe_asked: None,
            partial_asked: None,
            tiff_float: false,
            jpeg_sdr_only: false,
            export_side: None,
            export_format: None,
            last_headroom: crate::tone_step::DEFAULT_HEADROOM,
            view_stretch: panes::new_stretch("auto-mtf"),
            view_stretch_open: false,
            proof: false,
            proof_open: false,
            proof_button: Rc::default(),
            histogram_log: false,
            histogram_hovered: false,
            picking: None,
            panel_width: canvas_settings::CanvasSettings::load()
                .panel_width
                .unwrap_or(PANEL_WIDTH),
            tree_width: canvas_settings::CanvasSettings::load()
                .tree_width
                .unwrap_or(STEPS_WIDTH),
            slider_positions: RefCell::default(),
            slider_ranges: RefCell::default(),
            white_reach: RefCell::default(),
            slider_grab: None,
            slider_entry: None,
            slider_labels: RefCell::default(),
            slider_search: None,
            slider_owner: None,
            slider_search_from: None,
            entry_focus: None,
            opening: false,
            problems_open: false,
            canvas_settings: canvas_settings::CanvasSettings::load(),
            update_check: update_notice::UpdateCheck::default(),
            loupe_before_pick: None,
            view_stretch_button: Rc::default(),
            parity_report,
            levels,
            tools,
            history: history::History::default(),
            history_kept: 0,
            history_writer: history::HistoryWriter::default(),
            tree_scroll: gpui::ScrollHandle::new(),
            video_panel_scroll: gpui::ScrollHandle::new(),
            editing: history::Maker::Person,
            mcp_feed: mcp_feed::McpFeed::default(),
            snapshots: snapshots::Snapshots::default(),
            snapshots_kept: 0,
            snapshot_deleting: None,
            snapshot_renaming: None,
            snapshot_rename_focus: None,
            input_renaming: None,
            input_rename_focus: None,
            drop_lower: None,
            drop_dragged: None,
            layer_menu: None,
            step_menu: None,
            color_picker: None,
            color_field_bounds: Rc::default(),
            color_press: 0,
            save_menu: None,
            second: second_window::SecondView::default(),
            instance: instance.clone(),
            focus: cx.focus_handle(),
            late: late_tools::Late::default(),
            start: start::Start::new(example),
            stacking: stacking::Stacking::default(),
            stack_sections: stack_choices::OpenSections::read(),
            server_stacks: server_stacks::ServerStacksState::default(),
            new_picture: new_picture::StackFiles::default(),
            picture_files: new_picture::PictureFiles::default(),
            sky: sky_objects::PictureObjects::default(),
            depth_finding: None,
            depth_searched: None,
            video,
        };
        psf_studio_core::studio::layer_color::set_new_layer_colors(
            studio.canvas_settings.new_layer_colors,
        );
        // The row selected when Studio last ran, while the document has it.
        if let Some(row) = remembered_row.filter(|row| start::row_in(&studio.document, row)) {
            studio.selected = row;
            // A Stack row selected here shows its facts from the start.
            studio.follow_stack_facts();
        }
        // The patches read as the store opened stand in until every band
        // is sampled over the whole image.
        studio.start_whole_samples();
        // The store was prepared for the document it is opened with, and
        // may hold inputs the document has not listed yet.
        if was_opened {
            studio.document_is_saved();
        }
        if let Some(why) = unreadable {
            studio.keep_document_unsaved(format!(
                "Not saved: the document could not be read ({why})"
            ));
        }
        studio.take_in_new_inputs();
        studio.tools_are_prepared(None);
        // Undo goes back no further than the document as it opened.
        studio.history.reset(studio.document.to_json());
        studio.restore_history();
        studio.restore_snapshots();
        window.focus(&studio.focus, cx);
        studio.refresh_canvas();
        if let Some((store, document_path)) = deferred {
            let document = studio.document.clone();
            studio.open_store(store, Some((document_path, document)), None);
        }
        studio
    }

    /// Converts a window position to document pixels, in the pane the
    /// position is over.
    fn to_document(&self, position: Point<Pixels>) -> [f64; 2] {
        self.pane_and_document(position).1
    }

    /// The pane a window position is over, and the document point there. A
    /// wipe's two scenes share a pane, each on its own side of the divider.
    fn pane_and_document(&self, position: Point<Pixels>) -> (usize, [f64; 2]) {
        let bounds = self.canvas_bounds.get();
        let scale = self.scale_factor as f64;
        let x = f64::from(position.x - bounds.origin.x) * scale;
        let y = f64::from(position.y - bounds.origin.y) * scale;
        self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            let count = canvas.scenes.len().max(1);
            let (at, over) = self
                .drag_pane
                .filter(|(at, over)| *at < count && *over < count)
                .unwrap_or_else(|| Self::pane_under(canvas, count, [x, y]));
            let pane = canvas.pane(at);
            (
                over,
                canvas.document_at([
                    x - pane[0] as f64 - pane[2] as f64 / 2.0,
                    y - pane[1] as f64 - pane[3] as f64 / 2.0,
                ]),
            )
        })
    }

    /// The pane whose place a canvas position is read in, and the scene the
    /// position is over, for `position` in canvas pixels.
    fn pane_under(canvas: &CanvasState, count: usize, [x, y]: [f64; 2]) -> (usize, usize) {
        let at = (0..count)
            .rev()
            .find(|index| {
                let pane = canvas.pane(*index);
                x >= pane[0] as f64 && y >= pane[1] as f64
            })
            .unwrap_or(0);
        let over = (0..count)
            .find(|index| {
                let part = canvas.pane_rects(*index).1;
                x >= part[0] as f64
                    && x < (part[0] + part[2]) as f64
                    && y >= part[1] as f64
                    && y < (part[1] + part[3]) as f64
            })
            .unwrap_or(0);
        (at, over)
    }

    /// Keeps a drag on the canvas in the pane it begins in, at `position`.
    fn lock_drag_pane(&mut self, position: Point<Pixels>) {
        let bounds = self.canvas_bounds.get();
        let scale = self.scale_factor as f64;
        let x = f64::from(position.x - bounds.origin.x) * scale;
        let y = f64::from(position.y - bounds.origin.y) * scale;
        self.drag_pane = Some(self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            Self::pane_under(canvas, canvas.scenes.len().max(1), [x, y])
        }));
    }

    /// The brush's radius in document pixels at the current zoom.
    fn brush_radius(&self) -> f32 {
        let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
        (f64::from(self.brush_size) * self.scale_factor as f64 / zoom) as f32
    }

    /// A window position as a fraction of the canvas's width.
    fn across_canvas(&self, position: Point<Pixels>) -> f32 {
        let bounds = self.canvas_bounds.get();
        f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.0)
    }

    fn canvas_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // Whatever the press starts stays in the pane it is in.
        self.lock_drag_pane(event.position);
        if self.loupe_on {
            self.point_loupe(event.position);
        }
        // A press on a wipe's divider moves the divider.
        let on_divider = self.split == Split::Wipe && {
            let reach = 8.0 / f32::from(self.canvas_bounds.get().size.width).max(1.0);
            (self.across_canvas(event.position) - self.wipe).abs() < reach
        };
        if on_divider {
            self.drag = Some(Drag::Divider);
            return;
        }
        // A click with an eyedropper armed sets its setting from the
        // picture there.
        if self.picking.is_some() {
            let at = self.to_document(event.position);
            if let Err(why) = self.pick_at(at) {
                self.say(&format!("Nothing was picked: {why}."));
            }
            self.drag = None;
            cx.notify();
            return;
        }
        // A click after Pick a point on a selected heal: that heal's source,
        // as the place the start of its stroke copies from.
        if let Some(heal::HealPick::Step(step)) = self.heal_pick {
            self.heal_pick = None;
            let at = self.to_document(event.position);
            let start = self
                .document
                .step(step)
                .and_then(|(_, step)| match &step.kind {
                    StepKind::Heal { stroke, .. } => stroke.points.first().copied(),
                    StepKind::Operation { .. } => None,
                });
            if let Some(start) = start {
                let offset = [
                    (at[0] - f64::from(start[0])).round() as i64,
                    (at[1] - f64::from(start[1])).round() as i64,
                ];
                self.change_heal(step, Some(Some(offset)), None);
            }
            self.drag = None;
            cx.notify();
            return;
        }
        // A double click with the Pan tool goes between 100% and the view
        // before it, as a click on the picture does in Lightroom.
        if event.click_count == 2 && self.tool == Tool::Pan {
            let at = self.to_document(event.position);
            self.double_click_zoom(at);
            self.drag = None;
            cx.notify();
            return;
        }
        self.drag = Some(Drag::Canvas(event.position));
        if self.tool == Tool::Crop {
            self.crop_press(self.to_document(event.position));
            return;
        }
        if self.tool == Tool::Protect {
            if self.selected_background_step().is_some() {
                self.protect_from = Some(self.to_document(event.position));
            }
            return;
        }
        if self.tool == Tool::Highlight {
            self.highlight_from = Some(self.to_document(event.position));
            self.highlight_edge = None;
            return;
        }
        if self.tool == Tool::Gradient {
            if self.gradient_target().is_some() {
                self.gradient_from = Some(self.to_document(event.position));
            }
            return;
        }
        let picks = self.tool == Tool::Heal && self.heal_pick.take().is_some();
        if self.tool == Tool::Heal && (event.modifiers.alt || picks) {
            // Option-click, or a click after Pick a point: where the next
            // heal copies from.
            self.heal_source = Some(self.to_document(event.position));
            self.heal_offset = None;
            self.drag = None;
            // The canvas marks the source.
            self.refresh_canvas();
            cx.notify();
            return;
        }
        if self.tool != Tool::Pan {
            let at = self.to_document(event.position);
            if self.tool == Tool::Heal
                && let Some(source) = self.heal_source.take()
            {
                self.heal_offset = Some([
                    (source[0] - at[0]).round() as i64,
                    (source[1] - at[1]).round() as i64,
                ]);
            }
            // The stroke's own segments join the overlay from here; the
            // brush's outline comes back when the stroke ends.
            self.hide_brush_outline();
            self.stroke = Some(Stroke {
                points: vec![[at[0] as f32, at[1] as f32]],
                radius: self.brush_radius(),
                hardness: self.brush_hardness(),
                mode: StrokeMode::Add,
                // The mask brush paints at its Opacity. A heal's stroke
                // has none: the heal step has an opacity of its own.
                opacity: (self.tool == Tool::Brush).then_some(self.brush_opacity),
            });
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.loupe_on {
            self.point_loupe(event.position);
            cx.notify();
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.drag_pane = None;
            // The brush's outline follows the pointer over the canvas.
            self.point_brush(event.position);
            return;
        }
        self.point_brush(event.position);
        match self.drag {
            Some(Drag::Slider(id)) => {
                self.drag_slider(id, event.position.x, event.modifiers.shift);
                cx.notify();
            }
            Some(Drag::CurvePoint(index)) => {
                self.curve_dragged(index, event.position);
                cx.notify();
            }
            Some(Drag::ColorField(id)) => {
                self.color_field_moved(id, event.position);
                cx.notify();
            }
            Some(Drag::VideoTime) => {
                self.video_time_dragged(event.position);
                cx.notify();
            }
            Some(Drag::VideoBlock(drag)) => {
                self.video_block_dragged(drag, event.position);
                cx.notify();
            }
            Some(Drag::Panel) => {
                let window_width = f32::from(window.viewport_size().width);
                self.panel_width = canvas_settings::panel_width_for(
                    window_width - f32::from(event.position.x),
                    window_width,
                );
                cx.notify();
            }
            Some(Drag::Tree) => {
                let window_width = f32::from(window.viewport_size().width);
                self.tree_width =
                    canvas_settings::panel_width_for(f32::from(event.position.x), window_width);
                cx.notify();
            }
            Some(Drag::Divider) => {
                self.wipe = self.across_canvas(event.position).clamp(0.02, 0.98);
                let wipe = self.wipe;
                self.canvas.edit(|canvas| canvas.wipe = Some(wipe));
                cx.notify();
            }
            Some(Drag::Canvas(last)) if last != event.position => {
                let from = self.to_document(last);
                let to = self.to_document(event.position);
                let (tool, radius) = (self.tool, self.brush_radius());
                let hardness = self.brush_hardness();
                // A heal's stroke shows in full.
                let brush_opacity = if tool == Tool::Brush {
                    self.brush_opacity
                } else {
                    1.0
                };
                // The region being drawn shows as its outline, with the
                // step's others.
                if let (Tool::Protect, Some(center)) = (tool, self.protect_from) {
                    let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
                    let line = (1.5 * self.scale_factor as f64 / zoom) as f32;
                    let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
                    let (width, height) = (width.max(2) as f32, height.max(2) as f32);
                    let drawn = serde_json::json!({
                        "kind": "ellipse",
                        "center": [center[0] / f64::from(width - 1.0), center[1] / f64::from(height - 1.0)],
                        "radii": [(to[0] - center[0]).abs() / f64::from(width), (to[1] - center[1]).abs() / f64::from(height)],
                    });
                    let mut outlines = self.protected_outlines(line);
                    outlines.extend(protect::outline_of(&drawn, width, height, line));
                    self.canvas.edit(|canvas| {
                        canvas.strokes_replaced += 1;
                        canvas.strokes = outlines;
                    });
                    self.drag = Some(Drag::Canvas(event.position));
                    cx.notify();
                    return;
                }
                // The window draws the highlight being drawn from where
                // the pointer is.
                if tool == Tool::Highlight && self.highlight_from.is_some() {
                    self.highlight_edge = Some(to);
                    self.drag = Some(Drag::Canvas(event.position));
                    cx.notify();
                    return;
                }
                // The gradient being drawn shows as its guides, with the
                // mask's others.
                if let (Tool::Gradient, Some(pressed)) = (tool, self.gradient_from) {
                    let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
                    let line = (1.5 * self.scale_factor as f64 / zoom) as f32;
                    let outlines = self.gradient_outlines_with(pressed, to, line);
                    self.canvas.edit(|canvas| {
                        canvas.strokes_replaced += 1;
                        canvas.strokes = outlines;
                    });
                    self.drag = Some(Drag::Canvas(event.position));
                    cx.notify();
                    return;
                }
                // The crop frame is resized, moved or turned.
                if tool == Tool::Crop {
                    self.crop_drag(to);
                    self.drag = Some(Drag::Canvas(event.position));
                    cx.notify();
                    return;
                }
                self.canvas.edit(|canvas| match tool {
                    Tool::Pan => {
                        canvas.view.center[0] -= to[0] - from[0];
                        canvas.view.center[1] -= to[1] - from[1];
                    }
                    // The canvas shows a stroke as mask coverage while it is
                    // drawn, for the brush and for healing alike.
                    Tool::Crop | Tool::Protect | Tool::Gradient | Tool::Highlight => {}
                    Tool::Brush | Tool::Heal => canvas.strokes.push(Segment {
                        from: [from[0] as f32, from[1] as f32],
                        to: [to[0] as f32, to[1] as f32],
                        radius,
                        hardness,
                        // As the stroke will be kept: at the brush's
                        // Opacity, once along its length.
                        value: brush_opacity,
                        blend: seiza_compose::picture::SegmentBlend::Raise,
                    }),
                });
                if let Some(stroke) = &mut self.stroke {
                    stroke.points.push([to[0] as f32, to[1] as f32]);
                }
                self.drag = Some(Drag::Canvas(event.position));
            }
            _ => {}
        }
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The release is read in the pane the drag began in, and ends it.
        self.released(event, window, cx);
        self.drag_pane = None;
    }

    fn released(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A new width of the right pane is kept for the next start.
        if matches!(self.drag, Some(Drag::Panel | Drag::Tree)) {
            self.keep_panel_width();
        }
        // The timeline is drawn to the video's new length once a drag of
        // one of its blocks ends.
        if matches!(self.drag, Some(Drag::VideoBlock(_))) {
            cx.notify();
        }
        self.drag = None;
        self.slider_grab = None;
        if let Some(center) = self.protect_from.take() {
            let edge = self.to_document(event.position);
            self.add_protected_ellipse(center, edge);
            self.refresh_canvas();
            cx.notify();
            return;
        }
        if let Some(center) = self.highlight_from.take() {
            self.highlight_edge = None;
            let edge = self.to_document(event.position);
            if let Some(drawn) = highlight::Highlight::drawn(center, edge, highlight::By::Person) {
                self.add_highlight(drawn);
            }
            self.refresh_canvas();
            cx.notify();
            return;
        }
        if let Some(pressed) = self.gradient_from.take() {
            let released = self.to_document(event.position);
            self.add_drawn_gradient(pressed, released);
            self.refresh_canvas();
            cx.notify();
            return;
        }
        if self.tool == Tool::Crop {
            self.crop_release();
            cx.notify();
            return;
        }
        if let Some(stroke) = self.stroke.take() {
            self.commit_stroke(stroke);
            cx.notify();
        }
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // With the start page showing, or no picture open, there is
        // nothing to pan or zoom.
        if self.start_shown() {
            return;
        }
        let anchor = self.to_document(event.position);
        let scale_factor = self.scale_factor as f64;
        let (delta, zooms) = (event.delta, event.modifiers.secondary(cx));
        self.canvas.edit(|canvas| match delta {
            // A trackpad scroll pans; with a modifier, or from a wheel, it zooms.
            ScrollDelta::Pixels(delta) if !zooms => {
                canvas.pan_by([
                    f64::from(delta.x) * scale_factor,
                    f64::from(delta.y) * scale_factor,
                ]);
            }
            delta => {
                let steps = match delta {
                    ScrollDelta::Pixels(delta) => f64::from(delta.y) * 0.01,
                    ScrollDelta::Lines(delta) => delta.y as f64 * 0.25,
                };
                canvas.zoom_about(anchor, steps.exp());
            }
        });
        // The picture moved under the pointer.
        if self.loupe_on {
            self.point_loupe(event.position);
        }
        // A zoom changes how much of the picture the brush covers.
        self.brush_view_changed(event.position);
    }

    /// A trackpad pinch zooms about the point between the fingers.
    ///
    /// The listener takes every pinch in the window as it arrives and
    /// keeps those over the canvas. A listener on the canvas alone hears
    /// nothing after a key press until the pointer moves, since a pinch
    /// does not move it.
    fn pinch(&mut self, event: &PinchEvent, _: &mut Window, _: &mut Context<Self>) {
        if self.setup_open
            || self.settings_shown()
            || self.start_shown()
            || !self.canvas_bounds.get().contains(&event.position)
        {
            return;
        }
        let anchor = self.to_document(event.position);
        // macOS reports each step of a pinch as the change in scale it adds.
        let factor = (1.0 + f64::from(event.delta)).max(0.01);
        self.canvas.edit(|canvas| canvas.zoom_about(anchor, factor));
        // The brush's outline keeps its size on screen as the view zooms.
        self.brush_view_changed(event.position);
    }

    /// Whether the canvas draws values above SDR white, and whether the
    /// display shows them.
    fn canvas_hdr_state(&self) -> (bool, bool) {
        #[cfg(target_os = "macos")]
        {
            let extended = self.canvas.read(|shared| shared.readout.layer_extended);
            // SAFETY: the view is alive, and this runs on the main thread.
            let display_hdr = extended && unsafe { screen_shows_hdr(&self._ns_view) };
            (extended, display_hdr)
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.canvas
                .read(|shared| (shared.readout.layer_extended, shared.readout.display_hdr))
        }
    }

    /// Whether the canvas shows an HDR picture's highlights brighter than
    /// SDR white.
    pub(super) fn canvas_shows_hdr(&self) -> bool {
        self.canvas_hdr_state() == (true, true)
    }

    /// Whether the canvas has a surface of its own that it draws to: the
    /// video mode's preview is then shown by the canvas.
    pub(super) fn canvas_has_surface(&self) -> bool {
        #[cfg(target_os = "macos")]
        let surface = true;
        #[cfg(not(target_os = "macos"))]
        let surface = self.composed.is_some();
        surface && !self.canvas.read(|shared| shared.readout.error.is_some())
    }

    /// The canvas as an element: the view its surface is shown in, or on a
    /// window without one, the last frame it drew.
    pub(super) fn canvas_element(&self) -> Option<gpui::AnyElement> {
        #[cfg(target_os = "macos")]
        let element = Some(self.native_view.clone().into_any_element());
        #[cfg(not(target_os = "macos"))]
        let element = match &self.composed {
            // A canvas that could not render explains why in the window.
            Some(composed) if !self.canvas.read(|shared| shared.readout.error.is_some()) => {
                Some(composed.native_view.clone().into_any_element())
            }
            _ => windows_canvas::element(&self.canvas, self.canvas_image.as_ref()),
        };
        element
    }

    /// Why an HDR picture is shown in SDR.
    pub(super) fn hdr_not_shown(&self) -> Option<&'static str> {
        hdr_display_warning(self.document.headroom, || self.canvas_hdr_state())
    }

    /// The warning for an HDR picture on a canvas that cannot show it
    /// brighter than white: why, what the canvas does, and that the picture
    /// keeps its highlights.
    pub(super) fn hdr_warning(&self) -> Option<String> {
        let why = self.hdr_not_shown()?;
        Some(format!(
            "{why} On screen, this picture's highlights are clipped at white. The picture keeps them: export it as AVIF, a 32-bit float TIFF, FITS or XISF."
        ))
    }

    pub(crate) fn readout(&self) -> Vec<String> {
        self.canvas.read(|shared| {
            let (canvas, readout) = (&shared.canvas, &shared.readout);
            if let Some(error) = &readout.error {
                return vec![format!("Renderer: {error}")];
            }
            let stats = readout.stats;
            let percentile = |values: &VecDeque<f32>, fraction: f32| {
                let mut sorted: Vec<f32> = values.iter().copied().collect();
                sorted.sort_by(f32::total_cmp);
                sorted
                    .get(((sorted.len().saturating_sub(1)) as f32 * fraction) as usize)
                    .copied()
                    .unwrap_or(0.0)
            };
            let mut lines = vec![
                format!(
                    "Surface {} x {} px",
                    canvas.surface_size.0, canvas.surface_size.1
                ),
                format!(
                    "Zoom {:.1}%  level {}",
                    canvas.view.zoom * 100.0,
                    stats.level
                ),
                format!(
                    "Frame interval p50 {:.1} ms  p95 {:.1} ms",
                    percentile(&readout.intervals, 0.5),
                    percentile(&readout.intervals, 0.95)
                ),
                format!(
                    "Encode {:.2} ms  wait for surface {:.2} ms",
                    stats.encode_ms, stats.acquire_ms
                ),
                format!(
                    "Input to submit p50 {:.1} ms  p95 {:.1} ms",
                    percentile(&readout.input_to_submit_ms, 0.5),
                    percentile(&readout.input_to_submit_ms, 0.95)
                ),
                format!(
                    "Tiles drawn {}  from a coarser level {}",
                    stats.tiles_drawn, stats.tiles_coarse
                ),
                format!(
                    "Tiles on GPU {} ({} MB)  loading {}",
                    stats.cache_tiles,
                    stats.cache_bytes >> 20,
                    stats.tiles_in_flight
                ),
                format!("Brush segments {}", canvas.strokes.len()),
            ];
            if let Some(layer) = &readout.layer {
                lines.push(format!("Layer: {layer}"));
            }
            lines.push(format!(
                "Samples: {}",
                if readout.float_tiles {
                    "32-bit floats"
                } else {
                    "16-bit floats"
                }
            ));
            if let Some(bench) = &readout.bench {
                lines.push(format!("Bench: {bench}"));
            }
            lines
        })
    }
}

/// Core Graphics' color space, which Studio only passes along by pointer.
/// Its encoding is the one `CAMetalLayer.colorspace` declares, so the
/// return-type check of a debug build accepts the message.
#[cfg(target_os = "macos")]
#[repr(C)]
struct CGColorSpace {
    _opaque: [u8; 0],
}

// SAFETY: a `CGColorSpaceRef` is a pointer to this opaque struct, encoded
// as `^{CGColorSpace=}`.
#[cfg(target_os = "macos")]
unsafe impl objc2::encode::RefEncode for CGColorSpace {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGColorSpace", &[]));
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCopyName(space: *const CGColorSpace) -> *mut AnyObject;
}

fn hdr_display_warning(
    headroom: Option<f32>,
    display: impl FnOnce() -> (bool, bool),
) -> Option<&'static str> {
    headroom?;
    let (extended, display_hdr) = display();
    if !extended {
        Some("The canvas is drawing in SDR.")
    } else if !display_hdr {
        Some(if cfg!(target_os = "macos") {
            "This display does not show HDR."
        } else {
            "This display is not in HDR mode."
        })
    } else {
        None
    }
}

#[cfg(test)]
#[test]
fn only_hdr_pictures_get_an_sdr_display_warning() {
    assert_eq!(
        hdr_display_warning(None, || panic!("SDR pictures do not need a display probe")),
        None
    );
    assert!(hdr_display_warning(Some(2.0), || (false, true)).is_some());
    assert!(hdr_display_warning(Some(2.0), || (true, false)).is_some());
    assert_eq!(hdr_display_warning(Some(2.0), || (true, true)), None);
}

/// Whether the display the view's window is on can show brighter than SDR
/// white.
///
/// # Safety
///
/// `view` must be a live `NSView`, and the call must be on the main thread.
#[cfg(target_os = "macos")]
unsafe fn screen_shows_hdr(view: &AnyObject) -> bool {
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return false;
        }
        let screen: *mut AnyObject = msg_send![window, screen];
        if screen.is_null() {
            return false;
        }
        let peak: f64 = msg_send![
            screen,
            maximumPotentialExtendedDynamicRangeColorComponentValue
        ];
        peak > 1.0
    }
}

/// Describes the Metal layer wgpu draws the canvas into: its pixel format,
/// its color space, and whether it asks for extended range. The flag is
/// that last answer.
///
/// # Safety
///
/// `view` must be a live `NSView`, and the call must be on the main thread.
#[cfg(target_os = "macos")]
unsafe fn layer_description(view: &AnyObject) -> Option<(String, bool)> {
    unsafe {
        let root: *mut AnyObject = msg_send![view, layer];
        let mut layers = vec![root];
        if !root.is_null() {
            let sublayers: *mut AnyObject = msg_send![root, sublayers];
            if !sublayers.is_null() {
                let count: usize = msg_send![sublayers, count];
                for index in 0..count {
                    layers.push(msg_send![sublayers, objectAtIndex: index]);
                }
            }
        }
        for layer in layers {
            if layer.is_null() {
                continue;
            }
            let is_metal: bool = msg_send![layer, isKindOfClass: class!(CAMetalLayer)];
            if !is_metal {
                continue;
            }
            let pixel_format: usize = msg_send![layer, pixelFormat];
            let extended: bool = msg_send![layer, wantsExtendedDynamicRangeContent];
            let space: *const CGColorSpace = msg_send![layer, colorspace];
            let name = if space.is_null() {
                "none set".to_string()
            } else {
                let name = CGColorSpaceCopyName(space);
                if name.is_null() {
                    "unnamed".to_string()
                } else {
                    let text: *const std::ffi::c_char = msg_send![name, UTF8String];
                    let text = std::ffi::CStr::from_ptr(text)
                        .to_string_lossy()
                        .into_owned();
                    let _: () = msg_send![name, release];
                    text
                }
            };
            return Some((
                format!(
                    "MTLPixelFormat {pixel_format}, color space {name}, extended range {extended}"
                ),
                extended,
            ));
        }
        None
    }
}

/// What one attached display can show.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq)]
struct DisplayRange {
    /// The brightest value the display can show, where 1 is SDR white:
    /// above 1 for a display that shows HDR.
    peak: f64,
    /// Whether the display shows Display P3's colors.
    wide: bool,
}

/// The canvas surface for the attached displays: Display P3 with extended
/// range when one of them shows HDR, Display P3 when one shows wide gamut,
/// and sRGB otherwise. macOS converts the surface's colors for the display
/// the window is on, so a window moved to a lesser display is still right.
#[cfg(target_os = "macos")]
fn output_for(displays: &[DisplayRange]) -> &'static str {
    if displays.iter().any(|display| display.peak > 1.0) {
        "p3-extended"
    } else if displays.iter().any(|display| display.wide) {
        "p3-8"
    } else {
        "srgb8"
    }
}

/// What each attached display can show. Call it on the main thread.
#[cfg(target_os = "macos")]
fn attached_displays() -> Vec<DisplayRange> {
    /// `NSDisplayGamutP3`.
    const P3: isize = 2;
    // SAFETY: `NSScreen.screens` is an array of live screens, and the two
    // messages are properties every screen answers. The canvas's surface is
    // chosen while the window is built, on the main thread.
    unsafe {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        if screens.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![screens, count];
        (0..count)
            .map(|index| {
                let screen: *mut AnyObject = msg_send![screens, objectAtIndex: index];
                let peak: f64 = msg_send![
                    screen,
                    maximumPotentialExtendedDynamicRangeColorComponentValue
                ];
                let wide: bool = msg_send![screen, canRepresentDisplayGamut: P3];
                DisplayRange { peak, wide }
            })
            .collect()
    }
}

fn canvas_instance_descriptor() -> wgpu::InstanceDescriptor {
    let descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    #[cfg(all(windows, target_arch = "x86_64", target_env = "msvc"))]
    let descriptor = {
        let mut descriptor = descriptor;
        // Use the linked compiler for DX12 without looking for a Windows SDK.
        descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::StaticDxc;
        descriptor
    };
    descriptor
}

/// The surface and display transform the options ask for. With none asked
/// for, the attached displays decide ([`output_for`]).
///
/// `composed` is whether the canvas presents to a surface of its own. On
/// Windows such a surface is half floats in scRGB: linear light, HDR, and
/// the display's whole gamut. A canvas drawn as an image in the window is
/// sRGB.
fn output(options: &Options, composed: bool) -> Result<Output, String> {
    use psf_studio_render::WorkingSpace;
    use wgpu::{SurfaceColorSpace, TextureFormat};
    #[cfg(not(target_os = "macos"))]
    if !matches!(options.output.as_str(), "" | "srgb8") {
        return Err("This canvas takes --output srgb8, or no --output.".into());
    }
    #[cfg(not(target_os = "macos"))]
    if composed {
        return Ok(Output {
            format: Some(TextureFormat::Rgba16Float),
            color_space: SurfaceColorSpace::ExtendedSrgbLinear,
            working: crate::canvas::WORKING_SPACE,
            // The render thread sets Display P3 for a display that shows it.
            display: WorkingSpace::Srgb,
            vsync: options.vsync,
            float_tiles: canvas_settings::CanvasSettings::load().float_tiles,
            linear_surface: true,
        });
    }
    #[cfg(target_os = "macos")]
    let _ = composed;
    // With no surface asked for, the displays decide.
    #[cfg(target_os = "macos")]
    let asked = match options.output.as_str() {
        "" => output_for(&attached_displays()),
        asked => asked,
    };
    #[cfg(not(target_os = "macos"))]
    let asked = options.output.as_str();
    let (format, color_space, display) = match asked {
        "" | "srgb8" => (None, SurfaceColorSpace::Auto, WorkingSpace::Srgb),
        "p3-8" => (None, SurfaceColorSpace::DisplayP3, WorkingSpace::DisplayP3),
        "p3-float" => (
            Some(TextureFormat::Rgba16Float),
            SurfaceColorSpace::DisplayP3,
            WorkingSpace::DisplayP3,
        ),
        "p3-extended" => (
            Some(TextureFormat::Rgba16Float),
            SurfaceColorSpace::ExtendedDisplayP3,
            WorkingSpace::DisplayP3,
        ),
        other => return Err(format!("unknown output: {other}")),
    };
    Ok(Output {
        format,
        color_space,
        working: crate::canvas::WORKING_SPACE,
        display,
        vsync: options.vsync,
        float_tiles: canvas_settings::CanvasSettings::load().float_tiles,
        linear_surface: false,
    })
}

/// Writes red, green and blue bytes to an 8-bit PNG file.
fn write_png(path: &str, width: u32, height: u32, rgb: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgb))
        .map_err(|error| error.to_string())
}

fn push(values: &mut VecDeque<f32>, value: f32) {
    if values.len() == 240 {
        values.pop_front();
    }
    values.push_back(value);
}

#[cfg(not(target_os = "macos"))]
pub fn queue_link(link: String) {
    open::keep_links(vec![link]);
}

pub fn run(options: Options) {
    let application = gpui_platform::application();
    // A link from a PSF Guard page, whether it starts the program or
    // reaches it while it runs.
    application.on_open_urls(open::keep_links);
    application.run(move |cx: &mut App| {
        // Undo and Redo, from the keyboard and the Edit menu.
        #[cfg(target_os = "macos")]
        cx.bind_keys([
            KeyBinding::new("cmd-z", Undo, None),
            KeyBinding::new("cmd-shift-z", Redo, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([
            KeyBinding::new("ctrl-z", Undo, None),
            KeyBinding::new("ctrl-y", Redo, None),
            KeyBinding::new("ctrl-shift-z", Redo, None),
        ]);
        // The document is saved here and on its server first.
        cx.on_action(|_: &Quit, cx| server_documents::quit_after_saving(cx));
        #[cfg(target_os = "macos")]
        cx.set_menus(vec![
            Menu {
                name: "PSF Studio".into(),
                items: vec![MenuItem::action("Quit PSF Studio", Quit)],
                disabled: false,
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Undo", Undo),
                    MenuItem::action("Redo", Redo),
                ],
                disabled: false,
            },
        ]);
        // The canvas is 1920 x 1080 points: a 4K surface on a 2x display.
        let dimensions = size(px(1920.0 + PANEL_WIDTH + STEPS_WIDTH), px(1080.0 + 48.0));
        #[cfg(not(target_os = "macos"))]
        let dimensions = cx.primary_display().map_or(dimensions, |display| {
            let available = display.bounds().size;
            size(
                dimensions.width.min(available.width * 0.9),
                dimensions.height.min(available.height * 0.9),
            )
        });
        let bounds = Bounds::centered(None, dimensions, cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Studio::new(options, window, cx)),
        );
        cx.spawn(async move |cx| {
            opened.await.expect("opening the window");
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
}

/// Brings a document saved by an earlier build up to date as it opens: its
/// HDR headroom on the picture, and its palettes' layers read top down.
fn adopt(document: &mut Document) {
    crate::tone_step::adopt_headroom(document);
    document.list_palette_layers_top_down();
}

// The app's modules. Each is a child of this module, whatever folder its
// file is in, so one module reaches another as `super::name`. The folders
// group the files by what they are for:
//
// - `canvas`: the canvas, its second window, and what is drawn over the
//   picture, such as the loupe and the sky objects.
// - `canvas_tools`: the tools a person uses on the canvas, such as the
//   brush, the heal brush and the Crop tool.
// - `controls`: controls the panels share, such as sliders, the color
//   picker and the pixel math editor.
// - `panels`: the panes and pages of the window, such as the tree, the
//   inspector, Settings and the start page.
// - `pictures`: opening, exporting and saving a picture, and its file
//   layers.
// - `processing`: the processing tools, color calibration and the catalogs
//   and models they read.
// - `server`: PSF Guard servers, their panel and the pictures stored on
//   them.
// - `stacking`: a picture from light frames or from stack files.
// - `video`: the video mode.
//
// `control.rs`, the control socket, is beside this file.
#[path = "panels/activity.rs"]
mod activity;
#[path = "processing/auto_run.rs"]
mod auto_run;
#[path = "processing/background.rs"]
mod background;
#[path = "canvas_tools/brush.rs"]
mod brush;
#[path = "processing/calibrate.rs"]
mod calibrate;
#[path = "canvas/canvas_settings.rs"]
mod canvas_settings;
#[path = "controls/color_picker.rs"]
mod color_picker;
#[cfg(not(target_os = "macos"))]
#[path = "canvas/composed_canvas.rs"]
mod composed_canvas;
#[path = "control.rs"]
mod control;
#[path = "canvas_tools/crop_tool.rs"]
mod crop_tool;
#[path = "controls/curve_editor.rs"]
mod curve_editor;
#[path = "canvas/depth.rs"]
mod depth;
#[path = "processing/edge_match.rs"]
mod edge_match;
#[path = "pictures/editor.rs"]
mod editor;
#[path = "canvas/exact_resolve.rs"]
mod exact_resolve;
#[path = "pictures/export.rs"]
mod export;
#[path = "pictures/export_folder.rs"]
mod export_folder;
#[path = "canvas_tools/eyedropper.rs"]
mod eyedropper;
#[path = "pictures/file_layers.rs"]
mod file_layers;
#[path = "stacking/fuse_files.rs"]
mod fuse_files;
#[path = "processing/gaia_dr4.rs"]
mod gaia_dr4;
#[path = "canvas_tools/gradient.rs"]
mod gradient;
#[path = "canvas_tools/heal.rs"]
mod heal;
#[path = "canvas_tools/highlight.rs"]
mod highlight;
#[path = "panels/history.rs"]
mod history;
#[path = "controls/icons.rs"]
mod icons;
#[path = "panels/inspector.rs"]
mod inspector;
#[path = "processing/late_tools.rs"]
mod late_tools;
#[path = "processing/local_tools.rs"]
mod local_tools;
#[path = "canvas/loupe.rs"]
mod loupe;
#[path = "canvas/loupe_panel.rs"]
mod loupe_panel;
#[path = "panels/mask_view.rs"]
mod mask_view;
#[path = "controls/math_editor.rs"]
mod math_editor;
#[path = "panels/mcp_feed.rs"]
mod mcp_feed;
#[path = "panels/measured.rs"]
mod measured;
#[path = "processing/model_settings.rs"]
mod model_settings;
#[path = "stacking/new_picture.rs"]
mod new_picture;
#[path = "pictures/open.rs"]
mod open;
#[path = "panels/page.rs"]
mod page;
#[path = "panels/panes.rs"]
mod panes;
#[path = "panels/parts.rs"]
mod parts;
#[path = "panels/problems.rs"]
mod problems;
#[path = "canvas_tools/protect.rs"]
mod protect;
#[path = "panels/row_bar.rs"]
mod row_bar;
#[path = "canvas/scene_worker.rs"]
mod scene_worker;
#[path = "controls/scope.rs"]
mod scope;
#[path = "canvas/screen_colors.rs"]
mod screen_colors;
#[path = "canvas/second_window.rs"]
mod second_window;
#[path = "server/server_documents.rs"]
mod server_documents;
#[path = "server/server_panel.rs"]
mod server_panel;
#[path = "server/server_stacks.rs"]
mod server_stacks;
#[path = "server/servers.rs"]
pub(crate) mod servers;
#[path = "panels/settings.rs"]
mod settings;
#[path = "panels/setup.rs"]
mod setup;
#[path = "controls/shortcuts.rs"]
mod shortcuts;
#[path = "canvas/signal_noise.rs"]
mod signal_noise;
#[path = "canvas/sky_objects.rs"]
mod sky_objects;
#[path = "controls/sliders.rs"]
mod sliders;
#[path = "panels/snapshots.rs"]
mod snapshots;
#[path = "stacking/stack_choices.rs"]
mod stack_choices;
#[path = "stacking/stack_maps.rs"]
mod stack_maps;
#[path = "stacking/stacking.rs"]
mod stacking;
#[path = "panels/start.rs"]
mod start;
#[path = "server/target_open.rs"]
mod target_open;
#[path = "canvas_tools/tool_options.rs"]
mod tool_options;
#[path = "processing/tools.rs"]
mod tools;
#[path = "panels/top_bar.rs"]
mod top_bar;
#[path = "panels/tree.rs"]
mod tree;
#[path = "panels/update_notice.rs"]
mod update_notice;
#[path = "video/video.rs"]
mod video;
#[path = "video/video_view.rs"]
mod video_view;
#[path = "controls/widgets.rs"]
mod widgets;
#[cfg(not(target_os = "macos"))]
#[path = "canvas/windows_canvas.rs"]
mod windows_canvas;
#[cfg(windows)]
#[path = "canvas/windows_display.rs"]
mod windows_display;
#[path = "pictures/workspace.rs"]
mod workspace;
#[path = "canvas/zoom.rs"]
mod zoom;

#[cfg(all(test, windows, target_arch = "x86_64", target_env = "msvc"))]
#[test]
fn the_windows_canvas_uses_the_linked_shader_compiler() {
    assert_eq!(
        canvas_instance_descriptor()
            .backend_options
            .dx12
            .shader_compiler,
        wgpu::Dx12Compiler::StaticDxc
    );
}

#[cfg(all(test, target_os = "macos"))]
mod output_tests {
    use super::{output_for, DisplayRange};

    #[test]
    fn the_displays_decide_the_canvas_surface() {
        let sdr = DisplayRange {
            peak: 1.0,
            wide: false,
        };
        let wide = DisplayRange {
            peak: 1.0,
            wide: true,
        };
        let hdr = DisplayRange {
            peak: 16.0,
            wide: true,
        };
        assert_eq!(output_for(&[sdr]), "srgb8");
        assert_eq!(output_for(&[]), "srgb8");
        assert_eq!(output_for(&[wide]), "p3-8");
        assert_eq!(output_for(&[hdr]), "p3-extended");
        // One display that shows more is enough: the window may be moved
        // to it.
        assert_eq!(output_for(&[sdr, wide]), "p3-8");
        assert_eq!(output_for(&[sdr, hdr]), "p3-extended");
    }
}

#[cfg(test)]
mod pause_tests {
    use super::covered_pause;
    use std::time::Duration;

    /// A covered window with only a sampling waiting is looked at a few
    /// times a second, not at every frame.
    #[test]
    fn a_covered_window_is_looked_at_a_few_times_a_second() {
        assert!(covered_pause(false) >= Duration::from_millis(200));
        assert!(covered_pause(true) <= Duration::from_millis(20));
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::{zoom_within, CanvasState};

    /// Where the document point `at` is drawn, relative to the pane's centre.
    fn on_screen(canvas: &CanvasState, at: [f64; 2]) -> [f64; 2] {
        [
            (at[0] - canvas.view.center[0]) * canvas.view.zoom,
            (at[1] - canvas.view.center[1]) * canvas.view.zoom,
        ]
    }

    #[test]
    fn a_pinch_zooms_about_the_point_between_the_fingers() {
        let mut canvas = CanvasState::new();
        canvas.document_size = (4000, 3000);
        canvas.surface_size = (1000, 750);
        canvas.fit();
        let fit = canvas.view.zoom;
        let anchor = [1000.0, 500.0];
        let before = on_screen(&canvas, anchor);

        canvas.zoom_about(anchor, 1.5);
        assert!((canvas.view.zoom - fit * 1.5).abs() < 1e-12);
        let after = on_screen(&canvas, anchor);
        assert!((after[0] - before[0]).abs() < 1e-9 && (after[1] - before[1]).abs() < 1e-9);

        canvas.zoom_about(anchor, 1e6);
        assert_eq!(canvas.view.zoom, 8.0);
        canvas.zoom_about(anchor, 1e-6);
        assert!((canvas.view.zoom - fit * 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_picture_that_fits_above_800_percent_still_zooms() {
        // Half the fit to 800% for a picture larger than its pane.
        assert_eq!(zoom_within(100.0, 0.25), 8.0);
        assert_eq!(zoom_within(0.01, 0.25), 0.125);
        assert_eq!(zoom_within(2.0, 0.25), 2.0);
        // The blank picture shown before one opens is one pixel, so it
        // fits at the pane's height: the bounds stay in order, and the
        // most is the fit.
        assert_eq!(zoom_within(1e6, 1400.0), 1400.0);
        assert_eq!(zoom_within(1.0, 1400.0), 700.0);
        // A fit between 800% and 1600%: half the fit is under 800%.
        assert_eq!(zoom_within(1.0, 12.0), 6.0);
        assert_eq!(zoom_within(100.0, 12.0), 12.0);
        // A zoom or a fit that is not a number leaves a usable zoom.
        assert_eq!(zoom_within(f64::NAN, 2.0), 2.0);
        assert_eq!(zoom_within(3.0, f64::NAN), 3.0);
        assert_eq!(zoom_within(3.0, 0.0), 3.0);

        // A pinch over a crop much smaller than its pane does not panic.
        let mut canvas = CanvasState::new();
        canvas.document_size = (4000, 3000);
        canvas.surface_size = (1000, 750);
        canvas.crop = Some([0.0, 0.0, 4.0, 4.0]);
        let fit = canvas.fit_zoom();
        assert!(fit > 16.0, "{fit}");
        canvas.fit();
        canvas.zoom_about([2.0, 2.0], 1.5);
        assert_eq!(canvas.view.zoom, fit);
        canvas.zoom_about([2.0, 2.0], 1e-6);
        assert!((canvas.view.zoom - fit * 0.5).abs() < 1e-9);
    }
}
