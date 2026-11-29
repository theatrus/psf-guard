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

use super::{
    LatestStackPreviewGroup, LatestStackPreviews, StackGroupState, StackJobState, StackPreviewJob,
    STACK_PREVIEW_CACHE_VERSION,
};
use crate::server::database_context::DatabaseContext;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::osc::{self, OscMode, OscSplit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The one-shot-color stack a channel stack was split from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    pub project_id: i32,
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

pub(super) fn index_path(stack_root: &Path, project_id: i32) -> PathBuf {
    crate::server::storage::stacks(stack_root).join(format!("osc-project-{project_id}.json"))
}

fn modes_path(stack_root: &Path, project_id: i32) -> PathBuf {
    crate::server::storage::stacks(stack_root).join(format!("osc-modes-project-{project_id}.json"))
}

/// A project's choices of mode; empty when it has made none.
pub fn load_modes(ctx: &DatabaseContext, project_id: i32) -> OscModes {
    std::fs::read(modes_path(&ctx.stack_root, project_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<OscModes>(&bytes).ok())
        .filter(|modes| modes.database_id == ctx.id && modes.project_id == project_id)
        .unwrap_or_default()
}

/// Saves how stacks of `filter_name` are split. A split that is what the
/// name suggests, with the built-in responses, is stored as no choice.
pub fn save_mode(
    ctx: &DatabaseContext,
    project_id: i32,
    filter_name: &str,
    split: OscSplit,
) -> Result<(), String> {
    split
        .line_responses()
        .map_err(|error| format!("{error:#}"))?;
    super::with_index_lock(&ctx.stack_root, || {
        let mut modes = load_modes(ctx, project_id);
        modes.schema_version = 1;
        modes.database_id = ctx.id.clone();
        modes.project_id = project_id;
        if split == OscSplit::for_filter(filter_name) {
            modes.filters.remove(filter_name);
        } else {
            modes.filters.insert(filter_name.to_string(), split);
        }
        super::stretch::write_json_atomic(&modes_path(&ctx.stack_root, project_id), &modes)
    })
}

/// A project's index of split channels as it was last written, empty when
/// it has none. [`current_groups`] gives the entries that are still current.
pub fn load_index(ctx: &DatabaseContext, project_id: i32) -> LatestStackPreviews {
    std::fs::read(index_path(&ctx.stack_root, project_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        .filter(|index| index.database_id == ctx.id && index.project_id == project_id)
        .unwrap_or_else(|| LatestStackPreviews {
            schema_version: 1,
            database_id: ctx.id.clone(),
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
    ctx: &DatabaseContext,
    project_id: i32,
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
}

static PUBLISH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One channel of `parent`, split by `split`, as an index entry. Its files
/// may not be written yet.
fn band_entry(
    ctx: &DatabaseContext,
    parent: &LatestStackPreviewGroup,
    split: &OscSplit,
    role: StackColorRole,
) -> LatestStackPreviewGroup {
    let split_key = split.key();
    let job_id = band_job_id(&ctx.id, parent, &split_key, role);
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
        ctx.id
    ));
    group.fits_url = Some(format!(
        "/api/db/{}/stack-previews/{job_id}/0/fits?v={revision}",
        ctx.id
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
    ctx: &DatabaseContext,
    project_id: i32,
    entry: &LatestStackPreviewGroup,
    channel: &osc::OscChannel,
    stack_headers: &[(String, seiza_fits::HeaderValue)],
    split: &OscSplit,
) -> Result<(), String> {
    let stack_root = &ctx.stack_root;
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
        database_id: ctx.id.clone(),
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
fn cards(ctx: &DatabaseContext, project_id: i32) -> Vec<LatestStackPreviewGroup> {
    std::fs::read(super::latest_path(&ctx.stack_root, project_id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<LatestStackPreviews>(&bytes).ok())
        .filter(|latest| latest.database_id == ctx.id && latest.project_id == project_id)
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
pub fn publish(ctx: &DatabaseContext, project_id: i32) -> OscPublish {
    let _guard = PUBLISH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stack_root = &ctx.stack_root;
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
    let mut entries = Vec::new();
    for parent in &stacks {
        let split = modes.split_for(&parent.group.filter_name);
        let wanted: Vec<LatestStackPreviewGroup> = split
            .mode
            .roles()
            .iter()
            .map(|&role| band_entry(ctx, parent, &split, role))
            .collect();
        if wanted
            .iter()
            .any(|entry| !is_written(stack_root, &entry.job_id))
        {
            let written = (|| -> Result<usize, String> {
                let path = super::fits_path(stack_root, &parent.job_id, parent.group.index);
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
            })();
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
        database_id: ctx.id.clone(),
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
#[derive(Debug, Clone, Serialize)]
pub struct OscFilterMode {
    pub filter_name: String,
    pub mode: OscMode,
    /// The mode the filter's name suggests.
    pub suggested_mode: OscMode,
    /// Whether the split uses responses of its own, in place of the
    /// built-in ones.
    pub own_responses: bool,
}

/// A project's one-shot-color filters and the channel stacks split from
/// their stacks.
#[derive(Debug, Clone, Serialize)]
pub struct OscChannels {
    pub filters: Vec<OscFilterMode>,
    /// The channel stacks that are channel sources now.
    pub channels: Vec<LatestStackPreviewGroup>,
}

/// What `GET …/stack-previews/osc` answers with, from `stacks`, the
/// project's cards.
pub fn view(
    ctx: &DatabaseContext,
    project_id: i32,
    stacks: &[LatestStackPreviewGroup],
) -> OscChannels {
    let modes = load_modes(ctx, project_id);
    let mut names: Vec<&str> = stacks
        .iter()
        .filter(|entry| is_color_stack(entry))
        .map(|entry| entry.group.filter_name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    let filters = names
        .into_iter()
        .map(|name| {
            let split = modes.split_for(name);
            OscFilterMode {
                filter_name: name.to_string(),
                mode: split.mode,
                suggested_mode: OscMode::for_filter(name),
                own_responses: split.responses.is_some(),
            }
        })
        .collect();
    let mut channels = current_groups(ctx, project_id, stacks);
    for entry in &mut channels {
        entry.group.strip_for_client();
    }
    OscChannels { filters, channels }
}
