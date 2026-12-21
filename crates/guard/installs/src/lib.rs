//! Catalogs, models and sky maps a person installs, and the files a linked
//! PSF Studio downloads. The routes run on any server that implements
//! [`InstallHost`].

use std::path::Path;

use psf_guard_core::compute::InteractiveJobGuard;
use psf_guard_core::host::{InteractiveWork, ServerRuntime, ServerSettings};

pub mod catalog_files;
pub mod catalog_install;
pub mod noise_model;
pub mod sky_map_admin;
pub mod star_catalogs;

/// What the install routes need from the server they run in.
pub trait InstallHost:
    ServerSettings + ServerRuntime + InteractiveWork<Guard = InteractiveJobGuard>
{
    /// The installs this server has started.
    fn installs(&self) -> &Installs;
    /// The cache root, where offline sky maps are installed.
    fn cache_root(&self) -> &Path;
    /// The noise model, the sharpen model or ONNX Runtime changed, so the
    /// workers on this computer offer their tools again.
    fn noise_model_changed(&self);
    /// A sky map was installed, moved or removed, so framing offers the
    /// maps that are there now.
    fn sky_maps_changed(&self);
}

/// Downloads and installs a person starts in Settings, each one at a time,
/// with progress that survives closing and reopening the page.
#[derive(Default)]
pub struct Installs {
    /// Seiza catalog installation.
    pub catalogs: crate::catalog_install::CatalogInstallManager,
    /// The download of ONNX Runtime, the noise model or the sharpen model.
    pub models: crate::noise_model::NoiseModelDownloads,
    /// The offline sky map install.
    pub sky_maps: crate::sky_map_admin::SkyMapInstalls,
}
