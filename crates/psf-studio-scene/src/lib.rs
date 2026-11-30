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

/// The tile pyramid of a document, and a source of its tiles.
pub mod tiles;
