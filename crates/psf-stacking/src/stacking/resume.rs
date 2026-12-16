//! Resumable mono stack accumulation.
//!
//! A finished or stopped group build checkpoints its Seiza live-stack context
//! beside a manifest of every frame it pushed. A later build of the same
//! target/filter whose ordered frame sequence only grew at the end reopens
//! that context and pushes the new frames, instead of registering and
//! integrating the whole set again.
//!
//! The manifest is the proof of "only grew": its frame ledger must be an exact
//! ordered prefix of the new request, every source fingerprint and exposure
//! must match, and the calibration fingerprint must match, or the build starts
//! fresh. Inserting, removing, reordering, regrading, or correcting exposure
//! metadata never reuses a stale accumulator. A transient read failure is not
//! checkpointed. Seiza validates the context itself — format version,
//! dimensions, configuration, checksum — when it reopens it.

use super::snr;
use super::{StackFrameDecision, StackMethod, StackScoringSettings};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Bumped whenever the recorded shape or the stacking pipeline changes in a
/// way that makes an old accumulator wrong to extend.
pub const RESUME_SCHEMA_VERSION: u32 = 3;

/// One frame the checkpointed stack already integrated or turned away, with
/// everything needed to replay its ledger entry and its orientation vote.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumeFrame {
    pub decision: StackFrameDecision,
    pub exposure_seconds: f64,
    /// Auto calibration can refuse a session's masters. A final integration
    /// must replay that frame raw, including after a checkpoint is reopened.
    #[serde(default)]
    pub calibration_bypassed: bool,
    /// A read or pipeline error may clear on retry, so no checkpoint that
    /// contains one is safe to extend.
    #[serde(default)]
    pub retryable_failure: bool,
    /// Registration rotation for an accepted frame; `None` for a rejection.
    pub rotation_radians: Option<f64>,
}

/// Everything a later build needs to prove the checkpoint extends its request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumeManifest {
    pub schema_version: u32,
    pub stacking_version: String,
    pub target_id: i32,
    pub filter_name: String,
    #[serde(default)]
    pub exposure_group_key: Option<String>,
    pub accepted_only: bool,
    /// The scoring policy that decided which frames reached this accumulator.
    /// Checkpoints from before this field existed used calibrated defaults.
    #[serde(default)]
    pub scoring: StackScoringSettings,
    /// How the accumulator integrated its frames. Only a build whose method
    /// accumulates the same way can extend it; the final pass may differ.
    #[serde(default = "StackMethod::classic")]
    pub method: StackMethod,
    pub calibration_fingerprint: String,
    /// The order the frames were pushed in. Only a capture-order stack is
    /// ever resumed, but the checkpoint records what it was so an older one
    /// cannot be extended under a different reading.
    #[serde(default)]
    pub order: snr::StackFrameOrder,
    /// The progressive signal-to-noise curve measured so far. Appending to a
    /// stack appends to its curve, so a target stacked one night at a time
    /// still ends with one curve over the whole season.
    #[serde(default)]
    pub snr_points: Vec<snr::SnrPoint>,
    /// Frames in push order, the reference first.
    pub frames: Vec<ResumeFrame>,
}

/// A validated checkpoint: the reopened-context path plus the ledger to
/// replay. Frames the new request adds are whatever the manifest lacks.
#[derive(Clone)]
pub struct ResumeState {
    pub context_path: PathBuf,
    pub manifest: ResumeManifest,
}

/// The Seiza context and our ledger are published separately. Refuse a pair
/// interrupted between those writes rather than integrating frames twice.
pub fn context_matches_manifest(
    context_accepted_frames: u32,
    context_rejected_frames: u32,
    manifest: &ResumeManifest,
) -> bool {
    let accepted = manifest
        .frames
        .iter()
        .filter(|frame| frame.rotation_radians.is_some())
        .count();
    let rejected = manifest.frames.len() - accepted;
    accepted == context_accepted_frames as usize && rejected == context_rejected_frames as usize
}

/// Whether a build may extend the checkpoint or must start over, and — when a
/// checkpoint existed but could not be used — the reason, stated for the user.
pub enum ResumeDecision {
    Resume(Box<ResumeState>),
    /// `None` when no checkpoint existed: starting fresh is unremarkable.
    Fresh(Option<&'static str>),
}

impl ResumeDecision {
    pub fn state(self) -> Option<ResumeState> {
        match self {
            Self::Resume(state) => Some(*state),
            Self::Fresh(_) => None,
        }
    }

    pub fn fresh_reason(&self) -> Option<&'static str> {
        match self {
            Self::Resume(_) => None,
            Self::Fresh(reason) => *reason,
        }
    }
}

/// One group identity has one checkpoint, replaced on every settle. The key
/// hashes the identity so filter names never reach the filesystem.
fn group_key(
    database_id: &str,
    target_id: i32,
    filter_name: &str,
    exposure_group_key: Option<&str>,
) -> String {
    let mut hasher = Sha256::new();
    if exposure_group_key.is_some() {
        hasher.update(b"exposure-groups-v1\0");
    }
    hasher.update(database_id.as_bytes());
    hasher.update(target_id.to_le_bytes());
    hasher.update(filter_name.as_bytes());
    if let Some(key) = exposure_group_key {
        hasher.update(b"\0exposure-group\0");
        hasher.update(key.as_bytes());
    }
    let mut output = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut output, "{byte:02x}").expect("writing to a String cannot fail");
    }
    output
}

fn resume_dir(stack_root: &Path) -> PathBuf {
    crate::hosted::stack_folder(stack_root, crate::hosted::stack_kind::RESUME)
}

pub fn context_path(
    stack_root: &Path,
    database_id: &str,
    target_id: i32,
    filter_name: &str,
    exposure_group_key: Option<&str>,
) -> PathBuf {
    resume_dir(stack_root).join(format!(
        "{}.seiza-stack",
        group_key(database_id, target_id, filter_name, exposure_group_key)
    ))
}

pub fn manifest_path(
    stack_root: &Path,
    database_id: &str,
    target_id: i32,
    filter_name: &str,
    exposure_group_key: Option<&str>,
) -> PathBuf {
    resume_dir(stack_root).join(format!(
        "{}.json",
        group_key(database_id, target_id, filter_name, exposure_group_key)
    ))
}

/// Which group's checkpoint to read, and in which stack folder.
#[derive(Debug, Clone, Copy)]
pub struct ResumeKey<'a> {
    pub stack_root: &'a Path,
    pub database_id: &'a str,
    pub target_id: i32,
    pub filter_name: &'a str,
    pub exposure_group_key: Option<&'a str>,
}

/// The settings a checkpoint must have been built with for a build to
/// extend it.
#[derive(Debug, Clone, Copy)]
pub struct ResumePolicy<'a> {
    pub accepted_only: bool,
    pub scoring: StackScoringSettings,
    pub method: StackMethod,
    pub stacking_version: &'a str,
    pub calibration_fingerprint: &'a str,
    pub order: snr::StackFrameOrder,
}

/// Load and validate a checkpoint for this exact request. A fresh decision is
/// always a correct answer; when a checkpoint existed but was refused, the
/// decision carries the reason so the build can say why it starts over.
pub fn load(
    key: ResumeKey<'_>,
    policy: ResumePolicy<'_>,
    requested: &[(i32, &str, f64)],
) -> ResumeDecision {
    let ResumeKey {
        stack_root,
        database_id,
        target_id,
        filter_name,
        exposure_group_key,
    } = key;
    let ResumePolicy {
        accepted_only,
        scoring,
        method,
        stacking_version,
        calibration_fingerprint,
        order,
    } = policy;
    let manifest_path = manifest_path(
        stack_root,
        database_id,
        target_id,
        filter_name,
        exposure_group_key,
    );
    let context_path = context_path(
        stack_root,
        database_id,
        target_id,
        filter_name,
        exposure_group_key,
    );
    if !context_path.exists() {
        return ResumeDecision::Fresh(None);
    }
    // A quality-ordered build cannot extend anything: a frame added later can
    // sort into the middle of the order, and the accumulator has already
    // integrated everything that would come after it.
    if !order.resumable() {
        return ResumeDecision::Fresh(Some("quality order integrates every frame again"));
    }
    let manifest: Option<ResumeManifest> = std::fs::read(&manifest_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let Some(manifest) = manifest else {
        return ResumeDecision::Fresh(Some("the last checkpoint was unreadable"));
    };
    if manifest.schema_version != RESUME_SCHEMA_VERSION
        || manifest.stacking_version != stacking_version
        || manifest.target_id != target_id
        || manifest.filter_name != filter_name
        || manifest.exposure_group_key.as_deref() != exposure_group_key
    {
        return ResumeDecision::Fresh(Some("the stacking pipeline changed"));
    }
    if manifest.accepted_only != accepted_only {
        return ResumeDecision::Fresh(Some("the Accepted-only policy changed"));
    }
    if manifest.scoring != scoring {
        return ResumeDecision::Fresh(Some("the scoring policy changed"));
    }
    if !manifest.method.same_accumulator(&method) {
        return ResumeDecision::Fresh(Some("the stacking method changed"));
    }
    // The final rejection pass replays each admitted frame with the weight
    // the live pass gave it. A weighted ledger missing one cannot be
    // replayed faithfully, so it is rebuilt rather than mixed.
    if !method.weighting.is_equal() && !ledger_has_weights(&manifest.frames) {
        return ResumeDecision::Fresh(Some("the checkpoint lacks frame weights"));
    }
    if manifest.calibration_fingerprint != calibration_fingerprint {
        return ResumeDecision::Fresh(Some("calibration changed"));
    }
    if manifest.order != order {
        return ResumeDecision::Fresh(Some("the frame order changed"));
    }
    if manifest.frames.iter().any(|frame| frame.retryable_failure) {
        return ResumeDecision::Fresh(Some("a frame could not be read"));
    }
    // The accumulator is order-sensitive, so membership is not enough. Its
    // complete ledger must be the exact prefix the new build would push,
    // including the first frame that defines registration and WCS provenance.
    let exact_prefix = manifest.frames.len() <= requested.len()
        && manifest
            .frames
            .iter()
            .zip(requested)
            .all(|(frame, requested)| {
                frame.decision.image_id == requested.0
                    && frame.decision.source_fingerprint.as_deref() == Some(requested.1)
                    && frame.exposure_seconds.to_bits() == requested.2.to_bits()
            });
    if !exact_prefix {
        return ResumeDecision::Fresh(Some("the frame sequence changed since the last build"));
    }
    mark_used(&manifest_path);
    ResumeDecision::Resume(Box::new(ResumeState {
        context_path,
        manifest,
    }))
}

/// Record that a build resumed from a checkpoint, so the janitor keeps one
/// builds still extend even when the save that follows writes nothing new.
/// It moves the manifest's modification time, which nothing else reads.
pub fn mark_used(manifest_path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(manifest_path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// Whether every admitted frame in a ledger carries its integration weight.
pub fn ledger_has_weights(frames: &[ResumeFrame]) -> bool {
    frames
        .iter()
        .filter(|frame| frame.admitted())
        .all(|frame| frame.decision.integration_weight.is_some())
}

impl ResumeFrame {
    /// Whether this frame reached the accumulator: the reference or an
    /// accepted frame.
    pub fn admitted(&self) -> bool {
        matches!(self.decision.disposition.as_str(), "reference" | "accepted")
    }
}

/// Persist a settled group's checkpoint: the manifest first to a temporary
/// name, then into place, beside the context Seiza already wrote atomically.
pub fn store_manifest(path: &Path, manifest: &ResumeManifest) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp.json", std::process::id()));
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

/// Drop a group's checkpoint. Used when a fresh build replaces it and fails
/// to save its own, so a later build cannot resume from the wrong ancestor.
pub fn discard(
    stack_root: &Path,
    database_id: &str,
    target_id: i32,
    filter_name: &str,
    exposure_group_key: Option<&str>,
) {
    let _ = std::fs::remove_file(manifest_path(
        stack_root,
        database_id,
        target_id,
        filter_name,
        exposure_group_key,
    ));
    let _ = std::fs::remove_file(context_path(
        stack_root,
        database_id,
        target_id,
        filter_name,
        exposure_group_key,
    ));
}

/// Drop the checkpoint a build has just found it cannot extend, as the full
/// restack starts rather than at the restack's first save, so the stale state
/// file neither sits beside the new build's work nor outlives a build stopped
/// before that save. A quality-ordered build leaves it: that build never
/// writes a checkpoint, and the capture-order one it passed over still serves
/// the next capture-order build. Returns whether one was dropped.
pub fn discard_unusable(
    decision: &ResumeDecision,
    order: snr::StackFrameOrder,
    stack_root: &Path,
    database_id: &str,
    target_id: i32,
    filter_name: &str,
    exposure_group_key: Option<&str>,
) -> bool {
    if decision.fresh_reason().is_none() || !order.resumable() {
        return false;
    }
    discard(
        stack_root,
        database_id,
        target_id,
        filter_name,
        exposure_group_key,
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(image_id: i32, fingerprint: &str) -> StackFrameDecision {
        StackFrameDecision {
            comet: None,
            image_id,
            disposition: "accepted".into(),
            reason: None,
            quality_score: None,
            matched_stars: None,
            registration_rms_pixels: None,
            registration_drift_pixels: None,
            registered_mapping: None,
            normalization_mean_gain: None,
            normalization_mean_offset: None,
            source_fingerprint: Some(fingerprint.into()),
            overlap_fraction: None,
            integrated_fraction: None,
            noise_sigma: None,
            integration_weight: None,
        }
    }

    fn manifest(frames: Vec<ResumeFrame>) -> ResumeManifest {
        ResumeManifest {
            order: snr::StackFrameOrder::Capture,
            snr_points: Vec::new(),
            schema_version: RESUME_SCHEMA_VERSION,
            stacking_version: "test".into(),
            target_id: 7,
            filter_name: "Ha".into(),
            exposure_group_key: None,
            accepted_only: false,
            scoring: StackScoringSettings::default(),
            method: StackMethod::classic(),
            calibration_fingerprint: "cal-1".into(),
            frames,
        }
    }

    fn frame(image_id: i32, fingerprint: &str) -> ResumeFrame {
        ResumeFrame {
            decision: decision(image_id, fingerprint),
            exposure_seconds: 300.0,
            calibration_bypassed: false,
            retryable_failure: false,
            rotation_radians: Some(0.0),
        }
    }

    fn store(stack_root: &Path, manifest: &ResumeManifest) {
        store_manifest(
            &manifest_path(
                stack_root,
                "db",
                manifest.target_id,
                &manifest.filter_name,
                manifest.exposure_group_key.as_deref(),
            ),
            manifest,
        )
        .unwrap();
        // The context itself is Seiza's; its presence is what load checks.
        std::fs::write(
            context_path(
                stack_root,
                "db",
                manifest.target_id,
                &manifest.filter_name,
                manifest.exposure_group_key.as_deref(),
            ),
            b"context",
        )
        .unwrap();
    }

    #[test]
    fn checkpoint_retains_per_frame_calibration_fallback() {
        let mut raw = frame(1, "source");
        raw.calibration_bypassed = true;
        let bytes = serde_json::to_vec(&raw).unwrap();
        let restored: ResumeFrame = serde_json::from_slice(&bytes).unwrap();
        assert!(restored.calibration_bypassed);
        assert_eq!(restored.decision.image_id, 1);
    }

    fn try_load(stack_root: &Path, requested: &[(i32, &str)]) -> Option<ResumeState> {
        let requested = requested
            .iter()
            .map(|&(image_id, fingerprint)| (image_id, fingerprint, 300.0))
            .collect::<Vec<_>>();
        try_load_with_exposures(stack_root, &requested)
    }

    fn try_load_with_exposures(
        stack_root: &Path,
        requested: &[(i32, &str, f64)],
    ) -> Option<ResumeState> {
        load(
            ResumeKey {
                stack_root,
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            requested,
        )
        .state()
    }

    #[test]
    fn resuming_marks_the_checkpoint_as_used() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let manifest = manifest_path(cache.path(), "db", 7, "Ha", None);
        let month_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 86_400);
        std::fs::set_times(&manifest, std::fs::FileTimes::new().set_modified(month_ago)).unwrap();

        assert!(try_load(cache.path(), &[(1, "f1"), (2, "f2")]).is_some());

        let modified = std::fs::metadata(&manifest).unwrap().modified().unwrap();
        assert!(modified.elapsed().unwrap() < std::time::Duration::from_secs(60));
    }

    #[test]
    fn a_superset_of_the_checkpoint_resumes() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        let resumed = try_load(cache.path(), &[(1, "f1"), (2, "f2"), (3, "f3")]).unwrap();
        assert_eq!(resumed.manifest.frames.len(), 2);
    }

    #[test]
    fn a_context_newer_than_its_manifest_is_rejected() {
        let recorded = manifest(vec![frame(1, "f1"), frame(2, "f2")]);
        assert!(context_matches_manifest(2, 0, &recorded));
        assert!(!context_matches_manifest(3, 0, &recorded));
        assert!(!context_matches_manifest(2, 1, &recorded));

        let mut rejected = frame(2, "f2");
        rejected.decision.disposition = "rejected".into();
        rejected.rotation_radians = None;
        let recorded = manifest(vec![frame(1, "f1"), rejected]);
        assert!(context_matches_manifest(1, 1, &recorded));
    }

    #[test]
    fn a_frame_inserted_inside_the_checkpoint_prefix_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        assert!(try_load(cache.path(), &[(1, "f1"), (3, "f3"), (2, "f2")]).is_none());
    }

    #[test]
    fn a_changed_reference_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        assert!(try_load(cache.path(), &[(3, "f3"), (1, "f1"), (2, "f2")]).is_none());
    }

    #[test]
    fn a_changed_exposure_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        assert!(
            try_load_with_exposures(cache.path(), &[(1, "f1", 300.0), (2, "f2", 600.0)]).is_none()
        );
    }

    #[test]
    fn a_retryable_frame_failure_never_resumes() {
        let cache = tempfile::tempdir().unwrap();
        let mut failed = frame(2, "f2");
        failed.retryable_failure = true;
        store(cache.path(), &manifest(vec![frame(1, "f1"), failed]));

        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );

        assert_eq!(decision.fresh_reason(), Some("a frame could not be read"));
    }

    #[test]
    fn the_identical_set_resumes_with_nothing_to_add() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        assert!(try_load(cache.path(), &[(1, "f1"), (2, "f2")]).is_some());
    }

    #[test]
    fn a_resumed_build_carries_the_curve_it_already_measured() {
        // The whole point of persisting the curve: a target stacked one night
        // at a time ends with one curve over the season, not one per session.
        let cache = tempfile::tempdir().unwrap();
        let mut recorded = manifest(vec![frame(1, "f1"), frame(2, "f2")]);
        recorded.snr_points = vec![
            snr::SnrPoint {
                frames: 1,
                exposure_seconds: 300.0,
                noise: 20.0,
                background: 1000.0,
                signal: 500.0,
                snr: 25.0,
                channel_noise: vec![20.0],
                coverage: None,
            },
            snr::SnrPoint {
                frames: 2,
                exposure_seconds: 600.0,
                noise: 14.1,
                background: 1000.0,
                signal: 500.0,
                snr: 35.5,
                channel_noise: vec![14.1],
                coverage: None,
            },
        ];
        store(cache.path(), &recorded);
        let resumed = try_load(cache.path(), &[(1, "f1"), (2, "f2"), (3, "f3")]).unwrap();
        assert_eq!(resumed.manifest.snr_points.len(), 2);
        assert_eq!(resumed.manifest.snr_points[1].frames, 2);
        assert!((resumed.manifest.snr_points[1].noise - 14.1).abs() < 1e-9);
    }

    #[test]
    fn a_quality_ordered_build_never_resumes() {
        // A frame added later can sort into the middle of a quality order, and
        // the accumulator has already integrated everything after it.
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Quality,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0), (3, "f3", 300.0)],
        );
        assert_eq!(
            decision.fresh_reason(),
            Some("quality order integrates every frame again")
        );
    }

    fn restack_decision(stack_root: &Path, order: snr::StackFrameOrder) -> ResumeDecision {
        load(
            ResumeKey {
                stack_root,
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        )
    }

    fn checkpoint_files(stack_root: &Path) -> [PathBuf; 2] {
        [
            manifest_path(stack_root, "db", 7, "Ha", None),
            context_path(stack_root, "db", 7, "Ha", None),
        ]
    }

    #[test]
    fn a_checkpoint_the_build_cannot_extend_goes_as_the_restack_starts() {
        let cache = tempfile::tempdir().unwrap();
        let mut recorded = manifest(vec![frame(1, "f1")]);
        recorded.calibration_fingerprint = "cal-0".into();
        store(cache.path(), &recorded);
        let files = checkpoint_files(cache.path());
        let discard = |decision: &ResumeDecision, order| {
            discard_unusable(decision, order, cache.path(), "db", 7, "Ha", None)
        };

        // A quality build passes it over: the next capture build may still
        // have extended it, had calibration not changed.
        let quality = restack_decision(cache.path(), snr::StackFrameOrder::Quality);
        assert!(!discard(&quality, snr::StackFrameOrder::Quality));
        assert!(files.iter().all(|file| file.exists()));

        let capture = restack_decision(cache.path(), snr::StackFrameOrder::Capture);
        assert_eq!(capture.fresh_reason(), Some("calibration changed"));
        assert!(discard(&capture, snr::StackFrameOrder::Capture));
        assert!(files.iter().all(|file| !file.exists()));
    }

    #[test]
    fn a_checkpoint_the_build_extends_stays() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let decision = restack_decision(cache.path(), snr::StackFrameOrder::Capture);

        assert!(!discard_unusable(
            &decision,
            snr::StackFrameOrder::Capture,
            cache.path(),
            "db",
            7,
            "Ha",
            None
        ));
        assert!(checkpoint_files(cache.path())
            .iter()
            .all(|file| file.exists()));
        assert!(decision.state().is_some());
    }

    #[test]
    fn a_capture_build_does_not_extend_a_quality_checkpoint() {
        let cache = tempfile::tempdir().unwrap();
        let mut recorded = manifest(vec![frame(1, "f1")]);
        recorded.order = snr::StackFrameOrder::Quality;
        store(cache.path(), &recorded);
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );
        assert_eq!(decision.fresh_reason(), Some("the frame order changed"));
    }

    #[test]
    fn a_removed_frame_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        assert!(try_load(cache.path(), &[(1, "f1"), (3, "f3")]).is_none());
    }

    #[test]
    fn a_changed_file_under_the_same_id_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(
            cache.path(),
            &manifest(vec![frame(1, "f1"), frame(2, "f2")]),
        );
        assert!(try_load(cache.path(), &[(1, "f1"), (2, "regraded")]).is_none());
    }

    #[test]
    fn changed_calibration_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-2",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );
        assert_eq!(decision.fresh_reason(), Some("calibration changed"));
    }

    #[test]
    fn changed_scoring_policy_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let changed = StackScoringSettings {
            penalty_satellite: 0.0,
            ..StackScoringSettings::default()
        };
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: changed,
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );

        assert_eq!(decision.fresh_reason(), Some("the scoring policy changed"));
    }

    #[test]
    fn changed_frame_weighting_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: noise_method(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );

        assert_eq!(decision.fresh_reason(), Some("the stacking method changed"));
    }

    #[test]
    fn a_checkpoint_resumes_whatever_the_gpu_setting_it_was_built_under() {
        let cache = tempfile::tempdir().unwrap();
        // A manifest from a release that recorded the GPU setting, here
        // with the GPU off: the field is ignored and the stack extends.
        let mut bytes = serde_json::to_value(manifest(vec![frame(1, "f1")])).unwrap();
        bytes
            .as_object_mut()
            .unwrap()
            .insert("gpu".into(), serde_json::json!({ "enabled": false }));
        let manifest: ResumeManifest = serde_json::from_value(bytes).unwrap();
        store(cache.path(), &manifest);
        assert!(try_load(cache.path(), &[(1, "f1"), (2, "f2")]).is_some());
    }

    fn noise_method() -> StackMethod {
        StackMethod {
            weighting: crate::stacking::StackWeighting::Noise,
            ..StackMethod::classic()
        }
    }

    fn load_weighted(stack_root: &Path) -> ResumeDecision {
        load(
            ResumeKey {
                stack_root,
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: noise_method(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0), (3, "f3", 300.0)],
        )
    }

    #[test]
    fn a_weighted_checkpoint_resumes_with_its_frame_weights() {
        let cache = tempfile::tempdir().unwrap();
        let mut reference = frame(1, "f1");
        reference.decision.disposition = "reference".into();
        reference.decision.integration_weight = Some(vec![1.0, 1.0, 1.0]);
        reference.decision.noise_sigma = Some(vec![2.0, 2.5, 3.0]);
        let mut accepted = frame(2, "f2");
        accepted.decision.integration_weight = Some(vec![0.25, 0.5, 4.0]);
        accepted.decision.noise_sigma = Some(vec![4.0, 3.5, 1.5]);
        let mut weighted = manifest(vec![reference, accepted]);
        weighted.method = noise_method();
        store(cache.path(), &weighted);

        let state = load_weighted(cache.path())
            .state()
            .expect("a weighted build extends a weighted checkpoint");
        assert_eq!(state.manifest.method, noise_method());
        let frames = &state.manifest.frames;
        assert_eq!(
            frames[0].decision.integration_weight,
            Some(vec![1.0, 1.0, 1.0])
        );
        assert_eq!(
            frames[1].decision.integration_weight,
            Some(vec![0.25, 0.5, 4.0])
        );
        assert_eq!(frames[1].decision.noise_sigma, Some(vec![4.0, 3.5, 1.5]));
    }

    #[test]
    fn a_weighted_checkpoint_missing_a_frame_weight_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        let mut reference = frame(1, "f1");
        reference.decision.disposition = "reference".into();
        reference.decision.integration_weight = Some(vec![1.0]);
        // Accepted, but its weight was never recorded.
        let accepted = frame(2, "f2");
        let mut weighted = manifest(vec![reference, accepted]);
        weighted.method = noise_method();
        store(cache.path(), &weighted);

        assert_eq!(
            load_weighted(cache.path()).fresh_reason(),
            Some("the checkpoint lacks frame weights")
        );
    }

    #[test]
    fn checkpoint_without_a_method_used_the_classic_one() {
        let recorded = manifest(vec![frame(1, "f1")]);
        let mut legacy = serde_json::to_value(&recorded).unwrap();
        legacy.as_object_mut().unwrap().remove("method");
        let restored: ResumeManifest = serde_json::from_value(legacy).unwrap();
        assert_eq!(restored.method, StackMethod::classic());
    }

    #[test]
    fn a_draft_checkpoint_extends_into_a_full_build_and_back() {
        // The final pass runs after the accumulator is complete, so it is
        // the one part of the method a checkpoint does not care about.
        let cache = tempfile::tempdir().unwrap();
        let mut draft = manifest(vec![frame(1, "f1")]);
        draft.method.final_pass = crate::stacking::StackFinalPass::Draft;
        store(cache.path(), &draft);
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );
        assert_eq!(decision.fresh_reason(), None);
        assert!(decision.state().is_some());
    }

    #[test]
    fn checkpoint_without_scoring_uses_calibrated_defaults() {
        let cache = tempfile::tempdir().unwrap();
        let recorded = manifest(vec![frame(1, "f1")]);
        let path = manifest_path(
            cache.path(),
            "db",
            recorded.target_id,
            &recorded.filter_name,
            None,
        );
        let mut legacy = serde_json::to_value(&recorded).unwrap();
        legacy.as_object_mut().unwrap().remove("scoring");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
        std::fs::write(
            context_path(
                cache.path(),
                "db",
                recorded.target_id,
                &recorded.filter_name,
                None,
            ),
            b"legacy context",
        )
        .unwrap();

        assert!(try_load(cache.path(), &[(1, "f1"), (2, "f2")]).is_some());
    }

    #[test]
    fn another_pipeline_version_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "newer",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );
        assert_eq!(
            decision.fresh_reason(),
            Some("the stacking pipeline changed")
        );
    }

    #[test]
    fn a_pre_snr_v1_checkpoint_rebuilds_the_complete_curve() {
        let cache = tempfile::tempdir().unwrap();
        let recorded = manifest(vec![frame(1, "f1"), frame(2, "f2")]);
        let path = manifest_path(
            cache.path(),
            "db",
            recorded.target_id,
            &recorded.filter_name,
            None,
        );
        let mut legacy = serde_json::to_value(&recorded).unwrap();
        legacy["schema_version"] = serde_json::Value::from(1);
        legacy.as_object_mut().unwrap().remove("snr_points");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
        std::fs::write(
            context_path(
                cache.path(),
                "db",
                recorded.target_id,
                &recorded.filter_name,
                None,
            ),
            b"legacy context",
        )
        .unwrap();

        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: false,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0), (3, "f3", 300.0)],
        );
        assert_eq!(
            decision.fresh_reason(),
            Some("the stacking pipeline changed")
        );
    }

    #[test]
    fn a_different_accepted_only_policy_rebuilds_from_scratch() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        let decision = load(
            ResumeKey {
                stack_root: cache.path(),
                database_id: "db",
                target_id: 7,
                filter_name: "Ha",
                exposure_group_key: None,
            },
            ResumePolicy {
                accepted_only: true,
                scoring: StackScoringSettings::default(),
                method: StackMethod::classic(),
                stacking_version: "test",
                calibration_fingerprint: "cal-1",
                order: snr::StackFrameOrder::Capture,
            },
            &[(1, "f1", 300.0), (2, "f2", 300.0)],
        );
        assert_eq!(
            decision.fresh_reason(),
            Some("the Accepted-only policy changed")
        );
    }

    #[test]
    fn a_missing_context_never_resumes_even_with_a_manifest() {
        let cache = tempfile::tempdir().unwrap();
        let manifest_value = manifest(vec![frame(1, "f1")]);
        store_manifest(
            &manifest_path(cache.path(), "db", 7, "Ha", None),
            &manifest_value,
        )
        .unwrap();
        assert!(try_load(cache.path(), &[(1, "f1"), (2, "f2")]).is_none());
    }

    #[test]
    fn discard_removes_both_files() {
        let cache = tempfile::tempdir().unwrap();
        store(cache.path(), &manifest(vec![frame(1, "f1")]));
        discard(cache.path(), "db", 7, "Ha", None);
        assert!(try_load(cache.path(), &[(1, "f1"), (2, "f2")]).is_none());
        assert!(!manifest_path(cache.path(), "db", 7, "Ha", None).exists());
    }

    #[test]
    fn group_keys_separate_databases_targets_and_filters() {
        let keys = [
            group_key("db-a", 7, "Ha", None),
            group_key("db-b", 7, "Ha", None),
            group_key("db-a", 8, "Ha", None),
            group_key("db-a", 7, "OIII", None),
            group_key("db-a", 7, "Ha", Some("short")),
            group_key("db-a", 7, "Ha", Some("long")),
        ];
        let unique: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len());
    }

    #[test]
    fn exposure_families_keep_independent_checkpoints_and_validate_their_identity() {
        let cache = tempfile::tempdir().unwrap();
        let legacy = manifest(vec![frame(1, "f1")]);
        let mut short = legacy.clone();
        short.exposure_group_key = Some("short".into());
        let mut long = legacy.clone();
        long.exposure_group_key = Some("long".into());
        for checkpoint in [&legacy, &short, &long] {
            store(cache.path(), checkpoint);
        }
        let load_family = |key| {
            load(
                ResumeKey {
                    stack_root: cache.path(),
                    database_id: "db",
                    target_id: 7,
                    filter_name: "Ha",
                    exposure_group_key: key,
                },
                ResumePolicy {
                    accepted_only: false,
                    scoring: StackScoringSettings::default(),
                    method: StackMethod::classic(),
                    stacking_version: "test",
                    calibration_fingerprint: "cal-1",
                    order: snr::StackFrameOrder::Capture,
                },
                &[(1, "f1", 300.0)],
            )
        };
        assert!(load_family(None).state().is_some());
        assert!(load_family(Some("short")).state().is_some());
        assert!(load_family(Some("long")).state().is_some());
        store_manifest(
            &manifest_path(cache.path(), "db", 7, "Ha", Some("short")),
            &long,
        )
        .unwrap();
        assert!(load_family(Some("short")).state().is_none());
        discard(cache.path(), "db", 7, "Ha", Some("short"));
        assert!(load_family(None).state().is_some());
        assert!(load_family(Some("long")).state().is_some());
    }

    #[test]
    fn checkpoints_without_exposure_group_metadata_remain_readable() {
        let mut value = serde_json::to_value(manifest(vec![])).unwrap();
        value.as_object_mut().unwrap().remove("exposure_group_key");
        let restored: ResumeManifest = serde_json::from_value(value).unwrap();
        assert!(restored.exposure_group_key.is_none());
    }
}
