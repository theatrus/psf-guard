//! The steps of a channel's build that every builder takes the same way,
//! between choosing its frames and [`integrate::integrate_channel`]:
//!
//! 1. [`reference::choose_oriented`] chooses the reference frame.
//! 2. [`calibrate`] resolves the group's masters and settles what the
//!    build does when they cannot be resolved.
//! 3. [`resume_checkpoint`] finds the checkpoint the build may extend and
//!    removes one it may not.
//!
//! PSF Guard's server and PSF Studio's workspace both build a channel with
//! these steps, so each rule is written once: when a group is stacked
//! without calibration, what a checkpoint must agree with, and which
//! checkpoint a group has. What differs stays with the caller: where the
//! frames come from, who hears the progress, which way the stack is
//! published, and which machine integrates it.

use super::*;
use crate::calibration::{
    AppliedCalibration, CalibrationMode, CalibrationPlan, CalibrationPlanOptions, MasterBuildWatch,
};

/// Where a group's masters come from: the catalog that lists the
/// calibration frames, and the folder the masters are kept in.
pub struct MasterSource<'a> {
    pub catalog: &'a dyn crate::catalog_access::CatalogAccess,
    pub masters_root: &'a FsPath,
    /// The catalog's folders, already indexed, when the caller has them.
    pub directory_tree: Option<&'a crate::directory_tree::DirectoryTree>,
}

/// A group's calibration, settled before the group is stacked.
pub struct ChannelCalibration {
    pub plan: CalibrationPlan,
    /// The plan's summary for a card or a record. Its warning also explains
    /// which sessions have no dark master and are filtered instead.
    pub applied: AppliedCalibration,
    /// What a checkpoint must have been saved under for this build to
    /// extend it: the frames selected and the masters applied. The
    /// selection alone is known before any master is built, so a build
    /// after a failed master would otherwise extend an accumulator whose
    /// earlier frames were calibrated differently.
    pub fingerprint: String,
}

/// Resolve a group's masters, building the ones that are missing.
///
/// A plan that cannot be built does not stop the group unless calibration
/// was required: the group is stacked without calibration, and
/// `applied.warning` explains why. `Ok(None)` when `cancel` was requested;
/// a master build stops between frames.
///
/// Blocking. A master build runs on the caller's compute pool.
pub fn calibrate(
    source: MasterSource<'_>,
    group: &PreparedGroup,
    watch: MasterBuildWatch,
    cancel: &Stop,
) -> Result<Option<ChannelCalibration>, String> {
    let light_paths = group
        .frames
        .iter()
        .map(|frame| frame.path.clone())
        .collect::<Vec<_>>();
    let resolved = crate::calibration::resolve_or_build_master_plan_with_options(
        source.catalog,
        source.masters_root,
        &light_paths,
        source.directory_tree,
        Some(cancel.as_flag()),
        CalibrationPlanOptions {
            mode: group.calibration,
            pinned: &[],
            flat_star_masking: group.flat_star_masking,
            watch,
        },
    );
    // Before the error is read: a stopped build is not a failed plan.
    if cancel.requested() {
        return Ok(None);
    }
    settle(resolved, group).map(Some)
}

/// What a group is stacked with, from the plan the library resolved or
/// the reason it could not.
fn settle(
    resolved: anyhow::Result<CalibrationPlan>,
    group: &PreparedGroup,
) -> Result<ChannelCalibration, String> {
    // `{:#}` keeps the whole anyhow chain: "building master flat: <why>".
    // `to_string()` printed only the outermost context, which reported a
    // failed master build with no cause at all.
    //
    // The automatic mode's contract reaches here too: a plan that cannot be
    // built, such as an unreadable cached master or a selection query
    // refused, is a reason to stack raw and say why, never to abandon the
    // group. The caller has already returned for a stopped build, so this
    // cannot hide a stop. Required calibration keeps the hard error.
    let plan = match resolved {
        Ok(plan) => plan,
        Err(error) if group.calibration != CalibrationMode::On => {
            tracing::warn!("calibration plan failed; stacking raw: {error:#}");
            let mut plan = CalibrationPlan::without_calibration(group.frames.len());
            plan.applied.warning = Some(format!(
                "Stacked without calibration: the calibration plan could not be built — \
                 {error:#}"
            ));
            plan
        }
        Err(error) => {
            tracing::warn!("Stack group calibration failed: {error:#}");
            return Err(format!("{error:#}"));
        }
    };
    let mut applied = plan.applied.clone();
    // A session without a dark master keeps its lights' hot pixels, and a
    // handful of frames cannot reject them statistically, so the spatial
    // impulse filter runs over that session's frames. The live stacker
    // fixes its filter at construction, so the online pass filters only
    // when no session has a dark; the final integration, which produces
    // the stack, decides per session. The note is for display only: the
    // fingerprint does not read it.
    if let Some(note) = SessionCosmetics::for_plan(&plan, group.calibration).card_note() {
        applied.warning = Some(match applied.warning.take() {
            Some(previous) => format!("{previous}. {note}"),
            None => note,
        });
    }
    let fingerprint = format!("{}|{}", applied.fingerprint, applied.masters_signature);
    Ok(ChannelCalibration {
        plan,
        applied,
        fingerprint,
    })
}

/// Which checkpoint a group's accumulator is saved as, and under which
/// folder.
#[derive(Debug, Clone, Copy)]
pub struct CheckpointPlace<'a> {
    pub stack_root: &'a FsPath,
    pub database_id: &'a str,
    pub identity: &'a integrate::CheckpointIdentity,
}

impl CheckpointPlace<'_> {
    pub fn context_path(&self) -> PathBuf {
        resume::context_path(
            self.stack_root,
            self.database_id,
            self.identity.target_id,
            &self.identity.filter_name,
            self.identity.exposure_group_key.as_deref(),
        )
    }

    pub fn manifest_path(&self) -> PathBuf {
        resume::manifest_path(
            self.stack_root,
            self.database_id,
            self.identity.target_id,
            &self.identity.filter_name,
            self.identity.exposure_group_key.as_deref(),
        )
    }
}

/// How a channel is stacked, as far as its checkpoint depends on it.
#[derive(Debug, Clone, Copy)]
pub struct ChannelSettings {
    pub accepted_only: bool,
    pub scoring: StackScoringSettings,
    pub method: StackMethod,
    pub order: snr::StackFrameOrder,
}

/// What a build starts from.
pub struct Resumed {
    /// The checkpoint the build extends. `None` stacks every frame.
    pub checkpoint: Option<resume::ResumeState>,
    /// Why every frame is stacked again, when a checkpoint existed and
    /// the build could not extend it. `None` for a first build.
    pub restacked: Option<&'static str>,
}

/// Find the checkpoint a group's build may extend. A checkpoint the build
/// cannot extend is removed now, so it does not outlive a build that is
/// stopped before its first save. A mosaic plans its canvas from its
/// frames on every build and extends no checkpoint.
pub fn resume_checkpoint(
    place: CheckpointPlace<'_>,
    group: &PreparedGroup,
    settings: ChannelSettings,
    calibration_fingerprint: &str,
) -> Resumed {
    let requested = group
        .frames
        .iter()
        .map(|frame| {
            (
                frame.image_id,
                frame.source_fingerprint.as_str(),
                frame.exposure_seconds,
            )
        })
        .collect::<Vec<_>>();
    let identity = place.identity;
    let decision = resume::load(
        resume::ResumeKey {
            stack_root: place.stack_root,
            database_id: place.database_id,
            target_id: identity.target_id,
            filter_name: &identity.filter_name,
            exposure_group_key: identity.exposure_group_key.as_deref(),
        },
        resume::ResumePolicy {
            accepted_only: settings.accepted_only,
            scoring: settings.scoring,
            method: settings.method,
            stacking_version: SEIZA_STACKING_OUTPUT_VERSION,
            calibration_fingerprint,
            order: settings.order,
        },
        &requested,
    );
    let restacked = decision.fresh_reason();
    resume::discard_unusable(
        &decision,
        settings.order,
        place.stack_root,
        place.database_id,
        identity.target_id,
        &identity.filter_name,
        identity.exposure_group_key.as_deref(),
    );
    Resumed {
        checkpoint: (!group.mosaic).then(|| decision.state()).flatten(),
        restacked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(calibration: CalibrationMode, mosaic: bool) -> PreparedGroup {
        PreparedGroup {
            index: 0,
            mosaic,
            mosaic_anchor: None,
            mosaic_panels: Vec::new(),
            calibration,
            flat_star_masking: false,
            overscan: None,
            filters: None,
            frames: vec![PreparedFrame {
                image_id: 1,
                target_id: 1,
                acquired_date: Some(1),
                quality_score: None,
                source_fingerprint: "light-1".to_string(),
                path: PathBuf::from("/no/such/light.fits"),
                expected_target: None,
                exposure_seconds: 300.0,
                read_fingerprint: None,
            }],
            comet: None,
            fusion: None,
        }
    }

    fn settings() -> ChannelSettings {
        ChannelSettings {
            accepted_only: false,
            scoring: StackScoringSettings::default(),
            method: StackMethod::default(),
            order: snr::StackFrameOrder::Capture,
        }
    }

    /// A catalog with no calibration tables: every plan fails to build.
    fn calibrate_with(
        mode: CalibrationMode,
        cancel: &Stop,
    ) -> Result<Option<ChannelCalibration>, String> {
        let folder = tempfile::tempdir().unwrap();
        let catalog = rusqlite::Connection::open_in_memory().unwrap();
        calibrate(
            MasterSource {
                catalog: &catalog,
                masters_root: folder.path(),
                directory_tree: None,
            },
            &group(mode, false),
            MasterBuildWatch::default(),
            cancel,
        )
    }

    #[test]
    fn a_plan_that_cannot_be_built_stacks_uncalibrated_unless_calibration_is_required() {
        let failed =
            || Err(anyhow::anyhow!("the master is unreadable").context("building master flat"));
        let calibrated = settle(failed(), &group(CalibrationMode::Auto, false)).unwrap();
        let warning = calibrated
            .applied
            .warning
            .clone()
            .expect("the card explains");
        assert!(
            warning.starts_with(
                "Stacked without calibration: the calibration plan could not be built — \
                 building master flat: the master is unreadable"
            ),
            "{warning}"
        );
        assert_eq!(calibrated.plan.assignments.len(), 1);
        assert_eq!(
            calibrated.fingerprint,
            format!(
                "{}|{}",
                calibrated.applied.fingerprint, calibrated.applied.masters_signature
            )
        );
        // Required calibration fails the group, with the whole reason.
        assert_eq!(
            settle(failed(), &group(CalibrationMode::On, false)).err(),
            Some("building master flat: the master is unreadable".to_string())
        );
    }

    #[test]
    fn a_group_with_no_dark_master_explains_its_hot_pixel_filter() {
        // A catalog with no calibration frames: nothing is applied, and
        // the card explains what suppresses the hot pixels instead.
        let calibrated = calibrate_with(CalibrationMode::Auto, &Stop::default())
            .unwrap()
            .expect("not stopped");
        let warning = calibrated.applied.warning.expect("the card explains");
        assert!(warning.contains("no dark master"), "{warning}");
    }

    #[test]
    fn a_stopped_build_is_not_a_failed_plan() {
        let stop = Stop::default();
        stop.request();
        assert!(calibrate_with(CalibrationMode::On, &stop)
            .unwrap()
            .is_none());
        assert!(calibrate_with(CalibrationMode::Auto, &stop)
            .unwrap()
            .is_none());
    }

    #[test]
    fn a_checkpoint_the_build_cannot_extend_is_removed_and_explained() {
        let folder = tempfile::tempdir().unwrap();
        let identity = integrate::CheckpointIdentity {
            target_id: 7,
            filter_name: "Ha".to_string(),
            exposure_group_key: None,
        };
        let place = CheckpointPlace {
            stack_root: folder.path(),
            database_id: "main",
            identity: &identity,
        };
        // A first build has nothing to extend and nothing to explain.
        let first = resume_checkpoint(
            place,
            &group(CalibrationMode::Off, false),
            settings(),
            "none",
        );
        assert!(first.checkpoint.is_none() && first.restacked.is_none());

        // A saved accumulator whose manifest is gone cannot be extended.
        let context = place.context_path();
        assert_eq!(
            context,
            resume::context_path(folder.path(), "main", 7, "Ha", None)
        );
        assert_eq!(
            place.manifest_path(),
            resume::manifest_path(folder.path(), "main", 7, "Ha", None)
        );
        std::fs::create_dir_all(context.parent().unwrap()).unwrap();
        std::fs::write(&context, b"not a stack").unwrap();
        let again = resume_checkpoint(
            place,
            &group(CalibrationMode::Off, false),
            settings(),
            "none",
        );
        assert!(again.checkpoint.is_none());
        assert_eq!(again.restacked, Some("the last checkpoint was unreadable"));
        assert!(!context.exists(), "the stale accumulator is removed");

        // A quality-ordered build extends nothing and leaves the
        // checkpoint for the next build in capture order.
        std::fs::write(&context, b"not a stack").unwrap();
        let by_quality = resume_checkpoint(
            place,
            &group(CalibrationMode::Off, false),
            ChannelSettings {
                order: snr::StackFrameOrder::Quality,
                ..settings()
            },
            "none",
        );
        assert!(by_quality.checkpoint.is_none() && by_quality.restacked.is_some());
        assert!(context.exists());
    }
}
