//! What one catalog knows about its files: the folder index (the
//! directory tree), which projects and targets have files, the progress of
//! a refresh, and the checks on frames that arrive from a remote upload or
//! a Target Scheduler pull after their rows.

use psf_stacking::ids::ImageId;
use psf_guard_core::catalog::lock_recover;
use psf_stacking::directory_tree::DirectoryTree;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as TokioMutex;

/// A catalog as the file lookups read it: its paths and connection, what it
/// knows about its files, and its directory tree.
pub trait FileCatalog: Send + Sync {
    /// The catalog's paths and connection.
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog;
    /// What the catalog knows about its files.
    fn files(&self) -> &CatalogFiles;
    /// The folders and files below the image folders, as last scanned. A
    /// stale tree is returned while a rescan runs.
    fn directory_tree(&self) -> anyhow::Result<Arc<DirectoryTree>>;
}

impl<T: FileCatalog + ?Sized> FileCatalog for Arc<T> {
    fn catalog(&self) -> &psf_guard_core::catalog::Catalog {
        (**self).catalog()
    }
    fn files(&self) -> &CatalogFiles {
        (**self).files()
    }
    fn directory_tree(&self) -> anyhow::Result<Arc<DirectoryTree>> {
        (**self).directory_tree()
    }
}

/// A catalog whose automatic stacks can be read: its stack files, scores
/// and pictures.
pub trait StackedCatalog: FileCatalog {
    /// The same catalog as the stack-preview crate reads it.
    fn stack_catalog(&self) -> &dyn psf_guard_stack_preview::catalog::StackCatalog;
}

impl<T: StackedCatalog + ?Sized> StackedCatalog for Arc<T> {
    fn stack_catalog(&self) -> &dyn psf_guard_stack_preview::catalog::StackCatalog {
        (**self).stack_catalog()
    }
}

/// A frame whose row a Target Scheduler pull changed, and whose file may
/// arrive shortly after the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteArrival {
    pub id: i32,
    pub project_id: psf_stacking::ids::ProjectId,
    pub target_id: psf_stacking::ids::TargetId,
    pub acquired_date: Option<i64>,
}

const MAX_REMOTE_IMAGE_VERIFICATIONS: usize = 4096;

const MAX_REMOTE_FILE_VERIFICATIONS: usize = 4096;

const DELAYED_REMOTE_IMAGE_GRACE: Duration = Duration::from_secs(10 * 60);

const DELAYED_REMOTE_IMAGE_BACKOFF_SECS: [u64; 3] = [1, 2, 5];

const MAX_DELAYED_REMOTE_IMAGES: usize = 4096;

#[derive(Debug, Clone)]
struct DelayedRemoteImage {
    expires_at: Instant,
    next_probe_at: Instant,
    backoff_step: usize,
    observed_source: Option<ArrivalSourceFingerprint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ArrivalSourceFingerprint {
    canonical_path: PathBuf,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RemoteImageFileIdentity {
    canonical_path: PathBuf,
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    changed_seconds: i64,
    #[cfg(unix)]
    changed_nanoseconds: i64,
    #[cfg(windows)]
    volume_serial_number: Option<u32>,
    #[cfg(windows)]
    file_index: Option<u64>,
    #[cfg(windows)]
    creation_time: u64,
    #[cfg(windows)]
    change_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RemoteImageVerification {
    identity: RemoteImageFileIdentity,
    expected_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RemoteImageVerificationKey {
    identity: RemoteImageFileIdentity,
    expected_sha256: String,
}

pub fn remote_image_file_identity(path: &Path) -> Option<RemoteImageFileIdentity> {
    let metadata = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt as _;
    #[cfg(windows)]
    let (volume_serial_number, file_index, change_time) = windows_file_identity(path)?;
    Some(RemoteImageFileIdentity {
        canonical_path: std::fs::canonicalize(path).ok()?,
        len: metadata.len(),
        modified: metadata.modified().ok(),
        #[cfg(unix)]
        device: metadata.dev(),
        #[cfg(unix)]
        inode: metadata.ino(),
        #[cfg(unix)]
        changed_seconds: metadata.ctime(),
        #[cfg(unix)]
        changed_nanoseconds: metadata.ctime_nsec(),
        #[cfg(windows)]
        volume_serial_number: Some(volume_serial_number),
        #[cfg(windows)]
        file_index: Some(file_index),
        #[cfg(windows)]
        creation_time: {
            use std::os::windows::fs::MetadataExt as _;
            metadata.creation_time()
        },
        #[cfg(windows)]
        change_time,
    })
}

#[cfg(windows)]
fn windows_file_identity(path: &Path) -> Option<(u32, u64, i64)> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
    };

    let file = std::fs::File::open(path).ok()?;
    let handle = file.as_raw_handle() as HANDLE;
    let mut information = unsafe { std::mem::zeroed::<BY_HANDLE_FILE_INFORMATION>() };
    let success = unsafe { GetFileInformationByHandle(handle, &mut information) };
    if success == 0 {
        return None;
    }
    let file_index =
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow);
    let mut basic_information = FILE_BASIC_INFO::default();
    let basic_success = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            std::ptr::addr_of_mut!(basic_information).cast::<std::ffi::c_void>(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if basic_success == 0 {
        return None;
    }
    Some((
        information.dwVolumeSerialNumber,
        file_index,
        basic_information.ChangeTime,
    ))
}

fn arrival_source_fingerprint(path: &Path) -> Option<ArrivalSourceFingerprint> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(ArrivalSourceFingerprint {
        canonical_path: std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn advance_delayed_probe(arrival: &mut DelayedRemoteImage, now: Instant) {
    let delay = DELAYED_REMOTE_IMAGE_BACKOFF_SECS[arrival
        .backoff_step
        .min(DELAYED_REMOTE_IMAGE_BACKOFF_SECS.len() - 1)];
    arrival.next_probe_at = now + Duration::from_secs(delay);
    arrival.backoff_step =
        (arrival.backoff_step + 1).min(DELAYED_REMOTE_IMAGE_BACKOFF_SECS.len() - 1);
}

/// A file a request found for one project and target while a refresh ran,
/// kept so the refresh's result cannot hide it.
#[derive(Debug, Clone, Copy)]
pub struct FileCheckAddition {
    has_files: bool,
    latest_image_date: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayedFileProbe {
    NotPending,
    Wait,
    Probe,
}

pub fn publish_directory_tree_cache(
    cache: &RwLock<Option<Arc<DirectoryTree>>>,
    additions: &RwLock<HashSet<PathBuf>>,
    mut rebuilt: DirectoryTree,
) -> Arc<DirectoryTree> {
    // Lock order matches record_resolved_image_file. The filesystem scan is
    // already finished; only small in-memory merges happen while held.
    let mut additions = additions.write().unwrap();
    // The set is normally tiny. Check liveness before taking the tree cache
    // lock so a file deleted while the scan ran is not published as a stale
    // positive, and no filesystem call runs under the tree write lock.
    let live_additions: Vec<PathBuf> = additions
        .iter()
        .filter(|path| path.is_file())
        .cloned()
        .collect();
    let mut cache = cache.write().unwrap();
    for path in &live_additions {
        rebuilt.insert_file(path);
    }
    let rebuilt = Arc::new(rebuilt);
    *cache = Some(Arc::clone(&rebuilt));
    additions.clear();
    rebuilt
}

pub fn publish_file_check_cache(
    cache: &RwLock<FileCheckCache>,
    additions: &RwLock<HashMap<(i32, i32), FileCheckAddition>>,
    projects_with_files: HashMap<psf_stacking::ids::ProjectId, bool>,
    project_latest_image_dates: HashMap<psf_stacking::ids::ProjectId, i64>,
    targets_with_files: HashMap<psf_stacking::ids::TargetId, bool>,
    organization_revision: u64,
) {
    // Lock order matches record_resolved_image_file. A request that proves a
    // late file while this refresh is publishing either lands in this merge
    // or waits and patches the published snapshot immediately afterwards.
    let mut additions = additions.write().unwrap();
    let mut cache = cache.write().unwrap();
    if cache.organization_revision != organization_revision {
        return;
    }
    cache.projects_with_files = projects_with_files;
    cache.project_latest_image_dates = project_latest_image_dates;
    cache.targets_with_files = targets_with_files;
    cache.has_initial_data = true;
    for (&(project_id, target_id), addition) in additions.iter() {
        if addition.has_files {
            cache.record_resolved_image(project_id, target_id, addition.latest_image_date);
        } else {
            cache.projects_with_files.entry(psf_stacking::ids::ProjectId(project_id)).or_insert(false);
            cache.targets_with_files.entry(psf_stacking::ids::TargetId(target_id)).or_insert(false);
            if let Some(acquired_date) = addition.latest_image_date {
                cache
                    .project_latest_image_dates
                    .entry(psf_stacking::ids::ProjectId(project_id))
                    .and_modify(|latest| *latest = (*latest).max(acquired_date))
                    .or_insert(acquired_date);
            }
        }
    }
    additions.clear();
    cache.last_updated = std::time::Instant::now();
}

#[derive(Debug, Clone, PartialEq)]
pub enum RefreshStatus {
    /// No refresh needed, cache is fresh
    NotNeeded,
    /// Refresh in progress, serve stale data if available
    InProgressServeStale,
    /// Refresh in progress, no data available - frontend should wait/show loading
    InProgressWait,
    /// Cache is empty and no refresh in progress - need to start refresh
    NeedsRefresh,
}

#[derive(Clone)]
pub struct FileCheckCache {
    pub projects_with_files: HashMap<psf_stacking::ids::ProjectId, bool>,
    pub project_latest_image_dates: HashMap<psf_stacking::ids::ProjectId, i64>,
    pub targets_with_files: HashMap<psf_stacking::ids::TargetId, bool>,
    pub last_updated: Instant,
    pub cache_duration: Duration,
    pub refresh_in_progress: bool,
    pub has_initial_data: bool,
    pub refresh_progress: RefreshProgress,
    pub organization_revision: u64,
    /// The next refresh is one a person asked for, as Refresh does: the job
    /// line lists it under their work rather than as automatic.
    pub refresh_requested: bool,
}

#[derive(Clone, Debug)]
pub struct RefreshProgress {
    pub stage: RefreshStage,
    pub start_time: Option<Instant>,
    pub directories_total: usize,
    pub directories_processed: usize,
    pub current_directory_name: Option<String>,
    pub files_scanned: usize, // Files discovered during directory scanning
    pub projects_total: usize,
    pub projects_processed: usize,
    pub current_project_name: Option<String>,
    pub targets_total: usize,
    pub targets_processed: usize,
    pub files_found: usize,
    pub files_missing: usize,
    /// A person asked for this refresh. Otherwise it is automatic: the
    /// cache expired, or the server started.
    pub requested: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RefreshStage {
    Idle,
    InitializingDirectoryTree,
    LoadingProjects,
    ProcessingProjects,
    ProcessingTargets,
    UpdatingCache,
    Completed,
}

impl Default for RefreshProgress {
    fn default() -> Self {
        Self {
            stage: RefreshStage::Idle,
            start_time: None,
            directories_total: 0,
            directories_processed: 0,
            current_directory_name: None,
            files_scanned: 0,
            projects_total: 0,
            projects_processed: 0,
            current_project_name: None,
            targets_total: 0,
            targets_processed: 0,
            files_found: 0,
            files_missing: 0,
            requested: false,
        }
    }
}

impl RefreshProgress {
    pub fn start_refresh(&mut self) {
        *self = Self {
            stage: RefreshStage::InitializingDirectoryTree,
            start_time: Some(Instant::now()),
            ..Default::default()
        };
    }

    pub fn set_stage(&mut self, stage: RefreshStage) {
        self.stage = stage;
    }

    pub fn set_directories_info(&mut self, total: usize) {
        self.directories_total = total;
        self.directories_processed = 0;
    }

    pub fn process_directory(&mut self, directory_name: &str) {
        self.current_directory_name = Some(directory_name.to_string());
    }

    pub fn complete_directory(&mut self) {
        self.directories_processed += 1;
    }

    pub fn set_projects_info(&mut self, total: usize) {
        self.projects_total = total;
        self.projects_processed = 0;
        self.stage = RefreshStage::ProcessingProjects;
    }

    pub fn process_project(&mut self, project_name: &str) {
        self.current_project_name = Some(project_name.to_string());
    }

    pub fn complete_project(&mut self, has_files: bool, files_found: usize, files_missing: usize) {
        self.projects_processed += 1;
        if has_files {
            self.files_found += files_found;
            self.files_missing += files_missing;
        }
    }

    pub fn set_targets_info(&mut self, additional_targets: usize) {
        self.targets_total += additional_targets;
        if self.stage != RefreshStage::ProcessingTargets {
            self.stage = RefreshStage::ProcessingTargets;
        }
    }

    pub fn complete_target(&mut self, has_files: bool, files_found: usize, files_missing: usize) {
        self.targets_processed += 1;
        if has_files {
            self.files_found += files_found;
            self.files_missing += files_missing;
        }
    }

    pub fn complete_refresh(&mut self) {
        self.stage = RefreshStage::Completed;
        self.current_project_name = None;
        self.current_directory_name = None;
    }

    pub fn update_files_scanned(&mut self, files_scanned: usize) {
        self.files_scanned = files_scanned;
    }

    pub fn get_progress_percentage(&self) -> f32 {
        match self.stage {
            RefreshStage::Idle => 0.0,
            RefreshStage::InitializingDirectoryTree => {
                if self.directories_total > 0 {
                    2.0 + (self.directories_processed as f32 / self.directories_total as f32) * 8.0
                } else {
                    5.0
                }
            }
            RefreshStage::LoadingProjects => 10.0,
            RefreshStage::ProcessingProjects => {
                if self.projects_total > 0 {
                    15.0 + (self.projects_processed as f32 / self.projects_total as f32) * 50.0
                } else {
                    15.0
                }
            }
            RefreshStage::ProcessingTargets => {
                if self.targets_total > 0 {
                    65.0 + (self.targets_processed as f32 / self.targets_total as f32) * 25.0
                } else {
                    65.0
                }
            }
            RefreshStage::UpdatingCache => 95.0,
            RefreshStage::Completed => 100.0,
        }
    }

    pub fn get_elapsed_time(&self) -> Option<Duration> {
        self.start_time.map(|start| start.elapsed())
    }
}

impl Default for FileCheckCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FileCheckCache {
    pub fn new() -> Self {
        Self {
            projects_with_files: HashMap::new(),
            project_latest_image_dates: HashMap::new(),
            targets_with_files: HashMap::new(),
            last_updated: Instant::now(),
            cache_duration: Duration::from_secs(60), // 1 minute cache
            refresh_in_progress: false,
            has_initial_data: false,
            refresh_progress: RefreshProgress::default(),
            organization_revision: 0,
            refresh_requested: false,
        }
    }

    pub fn is_expired(&self) -> bool {
        self.last_updated.elapsed() > self.cache_duration
    }

    pub fn clear(&mut self) {
        self.projects_with_files.clear();
        self.project_latest_image_dates.clear();
        self.targets_with_files.clear();
        self.last_updated = Instant::now();
        self.refresh_in_progress = false;
        self.has_initial_data = false;
        self.refresh_progress = RefreshProgress::default();
        self.refresh_requested = false;
    }

    pub fn mark_refresh_started(&mut self) {
        self.refresh_in_progress = true;
        self.refresh_progress.start_refresh();
        self.refresh_progress.requested = std::mem::take(&mut self.refresh_requested);
    }

    pub fn mark_refresh_completed(&mut self) {
        self.refresh_in_progress = false;
        // Only publication can mark data fresh. A completed refresh may have
        // failed or been discarded after catalog organization changed it.
        self.refresh_progress.complete_refresh();
    }

    pub fn should_serve_stale(&self) -> bool {
        // Serve stale data if we have initial data and refresh is in progress
        self.has_initial_data && self.refresh_in_progress
    }

    /// Fold one newly resolved image into an already initialized navigation
    /// cache without turning the discovery into a full refresh.
    pub fn record_resolved_image(
        &mut self,
        project_id: psf_stacking::ids::ProjectId,
        target_id: psf_stacking::ids::TargetId,
        acquired_date: Option<i64>,
    ) {
        // A partial map must not masquerade as the initial full scan. The
        // running refresh will include the file through the directory tree,
        // or a later request will record it after initialization completes.
        if !self.has_initial_data {
            return;
        }
        self.projects_with_files.insert(project_id, true);
        self.targets_with_files.insert(target_id, true);
        if let Some(acquired_date) = acquired_date {
            self.project_latest_image_dates
                .entry(project_id)
                .and_modify(|latest| *latest = (*latest).max(acquired_date))
                .or_insert(acquired_date);
        }
        // Deliberately leave last_updated alone. One positive observation does
        // not make every other cached file check fresh.
    }

    pub fn get_refresh_status(&self) -> RefreshStatus {
        if self.refresh_in_progress {
            if self.has_initial_data {
                RefreshStatus::InProgressServeStale
            } else {
                RefreshStatus::InProgressWait
            }
        } else if !self.has_initial_data || self.is_expired() {
            RefreshStatus::NeedsRefresh
        } else {
            RefreshStatus::NotNeeded
        }
    }
}

/// What one catalog knows about its files: the folder index, which images'
/// files were found, and remote-upload verifications. Clones share it.
#[derive(Clone)]
pub struct CatalogFiles {
    /// The frame size of each camera setup, read from one of its frames'
    /// headers, kept for the life of the server.
    pub frame_shapes: Arc<Mutex<crate::frame_shapes::FrameShapes>>,
    /// Whether each image's file was found, by project and target.
    pub file_check_cache: Arc<RwLock<FileCheckCache>>,
    /// The image folders' files, from the last scan.
    pub directory_tree_cache: Arc<RwLock<Option<Arc<DirectoryTree>>>>,
    /// Files proven by requests since the current tree scan began. A rebuild
    /// merges these just before publishing so it cannot overwrite a late hit.
    pub directory_tree_additions: Arc<RwLock<HashSet<PathBuf>>>,
    /// Navigation facts proven since the current file-cache refresh began.
    pub file_check_additions: Arc<RwLock<HashMap<(i32, i32), FileCheckAddition>>>,
    /// Images changed by a scheduler pull whose source files may arrive
    /// shortly afterwards. Status polling advances each entry through a
    /// bounded, nonblocking probe schedule; expired entries remain as strict
    /// identity markers until displaced by the bounded-cap policy.
    delayed_remote_images: Arc<Mutex<HashMap<ImageId, DelayedRemoteImage>>>,
    /// Content checks for files accepted through remote-upload provenance.
    /// The first resolver call hashes the file; later calls only compare its
    /// canonical path, size, modification time, and expected upload digest.
    remote_image_verifications: Arc<Mutex<HashMap<ImageId, RemoteImageVerification>>>,
    /// File-level index of the same completed checks. This lets two scheduler
    /// rows mapped to one file reuse the result without scanning every image.
    remote_file_verifications: Arc<Mutex<HashSet<RemoteImageVerificationKey>>>,
    /// Rendezvous locks for cold mapped-image content checks. Keys include the
    /// observed file identity and accepted digest so concurrent resolvers for
    /// the same large file share one hash, even if different scheduler rows
    /// refer to it. Weak values keep completed keys from accumulating.
    remote_image_verification_locks:
        Arc<Mutex<HashMap<RemoteImageVerificationKey, Weak<Mutex<()>>>>>,
    /// Serializes cold directory-tree builds so N concurrent requests on an
    /// empty cache share one filesystem scan instead of starting N.
    pub tree_build_lock: Arc<Mutex<()>>,
    /// Marked while a stale-revalidation or progress tree rebuild is
    /// scheduled or running.
    pub tree_rebuild_inflight: psf_stacking::concurrency::InFlight,
    /// Held while the file cache or folder index is refreshed.
    pub refresh_mutex: Arc<TokioMutex<()>>,
}

impl From<RefreshStatus> for psf_guard_api::response::ApiRefreshStatus {
    fn from(status: RefreshStatus) -> Self {
        match status {
            RefreshStatus::NotNeeded => psf_guard_api::response::ApiRefreshStatus::Ready,
            RefreshStatus::InProgressServeStale => {
                psf_guard_api::response::ApiRefreshStatus::Refreshing
            }
            RefreshStatus::InProgressWait => psf_guard_api::response::ApiRefreshStatus::Loading,
            RefreshStatus::NeedsRefresh => psf_guard_api::response::ApiRefreshStatus::Loading,
        }
    }
}

impl Default for CatalogFiles {
    fn default() -> Self {
        Self::new()
    }
}

impl CatalogFiles {
    /// A call that forgets the remote arrivals' checks, for when the
    /// catalog's file is opened again and the checks may describe the old
    /// file.
    pub fn remote_verification_reset(&self) -> impl Fn() + Send + Sync + 'static {
        let images = Arc::clone(&self.remote_image_verifications);
        let files = Arc::clone(&self.remote_file_verifications);
        move || {
            lock_recover(&images).clear();
            lock_recover(&files).clear();
        }
    }

    /// Empty caches, for a catalog just opened.
    pub fn new() -> Self {
        Self {
            frame_shapes: Arc::default(),
            file_check_cache: Arc::new(RwLock::new(FileCheckCache::new())),
            directory_tree_cache: Arc::new(RwLock::new(None)),
            directory_tree_additions: Arc::new(RwLock::new(HashSet::new())),
            file_check_additions: Arc::new(RwLock::new(HashMap::new())),
            delayed_remote_images: Arc::new(Mutex::new(HashMap::new())),
            remote_image_verifications: Arc::new(Mutex::new(HashMap::new())),
            remote_file_verifications: Arc::new(Mutex::new(HashSet::new())),
            remote_image_verification_locks: Arc::new(Mutex::new(HashMap::new())),
            tree_build_lock: Arc::new(Mutex::new(())),
            tree_rebuild_inflight: psf_stacking::concurrency::InFlight::default(),
            refresh_mutex: Arc::new(TokioMutex::new(())),
        }
    }

    pub fn try_mark_directory_tree_rebuild(
        &self,
    ) -> Option<psf_stacking::concurrency::InFlightClaim> {
        self.tree_rebuild_inflight.claim()
    }

    /// Drop the directory tree, so the next request scans the folders.
    /// `catalog_id` is for the log.
    pub fn clear_directory_tree_cache(&self, catalog_id: &str) {
        let mut cache = self.directory_tree_cache.write().unwrap();
        *cache = None;
        tracing::info!("Directory tree cache cleared for db={}", catalog_id);
    }

    pub fn remote_image_verification_is_current(
        &self,
        image_id: psf_stacking::ids::ImageId,
        identity: &RemoteImageFileIdentity,
        expected_sha256: &str,
    ) -> bool {
        lock_recover(&self.remote_image_verifications)
            .get(&image_id)
            .is_some_and(|verification| {
                verification.identity == *identity
                    && verification.expected_sha256 == expected_sha256
            })
    }

    pub fn remote_image_verification_is_known(
        &self,
        identity: &RemoteImageFileIdentity,
        expected_sha256: &str,
    ) -> bool {
        lock_recover(&self.remote_file_verifications).contains(&RemoteImageVerificationKey {
            identity: identity.clone(),
            expected_sha256: expected_sha256.to_ascii_lowercase(),
        })
    }

    pub fn remote_image_verification_lock(
        &self,
        identity: &RemoteImageFileIdentity,
        expected_sha256: &str,
    ) -> Arc<Mutex<()>> {
        let key = RemoteImageVerificationKey {
            identity: identity.clone(),
            expected_sha256: expected_sha256.to_ascii_lowercase(),
        };
        let mut locks = lock_recover(&self.remote_image_verification_locks);
        if let Some(lock) = locks.get(&key).and_then(Weak::upgrade) {
            return lock;
        }

        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(Mutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }

    pub fn record_remote_image_verification(
        &self,
        image_id: psf_stacking::ids::ImageId,
        identity: RemoteImageFileIdentity,
        expected_sha256: &str,
    ) {
        let expected_sha256 = expected_sha256.to_ascii_lowercase();
        let mut image_verifications = lock_recover(&self.remote_image_verifications);
        let evicted = if !image_verifications.contains_key(&image_id)
            && image_verifications.len() >= MAX_REMOTE_IMAGE_VERIFICATIONS
            && let Some(image_to_evict) = image_verifications.keys().next().copied()
        {
            image_verifications.remove(&image_to_evict)
        } else {
            None
        };
        let previous = image_verifications.insert(
            image_id,
            RemoteImageVerification {
                identity: identity.clone(),
                expected_sha256: expected_sha256.clone(),
            },
        );
        drop(image_verifications);

        let mut file_verifications = lock_recover(&self.remote_file_verifications);
        for stale in [evicted, previous].into_iter().flatten() {
            file_verifications.remove(&RemoteImageVerificationKey {
                identity: stale.identity,
                expected_sha256: stale.expected_sha256,
            });
        }
        if file_verifications.len() >= MAX_REMOTE_FILE_VERIFICATIONS
            && let Some(entry_to_evict) = file_verifications.iter().next().cloned()
        {
            file_verifications.remove(&entry_to_evict);
        }
        file_verifications.insert(RemoteImageVerificationKey {
            identity,
            expected_sha256,
        });
    }

    pub fn clear_remote_image_verification(&self, image_id: ImageId) {
        lock_recover(&self.remote_image_verifications).remove(&image_id);
    }

    pub fn get_directory_tree_stats(
        &self,
    ) -> Option<psf_stacking::directory_tree::DirectoryTreeStats> {
        let cache = self.directory_tree_cache.read().unwrap();
        cache.as_ref().map(|tree| tree.stats())
    }

    /// Record one source file that a request found after the cached tree was
    /// built. This updates only the proven path and its navigation rows; it
    /// does not reset either cache's age or scan the configured roots.
    pub fn record_resolved_image_file(
        &self,
        catalog_id: &str,
        image: &psf_stacking::models::AcquiredImage,
        path: &std::path::Path,
    ) {
        let tree_needs_update = self.tree_rebuild_inflight.is_marked() || {
            let cache = self.directory_tree_cache.read().unwrap();
            cache
                .as_ref()
                .is_none_or(|directory_tree| !directory_tree.contains_path(path))
        };
        let inserted = if tree_needs_update {
            let mut additions = self.directory_tree_additions.write().unwrap();
            let mut cache = self.directory_tree_cache.write().unwrap();
            let preserve_for_rebuild = self.tree_rebuild_inflight.is_marked() || cache.is_none();
            if preserve_for_rebuild {
                additions.insert(path.to_path_buf());
            }
            cache
                .as_mut()
                .is_some_and(|directory_tree| Arc::make_mut(directory_tree).insert_file(path))
        } else {
            false
        };

        let file_cache_needs_update = {
            let cache = self.file_check_cache.read().unwrap();
            cache.refresh_in_progress
                || !cache.has_initial_data
                || cache.projects_with_files.get(&image.project_id) != Some(&true)
                || cache.targets_with_files.get(&image.target_id) != Some(&true)
                || image.acquired_date.is_some_and(|acquired_date| {
                    cache
                        .project_latest_image_dates
                        .get(&image.project_id)
                        .is_none_or(|latest| *latest < acquired_date)
                })
        };
        if file_cache_needs_update {
            let mut additions = self.file_check_additions.write().unwrap();
            let mut cache = self.file_check_cache.write().unwrap();
            if cache.refresh_in_progress || !cache.has_initial_data {
                additions
                    .entry((image.project_id, image.target_id))
                    .and_modify(|addition| {
                        addition.has_files = true;
                        if image.acquired_date > addition.latest_image_date {
                            addition.latest_image_date = image.acquired_date;
                        }
                    })
                    .or_insert(FileCheckAddition {
                        has_files: true,
                        latest_image_date: image.acquired_date,
                    });
            }
            cache.record_resolved_image(
                image.project_id,
                image.target_id,
                image.acquired_date,
            );
        }
        if inserted {
            tracing::debug!(
                "Added delayed image {} to the directory cache for db={}",
                path.display(),
                catalog_id
            );
        }
    }

    /// Give acquired-image rows changed by a successful scheduler pull a
    /// bounded window in which their separately copied source files may
    /// arrive. Also seed navigation as known-but-missing immediately, so a
    /// fresh project or target is visible before the file cache refreshes.
    pub fn register_remote_image_arrivals(&self, changed_images: &[RemoteArrival]) {
        if changed_images.is_empty() {
            return;
        }
        let mut navigation: HashMap<(i32, i32), Option<i64>> = HashMap::new();
        let mut candidate_dates: HashMap<i32, i64> = HashMap::new();
        let mut newest = BinaryHeap::with_capacity(MAX_DELAYED_REMOTE_IMAGES + 1);
        for image in changed_images {
            let (image_id, project_id, target_id) = (image.id, image.project_id, image.target_id);
            navigation
                .entry((project_id, target_id))
                .and_modify(|latest| {
                    if image.acquired_date > *latest {
                        *latest = image.acquired_date;
                    }
                })
                .or_insert(image.acquired_date);

            candidate_dates
                .entry(image_id)
                .and_modify(|date| {
                    *date = (*date).max(image.acquired_date.unwrap_or(i64::MIN));
                })
                .or_insert(image.acquired_date.unwrap_or(i64::MIN));
        }
        for (image_id, acquired_date) in candidate_dates {
            newest.push(Reverse((acquired_date, image_id)));
            if newest.len() > MAX_DELAYED_REMOTE_IMAGES {
                newest.pop();
            }
        }

        {
            let mut additions = self.file_check_additions.write().unwrap();
            let mut cache = self.file_check_cache.write().unwrap();
            for (&(project_id, target_id), &acquired_date) in &navigation {
                if cache.refresh_in_progress || !cache.has_initial_data {
                    additions
                        .entry((project_id, target_id))
                        .and_modify(|addition| {
                            if acquired_date > addition.latest_image_date {
                                addition.latest_image_date = acquired_date;
                            }
                        })
                        .or_insert(FileCheckAddition {
                            has_files: false,
                            latest_image_date: acquired_date,
                        });
                }
                cache.projects_with_files.entry(psf_stacking::ids::ProjectId(project_id)).or_insert(false);
                cache.targets_with_files.entry(psf_stacking::ids::TargetId(target_id)).or_insert(false);
                if let Some(acquired_date) = acquired_date {
                    cache
                        .project_latest_image_dates
                        .entry(psf_stacking::ids::ProjectId(project_id))
                        .and_modify(|latest| *latest = (*latest).max(acquired_date))
                        .or_insert(acquired_date);
                }
            }
        }

        let now = Instant::now();
        let mut pending = self.delayed_remote_images.lock().unwrap();
        for Reverse((_, image_id)) in newest {
            pending.insert(
                ImageId(image_id),
                DelayedRemoteImage {
                    expires_at: now + DELAYED_REMOTE_IMAGE_GRACE,
                    next_probe_at: now,
                    backoff_step: 0,
                    observed_source: None,
                },
            );
        }
        if pending.len() > MAX_DELAYED_REMOTE_IMAGES {
            let mut by_recency: Vec<(ImageId, Instant)> = pending
                .iter()
                .map(|(&image_id, arrival)| (image_id, arrival.expires_at))
                .collect();
            by_recency.sort_unstable_by_key(|entry| Reverse(entry.1));
            let keep: HashSet<ImageId> = by_recency
                .into_iter()
                .take(MAX_DELAYED_REMOTE_IMAGES)
                .map(|(image_id, _)| image_id)
                .collect();
            pending.retain(|image_id, _| keep.contains(image_id));
        }
    }

    /// Advance one delayed source through its 1s, 2s, then 5s capped probe
    /// schedule. Callers do no filesystem work for `Wait`.
    pub fn delayed_file_probe(&self, image_id: ImageId) -> DelayedFileProbe {
        let now = Instant::now();
        let mut pending = self.delayed_remote_images.lock().unwrap();
        let Some(arrival) = pending.get_mut(&image_id) else {
            return DelayedFileProbe::NotPending;
        };
        if arrival.expires_at <= now {
            return DelayedFileProbe::NotPending;
        }
        if arrival.next_probe_at > now {
            return DelayedFileProbe::Wait;
        }
        advance_delayed_probe(arrival, now);
        DelayedFileProbe::Probe
    }

    /// Whether every consumer of this row must use remote-arrival identity
    /// validation. Unlike [`Self::delayed_file_probe`], this does not claim a
    /// probe or advance its backoff; analysis, stacking, and pre-generation
    /// still need the strict resolver while previews control polling cadence.
    /// The identity requirement remains after polling expires.
    pub fn requires_delayed_file_identity(&self, image_id: ImageId) -> bool {
        self.delayed_remote_images
            .lock()
            .unwrap()
            .contains_key(&image_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn expire_delayed_remote_image_for_test(&self, image_id: ImageId) {
        if let Some(arrival) = self
            .delayed_remote_images
            .lock()
            .unwrap()
            .get_mut(&image_id)
        {
            arrival.expires_at = Instant::now();
        }
    }

    /// Claim at most `limit` due probes for a status batch under one tracker
    /// lock. Oldest deadlines win, so deferred images are selected before the
    /// previous batch's probes become due again.
    pub fn delayed_file_probes_for_batch(
        &self,
        image_ids: &[psf_stacking::ids::ImageId],
        limit: usize,
    ) -> HashMap<i32, DelayedFileProbe> {
        let now = Instant::now();
        let requested: HashSet<i32> = image_ids.iter().copied().collect();
        let mut pending = self.delayed_remote_images.lock().unwrap();

        let mut result = HashMap::with_capacity(requested.len());
        let mut due = Vec::new();
        for image_id in requested {
            match pending.get(&ImageId(image_id)) {
                None => {
                    result.insert(image_id, DelayedFileProbe::NotPending);
                }
                Some(arrival) if arrival.expires_at <= now => {
                    result.insert(image_id, DelayedFileProbe::NotPending);
                }
                Some(arrival) if arrival.next_probe_at > now => {
                    result.insert(image_id, DelayedFileProbe::Wait);
                }
                Some(arrival) => {
                    result.insert(image_id, DelayedFileProbe::Wait);
                    due.push((arrival.next_probe_at, image_id));
                }
            }
        }
        due.sort_unstable();
        for (_, image_id) in due.into_iter().take(limit) {
            if let Some(arrival) = pending.get_mut(&ImageId(image_id)) {
                advance_delayed_probe(arrival, now);
                result.insert(image_id, DelayedFileProbe::Probe);
            }
        }
        result
    }

    /// Retire delayed-arrival polling after a completed artifact has been
    /// validated against the source's current fingerprint. The entry remains
    /// as a strict identity marker, so another consumer cannot later bind the
    /// row to a stale same-basename file if the validated source disappears.
    pub fn complete_delayed_file_probe(&self, image_id: ImageId, source_path: &Path) -> bool {
        let fingerprint = arrival_source_fingerprint(source_path);
        let mut pending = self.delayed_remote_images.lock().unwrap();
        let Some(arrival) = pending.get_mut(&image_id) else {
            return false;
        };
        if fingerprint.is_some() && arrival.observed_source.as_ref() == fingerprint.as_ref() {
            arrival.expires_at = Instant::now();
            true
        } else {
            false
        }
    }

    /// A tracked source must present the same path/size/mtime on two scheduled
    /// observations before decoding. This narrows the window where a copy
    /// pauses at a decodable prefix and would otherwise produce a permanent
    /// preview before more pixels arrive.
    pub fn delayed_source_is_stable(&self, image_id: ImageId, path: &Path) -> bool {
        let fingerprint = arrival_source_fingerprint(path);
        let mut pending = self.delayed_remote_images.lock().unwrap();
        let Some(arrival) = pending.get_mut(&image_id) else {
            return true;
        };
        if arrival.expires_at <= Instant::now() {
            return true;
        }
        if arrival.observed_source.as_ref() == fingerprint.as_ref() && fingerprint.is_some() {
            true
        } else {
            arrival.observed_source = fingerprint;
            false
        }
    }

    pub fn get_cache_refresh_progress(&self) -> Option<RefreshProgress> {
        let cache = self.file_check_cache.read().unwrap();
        if cache.refresh_in_progress {
            Some(cache.refresh_progress.clone())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests;
