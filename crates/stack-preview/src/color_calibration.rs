//! Photometric color calibration of RGB and LRGB previews against Gaia.
//!
//! Seiza does the work (`seiza_compose::calibrate_and_stretch` and its
//! calibration half, `calibrate_color_image`). This module plans it and
//! gives Seiza the solution of the image it calibrates: the reference
//! frame's fresh pixel solve, or a solve of the generated mosaic canvas,
//! carried through the stack's recorded layout and composition crop with
//! `seiza_compose::transform_wcs`.
//!
//! Narrowband palettes are false color and never calibrate.

// The settings, the outcome and the calibration of three channels are in
// the crate PSF Studio shares, which calibrates a picture the same way.
pub(crate) use psf_studio_core::calibration::{calibrate_channels, recolor_clipped};
pub use psf_studio_core::calibration::{
    StackColorCalibration, StackColorCalibrationOutcome, StackColorCalibrationReport,
    StackColorCalibrationSkip, StackColorCalibrationSkipReason, StackColorFit,
    StackColorWhiteReference,
};
pub(crate) use psf_studio_core::color::interleave;
use seiza_compose::space::WorkingSpace;
use seiza_stacking::{LinearImage, ReferenceRegion};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

use super::StackSkyOrientation;
use psf_guard_quality::astrometry::{AstrometryCatalogFileSignature, AstrometrySolutionResponse};

/// The primaries of PSF Guard's color previews: sRGB, whose profile their
/// PNGs carry. A calibration through filters' curves carries red, green and
/// blue into it.
pub(crate) const PREVIEW_SPACE: WorkingSpace = WorkingSpace::Srgb;

/// What a calibration rests on, fixed when the job is prepared. It is part
/// of the job's cache identity, so a new solve or a newly installed catalog
/// makes a new preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct StackColorCalibrationBasis {
    /// A generated mosaic has its own pixel solve, without an acquired-image ID.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub mosaic_canvas: bool,
    /// Available solver resources while an unsolved mosaic is awaiting a retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mosaic_retry_fingerprint: Option<String>,
    /// The acquired reference frame; absent for a generated mosaic canvas.
    pub reference_image_id: Option<psf_stacking::ids::ImageId>,
    /// SHA-256 of the reference-frame or mosaic-canvas pixel solve.
    pub solution_fingerprint: Option<String>,
    /// The Gaia photometry file, when one is installed.
    pub catalog: Option<AstrometryCatalogFileSignature>,
    /// The release of Seiza's color composition that calibrates,
    /// `seiza_compose::OUTPUT_VERSION`. Empty in a record from before PSF
    /// Guard recorded it, which is then out of date.
    #[serde(default)]
    pub compose_version: String,
    /// The sensor whose curve predicts the stars' colors, once an automatic
    /// sensor is found from the camera; absent without a filter set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sensor: Option<psf_studio_core::calibration::CalibrationSensor>,
    /// The installed Gaia XP spectra catalog, by file name, size and
    /// modification time, when the calibration predicts through curves:
    /// installing or replacing it makes the calibration out of date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gaia_spectra: Option<String>,
    /// The space a calibration through curves carried red, green and blue
    /// into, [`PREVIEW_SPACE`]. Absent in a record from before PSF Guard
    /// converted them, which is then out of date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "'srgb' | 'display_p3' | 'rec2020'")]
    pub space: Option<WorkingSpace>,
    /// The Julian year the reference frame was taken, which Gaia DR4
    /// positions are moved to ([`basis_epoch`]). Absent while no Gaia DR4
    /// file is installed, so a record or a key made before DR4 catalogs
    /// stays the same, and absent when the plate solve records no date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub observation_epoch: Option<f64>,
}

/// The Julian year `solution`'s frame was taken, when its plate solve
/// records the date ([`psf_studio_core::gaia_photometry::observation_epoch`]).
fn observation_epoch(solution: &AstrometrySolutionResponse) -> Option<f64> {
    solution
        .capture_time
        .as_deref()
        .and_then(psf_studio_core::gaia_photometry::observation_epoch)
}

/// The year a calibration's basis records: [`observation_epoch`], when a
/// Gaia DR4 file is installed. The DR3 catalog has no proper motions, so
/// the year changes nothing while it is all that is installed.
fn basis_epoch(
    catalog: Option<&AstrometryCatalogFileSignature>,
    solution: Option<&AstrometrySolutionResponse>,
) -> Option<f64> {
    catalog?.companions.as_ref()?;
    observation_epoch(solution?)
}

/// How Gaia stars reach the composition grid: its pixel solve and layout.
/// A mosaic's solution is already on the integrated canvas.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StarPlacement {
    #[serde(with = "wcs_form")]
    pub(crate) wcs: seiza::Wcs,
    pub(crate) orientation: StackSkyOrientation,
    /// The Julian year the solved frame was taken, when its plate solve
    /// records the date: a Gaia DR4 star is moved to that year by its
    /// proper motion. `None` reads the stars where they were at J2017.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observation_epoch: Option<f64>,
}

/// A prepared calibration: what it rests on, and either the way to place
/// stars or the reason it cannot run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ColorCalibrationPlan {
    pub(super) settings: StackColorCalibration,
    pub(super) basis: StackColorCalibrationBasis,
    pub(super) placement: Result<StarPlacement, StackColorCalibrationSkip>,
}

/// The Gaia catalogs a preview's calibration reads: the installed Gaia
/// catalogs, open, and the folder of the server's catalogs, where a
/// calibration through curves finds the Gaia spectra catalog when it is
/// installed.
pub(crate) struct OpenedGaia {
    pub(crate) photometry: std::sync::Arc<psf_studio_core::gaia_photometry::GaiaPhotometry>,
    pub(crate) spectra: psf_studio_core::calibration::GaiaSource,
}

impl OpenedGaia {
    /// The server's catalogs, with the photometry catalog opened.
    pub(crate) fn open(
        astrometry: &psf_guard_quality::astrometry::AstrometryContext,
    ) -> Result<Self, String> {
        let (photometry, _) = astrometry.gaia_photometry_catalog()?;
        Ok(Self {
            photometry,
            spectra: astrometry.catalog_source(),
        })
    }

    /// The catalogs, read at `observation_epoch`: the year of the
    /// picture's [`StarPlacement`].
    pub(crate) fn catalogs(
        &self,
        observation_epoch: Option<f64>,
    ) -> psf_studio_core::calibration::GaiaCatalogs<'_> {
        psf_studio_core::calibration::GaiaCatalogs {
            photometry: &self.photometry,
            spectra: &self.spectra,
            observation_epoch,
        }
    }
}

/// Plan the calibration of a composition registered to `reference`'s grid.
/// `spectra` is where the Gaia spectra catalog is looked for: its identity
/// is part of the basis of a calibration through curves.
pub(super) fn plan(
    settings: StackColorCalibration,
    reference_image_id: Option<psf_stacking::ids::ImageId>,
    orientation: Option<&StackSkyOrientation>,
    solution: Option<&AstrometrySolutionResponse>,
    catalog: Option<AstrometryCatalogFileSignature>,
    spectra: &psf_studio_core::calibration::GaiaSource,
) -> ColorCalibrationPlan {
    let solution_fingerprint = solution.map(solution_fingerprint);
    let basis = StackColorCalibrationBasis {
        mosaic_canvas: super::canvas_astrometry::is_mosaic(orientation),
        mosaic_retry_fingerprint: None,
        reference_image_id,
        solution_fingerprint,
        catalog: catalog.clone(),
        compose_version: super::SEIZA_COMPOSE_OUTPUT_VERSION.into(),
        sensor: settings.uses_curves().then_some(settings.sensor),
        gaia_spectra: settings
            .uses_curves()
            .then(|| psf_studio_core::gaia_spectra::catalog_identity(spectra))
            .flatten(),
        space: settings.uses_curves().then_some(PREVIEW_SPACE),
        observation_epoch: basis_epoch(catalog.as_ref(), solution),
    };
    let placement = match (solution, orientation) {
        (None, Some(orientation)) if super::canvas_astrometry::is_mosaic(Some(orientation)) => {
            Err(StackColorCalibrationSkip::new(
                if catalog.is_none() {
                    StackColorCalibrationSkipReason::NoGaiaCatalog
                } else {
                    StackColorCalibrationSkipReason::NoMosaicSolve
                },
                if catalog.is_none() {
                    "Gaia colors are not installed"
                } else {
                    "The mosaic canvas has no usable pixel solve; PSF Guard solves it when color calibration runs"
                },
            ))
        }
        (None, _) => Err(StackColorCalibrationSkip::new(
            StackColorCalibrationSkipReason::NoPlateSolve,
            "The reference frame has no plate solve",
        )),
        (Some(_), None) => Err(StackColorCalibrationSkip::new(
            StackColorCalibrationSkipReason::Failed,
            "The reference stack records no sky layout; rebuild it",
        )),
        (Some(_), Some(_)) if catalog.is_none() => Err(StackColorCalibrationSkip::new(
            StackColorCalibrationSkipReason::NoGaiaCatalog,
            "Gaia colors are not installed",
        )),
        (Some(solution), Some(orientation)) => Ok(StarPlacement {
            wcs: psf_guard_quality::astrometry::wcs_from_response(&solution.wcs),
            orientation: orientation.clone(),
            observation_epoch: observation_epoch(solution),
        }),
    };
    ColorCalibrationPlan {
        settings,
        basis,
        placement,
    }
}

fn solution_fingerprint(solution: &AstrometrySolutionResponse) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        serde_json::to_vec(&(&solution.wcs, solution.image_width, solution.image_height))
            .expect("a WCS serializes"),
    );
    let mut fingerprint = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut fingerprint, "{byte:02x}").expect("writing to a String cannot fail");
    }
    fingerprint
}

impl StarPlacement {
    /// The solution of the grid every channel is registered to, or of the
    /// part of it a composition kept: the reference frame's solve carried
    /// through the stack's layout and the crop.
    pub(crate) fn wcs_on(&self, crop: Option<ReferenceRegion>) -> Result<seiza::Wcs, String> {
        psf_studio_core::calibration::carry_wcs(&self.wcs, self.orientation.source_to_output, crop)
    }
}

/// What an OSC stack offers color calibration: its reference-frame or
/// mosaic-canvas pixel solve, sky layout, and installed Gaia catalog, read
/// when the stack's processing is requested.
#[derive(Debug, Clone)]
pub struct StackCalibrationSource {
    pub(super) solve_error: Option<String>,
    pub(super) mosaic_retry_fingerprint: Option<String>,
    pub(super) reference_image_id: Option<psf_stacking::ids::ImageId>,
    pub(super) orientation: Option<StackSkyOrientation>,
    pub(super) solution: Option<AstrometrySolutionResponse>,
    pub(super) catalog: Option<AstrometryCatalogFileSignature>,
    /// The camera the reference frame's FITS file names, which gives a
    /// color sensor's curves.
    pub(super) camera: Option<String>,
    /// Where the server's catalogs are, for the Gaia spectra catalog a
    /// color sensor's calibration reads.
    pub(super) spectra: psf_studio_core::calibration::GaiaSource,
}

impl StackCalibrationSource {
    /// What a calibration made now would rest on.
    pub(super) fn basis(&self) -> StackColorCalibrationBasis {
        StackColorCalibrationBasis {
            mosaic_canvas: super::canvas_astrometry::is_mosaic(self.orientation.as_ref()),
            mosaic_retry_fingerprint: self.mosaic_retry_fingerprint.clone(),
            reference_image_id: self.reference_image_id,
            solution_fingerprint: self.solution.as_ref().map(solution_fingerprint),
            catalog: self.catalog.clone(),
            compose_version: super::SEIZA_COMPOSE_OUTPUT_VERSION.into(),
            sensor: None,
            gaia_spectra: None,
            space: None,
            observation_epoch: basis_epoch(self.catalog.as_ref(), self.solution.as_ref()),
        }
    }

    pub(super) fn plan(&self, settings: StackColorCalibration) -> ColorCalibrationPlan {
        // A color camera has no filter set: when PSF Guard knows its
        // sensor, the sensor's red, green and blue pixels are the curves;
        // otherwise the stars' colors are fitted.
        let settings = StackColorCalibration {
            filters: psf_studio_core::calibration::CalibrationFilters::None,
            narrowband_filters: None,
            narrowband: false,
            ..settings
        }
        .for_camera(self.camera.as_deref());
        let settings = if settings.sensor.is_color() {
            settings
        } else {
            StackColorCalibration {
                sensor: psf_studio_core::calibration::CalibrationSensor::Auto,
                ..settings
            }
        };
        let mut plan = plan(
            settings,
            self.reference_image_id,
            self.orientation.as_ref(),
            self.solution.as_ref(),
            self.catalog.clone(),
            &self.spectra,
        );
        plan.basis.mosaic_retry_fingerprint = self.mosaic_retry_fingerprint.clone();
        if let Err(skip) = &mut plan.placement
            && skip.reason == StackColorCalibrationSkipReason::NoMosaicSolve
            && let Some(error) = &self.solve_error
        {
            skip.detail = format!("The mosaic canvas could not be plate solved: {error}");
        }
        plan
    }
}

/// Why a one-shot-color result is out of date, if it is: the solve or the
/// Gaia catalog its calibration rested on (`recorded`) is not what
/// `current` offers now. A result recorded before the basis was kept is
/// judged by its outcome instead: a skip for a missing catalog or solve is
/// out of date once there is one. Text in the card's "Out of date — …"
/// form, without the action.
pub(super) fn calibration_outdated(
    recorded: Option<&StackColorCalibrationBasis>,
    outcome: Option<&StackColorCalibrationOutcome>,
    current: &StackCalibrationSource,
) -> Option<&'static str> {
    let now = current.basis();
    let Some(recorded) = recorded else {
        return match outcome {
            Some(StackColorCalibrationOutcome::Skipped(skip))
                if now.mosaic_canvas
                    && skip.reason == StackColorCalibrationSkipReason::NoPlateSolve =>
            {
                Some("Out of date — mosaic color calibration now uses the canvas plate solve")
            }
            Some(StackColorCalibrationOutcome::Skipped(skip))
                if skip.reason == StackColorCalibrationSkipReason::NoGaiaCatalog
                    && now.catalog.is_some() =>
            {
                Some("Out of date — Gaia colors were installed")
            }
            Some(StackColorCalibrationOutcome::Skipped(skip))
                if skip.reason == StackColorCalibrationSkipReason::NoPlateSolve
                    && now.solution_fingerprint.is_some() =>
            {
                Some("Out of date — the reference frame is now plate solved")
            }
            _ => None,
        };
    };
    if recorded.mosaic_canvas != now.mosaic_canvas {
        return Some("Out of date — mosaic color calibration now uses the canvas plate solve");
    }
    match (&recorded.catalog, &now.catalog) {
        (None, Some(_)) => return Some("Out of date — Gaia colors were installed"),
        (Some(_), None) => return Some("Out of date — Gaia colors were removed"),
        (Some(then), Some(now)) if then != now => return Some("Out of date — Gaia colors changed"),
        _ => {}
    }
    if recorded.mosaic_retry_fingerprint != now.mosaic_retry_fingerprint {
        return Some("Out of date — the mosaic plate-solving resources changed");
    }
    if recorded.reference_image_id != now.reference_image_id {
        return Some("Out of date — the reference frame changed");
    }
    // A calibration through a color sensor's curves read the Gaia spectra
    // catalog, when one was installed.
    if recorded.sensor.is_some() {
        match (
            &recorded.gaia_spectra,
            &psf_studio_core::gaia_spectra::catalog_identity(&current.spectra),
        ) {
            (None, Some(_)) => return Some("Out of date — Gaia spectra were installed"),
            (Some(_), None) => return Some("Out of date — Gaia spectra were removed"),
            (Some(then), Some(now)) if then != now => {
                return Some("Out of date — Gaia spectra changed");
            }
            _ => {}
        }
        if recorded.space != Some(PREVIEW_SPACE) {
            return Some("Out of date — colors are now converted from the camera's to sRGB");
        }
    }
    match (&recorded.solution_fingerprint, &now.solution_fingerprint) {
        (None, Some(_)) => return Some("Out of date — the reference frame is now plate solved"),
        (then, now) if then != now => {
            return Some("Out of date — the reference frame's plate solve changed");
        }
        _ => {}
    }
    // The catalog and the solve are the same, so the solve now records
    // when the frame was taken, or no longer does.
    if recorded.observation_epoch != now.observation_epoch {
        return Some("Out of date — the reference frame's plate solve changed");
    }
    // Last, so a change the person can act on is named first.
    (recorded.compose_version != now.compose_version)
        .then_some("Out of date — Seiza's color calibration changed")
}

/// Calibrate a linear RGB stack, as a one-shot-color camera made it, on its
/// own grid. Returns the calibrated copy, or `None` when calibration did
/// not run, with what happened. `clipped`, the stack's clipped map on the
/// same grid, renders the calibrated copy's clipped pixels neutral, so the
/// channels' gains do not tint a clipped star core.
pub(super) fn calibrate_stack(
    plan: &ColorCalibrationPlan,
    image: &LinearImage,
    clipped: Option<&LinearImage>,
    open_catalog: &dyn Fn() -> Result<OpenedGaia, String>,
) -> (Option<LinearImage>, StackColorCalibrationOutcome) {
    use StackColorCalibrationSkipReason as Reason;

    let placement = match &plan.placement {
        Ok(placement) => placement,
        Err(skip) => return (None, StackColorCalibrationOutcome::Skipped(skip.clone())),
    };
    if image.channels != 3 {
        return (
            None,
            StackColorCalibrationOutcome::skipped(Reason::Failed, "The stack is not RGB"),
        );
    }
    if (image.width, image.height)
        != (
            placement.orientation.output_width,
            placement.orientation.output_height,
        )
    {
        return (
            None,
            StackColorCalibrationOutcome::skipped(
                Reason::Failed,
                "The stack's sky layout does not match its pixels; rebuild it",
            ),
        );
    }
    let wcs = match placement.wcs_on(None) {
        Ok(wcs) => wcs,
        Err(error) => {
            return (
                None,
                StackColorCalibrationOutcome::skipped(Reason::Failed, error),
            )
        }
    };
    let catalog = match open_catalog() {
        Ok(catalog) => catalog,
        Err(error) => {
            return (
                None,
                StackColorCalibrationOutcome::skipped(
                    Reason::NoGaiaCatalog,
                    format!("Gaia colors could not be opened: {error}"),
                ),
            )
        }
    };
    let mut calibrated = image.clone();
    let epoch = placement.observation_epoch;
    let options = seiza_compose::ColorCalibrationOptions {
        observation_epoch: epoch,
        ..plan.settings.options_for_rgb(
            &wcs,
            (calibrated.width, calibrated.height),
            &catalog.spectra,
            PREVIEW_SPACE,
        )
    };
    let (release, gaia) =
        catalog
            .photometry
            .for_image(&wcs, calibrated.width, calibrated.height, epoch);
    let outcome = StackColorCalibrationOutcome::from(seiza_compose::calibrate_color_image(
        &mut calibrated,
        Some(&wcs),
        gaia,
        &options,
    ))
    .against(release)
    .touching(psf_studio_core::gaia_photometry::dr4_cells(
        &wcs,
        calibrated.width,
        calibrated.height,
        epoch,
    ));
    if outcome.is_calibrated() {
        recolor_clipped(&mut calibrated, clipped);
        (Some(calibrated), outcome)
    } else {
        (None, outcome)
    }
}

/// Note on a calibrated outcome that the stretch after it treats each
/// channel on its own, which undoes most of the balance.
pub(super) fn mark_stretched_separately(outcome: &mut StackColorCalibrationOutcome) {
    if let StackColorCalibrationOutcome::Calibrated(report) = outcome {
        report.stretched_separately = true;
    }
}

/// Interleave three mono channels on one grid into an RGB image.
#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn mosaic_calibration_uses_the_canvas_solve_without_a_reference_image() {
        let directory = tempfile::tempdir().unwrap();
        let layout = StackSkyOrientation {
            source: "mosaic canvas".into(),
            ..orientation(1200, 1000)
        };
        let placement = StarPlacement {
            wcs: wcs(),
            orientation: layout.clone(),
            observation_epoch: None,
        };
        let ([mut red, mut green, mut blue], stars) = field(&placement);
        let gaia = catalog(directory.path(), &stars);
        let signature = AstrometryCatalogFileSignature {
            name: "gaia_photometry".into(),
            path: directory
                .path()
                .join("stars-gaia-photometry.bin")
                .display()
                .to_string(),
            format: "SEIZAPH1".into(),
            size_bytes: 1,
            modified_unix_seconds: 1,
            modified_subsec_nanos: 0,
            sha256: None,
            companions: None,
        };
        let mut solved = solution();
        solved.image_width = 1200;
        solved.image_height = 1000;
        let plan = plan(
            StackColorCalibration::default(),
            None,
            Some(&layout),
            Some(&solved),
            Some(signature),
            &NO_SPECTRA,
        );
        assert!(plan.basis.mosaic_canvas);
        assert_eq!(plan.basis.reference_image_id, None);
        let stack = interleave(&red, &green, &blue).unwrap();
        let placement = plan.placement.as_ref().unwrap();
        let (ra, dec) = wcs().pixel_to_world(300.0, 200.0);
        let (x, y) = placement
            .wcs_on(Some(ReferenceRegion {
                x: 100,
                y: 80,
                width: 1000,
                height: 800,
            }))
            .unwrap()
            .world_to_pixel(ra, dec)
            .unwrap();
        assert!(
            (x - 200.0).abs() < 1e-6 && (y - 120.0).abs() < 1e-6,
            "{x} {y}"
        );
        let outcome = calibrate_channels(
            [&mut red, &mut green, &mut blue],
            &placement.wcs_on(None).unwrap(),
            photometry_only(&gaia),
            &StackColorCalibration::default(),
            None,
            PREVIEW_SPACE,
        );
        let StackColorCalibrationOutcome::Calibrated(report) = outcome else {
            panic!("{outcome:?}");
        };
        assert!(report.stars_used >= 20);
        assert!((report.gains[0] - 1.0 / 0.6).abs() < 0.03);
        assert!((report.gains[2] - 1.0 / 1.4).abs() < 0.03);
        let gaia = std::sync::Arc::new(gaia);
        let (calibrated, outcome) =
            calibrate_stack(&plan, &stack, None, &|| Ok(opened(gaia.clone())));
        assert!(calibrated.is_some(), "{outcome:?}");
        assert!(matches!(
            outcome,
            StackColorCalibrationOutcome::Calibrated(_)
        ));
    }

    #[test]
    fn an_unsolved_mosaic_reports_the_canvas_and_invalidates_legacy_previews() {
        let layout = StackSkyOrientation {
            source: "mosaic canvas".into(),
            ..orientation(1000, 800)
        };
        let settings = StackColorCalibration::default();
        let missing = plan(settings, None, Some(&layout), None, None, &NO_SPECTRA);
        assert_eq!(
            missing.placement.unwrap_err().reason,
            StackColorCalibrationSkipReason::NoGaiaCatalog
        );
        let signature = AstrometryCatalogFileSignature {
            name: "gaia_photometry".into(),
            path: "/test/gaia.bin".into(),
            format: "SEIZAPH1".into(),
            size_bytes: 1,
            modified_unix_seconds: 1,
            modified_subsec_nanos: 0,
            sha256: None,
            companions: None,
        };
        let current = StackCalibrationSource {
            solve_error: None,
            mosaic_retry_fingerprint: None,
            reference_image_id: None,
            orientation: Some(layout),
            solution: None,
            catalog: Some(signature),
            camera: None,
            spectra: NO_SPECTRA.clone(),
        };
        let missing = current.plan(settings);
        assert_eq!(
            missing.placement.unwrap_err().reason,
            StackColorCalibrationSkipReason::NoMosaicSolve
        );
        let mut old_basis = current.basis();
        old_basis.mosaic_canvas = false;
        assert!(calibration_outdated(Some(&old_basis), None, &current).is_some());
        assert_eq!(
            calibration_outdated(Some(&current.basis()), None, &current),
            None
        );
        let mut retry = current.clone();
        retry.mosaic_retry_fingerprint = Some("new solver resources".into());
        retry.solve_error = Some("star catalog unavailable".into());
        assert_eq!(
            calibration_outdated(Some(&current.basis()), None, &retry),
            Some("Out of date — the mosaic plate-solving resources changed")
        );
        assert!(retry
            .plan(settings)
            .placement
            .unwrap_err()
            .detail
            .contains("star catalog unavailable"));
        let mut without_gaia = current.basis();
        without_gaia.catalog = None;
        assert_eq!(
            calibration_outdated(Some(&without_gaia), None, &retry),
            Some("Out of date — Gaia colors were installed")
        );
    }
    use seiza_compose::GaiaColorSource;

    /// A place with no Gaia spectra catalog, so a test never reads the one
    /// installed on the computer that runs it.
    pub(crate) static NO_SPECTRA: std::sync::LazyLock<psf_studio_core::calibration::GaiaSource> =
        std::sync::LazyLock::new(|| {
            psf_studio_core::calibration::GaiaSource::At("no-gaia-spectra-here".into())
        });

    /// `photometry`, and no spectra catalog.
    pub(crate) fn photometry_only(
        photometry: &psf_studio_core::gaia_photometry::GaiaPhotometry,
    ) -> psf_studio_core::calibration::GaiaCatalogs<'_> {
        psf_studio_core::calibration::GaiaCatalogs {
            photometry,
            spectra: &NO_SPECTRA,
            observation_epoch: None,
        }
    }

    /// `photometry` as the server opens it, with no spectra catalog.
    pub(crate) fn opened(
        photometry: std::sync::Arc<psf_studio_core::gaia_photometry::GaiaPhotometry>,
    ) -> OpenedGaia {
        OpenedGaia {
            photometry,
            spectra: NO_SPECTRA.clone(),
        }
    }

    pub(crate) fn orientation(width: usize, height: usize) -> StackSkyOrientation {
        StackSkyOrientation {
            convention: seiza_stacking::SKY_ORIENTATION_NAME.into(),
            version: seiza_stacking::SKY_ORIENTATION_VERSION,
            source: "test".into(),
            output_width: width,
            output_height: height,
            source_to_output: seiza_stacking::AffineTransform::IDENTITY,
        }
    }

    /// One arcsecond pixels, north up and east left, (56.75, 24.1) at
    /// pixel (500, 400).
    pub(crate) fn wcs() -> seiza::Wcs {
        seiza::Wcs::from_center_scale_rotation((56.75, 24.1), (500.0, 400.0), 1.0, 0.0, false)
    }

    /// A stack published half a turn round and drizzled 2x, from the
    /// 1000 x 800 reference frame `wcs` solves.
    fn turned() -> StarPlacement {
        StarPlacement {
            wcs: wcs(),
            observation_epoch: None,
            orientation: StackSkyOrientation {
                source_to_output: seiza_stacking::AffineTransform {
                    matrix: [[-1.0, 0.0], [0.0, -1.0]],
                    translation_x: 999.0,
                    translation_y: 799.0,
                }
                .then(seiza_stacking::AffineTransform::scale_about_pixel_centres(
                    2.0,
                )),
                ..orientation(2000, 1600)
            },
        }
    }

    #[test]
    fn a_sky_position_lands_on_the_composed_image_through_the_layout_and_crop() {
        let placement = turned();
        // A star at reference-frame pixel (480, 370).
        let (ra, dec) = placement.wcs.pixel_to_world(480.0, 370.0);
        // Turned, it is at (519, 429); drizzled 2x, that pixel's centre is
        // at 2 * 519 + 0.5, 2 * 429 + 0.5 on the stack's grid.
        let grid = placement.wcs_on(None).unwrap();
        let (x, y) = grid.world_to_pixel(ra, dec).unwrap();
        assert!(
            (x - 1038.5).abs() < 1e-6 && (y - 858.5).abs() < 1e-6,
            "{x} {y}"
        );
        // A composition cropped at (100, 50) moves it by that much.
        let cropped = placement
            .wcs_on(Some(ReferenceRegion {
                x: 100,
                y: 50,
                width: 1800,
                height: 1500,
            }))
            .unwrap();
        let (x, y) = cropped.world_to_pixel(ra, dec).unwrap();
        assert!(
            (x - 938.5).abs() < 1e-6 && (y - 808.5).abs() < 1e-6,
            "{x} {y}"
        );
    }

    /// Three registered mono channels whose camera records red at 0.6 and
    /// blue at 1.4 times a neutral response for a Sun-colored star, with
    /// redder stars brighter in red, and the Gaia sources for their stars.
    pub(crate) fn field(placement: &StarPlacement) -> ([LinearImage; 3], Vec<GaiaColorSource>) {
        let (width, height) = (
            placement.orientation.output_width,
            placement.orientation.output_height,
        );
        let sky = [120.0_f32, 100.0, 90.0];
        let mut data = [
            vec![0.0_f32; width * height],
            vec![0.0_f32; width * height],
            vec![0.0_f32; width * height],
        ];
        for (channel, plane) in data.iter_mut().enumerate() {
            for (index, value) in plane.iter_mut().enumerate() {
                let noise = ((index * 3 + channel) * 7919 % 13) as f32 * 0.3;
                *value = sky[channel] + noise;
            }
        }
        let mut sources = Vec::new();
        for index in 0..140 {
            let x = 30.0 + ((index * 7919) % (width - 60)) as f64 + ((index % 7) as f64) * 0.13;
            let y = 30.0 + ((index * 6271) % (height - 60)) as f64 + ((index % 5) as f64) * 0.17;
            let bp_rp = 0.1 + ((index * 37) % 160) as f32 / 100.0;
            let g = 9.0 + ((index * 13) % 40) as f32 / 10.0;
            let flux = 2.0e5 * 10f64.powf(-0.4 * f64::from(g - 9.0));
            let delta = f64::from(bp_rp - seiza_compose::SOLAR_BP_RP);
            let ratios = [
                0.6 * 10f64.powf(0.4 * 0.5 * delta),
                1.0,
                1.4 * 10f64.powf(-0.4 * 0.8 * delta),
            ];
            let sigma = 1.5_f64;
            for py in (y as usize).saturating_sub(10)..(y as usize + 11).min(height) {
                for px in (x as usize).saturating_sub(10)..(x as usize + 11).min(width) {
                    let r2 = (px as f64 - x).powi(2) + (py as f64 - y).powi(2);
                    let profile = (-r2 / (2.0 * sigma * sigma)).exp()
                        / (2.0 * std::f64::consts::PI * sigma * sigma);
                    for (channel, plane) in data.iter_mut().enumerate() {
                        plane[py * width + px] += (flux * ratios[channel] * profile) as f32;
                    }
                }
            }
            let (source_x, source_y) = placement.orientation.source_to_output.inverse_apply(x, y);
            let (ra, dec) = placement.wcs.pixel_to_world(source_x, source_y);
            sources.push(GaiaColorSource {
                ra,
                dec,
                pmra: None,
                pmdec: None,
                g,
                bp_rp: Some(bp_rp),
                ruwe: None,
                source_id: None,
            });
        }
        let [red, green, blue] = data;
        (
            [
                LinearImage::new(width, height, 1, red).unwrap(),
                LinearImage::new(width, height, 1, green).unwrap(),
                LinearImage::new(width, height, 1, blue).unwrap(),
            ],
            sources,
        )
    }

    /// A Gaia DR3 photometry catalog file holding `sources`, open.
    pub(crate) fn catalog(
        directory: &std::path::Path,
        sources: &[GaiaColorSource],
    ) -> psf_studio_core::gaia_photometry::GaiaPhotometry {
        let path = directory.join("stars-gaia-photometry.bin");
        let mut builder = seiza::catalog::PhotometryCatalogBuilder::new(90, 2016.0, "test");
        for source in sources {
            builder.add(seiza::catalog::PhotometricStar {
                ra: source.ra,
                dec: source.dec,
                g: source.g,
                bp_rp: source.bp_rp,
                reliable: true,
            });
        }
        builder.write_to(&path).unwrap();
        psf_studio_core::gaia_photometry::GaiaPhotometry::open(
            &psf_studio_core::gaia_photometry::GaiaFiles::only(&path),
        )
        .unwrap()
    }

    /// A Gaia DR4 science catalog file covering one degree about `center`
    /// to G `max_mag`, holding the `sources` that lie in it.
    fn dr4_catalog_file(
        directory: &std::path::Path,
        sources: &[GaiaColorSource],
        center: (f64, f64),
        max_mag: f32,
    ) -> std::path::PathBuf {
        dr4_catalog_file_of_moving_stars(directory, sources, center, max_mag, None)
    }

    /// [`dr4_catalog_file`], whose stars all have the proper motion
    /// `motion`: in right ascension and in declination, mas a year.
    fn dr4_catalog_file_of_moving_stars(
        directory: &std::path::Path,
        sources: &[GaiaColorSource],
        center: (f64, f64),
        max_mag: f32,
        motion: Option<(f64, f64)>,
    ) -> std::path::PathBuf {
        use seiza::catalog::gaia_dr4::{GaiaDr4Catalog, GaiaDr4Cone, GaiaDr4Star};
        let rows = sources
            .iter()
            .enumerate()
            // A catalog holds only the stars inside its region and limit.
            .filter(|(_, source)| {
                source.g <= max_mag
                    && seiza::catalog::angular_separation_deg(
                        source.ra, source.dec, center.0, center.1,
                    ) < 1.0
            })
            .map(|(index, source)| {
                let half = source.bp_rp.unwrap() / 2.0;
                GaiaDr4Star {
                    source_id: index as u64 + 1,
                    ra: source.ra,
                    dec: source.dec,
                    g: source.g,
                    bp: Some(source.g + half),
                    rp: Some(source.g - half),
                    g_flux_over_error: Some(500.0),
                    bp_flux_over_error: Some(300.0),
                    rp_flux_over_error: Some(300.0),
                    ruwe: Some(1.0),
                    pmra: motion.map(|(ra, _)| ra),
                    pmdec: motion.map(|(_, dec)| dec),
                    parallax_mas: None,
                    parallax_error_mas: None,
                    gsp_phot_distance: None,
                    xp: None,
                }
            })
            .collect();
        let path = directory.join(psf_studio_core::gaia_photometry::GAIA_DR4_FILE);
        let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        GaiaDr4Catalog::write_regional(
            file,
            GaiaDr4Cone {
                ra: center.0,
                dec: center.1,
                radius_deg: 1.0,
                max_mag,
            },
            rows,
        )
        .unwrap();
        path
    }

    /// A Gaia DR4 catalog records each star where it was at J2017.5. With
    /// the year the picture was taken, the stars are measured where their
    /// proper motions have carried them since.
    #[test]
    fn a_dated_picture_is_measured_where_gaia_dr4_stars_had_moved_to() {
        use psf_studio_core::gaia_photometry::{GaiaFiles, GaiaPhotometry, GaiaRelease};
        let placement = StarPlacement {
            wcs: wcs(),
            orientation: orientation(1200, 1000),
            observation_epoch: None,
        };
        let ([red, green, blue], sources) = field(&placement);
        // Every star moves north by 2.5″ a year, and the picture shows the
        // stars as they were eight years after the catalog's year: 20″,
        // which is 20 pixels, from where the catalog records them.
        let (taken, north_mas_a_year) = (2025.5, 2500.0);
        let moved_deg = (taken - 2017.5) * north_mas_a_year / 3.6e6;
        let at_catalog_year: Vec<GaiaColorSource> = sources
            .iter()
            .map(|source| GaiaColorSource {
                dec: source.dec - moved_deg,
                ..*source
            })
            .collect();
        let folder = tempfile::tempdir().unwrap();
        let file = dr4_catalog_file_of_moving_stars(
            folder.path(),
            &at_catalog_year,
            placement.wcs.crval,
            17.0,
            Some((0.0, north_mas_a_year)),
        );
        let catalog = GaiaPhotometry::open(&GaiaFiles::only(&file)).unwrap();
        let calibrate = |observation_epoch: Option<f64>| {
            let [mut red, mut green, mut blue] = [red.clone(), green.clone(), blue.clone()];
            calibrate_channels(
                [&mut red, &mut green, &mut blue],
                &placement.wcs_on(None).unwrap(),
                psf_studio_core::calibration::GaiaCatalogs {
                    observation_epoch,
                    ..photometry_only(&catalog)
                },
                &StackColorCalibration::default(),
                None,
                PREVIEW_SPACE,
            )
        };

        let dated = calibrate(Some(taken));
        let StackColorCalibrationOutcome::Calibrated(report) = &dated else {
            panic!("{dated:?}");
        };
        assert_eq!(report.gaia_release, GaiaRelease::Dr4, "{report:?}");
        assert!((report.gains[0] - 1.0 / 0.6).abs() < 0.03, "{report:?}");
        assert!((report.gains[2] - 1.0 / 1.4).abs() < 0.03, "{report:?}");
        assert!(report.stars_used >= 20, "{report:?}");

        // Without the year, the stars are looked for where they were.
        let undated = calibrate(None);
        let StackColorCalibrationOutcome::Skipped(skip) = &undated else {
            panic!("{undated:?}");
        };
        assert_eq!(
            skip.reason,
            StackColorCalibrationSkipReason::TooFewStars,
            "{skip:?}"
        );
    }

    #[test]
    fn channels_calibrate_against_a_dr4_catalog_and_dr3_where_it_does_not_reach() {
        use psf_studio_core::gaia_photometry::{GaiaFiles, GaiaPhotometry, GaiaRelease};
        let placement = StarPlacement {
            wcs: wcs(),
            orientation: orientation(1200, 1000),
            observation_epoch: None,
        };
        let ([red, green, blue], sources) = field(&placement);
        let on_image = placement.wcs.crval;
        // Ten degrees away: a regional catalog that does not cover the image.
        let elsewhere = (on_image.0, on_image.1 - 10.0);
        let calibrate = |catalog: &GaiaPhotometry| {
            let [mut red, mut green, mut blue] = [red.clone(), green.clone(), blue.clone()];
            calibrate_channels(
                [&mut red, &mut green, &mut blue],
                &placement.wcs_on(None).unwrap(),
                photometry_only(catalog),
                &StackColorCalibration::default(),
                None,
                PREVIEW_SPACE,
            )
        };
        let calibrated_against = |catalog: &GaiaPhotometry, release: GaiaRelease| {
            let outcome = calibrate(catalog);
            let StackColorCalibrationOutcome::Calibrated(report) = outcome else {
                panic!("{outcome:?}");
            };
            assert_eq!(report.gaia_release, release, "{report:?}");
            // A picture measured against DR3 records the DR4 sky cell it
            // lies in, which the card offers; one measured against DR4
            // has nothing to offer.
            assert_eq!(
                report.gaia_dr4_cells.len(),
                usize::from(release == GaiaRelease::Dr3),
                "{report:?}"
            );
            assert!((report.gains[0] - 1.0 / 0.6).abs() < 0.03, "{report:?}");
            assert!((report.gains[2] - 1.0 / 1.4).abs() < 0.03, "{report:?}");
            assert!(report.stars_used >= 20, "{report:?}");
        };
        let folder = tempfile::tempdir().unwrap();
        let dr3 = folder.path().join("stars-gaia-photometry.bin");
        drop(catalog(folder.path(), &sources));
        let open = |center, max_mag, dr3: Option<&std::path::Path>| {
            let dr4 = dr4_catalog_file(folder.path(), &sources, center, max_mag);
            GaiaPhotometry::open(&GaiaFiles {
                primary: dr4,
                dr3: dr3.map(std::path::Path::to_path_buf),
                cells: Vec::new(),
            })
            .unwrap()
        };

        // A DR4 catalog to G 17 on the image calibrates it, alone or with
        // the DR3 catalog installed.
        calibrated_against(&open(on_image, 17.0, None), GaiaRelease::Dr4);
        calibrated_against(&open(on_image, 17.0, Some(&dr3)), GaiaRelease::Dr4);
        // One that covers another part of the sky leaves the image to DR3.
        calibrated_against(&open(elsewhere, 17.0, Some(&dr3)), GaiaRelease::Dr3);
        // So does one to G 13, whose calibrators stop at G 10.
        calibrated_against(&open(on_image, 13.0, Some(&dr3)), GaiaRelease::Dr3);
        // With no DR3 catalog, the image the DR4 catalog does not cover is
        // not calibrated, and the reason is the catalog.
        let outcome = calibrate(&open(elsewhere, 17.0, None));
        let StackColorCalibrationOutcome::Skipped(skip) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            skip.reason,
            StackColorCalibrationSkipReason::NoGaiaCatalog,
            "{skip:?}"
        );
        // A sky cell installed beside the DR3 catalog calibrates the image
        // it covers, and one for another part of the sky leaves it to DR3.
        let cell = folder
            .path()
            .join("gaia-dr4-g20-science-pixel-00000001.bin");
        for (center, release) in [(on_image, GaiaRelease::Dr4), (elsewhere, GaiaRelease::Dr3)] {
            let written = dr4_catalog_file(folder.path(), &sources, center, 20.0);
            std::fs::rename(written, &cell).unwrap();
            let files = GaiaFiles::in_folders(&dr3, &[folder.path().to_path_buf()]);
            assert_eq!(files.cells, std::slice::from_ref(&cell));
            calibrated_against(&GaiaPhotometry::open(&files).unwrap(), release);
        }
    }

    #[test]
    fn registered_channels_calibrate_against_the_installed_catalog() {
        let placement = StarPlacement {
            wcs: wcs(),
            observation_epoch: None,
            orientation: StackSkyOrientation {
                source_to_output: seiza_stacking::AffineTransform {
                    matrix: [[-1.0, 0.0], [0.0, -1.0]],
                    translation_x: 1199.0,
                    translation_y: 999.0,
                },
                ..orientation(1200, 1000)
            },
        };
        let ([mut red, mut green, mut blue], sources) = field(&placement);
        let directory = tempfile::tempdir().unwrap();
        let catalog = catalog(directory.path(), &sources);
        let outcome = calibrate_channels(
            [&mut red, &mut green, &mut blue],
            &placement.wcs_on(None).unwrap(),
            photometry_only(&catalog),
            &StackColorCalibration::default(),
            None,
            PREVIEW_SPACE,
        );
        let StackColorCalibrationOutcome::Calibrated(report) = outcome else {
            panic!("{outcome:?}");
        };
        assert!((report.gains[0] - 1.0 / 0.6).abs() < 0.03, "{report:?}");
        assert_eq!(report.gains[1], 1.0);
        assert!((report.gains[2] - 1.0 / 1.4).abs() < 0.03, "{report:?}");
        assert!(report.stars_used >= 20, "{report:?}");
        // The channels now carry the gains, and the sky is one gray.
        let median = |image: &LinearImage| {
            let mut values = image.data.clone();
            values.sort_by(f32::total_cmp);
            values[values.len() / 2]
        };
        let (r, g, b) = (median(&red), median(&green), median(&blue));
        assert!((r - g).abs() < 1.0 && (b - g).abs() < 1.0, "{r} {g} {b}");
    }

    #[test]
    fn a_field_with_too_few_stars_is_left_alone_and_says_why() {
        let placement = StarPlacement {
            wcs: wcs(),
            orientation: orientation(1200, 1000),
            observation_epoch: None,
        };
        let ([mut red, mut green, mut blue], sources) = field(&placement);
        let before = [red.clone(), green.clone(), blue.clone()];
        let directory = tempfile::tempdir().unwrap();
        let catalog = catalog(directory.path(), &sources[..8]);
        let outcome = calibrate_channels(
            [&mut red, &mut green, &mut blue],
            &placement.wcs_on(None).unwrap(),
            photometry_only(&catalog),
            &StackColorCalibration::default(),
            None,
            PREVIEW_SPACE,
        );
        let StackColorCalibrationOutcome::Skipped(skip) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(skip.reason, StackColorCalibrationSkipReason::TooFewStars);
        assert_eq!([red, green, blue], before);
    }

    #[test]
    fn a_one_shot_color_stack_calibrates_on_its_own_grid_or_says_why_not() {
        let placement = StarPlacement {
            wcs: wcs(),
            orientation: orientation(1200, 1000),
            observation_epoch: None,
        };
        let ([red, green, blue], sources) = field(&placement);
        let stack = interleave(&red, &green, &blue).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let catalog = std::sync::Arc::new(catalog(directory.path(), &sources));
        let signature = AstrometryCatalogFileSignature {
            name: "gaia_photometry".into(),
            path: "/catalogs/stars-gaia-photometry.bin".into(),
            format: "SEIZAPH1".into(),
            size_bytes: 1,
            modified_unix_seconds: 1,
            modified_subsec_nanos: 0,
            sha256: None,
            companions: None,
        };
        let mut solution = tests::solution();
        solution.image_width = 1200;
        solution.image_height = 1000;
        let source = StackCalibrationSource {
            solve_error: None,
            mosaic_retry_fingerprint: None,
            reference_image_id: Some(psf_stacking::ids::ImageId(7)),
            orientation: Some(orientation(1200, 1000)),
            solution: Some(solution),
            catalog: Some(signature),
            camera: None,
            spectra: NO_SPECTRA.clone(),
        };
        let open = || Ok(opened(std::sync::Arc::clone(&catalog)));
        let (calibrated, outcome) = calibrate_stack(
            &source.plan(StackColorCalibration::default()),
            &stack,
            None,
            &open,
        );
        let StackColorCalibrationOutcome::Calibrated(report) = &outcome else {
            panic!("{outcome:?}");
        };
        assert!((report.gains[0] - 1.0 / 0.6).abs() < 0.03, "{report:?}");
        assert!((report.gains[2] - 1.0 / 1.4).abs() < 0.03, "{report:?}");
        let calibrated = calibrated.unwrap();
        assert_ne!(calibrated, stack);

        // A clipped map gives its fully clipped pixel the color of the
        // unclipped pixels around it, at its own brightest channel's level,
        // and leaves every other pixel as calibrated.
        let brightest = (0..stack.width * stack.height)
            .max_by(|&a, &b| stack.data[3 * a].total_cmp(&stack.data[3 * b]))
            .unwrap();
        let mut map = vec![0.0_f32; stack.width * stack.height];
        map[brightest] = 1.0;
        let map = LinearImage::new(stack.width, stack.height, 1, map).unwrap();
        let (neutral, _) = calibrate_stack(
            &source.plan(StackColorCalibration::default()),
            &stack,
            Some(&map),
            &open,
        );
        let neutral = neutral.unwrap();
        let pixel = |image: &LinearImage, at: usize| -> [f32; 3] {
            image.data[3 * at..3 * at + 3].try_into().unwrap()
        };
        let before = pixel(&calibrated, brightest);
        let top = before.iter().copied().fold(f32::MIN, f32::max);
        assert_ne!(before, [top; 3], "the test pixel must start tinted");
        let recolored = pixel(&neutral, brightest);
        let recolored_top = recolored.iter().copied().fold(f32::MIN, f32::max);
        assert!(
            (recolored_top - top).abs() <= 1.0e-5 * top.abs(),
            "{recolored:?} against {top}"
        );
        assert_ne!(recolored, before, "the pixel takes another color");
        assert!(recolored.iter().all(|value| *value <= top * (1.0 + 1.0e-5)));
        for at in (0..stack.width * stack.height).filter(|&at| at != brightest) {
            assert_eq!(pixel(&neutral, at), pixel(&calibrated, at), "pixel {at}");
        }
        let mut unlinked = outcome;
        mark_stretched_separately(&mut unlinked);
        let StackColorCalibrationOutcome::Calibrated(report) = unlinked else {
            unreachable!()
        };
        assert!(report.stretched_separately);

        // No solve: nothing to calibrate, and the stack is left to its
        // uncalibrated stretch.
        let unsolved = StackCalibrationSource {
            solution: None,
            ..source
        };
        let unopened =
            || -> Result<OpenedGaia, String> { panic!("an unsolved stack opens no catalog") };
        let (calibrated, outcome) = calibrate_stack(
            &unsolved.plan(StackColorCalibration::default()),
            &stack,
            None,
            &unopened,
        );
        assert!(calibrated.is_none());
        assert_eq!(
            outcome,
            StackColorCalibrationOutcome::skipped(
                StackColorCalibrationSkipReason::NoPlateSolve,
                "The reference frame has no plate solve"
            )
        );
    }

    /// The year the reference frame was taken reaches every calibration
    /// through the star placement. The basis, which is part of the cache
    /// key, records it only once a Gaia DR4 file is installed: the DR3
    /// catalog has no proper motions.
    #[test]
    fn the_reference_frame_s_date_is_part_of_the_basis_only_with_gaia_dr4_installed() {
        let source = |capture_time: Option<&str>, dr4: bool| StackCalibrationSource {
            solve_error: None,
            mosaic_retry_fingerprint: None,
            reference_image_id: Some(psf_stacking::ids::ImageId(7)),
            orientation: Some(orientation(1000, 800)),
            solution: Some(AstrometrySolutionResponse {
                capture_time: capture_time.map(str::to_string),
                ..tests::solution()
            }),
            catalog: Some(AstrometryCatalogFileSignature {
                name: "gaia_photometry".into(),
                path: "/catalogs/stars-gaia-photometry.bin".into(),
                format: "SEIZAPH1".into(),
                size_bytes: 10,
                modified_unix_seconds: 1,
                modified_subsec_nanos: 0,
                sha256: None,
                companions: dr4.then(|| "a sky cell".to_string()),
            }),
            camera: None,
            spectra: NO_SPECTRA.clone(),
        };
        let taken = Some("2026-01-01T00:00:00");
        let year = |epoch: Option<f64>| epoch.map(|epoch| (epoch * 100.0).round() / 100.0);

        let undated = source(None, true);
        let dr3_only = source(taken, false);
        let dated = source(taken, true);
        for (source, placed, recorded) in [
            (&undated, None, None),
            (&dr3_only, Some(2026.0), None),
            (&dated, Some(2026.0), Some(2026.0)),
        ] {
            let plan = source.plan(StackColorCalibration::default());
            let placement = plan.placement.as_ref().unwrap();
            assert_eq!(year(placement.observation_epoch), placed);
            assert_eq!(year(plan.basis.observation_epoch), recorded);
            assert_eq!(
                plan.basis.observation_epoch,
                source.basis().observation_epoch
            );
            assert_eq!(
                calibration_outdated(Some(&source.basis()), None, source),
                None
            );
        }
        // A basis from before DR4 catalogs reads and writes as it did.
        let json = serde_json::to_value(dr3_only.basis()).unwrap();
        assert!(json.get("observation_epoch").is_none(), "{json}");
        // The same solve and catalogs, and a date the solve did not record
        // before: the calibration read the stars at another year.
        assert_eq!(
            calibration_outdated(Some(&undated.basis()), None, &dated),
            Some("Out of date — the reference frame's plate solve changed")
        );
    }

    #[test]
    fn a_new_solve_or_catalog_puts_a_color_stack_out_of_date() {
        let signature = |size_bytes| AstrometryCatalogFileSignature {
            name: "gaia_photometry".into(),
            path: "/catalogs/stars-gaia-photometry.bin".into(),
            format: "SEIZAPH1".into(),
            size_bytes,
            modified_unix_seconds: 1,
            modified_subsec_nanos: 0,
            sha256: None,
            companions: None,
        };
        let source = |solved: bool, catalog: Option<u64>| StackCalibrationSource {
            solve_error: None,
            mosaic_retry_fingerprint: None,
            reference_image_id: Some(psf_stacking::ids::ImageId(7)),
            orientation: Some(orientation(1000, 800)),
            solution: solved.then(tests::solution),
            catalog: catalog.map(signature),
            camera: None,
            spectra: NO_SPECTRA.clone(),
        };
        let ready = source(true, Some(10));
        let recorded = ready.basis();

        // Unchanged: not out of date.
        assert_eq!(calibration_outdated(Some(&recorded), None, &ready), None);
        // A catalog installed, replaced or removed since.
        let before = source(true, None).basis();
        assert_eq!(
            calibration_outdated(Some(&before), None, &ready),
            Some("Out of date — Gaia colors were installed")
        );
        assert_eq!(
            calibration_outdated(Some(&recorded), None, &source(true, Some(11))),
            Some("Out of date — Gaia colors changed")
        );
        assert_eq!(
            calibration_outdated(Some(&recorded), None, &source(true, None)),
            Some("Out of date — Gaia colors were removed")
        );
        // Calibrated by another release of Seiza's color composition, or
        // recorded before PSF Guard noted which.
        for version in ["0.0.0", ""] {
            let older = StackColorCalibrationBasis {
                compose_version: version.into(),
                sensor: None,
                ..recorded.clone()
            };
            assert_eq!(
                calibration_outdated(Some(&older), None, &ready),
                Some("Out of date — Seiza's color calibration changed")
            );
            // A change the person can act on is named first.
            assert_eq!(
                calibration_outdated(Some(&older), None, &source(true, None)),
                Some("Out of date — Gaia colors were removed")
            );
        }
        // A solve made since, or a different one.
        let unsolved = source(false, Some(10)).basis();
        assert_eq!(
            calibration_outdated(Some(&unsolved), None, &ready),
            Some("Out of date — the reference frame is now plate solved")
        );
        let mut resolved = ready.clone();
        resolved.solution.as_mut().unwrap().wcs.crval[0] += 0.01;
        assert_eq!(
            calibration_outdated(Some(&recorded), None, &resolved),
            Some("Out of date — the reference frame's plate solve changed")
        );

        // A color sensor's calibration read the Gaia spectra catalog: one
        // installed, replaced or removed since puts it out of date. One
        // without curves read no spectra.
        let folder = tempfile::tempdir().unwrap();
        let with_spectra = StackCalibrationSource {
            spectra: psf_studio_core::calibration::GaiaSource::At(folder.path().into()),
            ..ready.clone()
        };
        let through_sensor = StackColorCalibrationBasis {
            sensor: Some(psf_studio_core::calibration::CalibrationSensor::SonyImx571Color),
            gaia_spectra: None,
            space: Some(PREVIEW_SPACE),
            ..recorded.clone()
        };
        // One from before colors were converted to sRGB.
        assert_eq!(
            calibration_outdated(
                Some(&StackColorCalibrationBasis {
                    space: None,
                    ..through_sensor.clone()
                }),
                None,
                &with_spectra
            ),
            Some("Out of date — colors are now converted from the camera's to sRGB")
        );
        assert_eq!(
            calibration_outdated(Some(&through_sensor), None, &with_spectra),
            None
        );
        let file = folder
            .path()
            .join(psf_studio_core::gaia_spectra::GAIA_SPECTRA_FILE);
        std::fs::write(&file, b"spectra").unwrap();
        assert_eq!(
            calibration_outdated(Some(&through_sensor), None, &with_spectra),
            Some("Out of date — Gaia spectra were installed")
        );
        let installed = StackColorCalibrationBasis {
            gaia_spectra: psf_studio_core::gaia_spectra::catalog_identity(&with_spectra.spectra),
            ..through_sensor.clone()
        };
        assert_eq!(
            calibration_outdated(Some(&installed), None, &with_spectra),
            None
        );
        let without_curves = StackColorCalibrationBasis {
            sensor: None,
            ..recorded.clone()
        };
        assert_eq!(
            calibration_outdated(Some(&without_curves), None, &with_spectra),
            None
        );
        std::fs::write(&file, b"other spectra").unwrap();
        assert_eq!(
            calibration_outdated(Some(&installed), None, &with_spectra),
            Some("Out of date — Gaia spectra changed")
        );
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            calibration_outdated(Some(&installed), None, &with_spectra),
            Some("Out of date — Gaia spectra were removed")
        );

        // Recorded before the basis was kept: judged by its skip.
        let skipped = |reason| StackColorCalibrationOutcome::skipped(reason, "detail");
        assert_eq!(
            calibration_outdated(
                None,
                Some(&skipped(StackColorCalibrationSkipReason::NoGaiaCatalog)),
                &ready
            ),
            Some("Out of date — Gaia colors were installed")
        );
        assert_eq!(
            calibration_outdated(
                None,
                Some(&skipped(StackColorCalibrationSkipReason::NoPlateSolve)),
                &ready
            ),
            Some("Out of date — the reference frame is now plate solved")
        );
        assert_eq!(
            calibration_outdated(
                None,
                Some(&skipped(StackColorCalibrationSkipReason::TooFewStars)),
                &ready
            ),
            None
        );
        assert_eq!(calibration_outdated(None, None, &ready), None);
    }

    #[test]
    fn seiza_skips_map_onto_the_reasons_the_card_gives() {
        use seiza_compose::{ColorCalibrationSkip, ColorCalibrationSkipReason as Seiza};
        for (reason, expected) in [
            (
                Seiza::NoSolution,
                StackColorCalibrationSkipReason::NoPlateSolve,
            ),
            (
                Seiza::NoCatalog,
                StackColorCalibrationSkipReason::NoGaiaCatalog,
            ),
            (Seiza::NoStars, StackColorCalibrationSkipReason::TooFewStars),
            (
                Seiza::TooFewStars,
                StackColorCalibrationSkipReason::TooFewStars,
            ),
            (Seiza::NotRgb, StackColorCalibrationSkipReason::Failed),
            (
                Seiza::InvalidOptions,
                StackColorCalibrationSkipReason::Failed,
            ),
            (Seiza::FitFailed, StackColorCalibrationSkipReason::Failed),
        ] {
            let outcome: StackColorCalibrationOutcome =
                seiza_compose::ColorCalibrationOutcome::Skipped(ColorCalibrationSkip {
                    reason,
                    detail: "detail".into(),
                })
                .into();
            assert_eq!(
                outcome,
                StackColorCalibrationOutcome::skipped(expected, "detail")
            );
        }
    }

    #[test]
    fn a_missing_solve_layout_or_catalog_plans_a_skip() {
        let catalog = AstrometryCatalogFileSignature {
            name: "gaia_photometry".into(),
            path: "/catalogs/stars-gaia-photometry.bin".into(),
            format: "SEIZAPH1".into(),
            size_bytes: 1,
            modified_unix_seconds: 1,
            modified_subsec_nanos: 0,
            sha256: None,
            companions: None,
        };
        let layout = orientation(1000, 800);
        let settings = StackColorCalibration::default();

        let no_solve = plan(
            settings,
            Some(psf_stacking::ids::ImageId(7)),
            Some(&layout),
            None,
            Some(catalog.clone()),
            &NO_SPECTRA,
        );
        assert_eq!(
            no_solve.placement.unwrap_err().reason,
            StackColorCalibrationSkipReason::NoPlateSolve
        );
        assert_eq!(no_solve.basis.solution_fingerprint, None);

        let solution = solution();
        let no_catalog = plan(
            settings,
            Some(psf_stacking::ids::ImageId(7)),
            Some(&layout),
            Some(&solution),
            None,
            &NO_SPECTRA,
        );
        assert_eq!(
            no_catalog.placement.unwrap_err().reason,
            StackColorCalibrationSkipReason::NoGaiaCatalog
        );

        let no_layout = plan(
            settings,
            Some(psf_stacking::ids::ImageId(7)),
            None,
            Some(&solution),
            Some(catalog.clone()),
            &NO_SPECTRA,
        );
        assert_eq!(
            no_layout.placement.unwrap_err().reason,
            StackColorCalibrationSkipReason::Failed
        );

        let ready = plan(
            settings,
            Some(psf_stacking::ids::ImageId(7)),
            Some(&layout),
            Some(&solution),
            Some(catalog),
            &NO_SPECTRA,
        );
        assert!(ready.placement.is_ok());
        assert!(ready.basis.solution_fingerprint.is_some());
        assert_ne!(ready.basis, no_catalog.basis);
    }

    #[test]
    fn white_references_outside_the_star_range_are_refused() {
        assert!(StackColorCalibration::default().validate().is_ok());
        for value in [f32::NAN, -1.0, 5.0] {
            let settings = StackColorCalibration {
                white_reference: StackColorWhiteReference::BpRp(value),
                ..StackColorCalibration::default()
            };
            assert!(settings.validate().is_err());
        }
        let parsed: StackColorCalibration =
            serde_json::from_str(r#"{"white_reference":{"bp_rp":0.65}}"#).unwrap();
        assert!(parsed.enabled && parsed.neutralize_background);
        assert_eq!(parsed.white_reference, StackColorWhiteReference::BpRp(0.65));
    }

    pub(crate) fn solution() -> AstrometrySolutionResponse {
        let wcs = wcs();
        AstrometrySolutionResponse {
            center_ra_deg: 56.75,
            center_dec_deg: 24.1,
            pixel_scale_arcsec_per_pixel: 1.0,
            matched_stars: 100,
            rms_arcsec: 0.5,
            image_width: 1000,
            image_height: 800,
            wcs: psf_guard_quality::astrometry::WcsResponse {
                crval: [wcs.crval.0, wcs.crval.1],
                crpix: [wcs.crpix.0, wcs.crpix.1],
                cd: wcs.cd,
                ctype: ["RA---TAN".into(), "DEC--TAN".into()],
                cunit: ["deg".into(), "deg".into()],
                radesys: "ICRS".into(),
                equinox: 2000.0,
            },
            footprint: Vec::new(),
            objects: Vec::new(),
            catalog_version: None,
            capture_time: None,
        }
    }
}

/// A plate solve as a composition's spec writes it down: Seiza's `Wcs`
/// field for field.
mod wcs_form {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct SipForm {
        order: u8,
        a: Vec<f64>,
        b: Vec<f64>,
        ap: Vec<f64>,
        bp: Vec<f64>,
    }

    #[derive(Serialize, Deserialize)]
    struct WcsForm {
        crval: (f64, f64),
        crpix: (f64, f64),
        cd: [[f64; 2]; 2],
        sip: Option<SipForm>,
    }

    pub(super) fn serialize<S: Serializer>(
        wcs: &seiza::Wcs,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        WcsForm {
            crval: wcs.crval,
            crpix: wcs.crpix,
            cd: wcs.cd,
            sip: wcs.sip.as_ref().map(|sip| SipForm {
                order: sip.order,
                a: sip.a.clone(),
                b: sip.b.clone(),
                ap: sip.ap.clone(),
                bp: sip.bp.clone(),
            }),
        }
        .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<seiza::Wcs, D::Error> {
        let form = WcsForm::deserialize(deserializer)?;
        Ok(seiza::Wcs {
            crval: form.crval,
            crpix: form.crpix,
            cd: form.cd,
            sip: form.sip.map(|sip| seiza::Sip {
                order: sip.order,
                a: sip.a,
                b: sip.b,
                ap: sip.ap,
                bp: sip.bp,
            }),
        })
    }
}
