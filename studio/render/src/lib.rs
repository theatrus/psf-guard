//! The render half of the PSF-Studio canvas: a tiled, many-band document
//! drawn with Seiza's GPU compositor. It knows nothing about the window
//! toolkit. It draws either to a surface or to a captured image.

pub mod display;
mod plan;
mod present;
mod renderer;
pub mod synth;
mod tiles;
mod turn;

pub use renderer::{
    pane_rect, CanvasId, Captured, CapturedPixels, Frame, FrameMarks, FrameStats, Intent, Output,
    OutputSpace, Pane, Previewed, ProbeSlot, Proof, Renderer, Sampled, Slide, SlidePixels, View,
    WorkingSpace,
};
// The tile types are in `psf-studio-scene`, which PSF Guard's server also
// builds; they keep their paths here.
pub use present::Presented;
pub use psf_studio_scene::tiles::{Pyramid, TileSamples, TileSource};
pub use turn::MAX_GUIDES;
