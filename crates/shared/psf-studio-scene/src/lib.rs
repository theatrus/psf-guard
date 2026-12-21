//! A PSF Studio document and its tile store as a Seiza picture.
//!
//! PSF Studio and PSF Guard's server both build this crate, so a picture is
//! built from a document by one piece of code: the scene PSF Studio's
//! canvas draws and its export renders is the scene the server renders.
//! Seiza's compositor (`seiza_compose`) draws the picture.
//!
//! # What this crate may depend on
//!
//! The server has no window to draw in. This crate must not depend on GPUI,
//! on a windowing crate such as winit, on `psf-studio-render` (the canvas)
//! or on `psf-studio-color`. Seiza's GPU compositor needs no window and is
//! allowed: the `gpu` feature turns it on. The crate must build with that
//! feature off, because PSF Guard builds `seiza-compose` without its GPU.
//!
//! `scripts/check-studio-scene-deps.sh` fails when the crate's dependency
//! tree, with every feature on, contains one of those crates.

/// The version of what this crate makes of a document and a store: the
/// scene, the planes worked out from the image and what a render measures.
/// PSF Guard's server keys a rendered picture by it, with
/// `seiza_compose::OUTPUT_VERSION`, so a release that changes a picture's
/// pixels here renders the picture again. Raise it with any such change.
pub const SCENE_VERSION: &str = "6";

// The document model, under the names the modules here were written with.
use psf_studio_core::{image_steps, studio as studio_model};

/// What the canvas draws, and the Seiza picture it becomes.
pub mod canvas;
/// The Color mixer and Color grading steps' settings.
pub mod color_steps;
/// Planes worked out from the whole image.
#[cfg(feature = "depth")]
pub mod depth_planes;
pub mod derived;
/// The White balance, Unsharp mask, Glow, Color noise reduction, Local histogram
/// equalization and Compress highlights steps'
/// settings.
pub mod detail_steps;
/// Match at the edge, for a layer's second stretch.
pub mod edge_match;
#[cfg(test)]
mod edge_match_tests;
/// What an export is made with apart from the render: its region, name,
/// file and preview.
pub mod export;
/// A layer's image file as planes of the picture's frame.
pub mod file_layers;
#[cfg(all(test, feature = "gpu"))]
mod gpu_parity_tests;
/// The parts of a picture worth a closer view in a video.
#[cfg(feature = "depth")]
pub mod interest;
/// Processing tools on a layer or on the picture: what each runs on, the
/// image it takes and the result it leaves beside the store.
pub mod late_tools;
/// The Multiscale HDR and HDR to SDR steps' settings.
pub mod math_range;
pub mod multiscale_step;
/// The output stretches of the combined picture.
pub mod output_stretch;
#[cfg(feature = "depth")]
pub mod parallax_video;
#[cfg(test)]
mod parity_tests;
/// A pixel's CIE coordinates, and whether a color space holds its color.
pub mod pixel_color;
/// The ICC profiles of the spaces a picture is written in.
pub mod profile;
/// A document rendered from its store on the calling thread: what PSF
/// Studio's export and PSF Guard's server call.
pub mod render;
#[cfg(test)]
mod render_tests;
/// How a render draws each operation a document's step can have.
pub mod rendered;
/// Samples a scene's stretches are resolved from, worked out on the CPU.
pub mod sampling;
/// A document as the scene the canvas draws and an export renders.
pub mod scene;
/// A video of a picture's processing, step by step.
#[cfg(feature = "depth")]
mod settings_card;
/// The signal to noise of a picture's stacks, and a map of it.
pub mod signal_map;
#[cfg(feature = "depth")]
pub mod steps_video;
/// A tile store as a source of tiles, and its bands.
pub mod store_tiles;
/// The tile pyramid of a document, and a source of its tiles.
pub mod tiles;
/// The Tone curve step's settings, and what its editor does to them.
pub mod tone_curve_step;
/// The Tone and color step's settings.
pub mod tone_step;
/// What a video's frames are written to: ffmpeg, the computer's own
/// encoder, or PNG files.
#[cfg(feature = "depth")]
pub mod video_writer;
