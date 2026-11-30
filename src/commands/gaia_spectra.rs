//! `psf-guard gaia-spectra`: fetch the Gaia XP spectra of a field's stars,
//! which every later color calibration of an image inside the field uses.

use anyhow::{Context, Result};
use psf_studio_core::gaia_spectra::{self, FieldSpectra, FieldStar};

/// Where the spectra come from, as a person reads it.
const SOURCE: &str = "Gaia DR3 XP sampled spectra (ESA/Gaia/DPAC, CC BY-SA 3.0 IGO), \
                      from GAVO's gdr3spec table";

pub fn run(ra: f64, dec: f64, radius: f64, max_g: f32) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let downloader = seiza_sources::SourceDownloader::new()?;
    println!("Fetching the Gaia XP spectra of stars to G {max_g} within {radius}° of {ra:.4}, {dec:+.4}...");
    let stars = runtime
        .block_on(downloader.gaia_xp_cone(ra, dec, radius, max_g))
        .context("fetching the Gaia XP spectra")?;
    let field = field(ra, dec, radius, max_g, stars);
    let path = gaia_spectra::write_field(&gaia_spectra::spectra_dir(), &field)
        .context("keeping the Gaia XP spectra")?;
    println!(
        "Kept the spectra of {} stars in {}",
        field.stars.len(),
        path.display()
    );
    Ok(())
}

/// The field's spectra as PSF Guard keeps them. Stars sampled on another
/// grid than the first star's are left out.
fn field(
    ra: f64,
    dec: f64,
    radius_deg: f64,
    max_g: f32,
    stars: Vec<seiza_sources::GaiaXpSpectrum>,
) -> FieldSpectra {
    let wavelengths_nm = stars
        .first()
        .map(|star| star.wavelengths_nm.clone())
        .unwrap_or_default();
    FieldSpectra {
        ra,
        dec,
        radius_deg,
        max_g,
        source: SOURCE.into(),
        stars: stars
            .into_iter()
            .filter(|star| star.wavelengths_nm == wavelengths_nm)
            .map(|star| FieldStar {
                source_id: star.source_id,
                ra: star.ra,
                dec: star.dec,
                g: star.g,
                flux: star.flux,
            })
            .collect(),
        wavelengths_nm,
    }
}
