//! Gaia XP spectra a person fetched for a field, kept for color calibration.
//!
//! A spectral color calibration predicts each star's colors through the
//! filters' and sensor's curves. Without a spectrum of its own, a star is
//! the black body of its Gaia BP-RP color. Gaia DR3 also measured low
//! resolution spectra (XP spectra) for 220 million stars; with one, the
//! prediction follows the star's real absorption bands.
//!
//! Fetching a field's spectra is an explicit action: `psf-guard
//! gaia-spectra` downloads them and [`write_field`] keeps them in
//! [`spectra_dir`], a folder beside Seiza's catalogs. Every calibration then
//! loads the spectra of the fields that cover its image ([`spectra_for`]);
//! nothing here downloads.

use seiza_compose::spectral::SampledSpectrum;
use seiza_compose::GaiaSpectra;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The folder, inside the catalog folder, that holds fetched spectra.
pub const SPECTRA_FOLDER: &str = "gaia-xp";

/// The folder fetched spectra are kept in: `gaia-xp` inside the folder
/// Seiza's catalogs install into.
pub fn spectra_dir() -> PathBuf {
    seiza::data_paths::default_catalog_dir().join(SPECTRA_FOLDER)
}

/// One star's spectrum, at its Gaia J2016.0 position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldStar {
    pub source_id: i64,
    pub ra: f64,
    pub dec: f64,
    pub g: f32,
    /// Flux per nanometre at each of the field's wavelengths.
    pub flux: Vec<f32>,
}

/// The spectra of one field: every star down to G `max_g` within
/// `radius_deg` of the centre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSpectra {
    pub ra: f64,
    pub dec: f64,
    pub radius_deg: f64,
    pub max_g: f32,
    /// Where the spectra came from, for the attribution a person reads.
    pub source: String,
    /// The wavelengths every spectrum is sampled at, in nanometres.
    pub wavelengths_nm: Vec<f32>,
    pub stars: Vec<FieldStar>,
}

impl FieldSpectra {
    /// Whether the field's circle holds the whole circle of `radius_deg`
    /// around `(ra, dec)`.
    fn covers(&self, ra: f64, dec: f64, radius_deg: f64) -> bool {
        seiza::catalog::angular_separation_deg(self.ra, self.dec, ra, dec) + radius_deg
            <= self.radius_deg
    }

    /// The file this field is kept in: named by its centre and radius, so
    /// a field fetched again replaces its own file.
    pub fn file_name(&self) -> String {
        format!(
            "ra{:.3}_dec{:+.3}_r{:.3}_g{:.1}.json",
            self.ra, self.dec, self.radius_deg, self.max_g
        )
    }
}

/// Keep `field` in `dir`, replacing a field fetched before with the same
/// centre, radius and magnitude limit. Returns the file written.
pub fn write_field(dir: &Path, field: &FieldSpectra) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(field.file_name());
    let json = serde_json::to_vec(field).map_err(std::io::Error::other)?;
    crate::prepare::write_atomically(&path, &json).map_err(std::io::Error::other)?;
    Ok(path)
}

/// The fields kept in `dir`, unread: each file with its size, for a cache
/// identity that changes when a field is fetched.
pub fn field_files(dir: &Path) -> Vec<(String, u64)> {
    let mut files = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| {
            Some((
                entry.file_name().to_string_lossy().into_owned(),
                entry.metadata().ok()?.len(),
            ))
        })
        .collect::<Vec<_>>();
    files.sort();
    files
}

/// The spectra of every field in `dir` that covers the circle of
/// `radius_deg` around `(ra, dec)`, for Seiza. Empty when none does. A
/// file that cannot be read is logged and left out.
pub fn spectra_covering(dir: &Path, ra: f64, dec: f64, radius_deg: f64) -> Arc<GaiaSpectra> {
    let mut stars = Vec::new();
    for (name, _) in field_files(dir) {
        let path = dir.join(&name);
        let field: FieldSpectra = match std::fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
        {
            Ok(field) => field,
            Err(error) => {
                tracing::warn!("Not reading Gaia spectra from {}: {error}", path.display());
                continue;
            }
        };
        if !field.covers(ra, dec, radius_deg) {
            continue;
        }
        for star in field.stars {
            if let Ok(spectrum) = SampledSpectrum::new(&field.wavelengths_nm, &star.flux) {
                stars.push((star.source_id, Some((star.ra, star.dec)), spectrum));
            }
        }
    }
    Arc::new(stars.into_iter().collect())
}

/// The sky circle that holds a `width` × `height` image solved by `wcs`:
/// its centre and radius in degrees.
pub fn image_circle(wcs: &seiza::Wcs, width: usize, height: usize) -> ((f64, f64), f64) {
    let middle = seiza::image_center(width as u32, height as u32);
    let center = wcs.pixel_to_world(middle.0, middle.1);
    let (right, bottom) = (width as f64 - 0.5, height as f64 - 0.5);
    let radius = [(-0.5, -0.5), (right, -0.5), (-0.5, bottom), (right, bottom)]
        .into_iter()
        .map(|(x, y)| {
            let corner = wcs.pixel_to_world(x, y);
            seiza::catalog::angular_separation_deg(center.0, center.1, corner.0, corner.1)
        })
        .fold(0.0_f64, f64::max);
    (center, radius)
}

/// The spectra kept in [`spectra_dir`] for a `width` × `height` image solved
/// by `wcs`.
pub fn spectra_for(wcs: &seiza::Wcs, width: usize, height: usize) -> Arc<GaiaSpectra> {
    let ((ra, dec), radius) = image_circle(wcs, width, height);
    spectra_covering(&spectra_dir(), ra, dec, radius)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(ra: f64, dec: f64, radius_deg: f64) -> FieldSpectra {
        FieldSpectra {
            ra,
            dec,
            radius_deg,
            max_g: 14.0,
            source: "test".into(),
            wavelengths_nm: vec![400.0, 410.0, 420.0],
            stars: vec![FieldStar {
                source_id: 7,
                ra,
                dec,
                g: 10.0,
                flux: vec![1.0, 2.0, 3.0],
            }],
        }
    }

    #[test]
    fn a_kept_field_gives_its_spectra_to_an_image_it_covers() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_field(dir.path(), &field(83.8, -5.4, 1.0)).unwrap();
        assert!(path.exists());
        assert_eq!(field_files(dir.path()).len(), 1);
        // Inside the field.
        let spectra = spectra_covering(dir.path(), 83.9, -5.4, 0.5);
        assert_eq!(spectra.len(), 1);
        assert!(spectra.get(7).is_some());
        assert_eq!(spectra.identify(83.8, -5.4), Some(7));
        // Reaching past its edge, and elsewhere.
        assert!(spectra_covering(dir.path(), 83.8, -5.4, 1.5).is_empty());
        assert!(spectra_covering(dir.path(), 10.0, 41.0, 0.5).is_empty());
        // Fetched again, the field replaces its file.
        write_field(dir.path(), &field(83.8, -5.4, 1.0)).unwrap();
        assert_eq!(field_files(dir.path()).len(), 1);
        // An unreadable file is left out.
        std::fs::write(dir.path().join("broken.json"), b"{").unwrap();
        assert_eq!(spectra_covering(dir.path(), 83.9, -5.4, 0.5).len(), 1);
    }
}
