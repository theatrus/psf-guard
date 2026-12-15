//! Color calibration while a picture's store is prepared.
//!
//! Every preparation in this program (stack files, a server's target, Run
//! tools) calibrates through [`calibrate`], so there is one place that
//! decides what a document's Color calibration step does here.

use crate::studio_model::Document;
use psf_studio_core::channels::RegisteredChannels;
use psf_studio_core::prepare::Calibration;
use std::path::Path;

/// Calibrates the registered red, green and blue of `picture`, whose
/// sources folder is `folder`, and says what was done.
///
/// A document that does not ask for calibration gets none. One that does
/// is calibrated against Gaia's photometry from the plate solve the
/// sources folder keeps for the first stack: the server's solve of its
/// reference frame, or Studio's own solve of a stack file. The catalog is
/// read from Seiza's standard places, where PSF Guard and Studio's
/// Settings install it, or from the folder of a PSF Guard server on this
/// computer. A picture that cannot be calibrated keeps its colors as
/// stacked, and the record beside the store says why.
pub(super) fn calibrate(
    picture: &Document,
    channels: &mut RegisteredChannels,
    folder: &Path,
) -> Calibration {
    use psf_studio_core::calibration::{calibrate_colors, wants_calibration, FirstStack};
    if !wants_calibration(picture) {
        return Calibration::NotAsked;
    }
    match FirstStack::read(folder) {
        Ok(first) => calibrate_colors(
            channels,
            &first,
            folder,
            picture,
            &super::settings::photometry_source(),
            &super::settings::spectra_source(),
            psf_studio_scene::canvas::DOCUMENT_COLORS,
        ),
        Err(why) => Calibration::Skipped { why },
    }
}

/// Whether a Background extraction step of `picture` that is on has a
/// reference image, which the plate solve of the first stack places on
/// the picture.
fn has_reference(picture: &Document) -> bool {
    use crate::studio_model::{flow_operations, StageKind, StepKind};
    picture
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.enabled && step.kind.name() == flow_operations::BACKGROUND)
        .any(|step| match &step.kind {
            StepKind::Operation { settings, .. } => {
                psf_studio_core::background_method::reference(settings).is_some()
            }
            StepKind::Heal { .. } => false,
        })
}

/// Whether a Star removal step of `picture` that is on uses the Seiza star
/// removal model, which lists the stars to take out from the star catalog
/// over the plate solve of the first stack.
pub(super) fn removes_stars_from_catalog(picture: &Document) -> bool {
    use crate::studio_model::{is_tool_step, tool_of, StageKind};
    picture
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| step.enabled && is_tool_step(step))
        .filter_map(|step| tool_of(step)?["provider"].as_str())
        .any(|provider| provider == psf_studio_core::tools::steps::STARLESS_MODEL)
}

/// Why the Seiza star removal model cannot run on `picture`, when one of
/// its Star removal steps uses the model and the sources folder keeps no
/// plate solve of the first stack: the model's reason, with why the stack
/// was not solved when the folder records that.
pub(super) fn star_removal_lacks_solve(picture: &Document, folder: &Path) -> Option<String> {
    use psf_studio_core::calibration::{grid_solution, read_solve_failure, FirstStack};
    if !removes_stars_from_catalog(picture) {
        return None;
    }
    let first = match FirstStack::read(folder) {
        Ok(first) => first,
        Err(why) => {
            return Some(format!(
                "{}. The first stack could not be read: {why}",
                psf_studio_core::noise_model::NO_PLATE_SOLUTION
            ))
        }
    };
    if grid_solution(folder, &first).is_some() {
        return None;
    }
    Some(match read_solve_failure(folder, &first.identity) {
        Some(why) => format!(
            "{}. The first stack was not plate solved: {why}",
            psf_studio_core::noise_model::NO_PLATE_SOLUTION
        ),
        None => psf_studio_core::noise_model::NO_PLATE_SOLUTION.to_string(),
    })
}

/// Plate solves the first stack file of a picture, made from files or
/// from a server's stacks, when its document asks for color calibration,
/// a background reference image, catalog star color or the Seiza star
/// removal model, and the sources folder keeps
/// no solve of this build of the file. The solve is kept in the folder
/// for [`calibrate`]. A file that cannot be solved leaves the colors
/// uncalibrated; the reason is returned for the run's line. `solving` is
/// called before a solve starts, so the run's line says so only when the
/// stack is solved, not when a kept solve is read.
pub(super) fn solve_first_file(
    picture: &Document,
    file: &Path,
    folder: &Path,
    solving: &dyn Fn(),
) -> Result<Option<String>, String> {
    use psf_studio_core::calibration::{
        keep_stack_camera, read_solve, solve_stack_file, wants_calibration, write_solve,
        write_solve_failure, FirstStack, KeptSolve, PointingHint,
    };
    // The solve places Gaia's stars for color calibration and for a star
    // layer's Catalog color, a background extraction's reference image on
    // the picture, and the star catalog's stars for the Seiza star removal
    // model.
    let catalog_color = picture
        .layers()
        .iter()
        .any(|layer| layer.star_catalog_color > 0.0);
    if !wants_calibration(picture)
        && !has_reference(picture)
        && !catalog_color
        && !removes_stars_from_catalog(picture)
    {
        return Ok(None);
    }
    let first = FirstStack::read(folder)?;
    // A mosaic's stack is its canvas, which only a solve of the stack
    // itself places on the sky: a kept solve of anything else is replaced.
    let mosaic = first
        .layout
        .as_ref()
        .is_some_and(|layout| psf_studio_core::calibration::is_mosaic_source(&layout.source));
    if let Some(kept) = read_solve::<KeptSolve>(folder, &first.identity)
        && (kept.of_stack || !mosaic)
    {
        keep_stack_camera(folder, &first.identity, file).map_err(|error| format!("{error:#}"))?;
        return Ok(None);
    }
    let catalogs = super::settings::solve_folder();
    solving();
    let solved = solve_stack_file(file, PointingHint::default(), catalogs.as_deref()).inspect_err(
        |why| {
            // Kept so the picture's problems say why its colors are not
            // calibrated, after the run's line has moved on.
            let _ = write_solve_failure(folder, &first.identity, why);
        },
    )?;
    let said = format!(
        "Plate solved the first stack: {} stars, {:.2} arcsec RMS",
        solved.matched_stars, solved.rms_arcsec
    );
    write_solve(folder, &first.identity, &solved).map_err(|error| format!("{error:#}"))?;
    Ok(Some(said))
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::calibration::{read_solve, write_solve, KeptSolve};
    use psf_studio_core::color::StackColorRole::{Blue, Green, Red};

    /// A server's solve from before it recorded the camera gets the one the
    /// stack's header names, and keeps everything else the server wrote.
    #[test]
    fn a_kept_server_solve_gets_the_stack_s_camera() {
        use seiza_fits::{write_f32_image, F32ImageData, HeaderValue, WriteHeaderCard};
        let folder = tempfile::tempdir().unwrap();
        let stack = folder.path().join("stack.fits");
        let camera = HeaderValue::String("ZWO ASI2600MM Pro".into());
        write_f32_image(
            &stack,
            2,
            1,
            F32ImageData::Mono(&[0.0, 1.0]),
            &[WriteHeaderCard::new("INSTRUME", camera)],
        )
        .unwrap();
        std::fs::write(
            folder.path().join(psf_studio_core::prepare::SOURCES_FILE),
            r#"[{"job_id":"job","group_index":0,"artifact_revision":"1"}]"#,
        )
        .unwrap();
        let identity = psf_studio_core::calibration::FirstStack::read(folder.path())
            .unwrap()
            .identity;
        let solve = serde_json::json!({
            "wcs": {
                "crval": [10.0, 20.0], "crpix": [1.0, 1.0],
                "cd": [[-0.0003, 0.0], [0.0, 0.0003]],
                "ctype": ["RA---TAN", "DEC--TAN"], "cunit": ["deg", "deg"],
                "radesys": "ICRS", "equinox": 2000.0
            },
            "objects": ["M 42"]
        });
        write_solve(folder.path(), &identity, &solve).unwrap();
        let picture = psf_studio_core::prepare::new_document("M 42", &[Red, Green, Blue]).unwrap();
        let solved = solve_first_file(&picture, &stack, folder.path(), &|| {
            panic!("the kept solve is read")
        });
        assert_eq!(solved, Ok(None));
        let kept = read_solve::<KeptSolve>(folder.path(), &identity).unwrap();
        assert_eq!(kept.camera.as_deref(), Some("ZWO ASI2600MM Pro"));
        let whole = read_solve::<serde_json::Value>(folder.path(), &identity).unwrap();
        assert_eq!(whole["objects"], solve["objects"]);
    }

    /// The Seiza star removal model lists a picture's stars from the star
    /// catalog over the plate solve of the first stack. A picture that
    /// uses the model and has no solve is told so, with why the stack was
    /// not solved when the folder records it.
    #[test]
    fn the_seiza_star_removal_model_needs_the_first_stack_s_solve() {
        use crate::studio_model::{tool_step, StepTarget};
        use psf_studio_core::calibration::write_solve_failure;
        use psf_studio_core::noise_model::NO_PLATE_SOLUTION;
        let folder = tempfile::tempdir().unwrap();
        let sources = serde_json::json!([{
            "job_id": "job",
            "group_index": 0,
            "artifact_revision": "1",
            "sky_orientation": {
                "convention": "source_frame",
                "version": 1,
                "source": "file",
                "output_width": 200,
                "output_height": 100,
                "source_to_output": {
                    "matrix": [[1.0, 0.0], [0.0, 1.0]],
                    "translation_x": 0.0,
                    "translation_y": 0.0,
                },
            },
        }]);
        std::fs::write(
            folder.path().join(psf_studio_core::prepare::SOURCES_FILE),
            sources.to_string(),
        )
        .unwrap();
        let identity = psf_studio_core::calibration::FirstStack::read(folder.path())
            .unwrap()
            .identity;
        let mut picture =
            psf_studio_core::prepare::new_document("Quarry Field", &[Red, Green, Blue]).unwrap();
        assert!(!removes_stars_from_catalog(&picture));
        assert_eq!(star_removal_lacks_solve(&picture, folder.path()), None);

        // Another star removal tool reads no catalog.
        let step = tool_step(serde_json::json!({ "provider": "sxt" }));
        let id = step.id;
        picture
            .add_step(
                &StepTarget::Input("red".to_string()),
                step,
                &Default::default(),
            )
            .unwrap();
        assert!(!removes_stars_from_catalog(&picture));
        picture.set_step_settings(id, serde_json::json!({ "provider": "starless-model" }));
        assert!(removes_stars_from_catalog(&picture));

        assert_eq!(
            star_removal_lacks_solve(&picture, folder.path()).as_deref(),
            Some(NO_PLATE_SOLUTION)
        );
        write_solve_failure(folder.path(), &identity, "no stars matched").unwrap();
        let why = star_removal_lacks_solve(&picture, folder.path()).unwrap();
        assert!(why.starts_with(NO_PLATE_SOLUTION), "{why}");
        assert!(
            why.ends_with("The first stack was not plate solved: no stars matched"),
            "{why}"
        );

        let solve = serde_json::json!({
            "wcs": {
                "crval": [10.0, 20.0], "crpix": [100.0, 50.0],
                "cd": [[-0.0003, 0.0], [0.0, 0.0003]],
                "ctype": ["RA---TAN", "DEC--TAN"], "cunit": ["deg", "deg"],
                "radesys": "ICRS", "equinox": 2000.0
            },
        });
        write_solve(folder.path(), &identity, &solve).unwrap();
        assert_eq!(star_removal_lacks_solve(&picture, folder.path()), None);
    }
}
