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
//! gaia-spectra`), publishes for `seiza setup --gaia-spectra`, and installs
//! beside its other catalogs. Every spectral calibration reads the spectra
//! of its image's stars from it ([`spectra_for`]), from the same
//! [`GaiaSource`] as the other catalogs; without it, stars are black
//! bodies. Nothing here downloads.

use crate::calibration::GaiaSource;
use seiza::catalog::GaiaSpectraCatalog;
use seiza_compose::GaiaSpectra;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// The spectra catalog's file name.
pub const GAIA_SPECTRA_FILE: &str = "stars-gaia-spectra.bin";

/// The catalog's file, size and modification time: what says whether the
/// catalog open in memory is the one on disk.
type Signature = (PathBuf, u64, Option<SystemTime>);

/// The last spectra catalog opened, kept open and reopened when its file
/// changes or another one is asked for.
static OPEN: Mutex<Option<(Signature, Arc<GaiaSpectraCatalog>)>> = Mutex::new(None);

/// The catalog's file under `source`, with its size and modification
/// time; `None` when none is installed there.
fn signature(source: &GaiaSource) -> Option<Signature> {
    let path = seiza::data_paths::gaia_spectra(source.given())
        .ok()
        .flatten()?;
    let metadata = std::fs::metadata(&path).ok()?;
    Some((path, metadata.len(), metadata.modified().ok()))
}

/// The catalog under `source`, open; `None` when none is installed there or
/// it cannot be read, which is logged.
pub fn catalog(source: &GaiaSource) -> Option<Arc<GaiaSpectraCatalog>> {
    let signature = signature(source)?;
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

/// What identifies the catalog under `source` in a cache key: its file
/// name, size and modification time. `None` when none is installed there,
/// so that installing one makes a calibration out of date.
pub fn catalog_identity(source: &GaiaSource) -> Option<String> {
    let (path, bytes, modified) = signature(source)?;
    let modified = modified
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    Some(format!(
        "{}:{bytes}:{modified}",
        path.file_name()?.to_string_lossy()
    ))
}

/// The spectra the catalog under `source` holds for a `width` × `height`
/// image solved by `wcs`. Empty without a catalog.
pub fn spectra_for(
    source: &GaiaSource,
    wcs: &seiza::Wcs,
    width: usize,
    height: usize,
) -> Arc<GaiaSpectra> {
    Arc::new(
        catalog(source)
            .map(|catalog| seiza_compose::spectra_from_catalog(&catalog, wcs, width, height))
            .unwrap_or_default(),
    )
}
