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
    use psf_studio_core::calibration::{calibrate_colors, FirstStack};
    if !super::open::wants_calibration(picture) {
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

/// Plate solves the first stack file of a picture, made from files or
/// from a server's stacks, when
/// its document asks for color calibration and the sources folder keeps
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
        read_solve, solve_stack_file, write_solve, write_solve_failure, FirstStack, KeptSolve,
        PointingHint,
    };
    // The solve places Gaia's stars for color calibration and for a star
    // layer's Catalog color, and a background extraction's reference image
    // on the picture.
    let catalog_color = picture
        .layers()
        .iter()
        .any(|layer| layer.star_catalog_color > 0.0);
    if !super::open::wants_calibration(picture) && !has_reference(picture) && !catalog_color {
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
        // A solve that records no camera gets the stack's, so an automatic
        // sensor is found without another solve.
        if kept.camera.is_none()
            && let Some(camera) = psf_studio_core::image_io::camera_of(file)
        {
            // The server's solve records more than Studio reads.
            let mut whole = read_solve::<serde_json::Value>(folder, &first.identity)
                .ok_or("the kept plate solve could not be read")?;
            whole["camera"] = camera.into();
            write_solve(folder, &first.identity, &whole).map_err(|error| format!("{error:#}"))?;
        }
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
}
