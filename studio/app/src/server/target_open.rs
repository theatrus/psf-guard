//! Opening a target from a PSF Guard server, in this program.
//!
//! Studio asks the server for the target's current channel stacks and
//! compares them with what the picture's sources folder holds from the
//! last time. A stack whose build has not changed is not downloaded again,
//! and a picture whose stacks are all unchanged opens as it is, with no
//! download and no preparation. A stack another picture on this computer
//! already holds, such as another document of the same target, is taken
//! from that picture. Otherwise the changed stacks are downloaded, with their clipping maps and the plate solve of the first
//! stack's reference frame, and the store is prepared in this program, with
//! the document's tools run on this computer.

use super::servers::{Client, Failure, StackFile};
use super::tools::{is_stopped, set_line, Run};
use psf_stacking::stacking::maps::write_stack_maps;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::filter_sets::{is_line, FilterSets};
use psf_studio_core::prepare::{
    clipped_file_name, listed_stack, picture_document, stack_file_name, stack_maps_path_beside,
    write_atomically, PrepareStack, SOURCES_FILE,
};
use psf_studio_core::tools::host::LocalHost;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The file in a sources folder that holds the plate solve of the first
/// stack's reference frame, with the stack it solves. PSF Guard reads it
/// by this name.
const SOLVE_FILE: &str = "reference-solve.json";

/// The file in a sources folder that records whose stacks a picture was
/// opened from, where its target has stacks PSF Guard made and stacks
/// WBPP made: `{"wbpp": true}` for WBPP's.
const MAKER_FILE: &str = "maker.json";

/// One channel stack as a server lists it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ListedStack {
    /// The server's whole record, which the sources folder keeps: PSF
    /// Guard reads it back when it prepares the store.
    pub record: Value,
    pub role: StackColorRole,
    pub filter: String,
    pub job: String,
    pub group: u64,
    pub revision: String,
    /// The frame the stack was registered to, which the server can plate
    /// solve.
    pub reference_image: Option<i64>,
}

impl ListedStack {
    fn read(record: &Value) -> Result<Self, String> {
        let text = |key: &str| {
            record[key]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("the server listed a stack with no {key}"))
        };
        let job = text("job_id")?;
        // The job names the stack's file, so an id that is not a job's is
        // refused before it is part of a path or a URL.
        if job.len() != 64 || !job.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!(
                "the server listed a stack with the job id {job:?}, which is not 64 hexadecimal digits"
            ));
        }
        Ok(Self {
            role: serde_json::from_value(record["role"].clone())
                .map_err(|_| format!("the server listed a stack of {}", record["role"]))?,
            filter: text("filter_name")?,
            group: record["group_index"]
                .as_u64()
                .ok_or("the server listed a stack with no group_index")?,
            revision: text("artifact_revision")?,
            reference_image: record["reference_image_id"].as_i64(),
            job,
            record: record.clone(),
        })
    }

    /// Where a stack comes among several of one channel, the lesser the
    /// earlier: its place among the stacks the picture had before
    /// (`kept`), then the most integrated exposure, then the most frames.
    fn preference(&self, kept: &[(String, u64)]) -> (usize, std::cmp::Reverse<(u64, u64)>) {
        let before = kept
            .iter()
            .position(|(job, group)| *job == self.job && *group == self.group)
            .unwrap_or(usize::MAX);
        let exposure = self.record["total_exposure_seconds"]
            .as_f64()
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map_or(0, |seconds| (seconds * 1000.0) as u64);
        let frames = self.record["accepted_frames"].as_u64().unwrap_or(0);
        (before, std::cmp::Reverse((exposure, frames)))
    }

    /// What tells one build of a stack from another.
    fn identity(&self) -> String {
        format!("{}:{}:{}", self.job, self.group, self.revision)
    }

    /// The stack's file in the sources folder.
    fn file(&self) -> String {
        stack_file_name(&self.job, self.group)
    }

    /// The stack's clipping map in the sources folder.
    fn clipped_file(&self) -> String {
        clipped_file_name(&self.job, self.group)
    }
}

/// A target's name and its current channel stacks from a project's list
/// of color stacks: every stack of every channel, of one maker.
///
/// A target can have several current stacks of one channel, such as an
/// H-alpha stack of 60 s frames and one of 300 s frames. The picture opens
/// them all. The first stack of each channel comes first, in the order
/// the server lists the channels: it is the channel's input by its plain
/// name, and the first of all is the picture's grid. The further stacks
/// follow, and are numbered inputs (`ha.2`).
///
/// Which stack of a channel is first: the one the picture had first
/// before, by `kept` (each kept stack's job and group, in the picture's
/// order), so a picture's inputs keep their names when a stack is added;
/// then the one with the most integrated exposure, then the most frames,
/// then the first listed.
pub(super) fn stacks_of_target(
    catalog: &Value,
    target: i32,
    wbpp: bool,
    kept: &[(String, u64)],
) -> Result<(String, Vec<ListedStack>), String> {
    let listed = catalog["targets"]
        .as_array()
        .and_then(|targets| {
            targets
                .iter()
                .find(|listed| listed["target_id"].as_i64() == Some(i64::from(target)))
        })
        .ok_or_else(|| format!("the project has no channel stacks for target {target}"))?;
    let mut stacks: Vec<ListedStack> = Vec::new();
    let candidates: Vec<&Value> = listed["source_candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    // Each channel's stacks, the channels in the server's order and each
    // channel's stacks in the picture's.
    let mut by_role: Vec<Vec<ListedStack>> = Vec::new();
    for record in of_one_maker(&candidates, wbpp) {
        let stack = ListedStack::read(record)?;
        match by_role
            .iter_mut()
            .find(|of_role| of_role[0].role == stack.role)
        {
            Some(of_role) => of_role.push(stack),
            None => by_role.push(vec![stack]),
        }
    }
    for of_role in &mut by_role {
        of_role.sort_by_key(|stack| stack.preference(kept));
    }
    let most = by_role.iter().map(Vec::len).max().unwrap_or(0);
    for number in 0..most {
        for of_role in &by_role {
            if let Some(stack) = of_role.get(number) {
                stacks.push(stack.clone());
            }
        }
    }
    if stacks.is_empty() {
        return Err(format!("target {target} has no channel stacks"));
    }
    let name = listed["target_name"]
        .as_str()
        .map_or_else(|| format!("Target {target}"), str::to_string);
    Ok((name, stacks))
}

/// The stacks of a target made on a comet, as one more set after its
/// other stacks, and that set's number ([`Document::follow_comet`]).
///
/// The set's stack of a channel is that channel's next numbered input, so
/// the set has one number only when every channel it covers has the same
/// number of stacks before it. A channel with no stack made on the stars
/// has nothing to place its comet stack by, and is left out. A target
/// whose channels have unequal numbers of stacks opens without its comet
/// stacks.
///
/// [`Document::follow_comet`]: crate::studio_model::Document::follow_comet
pub(super) fn comet_stacks_of_target(
    catalog: &Value,
    target: i32,
    stacks: &[ListedStack],
) -> Result<(Vec<ListedStack>, Option<u32>), String> {
    let Some(listed) = catalog["targets"].as_array().and_then(|targets| {
        targets
            .iter()
            .find(|listed| listed["target_id"].as_i64() == Some(i64::from(target)))
    }) else {
        return Ok((Vec::new(), None));
    };
    let comets = listed["comet_candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .map(ListedStack::read)
        .collect::<Result<Vec<_>, _>>()?;
    // One comet stack of a channel, in the order of the channels' first
    // stacks. The comet stack is placed as the channel's first stack, so
    // the one made from the same frames is taken: it has the same
    // reference frame. Otherwise the one the server lists first.
    let mut ordered: Vec<ListedStack> = Vec::new();
    for stack in stacks {
        if ordered.iter().any(|comet| comet.role == stack.role) {
            continue;
        }
        let of_channel = || comets.iter().filter(|comet| comet.role == stack.role);
        let comet = of_channel()
            .find(|comet| {
                comet.reference_image.is_some() && comet.reference_image == stack.reference_image
            })
            .or_else(|| of_channel().next());
        if let Some(comet) = comet {
            ordered.push(comet.clone());
        }
    }
    let before = |role: StackColorRole| stacks.iter().filter(|stack| stack.role == role).count();
    let Some(first) = ordered.first() else {
        return Ok((Vec::new(), None));
    };
    let count = before(first.role);
    if ordered.iter().any(|comet| before(comet.role) != count) {
        return Ok((Vec::new(), None));
    }
    Ok((ordered, Some(count as u32 + 1)))
}

/// Whether a listed stack is one WBPP made, which PSF Guard read in, and
/// not one PSF Guard stacked.
fn made_by_wbpp(record: &Value) -> bool {
    record["wbpp"].as_bool().unwrap_or(false)
}

/// A target's stacks with one maker for each channel. A target can have a
/// stack PSF Guard made and a stack WBPP made for the same channel: the
/// stack PSF Guard made is taken unless `wbpp` asks for WBPP's. A channel
/// only the other maker has a stack of keeps that stack.
fn of_one_maker<'a>(candidates: &[&'a Value], wbpp: bool) -> Vec<&'a Value> {
    candidates
        .iter()
        .copied()
        .filter(|record| {
            made_by_wbpp(record) == wbpp
                || !candidates
                    .iter()
                    .any(|other| other["role"] == record["role"] && made_by_wbpp(other) == wbpp)
        })
        .collect()
}

/// Whether a picture was opened from WBPP's stacks, so it is opened from
/// the same maker's stacks again. The choice is kept in [`MAKER_FILE`]. A
/// folder kept before the choice was recorded was opened from WBPP's
/// stacks when every stack it lists is WBPP's: a picture opened from PSF
/// Guard's stacks can list a WBPP stack for a channel only WBPP made.
fn kept_from_wbpp(folder: &Path) -> bool {
    let read = |name: &str| -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(folder.join(name)).ok()?).ok()
    };
    if let Some(maker) = read(MAKER_FILE) {
        return maker["wbpp"].as_bool().unwrap_or(false);
    }
    read(SOURCES_FILE)
        .and_then(|records| {
            let records = records.as_array()?.clone();
            Some(!records.is_empty() && records.iter().all(made_by_wbpp))
        })
        .unwrap_or(false)
}

/// Records whose stacks the picture in `folder` was opened from.
fn keep_maker(folder: &Path, wbpp: bool) -> Result<(), String> {
    write_atomically(
        &folder.join(MAKER_FILE),
        serde_json::json!({ "wbpp": wbpp }).to_string(),
    )
    .map_err(|error| format!("{error:#}"))
}

/// The stacks a sources folder lists, each by its job and group: the
/// stacks the picture was opened from before.
fn kept_stacks(folder: &Path) -> Vec<(String, u64)> {
    std::fs::read_to_string(folder.join(SOURCES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .map(|records| {
            records
                .iter()
                .filter_map(|record| ListedStack::read(record).ok())
                .map(|stack| (stack.job, stack.group))
                .collect()
        })
        .unwrap_or_default()
}

/// The builds a sources folder lists, as [`ListedStack::identity`] gives
/// them. Empty when the folder lists none that can be read.
fn kept_identities(folder: &Path) -> Vec<String> {
    std::fs::read_to_string(folder.join(SOURCES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .map(|records| {
            records
                .iter()
                .filter_map(|record| ListedStack::read(record).ok())
                .map(|stack| stack.identity())
                .collect()
        })
        .unwrap_or_default()
}

/// The file in a sources folder that lists the builds the store was last
/// prepared from, as [`ListedStack::identity`] gives them. It is written
/// only once a preparation has succeeded, so it describes the store that
/// is there. The sources list is written before the preparation, and
/// describes the downloaded stacks.
const PREPARED_FROM_FILE: &str = "prepared-from.json";

/// The builds the store at `store` was prepared from, for the picture
/// whose sources folder is `folder`. Empty when that is not known, which
/// has the store prepared again.
///
/// A folder prepared before Studio wrote [`PREPARED_FROM_FILE`] has only
/// its sources list. That list describes the store when the store's record
/// was written after it: a preparation that was stopped or failed leaves
/// the record of the store before, which is older than the list.
fn prepared_identities(folder: &Path, store: &Path) -> Vec<String> {
    let listed = std::fs::read_to_string(folder.join(PREPARED_FROM_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok());
    if let Some(listed) = listed {
        return listed;
    }
    let written = |path: &Path| std::fs::metadata(path).and_then(|metadata| metadata.modified());
    match (
        written(&folder.join(SOURCES_FILE)),
        written(&store.with_extension("prepared.json")),
    ) {
        (Ok(sources), Ok(record)) if record >= sources => kept_identities(folder),
        _ => Vec::new(),
    }
}

/// Records the builds the store was just prepared from.
fn keep_prepared_identities(folder: &Path, stacks: &[ListedStack]) -> Result<(), String> {
    let identities: Vec<String> = stacks.iter().map(ListedStack::identity).collect();
    write_atomically(
        &folder.join(PREPARED_FROM_FILE),
        serde_json::to_string_pretty(&identities).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("{error:#}"))
}

/// Where another picture on this computer keeps the same build of `stack`:
/// a sources folder beside `folder` that lists it and holds its file.
fn kept_elsewhere(folder: &Path, stack: &ListedStack) -> Option<PathBuf> {
    let beside = std::fs::read_dir(folder.parent()?).ok()?;
    beside
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|other| {
            other != folder
                && other
                    .extension()
                    .is_some_and(|extension| extension == "sources")
        })
        .find(|other| {
            other.join(stack.file()).is_file() && kept_identities(other).contains(&stack.identity())
        })
}

/// Puts `from` at `to` without reading it where the disk allows, as a
/// second name for the same file, and as a copy otherwise. A stack's file
/// is never changed once it is written, so two pictures can share one.
fn share_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(to);
    std::fs::hard_link(from, to).or_else(|_| std::fs::copy(from, to).map(|_| ()))
}

/// Whether the picture can open as it is: its store was prepared from the
/// same builds of the same stacks, in the same order, and its store, the
/// store's record and its document are there. `kept` is what
/// [`prepared_identities`] gives: the builds the store was prepared from,
/// not the builds downloaded since.
pub(super) fn opens_as_it_is(
    kept: &[String],
    listed: &[ListedStack],
    store: &Path,
    document: &Path,
) -> bool {
    kept.len() == listed.len()
        && kept
            .iter()
            .zip(listed)
            .all(|(kept, listed)| *kept == listed.identity())
        && store.exists()
        && store.with_extension("prepared.json").is_file()
        && document.is_file()
}

/// How one of a picture's stacks stands against the server's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StackState {
    /// The server has not answered yet, or could not be asked.
    Unknown,
    /// The picture has the server's current build of the stack.
    Current,
    /// The server has built the stack again since the picture got it.
    BuiltAgain,
    /// The server no longer lists the stack.
    Gone,
    /// The server lists a stack the picture does not have.
    New,
}

/// One stack in Setup's list of a server picture's stacks.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StackLine {
    pub filter: String,
    /// WBPP made the stack; PSF Guard read it in.
    pub wbpp: bool,
    pub frames: u64,
    pub exposure_seconds: Option<f64>,
    pub state: StackState,
}

impl StackLine {
    fn of(stack: &ListedStack, state: StackState) -> Self {
        Self {
            filter: stack.filter.clone(),
            wbpp: made_by_wbpp(&stack.record),
            frames: stack.record["accepted_frames"].as_u64().unwrap_or(0),
            exposure_seconds: stack.record["total_exposure_seconds"]
                .as_f64()
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0),
            state,
        }
    }
}

/// A server picture's stacks compared with the server's list now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ServerStacks {
    /// Whether the picture is opened from the stacks WBPP made.
    pub wbpp: bool,
    /// Whether the target has stacks PSF Guard made and stacks WBPP made,
    /// so the picture can be opened from either.
    pub two_makers: bool,
    /// The picture's stacks in its order, then the stacks only the server
    /// has.
    pub lines: Vec<StackLine>,
    /// A stack built again is registered to another frame or has another
    /// size, so masks, heals and the crop may fall in the wrong place.
    pub reframed: bool,
    /// The picture is prepared from the server's current stacks: an
    /// update would download nothing and prepare nothing.
    pub current: bool,
}

/// The stacks a sources folder lists, as the server sent them.
fn kept_listed(folder: &Path) -> Vec<ListedStack> {
    std::fs::read_to_string(folder.join(SOURCES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .map(|records| {
            records
                .iter()
                .filter_map(|record| ListedStack::read(record).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The stacks the picture at `store` was opened from, before the server
/// has been asked how they stand. Empty for a picture no server sent.
pub(super) fn kept_stack_lines(store: &Path) -> Vec<StackLine> {
    kept_listed(&store.with_extension("sources"))
        .iter()
        .map(|stack| StackLine::of(stack, StackState::Unknown))
        .collect()
}

/// Whether the picture at `store` is opened from the stacks WBPP made.
pub(super) fn opened_from_wbpp(store: &Path) -> bool {
    kept_from_wbpp(&store.with_extension("sources"))
}

/// Whether two builds of a stack differ in the frame they are registered
/// to or in their size. A frame or a size that either build does not
/// record is taken as the same.
fn reframed(old: &Value, new: &Value) -> bool {
    let differs = |old: &Value, new: &Value| match (old.as_i64(), new.as_i64()) {
        (Some(old), Some(new)) => old != new,
        _ => false,
    };
    differs(&old["reference_image_id"], &new["reference_image_id"])
        || ["output_width", "output_height"]
            .iter()
            .any(|side| differs(&old["sky_orientation"][side], &new["sky_orientation"][side]))
}

/// Compares the stacks the picture at `store` was opened from with the
/// stacks `catalog`, the project's list of color stacks, has for `target`
/// now: the stacks opening the picture again would give it, from the
/// maker it was opened from.
pub(super) fn server_stacks(
    catalog: &Value,
    target: i32,
    store: &Path,
    document: &Path,
) -> Result<ServerStacks, String> {
    let folder = store.with_extension("sources");
    let wbpp = kept_from_wbpp(&folder);
    let (_, mut now) = stacks_of_target(catalog, target, wbpp, &kept_stacks(&folder))?;
    let (comets, _) = comet_stacks_of_target(catalog, target, &now)?;
    now.extend(comets);
    let kept = kept_listed(&folder);

    // Each kept stack's build on the server now: the same job and group,
    // or else the stack that has its place among its channel's stacks.
    let place = |stacks: &[ListedStack], at: usize| {
        stacks[..at]
            .iter()
            .filter(|before| before.role == stacks[at].role)
            .count()
    };
    let mut taken = vec![false; now.len()];
    let mut pairs: Vec<Option<usize>> = kept
        .iter()
        .map(|old| {
            let at = now
                .iter()
                .position(|new| new.job == old.job && new.group == old.group)?;
            taken[at] = true;
            Some(at)
        })
        .collect();
    for (at, old) in kept.iter().enumerate() {
        if pairs[at].is_some() {
            continue;
        }
        pairs[at] = (0..now.len()).find(|&new| {
            !taken[new] && now[new].role == old.role && place(&now, new) == place(&kept, at)
        });
        if let Some(new) = pairs[at] {
            taken[new] = true;
        }
    }

    let mut lines = Vec::new();
    let mut any_reframed = false;
    for (old, pair) in kept.iter().zip(&pairs) {
        let state = match pair {
            Some(new) if now[*new].identity() == old.identity() => StackState::Current,
            Some(new) => {
                any_reframed |= reframed(&old.record, &now[*new].record);
                StackState::BuiltAgain
            }
            None => StackState::Gone,
        };
        lines.push(StackLine::of(old, state));
    }
    lines.extend(
        now.iter()
            .zip(&taken)
            .filter(|(_, taken)| !**taken)
            .map(|(new, _)| StackLine::of(new, StackState::New)),
    );

    let candidates = catalog["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|listed| listed["target_id"].as_i64() == Some(i64::from(target)))
        .and_then(|listed| listed["source_candidates"].as_array())
        .cloned()
        .unwrap_or_default();
    Ok(ServerStacks {
        wbpp,
        two_makers: candidates.iter().any(made_by_wbpp) && !candidates.iter().all(made_by_wbpp),
        current: opens_as_it_is(&prepared_identities(&folder, store), &now, store, document),
        reframed: any_reframed,
        lines,
    })
}

/// What opening a target needs to know.
pub(super) struct TargetOpen {
    pub address: String,
    pub database: String,
    pub project: i32,
    pub target: i32,
    pub token: Option<String>,
    /// Whether to open the stacks WBPP made where the target has them, or
    /// the stacks PSF Guard made. `None` opens the picture from the maker
    /// it was opened from before, and a new picture from PSF Guard's.
    pub wbpp: Option<bool>,
    pub store: PathBuf,
    pub document: PathBuf,
    /// The tools on this computer, which run the document's tools.
    pub host: Arc<LocalHost>,
}

fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

/// Opens a target's channel stacks as a picture: see the module's
/// description. `run` shows what is being done, and stops the work when a
/// person asks.
pub(super) fn open_target(open: &TargetOpen, run: &Arc<Mutex<Run>>) -> Result<(), String> {
    let said = |failure: Failure| failure.to_string();
    let stopped = || is_stopped(run);
    let client = Client::new(&open.address, open.token.clone());
    set_line(run, "Asking the server for the target's stacks");
    let catalog = client
        .color_stacks(&open.database, open.project)
        .map_err(said)?;
    let folder = open.store.with_extension("sources");
    let wbpp = open.wbpp.unwrap_or_else(|| kept_from_wbpp(&folder));
    let (title, mut stacks) = stacks_of_target(&catalog, open.target, wbpp, &kept_stacks(&folder))?;
    let (comets, comet_set) = comet_stacks_of_target(&catalog, open.target, &stacks)?;
    stacks.extend(comets);
    // The store may be older than the downloaded stacks: a preparation
    // that was stopped or failed leaves the store of the builds before.
    let prepared = prepared_identities(&folder, &open.store);
    if opens_as_it_is(&prepared, &stacks, &open.store, &open.document) {
        set_line(
            run,
            "The stacks have not changed since this picture was prepared",
        );
        return Ok(());
    }
    std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    // The stacks downloaded before, which are not downloaded again.
    let kept = kept_identities(&folder);
    // A stack's clipping map is as large as the stack, and only continuum
    // subtraction reads it: it is downloaded for a picture that has the
    // step, also for a stack downloaded before the step was added.
    let needs_maps = {
        let roles: Vec<StackColorRole> = stacks.iter().map(|stack| stack.role).collect();
        let saved = open.document.is_file().then_some(open.document.as_path());
        picture_document(&title, &roles, comet_set, saved).map_or(true, |document| {
            psf_studio_core::prepare::subtracts_continuum(&document)
        })
    };

    let mut downloaded = 0;
    for (at, stack) in stacks.iter().enumerate() {
        if stopped() {
            return Err("stopped".to_string());
        }
        let path = folder.join(stack.file());
        let clipped = folder.join(stack.clipped_file());
        let maps = stack_maps_path_beside(&path);
        let progress_of = |what: String| {
            move |bytes: u64, total: Option<u64>| {
                set_line(
                    run,
                    &match total {
                        Some(total) if total > 0 => format!(
                            "Downloading {what} ({:.0} of {:.0} MB) ({:.0}%)",
                            megabytes(bytes),
                            megabytes(total),
                            bytes as f64 / total as f64 * 100.0
                        ),
                        _ => format!("Downloading {what} ({:.0} MB)", megabytes(bytes)),
                    },
                );
                !stopped()
            }
        };
        let part = |file: &str, path: &Path, what: String| {
            client.download_stack_file(
                StackFile {
                    database: &open.database,
                    job: &stack.job,
                    group: stack.group,
                    file,
                    revision: &stack.revision,
                },
                path,
                &progress_of(what),
            )
        };
        let place = format!("{} stack, {} of {}", stack.filter, at + 1, stacks.len());
        if !(kept.contains(&stack.identity()) && path.is_file()) {
            // Another picture's copy of the same build serves as well.
            if let Some(other) = kept_elsewhere(&folder, stack)
                && share_file(&other.join(stack.file()), &path).is_ok()
            {
                let other_map = other.join(stack.clipped_file());
                if other_map.is_file() {
                    let _ = share_file(&other_map, &clipped);
                } else {
                    let _ = std::fs::remove_file(&clipped);
                }
                let other_maps = stack_maps_path_beside(&other.join(stack.file()));
                let _ = std::fs::remove_file(&maps);
                if other_maps.is_file() {
                    let _ = share_file(&other_maps, &maps);
                }
            } else {
                if part("fits", &path, format!("the {place}"))
                    .map_err(said)?
                    .is_none()
                {
                    return Err(format!("the server has no {} stack", stack.filter));
                }
                // A map kept from an earlier build is not this stack's.
                let _ = std::fs::remove_file(&clipped);
                let _ = std::fs::remove_file(&maps);
                downloaded += 1;
            }
        }
        // How many frames reached each part of the stack, and how many
        // samples it left out there, for the Stack row. A server that
        // keeps no maps for the stack, or is older than the maps, gives
        // none, and the picture opens without them.
        if !maps.is_file()
            && let Ok(Some(found)) = client.stack_maps(&open.database, &stack.job, stack.group)
        {
            let _ = write_stack_maps(&maps, Some(&found));
        }
        // Where the stack's frames clipped, for continuum subtraction.
        if needs_maps && !clipped.is_file() {
            let what = format!("where the {place} clipped");
            if !matches!(part("clipped", &clipped, what), Ok(Some(_))) {
                let _ = std::fs::remove_file(&clipped);
            }
        }
    }
    if stopped() {
        return Err("stopped".to_string());
    }

    // The plate solve of the first stack's reference frame, which color
    // calibration needs. One kept for this build of the stack is kept.
    let first = &stacks[0];
    let kept_solve = std::fs::read_to_string(folder.join(SOLVE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let solved_for = kept_solve
        .as_ref()
        .and_then(|record| record["stack"].as_str().map(str::to_string));
    // A solve kept before the server said the camera is asked for again.
    let has_camera = kept_solve
        .as_ref()
        .is_some_and(|record| record["solution"]["camera"].is_string());
    if solved_for.as_deref() != Some(first.identity().as_str()) || !has_camera {
        let _ = std::fs::remove_file(folder.join(SOLVE_FILE));
        if let Some(image) = first.reference_image {
            set_line(
                run,
                "Asking the server for the reference frame's plate solve",
            );
            // A frame the server cannot solve leaves the colors
            // uncalibrated; the picture still opens.
            if let Ok(Some(solution)) = client.frame_solve(&open.database, image) {
                let record = serde_json::json!({ "stack": first.identity(), "solution": solution });
                write_atomically(&folder.join(SOLVE_FILE), record.to_string())
                    .map_err(|error| format!("{error:#}"))?;
            }
        }
    }
    let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
    write_atomically(
        &folder.join(SOURCES_FILE),
        serde_json::to_string_pretty(&records).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("{error:#}"))?;
    keep_maker(&folder, wbpp)?;
    set_line(
        run,
        &format!(
            "Downloaded {downloaded} of {} stacks; preparing the picture",
            stacks.len()
        ),
    );

    // A new picture starts with the filters its rig has on the server. A
    // saved picture keeps the filters it was saved with.
    let filters = if open.document.is_file() {
        FilterSets::default()
    } else {
        server_filters(&client, &open.database, &stacks)
    };
    prepare_here(&title, &stacks, comet_set, &filters, &folder, open, run)
        .map_err(|error| format!("{error:#}"))?;
    // Only now does the store hold these builds.
    keep_prepared_identities(&folder, &stacks)
}

/// The filters the server's rigs have for `stacks`: the LRGB filters of the
/// first luminance, red, green or blue stack whose rig has them, and the
/// narrowband filters of the first such line. Two rigs may take one picture.
/// A server that does not say, such as an older one, leaves them to the
/// stacks' headers.
fn server_filters(client: &Client, database: &str, stacks: &[ListedStack]) -> FilterSets {
    let first = |line: bool, set: fn(FilterSets) -> Option<String>| {
        stacks
            .iter()
            .filter(|stack| is_line(stack.role) == line)
            .filter_map(|stack| stack.reference_image)
            .find_map(|image| client.rig_filters(database, image).ok().and_then(set))
    };
    FilterSets {
        lrgb: first(false, |sets| sets.lrgb),
        narrowband: first(true, |sets| sets.narrowband),
    }
}

/// Prepares the store in this program: the stacks registered, the
/// document's tools run on this computer, the backgrounds fitted and the
/// document's stretches applied. A new picture's document is named after
/// the target.
fn prepare_here(
    title: &str,
    stacks: &[ListedStack],
    comet_set: Option<u32>,
    filters: &FilterSets,
    folder: &Path,
    open: &TargetOpen,
    run: &Arc<Mutex<Run>>,
) -> anyhow::Result<()> {
    let roles: Vec<StackColorRole> = stacks.iter().map(|stack| stack.role).collect();
    let saved = open.document.is_file().then_some(open.document.as_path());
    let mut picture = picture_document(title, &roles, comet_set, saved)?;
    let prepare_stacks: Vec<PrepareStack> = stacks
        .iter()
        .map(|stack| listed_stack(folder, stack.role, &stack.job, stack.group, &stack.revision))
        .collect();
    if saved.is_none() {
        let recorded = prepare_stacks
            .iter()
            .map(|stack| (stack.role, stack.path.as_path()));
        filters
            .clone()
            .or(FilterSets::of_stacks(recorded))
            .start(&mut picture);
    }
    // Color calibration needs a plate solve of the first stack. Where the
    // server gave none for its reference frame, Studio solves the stack
    // itself; a stack that cannot be solved leaves the colors as stacked.
    if let Some(first) = prepare_stacks.first() {
        let solving = || set_line(run, "Plate solving the first stack");
        match super::calibrate::solve_first_file(&picture, &first.path, folder, &solving) {
            Ok(Some(solved)) => set_line(run, &solved),
            Ok(None) => {}
            Err(why) => set_line(run, &format!("Not plate solved: {why}")),
        }
    }
    super::local_tools::prepare(
        &open.host,
        &prepare_stacks,
        &picture,
        folder,
        &open.store,
        super::local_tools::MissingTool::LeavesTools,
        run,
    )?;
    if saved.is_none() {
        fit_comet(&mut picture, &open.store);
        write_atomically(&open.document, picture.to_json())?;
    }
    Ok(())
}

/// Fits a new comet picture to its prepared store. The comet set's
/// stretches reach to the brightest of the comet's head, where a range set
/// by its starless sky would draw the head at one value. The stars over the
/// comet are masked where they hold pieces of the comet: along the paths
/// its nucleus drew across the stacks made on the stars, and around the
/// nucleus. A picture with no comet is left as it is.
pub(super) fn fit_comet(picture: &mut psf_studio_core::studio::Document, store: &Path) {
    if picture.comet_set.is_none() {
        return;
    }
    if let Some(marks) = psf_studio_core::prepare::read_prepared_record(store)
        .as_ref()
        .and_then(psf_studio_core::prepare::comet_marks)
    {
        picture.mask_comet_paths(&marks);
    }
    let Ok((_, bands)) = crate::store_tiles::open_store(store) else {
        return;
    };
    // The range each stretch reads: the input after its Linear steps, such
    // as the star removal the comet recipe adds.
    let states = psf_studio_scene::scene::stretched_states(picture, &bands);
    let reach = picture
        .comet_inputs(&picture.channels())
        .into_iter()
        .flat_map(|inputs| inputs.into_values())
        .filter_map(|input| {
            let reach = bands.range_reach(bands.band_of(&input)?, &states)?;
            Some((input, (f64::from(reach.brightest), f64::from(reach.sky))))
        })
        .collect();
    picture.stretch_comet_heads(&reach);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listed(role: &str, filter: &str, job: char, revision: &str) -> Value {
        json!({
            "role": role,
            "filter_name": filter,
            "job_id": job.to_string().repeat(64),
            "group_index": 0,
            "artifact_revision": revision,
            "accepted_frames": 12,
            "reference_image_id": 41,
            "label": "kept as the server sent it",
        })
    }

    fn catalog() -> Value {
        json!({ "targets": [
            { "target_id": 3, "target_name": "Elsewhere", "source_candidates": [] },
            { "target_id": 7, "target_name": "M 27", "source_candidates": [
                listed("red", "R", 'a', "r1"),
                listed("ha", "HA", 'b', "h1"),
            ] },
        ] })
    }

    /// A target's stacks made on its comet open as one more set after the
    /// stacks made on the stars, each channel's next numbered input, in
    /// the order of the channels' first stacks.
    #[test]
    fn a_target_s_comet_stacks_open_as_the_last_set() {
        let mut with_comet = catalog();
        let comet = |role: &str, filter: &str, job: char| {
            let mut stack = listed(role, filter, job, "c1");
            stack["name"] = json!("C/2025 A6 (Lemmon)");
            stack["stacked"] =
                json!({"nucleus": [10.0, 20.0], "path": [[9.0, 19.0], [11.0, 21.0]]});
            stack
        };
        // Two red comet stacks: one from other frames, with another
        // reference frame, and one from the red stack's frames.
        let mut elsewhere = comet("red", "R", 'd');
        elsewhere["reference_image_id"] = json!(52);
        with_comet["targets"][1]["comet_candidates"] =
            json!([comet("ha", "HA", 'e'), elsewhere, comet("red", "R", 'f')]);
        let (_, stacks) = stacks_of_target(&with_comet, 7, false, &[]).unwrap();
        let (comets, set) = comet_stacks_of_target(&with_comet, 7, &stacks).unwrap();
        assert_eq!(set, Some(2));
        let jobs: Vec<char> = comets
            .iter()
            .map(|stack| stack.job.chars().next().unwrap())
            .collect();
        // Red before H-alpha, as the channels' first stacks are; one comet
        // stack of a channel, the one with the red stack's reference.
        assert_eq!(jobs, ['f', 'e']);
        // A target without comet stacks has none.
        assert_eq!(
            comet_stacks_of_target(&catalog(), 7, &stacks).unwrap(),
            (Vec::new(), None)
        );
        // Channels with unequal numbers of stacks cannot share a number,
        // so the picture opens without its comet.
        let mut twice = with_comet.clone();
        twice["targets"][1]["source_candidates"]
            .as_array_mut()
            .unwrap()
            .push(listed("red", "R", 'c', "r9"));
        let (_, stacks) = stacks_of_target(&twice, 7, false, &[]).unwrap();
        assert_eq!(
            comet_stacks_of_target(&twice, 7, &stacks).unwrap(),
            (Vec::new(), None)
        );
    }

    #[test]
    fn a_target_s_stacks_are_read_from_the_project_s_list() {
        let (name, stacks) = stacks_of_target(&catalog(), 7, false, &[]).unwrap();
        assert_eq!(name, "M 27");
        assert_eq!(stacks.len(), 2);
        assert_eq!(stacks[1].role, StackColorRole::Ha);
        assert_eq!(stacks[1].file(), format!("{}-0.fits", "b".repeat(64)));
        assert_eq!(stacks[0].reference_image, Some(41));
        // The record is kept whole, for PSF Guard to read back.
        assert_eq!(stacks[0].record["label"], "kept as the server sent it");
        assert!(stacks_of_target(&catalog(), 3, false, &[])
            .unwrap_err()
            .contains("no channel stacks"));
        assert!(stacks_of_target(&catalog(), 9, false, &[]).is_err());
        // Two current stacks of one channel are both opened: the one with
        // the most integrated exposure first, and the other after every
        // channel's first stack.
        let mut twice = catalog();
        let mut longer = listed("red", "R", 'c', "r9");
        longer["total_exposure_seconds"] = json!(7200.0);
        twice["targets"][1]["source_candidates"]
            .as_array_mut()
            .unwrap()
            .push(longer);
        let jobs = |stacks: &[ListedStack]| -> Vec<char> {
            stacks
                .iter()
                .map(|stack| stack.job.chars().next().unwrap())
                .collect()
        };
        let (_, stacks) = stacks_of_target(&twice, 7, false, &[]).unwrap();
        assert_eq!(jobs(&stacks), ['c', 'b', 'a']);
        // A picture that had the other stack first keeps it first.
        let before = [("a".repeat(64), 0)];
        let (_, stacks) = stacks_of_target(&twice, 7, false, &before).unwrap();
        assert_eq!(jobs(&stacks), ['a', 'b', 'c']);
        // A job id that is not one never reaches a path.
        let mut odd = catalog();
        odd["targets"][1]["source_candidates"][0]["job_id"] = json!("../../etc");
        assert!(stacks_of_target(&odd, 7, false, &[]).is_err());
    }

    /// A mosaic project's mosaic is listed like a target, under the
    /// project's id with a minus sign and with no reference frame: its
    /// stacks are read the same way.
    #[test]
    fn a_mosaic_s_stacks_are_read_as_a_target_s_are() {
        let mut with_mosaic = catalog();
        let mut ha = listed("ha", "Ha", 'e', "m1");
        ha.as_object_mut().unwrap().remove("reference_image_id");
        with_mosaic["targets"].as_array_mut().unwrap().push(json!({
            "target_id": -21,
            "target_name": "Heart and Soul mosaic",
            "source_candidates": [ha, listed("oiii", "OIII", 'f', "m2")],
        }));
        let (name, stacks) = stacks_of_target(&with_mosaic, -21, false, &[]).unwrap();
        assert_eq!(name, "Heart and Soul mosaic");
        assert_eq!(stacks.len(), 2);
        assert_eq!(stacks[0].reference_image, None);
    }

    /// Setup compares a picture's stacks with the server's list: a stack
    /// built again, a stack the server added, and a stack it dropped.
    #[test]
    fn a_pictures_stacks_are_compared_with_the_servers_list() {
        let pictures = tempfile::tempdir().unwrap();
        let store = pictures.path().join("M27.pgtiles");
        let document = pictures.path().join("M27.json");
        let folder = store.with_extension("sources");
        std::fs::create_dir_all(&folder).unwrap();
        let keep = |catalog: &Value| {
            let (_, stacks) = stacks_of_target(catalog, 7, false, &[]).unwrap();
            let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
            std::fs::write(
                folder.join(SOURCES_FILE),
                serde_json::to_string(&records).unwrap(),
            )
            .unwrap();
            keep_prepared_identities(&folder, &stacks).unwrap();
        };
        // No server sent this picture any stack.
        assert!(kept_stack_lines(&store).is_empty());
        keep(&catalog());
        for file in [
            store.clone(),
            store.with_extension("prepared.json"),
            document.clone(),
        ] {
            std::fs::write(file, "").unwrap();
        }
        let states = |stacks: &ServerStacks| -> Vec<(String, StackState)> {
            stacks
                .lines
                .iter()
                .map(|line| (line.filter.clone(), line.state))
                .collect()
        };
        let line = |filter: &str, state| (filter.to_string(), state);
        assert_eq!(
            states(&ServerStacks {
                wbpp: false,
                two_makers: false,
                lines: kept_stack_lines(&store),
                reframed: false,
                current: false,
            }),
            [
                line("R", StackState::Unknown),
                line("HA", StackState::Unknown)
            ]
        );

        // The server lists the same builds.
        let same = server_stacks(&catalog(), 7, &store, &document).unwrap();
        assert!(same.current && !same.reframed && !same.two_makers && !same.wbpp);
        assert_eq!(
            states(&same),
            [
                line("R", StackState::Current),
                line("HA", StackState::Current)
            ]
        );
        assert_eq!(same.lines[0].frames, 12);

        // Red built again as another job at the same size, H-alpha dropped,
        // and an OIII stack added.
        let changed = json!({ "targets": [
            { "target_id": 7, "target_name": "M 27", "source_candidates": [
                listed("red", "R", 'c', "r2"),
                listed("oiii", "OIII", 'd', "o1"),
            ] },
        ] });
        let now = server_stacks(&changed, 7, &store, &document).unwrap();
        assert!(!now.current && !now.reframed);
        assert_eq!(
            states(&now),
            [
                line("R", StackState::BuiltAgain),
                line("HA", StackState::Gone),
                line("OIII", StackState::New),
            ]
        );

        // The same job built again, registered to another frame.
        let mut again = catalog();
        again["targets"][1]["source_candidates"][0]["artifact_revision"] = json!("r2");
        again["targets"][1]["source_candidates"][0]["reference_image_id"] = json!(42);
        let now = server_stacks(&again, 7, &store, &document).unwrap();
        assert!(now.reframed && !now.current);
        assert_eq!(now.lines[0].state, StackState::BuiltAgain);
        assert_eq!(now.lines[1].state, StackState::Current);

        // A target with both makers' stacks can be opened from either.
        let mut both = catalog();
        let mut wbpp = listed("red", "R", 'w', "w1");
        wbpp["wbpp"] = json!(true);
        both["targets"][1]["source_candidates"]
            .as_array_mut()
            .unwrap()
            .push(wbpp);
        let now = server_stacks(&both, 7, &store, &document).unwrap();
        assert!(now.two_makers && now.current && !now.wbpp);
        assert!(!opened_from_wbpp(&store));

        // A target the server no longer has stacks of.
        assert!(server_stacks(&catalog(), 9, &store, &document).is_err());
    }

    /// A target with a stack PSF Guard made and a stack WBPP made for each
    /// channel opens from PSF Guard's unless WBPP's are asked for, and a
    /// picture opened from WBPP's stacks is opened from them again.
    #[test]
    fn a_target_with_both_makers_stacks_opens_from_psf_guard_s_by_default() {
        let wbpp = |role: &str, filter: &str, job: char| {
            let mut stack = listed(role, filter, job, "w1");
            stack["wbpp"] = json!(true);
            stack
        };
        let both = json!({ "targets": [
            { "target_id": 26, "target_name": "Heart and Soul Nebula", "source_candidates": [
                wbpp("red", "R", 'c'),
                listed("red", "R", 'a', "r1"),
                wbpp("ha", "HA", 'd'),
                listed("ha", "HA", 'b', "h1"),
                // A channel only WBPP has a stack of.
                wbpp("oiii", "OIII", 'e'),
            ] },
        ] });
        let jobs = |wanted: bool| -> Vec<char> {
            stacks_of_target(&both, 26, wanted, &[])
                .unwrap()
                .1
                .iter()
                .map(|stack| stack.job.chars().next().unwrap())
                .collect()
        };
        // PSF Guard's, and the one channel only WBPP has.
        assert_eq!(jobs(false), ['a', 'b', 'e']);
        assert_eq!(jobs(true), ['c', 'd', 'e']);

        // What a picture was opened from is what it is opened from again.
        let folder = tempfile::tempdir().unwrap();
        assert!(!kept_from_wbpp(folder.path()));
        let listed_from = |wanted: bool| {
            let (_, stacks) = stacks_of_target(&both, 26, wanted, &[]).unwrap();
            let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
            std::fs::write(
                folder.path().join(SOURCES_FILE),
                serde_json::to_string(&records).unwrap(),
            )
            .unwrap();
        };
        // A folder kept before the choice was recorded: WBPP's when every
        // stack is WBPP's. PSF Guard's stacks with the one channel only
        // WBPP has stay PSF Guard's.
        listed_from(false);
        assert!(!kept_from_wbpp(folder.path()));
        listed_from(true);
        assert!(kept_from_wbpp(folder.path()));
        // The recorded choice wins.
        keep_maker(folder.path(), false).unwrap();
        assert!(!kept_from_wbpp(folder.path()));
        keep_maker(folder.path(), true).unwrap();
        listed_from(false);
        assert!(kept_from_wbpp(folder.path()));
    }

    #[test]
    fn a_picture_opens_as_it_is_only_while_every_stack_is_the_same_build() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("m27.pgtiles");
        let document = folder.path().join("m27.json");
        let sources = store.with_extension("sources");
        std::fs::create_dir_all(&sources).unwrap();
        let (_, stacks) = stacks_of_target(&catalog(), 7, false, &[]).unwrap();
        let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
        std::fs::write(
            sources.join(SOURCES_FILE),
            serde_json::to_string(&records).unwrap(),
        )
        .unwrap();
        let kept = kept_identities(&sources);
        assert_eq!(kept.len(), 2);
        // Nothing prepared yet: the stacks match, the store is missing.
        assert!(!opens_as_it_is(&kept, &stacks, &store, &document));
        for file in [&store, &store.with_extension("prepared.json"), &document] {
            std::fs::write(file, b"{}").unwrap();
        }
        assert!(opens_as_it_is(&kept, &stacks, &store, &document));
        // One stack built again: its revision differs.
        let mut rebuilt = catalog();
        rebuilt["targets"][1]["source_candidates"][1]["artifact_revision"] = json!("h2");
        let (_, newer) = stacks_of_target(&rebuilt, 7, false, &[]).unwrap();
        assert!(!opens_as_it_is(&kept, &newer, &store, &document));
        // A channel added on the server.
        let mut more = catalog();
        more["targets"][1]["source_candidates"]
            .as_array_mut()
            .unwrap()
            .push(listed("oiii", "OIII", 'd', "o1"));
        let (_, wider) = stacks_of_target(&more, 7, false, &[]).unwrap();
        assert!(!opens_as_it_is(&kept, &wider, &store, &document));
        // A folder with no list keeps nothing.
        assert!(kept_identities(folder.path()).is_empty());
    }

    #[test]
    fn a_preparation_that_did_not_finish_does_not_open_the_old_store_as_unchanged() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("m27.pgtiles");
        let document = folder.path().join("m27.json");
        let sources = store.with_extension("sources");
        std::fs::create_dir_all(&sources).unwrap();
        let list = |stacks: &[ListedStack]| {
            let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
            std::fs::write(
                sources.join(SOURCES_FILE),
                serde_json::to_string(&records).unwrap(),
            )
            .unwrap();
        };
        // The picture was prepared from the first builds.
        let (_, first) = stacks_of_target(&catalog(), 7, false, &[]).unwrap();
        list(&first);
        for file in [&store, &store.with_extension("prepared.json"), &document] {
            std::fs::write(file, b"{}").unwrap();
        }
        keep_prepared_identities(&sources, &first).unwrap();
        let prepared = prepared_identities(&sources, &store);
        assert!(opens_as_it_is(&prepared, &first, &store, &document));

        // The server builds a stack again. Studio downloads it and lists
        // it, and the preparation is stopped: the store is still the one
        // made from the first builds.
        let mut rebuilt = catalog();
        rebuilt["targets"][1]["source_candidates"][1]["artifact_revision"] = json!("h2");
        let (_, second) = stacks_of_target(&rebuilt, 7, false, &[]).unwrap();
        list(&second);
        assert_eq!(
            kept_identities(&sources)[1],
            second[1].identity(),
            "the sources list has the new build"
        );
        // Opened again, the picture is prepared, not shown as unchanged.
        let prepared = prepared_identities(&sources, &store);
        assert!(!opens_as_it_is(&prepared, &second, &store, &document));
        // Once the preparation succeeds, it opens as it is.
        keep_prepared_identities(&sources, &second).unwrap();
        let prepared = prepared_identities(&sources, &store);
        assert!(opens_as_it_is(&prepared, &second, &store, &document));
    }

    #[test]
    fn a_folder_from_before_the_prepared_list_goes_by_which_file_is_newer() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("m27.pgtiles");
        let sources = store.with_extension("sources");
        std::fs::create_dir_all(&sources).unwrap();
        let (_, stacks) = stacks_of_target(&catalog(), 7, false, &[]).unwrap();
        let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
        let list = sources.join(SOURCES_FILE);
        std::fs::write(&list, serde_json::to_string(&records).unwrap()).unwrap();
        let record = store.with_extension("prepared.json");
        // No record: nothing is known of the store.
        assert!(prepared_identities(&sources, &store).is_empty());
        std::fs::write(&record, b"{}").unwrap();
        let set_time = |path: &Path, seconds: u64| {
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        // The record was written after the list: the store was prepared
        // from the listed builds.
        set_time(&list, 1_000);
        set_time(&record, 2_000);
        assert_eq!(prepared_identities(&sources, &store).len(), 2);
        // The list is newer: a preparation after a download did not end.
        set_time(&list, 3_000);
        assert!(prepared_identities(&sources, &store).is_empty());
    }

    #[test]
    fn a_stack_another_picture_holds_is_taken_from_it() {
        let folder = tempfile::tempdir().unwrap();
        let (_, stacks) = stacks_of_target(&catalog(), 7, false, &[]).unwrap();
        let first = folder.path().join("one.sources");
        let second = folder.path().join("two.sources");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        // The first picture lists both stacks and holds red's file only.
        let records: Vec<&Value> = stacks.iter().map(|stack| &stack.record).collect();
        std::fs::write(
            first.join(SOURCES_FILE),
            serde_json::to_string(&records).unwrap(),
        )
        .unwrap();
        std::fs::write(first.join(stacks[0].file()), b"red").unwrap();
        assert_eq!(kept_elsewhere(&second, &stacks[0]), Some(first.clone()));
        assert_eq!(kept_elsewhere(&second, &stacks[1]), None);
        // Never from the picture's own folder.
        assert_eq!(kept_elsewhere(&first, &stacks[0]), None);
        // Another build of the stack is not the same file.
        let mut rebuilt = catalog();
        rebuilt["targets"][1]["source_candidates"][0]["artifact_revision"] = json!("r2");
        let (_, newer) = stacks_of_target(&rebuilt, 7, false, &[]).unwrap();
        assert_eq!(kept_elsewhere(&second, &newer[0]), None);
        share_file(
            &first.join(stacks[0].file()),
            &second.join(stacks[0].file()),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(second.join(stacks[0].file())).unwrap(),
            b"red"
        );
    }
}
