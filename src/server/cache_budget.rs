//! Keeping the storage volumes from filling.
//!
//! Every database keeps generated files in three folders, which may sit on
//! different volumes: the cache (image previews, annotated previews and star
//! lists that any viewer can make again in a moment), stacks, and
//! calibration masters, which take minutes to hours. A volume shared with
//! other data can fill, so a person sets the highest share of it that may be
//! used, for all three alike or one each; a volume holding more than one
//! folder uses the lowest of their limits. Every few minutes this module
//! reads each volume as `df` does and, when one is over, deletes from what
//! lives on that volume only: image previews least recently used first, then
//! what the server prepared and rendered of PSF Studio pictures (see
//! [`crate::server::stack_preview::studio_render`]), then
//! stack resume checkpoints a day old or more, then calibration masters
//! unused for a week whose frames can build them again (see
//! [`crate::server::master_cleanup`]), while no build runs. Stacks, color
//! previews and WBPP masters are never culled: they are what the space is
//! for.
//!
//! The same timer sweeps each database's PSF Studio folder once an hour,
//! whatever the volume holds: what no picture uses any more goes.
//!
//! Least recently used means the file's access time. Many mounts do not
//! update it on read (`noatime`, NFS), so serving a cached preview sets it
//! explicitly, at most once an hour per file.

use crate::server::state::AppState;
use crate::server::storage::{self, StorageKind, PREVIEW_CATEGORIES};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The limit when nobody has chosen one.
pub const DEFAULT_MAX_VOLUME_PERCENT: u8 = 90;
/// Any whole-volume percentage may be chosen, including zero.
pub const MIN_MAX_VOLUME_PERCENT: u8 = 0;
/// How far below the limit a cull brings the volume, so the next preview
/// does not start another.
const HEADROOM_PERCENT: f64 = 2.0;
/// A preview used this recently is on someone's screen.
const RECENT: Duration = Duration::from_secs(15 * 60);
/// Checkpoints younger than this may belong to a build about to resume.
const CHECKPOINT_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the volume is read.
const PASS_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// How often serving a preview moves its access time: well inside
/// [`RECENT`], so a preview on someone's screen always reads as recent.
const TOUCH_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// How often each database's PSF Studio folder is swept: see
/// [`crate::server::stack_preview::studio_render::sweep`].
const STUDIO_SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How long a volume's cache sizes are trusted: walking a large cache over
/// NFS is slow, and only Settings shows them.
const SIZES_TTL: Duration = Duration::from_secs(60 * 60);

/// Limits for the cache, stacks and calibration masters, in that order. A
/// process-wide setting, as the calibration and stacking settings are: the
/// registry applies it before any catalog opens ([`configure`]).
static LIMITS: [AtomicU8; 3] = [
    AtomicU8::new(DEFAULT_MAX_VOLUME_PERCENT),
    AtomicU8::new(DEFAULT_MAX_VOLUME_PERCENT),
    AtomicU8::new(DEFAULT_MAX_VOLUME_PERCENT),
];

/// What the storage passes keep between passes, for the life of the server
/// state that owns it ([`AppState::cache_budget`]).
#[derive(Default)]
pub struct CacheBudget {
    /// Each volume's limit as the last pass worked it out, by device, so
    /// pre-generation stops where that volume's cull would clear.
    volume_limits: Mutex<HashMap<u64, u8>>,
    /// What the last pass found on each volume, for Settings.
    last: Mutex<Vec<VolumeReport>>,
    /// One pass at a time: two reading the same volume would each cull the
    /// whole excess.
    pass: Mutex<()>,
    /// Each volume's cache sizes, by device, with when they were measured.
    sizes: Mutex<HashMap<u64, (Instant, CacheSizes)>>,
    /// When the databases' PSF Studio folders were last swept.
    studio_swept: Mutex<Option<Instant>>,
    /// Cache folders a test lets pre-generation fill however full their
    /// volume is.
    #[cfg(test)]
    lifted_for_test: Mutex<Vec<std::path::PathBuf>>,
}

/// Apply the registry's choice. Stacks and masters without a limit of
/// their own use the cache's.
pub fn configure(settings: Option<&crate::db_registry::StorageSettings>) {
    let clamp = |percent: u8| percent.clamp(MIN_MAX_VOLUME_PERCENT, 100);
    let cache = clamp(
        settings
            .and_then(|settings| settings.max_volume_percent)
            .unwrap_or(DEFAULT_MAX_VOLUME_PERCENT),
    );
    let own = |percent: Option<u8>| percent.map(clamp).unwrap_or(cache);
    LIMITS[StorageKind::Cache as usize].store(cache, Ordering::Relaxed);
    LIMITS[StorageKind::Stacks as usize].store(
        own(settings.and_then(|settings| settings.stack_max_volume_percent)),
        Ordering::Relaxed,
    );
    LIMITS[StorageKind::Calibration as usize].store(
        own(settings.and_then(|settings| settings.calibration_max_volume_percent)),
        Ordering::Relaxed,
    );
}

/// The cache's limit.
pub fn max_volume_percent() -> u8 {
    limit_for(StorageKind::Cache)
}

pub fn limit_for(kind: StorageKind) -> u8 {
    LIMITS[kind as usize].load(Ordering::Relaxed)
}

impl CacheBudget {
    /// Let background work write previews into `dir` however full its
    /// volume is, so a test does not depend on the disk it runs on. The
    /// folder is kept by path, since Windows gives no device to key a
    /// volume's limit by.
    #[cfg(test)]
    pub(crate) fn lift_limit_for_test(&self, dir: &Path) {
        self.lifted_for_test.lock().unwrap().push(dir.to_path_buf());
    }
}

/// Whether background work may write previews into this cache: its volume
/// must sit below the band a cull clears, so pre-generation never makes
/// previews the next pass would delete. A preview someone opens is made
/// either way. True when there is no limit or the volume cannot be read.
pub fn room_for_previews(budget: &CacheBudget, cache_dir: &Path) -> bool {
    #[cfg(test)]
    if budget
        .lifted_for_test
        .lock()
        .unwrap()
        .iter()
        .any(|dir| dir == cache_dir)
    {
        return true;
    }
    let limit = device_of(cache_dir)
        .and_then(|device| budget.volume_limits.lock().unwrap().get(&device).copied())
        .unwrap_or_else(max_volume_percent);
    if limit >= 100 {
        return true;
    }
    volume_usage(cache_dir).is_none_or(|usage| room_at(usage, limit))
}

/// Below the band a cull clears: the cull stops two points under the limit,
/// so writing stops there too.
fn room_at(usage: Usage, limit: u8) -> bool {
    usage.percent() < f64::from(limit) - HEADROOM_PERCENT
}

/// What the last pass found on each cache volume.
pub fn last_reports(budget: &CacheBudget) -> Vec<VolumeReport> {
    budget.last.lock().unwrap().clone()
}

/// One volume holding storage folders, as the last pass found it.
#[derive(Debug, Clone, Serialize)]
pub struct VolumeReport {
    /// The folder holding every storage folder on the volume, for people to
    /// find it by: the cache folder, not one database's folder inside it.
    pub path: String,
    pub databases: Vec<String>,
    /// Which of the cache, stacks and calibration masters live here.
    pub kinds: Vec<StorageKind>,
    pub total_bytes: u64,
    pub used_bytes: u64,
    /// As `df` reports it: used over what the cache could use.
    pub used_percent: f64,
    /// The lowest limit of the folders here.
    pub max_percent: u8,
    /// Image previews, annotated previews and star lists.
    pub preview_bytes: u64,
    /// Stacks, color previews, WBPP stacks and their checkpoints.
    pub stack_bytes: u64,
    pub calibration_bytes: u64,
    pub other_bytes: u64,
    /// What this pass culled.
    pub culled_files: u64,
    pub freed_bytes: u64,
    /// Still over the limit with nothing left that may be culled.
    pub over_limit: bool,
    pub checked_unix: i64,
}

/// Mark a cached preview as just used, so it is culled last, off the async
/// runtime: on NFS a metadata call can wait on the network.
pub fn note_served_soon(path: &Path) {
    if !cfg!(any(unix, windows)) {
        // Nothing is culled where volumes cannot be read.
        return;
    }
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || note_served(&path));
}

/// Mark a cached preview as just used, so it is culled last.
pub fn note_served(path: &Path) {
    let now = SystemTime::now();
    let stale = std::fs::metadata(path)
        .and_then(|metadata| metadata.accessed())
        .ok()
        .and_then(|accessed| now.duration_since(accessed).ok())
        .is_none_or(|age| age >= TOUCH_INTERVAL);
    if !stale {
        return;
    }
    // Only the access time moves: previews are identified by their content
    // and the modification time feeds the ETag.
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_times(std::fs::FileTimes::new().set_accessed(now));
    }
}

/// Read every cache volume every few minutes and cull when one is over,
/// once startup has settled.
pub fn spawn(state: &Arc<AppState>) {
    crate::server::schedule::every(
        state,
        "cache budget",
        crate::server::schedule::Every::after(Duration::from_secs(60), PASS_INTERVAL),
        |state| async move {
            // A pass under way finishes the files it is removing.
            let work = state.shutdown.hold("cache budget pass");
            let pass_state = Arc::clone(&state);
            let reports = tokio::task::spawn_blocking(move || {
                let _work = work;
                sweep_studio_when_due(&pass_state, Instant::now());
                pass(&pass_state)
            })
            .await
            .unwrap_or_default();
            record(&state.cache_budget, reports);
        },
    );
}

/// Sweeps every database's PSF Studio folder once an hour, on the storage
/// pass's timer: the stores a picture no longer uses, rendered files nobody
/// asked for in 30 days, temporary files a stopped server left, and the
/// folders of deleted documents. Returns whether it swept.
pub(crate) fn sweep_studio_when_due(state: &AppState, now: Instant) -> bool {
    {
        let mut swept = state
            .cache_budget
            .studio_swept
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if swept.is_some_and(|at| now.saturating_duration_since(at) < STUDIO_SWEEP_INTERVAL) {
            return false;
        }
        *swept = Some(now);
    }
    for ctx in state.all_databases() {
        if state.shutdown.is_stopping() {
            break;
        }
        crate::server::stack_preview::studio_render::sweep::sweep_database(
            state,
            &ctx,
            SystemTime::now(),
        );
    }
    true
}

/// Keep a pass's findings for Settings.
pub fn record(budget: &CacheBudget, reports: Vec<VolumeReport>) {
    *budget.last.lock().unwrap() = reports;
}

/// One storage folder of one database, with the kinds that live in it.
#[derive(Clone)]
struct Folder {
    database: String,
    path: PathBuf,
    /// The folder a person chose, which holds one folder per database: the
    /// cache folder for `<cache>/<database>`.
    root: PathBuf,
    kinds: Vec<StorageKind>,
    /// The database, for the catalog the master step reads.
    context: Option<Arc<crate::server::database_context::DatabaseContext>>,
}

impl Folder {
    fn holds(&self, kind: StorageKind) -> bool {
        self.kinds.contains(&kind)
    }
}

/// Every database's storage folders, one entry per distinct folder.
fn folders(state: &AppState) -> Vec<Folder> {
    let mut folders: Vec<Folder> = Vec::new();
    for ctx in state.all_databases() {
        for (kind, path) in [
            (StorageKind::Cache, &ctx.cache_dir_path),
            (StorageKind::Stacks, &ctx.stack_root),
            (StorageKind::Calibration, &ctx.calibration_root),
        ] {
            match folders
                .iter_mut()
                .find(|folder| folder.database == ctx.name && folder.path == *path)
            {
                Some(folder) => folder.kinds.push(kind),
                None => folders.push(Folder {
                    database: ctx.name.clone(),
                    root: root_of(path, &ctx.id),
                    path: path.clone(),
                    kinds: vec![kind],
                    context: Some(Arc::clone(&ctx)),
                }),
            }
        }
    }
    folders
}

/// The folder a person chose for `path`: the one above it when `path` is
/// the database's own folder inside it, else `path` itself.
fn root_of(path: &Path, database_id: &str) -> PathBuf {
    match path.parent() {
        Some(parent)
            if path.file_name() == Some(std::ffi::OsStr::new(database_id))
                && !parent.as_os_str().is_empty() =>
        {
            parent.to_path_buf()
        }
        _ => path.to_path_buf(),
    }
}

/// The deepest folder holding every chosen folder on one volume: the cache
/// folder when everything lives in it. A shared folder on another volume,
/// as when a database's folder is a disk mounted inside the cache folder,
/// gives way to the first database's own folder, which is on this one.
fn heading(folders: &[Folder], device: u64) -> Option<PathBuf> {
    let first = folders.first()?;
    let mut shared: Vec<std::path::Component> = first.root.components().collect();
    for folder in &folders[1..] {
        let same = shared
            .iter()
            .zip(folder.root.components())
            .take_while(|(a, b)| *a == b)
            .count();
        shared.truncate(same);
    }
    let shared: PathBuf = shared.into_iter().collect();
    if shared.as_os_str().is_empty() || device_of(&shared) != Some(device) {
        return Some(first.path.clone());
    }
    Some(shared)
}

/// One pass over every volume: read it, cull if it is over, report.
pub fn pass(state: &AppState) -> Vec<VolumeReport> {
    run_pass(state, true)
}

/// A pass right after a limit changed: previews and checkpoints may go at
/// once, but masters wait for the regular pass, so letting go of a slider
/// never deletes masters on the spot.
pub fn pass_after_limit_change(state: &AppState) -> Vec<VolumeReport> {
    run_pass(state, false)
}

fn run_pass(state: &AppState, masters: bool) -> Vec<VolumeReport> {
    let budget = &state.cache_budget;
    let _one_at_a_time = budget
        .pass
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut volumes: Vec<(u64, Vec<Folder>)> = Vec::new();
    for folder in folders(state) {
        let Some(device) = device_of(&folder.path) else {
            continue;
        };
        match volumes.iter_mut().find(|(known, _)| *known == device) {
            Some((_, folders)) => folders.push(folder),
            None => volumes.push((device, vec![folder])),
        }
    }
    let limits: HashMap<u64, u8> = volumes
        .iter()
        .map(|(device, folders)| (*device, volume_limit(folders)))
        .collect();
    *budget.volume_limits.lock().unwrap() = limits.clone();
    // Masters only while no build runs, since a build may be reading one;
    // the stack worker is reserved only when a volume needs masters removed.
    let no_build = || {
        masters
            .then(|| state.stack_previews.try_maintenance_permit())
            .flatten()
    };
    // Read when a volume is over its limit, just before its candidates are
    // listed: the stores a PSF Studio picture's job waits for or works on.
    let studio_in_use = || state.stack_previews.studio_renders.stores_in_use();
    volumes
        .into_iter()
        .filter_map(|(device, folders)| {
            report_volume(
                &budget.sizes,
                device,
                &folders,
                limits[&device],
                &no_build,
                &studio_in_use,
            )
        })
        .collect()
}

/// The lowest limit of the kinds on a volume.
fn volume_limit(folders: &[Folder]) -> u8 {
    folders
        .iter()
        .flat_map(|folder| folder.kinds.iter().copied())
        .map(limit_for)
        .min()
        .unwrap_or_else(max_volume_percent)
}

/// Each volume's cache sizes, by device, with when they were measured.
type Sizes = Mutex<HashMap<u64, (Instant, CacheSizes)>>;

fn report_volume(
    known_sizes: &Sizes,
    device: u64,
    folders: &[Folder],
    limit: u8,
    no_build: &dyn Fn() -> Option<crate::server::job_line::Lease>,
    studio_in_use: &dyn Fn() -> HashSet<PathBuf>,
) -> Option<VolumeReport> {
    let first = &folders.first()?.path;
    let mut usage = volume_usage(first)?;
    let mut culled_files = 0;
    let mut freed_bytes = 0;
    if limit < 100 && usage.percent() > f64::from(limit) {
        let target = (f64::from(limit) - HEADROOM_PERCENT).max(0.0);
        let mut need = usage.bytes_over(target);
        let now = SystemTime::now();
        // Only what lives on this volume: previews from caches here, least
        // recently used first; then old checkpoints from stacks here.
        let caches: Vec<&Path> = folders
            .iter()
            .filter(|folder| folder.holds(StorageKind::Cache))
            .map(|folder| folder.path.as_path())
            .collect();
        let stacks: Vec<&Path> = folders
            .iter()
            .filter(|folder| folder.holds(StorageKind::Stacks))
            .map(|folder| folder.path.as_path())
            .collect();
        let mut _held = None;
        let mut tiers = vec![
            preview_candidates(&caches, now),
            studio_candidates(&caches, now, &studio_in_use()),
            checkpoint_candidates(&stacks, now),
        ];
        // Read the catalog only when the cheap tiers cannot free enough, and
        // take masters only when that brings the volume back under: on a
        // volume filled by other files they would go for nothing, and be
        // built again, and go again.
        let cheap: u64 = tiers
            .iter()
            .flatten()
            .map(|candidate| candidate.bytes)
            .sum();
        // The permit first: a pass that may not take masters reads nothing,
        // and no build can reuse a master between choosing and deleting it.
        if cheap < need
            && folders
                .iter()
                .any(|folder| folder.holds(StorageKind::Calibration))
            && let Some(permit) = no_build()
        {
            let masters = master_candidates(folders, device, now);
            let master_bytes: u64 = masters.iter().map(|candidate| candidate.bytes).sum();
            if cheap + master_bytes >= need {
                _held = Some(permit);
                tiers.push(masters);
            }
        }
        for tier in tiers {
            for candidate in tier {
                if need == 0 {
                    break;
                }
                // Every file of the candidate goes, even after one fails.
                let removed = candidate.paths.iter().filter(|path| remove(path)).count();
                if removed > 0 {
                    culled_files += 1;
                    freed_bytes += candidate.bytes;
                    need = need.saturating_sub(candidate.bytes);
                }
            }
        }
        if culled_files > 0 {
            tracing::info!(
                "🧹 Volume of {} at {:.1}% (limit {limit}%): culled {culled_files} files, {} MiB",
                first.display(),
                usage.percent(),
                freed_bytes / (1 << 20)
            );
        }
        usage = volume_usage(first).unwrap_or(usage);
    }
    // Measured again after a cull, else at most hourly.
    let sizes = {
        let cached = known_sizes
            .lock()
            .unwrap()
            .get(&device)
            .filter(|(at, _)| culled_files == 0 && at.elapsed() < SIZES_TTL)
            .map(|(_, sizes)| *sizes);
        cached.unwrap_or_else(|| {
            let mut sizes = CacheSizes::default();
            for folder in folders {
                sizes.add(&folder.path);
            }
            known_sizes
                .lock()
                .unwrap()
                .insert(device, (Instant::now(), sizes));
            sizes
        })
    };
    let over_limit = limit < 100 && usage.percent() > f64::from(limit);
    if over_limit {
        tracing::warn!(
            "Volume of {} at {:.1}% is over the {limit}% limit with nothing left to cull",
            first.display(),
            usage.percent()
        );
    }
    let mut databases: Vec<String> = Vec::new();
    let mut kinds: Vec<StorageKind> = Vec::new();
    for folder in folders {
        if !databases.contains(&folder.database) {
            databases.push(folder.database.clone());
        }
        for kind in &folder.kinds {
            if !kinds.contains(kind) {
                kinds.push(*kind);
            }
        }
    }
    kinds.sort_by_key(|kind| *kind as usize);
    Some(VolumeReport {
        path: heading(folders, device)
            .unwrap_or_else(|| first.clone())
            .display()
            .to_string(),
        databases,
        kinds,
        total_bytes: usage.total,
        used_bytes: usage.used,
        used_percent: usage.percent(),
        max_percent: limit,
        preview_bytes: sizes.previews,
        stack_bytes: sizes.stacks,
        calibration_bytes: sizes.calibration,
        other_bytes: sizes.other,
        culled_files,
        freed_bytes,
        over_limit,
        checked_unix: chrono::Utc::now().timestamp(),
    })
}

/// What a cull removes together: one preview, or a checkpoint's files.
struct Candidate {
    paths: Vec<PathBuf>,
    bytes: u64,
    last_used: SystemTime,
}

/// Calibration masters from the master folders on this volume, unused for
/// a week and rebuildable, least recently used first; masters a kept stack
/// names come last.
fn master_candidates(folders: &[Folder], device: u64, now: SystemTime) -> Vec<Candidate> {
    let mut masters: Vec<crate::server::master_cleanup::MasterCandidate> = folders
        .iter()
        .filter(|folder| folder.holds(StorageKind::Calibration))
        .filter_map(|folder| folder.context.as_ref())
        .flat_map(|ctx| crate::server::master_cleanup::lru_candidates(ctx, now))
        // Only what lives on this volume frees space on it.
        .filter(|master| device_of(&master.path) == Some(device))
        .collect();
    masters.sort_by_key(|master| (master.referenced, master.last_used));
    masters
        .into_iter()
        .map(|master| Candidate {
            paths: vec![master.path],
            bytes: master.bytes,
            last_used: master.last_used,
        })
        .collect()
}

/// Every image preview not used in the last few minutes, least recently
/// used first.
fn preview_candidates(caches: &[&Path], now: SystemTime) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for cache in caches {
        for category in PREVIEW_CATEGORIES {
            let Ok(entries) = std::fs::read_dir(cache.join(category)) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let last_used = metadata
                    .accessed()
                    .or_else(|_| metadata.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                if now.duration_since(last_used).is_ok_and(|age| age < RECENT) {
                    continue;
                }
                candidates.push(Candidate {
                    paths: vec![entry.path()],
                    bytes: metadata.len(),
                    last_used,
                });
            }
        }
    }
    candidates.sort_by_key(|candidate| candidate.last_used);
    candidates
}

/// What the server prepared and rendered of PSF Studio pictures and has not
/// used in the last few minutes, least recently used first: tile stores
/// with their tool results, and rendered files. A store takes minutes to
/// prepare again, so these go after the image previews.
fn studio_candidates(
    caches: &[&Path],
    now: SystemTime,
    in_use: &HashSet<PathBuf>,
) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = caches
        .iter()
        .flat_map(|cache| {
            crate::server::stack_preview::studio_render::sweep::candidates(
                cache, now, RECENT, in_use,
            )
        })
        .map(|cullable| Candidate {
            paths: cullable.paths,
            bytes: cullable.bytes,
            last_used: cullable.last_used,
        })
        .collect();
    candidates.sort_by_key(|candidate| candidate.last_used);
    candidates
}

/// Stack resume checkpoints a day old or more, oldest first: they only
/// save work if a stopped build resumes, and the stack they lead to is kept.
/// A checkpoint's files (its context and its manifest) go together.
fn checkpoint_candidates(stack_roots: &[&Path], now: SystemTime) -> Vec<Candidate> {
    let mut groups: HashMap<PathBuf, Candidate> = HashMap::new();
    for stack_root in stack_roots {
        let directory = storage::stack_folder(stack_root, storage::stack_kind::RESUME);
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.split('.').next().unwrap_or(&name).to_string();
            let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let group = groups.entry(directory.join(stem)).or_insert(Candidate {
                paths: Vec::new(),
                bytes: 0,
                last_used: modified,
            });
            group.bytes += tree_bytes(&path);
            group.last_used = group.last_used.max(modified);
            group.paths.push(path);
        }
    }
    let mut candidates = groups
        .into_values()
        .filter(|group| {
            now.duration_since(group.last_used)
                .is_ok_and(|age| age >= CHECKPOINT_AGE)
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|candidate| candidate.last_used);
    candidates
}

fn remove(path: &Path) -> bool {
    let removed = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match removed {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            tracing::warn!("could not cull {}: {error}", path.display());
            false
        }
    }
}

#[derive(Default, Clone, Copy)]
struct CacheSizes {
    previews: u64,
    stacks: u64,
    calibration: u64,
    other: u64,
}

impl CacheSizes {
    /// Count one storage folder, whichever kinds live in it, by the names
    /// of what it holds.
    fn add(&mut self, folder: &Path) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let bytes = tree_bytes(&entry.path());
            let name = name.to_string_lossy();
            if PREVIEW_CATEGORIES.contains(&name.as_ref()) {
                self.previews += bytes;
            } else if StorageKind::Stacks
                .database_folders()
                .contains(&name.as_ref())
            {
                self.stacks += bytes;
            } else if StorageKind::Calibration
                .database_folders()
                .contains(&name.as_ref())
            {
                self.calibration += bytes;
            } else {
                self.other += bytes;
            }
        }
    }
}

pub(crate) fn tree_bytes(path: &Path) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !metadata.is_dir() {
        return metadata.len();
    }
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| tree_bytes(&entry.path()))
                .sum()
        })
        .unwrap_or(0)
}

/// A volume's space as `df` reports it.
#[derive(Debug, Clone, Copy)]
struct Usage {
    total: u64,
    used: u64,
    /// What an unprivileged writer may still use.
    available: u64,
}

impl Usage {
    fn percent(&self) -> f64 {
        let usable = self.used + self.available;
        if usable == 0 {
            0.0
        } else {
            self.used as f64 * 100.0 / usable as f64
        }
    }

    /// Bytes to free to bring use down to `percent`.
    fn bytes_over(&self, percent: f64) -> u64 {
        let usable = (self.used + self.available) as f64;
        let allowed = usable * percent / 100.0;
        (self.used as f64 - allowed).max(0.0) as u64
    }
}

/// The limit already resolved for a volume shared with other managed storage.
pub(crate) fn limit_on_path(budget: &CacheBudget, path: &Path) -> Option<u8> {
    device_of(path).and_then(|device| budget.volume_limits.lock().unwrap().get(&device).copied())
}

/// Current volume use and bytes needed to reach two points below a limit.
pub(crate) fn usage_for_path(path: &Path, limit: u8) -> Option<(f64, u64)> {
    volume_usage(path).map(|usage| {
        (
            usage.percent(),
            usage.bytes_over((f64::from(limit).min(100.0) - HEADROOM_PERCENT).max(0.0)),
        )
    })
}

/// Bytes free to this process on the volume holding `path`, when the
/// platform says.
pub(crate) fn available_bytes(path: &Path) -> Option<u64> {
    volume_usage(path).map(|usage| usage.available)
}

#[cfg(unix)]
fn volume_usage(path: &Path) -> Option<Usage> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid NUL-terminated path and a zeroed statvfs to fill.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    let block = stats.f_frsize as u64;
    let total = stats.f_blocks as u64 * block;
    let free = stats.f_bfree as u64 * block;
    Some(Usage {
        total,
        used: total.saturating_sub(free),
        available: stats.f_bavail as u64 * block,
    })
}

#[cfg(windows)]
fn volume_usage(path: &Path) -> Option<Usage> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: a NUL-terminated path and three writable counters.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            &mut total,
            &mut free,
        )
    } == 0
    {
        return None;
    }
    Some(Usage {
        total,
        available,
        used: total.saturating_sub(free),
    })
}

#[cfg(not(any(unix, windows)))]
fn volume_usage(_path: &Path) -> Option<Usage> {
    None
}

#[cfg(unix)]
pub(crate) fn device_of(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|metadata| metadata.dev())
}

/// The serial number of the volume holding `path`, which Windows gives in
/// place of a device number.
#[cfg(windows)]
pub(crate) fn device_of(path: &Path) -> Option<u64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    };
    // Opened as `fs::metadata` opens it: no access asked, and a folder may
    // be opened only with backup semantics.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: BY_HANDLE_FILE_INFORMATION is plain data, valid when zeroed.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a handle that stays open until the call returns, and a struct
    // for the call to fill.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    Some(u64::from(info.dwVolumeSerialNumber))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn device_of(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_is_counted_as_df_counts_it() {
        // 100 used, 50 reserved for root, 50 available: df says 66.7%.
        let usage = Usage {
            total: 200,
            used: 100,
            available: 50,
        };
        assert!((usage.percent() - 66.666).abs() < 0.01);
        // Down to 50% of the 150 a writer can use means 75 used.
        assert_eq!(usage.bytes_over(50.0), 25);
        assert_eq!(usage.bytes_over(90.0), 0);
    }

    #[test]
    fn previews_are_culled_least_recently_used_first_and_stacks_never() {
        let cache = tempfile::tempdir().unwrap();
        let previews = cache.path().join("previews");
        let stacks = cache.path().join("stack-previews").join("a".repeat(64));
        std::fs::create_dir_all(&previews).unwrap();
        std::fs::create_dir_all(&stacks).unwrap();
        let now = SystemTime::now();
        let hours = |count: u64| now - Duration::from_secs(count * 3600);
        for (name, used) in [
            ("old.png", hours(48)),
            ("newer.png", hours(5)),
            ("now.png", now),
        ] {
            let path = previews.join(name);
            std::fs::write(&path, vec![0u8; 1000]).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_accessed(used))
                .unwrap();
        }
        std::fs::write(stacks.join("group-0.fits"), vec![0u8; 5000]).unwrap();
        let caches = [cache.path()];
        let candidates = preview_candidates(&caches, now);
        let names = candidates
            .iter()
            .map(|candidate| {
                candidate.paths[0]
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        // The one on screen is spared; the stack is not a candidate at all.
        assert_eq!(names, ["old.png", "newer.png"]);
        assert!(checkpoint_candidates(&caches, now).is_empty());

        let mut sizes = CacheSizes::default();
        sizes.add(cache.path());
        assert_eq!(sizes.previews, 3000);
        assert_eq!(sizes.stacks, 5000);
    }

    fn aged(path: &Path, bytes: usize, age: Duration) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
        let then = SystemTime::now() - age;
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(then)
                    .set_modified(then),
            )
            .unwrap();
    }

    #[test]
    fn a_volume_culls_only_what_lives_on_it() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache/db");
        let stacks = temp.path().join("stacks/db");
        let old = Duration::from_secs(3 * 86_400);
        aged(&cache.join("previews/old.png"), 100, old);
        // A cache folder's stray checkpoint and a stack folder's stray preview
        // belong to kinds that do not live there.
        aged(&cache.join("stack-previews/resume/a.json"), 100, old);
        aged(&stacks.join("previews/stray.png"), 100, old);
        aged(&stacks.join("stack-previews/resume/b.json"), 100, old);
        aged(&stacks.join("stack-previews/job/group-0.fits"), 100, old);
        let folders = [
            Folder {
                database: "Rig".into(),
                path: cache.clone(),
                root: cache.clone(),
                kinds: vec![StorageKind::Cache, StorageKind::Calibration],
                context: None,
            },
            Folder {
                database: "Rig".into(),
                path: stacks.clone(),
                root: stacks.clone(),
                kinds: vec![StorageKind::Stacks],
                context: None,
            },
        ];
        let device = device_of(temp.path()).unwrap();

        // A limit of 0% asks for everything that may go.
        let report = report_volume(
            &Sizes::default(),
            device,
            &folders,
            0,
            &|| None,
            &HashSet::new,
        )
        .unwrap();

        assert_eq!(report.culled_files, 2);
        assert!(!cache.join("previews/old.png").exists());
        assert!(!stacks.join("stack-previews/resume/b.json").exists());
        assert!(cache.join("stack-previews/resume/a.json").exists());
        assert!(stacks.join("previews/stray.png").exists());
        assert!(stacks.join("stack-previews/job/group-0.fits").exists());
        assert_eq!(
            report.kinds,
            vec![
                StorageKind::Cache,
                StorageKind::Stacks,
                StorageKind::Calibration
            ]
        );
    }

    /// A volume's row shows the cache folder its databases share, not the
    /// first database's folder inside it.
    #[test]
    fn a_volume_is_shown_by_the_folder_holding_its_databases() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let stacks = temp.path().join("stacks");
        let folder = |path: PathBuf, id: &str| {
            std::fs::create_dir_all(&path).unwrap();
            Folder {
                database: id.into(),
                root: root_of(&path, id),
                path,
                kinds: vec![StorageKind::Cache],
                context: None,
            }
        };
        let device = device_of(temp.path()).unwrap();
        let shown = |folders: &[Folder]| heading(folders, device).unwrap();

        let one = folder(cache.join("db-e075b4ec"), "db-e075b4ec");
        let two = folder(cache.join("imaging-rig"), "imaging-rig");
        assert_eq!(shown(std::slice::from_ref(&one)), cache);
        assert_eq!(shown(&[one.clone(), two.clone()]), cache);
        // Stacks in a folder of their own on the same disk: the folder that
        // holds both.
        let stacked = folder(stacks.join("db-e075b4ec"), "db-e075b4ec");
        assert_eq!(shown(&[one, two, stacked]), temp.path());
        // A folder not named for its database is a chosen folder itself.
        let own = folder(temp.path().join("rig-cache"), "db-e075b4ec");
        assert_eq!(shown(&[own]), temp.path().join("rig-cache"));
        // A relative cache folder stays as it was written.
        assert_eq!(
            root_of(Path::new("./cache/db-e075b4ec"), "db-e075b4ec"),
            Path::new("./cache")
        );
        assert_eq!(
            root_of(Path::new("db-e075b4ec"), "db-e075b4ec"),
            Path::new("db-e075b4ec")
        );
    }

    /// The pass groups folders by volume, and takes a master only from the
    /// volume it frees, so a folder and a file must both give the volume.
    #[test]
    fn folders_and_files_on_one_volume_give_the_same_device() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let master = temp.path().join("masters/dark.xisf");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir_all(master.parent().unwrap()).unwrap();
        std::fs::write(&master, b"master").unwrap();

        let device = device_of(&cache);
        assert!(device.is_some());
        assert_eq!(device_of(&master), device);
        assert_eq!(device_of(temp.path()), device);
        assert_eq!(device_of(&temp.path().join("missing")), None);
    }

    #[test]
    fn stacks_and_masters_share_the_cache_limit_unless_they_have_their_own() {
        configure(Some(&crate::db_registry::StorageSettings {
            max_volume_percent: Some(80),
            stack_max_volume_percent: Some(95),
            ..Default::default()
        }));
        assert_eq!(limit_for(StorageKind::Cache), 80);
        assert_eq!(limit_for(StorageKind::Stacks), 95);
        assert_eq!(limit_for(StorageKind::Calibration), 80);
        let folder = |kinds: Vec<StorageKind>| Folder {
            database: "Rig".into(),
            path: PathBuf::new(),
            root: PathBuf::new(),
            kinds,
            context: None,
        };
        // A volume holding two folders uses the lower limit.
        assert_eq!(volume_limit(&[folder(vec![StorageKind::Stacks])]), 95);
        assert_eq!(
            volume_limit(&[
                folder(vec![StorageKind::Stacks]),
                folder(vec![StorageKind::Cache])
            ]),
            80
        );
        configure(None);
        assert_eq!(limit_for(StorageKind::Stacks), DEFAULT_MAX_VOLUME_PERCENT);
    }

    #[test]
    fn pre_generation_stops_where_the_cull_would_start_clearing() {
        let at = |percent: u64| Usage {
            total: 100,
            used: percent,
            available: 100 - percent,
        };
        assert!(room_at(at(80), 90));
        // 88% is inside the band the cull clears down to (two points under
        // 90%), so previews written now would only be culled again.
        assert!(!room_at(at(88), 90));
        assert!(!room_at(at(95), 90));
    }

    #[test]
    fn a_checkpoints_files_are_culled_together_once_a_day_old() {
        let cache = tempfile::tempdir().unwrap();
        let resume = cache.path().join("stack-previews").join("resume");
        std::fs::create_dir_all(&resume).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3 * 86_400);
        for name in ["aaa.seiza-stack", "aaa.json", "bbb.seiza-stack", "bbb.json"] {
            let path = resume.join(name);
            std::fs::write(&path, vec![0u8; 100]).unwrap();
            if name.starts_with("aaa") {
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(old))
                    .unwrap();
            }
        }
        let candidates = checkpoint_candidates(&[cache.path()], SystemTime::now());
        // Only the old checkpoint, both of its files in one candidate.
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].paths.len(), 2);
        assert_eq!(candidates[0].bytes, 200);
    }

    /// A PSF Studio picture's store goes with its record, sources and tool
    /// results, and a rendered file with its record; what a render read in
    /// the last few minutes stays.
    #[test]
    fn a_studio_pictures_store_and_renders_are_culled_once_unused() {
        let cache = tempfile::tempdir().unwrap();
        let folder = cache
            .path()
            .join("studio")
            .join("0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0");
        let renders = folder.join("renders");
        std::fs::create_dir_all(&renders).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3 * 86_400);
        let aged = |path: &Path| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_modified(old)
                        .set_accessed(old),
                )
                .unwrap();
        };
        for (name, used) in [("old", true), ("in-use", false)] {
            let store = folder.join(format!("{name}.pgtiles"));
            std::fs::write(&store, vec![0u8; 1000]).unwrap();
            std::fs::write(folder.join(format!("{name}.prepared.json")), b"{}").unwrap();
            std::fs::create_dir_all(folder.join(format!("{name}.late"))).unwrap();
            std::fs::write(
                folder.join(format!("{name}.late/result.fits")),
                vec![0u8; 400],
            )
            .unwrap();
            let render = renders.join(format!("{name}.png"));
            std::fs::write(&render, vec![0u8; 100]).unwrap();
            std::fs::write(renders.join(format!("{name}.json")), b"{}").unwrap();
            if used {
                aged(&store);
                aged(&render);
            }
        }
        let candidates = studio_candidates(&[cache.path()], SystemTime::now(), &HashSet::new());
        assert_eq!(candidates.len(), 2);
        let bytes: Vec<u64> = candidates.iter().map(|candidate| candidate.bytes).collect();
        assert!(bytes.contains(&1402) && bytes.contains(&102), "{bytes:?}");
        for candidate in &candidates {
            assert!(candidate
                .paths
                .iter()
                .all(|path| path.to_string_lossy().contains("old")));
            assert!(candidate.paths.iter().filter(|path| remove(path)).count() >= 2);
        }
        assert!(!folder.join("old.pgtiles").exists() && !folder.join("old.late").exists());
        assert!(folder.join("in-use.pgtiles").exists() && renders.join("in-use.png").exists());
        assert!(studio_candidates(&[cache.path()], SystemTime::now(), &HashSet::new()).is_empty());
    }

    #[test]
    fn serving_a_preview_moves_only_its_access_time() {
        let cache = tempfile::tempdir().unwrap();
        let path = cache.path().join("served.png");
        std::fs::write(&path, b"png").unwrap();
        let long_ago = SystemTime::now() - Duration::from_secs(10 * 86_400);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_accessed(long_ago)
                    .set_modified(long_ago),
            )
            .unwrap();
        note_served(&path);
        let metadata = std::fs::metadata(&path).unwrap();
        let accessed = metadata.accessed().unwrap();
        assert!(SystemTime::now().duration_since(accessed).unwrap() < Duration::from_secs(60));
        let modified = metadata.modified().unwrap();
        assert!(SystemTime::now().duration_since(modified).unwrap() > Duration::from_secs(86_400));
    }
}
