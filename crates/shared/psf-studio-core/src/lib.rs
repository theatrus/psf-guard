//! What PSF Guard and PSF Studio share.
//!
//! PSF Guard prepares pictures and stores Studio documents; PSF Studio edits
//! them. Both build this crate, so a document, a tile store or a frame is
//! read the same way by each:
//!
//! - [`channels`]: channel stacks registered onto one grid with the
//!   document's Linear steps run on them, ready for a tile store.
//! - [`color`]: channel roles, and the color steps both run: registration,
//!   background extraction, display stretches.
//! - [`prepare`]: preparing a picture: a tile store from channel stacks and
//!   a document.
//! - [`osc`]: a one-shot-color stack split into channel stacks: red, green
//!   and blue, or the lines a dual-band filter passes.
//! - `calibration` (with the `calibration` feature): color calibration of
//!   red, green and blue against Gaia, the plate solve it rests on, and
//!   where the catalogs are.
//! - [`studio`]: the Studio document model, its tile store and flows.
//! - [`image_steps`]: the contract of a step on an image: shapes, regions
//!   and sample domains.
//! - [`image_io`]: reading a FITS or XISF frame, on one physical scale.
//! - [`filter_sets`]: the filters a rig's images are taken through, which a
//!   stack's header records.
//! - `noise_model` (with the `noise-model` feature): Seiza's learned
//!   models, the noise model and the sharpen model, as processing tools,
//!   through ONNX Runtime.
//! - [`signal_noise`]: how far a stack's pixels are above its sky, in units
//!   of the sky's noise.
//! - [`studio_frames`]: a frame on disk as a region reader for a store.
//! - `workspace` (with the `workspace` feature): a picture as one file,
//!   to open on another computer with no server.
//! - [`tools`]: the processing tools on linear images, the cache of their
//!   results, and what runs them.
//! - `catalog_install`, `noise_model::install`, `verified_download` and
//!   `run_download` (with the `downloads` feature): installing Seiza's
//!   catalogs, Seiza's models and ONNX Runtime, which PSF Guard's
//!   Settings and PSF Studio's Settings both do with this code.

pub mod background_method;
pub mod background_reference;
#[cfg(all(test, feature = "calibration"))]
mod background_tests;
#[cfg(feature = "calibration")]
pub mod calibration;
#[cfg(feature = "downloads")]
pub mod catalog_install;
pub mod channels;
pub mod color;
pub mod color_continuum;
pub mod empty_edges;
pub mod filter_sets;
#[cfg(feature = "calibration")]
pub mod gaia_photometry;
#[cfg(feature = "calibration")]
pub mod gaia_spectra;
pub mod icc;
pub mod image_io;
pub mod image_steps;
pub mod line_sum;
pub mod linear_fit;
#[cfg(feature = "noise-model")]
pub mod noise_model;
pub mod osc;
pub mod prepare;
pub mod release_notice;
#[cfg(feature = "downloads")]
pub mod run_download;
pub mod saturated_stars;
pub mod shared_canvas;
pub mod short_exposures;
pub mod signal_noise;
pub mod sky_objects;
pub mod stacked_comet;
pub mod star_parts;
pub mod studio;
pub mod studio_frames;
pub mod tools;
#[cfg(feature = "downloads")]
pub mod verified_download;
#[cfg(feature = "workspace")]
pub mod workspace;

/// The built-in color pipeline, which PSF Guard's seeded "Default" setup
/// starts with and a new Studio picture starts from: background extraction,
/// an automatic MTF stretch on every channel, solar color calibration, and
/// inputs that follow their channel cards. The frontend's
/// `defaultColorProcessing` must produce exactly this JSON; a test on each
/// side checks it.
pub const DEFAULT_COLOR_SETTINGS: &str = include_str!("default_color.json");
