//! Continuum subtraction that follows color, for a color preview.
//!
//! The fits and the subtraction are [`psf_studio_core::color_continuum`]'s,
//! which PSF Studio runs too. This module keeps a line's result with the
//! preview's other files, and gives the preview what it needs to display it.

use super::{
    fingerprint, write_json_atomic, write_linear, EmissionProcessing, LinearImage, StackColorRole,
    SEIZA_STACKING_OUTPUT_VERSION,
};
use psf_studio_core::color::{ColorContinuum, ContinuumColors};
use psf_studio_core::color_continuum::{self, fit_field_stars, subtract, Broadband};
use seiza_stacking::{
    ContinuumDiagnostics, ContinuumFitOutcome, ContinuumOrigin, ContinuumPlan, ContinuumSkipReason,
    ContinuumSources,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path as FsPath;

/// What continuum subtraction by color found in one line.
#[derive(Clone, Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StackContinuumByColor")]
pub struct ContinuumByColor {
    pub colors: ContinuumColors,
    /// The field stars' weights for the first two references. Without them,
    /// the light around a galaxy is subtracted at the scale of its edge.
    pub star_weights: Option<[f64; 2]>,
    pub stars_used: usize,
    /// The usual share of a star's light left in the line.
    pub starlight_left: Option<f64>,
    /// How the scale changes with color in the reddest, middle and bluest
    /// thirds of the galaxy.
    pub galaxy_slopes: Option<[f64; 3]>,
    /// The share of the picture the galaxy's own colors were used in.
    pub galaxy_covered: Option<f64>,
}

/// A line's report, kept beside its residual.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum Report {
    Followed {
        color: ColorContinuum,
        sources: Box<ContinuumSources>,
        found: ContinuumByColor,
        /// The findings in words.
        detail: String,
        /// The residual where the line and its references are at the levels
        /// the display starts from.
        background_offset: f64,
        /// How the display scales the residual to its references' units.
        share: f64,
        reference_flux_ratios: [f64; 2],
        /// The stars Seiza's checks chose from.
        diagnostics: Option<Box<ContinuumDiagnostics>>,
    },
    Skipped {
        color: ColorContinuum,
        detail: String,
        diagnostics: Option<Box<ContinuumDiagnostics>>,
    },
}

impl Report {
    /// What was subtracted, or why nothing was.
    pub fn detail(&self) -> &str {
        match self {
            Self::Followed { detail, .. } | Self::Skipped { detail, .. } => detail,
        }
    }
}

/// One line and what its continuum is fitted from. The sources, masks and
/// levels of the references are those of the first two.
pub(super) struct Line<'a> {
    pub role: StackColorRole,
    pub color: ColorContinuum,
    pub config: &'a EmissionProcessing,
    pub raw: &'a BTreeMap<StackColorRole, LinearImage>,
    pub sources: &'a ContinuumSources,
    pub masks: &'a [Option<&'a [u8]>],
    pub levels: &'a BTreeMap<StackColorRole, f64>,
}

impl Line<'_> {
    fn references(&self) -> [StackColorRole; 2] {
        let references = self.color.references(self.role);
        [references[0], references[1]]
    }

    /// The name of the kept result: every input that changes its pixels.
    pub fn cache_id(&self) -> Result<String, String> {
        psf_guard_workers::remote_work::steps::identity_json(&(
            "by-color",
            color_continuum::VERSION,
            SEIZA_STACKING_OUTPUT_VERSION,
            self.sources,
            &self.color,
            &self.config.fit,
            &self.config.photometry,
        ))
        .map(|payload| fingerprint(&payload))
        .map_err(|error| error.to_string())
    }

    /// The line without its continuum and its report, from `directory` when
    /// they are kept there. `None` for the image of a line that was skipped.
    pub fn subtract(
        &self,
        directory: &FsPath,
        headers: &[(String, seiza_fits::HeaderValue)],
    ) -> Result<(Option<LinearImage>, Report), String> {
        let report_path = directory.join("report.json");
        let fits_path = directory.join("residual.fits");
        let kept = std::fs::read(&report_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Report>(&bytes).ok());
        match kept {
            Some(report @ Report::Skipped { .. }) => return Ok((None, report)),
            Some(report @ Report::Followed { .. }) if fits_path.is_file() => {
                let residual = psf_studio_core::image_io::open_linear_frame(&fits_path)
                    .map_err(|error| error.to_string())?
                    .image;
                return Ok((Some(residual), report));
            }
            _ => {}
        }
        let (residual, report) = self.fit()?;
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        if let Some(residual) = &residual {
            write_linear(&fits_path, residual, headers, self.role)?;
        }
        write_json_atomic(&report_path, &report)?;
        Ok((residual, report))
    }

    fn fit(&self) -> Result<(Option<LinearImage>, Report), String> {
        let references = self.references();
        let line = &self.raw[&self.role];
        let images: Vec<&LinearImage> = references.iter().map(|role| &self.raw[role]).collect();
        let outcome = crate::color_steps::fit_continuum_line(
            line,
            &images,
            self.sources,
            self.masks,
            self.config,
            &Default::default(),
            self.role.label(),
        )?;
        let (diagnostics, refused) = match outcome {
            ContinuumFitOutcome::Fitted { plan } => (plan.diagnostics, None),
            ContinuumFitOutcome::Skipped {
                reason,
                detail,
                diagnostics,
            } => (Some(diagnostics), Some((reason, detail))),
        };
        let skipped = |detail: String| {
            Ok((
                None,
                Report::Skipped {
                    color: self.color,
                    detail,
                    diagnostics: diagnostics.clone().map(Box::new),
                },
            ))
        };
        // Without the clipped pixels no star can be chosen.
        if let Some((ContinuumSkipReason::UnknownSaturation, detail)) = refused
            && self.color.colors == ContinuumColors::Stars
        {
            return skipped(detail);
        }
        let broadband = Broadband {
            red: self.raw.get(&StackColorRole::Red),
            green: self.raw.get(&StackColorRole::Green),
            blue: self.raw.get(&StackColorRole::Blue),
        };
        let subtracted = fit_field_stars(
            self.role,
            line,
            broadband,
            diagnostics.as_ref(),
            &self.color,
            self.config,
        )
        .and_then(|stars| {
            subtract(self.role, line, broadband, &self.color, stars.as_ref())
                .map(|line| (line, stars))
        });
        let (line, stars) = match subtracted {
            Ok(subtracted) => subtracted,
            Err(reason) => return skipped(reason),
        };
        let level = |role: &StackColorRole| self.levels[role];
        let report = Report::Followed {
            color: self.color,
            sources: Box::new(self.sources.clone()),
            found: ContinuumByColor {
                colors: self.color.colors,
                star_weights: stars.map(|stars| stars.weights),
                stars_used: stars.map_or(0, |stars| stars.used),
                starlight_left: stars.map(|stars| stars.left),
                galaxy_slopes: line
                    .galaxy
                    .map(|galaxy| galaxy.thirds.map(|third| third.slope)),
                galaxy_covered: line.galaxy.map(|galaxy| galaxy.covered),
            },
            detail: line.words(self.role, &self.color, stars.as_ref()),
            background_offset: line.level(
                level(&self.role),
                [level(&references[0]), level(&references[1])],
            ),
            share: line.usual.share,
            reference_flux_ratios: [1.0, line.usual.other],
            diagnostics: diagnostics.map(Box::new),
        };
        Ok((Some(line.image), report))
    }

    /// The channels the line is added to in an RGB picture, and a plan that
    /// gives the scale in each. The plan describes the usual star and is for
    /// the display alone: nothing is subtracted with it.
    ///
    /// Ha and SII are added to R, and OIII to G and B.
    pub fn display_plan(
        &self,
        share: f64,
        ratios: [f64; 2],
    ) -> (Vec<StackColorRole>, ContinuumPlan) {
        let references = self.references();
        let count = if self.role == StackColorRole::Oiii {
            2
        } else {
            1
        };
        let mut sources = self.sources.clone();
        sources.references.truncate(count);
        (
            references[..count].to_vec(),
            ContinuumPlan {
                schema_version: 1,
                sources,
                coefficients: [share, 0.0][..count].to_vec(),
                reference_flux_ratios: ratios[..count].to_vec(),
                origin: ContinuumOrigin::Manual,
                diagnostics: None,
                psf_matching: None,
            },
        )
    }
}

/// Refuses a calibrated flux export with continuum subtraction by color: the
/// export needs one exact weight for each reference.
pub(crate) fn refuse_flux_export(config: &EmissionProcessing) -> Result<(), String> {
    if config.by_color().is_none() || config.flux_calibration.is_none() {
        return Ok(());
    }
    Err("Calibrated line flux needs one scale for each line. Choose One scale under Method, or remove the flux calibration".into())
}

/// The references a line's result lists, in the order of its weights.
pub(super) fn references(
    role: StackColorRole,
    color: Option<&ColorContinuum>,
) -> Vec<StackColorRole> {
    match color {
        Some(color) => color.references(role),
        None if role == StackColorRole::Oiii => vec![StackColorRole::Green, StackColorRole::Blue],
        None => vec![StackColorRole::Red],
    }
}

/// The version of subtraction by color, for the identity of a picture made
/// from its residuals. Empty for one scale.
pub(crate) fn by_color_identity(config: Option<&EmissionProcessing>) -> String {
    match config.and_then(EmissionProcessing::by_color) {
        Some(_) => format!(":by-color-{}", color_continuum::VERSION),
        None => String::new(),
    }
}

#[cfg(test)]
#[path = "by_color_tests.rs"]
mod tests;
