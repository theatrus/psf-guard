//! Finished stacks for tests: the record of a finished card, and a
//! project's index of them.

use super::*;
use crate::test_host::TestCatalog;
use psf_stacking::ids::ImageId;

/// How a test stack was laid out: as its reference frame was.
pub fn sky_orientation() -> StackSkyOrientation {
    StackSkyOrientation::source_frame(100, 80, orientation_source::SKY_ANCHOR)
}

/// The finished card of a target's filter, with two frames.
pub fn ready_group(target_id: i32, filter_name: &str, image_id: i32) -> StackGroupStatus {
    let image_id = ImageId(image_id);
    StackGroupStatus {
        comet: None,
        fusion: None,
        index: 0,
        target_id: StackTarget(target_id),
        target_name: format!("Target {target_id}"),
        filter_name: filter_name.into(),
        exposure_group: None,
        state: StackGroupState::Ready,
        phase: "ready".into(),
        total_candidates: 2,
        eligible_frames: 2,
        quality_excluded: 0,
        missing_files: 0,
        calibration_excluded: 0,
        processed_frames: 2,
        accepted_frames: 2,
        rejected_frames: 0,
        reused_frames: 0,
        resume_note: None,
        output_channels: 1,
        sky_orientation: Some(sky_orientation()),
        reference_image_id: Some(image_id),
        color_calibration: None,
        color_calibration_basis: None,
        color_calibration_outdated: None,
        preview_stretch_version: None,
        preview_revision: None,
        live_preview: None,
        preview_render_failed: None,
        total_exposure_seconds: 120.0,
        preview_url: None,
        fits_url: None,
        snr: None,
        snr_url: None,
        final_pass: None,
        calibration_progress: None,
        error: None,
        calibration: psf_stacking::calibration::AppliedCalibration::default(),
        input_images: vec![StackInputImage {
            image_id,
            grading_status: 1,
        }],
        frames: Vec::new(),
    }
}

/// The index entry of a finished card that `job` built.
pub fn finished_entry(job: &str, group: StackGroupStatus) -> LatestStackPreviewGroup {
    LatestStackPreviewGroup {
        default_setup: None,
        job_id: job.into(),
        artifact_revision: format!("{job}-revision"),
        accepted_only: false,
        created_unix_seconds: 100,
        cache_version: STACK_PREVIEW_CACHE_VERSION,
        order: snr::StackFrameOrder::Capture,
        scoring: StackScoringSettings::default(),
        method: Default::default(),
        wbpp: None,
        osc: None,
        group,
    }
}

/// Makes `groups` the finished stacks of a project.
pub fn keep_finished(
    catalog: &TestCatalog,
    project_id: ProjectId,
    groups: Vec<LatestStackPreviewGroup>,
) {
    let path = latest_path(&catalog.stack_root, project_id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let latest = LatestStackPreviews {
        schema_version: 2,
        database_id: catalog.id.clone(),
        project_id,
        updated_unix_seconds: 100,
        groups,
    };
    std::fs::write(path, serde_json::to_vec(&latest).unwrap()).unwrap();
}

/// Where the stack of a card is kept, its folder made.
pub fn stack_file(catalog: &TestCatalog, job: &str, group: usize) -> PathBuf {
    let path = fits_path(&catalog.stack_root, job, group);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}
