//! Gaia XP spectra for color calibration, from Seiza's offline catalog.
//!
//! A spectral color calibration predicts each star's colors through the
//! filters' and sensor's curves. Without a spectrum of its own, a star is
//! the black body of its Gaia BP-RP color. Gaia DR3 also measured low
//! resolution spectra (XP spectra); with one, the prediction follows the
//! star's real absorption bands.
//!
//! The spectra come from `stars-gaia-spectra.bin`, a catalog Seiza builds
//! (`seiza download-data gaia-spectra`, then `seiza build-data
//! gaia-spectra`) and installs beside its other catalogs. Every spectral
//! calibration reads the spectra of its image's stars from it
//! ([`spectra_for`]); without it, stars are black bodies. Nothing here
//! downloads.

use seiza::catalog::GaiaSpectraCatalog;
use seiza_compose::GaiaSpectra;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// The installed catalog's file, size and modification time: what says
/// whether the catalog open in memory is the one on disk.
type Signature = (PathBuf, u64, Option<SystemTime>);

/// The installed spectra catalog, opened once and reopened when its file
/// changes.
static OPEN: Mutex<Option<(Signature, Arc<GaiaSpectraCatalog>)>> = Mutex::new(None);

/// The installed catalog's file, size and modification time; `None` when
/// none is installed.
fn signature() -> Option<Signature> {
    let path = seiza::data_paths::gaia_spectra(None).ok().flatten()?;
    let metadata = std::fs::metadata(&path).ok()?;
    Some((path, metadata.len(), metadata.modified().ok()))
}

/// The installed catalog, open; `None` when none is installed or it cannot
/// be read, which is logged.
pub fn catalog() -> Option<Arc<GaiaSpectraCatalog>> {
    let signature = signature()?;
    let mut open = OPEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((known, catalog)) = open.as_ref()
        && *known == signature
    {
        return Some(Arc::clone(catalog));
    }
    match GaiaSpectraCatalog::open(&signature.0) {
        Ok(catalog) => {
            let catalog = Arc::new(catalog);
            *open = Some((signature, Arc::clone(&catalog)));
            Some(catalog)
        }
        Err(error) => {
            tracing::warn!(
                "Not reading Gaia spectra from {}: {error}",
                signature.0.display()
            );
            None
        }
    }
}

/// What identifies the installed catalog in a cache key: its file name,
/// size and modification time. `None` when none is installed, so that
/// installing one makes a calibration out of date.
pub fn catalog_identity() -> Option<String> {
    let (path, bytes, modified) = signature()?;
    let modified = modified
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    Some(format!(
        "{}:{bytes}:{modified}",
        path.file_name()?.to_string_lossy()
    ))
}

/// The spectra the installed catalog holds for a `width` × `height` image
/// solved by `wcs`. Empty without a catalog.
pub fn spectra_for(wcs: &seiza::Wcs, width: usize, height: usize) -> Arc<GaiaSpectra> {
    Arc::new(
        catalog()
            .map(|catalog| seiza_compose::spectra_from_catalog(&catalog, wcs, width, height))
            .unwrap_or_default(),
    )
}
