//! Tests of a composition's files and the latest index.

use super::*;
use crate::color::tests::*;
use crate::color::*;

/// A color preview made with another release of Seiza's color
/// composition, or before PSF Guard recorded it, is not current.
#[test]
fn a_preview_from_another_compose_version_is_not_current() {
    let current = running_color_job("current", StackJobState::Completed);
    let mut older = running_color_job("older", StackJobState::Completed);
    older.compose_version = "0.0.0".into();
    let mut unrecorded = running_color_job("unrecorded", StackJobState::Completed);
    unrecorded.compose_version = String::new();
    let latest = current_latest_colors(LatestStackColorPreviews {
        schema_version: 1,
        database_id: "db".into(),
        project_id: psf_stacking::ids::ProjectId(1),
        updated_unix_seconds: 0,
        jobs: vec![current, older, unrecorded],
    });
    let kept: Vec<&str> = latest.jobs.iter().map(|job| job.job_id.as_str()).collect();
    assert_eq!(kept, ["current"]);
}

#[test]
fn latest_color_index_keeps_exposure_variants_and_replaces_only_the_same_family() {
    let cache = tempfile::tempdir().unwrap();
    let mut short = running_color_job(&"a".repeat(64), StackJobState::Completed);
    short.source_family_key = "short-family".into();
    let mut long = short.clone();
    long.job_id = "b".repeat(64);
    long.source_family_key = "long-family".into();
    persist_latest_color(cache.path(), &short).unwrap();
    persist_latest_color(cache.path(), &long).unwrap();
    short.job_id = "c".repeat(64);
    persist_latest_color(cache.path(), &short).unwrap();
    let latest: LatestStackColorPreviews = serde_json::from_slice(
        &std::fs::read(latest_color_path(cache.path(), short.project_id)).unwrap(),
    )
    .unwrap();
    assert_eq!(latest.jobs.len(), 2);
    assert_eq!(latest.jobs[0].job_id, short.job_id);
    assert_eq!(latest.jobs[1].job_id, long.job_id);
}

#[test]
fn color_artifact_paths_are_separate_from_mono_groups() {
    let root = FsPath::new("/cache/db");
    assert_eq!(
        color_fits_path(root, "abc"),
        PathBuf::from("/cache/db/stack-previews/color/abc/color.fits")
    );
    assert_eq!(
        latest_color_path(root, psf_stacking::ids::ProjectId(7)),
        PathBuf::from("/cache/db/stack-previews/color/latest-project-7.json")
    );
}

#[test]
fn cached_color_job_requires_screen_original_and_fits_artifacts() {
    let cache = tempfile::tempdir().unwrap();
    let job_id = "a".repeat(64);
    let paths = [
        color_preview_path(cache.path(), &job_id),
        color_original_preview_path(cache.path(), &job_id),
        color_fits_path(cache.path(), &job_id),
    ];
    std::fs::create_dir_all(paths[0].parent().unwrap()).unwrap();

    for path in &paths {
        assert!(!color_artifacts_exist(cache.path(), &job_id));
        std::fs::write(path, b"fixture").unwrap();
    }
    assert!(color_artifacts_exist(cache.path(), &job_id));
}
