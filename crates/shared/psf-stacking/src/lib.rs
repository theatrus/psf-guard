//! PSF Guard's calibration library, master builds and channel stacking.
//!
//! PSF Guard's server and PSF Studio both build this crate, so a light is
//! matched to its calibration frames, its masters are built and its channel
//! is stacked by the same code in each:
//!
//! - [`frame_headers`]: a frame's header as the fields matching reads.
//! - [`calibration`]: the calibration library kept in a SQLite catalog, the
//!   choice of each light's frames, and the masters they build.
//! - [`db`], [`models`] and [`ts_schema`]: the Target Scheduler tables a
//!   catalog's lights are recorded in.
//! - [`directory_tree`]: a folder's files, found by name.
//! - [`concurrency`]: worker budgets, compute pools and stopping.
//! - [`hosted`]: the folder names and small rules the calibration library
//!   shares with PSF Guard's server.
//! - [`stacking`]: one channel's integration: the reference frame, the
//!   checkpoint a later build extends, and the live and final passes.
//! - [`workspace`]: folders of frames stacked into one stack per filter
//!   with no catalog to manage, which is how PSF Studio stacks.
//!
//! PSF Guard re-exports each module at the path it had before the crate
//! existed.

pub mod astrometry_headers;
pub mod calibration;
pub mod catalog_access;
pub mod choices;
pub mod comet;
pub mod concurrency;
pub mod db;
pub mod directory_tree;
pub mod frame_headers;
pub mod fuse;
pub mod hosted;
pub mod ids;
pub mod models;
pub mod stacking;
pub mod telescopes;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod ts_schema;
pub mod utils;
pub mod workspace;

pub use psf_studio_core::image_io;
