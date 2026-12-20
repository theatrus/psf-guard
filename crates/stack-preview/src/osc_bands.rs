//! Channel stacks split from a one-shot-color stack.
//!
//! A color camera's channel builds one three-plane stack. After the build,
//! that stack is split into channel stacks in the stack store: red, green
//! and blue, or the two lines a dual-band filter passes. Each is a stack
//! like a mono channel's, with a FITS, a stretched preview, a manifest and
//! an entry in the project's index of split channels
//! (`osc-project-<id>.json`, beside `latest-project-<id>.json`). Color
//! composition and PSF Studio read them as channel sources next to the
//! stacks of mono filters.
//!
//! What a stack is split into is chosen per filter name, within a project
//! (`osc-modes-project-<id>.json`); a filter with no choice takes the mode
//! its name suggests. See `docs/design/osc-processing.md`.
//!
//! A stack is split as the last step of its build, on the build's thread,
//! and when a person chooses a mode, as a job of its own ([`OscSplits`]):
//! one runner per database, a row in the job line, and Stop.

use super::{
    LatestStackPreviewGroup, LatestStackPreviews, StackGroupState, StackJobState, StackPreviewJob,
    STACK_PREVIEW_CACHE_VERSION,
};
use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogJobs, CatalogWork, Step};
use psf_stacking::concurrency::{ComputePool, Priority, Stop};
use psf_studio_core::color::StackColorRole;
use psf_studio_core::osc::{self, OscMode, OscSplit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The one-shot-color stack a channel stack was split from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct OscBandSource {
    /// The stack it was split from: its job, group and build.
    pub parent_job_id: String,
    pub parent_group_index: usize,
    pub parent_artifact_revision: String,
    /// The filter of that stack's frames, such as `L-eXtreme`.
    pub parent_filter_name: String,
    pub role: StackColorRole,
    pub mode: OscMode,
    /// [`OscSplit::key`] of the split that made it: the mode, the
    /// responses and the versions of the code.
    pub split_key: String,
}

/// What each filter's one-shot-color stacks are split into, for a project.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OscModes {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub database_id: String,
    #[serde(default)]
    pub project_id: psf_stacking::ids::ProjectId,
    /// By filter name, as the frames' FILTER header spells it.
    #[serde(default)]
    pub filters: BTreeMap<String, OscSplit>,
}

impl OscModes {
    /// How stacks of `filter_name` are split: as chosen, or as the name
    /// suggests.
    pub fn split_for(&self, filter_name: &str) -> OscSplit {
        self.filters
            .get(filter_name)
            .cloned()
            .unwrap_or_else(|| OscSplit::for_filter(filter_name))
    }
}

pub(super) fn index_path(stack_root: &Path, project_id: psf_stacking::ids::ProjectId) -> PathBuf {
    psf_stacking::hosted::stacks(stack_root).join(format!("osc-project-{project_id}.json"))
}

fn modes_path(stack_root: &Path, project_id: psf_stacking::ids::ProjectId) -> PathBuf {
    psf_stacking::hosted::stacks(stack_root).join(format!("osc-modes-project-{project_id}.json"))
}

/// A project's choices of mode; empty when it has made none.
pub fn load_modes(ctx: &dyn StackCatalog, project_id: psf_stacking::ids::ProjectId) -> OscModes {
    std::fs::read(modes_path(ctx.catalog().stack_root.as_path(), project_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<OscModes>(&bytes).ok())
        .filter(|modes| {
            modes.database_id == ctx.catalog().id.as_str() && modes.project_id == project_id
        })
        .unwrap_or_default()
}

/// Saves how stacks of `filter_name` are split. A split that is what the
/// name suggests, with the built-in responses, is stored as no choice. A
/// filter the project has no one-shot-color stack for is refused, so the
/// file lists only filters a card shows.
pub fn save_mode(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    filter_name: &str,
    split: OscSplit,
) -> Result<(), String> {
    split
        .line_responses()
        .map_err(|error| format!("{error:#}"))?;
    let has_stack = cards(ctx, project_id)
        .iter()
        .any(|entry| is_color_stack(entry) && entry.group.filter_name == filter_name);
    if !has_stack {
        return Err(format!(
            "This project has no one-shot-color stack with the filter \"{filter_name}\", so no mode was saved."
        ));
    }
    super::with_index_lock(ctx.catalog().stack_root.as_path(), || {
        let mut modes = load_modes(ctx, project_id);
        modes.schema_version = 1;
        modes.database_id = ctx.catalog().id.clone();
        modes.project_id = project_id;
        if split == OscSplit::for_filter(filter_name) {
            modes.filters.remove(filter_name);
        } else {
            modes.filters.insert(filter_name.to_string(), split);
        }
        super::stretch::write_json_atomic(
            &modes_path(ctx.catalog().stack_root.as_path(), project_id),
            &modes,
        )
    })
}

/// A project's index of split channels as it was last written, empty when
/// it has none. [`current_groups`] gives the entries that are still current.
pub fn load_index(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> LatestStackPreviews {
    std::fs::read(index_path(ctx.catalog().stack_root.as_path(), project_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        .filter(|index| {
            index.database_id == ctx.catalog().id.as_str() && index.project_id == project_id
        })
        .unwrap_or_else(|| LatestStackPreviews {
            schema_version: 1,
            database_id: ctx.catalog().id.clone(),
            project_id,
            updated_unix_seconds: 0,
            groups: Vec::new(),
        })
}

/// Whether a card's stack is a one-shot-color stack that can be split.
fn is_color_stack(entry: &LatestStackPreviewGroup) -> bool {
    entry.group.state == StackGroupState::Ready
        && entry.group.output_channels == 3
        && entry.wbpp.is_none()
        && entry.osc.is_none()
}

/// Whether `entry`, a split channel, is of the current build of a card's
/// stack in `stacks` and of the split `modes` now gives its filter.
fn is_current(
    entry: &LatestStackPreviewGroup,
    stacks: &[LatestStackPreviewGroup],
    modes: &OscModes,
) -> bool {
    let Some(source) = &entry.osc else {
        return false;
    };
    stacks.iter().any(|stack| {
        is_color_stack(stack)
            && stack.job_id == source.parent_job_id
            && stack.group.index == source.parent_group_index
            && stack.artifact_revision == source.parent_artifact_revision
            && modes.split_for(&stack.group.filter_name).key() == source.split_key
    })
}

/// The split channels that are channel sources now: those of the current
/// build of each one-shot-color stack among `stacks`, the project's cards,
/// in the mode its filter has now. A channel of an older build or another
/// mode is left out at once, before a new split replaces it.
pub fn current_groups(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    stacks: &[LatestStackPreviewGroup],
) -> Vec<LatestStackPreviewGroup> {
    if !stacks.iter().any(is_color_stack) {
        return Vec::new();
    }
    let modes = load_modes(ctx, project_id);
    let mut groups = load_index(ctx, project_id).groups;
    groups.retain(|entry| is_current(entry, stacks, &modes));
    groups
}

/// A split channel's job id: what tells its files from every other
/// stack's. It is made of the database, the stack it was split from and
/// that stack's build, the split's key and the channel, so a rebuilt stack,
/// another mode or other responses give another id, and the same ones give
/// the same id and the files already written.
fn band_job_id(
    database_id: &str,
    parent: &LatestStackPreviewGroup,
    split_key: &str,
    role: StackColorRole,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"osc-band-v1\0");
    for part in [
        database_id,
        &parent.job_id,
        &parent.group.index.to_string(),
        &parent.artifact_revision,
        split_key,
        osc::filter_of(role),
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    let mut id = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    id
}

/// What one publish did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct OscPublish {
    /// Channel stacks written by this publish.
    pub written: usize,
    /// Channel stacks the index lists after it.
    pub channels: usize,
    /// Stacks that could not be split, each with the reason.
    pub failed: Vec<String>,
    /// Whether a stop ended the publish before every stack was split.
    pub stopped: bool,
}

/// How a publish runs: which stacks it splits, when it stops, and where
/// each split runs. The defaults split every stack, in place.
pub(super) trait SplitRun {
    /// Whether stacks of `filter_name` are split by this publish. A stack it
    /// leaves keeps the channels the index lists for it.
    fn splits(&self, _filter_name: &str) -> bool {
        true
    }

    /// Whether a stop was requested; checked before each stack.
    fn stopped(&self) -> bool {
        false
    }

    /// How many stacks this publish will split.
    fn found(&self, _stacks: usize) {}

    /// Runs `split`, which reads the stack at `stack` and writes its
    /// channels.
    fn split(
        &self,
        _stack: &Path,
        split: &mut (dyn FnMut() -> Result<usize, String> + Send),
    ) -> Result<usize, String> {
        split()
    }

    /// One stack's split ended, written or failed.
    fn done(&self) {}
}

/// A publish of every stack of a project, as a build's last step.
struct WholeProject;

impl SplitRun for WholeProject {}

/// Whether `entry` is a channel split from the card `parent`, of any build
/// or mode.
fn is_split_from(entry: &LatestStackPreviewGroup, parent: &LatestStackPreviewGroup) -> bool {
    entry.osc.as_ref().is_some_and(|source| {
        source.parent_job_id == parent.job_id && source.parent_group_index == parent.group.index
    })
}

static PUBLISH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One channel of `parent`, split by `split`, as an index entry. Its files
/// may not be written yet.
fn band_entry(
    ctx: &dyn StackCatalog,
    parent: &LatestStackPreviewGroup,
    split: &OscSplit,
    role: StackColorRole,
) -> LatestStackPreviewGroup {
    let split_key = split.key();
    let job_id = band_job_id(ctx.catalog().id.as_str(), parent, &split_key, role);
    let revision = format!("osc-{}", &job_id[..12]);
    let mut group = parent.group.clone();
    group.index = 0;
    group.filter_name = osc::filter_of(role).to_string();
    group.output_channels = 1;
    group.phase = "ready".into();
    // The split is of the stack as integrated: what the card's preview was
    // calibrated or stretched with is not the channel's.
    group.color_calibration = None;
    group.color_calibration_basis = None;
    group.color_calibration_outdated = None;
    group.preview_stretch_version = None;
    group.preview_revision = None;
    group.live_preview = None;
    group.preview_render_failed = None;
    group.snr = None;
    group.snr_url = None;
    group.final_pass = None;
    group.calibration_progress = None;
    group.resume_note = None;
    group.frames = Vec::new();
    group.preview_url = Some(format!(
        "/api/db/{}/stack-previews/{job_id}/0/preview?v={revision}",
        ctx.catalog().id.as_str()
    ));
    group.fits_url = Some(format!(
        "/api/db/{}/stack-previews/{job_id}/0/fits?v={revision}",
        ctx.catalog().id.as_str()
    ));
    LatestStackPreviewGroup {
        job_id,
        artifact_revision: revision,
        accepted_only: parent.accepted_only,
        created_unix_seconds: parent.created_unix_seconds,
        cache_version: STACK_PREVIEW_CACHE_VERSION,
        order: parent.order,
        scoring: parent.scoring,
        method: parent.method,
        wbpp: None,
        osc: Some(OscBandSource {
            parent_job_id: parent.job_id.clone(),
            parent_group_index: parent.group.index,
            parent_artifact_revision: parent.artifact_revision.clone(),
            parent_filter_name: parent.group.filter_name.clone(),
            role,
            mode: split.mode,
            split_key,
        }),
        group,
    }
}

/// Whether every file of a split channel is in the store.
fn is_written(stack_root: &Path, job_id: &str) -> bool {
    super::fits_path(stack_root, job_id, 0).is_file()
        && super::preview_path(stack_root, job_id, 0).is_file()
        && super::original_preview_path(stack_root, job_id, 0).is_file()
        && super::manifest_path(stack_root, job_id).is_file()
}

/// Writes one split channel's FITS, previews and manifest, each through a
/// temporary file.
fn write_band(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    entry: &LatestStackPreviewGroup,
    channel: &osc::OscChannel,
    stack_headers: &[(String, seiza_fits::HeaderValue)],
    split: &OscSplit,
) -> Result<(), String> {
    let stack_root = ctx.catalog().stack_root.as_path();
    let job_id = &entry.job_id;
    std::fs::create_dir_all(super::stack_dir(stack_root, job_id))
        .map_err(|error| error.to_string())?;
    osc::write_channel(
        &super::fits_path(stack_root, job_id, 0),
        channel,
        stack_headers,
        split,
    )
    .map_err(|error| format!("{error:#}"))?;
    super::stretch::render_image_previews_atomic(
        &channel.image,
        &super::stretch::default_linear_config(),
        super::stretch::StackStretchSourceTransfer::Linear,
        &super::preview_path(stack_root, job_id, 0),
        &super::original_preview_path(stack_root, job_id, 0),
    )
    .map_err(|error| error.to_string())?;
    let job = StackPreviewJob {
        schema_version: 2,
        job_id: job_id.clone(),
        database_id: ctx.catalog().id.clone(),
        project_id,
        state: StackJobState::Completed,
        accepted_only: entry.accepted_only,
        created_unix_seconds: entry.created_unix_seconds,
        artifact_revision: entry.artifact_revision.clone(),
        cache_version: STACK_PREVIEW_CACHE_VERSION,
        stacking_version: super::SEIZA_STACKING_OUTPUT_VERSION.into(),
        order: entry.order,
        scoring: entry.scoring,
        method: entry.method,
        groups: vec![entry.group.clone()],
        error: None,
        automatic: false,
        color_defaults: None,
        preparing: None,
        replaced_by: Vec::new(),
    };
    // The manifest goes last: a channel with one is whole.
    super::stretch::write_json_atomic(&super::manifest_path(stack_root, job_id), &job)
}

/// The project's cards as last written, for the stacks to split. This
/// reads the index file only, never the catalog.
fn cards(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> Vec<LatestStackPreviewGroup> {
    std::fs::read(super::latest_path(
        ctx.catalog().stack_root.as_path(),
        project_id,
    ))
    .ok()
    .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
    .filter(|latest| {
        latest.database_id == ctx.catalog().id.as_str() && latest.project_id == project_id
    })
    .map(|latest| super::current_latest_stacks(latest).groups)
    .unwrap_or_default()
}

/// Splits each one-shot-color stack of the project's cards into the
/// channels of its filter's mode, and writes the index of them.
///
/// A channel whose files are in the store is not made again, so a publish
/// after nothing changed reads two small files and writes nothing. A stack
/// is read once for all its channels. A stack that cannot be split is
/// listed in the outcome, and the rest are still published. One publish
/// runs at a time.
pub fn publish(ctx: &dyn StackCatalog, project_id: psf_stacking::ids::ProjectId) -> OscPublish {
    publish_with(ctx, project_id, &WholeProject)
}

/// [`publish`], for the stacks `run` chooses. A stack `run` leaves, or one
/// a stop came before, keeps the channels the index lists for it.
pub(super) fn publish_with(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    run: &dyn SplitRun,
) -> OscPublish {
    let _guard = PUBLISH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stack_root = ctx.catalog().stack_root.as_path();
    let mut outcome = OscPublish::default();
    let stacks: Vec<LatestStackPreviewGroup> = cards(ctx, project_id)
        .into_iter()
        .filter(is_color_stack)
        .collect();
    let before = load_index(ctx, project_id);
    if stacks.is_empty() && before.groups.is_empty() {
        return outcome;
    }
    let modes = load_modes(ctx, project_id);
    let plans: Vec<(
        &LatestStackPreviewGroup,
        OscSplit,
        Vec<LatestStackPreviewGroup>,
    )> = stacks
        .iter()
        .map(|parent| {
            let split = modes.split_for(&parent.group.filter_name);
            let wanted = split
                .mode
                .roles()
                .iter()
                .map(|&role| band_entry(ctx, parent, &split, role))
                .collect();
            (parent, split, wanted)
        })
        .collect();
    let missing = |wanted: &[LatestStackPreviewGroup]| {
        wanted
            .iter()
            .any(|entry| !is_written(stack_root, &entry.job_id))
    };
    run.found(
        plans
            .iter()
            .filter(|(parent, _, wanted)| run.splits(&parent.group.filter_name) && missing(wanted))
            .count(),
    );
    let mut entries = Vec::new();
    for (parent, split, wanted) in plans {
        if missing(&wanted) {
            let chosen = run.splits(&parent.group.filter_name);
            if !chosen || run.stopped() {
                outcome.stopped |= chosen;
                entries.extend(
                    before
                        .groups
                        .iter()
                        .filter(|entry| is_split_from(entry, parent))
                        .cloned(),
                );
                continue;
            }
            let path = super::fits_path(stack_root, &parent.job_id, parent.group.index);
            let written = run.split(&path, &mut || -> Result<usize, String> {
                let frame = osc::open_stack(&path).map_err(|error| format!("{error:#}"))?;
                let (channels, _) =
                    osc::split_stack(&frame.image, &split).map_err(|error| format!("{error:#}"))?;
                let mut written = 0;
                for (entry, channel) in wanted.iter().zip(&channels) {
                    if !is_written(stack_root, &entry.job_id) {
                        write_band(ctx, project_id, entry, channel, &frame.headers, &split)?;
                        written += 1;
                    }
                }
                Ok(written)
            });
            run.done();
            match written {
                Ok(written) => outcome.written += written,
                Err(error) => {
                    outcome.failed.push(format!(
                        "{} {}: {error}",
                        parent.group.target_name, parent.group.filter_name
                    ));
                    continue;
                }
            }
        }
        entries.extend(wanted);
    }
    outcome.channels = entries.len();
    let same = entries.len() == before.groups.len()
        && entries.iter().zip(&before.groups).all(|(new, old)| {
            new.job_id == old.job_id && new.artifact_revision == old.artifact_revision
        });
    if same {
        return outcome;
    }
    let index = LatestStackPreviews {
        schema_version: 1,
        database_id: ctx.catalog().id.clone(),
        project_id,
        updated_unix_seconds: chrono::Utc::now().timestamp(),
        groups: entries,
    };
    let stored = super::with_index_lock(stack_root, || {
        super::stretch::write_json_atomic(&index_path(stack_root, project_id), &index)
    });
    if let Err(error) = stored {
        outcome
            .failed
            .push(format!("the index of split channels: {error}"));
    }
    outcome
}

/// One filter of a project's one-shot-color stacks, with what its stacks
/// are split into.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct OscFilterMode {
    pub filter_name: String,
    /// The saved mode. The server splits in this mode whether or not the
    /// last split ended well.
    pub mode: OscMode,
    /// The mode the filter's name suggests.
    pub suggested_mode: OscMode,
    /// Whether the split uses responses of its own, in place of the
    /// built-in ones.
    pub own_responses: bool,
    /// The split of this filter's stacks that waits, runs or failed. `None`
    /// when no split is pending and the last one did not fail.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub split: Option<OscSplitStatus>,
}

/// A project's one-shot-color filters and the channel stacks split from
/// their stacks.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct OscChannels {
    pub filters: Vec<OscFilterMode>,
    /// The channel stacks that are channel sources now.
    pub channels: Vec<LatestStackPreviewGroup>,
}

/// What `GET …/stack-previews/osc` answers with, from `stacks`, the
/// project's cards, when no split is pending.
#[cfg(test)]
pub fn view(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    stacks: &[LatestStackPreviewGroup],
) -> OscChannels {
    view_with(
        ctx,
        project_id,
        stacks,
        &OscSplitLine::<crate::test_host::TestHost>::default(),
    )
}

/// [`view`], with each filter's pending or failed split from `line`.
pub(super) fn view_with<S: StackHost>(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    stacks: &[LatestStackPreviewGroup],
    line: &OscSplitLine<S>,
) -> OscChannels {
    let modes = load_modes(ctx, project_id);
    let mut names: Vec<&str> = stacks
        .iter()
        .filter(|entry| is_color_stack(entry))
        .map(|entry| entry.group.filter_name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut channels = current_groups(ctx, project_id, stacks);
    for entry in &mut channels {
        entry.group.strip_for_client();
    }
    let jobs = line.of_project(ctx.catalog().id.as_str(), project_id);
    let publishing = line.is_publishing(ctx.catalog().id.as_str(), project_id);
    let filters = names
        .into_iter()
        .map(|name| {
            let split = modes.split_for(name);
            // A filter with a stack that has no current channel.
            let unsplit = stacks.iter().any(|stack| {
                is_color_stack(stack)
                    && stack.group.filter_name == name
                    && !channels.iter().any(|entry| is_split_from(entry, stack))
            });
            let job = jobs.iter().find(|job| job.filter_name == name);
            let pending = job
                .filter(|job| job.state != OscSplitState::Failed)
                .cloned()
                // A build that is publishing its cards splits its stacks
                // next: the page reads again until that ends.
                .or_else(|| publishing.then(|| OscSplitStatus::after_build(ctx, project_id, name)))
                // A failure is shown until the filter's stacks are split.
                .or_else(|| job.filter(|_| unsplit).cloned());
            OscFilterMode {
                filter_name: name.to_string(),
                mode: split.mode,
                suggested_mode: OscMode::for_filter(name),
                own_responses: split.responses.is_some(),
                split: pending,
            }
        })
        .collect();
    OscChannels { filters, channels }
}

/// Where a split of one filter's stacks stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum OscSplitState {
    /// Another split of this database runs first.
    Queued,
    Running,
    /// The last split of the filter failed; `error` gives the reason.
    Failed,
}

/// The split of one filter's stacks in a project: the job a chosen mode
/// started, or the last step of a build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
pub struct OscSplitStatus {
    /// The job's id, which Stop takes (`POST /api/stack-activity/{id}/cancel`).
    /// `None` for the split a build runs as its last step.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub job_id: Option<String>,
    pub database_id: String,
    pub project_id: psf_stacking::ids::ProjectId,
    pub filter_name: String,
    pub state: OscSplitState,
    /// Stacks split or failed so far, of `stacks_total`, the stacks this
    /// split found without channel files.
    pub stacks_done: usize,
    pub stacks_total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

impl OscSplitStatus {
    fn queued(request: &SplitRequest) -> Self {
        Self {
            job_id: Some(request.job_id.clone()),
            database_id: request.ctx.catalog().id.clone(),
            project_id: request.project_id,
            filter_name: request.filter_name.clone(),
            state: OscSplitState::Queued,
            stacks_done: 0,
            stacks_total: 0,
            error: None,
        }
    }

    fn after_build(
        ctx: &dyn StackCatalog,
        project_id: psf_stacking::ids::ProjectId,
        filter_name: &str,
    ) -> Self {
        Self {
            job_id: None,
            database_id: ctx.catalog().id.clone(),
            project_id,
            filter_name: filter_name.to_string(),
            state: OscSplitState::Running,
            stacks_done: 0,
            stacks_total: 0,
            error: None,
        }
    }
}

/// The id of the split of one filter's stacks in a project. The same
/// filter chosen twice is one job, so the second request joins the first.
fn split_job_id(
    database_id: &str,
    project_id: psf_stacking::ids::ProjectId,
    filter_name: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"osc-split-v1\0");
    hasher.update(database_id.as_bytes());
    hasher.update([0]);
    hasher.update(project_id.to_le_bytes());
    hasher.update(filter_name.as_bytes());
    let mut id = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    id
}

/// What server shutdown and background jobs show while they wait for a
/// split.
const WAITED_FOR: &str = "a one-shot-color channel split";

/// One filter's stacks to split, until the runner takes it.
pub(super) struct SplitRequest {
    job_id: String,
    ctx: Arc<dyn StackCatalog>,
    project_id: psf_stacking::ids::ProjectId,
    filter_name: String,
}

/// One database's splits to run, in the order they were asked for.
#[derive(Default)]
pub(super) struct SplitQueue {
    pending: VecDeque<SplitRequest>,
    /// The job id of the split that runs now.
    running: Option<String>,
}

/// Each split of a database that waits, runs or failed, in the order they
/// were asked for.
#[derive(Debug, Default, Clone)]
pub(super) struct SplitStatuses {
    splits: Vec<OscSplitStatus>,
}

impl SplitStatuses {
    fn of(&mut self, job_id: &str) -> Option<&mut OscSplitStatus> {
        self.splits
            .iter_mut()
            .find(|split| split.job_id.as_deref() == Some(job_id))
    }

    fn remove(&mut self, job_id: &str) {
        self.splits
            .retain(|split| split.job_id.as_deref() != Some(job_id));
    }
}

/// The splits a person started by choosing a mode: one runner per database,
/// one filter's stacks at a time.
pub(super) struct OscSplits<S>(std::marker::PhantomData<fn() -> S>);

impl<S: StackHost> CatalogWork for OscSplits<S> {
    type Host = S;
    type Queue = SplitQueue;
    type Status = SplitStatuses;
    type Item = SplitRequest;
    const RUNNER: &'static str = "osc-split";
    /// A stop ends the split before its next stack.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some(WAITED_FOR);

    fn next(_: &S, _: &str, queue: &mut SplitQueue, _: Instant) -> Step<SplitRequest> {
        match queue.pending.pop_front() {
            Some(request) => {
                queue.running = Some(request.job_id.clone());
                Step::Run(request)
            }
            None => {
                queue.running = None;
                Step::Exit
            }
        }
    }

    fn run(state: &Arc<S>, _: &str, job: &CatalogJob<Self>, request: SplitRequest, stop: &Stop) {
        run_split(state, job, &request, stop);
    }

    fn has_work(queue: &SplitQueue) -> bool {
        !queue.pending.is_empty()
    }

    fn runner_failed(queue: &mut SplitQueue, status: &mut SplitStatuses) {
        queue.pending.clear();
        queue.running = None;
        for split in &mut status.splits {
            if split.state != OscSplitState::Failed {
                split.state = OscSplitState::Failed;
                split.error = Some(
                    "The split stopped unexpectedly. The mode is saved; split the stack again."
                        .into(),
                );
            }
        }
    }
}

/// A job's publish: the stacks of the request's filter, each split on
/// leased workers, with its progress in the job's status.
struct JobRun<'a, S: StackHost> {
    state: &'a S,
    job: &'a CatalogJob<OscSplits<S>>,
    request: &'a SplitRequest,
    stop: &'a Stop,
}

impl<S: StackHost> JobRun<'_, S> {
    fn update(&self, edit: impl FnOnce(&mut OscSplitStatus)) {
        self.job.update(|status| {
            if let Some(split) = status.of(&self.request.job_id) {
                edit(split);
            }
        });
    }
}

impl<S: StackHost> SplitRun for JobRun<'_, S> {
    fn splits(&self, filter_name: &str) -> bool {
        filter_name == self.request.filter_name
    }

    fn stopped(&self) -> bool {
        self.stop.requested() || self.state.shutdown().is_stopping()
    }

    fn found(&self, stacks: usize) {
        self.update(|split| split.stacks_total = stacks);
    }

    fn split(
        &self,
        stack: &Path,
        split: &mut (dyn FnMut() -> Result<usize, String> + Send),
    ) -> Result<usize, String> {
        // Leased for this stack alone.
        let budget = psf_stacking::concurrency::plan_workers(
            None,
            &self.state.worker_policy(),
            Priority::Interactive,
            psf_stacking::concurrency::probe_frame_pixels(stack),
        );
        let lease = self
            .state
            .lease_workers(Priority::Interactive, budget.workers);
        ComputePool::take("osc-split", lease.workers)
            .map_err(|error| error.to_string())?
            .install(split)
    }

    fn done(&self) {
        self.update(|split| split.stacks_done += 1);
    }
}

/// Split the stacks of one filter, as a person's work, and record how it
/// ended: a failure stays in the status for the card to show, and a split
/// that ended well or was stopped leaves it.
fn run_split<S: StackHost>(
    state: &Arc<S>,
    job: &CatalogJob<OscSplits<S>>,
    request: &SplitRequest,
    stop: &Stop,
) {
    let _person = state.begin_named_interactive_job(WAITED_FOR);
    let run = JobRun {
        state: state.as_ref(),
        job,
        request,
        stop,
    };
    run.update(|split| {
        split.state = OscSplitState::Running;
        split.stacks_done = 0;
        split.stacks_total = 0;
        split.error = None;
    });
    let outcome = publish_with(&request.ctx, request.project_id, &run);
    for failure in &outcome.failed {
        tracing::warn!(
            project_id = %request.project_id,
            "Could not split a one-shot-color stack into channels: {failure}"
        );
    }
    // Under the queue's lock, so a request for the same filter either sees
    // this split running or finds its status as this leaves it.
    let mut queue = job.queue();
    queue.running = None;
    let again = queue
        .pending
        .iter()
        .any(|pending| pending.job_id == request.job_id);
    job.update(|status| {
        if again {
            // The mode changed while this split ran: the next one is queued.
            if let Some(split) = status.of(&request.job_id) {
                *split = OscSplitStatus::queued(request);
            }
        } else if let Some(failure) = outcome.failed.first() {
            if let Some(split) = status.of(&request.job_id) {
                split.state = OscSplitState::Failed;
                split.error = Some(format!(
                    "PSF Guard saved the mode but could not split a stack: {failure}"
                ));
            }
        } else {
            status.remove(&request.job_id);
        }
    });
}

/// The split jobs of every database, and the projects whose build is
/// publishing its cards, which splits their stacks as its last step.
pub(super) struct OscSplitLine<S: StackHost> {
    catalogs: CatalogJobs<OscSplits<S>>,
    /// By database and project, how many builds are publishing.
    publishing: Mutex<HashMap<(String, psf_stacking::ids::ProjectId), usize>>,
}

impl<S: StackHost> Default for OscSplitLine<S> {
    fn default() -> Self {
        Self {
            catalogs: Default::default(),
            publishing: Default::default(),
        }
    }
}

/// Marks a project as publishing a build's cards until dropped.
pub(super) struct Publishing<'a, S: StackHost> {
    line: &'a OscSplitLine<S>,
    key: (String, psf_stacking::ids::ProjectId),
}

impl<S: StackHost> Drop for Publishing<'_, S> {
    fn drop(&mut self) {
        let mut publishing = self.line.publishing();
        if let Some(count) = publishing.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                publishing.remove(&self.key);
            }
        }
    }
}

impl<S: StackHost> OscSplitLine<S> {
    fn publishing(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<(String, psf_stacking::ids::ProjectId), usize>> {
        self.publishing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Mark the project as publishing a build's cards, for as long as the
    /// result lives.
    pub(super) fn begin_publishing(
        &self,
        database_id: &str,
        project_id: psf_stacking::ids::ProjectId,
    ) -> Publishing<'_, S> {
        let key = (database_id.to_string(), project_id);
        *self.publishing().entry(key.clone()).or_default() += 1;
        Publishing { line: self, key }
    }

    fn is_publishing(&self, database_id: &str, project_id: psf_stacking::ids::ProjectId) -> bool {
        self.publishing()
            .contains_key(&(database_id.to_string(), project_id))
    }

    /// Queue the split of the project's stacks of `filter_name`, and see
    /// that the database's runner runs it. A split of that filter that
    /// already waits is joined; one that runs is followed by another, which
    /// reads the mode saved since. Nothing is read or split here. Returns
    /// the job's id.
    pub(super) fn start(
        &self,
        state: &Arc<S>,
        ctx: &Arc<dyn StackCatalog>,
        project_id: psf_stacking::ids::ProjectId,
        filter_name: &str,
    ) -> String {
        let job_id = split_job_id(ctx.catalog().id.as_str(), project_id, filter_name);
        let job = self.catalogs.job(ctx.catalog().id.as_str());
        self.catalogs
            .request(state, ctx.catalog().id.as_str(), |queue| {
                if queue.pending.iter().any(|pending| pending.job_id == job_id) {
                    return;
                }
                let request = SplitRequest {
                    job_id: job_id.clone(),
                    ctx: Arc::clone(ctx),
                    project_id,
                    filter_name: filter_name.to_string(),
                };
                let running = queue.running.as_deref() == Some(job_id.as_str());
                job.update(|status| {
                    // A running split keeps its progress; a failure is replaced.
                    if !running {
                        status.remove(&job_id);
                        status.splits.push(OscSplitStatus::queued(&request));
                    }
                });
                queue.pending.push_back(request);
            });
        job_id
    }

    /// Stop the split `job_id`: one that waits leaves the line, and one
    /// that runs ends before its next stack, keeping the channels written.
    /// False when no such split waits or runs.
    pub(super) fn stop(&self, job_id: &str) -> bool {
        for catalog in self.catalogs.catalogs() {
            let Some(job) = self.catalogs.existing(&catalog) else {
                continue;
            };
            let mut found = false;
            job.stop_if(|queue| {
                let waiting = queue.pending.len();
                queue.pending.retain(|pending| pending.job_id != job_id);
                let waited = queue.pending.len() != waiting;
                let running = queue.running.as_deref() == Some(job_id);
                found = waited || running;
                if waited && !running {
                    job.update(|status| status.remove(job_id));
                }
                running
            });
            if found {
                return true;
            }
        }
        false
    }

    /// The splits of one project that wait, run or failed.
    fn of_project(
        &self,
        database_id: &str,
        project_id: psf_stacking::ids::ProjectId,
    ) -> Vec<OscSplitStatus> {
        self.catalogs
            .existing(database_id)
            .map(|job| job.status().splits)
            .unwrap_or_default()
            .into_iter()
            .filter(|split| split.project_id == project_id)
            .collect()
    }

    /// The splits that run and have found a stack to split, for the job
    /// line. A split whose channel files are all in the store ends in a
    /// moment and gets no row.
    pub(super) fn under_way(&self) -> Vec<OscSplitStatus> {
        let mut splits: Vec<OscSplitStatus> = self
            .catalogs
            .catalogs()
            .iter()
            .filter_map(|catalog| self.catalogs.existing(catalog))
            .flat_map(|job| job.status().splits)
            .filter(|split| split.state == OscSplitState::Running && split.stacks_total > 0)
            .collect();
        splits.sort_by(|a, b| a.job_id.cmp(&b.job_id));
        splits
    }

    /// Whether a database has no split waiting or running.
    #[cfg(test)]
    fn is_idle(&self, database_id: &str) -> bool {
        self.catalogs.existing(database_id).is_none_or(|job| {
            let queue = job.queue();
            !queue.has_runner() && queue.pending.is_empty()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        StackGroupStatus, StackInputImage, StackScoringSettings, StackSkyOrientation,
    };
    use super::*;
    use crate::test_host::TestCatalog;
    use crate::test_host::TestHost;
    use axum::extract::{Path as RoutePath, State};
    use axum::http::StatusCode;
    use axum::Json;
    use std::time::Duration;

    /// A card of project 1 for a one-shot-color stack through
    /// `filter_name`, with a three-plane FITS in the store.
    fn color_stack(stack_root: &Path, filter_name: &str, fill: char) -> LatestStackPreviewGroup {
        let job_id: String = std::iter::repeat_n(fill, 64).collect();
        // A slope with noise: the dual-band split weights each plane by
        // its noise.
        let mut state = 0x2545_f491_u32 + fill as u32;
        let data = (0..64 * 48 * 3)
            .map(|at| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                400.0 + (at % 64) as f32 * 3.0 + (state % 1000) as f32 / 100.0
            })
            .collect();
        let image = seiza_stacking::LinearImage::new(64, 48, 3, data).unwrap();
        let path = super::super::fits_path(stack_root, &job_id, 0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        seiza_stacking::write_linear_image_fits_f32(&path, &image, &[], &[]).unwrap();
        LatestStackPreviewGroup {
            job_id,
            artifact_revision: "rev-1".into(),
            accepted_only: false,
            created_unix_seconds: 100,
            cache_version: STACK_PREVIEW_CACHE_VERSION,
            order: Default::default(),
            scoring: StackScoringSettings::default(),
            method: Default::default(),
            wbpp: None,
            osc: None,
            group: StackGroupStatus {
                comet: None,
                index: 0,
                target_id: psf_stacking::ids::StackTarget(7),
                target_name: "NGC 2238".into(),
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
                output_channels: 3,
                sky_orientation: Some(StackSkyOrientation::source_frame(64, 48, "test")),
                reference_image_id: Some(psf_stacking::ids::ImageId(1)),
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
                    image_id: psf_stacking::ids::ImageId(1),
                    grading_status: 1,
                }],
                frames: Vec::new(),
            },
        }
    }

    /// A server and a database whose project 1 has two one-shot-color
    /// stacks: one through an L-eXtreme and one through no filter.
    fn fixture() -> (
        tempfile::TempDir,
        Arc<TestHost>,
        Arc<TestCatalog>,
        Vec<LatestStackPreviewGroup>,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        // A catalog with project 1, whose exposures are not split into
        // groups, so its cards are current as written.
        let catalog = rusqlite::Connection::open_in_memory().unwrap();
        catalog
            .execute_batch(
                "CREATE TABLE project(Id INTEGER PRIMARY KEY,guid TEXT);
                 INSERT INTO project VALUES(1,'project-one');
                 CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,projectid INTEGER,
                    targetid INTEGER,filtername TEXT,metadata TEXT);
                 CREATE TABLE psf_guard_project_processing (
                    project_key TEXT PRIMARY KEY,
                    split_exposure_groups INTEGER NOT NULL CHECK(split_exposure_groups IN (0,1)),
                    split_chosen INTEGER);
                 INSERT INTO psf_guard_project_processing VALUES ('guid:project-one', 0, 1);",
            )
            .unwrap();
        let mut ctx = TestCatalog::new_for_test(catalog);
        ctx.stack_root = temp.path().to_path_buf();
        let cards = vec![
            color_stack(&ctx.stack_root, "L-eXtreme", 'a'),
            color_stack(&ctx.stack_root, "OSC", 'b'),
        ];
        let latest = LatestStackPreviews {
            schema_version: 2,
            database_id: ctx.id.clone(),
            project_id: psf_stacking::ids::ProjectId(1),
            updated_unix_seconds: 1,
            groups: cards.clone(),
        };
        super::super::stretch::write_json_atomic(
            &super::super::latest_path(&ctx.stack_root, psf_stacking::ids::ProjectId(1)),
            &latest,
        )
        .unwrap();
        (temp, state, Arc::new(ctx), cards)
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "timed out waiting until {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn channel_filters(ctx: &TestCatalog, cards: &[LatestStackPreviewGroup]) -> Vec<String> {
        current_groups(ctx, psf_stacking::ids::ProjectId(1), cards)
            .into_iter()
            .map(|entry| {
                format!(
                    "{} from {}",
                    entry.group.filter_name,
                    entry.osc.unwrap().parent_filter_name
                )
            })
            .collect()
    }

    /// The split a chosen mode starts runs as a job, off the caller's
    /// thread, and splits the stacks of that filter only.
    #[test]
    fn a_split_job_splits_the_stacks_of_its_filter_and_no_other() {
        let (_temp, state, ctx, cards) = fixture();
        let line = &state.stack_previews().osc_splits;
        save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
            OscSplit::of(OscMode::Rgb),
        )
        .unwrap();

        let job_id = line.start(
            &state,
            &ctx.stack_catalog(),
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
        );

        assert_eq!(job_id.len(), 64);
        wait_until("the split ends", || line.is_idle(&ctx.id));
        assert_eq!(
            channel_filters(&ctx, &cards),
            ["R from L-eXtreme", "G from L-eXtreme", "B from L-eXtreme"]
        );
        // A split that ended well leaves no status and no row.
        assert!(line
            .of_project(&ctx.id, psf_stacking::ids::ProjectId(1))
            .is_empty());
        assert!(line.under_way().is_empty());
        let view = view_with(&ctx, psf_stacking::ids::ProjectId(1), &cards, line);
        assert!(view.filters.iter().all(|filter| filter.split.is_none()));
        // The other filter's stack is split by its own request, or by the
        // next build, and the first filter's channels stay listed.
        let whole = publish(&ctx, psf_stacking::ids::ProjectId(1));
        assert_eq!((whole.written, whole.channels), (3, 6), "{whole:?}");
    }

    /// While a split waits or runs, the view shows the saved mode and the
    /// split's state; Stop ends a running split before its next stack and
    /// removes a waiting one.
    #[test]
    fn a_split_is_followed_in_the_view_and_stop_ends_it() {
        let (_temp, state, ctx, cards) = fixture();
        let line = &state.stack_previews().osc_splits;
        save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
            OscSplit::of(OscMode::Rgb),
        )
        .unwrap();
        let split_of = |name: &str| {
            view_with(&ctx, psf_stacking::ids::ProjectId(1), &cards, line)
                .filters
                .into_iter()
                .find(|filter| filter.filter_name == name)
                .unwrap()
        };
        // Another publish holds the turn, as a build's last step does.
        let turn = PUBLISH_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let first = line.start(
            &state,
            &ctx.stack_catalog(),
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
        );
        wait_until("the first split runs", || {
            split_of("L-eXtreme").split.map(|split| split.state) == Some(OscSplitState::Running)
        });
        let second = line.start(
            &state,
            &ctx.stack_catalog(),
            psf_stacking::ids::ProjectId(1),
            "OSC",
        );
        // The same filter asked for again joins the split that waits.
        assert_eq!(
            line.start(
                &state,
                &ctx.stack_catalog(),
                psf_stacking::ids::ProjectId(1),
                "OSC"
            ),
            second
        );

        let shown = split_of("L-eXtreme");
        assert_eq!(shown.mode, OscMode::Rgb, "the saved mode");
        assert_eq!(shown.split.unwrap().job_id.as_deref(), Some(first.as_str()));
        assert_eq!(
            split_of("OSC").split.map(|split| split.state),
            Some(OscSplitState::Queued)
        );

        assert!(line.stop(&second), "a waiting split leaves the line");
        assert!(split_of("OSC").split.is_none());
        assert!(line.stop(&first), "a running split is asked to stop");
        assert!(!line.stop(&"0".repeat(64)), "no such split");
        drop(turn);
        wait_until("the stopped split ends", || line.is_idle(&ctx.id));

        assert!(
            channel_filters(&ctx, &cards).is_empty(),
            "nothing was split"
        );
        assert!(line
            .of_project(&ctx.id, psf_stacking::ids::ProjectId(1))
            .is_empty());
    }

    /// A split that fails keeps its error for the card, beside the saved
    /// mode, until the filter is split again.
    #[test]
    fn a_failed_split_is_shown_with_the_saved_mode_until_the_next_split() {
        let (_temp, state, ctx, cards) = fixture();
        let line = &state.stack_previews().osc_splits;
        save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
            OscSplit::of(OscMode::Rgb),
        )
        .unwrap();
        let stack = super::super::fits_path(&ctx.stack_root, &cards[0].job_id, 0);
        let kept = stack.with_extension("kept");
        std::fs::rename(&stack, &kept).unwrap();

        line.start(
            &state,
            &ctx.stack_catalog(),
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
        );
        wait_until("the split ends", || line.is_idle(&ctx.id));

        let view = view_with(&ctx, psf_stacking::ids::ProjectId(1), &cards, line);
        let filter = &view.filters[0];
        assert_eq!(
            (filter.filter_name.as_str(), filter.mode),
            ("L-eXtreme", OscMode::Rgb)
        );
        let failed = filter.split.clone().unwrap();
        assert_eq!(failed.state, OscSplitState::Failed);
        let error = failed.error.unwrap();
        assert!(
            error.starts_with(
                "PSF Guard saved the mode but could not split a stack: NGC 2238 L-eXtreme"
            ),
            "{error}"
        );
        assert!(line.under_way().is_empty(), "a failed split has no row");

        // The file is back: the next split replaces the failure.
        std::fs::rename(&kept, &stack).unwrap();
        line.start(
            &state,
            &ctx.stack_catalog(),
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
        );
        wait_until("the second split ends", || line.is_idle(&ctx.id));
        assert!(
            view_with(&ctx, psf_stacking::ids::ProjectId(1), &cards, line).filters[0]
                .split
                .is_none()
        );
        assert_eq!(channel_filters(&ctx, &cards).len(), 3);
    }

    /// While a build publishes its cards, every filter reads as being
    /// split, so a page that read too early reads again.
    #[test]
    fn a_publishing_build_reads_as_a_running_split() {
        let (_temp, state, ctx, cards) = fixture();
        let line = &state.stack_previews().osc_splits;
        let publishing = line.begin_publishing(&ctx.id, psf_stacking::ids::ProjectId(1));
        let view = view_with(&ctx, psf_stacking::ids::ProjectId(1), &cards, line);
        assert_eq!(view.filters.len(), 2);
        for filter in &view.filters {
            let split = filter.split.as_ref().unwrap();
            assert_eq!(
                (split.state, &split.job_id),
                (OscSplitState::Running, &None)
            );
        }
        // Another project's page is not told to wait.
        assert!(!line.is_publishing(&ctx.id, psf_stacking::ids::ProjectId(2)));
        drop(publishing);
        let view = view_with(&ctx, psf_stacking::ids::ProjectId(1), &cards, line);
        assert!(view.filters.iter().all(|filter| filter.split.is_none()));
    }

    /// A stop before a stack's turn leaves the channels the index lists.
    #[test]
    fn a_stopped_publish_keeps_what_the_index_lists() {
        struct Stopped;
        impl SplitRun for Stopped {
            fn stopped(&self) -> bool {
                true
            }
        }
        let (_temp, _state, ctx, cards) = fixture();
        let first = publish(&ctx, psf_stacking::ids::ProjectId(1));
        assert_eq!((first.written, first.channels), (5, 5), "{first:?}");
        // Another mode for one filter: its channels are of the old mode
        // until its split runs.
        save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
            OscSplit::of(OscMode::Rgb),
        )
        .unwrap();

        let stopped = publish_with(&ctx, psf_stacking::ids::ProjectId(1), &Stopped);

        assert!(stopped.stopped);
        assert_eq!((stopped.written, stopped.channels), (0, 5), "{stopped:?}");
        assert_eq!(
            load_index(&ctx, psf_stacking::ids::ProjectId(1))
                .groups
                .len(),
            5
        );
        assert_eq!(channel_filters(&ctx, &cards).len(), 3, "the OSC stack's");
    }

    /// A mode is saved only for a filter one of the project's cards shows.
    #[test]
    fn a_mode_for_a_filter_the_project_has_no_color_stack_for_is_refused() {
        let (_temp, _state, ctx, _cards) = fixture();
        let error = save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            "L-Ultimate",
            OscSplit::of(OscMode::HaOiii),
        )
        .unwrap_err();
        assert_eq!(
            error,
            "This project has no one-shot-color stack with the filter \"L-Ultimate\", so no mode was saved."
        );
        // Another project has no such stack either.
        assert!(save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(2),
            "L-eXtreme",
            OscSplit::of(OscMode::Rgb)
        )
        .is_err());
        assert!(!modes_path(&ctx.stack_root, psf_stacking::ids::ProjectId(1)).exists());
        assert!(!modes_path(&ctx.stack_root, psf_stacking::ids::ProjectId(2)).exists());
        save_mode(
            &ctx,
            psf_stacking::ids::ProjectId(1),
            "L-eXtreme",
            OscSplit::of(OscMode::Rgb),
        )
        .unwrap();
        assert_eq!(
            load_modes(&ctx, psf_stacking::ids::ProjectId(1))
                .filters
                .len(),
            1
        );
    }

    /// The route saves the mode, queues the split and answers at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_modes_route_answers_202_and_refuses_an_unknown_filter() {
        use crate::catalog::RouteCatalog;
        use psf_guard_api::error::AppError;
        let (_temp, state, ctx, cards) = fixture();
        let request = |filter: &str| {
            Json(super::super::SetOscModeRequest {
                filter_name: filter.into(),
                mode: OscMode::Rgb,
                responses: None,
            })
        };
        // The split cannot start until the test lets go of the turn, so the
        // answer cannot have waited for it. Another thread holds the turn
        // until `turn` is dropped.
        let (turn, released) = std::sync::mpsc::channel::<()>();
        let (held, is_held) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _turn = PUBLISH_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            held.send(()).unwrap();
            let _ = released.recv();
        });
        is_held.recv().unwrap();
        let (code, Json(answer)) = super::super::set_osc_mode(
            State(Arc::clone(&state)),
            RouteCatalog(Arc::clone(&ctx) as Arc<dyn crate::catalog::StackCatalog>),
            RoutePath(("test".to_string(), psf_stacking::ids::ProjectId(1))),
            request("L-eXtreme"),
        )
        .await
        .unwrap_or_else(|error| match error {
            AppError::BadRequest(message)
            | AppError::InternalError(message)
            | AppError::DatabaseError(message) => panic!("the mode was refused: {message}"),
            _ => panic!("the mode was refused"),
        });
        assert_eq!(code, StatusCode::ACCEPTED);
        let view = answer.data.unwrap();
        let filter = view
            .filters
            .iter()
            .find(|filter| filter.filter_name == "L-eXtreme")
            .unwrap();
        assert_eq!(filter.mode, OscMode::Rgb);
        assert!(filter.split.as_ref().unwrap().job_id.is_some());
        assert!(view.channels.is_empty());
        drop(turn);

        let refused = super::super::set_osc_mode(
            State(Arc::clone(&state)),
            RouteCatalog(Arc::clone(&ctx) as Arc<dyn crate::catalog::StackCatalog>),
            RoutePath(("test".to_string(), psf_stacking::ids::ProjectId(1))),
            request("L-Ultimate"),
        )
        .await;
        match refused {
            Err(AppError::BadRequest(message)) => {
                assert!(message.contains("\"L-Ultimate\""), "{message}")
            }
            _ => panic!("a filter with no color stack is refused"),
        }
        let line = &state.stack_previews().osc_splits;
        let idle = || line.is_idle(&ctx.id);
        tokio::task::spawn_blocking({
            let (state, ctx) = (Arc::clone(&state), Arc::clone(&ctx));
            move || {
                wait_until("the split ends", || {
                    state.stack_previews().osc_splits.is_idle(&ctx.id)
                })
            }
        })
        .await
        .unwrap();
        assert!(idle());
        assert_eq!(channel_filters(&ctx, &cards).len(), 3);
    }
}
