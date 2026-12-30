//! Finished stacks that no build of this catalog made: the masters of an
//! outside stacking run, and the stacks fused from several catalogs.
//!
//! Such a stack has the files of a built one, in the same folders, and an
//! entry in an index of its project. The pages, the color previews and PSF
//! Studio then read it as they read a built stack.

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use crate::{
    LatestStackPreviewGroup, LatestStackPreviews, StackGroupState, StackGroupStatus, StackJobState,
    StackPreviewJob, StackSkyOrientation, SEIZA_STACKING_OUTPUT_VERSION,
    STACK_PREVIEW_CACHE_VERSION,
};
use psf_stacking::calibration::AppliedCalibration;
use psf_stacking::ids::{DatabaseId, ProjectId, StackTarget};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where one database's stacks are kept: what putting a finished stack in
/// needs, so the CLI import can do it without a running server.
#[derive(Debug, Clone, Copy)]
pub struct StackStore<'a> {
    /// The database's stack folder (`Catalog::stack_root`).
    pub stack_root: &'a Path,
    /// The database's id, which stack URLs and indexes carry.
    pub database_id: &'a DatabaseId,
}

/// A finished stack, as its index and its card describe it.
#[derive(Debug, Clone, Default)]
pub struct OutsideStack {
    /// The name of its folder: 64 hexadecimal digits, as a build's id is.
    pub job_id: String,
    pub artifact_revision: String,
    pub target: StackTarget,
    pub target_name: String,
    pub filter: String,
    /// The channels of its FITS file.
    pub channels: usize,
    pub created_unix_seconds: i64,
    pub accepted_frames: usize,
    pub exposure_seconds: f64,
    pub sky_orientation: Option<StackSkyOrientation>,
}

/// The files of a finished stack.
#[derive(Debug, Clone)]
pub struct OutsideFiles {
    pub folder: PathBuf,
    pub fits: PathBuf,
    /// The previews, the size of a screen and of the stack.
    pub screen: PathBuf,
    pub original: PathBuf,
}

impl OutsideFiles {
    pub fn of(stack_root: &Path, job_id: &str) -> Self {
        Self {
            folder: crate::stack_dir(stack_root, job_id),
            fits: crate::fits_path(stack_root, job_id, 0),
            screen: crate::preview_path(stack_root, job_id, 0),
            original: crate::original_preview_path(stack_root, job_id, 0),
        }
    }

    /// The width, height and channels of the stack, from its header. `None`
    /// when the file is away.
    pub fn size(&self) -> Option<(usize, usize, usize)> {
        fits_size(&self.fits)
    }

    /// Removes every file of the stack.
    pub fn remove(&self) {
        if let Err(error) = std::fs::remove_dir_all(&self.folder)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("Could not remove {}: {error}", self.folder.display());
        }
    }
}

/// The width, height and channels of the stack file at `path`, from its
/// header. `None` when it cannot be read.
pub(crate) fn fits_size(path: &Path) -> Option<(usize, usize, usize)> {
    let cards = seiza_image_io::read_header(path).ok()?.cards;
    let axis = |key: &str| {
        cards
            .iter()
            .find(|(card, _)| card == key)
            .and_then(|(_, value)| value.as_i64())
            .and_then(|size| usize::try_from(size).ok())
            .filter(|size| *size > 0)
    };
    Some((
        axis("NAXIS1")?,
        axis("NAXIS2")?,
        axis("NAXIS3").unwrap_or(1),
    ))
}

impl OutsideStack {
    /// Writes the stack's record beside its files, and returns its entry
    /// for the project's index.
    pub(crate) fn keep(
        &self,
        store: StackStore<'_>,
        project_id: ProjectId,
    ) -> Result<LatestStackPreviewGroup, String> {
        let job = self.job(store, project_id);
        crate::stretch::write_json_atomic(
            &crate::manifest_path(store.stack_root, &self.job_id),
            &job,
        )?;
        let [group] = <[StackGroupStatus; 1]>::try_from(job.groups).expect("one stack");
        Ok(LatestStackPreviewGroup {
            default_setup: None,
            job_id: job.job_id,
            artifact_revision: job.artifact_revision,
            accepted_only: job.accepted_only,
            created_unix_seconds: job.created_unix_seconds,
            cache_version: job.cache_version,
            order: job.order,
            scoring: job.scoring,
            method: job.method,
            wbpp: None,
            osc: None,
            group,
        })
    }

    fn job(&self, store: StackStore<'_>, project_id: ProjectId) -> StackPreviewJob {
        let url = |file: &str| {
            Some(format!(
                "/api/db/{}/stack-previews/{}/0/{file}?v={}",
                store.database_id, self.job_id, self.artifact_revision
            ))
        };
        let group = StackGroupStatus {
            index: 0,
            target_id: self.target,
            target_name: self.target_name.clone(),
            filter_name: self.filter.clone(),
            exposure_group: None,
            state: StackGroupState::Ready,
            phase: "ready".into(),
            total_candidates: self.accepted_frames,
            eligible_frames: self.accepted_frames,
            quality_excluded: 0,
            missing_files: 0,
            calibration_excluded: 0,
            processed_frames: self.accepted_frames,
            accepted_frames: self.accepted_frames,
            rejected_frames: 0,
            reused_frames: 0,
            resume_note: None,
            output_channels: self.channels,
            sky_orientation: self.sky_orientation.clone(),
            reference_image_id: None,
            color_calibration: None,
            color_calibration_basis: None,
            color_calibration_outdated: None,
            preview_stretch_version: None,
            preview_revision: None,
            live_preview: None,
            preview_render_failed: None,
            total_exposure_seconds: self.exposure_seconds,
            preview_url: url("preview"),
            fits_url: url("fits"),
            snr: None,
            snr_url: None,
            final_pass: None,
            calibration_progress: None,
            error: None,
            calibration: AppliedCalibration::default(),
            input_images: Vec::new(),
            frames: Vec::new(),
            comet: None,
            fusion: None,
        };
        StackPreviewJob {
            schema_version: 2,
            job_id: self.job_id.clone(),
            database_id: store.database_id.clone(),
            project_id,
            state: StackJobState::Completed,
            accepted_only: false,
            created_unix_seconds: self.created_unix_seconds,
            artifact_revision: self.artifact_revision.clone(),
            cache_version: STACK_PREVIEW_CACHE_VERSION,
            stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
            order: Default::default(),
            scoring: Default::default(),
            method: None,
            groups: vec![group],
            error: None,
            automatic: false,
            color_defaults: None,
            preparing: None,
            replaced_by: Vec::new(),
        }
    }
}

/// Follows new stacks of a project that no build of its catalog made, as the
/// end of a build does: the color previews of `targets` and the project's
/// PSF Studio pictures are made again from them. A target without a color
/// preview gets its first, with the default Color setup.
pub fn follow_new_stacks<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    targets: &BTreeSet<StackTarget>,
    automatic: bool,
) {
    let defaults = state.default_color_processing();
    for target in targets {
        crate::automatic::compose_target_colors(
            state,
            ctx,
            project_id,
            *target,
            Some(&defaults),
            automatic,
        );
    }
    crate::studio_render::after_stacks_changed(state, ctx, project_id);
}

/// Makes `stacks` the finished stacks of a project, in place of those its
/// index lists now. The files of a stack that is no longer listed are
/// removed by the hourly cleanup.
pub fn keep_project_stacks(
    store: StackStore<'_>,
    project_id: ProjectId,
    stacks: &[OutsideStack],
) -> Result<(), String> {
    let groups = stacks
        .iter()
        .map(|stack| stack.keep(store, project_id))
        .collect::<Result<Vec<_>, _>>()?;
    let index = LatestStackPreviews {
        schema_version: 1,
        database_id: store.database_id.clone(),
        project_id,
        updated_unix_seconds: chrono::Utc::now().timestamp(),
        groups,
    };
    crate::with_index_lock(store.stack_root, || {
        crate::stretch::write_json_atomic(&crate::latest_path(store.stack_root, project_id), &index)
    })
}
