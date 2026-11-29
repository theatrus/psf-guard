//! Processing tools on linear images: GraXpert's background extraction,
//! RC-Astro's BlurXTerminator, NoiseXTerminator and StarXTerminator, Seiza's
//! noise model and sharpen model, and Seiza's deconvolution.
//!
//! - [`steps`]: the categories of step and the providers of each.
//! - [`chain`]: a chain of tools over one image, with the cache that keeps
//!   each step's result.
//! - [`deconvolution`]: deconvolution of one channel, and its cache.
//! - [`rc_astro_program`]: finding the `rc-astro` program and reading its
//!   tools.
//! - [`graxpert`]: finding GraXpert and running its background extraction.
//! - [`host`]: what offers and runs the tools ([`host::ToolHost`]): the
//!   tools on this computer ([`host::LocalHost`]), or PSF Guard's workers.
//!   On a host, the tools of a store's preparation
//!   ([`host::HostTools`]), the list of tools ([`host::list_tools`]) and
//!   one tool on one image ([`host::run_tool`]).
//!
//! PSF Guard keeps the results under a database's stack folder and PSF
//! Studio under a picture's sources folder. Both use the same layout,
//! `stack-previews/rc-astro/<id>` and `stack-previews/deconvolution/<id>`,
//! so a result kept by one program is read by the other.

pub mod chain;
pub mod deconvolution;
pub mod graxpert;
pub mod host;
pub mod rc_astro_program;
pub mod steps;

use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The folder under a cache's root that holds every kind of kept result.
pub const CACHE_FOLDER: &str = "stack-previews";
/// The kind of folder that keeps tool chains' results.
pub const RC_ASTRO_FOLDER: &str = "rc-astro";
/// The kind of folder that keeps deconvolutions.
pub const DECONVOLUTION_FOLDER: &str = "deconvolution";

/// `<root>/stack-previews/<kind>`.
pub fn cache_folder(root: &Path, kind: &str) -> PathBuf {
    root.join(CACHE_FOLDER).join(kind)
}

/// A temporary file's tag, unique to this write: the process id and a
/// counter. Two writers of one cache entry never write the same temporary
/// file.
pub fn temporary_tag() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{next}", std::process::id())
}

/// Writes `value` as JSON to `path` through a temporary file beside it, so
/// a reader sees the old file or the new one, never part of one.
pub fn write_json_atomic(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    // Windows cannot replace a just-persisted file while another writer still
    // holds its returned handle. Keep publication and handle close together.
    static PUBLICATION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PUBLICATION_LOCK.lock().map_err(|error| error.to_string())?;
    let parent = path
        .parent()
        .ok_or_else(|| "The manifest's path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    temporary
        .write_all(&bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .persist(path)
        .map(|_| ())
        .map_err(|error| error.to_string())
}
