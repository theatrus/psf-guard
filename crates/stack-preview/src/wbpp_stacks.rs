//! Stacks WBPP made, taken into PSF Guard's stack store.
//!
//! When a WBPP run ends with masters, each master light becomes a stack in
//! the same store as PSF Guard's own: a FITS, a stretched preview, and an
//! entry in the project's WBPP index (`wbpp-project-<id>.json`, beside the
//! `latest-project-<id>.json` of PSF Guard's stacks). The Stacks view lists
//! them, and color composition offers them as channel sources next to PSF
//! Guard's, so a WBPP stack gets PSF Guard's color preview without a step in
//! PixInsight.
//!
//! WBPP groups frames by filter, exposure and binning, not by target, so a
//! master is only tied to a target when the run covered one: a run for one
//! target, or for a project with a single target. A run across several
//! targets mixes them, and its masters are not taken in.
//!
//! A folder import finds masters too, and the lights the run's log lists
//! tell it their target (see `psf_guard_import::commands::import::wbpp_masters`).
//! Either way the run's log is copied beside the stacks, so the stack keeps
//! a record of how WBPP made it after the output folder is gone.

use super::{
    LatestStackPreviewGroup, LatestStackPreviews, StackGroupState, StackGroupStatus, StackJobState,
    StackPreviewJob, SEIZA_STACKING_OUTPUT_VERSION, STACK_PREVIEW_CACHE_VERSION,
};
use crate::catalog::StackCatalog;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Where a stack made by the external stacking program came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct WbppStackSource {
    /// The master's file name, as the external program wrote it.
    pub master_file: String,
    /// The external program's output folder it was taken from.
    pub output_dir: String,
    /// Sub-exposure length the external program put in the name, in seconds.
    pub exposure_seconds: Option<f64>,
    pub drizzle: bool,
    pub autocrop: bool,
    pub imported_unix_seconds: i64,
    /// How many lights the run's log says the master integrated.
    #[serde(default)]
    pub frames: Option<usize>,
    /// The run's log, copied into the stack's folder (see
    /// [`stored_log_path`]): its own file name, such as
    /// `20260711052333.log`. None when the run folder had no log.
    #[serde(default)]
    pub log_name: Option<String>,
}

use psf_guard_import::wbpp_output::{choose_masters, parse_master_name, MasterName};

pub(super) fn wbpp_index_path(
    stack_root: &Path,
    project_id: psf_stacking::ids::ProjectId,
) -> PathBuf {
    psf_stacking::hosted::stacks(stack_root).join(format!("wbpp-project-{project_id}.json"))
}

/// Where one database's stacks are kept: what taking WBPP masters in needs,
/// so the CLI import can do it without a running server.
#[derive(Debug, Clone, Copy)]
pub struct StackStore<'a> {
    /// The database's stack folder (`Catalog::stack_root`).
    pub stack_root: &'a Path,
    /// The database's id, which stack URLs and indexes carry.
    pub database_id: &'a str,
}

impl<'a> From<&'a dyn StackCatalog> for StackStore<'a> {
    fn from(ctx: &'a dyn StackCatalog) -> Self {
        Self {
            stack_root: ctx.catalog().stack_root.as_path(),
            database_id: ctx.catalog().id.as_str(),
        }
    }
}

/// The stack folder of a registered database, for the CLI import, which
/// runs without a server.
///
/// `stack_dir` and `cache_dir` are the folders the server runs with
/// (`--stack-dir`, `--cache-dir`); either one decides. Without them, the
/// folders saved in Settings and the server's and the desktop app's default
/// cache folders are tried, and the first where the database's stack folder
/// exists is used: the server creates that folder for every database it
/// opens.
pub fn find_stack_root(
    storage: Option<&psf_guard_core::db_registry::StorageSettings>,
    database_id: &str,
    stack_dir: Option<&Path>,
    cache_dir: Option<&Path>,
    default_caches: &[PathBuf],
) -> Result<PathBuf, String> {
    let resolve = |default_cache: &Path, fixed_cache: Option<&Path>| {
        let config = psf_guard_core::config::StorageConfig {
            default_cache: default_cache.to_path_buf(),
            cache: fixed_cache.map(Path::to_path_buf),
            stacks: stack_dir.map(Path::to_path_buf),
            calibration: None,
        };
        config.resolve(storage).0.stacks.join(database_id)
    };
    if stack_dir.is_some() || cache_dir.is_some() {
        let cache = cache_dir.unwrap_or_else(|| Path::new("."));
        return Ok(resolve(cache, cache_dir));
    }
    default_caches
        .iter()
        .map(|cache| resolve(cache, None))
        .find(|root| root.is_dir())
        .ok_or_else(|| {
            format!(
                "no stack folder for database {database_id} was found; \
                 pass --stack-dir or --cache-dir as the server runs with"
            )
        })
}

/// A project's WBPP stacks, empty when it has none.
pub fn load_index(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> LatestStackPreviews {
    load_store_index(StackStore::from(ctx), project_id)
}

fn load_store_index(
    store: StackStore<'_>,
    project_id: psf_stacking::ids::ProjectId,
) -> LatestStackPreviews {
    std::fs::read(wbpp_index_path(store.stack_root, project_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        .filter(|index| index.database_id == store.database_id && index.project_id == project_id)
        .unwrap_or_else(|| LatestStackPreviews {
            schema_version: 1,
            database_id: store.database_id.to_string(),
            project_id,
            updated_unix_seconds: 0,
            groups: Vec::new(),
        })
}

/// The target a run's masters belong to, or why there is none.
pub fn run_target(
    conn: &rusqlite::Connection,
    project_id: psf_stacking::ids::ProjectId,
    target_id: Option<psf_stacking::ids::TargetId>,
) -> Result<(psf_stacking::ids::TargetId, String), String> {
    let targets = conn
        .prepare("SELECT Id, name FROM target WHERE projectId = ?1 ORDER BY Id")
        .and_then(|mut statement| {
            statement
                .query_map([project_id], |row| {
                    Ok((
                        row.get::<_, psf_stacking::ids::TargetId>(0)?,
                        row.get::<_, String>(1)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| error.to_string())?;
    match target_id {
        Some(target_id) => targets
            .into_iter()
            .find(|(id, _)| *id == target_id)
            .ok_or_else(|| format!("target {target_id} is not in project {project_id}")),
        None if targets.len() == 1 => Ok(targets.into_iter().next().expect("one target")),
        None => Err(format!(
            "the run covered all {} targets of the project, and WBPP integrates them together",
            targets.len()
        )),
    }
}

/// What one import did.
#[derive(Debug, Clone, Default, Serialize, ts_rs::TS)]
#[ts(rename = "WbppStackImport")]
pub struct WbppImport {
    pub imported: Vec<String>,
    pub skipped: Vec<String>,
    /// Masters already taken in, with their files in place, left as they
    /// were.
    #[serde(default)]
    pub unchanged: Vec<String>,
}

fn job_id_for(path: &Path, metadata: &std::fs::Metadata) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"wbpp-stack-v1\0");
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update(metadata.len().to_le_bytes());
    if let Ok(modified) = metadata.modified()
        && let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH)
    {
        hasher.update(since.as_nanos().to_le_bytes());
    }
    let mut id = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    id
}

static IMPORT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Write one master's FITS and previews into the stack store, unless an
/// earlier import already left both. Returns its channel count.
fn write_master(stack_root: &Path, job_id: &str, master: &Path) -> Result<usize, String> {
    let fits = super::fits_path(stack_root, job_id, 0);
    let preview = super::preview_path(stack_root, job_id, 0);
    let original = super::original_preview_path(stack_root, job_id, 0);
    let source = if fits.is_file() {
        fits.as_path()
    } else {
        master
    };
    let frame =
        psf_studio_core::image_io::open_linear_frame(source).map_err(|error| error.to_string())?;
    if !fits.is_file() {
        let directory = super::stack_dir(stack_root, job_id);
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let temporary = directory.join(format!(
            "group-0.fits.{}.part",
            uuid::Uuid::new_v4().simple()
        ));
        let written = seiza_stacking::write_linear_image_fits_f32(
            &temporary,
            &frame.image,
            &frame.headers,
            &[],
        )
        .map_err(|error| error.to_string())
        .and_then(|()| std::fs::rename(&temporary, &fits).map_err(|error| error.to_string()));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
    }
    if !preview.is_file() || !original.is_file() {
        super::stretch::render_image_previews_atomic(
            &frame.image,
            &super::stretch::default_linear_config(),
            super::stretch::StackStretchSourceTransfer::Linear,
            &preview,
            &original,
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(frame.image.channels)
}

/// Where a WBPP stack keeps its run's log: in the stack's own folder, so it
/// lasts as long as the stack does.
pub fn stored_log_path(stack_root: &Path, job_id: &str) -> PathBuf {
    super::stack_dir(stack_root, job_id).join("wbpp.log")
}

/// Copy a run's log into a stack's folder, unless it is there already.
fn store_log(stack_root: &Path, job_id: &str, log: &[u8]) -> Result<(), String> {
    let path = stored_log_path(stack_root, job_id);
    if path.is_file() {
        return Ok(());
    }
    let directory = super::stack_dir(stack_root, job_id);
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let temporary = directory.join(format!("wbpp.log.{}.part", uuid::Uuid::new_v4().simple()));
    let written = std::fs::write(&temporary, log)
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| error.to_string());
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// Take a finished run's master lights into the project's WBPP stacks. See
/// [`import_master_files`].
pub fn import_masters(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    target: (psf_stacking::ids::TargetId, String),
    output_dir: &Path,
) -> Result<WbppImport, String> {
    let files = psf_guard_import::pixinsight::list_outputs(output_dir)
        .into_iter()
        .filter(|file| file.kind == "master")
        .map(|file| output_dir.join(&file.path))
        .collect::<Vec<_>>();
    let masters = choose_masters(&files);
    if masters.is_empty() {
        return Err("the run wrote no master lights".into());
    }
    import_master_files(
        StackStore::from(ctx),
        project_id,
        target,
        output_dir,
        &masters,
    )
}

/// Take the master lights a folder import matched to a target into that
/// target's WBPP stacks, and record on each plan what happened to it.
pub fn import_planned(
    store: StackStore<'_>,
    plans: &mut [psf_guard_import::commands::import::wbpp_masters::WbppMasterPlan],
) {
    let mut groups: std::collections::BTreeMap<
        (
            psf_stacking::ids::ProjectId,
            psf_stacking::ids::TargetId,
            String,
            String,
        ),
        Vec<usize>,
    > = std::collections::BTreeMap::new();
    for (index, plan) in plans.iter().enumerate() {
        if let (Some(project_id), Some(target_id)) = (plan.project_id, plan.target_id) {
            groups
                .entry((
                    project_id,
                    target_id,
                    plan.target.clone().unwrap_or_default(),
                    plan.output_dir.clone(),
                ))
                .or_default()
                .push(index);
        }
    }
    for ((project_id, target_id, target_name, output_dir), members) in groups {
        let masters = members
            .iter()
            .map(|&index| {
                let plan = &plans[index];
                let name = parse_master_name(&plan.file).unwrap_or_else(|| MasterName {
                    filter: plan.filter.clone(),
                    exposure_seconds: plan.exposure_seconds,
                    drizzle: false,
                    autocrop: false,
                });
                (PathBuf::from(&plan.path), name)
            })
            .collect::<Vec<_>>();
        let result = import_master_files(
            store,
            project_id,
            (target_id, target_name),
            Path::new(&output_dir),
            &masters,
        );
        for index in members {
            let plan = &mut plans[index];
            match &result {
                Ok(outcome) => {
                    plan.added = outcome.imported.contains(&plan.file);
                    plan.unchanged = outcome.unchanged.contains(&plan.file);
                    plan.error = outcome
                        .skipped
                        .iter()
                        .find(|line| line.starts_with(&format!("{}: ", plan.file)))
                        .map(|line| line[plan.file.len() + 2..].to_string());
                }
                Err(error) => plan.error = Some(error.clone()),
            }
        }
    }
}

/// Take master lights into a project's WBPP stacks as stacks of one target.
/// Each becomes a FITS and preview in the stack store, read through PSF
/// Guard's frame reader. A master already taken in for this target, with
/// its files in place, is left as it is. A master that fails is listed as
/// skipped, and the rest still go in. Newer masters for the same target,
/// filter and exposure replace older ones in the index. The output
/// folder's WBPP log, when it has one, is stored with them.
pub fn import_master_files(
    store: StackStore<'_>,
    project_id: psf_stacking::ids::ProjectId,
    (target_id, target_name): (psf_stacking::ids::TargetId, String),
    output_dir: &Path,
    masters: &[(PathBuf, MasterName)],
) -> Result<WbppImport, String> {
    let mut outcome = WbppImport::default();
    let stack_root = store.stack_root;
    let log = psf_guard_import::wbpp_output::read_log(output_dir);
    let log_text = log.as_ref().and_then(|(path, _)| {
        let name = path.file_name()?.to_string_lossy().into_owned();
        Some((name, std::fs::read(path).ok()?))
    });
    // One import at a time: the automatic one and a click can name the same
    // masters, and the index is read, changed, and written whole.
    let _guard = IMPORT_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = chrono::Utc::now().timestamp();
    // The index changes once every master is in the store, so other index
    // writers wait only for that.
    let mut entries = Vec::new();
    let known = load_store_index(store, project_id);
    for (path, name) in masters {
        let label = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) => {
                outcome.skipped.push(format!("{label}: {error}"));
                continue;
            }
        };
        let job_id = job_id_for(path, &metadata);
        let already = known.groups.iter().any(|entry| {
            entry.job_id == job_id
                && entry.group.target_id == psf_stacking::ids::StackTarget::from(target_id)
                && (log_text.is_none()
                    || entry
                        .wbpp
                        .as_ref()
                        .is_some_and(|source| source.log_name.is_some()))
        }) && (log_text.is_none() || stored_log_path(stack_root, &job_id).is_file())
            && super::fits_path(stack_root, &job_id, 0).is_file()
            && super::preview_path(stack_root, &job_id, 0).is_file()
            && super::original_preview_path(stack_root, &job_id, 0).is_file();
        if already {
            outcome.unchanged.push(label);
            continue;
        }
        let revision = format!("wbpp-{}", &job_id[..12]);
        let channels = match write_master(stack_root, &job_id, path) {
            Ok(channels) => channels,
            Err(error) => {
                outcome.skipped.push(format!("{label}: {error}"));
                continue;
            }
        };
        // A stack without its log is still a stack.
        let log_name = log_text.as_ref().and_then(|(name, bytes)| {
            match store_log(stack_root, &job_id, bytes) {
                Ok(()) => Some(name.clone()),
                Err(error) => {
                    tracing::warn!("WBPP log for {label} not stored: {error}");
                    None
                }
            }
        });
        let group = StackGroupStatus {
            index: 0,
            target_id: psf_stacking::ids::StackTarget::from(target_id),
            target_name: target_name.clone(),
            filter_name: name.filter.clone(),
            exposure_group: None,
            state: StackGroupState::Ready,
            phase: "ready".into(),
            total_candidates: 0,
            eligible_frames: 0,
            quality_excluded: 0,
            missing_files: 0,
            calibration_excluded: 0,
            processed_frames: 0,
            accepted_frames: 0,
            rejected_frames: 0,
            reused_frames: 0,
            resume_note: None,
            output_channels: channels,
            sky_orientation: None,
            reference_image_id: None,
            color_calibration: None,
            color_calibration_basis: None,
            color_calibration_outdated: None,
            preview_stretch_version: None,
            preview_revision: None,
            live_preview: None,
            preview_render_failed: None,
            total_exposure_seconds: 0.0,
            preview_url: Some(format!(
                "/api/db/{}/stack-previews/{job_id}/0/preview?v={revision}",
                store.database_id
            )),
            fits_url: Some(format!(
                "/api/db/{}/stack-previews/{job_id}/0/fits?v={revision}",
                store.database_id
            )),
            snr: None,
            snr_url: None,
            final_pass: None,
            calibration_progress: None,
            error: None,
            calibration: psf_stacking::calibration::AppliedCalibration::default(),
            input_images: Vec::new(),
            frames: Vec::new(),
            comet: None,
        };
        let job = StackPreviewJob {
            schema_version: 2,
            job_id: job_id.clone(),
            database_id: store.database_id.to_string(),
            project_id,
            state: StackJobState::Completed,
            accepted_only: false,
            created_unix_seconds: now,
            artifact_revision: revision.clone(),
            cache_version: STACK_PREVIEW_CACHE_VERSION,
            stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
            order: Default::default(),
            scoring: Default::default(),
            method: None,
            groups: vec![group.clone()],
            error: None,
            automatic: false,
            color_defaults: None,
            preparing: None,
            replaced_by: Vec::new(),
        };
        if let Err(error) =
            super::stretch::write_json_atomic(&super::manifest_path(stack_root, &job_id), &job)
        {
            outcome.skipped.push(format!("{label}: {error}"));
            continue;
        }
        let entry = LatestStackPreviewGroup {
            job_id: job_id.clone(),
            artifact_revision: revision,
            accepted_only: false,
            created_unix_seconds: now,
            cache_version: STACK_PREVIEW_CACHE_VERSION,
            order: Default::default(),
            scoring: Default::default(),
            method: None,
            osc: None,
            wbpp: Some(WbppStackSource {
                master_file: label.clone(),
                output_dir: output_dir.display().to_string(),
                exposure_seconds: name.exposure_seconds,
                drizzle: name.drizzle,
                autocrop: name.autocrop,
                imported_unix_seconds: now,
                frames: log
                    .as_ref()
                    .and_then(|(_, log)| log.frames_for(&label))
                    .map(<[String]>::len),
                log_name,
            }),
            group,
        };
        entries.push(entry);
        outcome.imported.push(label);
    }
    super::with_index_lock(stack_root, || {
        let mut index = load_store_index(store, project_id);
        for entry in entries {
            let exposure = |group: &LatestStackPreviewGroup| {
                group
                    .wbpp
                    .as_ref()
                    .and_then(|source| source.exposure_seconds)
            };
            match index.groups.iter_mut().find(|existing| {
                existing.group.target_id == entry.group.target_id
                    && existing.group.filter_name == entry.group.filter_name
                    && exposure(existing) == exposure(&entry)
            }) {
                Some(existing) => *existing = entry,
                None => index.groups.push(entry),
            }
        }
        index.groups.sort_by(|left, right| {
            left.group
                .target_name
                .cmp(&right.group.target_name)
                .then_with(|| left.group.filter_name.cmp(&right.group.filter_name))
        });
        index.updated_unix_seconds = now;
        super::stretch::write_json_atomic(&wbpp_index_path(stack_root, project_id), &index)
    })?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestCatalog;

    #[test]
    fn masters_belong_to_a_target_only_when_the_run_covered_one() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO project(Id,name,profileId,guid) VALUES(1,'One','p','g1'),(2,'Mosaic','p','g2');
             INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
               VALUES(10,'Sh2 86',1,1,1,1,0,0,100,'t10'),
                     (20,'Panel 1',2,1,1,1,0,0,100,'t20'),
                     (21,'Panel 2',2,1,1,1,0,0,100,'t21');",
        )
        .unwrap();
        assert_eq!(
            run_target(&conn, psf_stacking::ids::ProjectId(1), None).unwrap(),
            (psf_stacking::ids::TargetId(10), "Sh2 86".into())
        );
        assert_eq!(
            run_target(
                &conn,
                psf_stacking::ids::ProjectId(2),
                Some(psf_stacking::ids::TargetId(21))
            )
            .unwrap(),
            (psf_stacking::ids::TargetId(21), "Panel 2".into())
        );
        assert!(run_target(&conn, psf_stacking::ids::ProjectId(2), None)
            .unwrap_err()
            .contains("all 2 targets"));
        assert!(run_target(
            &conn,
            psf_stacking::ids::ProjectId(1),
            Some(psf_stacking::ids::TargetId(21))
        )
        .is_err());
    }

    #[test]
    fn an_import_takes_good_masters_skips_a_broken_one_and_repeats_cleanly() {
        let temp = tempfile::tempdir().unwrap();
        let database_path = temp.path().join("scheduler.sqlite");
        let connection = psf_stacking::ts_schema::create_fresh_db(&database_path).unwrap();
        connection
            .execute_batch(
                "INSERT INTO project (Id, profileId, name) VALUES (1, 'default', 'Project');
                 INSERT INTO target (Id, name, active, epochcode, projectId)
                    VALUES (1, 'Target', 1, 0, 1);",
            )
            .unwrap();
        drop(connection);
        let ctx = TestCatalog::new(
            "test".into(),
            "Test".into(),
            database_path.to_string_lossy().into_owned(),
            vec![temp.path().to_string_lossy().into_owned()],
            temp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let run = temp.path().join("run");
        let masters = run.join("master");
        std::fs::create_dir_all(&masters).unwrap();
        let image = seiza_stacking::LinearImage {
            width: 32,
            height: 24,
            channels: 1,
            data: (0..32 * 24).map(|value| value as f32 / 1000.0).collect(),
        };
        seiza_stacking::write_linear_image_fits_f32(
            masters.join("masterLight_BIN-1_32x24_EXPOSURE-60.00s_FILTER-R_mono.fits"),
            &image,
            &[],
            &[],
        )
        .unwrap();
        std::fs::write(
            masters.join("masterLight_BIN-1_32x24_EXPOSURE-60.00s_FILTER-G_mono.fits"),
            b"not a FITS file",
        )
        .unwrap();

        let target = (psf_stacking::ids::TargetId(1), "Target".to_string());
        let first =
            import_masters(&ctx, psf_stacking::ids::ProjectId(1), target.clone(), &run).unwrap();
        assert_eq!(first.imported.len(), 1, "{first:?}");
        assert_eq!(first.skipped.len(), 1, "{first:?}");
        assert!(first.skipped[0].contains("FILTER-G"));

        let index = load_index(&ctx, psf_stacking::ids::ProjectId(1));
        assert_eq!(index.groups.len(), 1);
        let entry = &index.groups[0];
        assert_eq!(entry.group.filter_name, "R");
        assert_eq!(entry.group.output_channels, 1);
        assert_eq!(entry.wbpp.as_ref().unwrap().exposure_seconds, Some(60.0));
        let cache = &ctx.stack_root;
        assert!(super::super::fits_path(cache, &entry.job_id, 0).is_file());
        assert!(super::super::preview_path(cache, &entry.job_id, 0).is_file());

        // A preview lost after the FITS was written comes back on the next
        // import, and the master is not listed twice.
        std::fs::remove_file(super::super::preview_path(cache, &entry.job_id, 0)).unwrap();
        let second = import_masters(&ctx, psf_stacking::ids::ProjectId(1), target, &run).unwrap();
        assert_eq!(second.imported.len(), 1);
        assert!(super::super::preview_path(cache, &entry.job_id, 0).is_file());
        assert_eq!(
            load_index(&ctx, psf_stacking::ids::ProjectId(1))
                .groups
                .len(),
            1
        );
        let leftovers = std::fs::read_dir(super::super::stack_dir(cache, &entry.job_id))
            .unwrap()
            .flatten()
            .filter(|file| file.file_name().to_string_lossy().ends_with(".part"))
            .count();
        assert_eq!(leftovers, 0);

        // With every file in place, the next import leaves it alone.
        let third = import_masters(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            (psf_stacking::ids::TargetId(1), "Target".to_string()),
            &run,
        )
        .unwrap();
        assert!(third.imported.is_empty(), "{third:?}");
        assert_eq!(third.unchanged.len(), 1, "{third:?}");
    }

    #[test]
    fn the_cli_finds_the_stack_folder_the_server_uses() {
        let temp = tempfile::tempdir().unwrap();
        let server_cache = temp.path().join("cache");
        let app_cache = temp.path().join("app");
        let defaults = [server_cache.clone(), app_cache.clone()];
        // No server has opened the database: nothing to add the stacks to.
        assert!(find_stack_root(None, "db-1", None, None, &defaults).is_err());
        // The desktop app's folder holds its stacks.
        std::fs::create_dir_all(app_cache.join("db-1")).unwrap();
        assert_eq!(
            find_stack_root(None, "db-1", None, None, &defaults).unwrap(),
            app_cache.join("db-1")
        );
        // A stack folder chosen in Settings wins over the defaults.
        let chosen = temp.path().join("stacks");
        std::fs::create_dir_all(chosen.join("db-1")).unwrap();
        let settings = psf_guard_core::db_registry::StorageSettings {
            stack_dir: Some(chosen.to_string_lossy().into_owned()),
            ..Default::default()
        };
        assert_eq!(
            find_stack_root(Some(&settings), "db-1", None, None, &defaults).unwrap(),
            chosen.join("db-1")
        );
        // The server's options decide, even before the folder exists.
        let fixed = temp.path().join("fixed");
        assert_eq!(
            find_stack_root(Some(&settings), "db-1", Some(&fixed), None, &defaults).unwrap(),
            fixed.join("db-1")
        );
        assert_eq!(
            find_stack_root(None, "db-1", None, Some(&fixed), &defaults).unwrap(),
            fixed.join("db-1")
        );
    }

    #[test]
    fn a_folder_import_adds_matched_masters_with_the_runs_log() {
        let temp = tempfile::tempdir().unwrap();
        let database_path = temp.path().join("scheduler.sqlite");
        drop(psf_stacking::ts_schema::create_fresh_db(&database_path).unwrap());
        let ctx = TestCatalog::new(
            "test".into(),
            "Test".into(),
            database_path.to_string_lossy().into_owned(),
            vec![temp.path().to_string_lossy().into_owned()],
            temp.path().join("cache").to_string_lossy().into_owned(),
        )
        .unwrap();
        let run = temp.path().join("run");
        std::fs::create_dir_all(run.join("master")).unwrap();
        std::fs::create_dir_all(run.join("logs")).unwrap();
        let master = "masterLight_BIN-1_32x24_EXPOSURE-60.00s_FILTER-R_mono_autocrop.fits";
        seiza_stacking::write_linear_image_fits_f32(
            run.join("master").join(master),
            &seiza_stacking::LinearImage {
                width: 32,
                height: 24,
                channels: 1,
                data: (0..32 * 24).map(|value| value as f32 / 1000.0).collect(),
            },
            &[],
            &[],
        )
        .unwrap();
        std::fs::write(
            run.join("logs").join("20260101000000.log"),
            "[2026-01-01 00:00:00] * Begin integration of Light frames\n\
             [2026-01-01 00:00:00]    [true, \"/w/registered/a_0001_c_r.xisf\", \"\", \"\"],\n\
             [2026-01-01 00:00:00]    [true, \"/w/registered/a_0002_c_r.xisf\", \"\", \"\"],\n\
             [2026-01-01 00:00:00] * Writing master Light frame:\n\
             [2026-01-01 00:00:00] /w/master/masterLight_BIN-1_32x24_EXPOSURE-60.00s_FILTER-R_mono.xisf\n\
             [2026-01-01 00:00:00] * End integration of Light frames\n",
        )
        .unwrap();
        let plan = psf_guard_import::commands::import::wbpp_masters::WbppMasterPlan {
            path: run.join("master").join(master).display().to_string(),
            file: master.into(),
            filter: "R".into(),
            exposure_seconds: Some(60.0),
            output_dir: run.display().to_string(),
            project_id: Some(psf_stacking::ids::ProjectId(3)),
            target_id: Some(psf_stacking::ids::TargetId(7)),
            target: Some("M31".into()),
            ..Default::default()
        };
        let unmatched = psf_guard_import::commands::import::wbpp_masters::WbppMasterPlan {
            reason: Some("no target".into()),
            ..plan.clone()
        };
        let unmatched = psf_guard_import::commands::import::wbpp_masters::WbppMasterPlan {
            project_id: None,
            target_id: None,
            ..unmatched
        };
        let mut plans = vec![plan.clone(), unmatched];
        import_planned(StackStore::from(&ctx as &dyn StackCatalog), &mut plans);
        assert!(plans[0].added, "{:?}", plans[0]);
        assert_eq!(plans[0].error, None);
        assert!(!plans[1].added, "a master with no target is not added");

        let index = load_index(&ctx, psf_stacking::ids::ProjectId(3));
        assert_eq!(index.groups.len(), 1);
        let entry = &index.groups[0];
        assert_eq!(entry.group.target_id, psf_stacking::ids::StackTarget(7));
        assert_eq!(entry.group.target_name, "M31");
        let source = entry.wbpp.as_ref().unwrap();
        assert!(source.autocrop);
        assert_eq!(source.frames, Some(2), "the cropped master's lights");
        assert_eq!(source.log_name.as_deref(), Some("20260101000000.log"));
        let stored = stored_log_path(&ctx.stack_root, &entry.job_id);
        assert!(std::fs::read_to_string(stored)
            .unwrap()
            .contains("a_0002_c_r.xisf"));

        // An automatic import that finds it again leaves it as it is.
        let mut again = vec![plan];
        import_planned(StackStore::from(&ctx as &dyn StackCatalog), &mut again);
        assert!(again[0].unchanged && !again[0].added, "{:?}", again[0]);
    }
}
