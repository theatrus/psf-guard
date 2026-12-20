//! Automatic stack previews.
//!
//! Once a project has stack previews, PSF Guard can keep them current on its
//! own. Frames that arrive by import, remote upload, or scheduler sync, and
//! grades that change, queue a refresh of the project's remembered cards.
//! Arrivals settle for a few minutes first, so a night's stream of uploads is
//! stacked in batches rather than after every frame; grading is interactive,
//! so a grade change waits longer, and every further change pushes the
//! refresh out again, up to a cap. A refresh runs on the same single stacking
//! worker as a build the user asks for and steps aside for one: an
//! interactive build cancels a running automatic one, whose checkpoint picks
//! up where it stopped.
//!
//! A refresh asks for what the cards remember: the same targets and
//! channels, the same Accepted-only policy, order, and calibration choices,
//! over the project's current frames, one build per channel as a person's
//! Build stacks makes them. It scores with the server's scoring defaults
//! (`scoring_defaults`), the values every view starts from, so a card it
//! builds matches what the page compares it with. The job identity covers the frames and
//! their grades, so a channel that would rebuild nothing new is a cache hit
//! and starts no work. With new channels on, channels with no stack yet and
//! a recent frame are stacked too. Color follows each target's last channel.

use super::color::{self, StackColorJob, StackColorRequest};
use super::{
    current_latest_stacks, current_project_latest_stacks, enqueue_job, latest_path, manifest_path,
    prepare_channels, read_latest_indices, validate_request, CalibrationOverride,
    LatestStackPreviews, StackChannelKey, StackGroupState, StackJobState, StackPreviewJob,
    StackPreviewRequest, StackScoringSettings,
};
use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_guard_api::error::AppError;
use psf_guard_quality::sequence_analysis::overrides::ScoringOverrideQuery;
use psf_stacking::db::Database;
use psf_stacking::models::AcquiredImage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Minutes an arrival or sync settles before the refresh runs.
pub const DEFAULT_ARRIVAL_DELAY_MINUTES: u32 = 5;
/// Minutes a grade change settles before the refresh runs.
pub const DEFAULT_GRADE_DELAY_MINUTES: u32 = 15;
/// The longest either delay may be set to: a day.
pub const MAX_DELAY_MINUTES: u32 = 24 * 60;
/// A stream of touches pushes a refresh out, but not forever: it runs at the
/// latest this many delays after the first touch.
const MAX_DEFERRALS: u32 = 4;
/// How often the scheduler looks for due refreshes.
const TICK: Duration = Duration::from_secs(15);
/// How long no interactive work must have run before a due refresh starts:
/// two of the scheduler's looks. A person building channel after channel
/// leaves a short gap between builds; a refresh that slipped into it would
/// only be stopped again, and hold up their next build by the frame in
/// hand.
pub const RESUME_QUIET: Duration = Duration::from_secs(30);
/// Granularity of journaled due times, in seconds.
const JOURNAL_DUE_STEP: i64 = 30;

static ENABLED: AtomicBool = AtomicBool::new(false);
static ARRIVAL_DELAY_MINUTES: AtomicU32 = AtomicU32::new(DEFAULT_ARRIVAL_DELAY_MINUTES);
static GRADE_DELAY_MINUTES: AtomicU32 = AtomicU32::new(DEFAULT_GRADE_DELAY_MINUTES);
static BUILD_NEW_CHANNELS: AtomicBool = AtomicBool::new(false);
/// Stamps every touch, so a refresh that replaces one that just ran never
/// reuses its predecessor's stamp.
static TOUCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// By default a channel with no stack yet is built only when one of its
/// frames was captured this recently, so turning the option on does not
/// stack a whole old catalog at once.
pub const DEFAULT_NEW_CHANNEL_WINDOW_DAYS: u32 = 7;
/// The longest window: past ten years, choose any age.
pub const MAX_NEW_CHANNEL_WINDOW_DAYS: u32 = 3650;
/// The window a person chose, in days; 0 takes channels of any age.
static NEW_CHANNEL_WINDOW_DAYS: AtomicU32 = AtomicU32::new(DEFAULT_NEW_CHANNEL_WINDOW_DAYS);

/// The capture time a channel with no stack yet needs a frame at or after,
/// or `None` when any age will do.
fn new_channel_since() -> Option<i64> {
    match NEW_CHANNEL_WINDOW_DAYS.load(Ordering::Relaxed) {
        0 => None,
        days => Some(chrono::Utc::now().timestamp() - i64::from(days) * 86_400),
    }
}

fn default_new_channel_window_days() -> u32 {
    DEFAULT_NEW_CHANNEL_WINDOW_DAYS
}

/// What the operator chose, process-wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationPolicy {
    pub enabled: bool,
    pub arrival_delay_minutes: u32,
    pub grade_delay_minutes: u32,
    /// Also stack channels that have no stack yet, as their frames arrive.
    #[serde(default)]
    pub build_new_channels: bool,
    /// Days back a new channel's frames may reach; 0 takes any age.
    #[serde(default = "default_new_channel_window_days")]
    pub new_channel_window_days: u32,
    /// When a stack refreshes, run the processing its previous revision
    /// showed again on the new one. On by default, and independent of
    /// `enabled`: a person's rebuild refreshes a stack too.
    #[serde(default = "default_reapply_processing")]
    pub reapply_processing: bool,
}

fn default_reapply_processing() -> bool {
    true
}

impl Default for AutomationPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            arrival_delay_minutes: DEFAULT_ARRIVAL_DELAY_MINUTES,
            grade_delay_minutes: DEFAULT_GRADE_DELAY_MINUTES,
            build_new_channels: false,
            new_channel_window_days: DEFAULT_NEW_CHANNEL_WINDOW_DAYS,
            reapply_processing: true,
        }
    }
}

impl AutomationPolicy {
    /// The policy a registry's stack settings choose, with the default for
    /// each choice they leave out.
    pub fn from_settings(settings: &psf_guard_core::db_registry::StackAutomationSettings) -> Self {
        let defaults = Self::default();
        Self {
            enabled: settings.automatic_previews.unwrap_or(defaults.enabled),
            arrival_delay_minutes: settings
                .arrival_delay_minutes
                .unwrap_or(defaults.arrival_delay_minutes),
            grade_delay_minutes: settings
                .grade_delay_minutes
                .unwrap_or(defaults.grade_delay_minutes),
            build_new_channels: settings
                .build_new_channels
                .unwrap_or(defaults.build_new_channels),
            // Clamped, so a hand-edited value cannot block every save.
            new_channel_window_days: settings
                .new_channel_window_days
                .unwrap_or(defaults.new_channel_window_days)
                .min(MAX_NEW_CHANNEL_WINDOW_DAYS),
            reapply_processing: settings
                .reapply_processing
                .unwrap_or(defaults.reapply_processing),
        }
    }
}

/// Tests share the process-wide policy, re-applying processing included, so
/// they take turns with it.
#[cfg(test)]
pub(super) static POLICY_LOCK: Mutex<()> = Mutex::new(());

/// Apply a policy for every refresh this process schedules from now on.
pub fn configure(policy: AutomationPolicy) {
    ENABLED.store(policy.enabled, Ordering::Relaxed);
    super::reapply::configure(policy.reapply_processing);
    BUILD_NEW_CHANNELS.store(policy.build_new_channels, Ordering::Relaxed);
    NEW_CHANNEL_WINDOW_DAYS.store(
        policy
            .new_channel_window_days
            .min(MAX_NEW_CHANNEL_WINDOW_DAYS),
        Ordering::Relaxed,
    );
    ARRIVAL_DELAY_MINUTES.store(
        policy.arrival_delay_minutes.clamp(1, MAX_DELAY_MINUTES),
        Ordering::Relaxed,
    );
    GRADE_DELAY_MINUTES.store(
        policy.grade_delay_minutes.clamp(1, MAX_DELAY_MINUTES),
        Ordering::Relaxed,
    );
}

/// The registry's stored choice, or the default when it stores none.
pub fn configure_from_registry(
    settings: Option<&psf_guard_core::db_registry::StackAutomationSettings>,
) {
    super::method::configure(
        settings
            .and_then(|settings| settings.method)
            .unwrap_or_default(),
    );
    super::gpu::configure(
        settings
            .and_then(|settings| settings.gpu)
            .map(super::StackGpu::clamped)
            .unwrap_or_default(),
    );
    configure(
        settings
            .map(AutomationPolicy::from_settings)
            .unwrap_or_default(),
    );
}

pub fn policy() -> AutomationPolicy {
    AutomationPolicy {
        enabled: ENABLED.load(Ordering::Relaxed),
        arrival_delay_minutes: ARRIVAL_DELAY_MINUTES.load(Ordering::Relaxed),
        grade_delay_minutes: GRADE_DELAY_MINUTES.load(Ordering::Relaxed),
        build_new_channels: BUILD_NEW_CHANNELS.load(Ordering::Relaxed),
        new_channel_window_days: NEW_CHANNEL_WINDOW_DAYS.load(Ordering::Relaxed),
        reapply_processing: super::reapply::enabled(),
    }
}

/// Why a project is due for a refresh. The reason sets the settling delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StackRefreshReason")]
#[serde(rename_all = "snake_case")]
pub enum RefreshReason {
    /// Frames were imported or uploaded.
    Arrival,
    /// A scheduler sync or database transfer changed the catalog.
    Sync,
    /// Grades changed, by hand or by a scan.
    Grade,
    /// The server's scoring defaults changed, so stacks scored otherwise
    /// are built again.
    Scoring,
}

impl RefreshReason {
    fn delay(self) -> Duration {
        let minutes = match self {
            RefreshReason::Arrival | RefreshReason::Sync | RefreshReason::Scoring => {
                ARRIVAL_DELAY_MINUTES.load(Ordering::Relaxed)
            }
            RefreshReason::Grade => GRADE_DELAY_MINUTES.load(Ordering::Relaxed),
        };
        Duration::from_secs(u64::from(minutes) * 60)
    }

    /// Arrivals and syncs share one delay and one stream; grades have their own.
    fn settles_like(self, other: RefreshReason) -> bool {
        (self == RefreshReason::Grade) == (other == RefreshReason::Grade)
    }

    fn label(self) -> &'static str {
        match self {
            RefreshReason::Arrival => "new frames",
            RefreshReason::Sync => "a sync",
            RefreshReason::Grade => "grade changes",
            RefreshReason::Scoring => "a scoring change",
        }
    }
}

/// A refresh waiting for its frames or grades to settle, or due and waiting
/// for the stacking worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScheduledRefresh {
    pub database_id: String,
    /// `None` refreshes every followed project of the database.
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    pub reason: RefreshReason,
    pub due_in_seconds: u64,
    /// Changes with every touch, and is never reused.
    pub touches: u64,
    /// Due, and waiting to be planned: while a person's work runs or ended
    /// moments ago, while automatic builds wait in the line or run, or while
    /// a quality analysis of its database runs. A refresh still settling is
    /// not waiting.
    pub waiting: bool,
}

/// One project, or every followed project of one database.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RefreshKey {
    pub database_id: String,
    pub project_id: Option<psf_stacking::ids::ProjectId>,
}

#[derive(Debug, Clone)]
struct Pending {
    due_at: Instant,
    first_touched: Instant,
    reason: RefreshReason,
    /// The latest touch's stamp, so what the refresh expects to do is worked
    /// out once per change rather than on every look at the queue.
    touches: u64,
}

impl Pending {
    fn waiting(&self, now: Instant) -> bool {
        self.due_at <= now
    }
}

/// The refreshes waiting to run.
#[derive(Default)]
pub struct AutomaticStackRefresh {
    pending: Mutex<HashMap<RefreshKey, Pending>>,
    /// Due refreshes the scheduler has taken and is starting now. Listed
    /// as waiting until their builds join the line, so the header does
    /// not lose them for the moment between.
    starting: Mutex<HashMap<RefreshKey, Pending>>,
    /// The channels each waiting refresh expects to build, as last planned.
    expected: Mutex<ExpectedCache>,
}

impl AutomaticStackRefresh {
    /// Every followed project of the database is due after the reason's delay.
    pub fn touch_database(&self, database_id: &str, reason: RefreshReason) {
        self.touch(
            RefreshKey {
                database_id: database_id.to_string(),
                project_id: None,
            },
            reason,
            Instant::now(),
        );
    }

    /// The named projects are due after the reason's delay.
    pub fn touch_projects(
        &self,
        database_id: &str,
        projects: impl IntoIterator<Item = psf_stacking::ids::ProjectId>,
        reason: RefreshReason,
    ) {
        let now = Instant::now();
        for project_id in projects {
            self.touch(
                RefreshKey {
                    database_id: database_id.to_string(),
                    project_id: Some(project_id),
                },
                reason,
                now,
            );
        }
    }

    fn touch(&self, key: RefreshKey, reason: RefreshReason, now: Instant) {
        if !ENABLED.load(Ordering::Relaxed) {
            return;
        }
        let delay = reason.delay();
        let mut pending = self.pending.lock().unwrap();
        let entry = pending.entry(key).or_insert(Pending {
            due_at: now + delay,
            first_touched: now,
            reason,
            touches: 0,
        });
        entry.touches = TOUCHES.fetch_add(1, Ordering::Relaxed) + 1;
        if entry.waiting(now) {
            // Already due and waiting for the worker: it runs as soon as
            // the worker frees and takes these changes along, rather than
            // settling again and leaving the queue meanwhile.
            if reason != RefreshReason::Grade {
                entry.reason = reason;
            }
            return;
        }
        if entry.reason.settles_like(reason) {
            // A further touch lets the stream settle, but never past the
            // cap from the stream's first touch.
            entry.due_at = (now + delay).min(entry.first_touched + delay * MAX_DEFERRALS);
            entry.reason = reason;
        } else if reason != RefreshReason::Grade {
            // New frames outrank waiting grades: a fresh, shorter stream
            // starts now, and the refresh comes no later than it would have.
            entry.due_at = entry.due_at.min(now + delay);
            entry.first_touched = now;
            entry.reason = reason;
        }
        // A grade change under pending frames changes nothing: the frames
        // already come sooner.
    }

    /// Put back a due refresh that cannot start yet, while a quality
    /// analysis rewrites the scores it would stack by. It stays due, listed
    /// as waiting, and a later look starts it. A touch since it was taken
    /// does not push it out again.
    fn hold(&self, key: RefreshKey, pending: Pending) {
        let mut entries = self.pending.lock().unwrap();
        match entries.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut occupied) => {
                let entry = occupied.get_mut();
                entry.due_at = entry.due_at.min(pending.due_at);
                entry.first_touched = entry.first_touched.min(pending.first_touched);
            }
            std::collections::hash_map::Entry::Vacant(vacant) => {
                vacant.insert(pending);
            }
        }
    }

    fn take_due(&self, now: Instant) -> Vec<(RefreshKey, Pending)> {
        let mut pending = self.pending.lock().unwrap();
        let due: Vec<RefreshKey> = pending
            .iter()
            .filter(|(_, entry)| entry.due_at <= now)
            .map(|(key, _)| key.clone())
            .collect();
        due.into_iter()
            .filter_map(|key| pending.remove(&key).map(|entry| (key, entry)))
            .collect()
    }

    /// Whole-database entries first, then projects in a stable order, so a
    /// test and a log read the same way.
    fn ordered_due(&self, now: Instant) -> Vec<(RefreshKey, Pending)> {
        let mut due = self.take_due(now);
        due.sort_by(|(left, _), (right, _)| {
            left.database_id
                .cmp(&right.database_id)
                .then_with(|| left.project_id.cmp(&right.project_id))
        });
        due
    }

    /// The refreshes waiting to run, soonest first, for the header's queue:
    /// those still settling, and those due and waiting for the worker.
    pub fn scheduled(&self) -> Vec<ScheduledRefresh> {
        let now = Instant::now();
        let pending = self.pending.lock().unwrap().clone();
        let starting = self.starting.lock().unwrap().clone();
        let starting = starting
            .into_iter()
            .filter(|(key, _)| !pending.contains_key(key))
            .collect::<Vec<_>>();
        let mut scheduled = pending
            .into_iter()
            .chain(starting)
            .map(|(key, entry)| ScheduledRefresh {
                waiting: entry.waiting(now),
                due_in_seconds: entry.due_at.saturating_duration_since(now).as_secs(),
                database_id: key.database_id,
                project_id: key.project_id,
                reason: entry.reason,
                touches: entry.touches,
            })
            .collect::<Vec<_>>();
        scheduled.sort_by(|left, right| {
            left.due_in_seconds
                .cmp(&right.due_in_seconds)
                .then_with(|| left.database_id.cmp(&right.database_id))
                .then_with(|| left.project_id.cmp(&right.project_id))
        });
        scheduled
    }

    /// The waiting refreshes with wall-clock due times, for the job journal.
    pub fn journal_entries(&self) -> Vec<super::journal::JournaledRefresh> {
        let now = Instant::now();
        let wall = chrono::Utc::now().timestamp();
        self.pending
            .lock()
            .unwrap()
            .iter()
            .map(|(key, entry)| super::journal::JournaledRefresh {
                database_id: key.database_id.clone(),
                project_id: key.project_id,
                reason: entry.reason,
                // Rounded, so a settling refresh does not rewrite the
                // journal every few seconds as the clock moves.
                due_unix: (wall + entry.due_at.saturating_duration_since(now).as_secs() as i64)
                    .div_euclid(JOURNAL_DUE_STEP)
                    * JOURNAL_DUE_STEP,
            })
            .collect()
    }

    /// Put back a refresh the journal kept across a restart, due when it was
    /// due then, or now if that has passed. Nothing when automation is off.
    pub fn restore(&self, refresh: &super::journal::JournaledRefresh) {
        if !ENABLED.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        let wait = (refresh.due_unix - chrono::Utc::now().timestamp()).max(0) as u64;
        let due_at = now + Duration::from_secs(wait);
        let key = RefreshKey {
            database_id: refresh.database_id.clone(),
            project_id: refresh.project_id,
        };
        let mut pending = self.pending.lock().unwrap();
        let entry = pending.entry(key).or_insert(Pending {
            due_at,
            first_touched: now,
            reason: refresh.reason,
            touches: 0,
        });
        entry.due_at = entry.due_at.min(due_at);
    }

    /// Drop one waiting refresh. False when nothing waits under that key.
    pub fn skip(&self, key: &RefreshKey) -> bool {
        self.pending.lock().unwrap().remove(key).is_some()
    }

    /// Make one waiting refresh due now; the next tick starts it.
    pub fn run_now(&self, key: &RefreshKey) -> bool {
        match self.pending.lock().unwrap().get_mut(key) {
            Some(entry) => {
                entry.due_at = Instant::now();
                true
            }
            None => false,
        }
    }

    /// How many refreshes wait, for status and tests.
    pub fn pending_count(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// Forget everything queued, when automation is switched off.
    pub fn clear(&self) {
        self.pending.lock().unwrap().clear();
    }
}

/// Run the scheduler until the server stops.
pub fn spawn<S: StackHost>(state: Arc<S>) -> tokio::task::JoinHandle<()> {
    psf_guard_core::schedule::every(
        &state,
        "stack refresh scheduler",
        psf_guard_core::schedule::Every::period(TICK),
        |state| async move {
            // Refreshes first: a build they start keeps re-applies waiting.
            if ENABLED.load(Ordering::Relaxed) {
                tick(&state).await;
                warm_expected_channels(&state);
            }
            // Re-applying processing follows a person's rebuilds too, so it
            // looks whether automatic refreshes are on or not.
            super::reapply::look_unless_busy(Arc::clone(&state)).await;
        },
    )
}

async fn tick<S: StackHost>(state: &Arc<S>) {
    // Nothing goes ahead of the builds that waited before a restart.
    if !state.stack_previews().journal_restored.is_done() {
        return;
    }
    let now = Instant::now();
    let due = state.auto_stacks().ordered_due(now);
    if due.is_empty() {
        return;
    }
    let refreshes = state.auto_stacks();
    // Until each is started or put back, the header still lists it.
    refreshes
        .starting
        .lock()
        .unwrap()
        .extend(due.iter().cloned());
    struct Starting<'a>(&'a AutomaticStackRefresh);
    impl Drop for Starting<'_> {
        fn drop(&mut self) {
            self.0.starting.lock().unwrap().clear();
        }
    }
    let _starting = Starting(refreshes);
    // Planning a refresh reads every light's header on the database's shared
    // connection, so it waits while a person's work runs, a moment after
    // it, and while automatic builds already wait in the line or run. The
    // line, not this hold, decides when the builds run.
    if planning_held(state.as_ref()) {
        for (key, pending) in due {
            refreshes.hold(key, pending);
        }
        return;
    }
    let mut remaining = due.into_iter();
    while let Some((key, pending)) = remaining.next() {
        let Some(ctx) = state.catalog(&key.database_id) else {
            continue;
        };
        // A quality scan rewrites the scores a refresh would stack by;
        // let it finish, and its end touches the database again. A paused
        // analysis rewrites nothing until Resume, so the refresh runs.
        let paused = state.quality_paused(&ctx);
        if ctx.quality_analysis_running() && !paused {
            refreshes.hold(key, pending);
            continue;
        }
        let projects = match key.project_id {
            Some(project_id) => vec![project_id],
            None => followed_projects(&ctx),
        };
        for project_id in projects {
            match refresh_project(state, &ctx, project_id, pending.reason).await {
                Ok(RefreshOutcome::Started) => {
                    // The build goes ahead of a re-apply of this project
                    // holding the worker, which waits for its turn again.
                    // If the build makes a newer stack, the re-apply moves
                    // on to it; nothing in a re-apply touches a refresh, so
                    // the two cannot chase each other. Re-applies of other
                    // projects run on.
                    state
                        .stack_previews()
                        .yield_automatic_processing(&key.database_id, project_id);
                    // One refresh's builds at a time: the rest of this
                    // database and every other due key are planned once
                    // these have run, keeping their history so the cap
                    // still holds.
                    let rest: Vec<psf_stacking::ids::ProjectId> = match key.project_id {
                        Some(_) => Vec::new(),
                        None => followed_projects(&ctx)
                            .into_iter()
                            .filter(|other| *other > project_id)
                            .collect(),
                    };
                    for other in rest {
                        refreshes.hold(
                            RefreshKey {
                                database_id: key.database_id.clone(),
                                project_id: Some(other),
                            },
                            pending.clone(),
                        );
                    }
                    for (key, pending) in remaining {
                        refreshes.hold(key, pending);
                    }
                    return;
                }
                Ok(RefreshOutcome::Unchanged) => {}
                Ok(RefreshOutcome::Skipped(why)) => {
                    tracing::debug!(
                        db = %key.database_id,
                        %project_id,
                        "automatic stack refresh skipped: {why}"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        db = %key.database_id,
                        %project_id,
                        "automatic stack refresh failed: {error:?}"
                    );
                }
            }
        }
    }
}

/// Whether due refreshes wait to be planned: while a person's work runs
/// or ended moments ago, and while automatic builds wait in the line or
/// run. A re-apply of processing does not hold a refresh off: the refresh
/// may bring a newer stack, which the re-apply would only be redone for.
pub(super) fn planning_held<S: StackHost>(state: &S) -> bool {
    !quiet_for_automatic_work(state) || automatic_builds_in_line(state.stack_previews())
}

/// Whether automatic builds or compositions wait in the line or run.
pub(super) fn automatic_builds_in_line<S: StackHost>(
    manager: &super::StackPreviewManager<S>,
) -> bool {
    manager
        .active()
        .into_iter()
        .any(|entry| entry.automatic && entry.kind != super::StackActivityKind::Processing)
}

/// Whether a person's work has left the worker alone long enough for
/// automatic work to start: none runs, and none ended within
/// [`RESUME_QUIET`].
pub(super) fn quiet_for_automatic_work<S: StackHost>(state: &S) -> bool {
    state
        .interactive_quiet_for()
        .is_some_and(|quiet| quiet >= RESUME_QUIET)
}

enum RefreshOutcome {
    /// A build was queued on the stacking worker.
    Started,
    /// The remembered cards already show the current frames and grades.
    Unchanged,
    /// Nothing to refresh, and why.
    Skipped(String),
}

/// Projects whose cards this database shows: the cards the grid would show
/// now, under the project's current exposure grouping. Cards kept aside for
/// the other grouping are not followed.
fn followed_projects(ctx: &dyn StackCatalog) -> Vec<psf_stacking::ids::ProjectId> {
    let mut projects = stacked_projects(ctx);
    if BUILD_NEW_CHANNELS.load(Ordering::Relaxed) {
        projects.extend(projects_with_recent_frames(ctx));
    }
    projects.sort_unstable();
    projects.dedup();
    projects
}

/// Projects whose cards this database shows now.
fn stacked_projects(ctx: &dyn StackCatalog) -> Vec<psf_stacking::ids::ProjectId> {
    let mut projects: Vec<psf_stacking::ids::ProjectId> =
        read_latest_indices::<LatestStackPreviews>(&psf_stacking::hosted::stacks(
            ctx.catalog().stack_root.as_path(),
        ))
        .into_iter()
        .filter(|latest| latest.database_id == ctx.catalog().id.as_str())
        .filter_map(|latest| {
            let project_id = latest.project_id;
            match current_project_latest_stacks(ctx, project_id, latest) {
                Ok(latest) if !latest.groups.is_empty() => Some(project_id),
                Ok(_) => None,
                Err(error) => {
                    tracing::warn!(
                        db = %ctx.catalog().id.as_str(),
                        %project_id,
                        "could not read remembered stack previews: {error:?}"
                    );
                    None
                }
            }
        })
        .collect();
    projects.sort_unstable();
    projects.dedup();
    projects
}

/// Projects with a frame captured inside the new-channel window, or every
/// project with a frame when any age will do: the only ones a refresh may
/// start stacking from nothing.
fn projects_with_recent_frames(ctx: &dyn StackCatalog) -> Vec<psf_stacking::ids::ProjectId> {
    let since = new_channel_since();
    let conn = ctx.catalog().db();
    let Ok(conn) = conn.lock() else {
        return Vec::new();
    };
    // Any age takes frames with no capture date too, as the plan does.
    let query = match since {
        Some(_) => "SELECT DISTINCT projectId FROM acquiredimage WHERE acquireddate >= ?1",
        None => "SELECT DISTINCT projectId FROM acquiredimage WHERE ?1 IS NOT NULL",
    };
    conn.prepare(query)
        .and_then(|mut statement| {
            statement
                .query_map([since.unwrap_or(0)], |row| {
                    row.get::<_, psf_stacking::ids::ProjectId>(0)
                })?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

fn read_latest(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<Option<LatestStackPreviews>, AppError> {
    let bytes = match std::fs::read(latest_path(ctx.catalog().stack_root.as_path(), project_id)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AppError::InternalError(format!(
                "reading remembered stack previews: {error}"
            )))
        }
    };
    let latest: LatestStackPreviews = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::InternalError(format!("remembered stack previews are unreadable: {error}"))
    })?;
    current_project_latest_stacks(ctx, project_id, current_latest_stacks(latest)).map(Some)
}

async fn refresh_project<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: psf_stacking::ids::ProjectId,
    reason: RefreshReason,
) -> Result<RefreshOutcome, AppError> {
    let ctx_for_plan = Arc::clone(ctx);
    let state_for_plan = Arc::clone(state);
    let planned = tokio::task::spawn_blocking(move || {
        let mut all_channels = Vec::new();
        let mut planned_channels = Vec::new();
        let comet_catalog = state_for_plan.astrometry().minor_body_catalog().ok();
        for mosaic in [false, true] {
            let plan = if mosaic {
                plan_refresh_mode(&ctx_for_plan, project_id, true)?
            } else {
                plan_automatic_refresh(state_for_plan.as_ref(), &ctx_for_plan, project_id)?
            };
            let Some(mut plan) = plan else {
                continue;
            };
            plan.request.color_defaults = Some(state_for_plan.default_color_processing());
            validate_request(&plan.request)?;
            // One build per channel, the same builds a person's Build stacks
            // makes, so a refresh after it is a cache hit for what did not
            // change and restacks only what did.
            let channels = prepare_channels(
                &ctx_for_plan,
                project_id,
                &plan.request,
                Some(&plan.channels),
                comet_catalog.as_deref(),
            )?;
            all_channels.extend(channels);
            planned_channels.extend(plan.channels);
        }
        Ok::<_, AppError>((!all_channels.is_empty()).then_some((all_channels, planned_channels)))
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("Stack preparation task failed: {error}"))
    })??;
    let Some((channels, planned_channels)) = planned else {
        return Ok(RefreshOutcome::Skipped(
            "no stacked channel, and no new one to build".into(),
        ));
    };
    let mut started = 0;
    for (request, mut prepared) in channels {
        // A channel with too few frames has nothing to stack yet. When
        // grades left it that way, its card no longer shows a stack, as
        // after a person's build of the same frames.
        if prepared
            .public
            .groups
            .iter()
            .all(|group| group.state == StackGroupState::Skipped)
        {
            let state = Arc::clone(state);
            let ctx = Arc::clone(ctx);
            let skipped = prepared.public;
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(error) = super::persist_latest_and_reapply(&state, &ctx, &skipped, false)
                {
                    tracing::warn!("could not remove a channel with too few frames: {error}");
                }
            })
            .await;
            continue;
        }
        let job_id = prepared.public.job_id.clone();
        if let Some(existing) = state.stack_previews().get(&job_id)
            && matches!(
                existing.state,
                StackJobState::Queued | StackJobState::Running
            )
        {
            continue;
        }
        // A build of these exact frames already finished; see
        // `reuse_finished_build`.
        let finished = state
            .stack_previews()
            .get(&job_id)
            .filter(|existing| existing.state == StackJobState::Completed)
            .or_else(|| {
                std::fs::read(manifest_path(&prepared.stack_root, &job_id))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<StackPreviewJob>(&bytes).ok())
                    .filter(|existing| existing.state == StackJobState::Completed)
            });
        if let Some(existing) = finished {
            if reuse_finished_build(state, ctx, existing, &request).await {
                started += 1;
            }
            continue;
        }
        prepared.public.automatic = true;
        if !state.stack_previews().insert(prepared.public.clone()) {
            break;
        }
        tracing::info!(
            db = %ctx.catalog().id.as_str(),
            %project_id,
            %job_id,
            "Refreshing {} after {}",
            prepared
                .public
                .groups
                .first()
                .map(|group| super::channel_label(&group.target_name, &group.filter_name))
                .unwrap_or_default(),
            reason.label(),
        );
        let origin = super::journal::JournaledStackJob::mono(
            ctx.catalog().id.as_str(),
            project_id,
            &request,
            &prepared.public,
            true,
        );
        enqueue_job(
            Arc::clone(state),
            prepared,
            &request,
            origin,
            None,
            super::build_set::PreviewChannels::These(planned_channels.clone()),
        );
        started += 1;
    }
    Ok(if started > 0 {
        RefreshOutcome::Started
    } else {
        RefreshOutcome::Unchanged
    })
}

/// A build of a refresh's channel that already finished, perhaps before the
/// card moved on to another: the card points at it again and its color
/// follows, with the refresh's color pipeline for a target's first color
/// preview, as when a person's build matches one. Its previews may be out of
/// date: they render again from its FITS, and the color follows that render.
/// True when a render was queued.
pub(super) async fn reuse_finished_build<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    finished: StackPreviewJob,
    request: &StackPreviewRequest,
) -> bool {
    let finished = with_refresh_color_defaults(finished, request);
    // Checking reads files, so it runs off the async runtime.
    let render_queued = {
        let state = Arc::clone(state);
        let ctx = Arc::clone(ctx);
        let finished = finished.clone();
        tokio::task::spawn_blocking(move || {
            let defaults = finished.color_defaults.clone();
            super::queue_preview_render(&state, &ctx, &finished, true, defaults).is_some()
        })
        .await
        .unwrap_or(false)
    };
    if render_queued {
        return true;
    }
    let state = Arc::clone(state);
    let ctx = Arc::clone(ctx);
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = super::persist_latest_and_reapply(&state, &ctx, &finished, false) {
            tracing::warn!("could not point the card back at a finished build: {error}");
        }
        compose_colors_after(&state, &ctx, &finished);
    })
    .await;
    false
}

/// [`plan_refresh`] for an automatic refresh, whose builds carry the
/// pipeline of the default Color setup, read now: a target with no color
/// preview gets its first one when its channels are stacked.
pub(super) fn plan_automatic_refresh<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<Option<RefreshPlan>, AppError> {
    let Some(mut plan) = plan_refresh(ctx, project_id)? else {
        return Ok(None);
    };
    plan.request.color_defaults = Some(state.default_color_processing());
    Ok(Some(plan))
}

/// A finished build a refresh found for one of its channels, carrying the
/// refresh's color pipeline for a target's first color preview. A person's
/// build keeps the pipeline it was asked with.
fn with_refresh_color_defaults(
    mut finished: StackPreviewJob,
    request: &StackPreviewRequest,
) -> StackPreviewJob {
    if finished.automatic || finished.color_defaults.is_none() {
        finished.color_defaults = request.color_defaults.clone();
    }
    finished
}

/// A channel's identity within its database, for telling refreshes that
/// would stack the same thing apart from ones that only share a name.
fn claim_key(project_id: psf_stacking::ids::ProjectId, key: &StackChannelKey) -> String {
    format!(
        "{project_id}\0{}\0{}\0{}",
        key.target_id,
        key.filter_name,
        key.exposure_group_key.as_deref().unwrap_or("")
    )
}

/// The most projects a whole-database refresh's guess plans.
const EXPECTED_MAX_PROJECTS: usize = 25;

/// How long a waiting refresh's expected channels are trusted between
/// touches: frames can change without one, such as a quality scan.
const EXPECTED_TTL: Duration = Duration::from_secs(60);

type ExpectedKey = (String, Option<psf_stacking::ids::ProjectId>, u64, bool, u32);
type ExpectedCache = HashMap<ExpectedKey, (Instant, Vec<(String, String)>)>;

/// The cache key of a refresh's expected channels. A whole-database refresh
/// is touched by every arrival, so its guess is kept a minute however often
/// that happens; one project's is cheap to redo on each touch.
fn expected_key(refresh: &ScheduledRefresh) -> ExpectedKey {
    (
        refresh.database_id.clone(),
        refresh.project_id,
        refresh.project_id.map_or(0, |_| refresh.touches),
        BUILD_NEW_CHANNELS.load(Ordering::Relaxed),
        NEW_CHANNEL_WINDOW_DAYS.load(Ordering::Relaxed),
    )
}

/// [`expected_channels`] when it is cached and fresh, without planning.
/// The jobs route reads this, so it never plans on a shared connection.
pub(super) fn cached_expected_channels(
    refreshes: &AutomaticStackRefresh,
    refresh: &ScheduledRefresh,
) -> Option<Vec<(String, String)>> {
    refreshes
        .expected
        .lock()
        .unwrap()
        .get(&expected_key(refresh))
        .filter(|(at, _)| at.elapsed() < EXPECTED_TTL)
        .map(|(_, channels)| channels.clone())
}

/// Work out the expected channels of each refresh that is due and waiting,
/// on a blocking thread, so the jobs route finds them cached.
fn warm_expected_channels<S: StackHost>(state: &Arc<S>) {
    let waiting: Vec<ScheduledRefresh> = state
        .auto_stacks()
        .scheduled()
        .into_iter()
        .filter(|refresh| {
            refresh.waiting && cached_expected_channels(state.auto_stacks(), refresh).is_none()
        })
        .collect();
    if waiting.is_empty() {
        return;
    }
    let state = Arc::clone(state);
    tokio::task::spawn_blocking(move || {
        for refresh in waiting {
            if let Some(ctx) = state.catalog(&refresh.database_id) {
                expected_channels(state.auto_stacks(), &ctx, &refresh);
            }
        }
    });
}

/// The channels a waiting refresh expects to restack or stack for the first
/// time, for the header's queue, as (key, name). Empty when it expects to
/// do nothing.
pub(super) fn expected_channels(
    refreshes: &AutomaticStackRefresh,
    ctx: &dyn StackCatalog,
    refresh: &ScheduledRefresh,
) -> Vec<(String, String)> {
    if let Some(channels) = cached_expected_channels(refreshes, refresh) {
        return channels;
    }
    let key = expected_key(refresh);
    // For a whole database, the guess plans only projects already stacked,
    // and not too many: it runs while the header asks what is queued, on the
    // database's shared connection. New channels elsewhere still stack when
    // the refresh runs, and show then as their own builds.
    let projects = match refresh.project_id {
        Some(project_id) => vec![project_id],
        None => {
            let mut projects = stacked_projects(ctx);
            projects.truncate(EXPECTED_MAX_PROJECTS);
            projects
        }
    };
    let channels = projects
        .into_iter()
        .flat_map(|project_id| [false, true].into_iter().filter_map(move |mosaic| {
            match plan_refresh_mode(ctx, project_id, mosaic) {
                Ok(plan) => plan,
                Err(error) => {
                    tracing::debug!(db = %ctx.catalog().id.as_str(), %project_id, "could not plan a refresh: {error:?}");
                    None
                }
            }
        }))
        .flat_map(|plan| plan.expected)
        .collect::<Vec<_>>();
    let mut cache = refreshes.expected.lock().unwrap();
    cache.retain(|_, (at, _)| at.elapsed() < EXPECTED_TTL);
    cache.insert(key, (Instant::now(), channels.clone()));
    channels
}

/// What a refresh of one project asks for: the channels it stacks, the
/// request that names their frames, and which of them it expects to restack
/// or build for the first time, for the header's queue.
pub(super) struct RefreshPlan {
    pub request: StackPreviewRequest,
    pub channels: Vec<StackChannelKey>,
    /// The channels whose frames or grades moved since their stack, then the
    /// ones with no stack yet: each with a key unique within its database
    /// and the name people read.
    pub expected: Vec<(String, String)>,
}

/// Plan a project's refresh: its stacked channels over the frames it holds
/// now, and, with new channels on, every channel with no stack yet whose
/// frames include one captured inside the window. `None` when there is
/// nothing to stack.
pub(super) fn plan_refresh(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
) -> Result<Option<RefreshPlan>, AppError> {
    plan_refresh_mode(ctx, project_id, false)
}

fn plan_refresh_mode(
    ctx: &dyn StackCatalog,
    project_id: psf_stacking::ids::ProjectId,
    mosaic: bool,
) -> Result<Option<RefreshPlan>, AppError> {
    let mut latest = read_latest(ctx, project_id)?.unwrap_or_else(|| LatestStackPreviews {
        schema_version: 1,
        database_id: ctx.catalog().id.clone(),
        project_id,
        updated_unix_seconds: 0,
        groups: Vec::new(),
    });
    latest.groups.retain(|entry| {
        (entry.group.target_id == psf_stacking::ids::StackTarget::mosaic(project_id)) == mosaic
    });
    // Do not start large mosaic integrations merely because panel automation
    // is enabled. Once a person builds a mosaic, keep its channels current.
    let build_new =
        BUILD_NEW_CHANNELS.load(Ordering::Relaxed) && (!mosaic || !latest.groups.is_empty());
    if latest.groups.is_empty() && !build_new {
        return Ok(None);
    }
    let (images, exposure_groups) = {
        let conn = ctx.catalog().db();
        let conn = conn.lock().map_err(AppError::db)?;
        let images = Database::new(&conn)
            .get_images_by_project_id(project_id)
            .map_err(AppError::db)?;
        let groups = ctx.exposure_groups(&conn, project_id, mosaic)?;
        (images, groups)
    };
    let key_of = |image: &AcquiredImage| StackChannelKey {
        target_id: psf_stacking::ids::StackTarget::new(project_id, image.target_id, mosaic),
        filter_name: image.filter_name.clone(),
        exposure_group_key: exposure_groups
            .by_image
            .get(&image.id)
            .map(|group| group.key.clone()),
    };
    let mut current: BTreeMap<StackChannelKey, Vec<&AcquiredImage>> = BTreeMap::new();
    let mut names: HashMap<StackChannelKey, String> = HashMap::new();
    let mosaic_name = mosaic
        .then(|| {
            latest
                .groups
                .first()
                .map(|entry| entry.group.target_name.clone())
        })
        .flatten();
    for (image, _, target_name) in &images {
        let key = key_of(image);
        names.entry(key.clone()).or_insert_with(|| {
            let mut name = super::channel_label(
                mosaic_name.as_deref().unwrap_or(target_name),
                &image.filter_name,
            );
            if let Some(group) = exposure_groups.by_image.get(&image.id) {
                name.push_str(" · ");
                name.push_str(&group.label);
            }
            name
        });
        current.entry(key).or_default().push(image);
    }
    let remembered = latest
        .groups
        .iter()
        .map(|entry| {
            (
                StackChannelKey {
                    target_id: entry.group.target_id,
                    filter_name: entry.group.filter_name.clone(),
                    exposure_group_key: entry
                        .group
                        .exposure_group
                        .as_ref()
                        .map(|group| group.key.clone()),
                },
                (
                    entry
                        .group
                        .input_images
                        .iter()
                        .map(|image| (image.image_id, image.grading_status))
                        .collect::<HashSet<_>>(),
                    entry.scoring,
                ),
            )
        })
        .collect::<HashMap<_, _>>();
    // Read once, so every channel of the refresh scores the same way.
    let scoring = psf_guard_core::scoring_defaults::current();
    let mut request =
        refresh_request(&latest, &[], &scoring).unwrap_or_else(|| StackPreviewRequest {
            mosaic: false,
            image_ids: Vec::new(),
            accepted_only: false,
            force: false,
            north_up: false,
            calibration: psf_stacking::calibration::CalibrationMode::Auto,
            calibration_overrides: Vec::new(),
            order: Default::default(),
            scoring: scoring_overrides(&scoring),
            method: None,
            color_defaults: None,
            channel: None,
        });
    let recent_since = new_channel_since();
    let mut channels = Vec::new();
    let mut restack = Vec::new();
    let mut fresh = Vec::new();
    for (key, frames) in &current {
        let name = names.get(key).cloned().unwrap_or_default();
        match remembered.get(key) {
            Some((built, built_scoring)) => {
                channels.push(key.clone());
                let now = frames
                    .iter()
                    .map(|image| (image.id, image.grading_status))
                    .collect::<HashSet<_>>();
                // A card scored otherwise than the server's defaults is
                // stacked again too, and listed as such.
                if &now != built || *built_scoring != scoring {
                    restack.push((claim_key(project_id, key), name));
                }
            }
            None if build_new => {
                // As the build will count them: accepted frames only when the
                // project's cards stack only those, else anything not rejected.
                let usable = frames
                    .iter()
                    .filter(|image| {
                        if request.accepted_only {
                            image.grading_status == 1
                        } else {
                            image.grading_status != 2
                        }
                    })
                    .count();
                let recent = frames.iter().any(|image| {
                    recent_since
                        .is_none_or(|since| image.acquired_date.is_some_and(|at| at >= since))
                });
                if usable >= 2 && recent {
                    channels.push(key.clone());
                    fresh.push((claim_key(project_id, key), format!("{name} (new)")));
                }
            }
            None => {}
        }
    }
    if channels.is_empty() {
        return Ok(None);
    }
    let targets = channels
        .iter()
        .map(|key| key.target_id)
        .collect::<HashSet<_>>();
    // Every frame of the targets involved, so each channel's siblings vote on
    // the pier-side mapping as they do in a person's build.
    let image_ids = images
        .iter()
        .filter(|(image, _, _)| {
            mosaic || targets.contains(&psf_stacking::ids::StackTarget::from(image.target_id))
        })
        .map(|(image, _, _)| image.id)
        .collect::<Vec<_>>();
    request.mosaic = mosaic;
    request.image_ids = image_ids;
    restack.extend(fresh);
    Ok(Some(RefreshPlan {
        request,
        channels,
        expected: restack,
    }))
}

/// The request that rebuilds what a project's cards remember, over the
/// frames the project holds now, scored with `scoring`, the server's
/// defaults. `None` when fewer than two frames remain in the remembered
/// channels.
pub(super) fn refresh_request(
    latest: &LatestStackPreviews,
    images: &[AcquiredImage],
    scoring: &StackScoringSettings,
) -> Option<StackPreviewRequest> {
    let newest = latest
        .groups
        .iter()
        .max_by_key(|group| (group.created_unix_seconds, group.job_id.clone()))?;
    let channels: HashSet<(psf_stacking::ids::StackTarget, String)> = latest
        .groups
        .iter()
        .map(|group| (group.group.target_id, group.group.filter_name.clone()))
        .collect();
    let mut image_ids: Vec<psf_stacking::ids::ImageId> = images
        .iter()
        .filter(|image| {
            channels.contains(&(
                if newest.group.target_id.is_mosaic() {
                    newest.group.target_id
                } else {
                    psf_stacking::ids::StackTarget::from(image.target_id)
                },
                image.filter_name.clone(),
            ))
        })
        .map(|image| image.id)
        .collect();
    image_ids.sort_unstable();
    image_ids.dedup();
    // With no images given, only the settings are wanted.
    if image_ids.len() < 2 && !images.is_empty() {
        return None;
    }
    // Each card keeps its own calibration choice; the request carries the
    // exceptions from the default.
    let mut calibration_overrides: BTreeMap<
        (psf_stacking::ids::StackTarget, String, Option<String>),
        CalibrationOverride,
    > = BTreeMap::new();
    for group in &latest.groups {
        let mode = group.group.calibration.mode;
        if mode == psf_stacking::calibration::CalibrationMode::Auto {
            continue;
        }
        let key = group
            .group
            .exposure_group
            .as_ref()
            .map(|exposure| exposure.key.clone());
        calibration_overrides
            .entry((
                group.group.target_id,
                group.group.filter_name.clone(),
                key.clone(),
            ))
            .or_insert(CalibrationOverride {
                target_id: group.group.target_id,
                filter_name: group.group.filter_name.clone(),
                exposure_group_key: key,
                calibration: mode,
            });
    }
    let north_up = newest
        .group
        .sky_orientation
        .as_ref()
        .is_some_and(|orientation| orientation.convention == seiza_stacking::SKY_ORIENTATION_NAME);
    Some(StackPreviewRequest {
        mosaic: newest.group.target_id.is_mosaic(),
        image_ids,
        accepted_only: newest.accepted_only,
        force: false,
        north_up,
        calibration: psf_stacking::calibration::CalibrationMode::Auto,
        calibration_overrides: calibration_overrides.into_values().collect(),
        order: newest.order,
        // The server's scoring defaults, not the card's: a card built with
        // other scoring shows out of date against the views, and this
        // rebuild brings it in line.
        scoring: scoring_overrides(scoring),
        // The server's current method, so a settings change reaches the next refresh.
        method: None,
        // An automatic refresh adds the default Color setup's pipeline.
        color_defaults: None,
        channel: None,
    })
}

/// The overrides that reproduce a scoring snapshot.
fn scoring_overrides(scoring: &StackScoringSettings) -> ScoringOverrideQuery {
    ScoringOverrideQuery {
        penalty_satellite: Some(scoring.penalty_satellite),
        penalty_pointing: Some(scoring.penalty_pointing),
        penalty_temporal: Some(scoring.penalty_temporal),
        penalty_hfr_rise: Some(scoring.penalty_hfr_rise),
        penalty_star_loss: Some(scoring.penalty_star_loss),
        hfr_reject_above: scoring.hfr_reject_above,
        star_count_reject_below: scoring.star_count_reject_below,
        star_source: Some(scoring.star_source),
    }
}

/// Compose a target's color previews again once a build leaves none of its
/// channels waiting, so color follows the channels in the queue: the ones
/// composed before, from the newest stack of each of their channels, and,
/// when the build carried a color pipeline and the target has none, its
/// first composite. A target another build is still stacking
/// waits for that build, which composes it when it ends.
pub(super) fn compose_colors_after<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    job: &StackPreviewJob,
) {
    // Every target the build touched: a channel that stopped or failed
    // still releases the color its finished siblings were waiting on.
    let targets = job
        .groups
        .iter()
        .map(|group| group.target_id)
        .collect::<std::collections::BTreeSet<_>>();
    for target_id in targets {
        if state.stack_previews().target_still_building(
            &job.database_id,
            job.project_id,
            target_id,
            &job.job_id,
        ) {
            continue;
        }
        let planned = match color::requests_after_build(
            ctx,
            job.project_id,
            target_id,
            job.color_defaults.as_ref(),
        ) {
            Ok(planned) => planned,
            Err(error) => {
                tracing::warn!(
                    db = %ctx.catalog().id.as_str(),
                    project_id = %job.project_id,
                    %target_id,
                    "could not plan the color previews after a build: {error:?}"
                );
                continue;
            }
        };
        for request in planned.requests {
            enqueue_color_after(
                state,
                ctx,
                job.project_id,
                &request,
                job.automatic,
                planned.first,
            );
        }
    }
}

/// Queue one color preview after a build, unless the same one is already
/// queued, running, or built. Automatic work does not try a target's
/// `first` color preview again when the same composition failed, which
/// would otherwise fail again on every refresh. The failure is remembered
/// in memory only, so the next try comes after a restart or once the
/// failed job is no longer kept. A person's build tries it again, and so
/// does the recomposition of a preview the target already has, since its
/// failure can be temporary.
fn enqueue_color_after<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: psf_stacking::ids::ProjectId,
    request: &StackColorRequest,
    automatic: bool,
    first: bool,
) {
    let mut prepared = match color::prepare_color_job_with_mosaic_solve(
        state.as_ref(),
        ctx,
        project_id,
        request,
        super::job_priority(automatic),
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            tracing::warn!(
                db = %ctx.catalog().id.as_str(),
                %project_id,
                "could not prepare a color preview after a build: {error:?}"
            );
            return;
        }
    };
    let color_id = prepared.public.job_id.clone();
    if let Some(existing) = state.stack_previews().get_color(&color_id)
        && (matches!(
            existing.state,
            StackJobState::Queued | StackJobState::Running | StackJobState::Completed
        ) || (automatic && first && existing.state == StackJobState::Failed))
    {
        return;
    }
    let manifest = color::color_manifest_path(&prepared.stack_root, &color_id);
    if let Ok(bytes) = std::fs::read(&manifest)
        && let Ok(existing) = serde_json::from_slice::<StackColorJob>(&bytes)
        && existing.state == StackJobState::Completed
        && color::color_job_artifacts_exist(&prepared.stack_root, &existing)
    {
        return;
    }
    prepared.public.automatic = automatic;
    if !state.stack_previews().insert_color(prepared.public.clone()) {
        tracing::warn!("color preview after a build skipped: too many color jobs are active");
        return;
    }
    tracing::info!(
        db = %ctx.catalog().id.as_str(),
        %project_id,
        job_id = %color_id,
        "Composing the {} color preview after its channels were stacked",
        prepared.public.label
    );
    let origin = super::journal::JournaledStackJob::color(
        ctx.catalog().id.as_str(),
        project_id,
        request,
        Some(&prepared.public.job_id),
        automatic,
    );
    color::enqueue_color_job(Arc::clone(state), prepared, request, origin, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestCatalog;
    use crate::test_host::TestHost;

    fn minutes(count: u64) -> Duration {
        Duration::from_secs(count * 60)
    }

    fn key(project: Option<psf_stacking::ids::ProjectId>) -> RefreshKey {
        RefreshKey {
            database_id: "db-one".into(),
            project_id: project,
        }
    }

    use super::super::scoring_from_overrides;
    use super::POLICY_LOCK;

    fn enabled(arrival: u32, grade: u32) -> std::sync::MutexGuard<'static, ()> {
        let guard = POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        configure(AutomationPolicy {
            enabled: true,
            arrival_delay_minutes: arrival,
            grade_delay_minutes: grade,
            build_new_channels: false,
            new_channel_window_days: DEFAULT_NEW_CHANNEL_WINDOW_DAYS,
            reapply_processing: true,
        });
        guard
    }

    #[test]
    fn a_waiting_refresh_is_listed_skipped_or_brought_forward() {
        let _guard = POLICY_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        configure(AutomationPolicy {
            enabled: true,
            ..AutomationPolicy::default()
        });
        let refresh = AutomaticStackRefresh::default();
        refresh.touch_projects(
            "db-a",
            [7, 8].map(psf_stacking::ids::ProjectId),
            RefreshReason::Arrival,
        );
        refresh.touch_projects(
            "db-a",
            [9].map(psf_stacking::ids::ProjectId),
            RefreshReason::Grade,
        );
        let scheduled = refresh.scheduled();
        assert_eq!(scheduled.len(), 3);
        // Arrivals settle sooner than grades, so they lead.
        assert_eq!(
            scheduled[2].project_id,
            Some(psf_stacking::ids::ProjectId(9))
        );
        assert_eq!(scheduled[2].reason, RefreshReason::Grade);
        let key = |project| RefreshKey {
            database_id: "db-a".into(),
            project_id: Some(project),
        };
        assert!(refresh.skip(&key(psf_stacking::ids::ProjectId(8))));
        assert!(!refresh.skip(&key(psf_stacking::ids::ProjectId(8))));
        assert!(refresh.run_now(&key(psf_stacking::ids::ProjectId(9))));
        let scheduled = refresh.scheduled();
        assert_eq!(
            scheduled[0].project_id,
            Some(psf_stacking::ids::ProjectId(9))
        );
        assert_eq!(scheduled[0].due_in_seconds, 0);
        assert_eq!(refresh.ordered_due(Instant::now()).len(), 1);
        configure(AutomationPolicy::default());
    }

    #[test]
    fn a_stream_of_arrivals_settles_but_not_forever() {
        let _policy = enabled(5, 15);
        let refresh = AutomaticStackRefresh::default();
        let start = Instant::now();
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(1))),
            RefreshReason::Arrival,
            start,
        );
        assert!(refresh.take_due(start + minutes(4)).is_empty(), "not yet");
        // Each new frame pushes the run out by the full delay again.
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(1))),
            RefreshReason::Arrival,
            start + minutes(4),
        );
        assert!(refresh.take_due(start + minutes(6)).is_empty());
        for touch in [8u64, 12, 16, 19] {
            refresh.touch(
                key(Some(psf_stacking::ids::ProjectId(1))),
                RefreshReason::Arrival,
                start + minutes(touch),
            );
        }
        // The cap from the first touch: four delays, twenty minutes.
        assert!(refresh.take_due(start + minutes(19)).is_empty());
        let due = refresh.take_due(start + minutes(20));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].1.reason, RefreshReason::Arrival);
        assert_eq!(refresh.pending_count(), 0);
    }

    #[test]
    fn grades_wait_longer_and_an_arrival_pulls_them_in() {
        let _policy = enabled(5, 15);
        let refresh = AutomaticStackRefresh::default();
        let start = Instant::now();
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(7))),
            RefreshReason::Grade,
            start,
        );
        assert!(refresh.take_due(start + minutes(14)).is_empty());
        // A later grade change pushes the refresh out again.
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(7))),
            RefreshReason::Grade,
            start + minutes(10),
        );
        assert!(refresh.take_due(start + minutes(20)).is_empty());
        // New frames outrank waiting grades: due in the arrival delay, and
        // no sooner, even late in a long grading stream.
        for touch in [22u64, 30, 40, 50] {
            refresh.touch(
                key(Some(psf_stacking::ids::ProjectId(7))),
                RefreshReason::Grade,
                start + minutes(touch),
            );
        }
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(7))),
            RefreshReason::Arrival,
            start + minutes(55),
        );
        assert!(
            refresh.take_due(start + minutes(59)).is_empty(),
            "the arrival settles first"
        );
        let due = refresh.take_due(start + minutes(60));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].1.reason, RefreshReason::Arrival);
        // And a grade change after an arrival does not push the arrival out.
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(8))),
            RefreshReason::Arrival,
            start,
        );
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(8))),
            RefreshReason::Grade,
            start + minutes(1),
        );
        assert_eq!(refresh.take_due(start + minutes(5)).len(), 1);
    }

    #[test]
    fn a_postponed_refresh_keeps_its_history_and_disabled_automation_takes_nothing() {
        let _policy = enabled(5, 15);
        let refresh = AutomaticStackRefresh::default();
        let start = Instant::now();
        refresh.touch(key(None), RefreshReason::Sync, start);
        let mut due = refresh.take_due(start + minutes(5));
        let (key_taken, pending) = due.pop().unwrap();
        assert_eq!(key_taken, key(None));
        // Held for a busy worker, it stays due: the next look takes it.
        refresh.hold(key_taken, pending);
        let again = refresh.take_due(start + minutes(5));
        assert_eq!(again.len(), 1);
        assert_eq!(
            again[0].1.first_touched, start,
            "the cap still counts from the first touch"
        );

        configure(AutomationPolicy::default());
        refresh.touch(
            key(Some(psf_stacking::ids::ProjectId(1))),
            RefreshReason::Arrival,
            start,
        );
        assert_eq!(refresh.pending_count(), 0, "off means nothing is queued");
    }

    fn image(id: i32, target_id: psf_stacking::ids::TargetId, filter: &str) -> AcquiredImage {
        AcquiredImage {
            id: psf_stacking::ids::ImageId(id),
            project_id: psf_stacking::ids::ProjectId(1),
            target_id,
            acquired_date: Some(1_700_000_000 + i64::from(id)),
            filter_name: filter.into(),
            grading_status: 1,
            metadata: "{}".into(),
            reject_reason: None,
            profile_id: None,
            guid: None,
        }
    }

    fn remembered(
        target_id: psf_stacking::ids::StackTarget,
        filter: &str,
        created: i64,
        mode: psf_stacking::calibration::CalibrationMode,
        north_up: bool,
    ) -> serde_json::Value {
        let calibration = serde_json::to_value(psf_stacking::calibration::AppliedCalibration {
            mode,
            ..Default::default()
        })
        .unwrap();
        serde_json::json!({
            "job_id": format!("job-{filter}-{created}"),
            "artifact_revision": "rev",
            "accepted_only": created % 2 == 0,
            "created_unix_seconds": created,
            "cache_version": super::super::STACK_PREVIEW_CACHE_VERSION,
            "order": "capture",
            "weighting": if filter == "G" { "noise" } else { "equal" },
            "scoring": {"penalty_satellite": 0.5, "penalty_pointing": 1.0, "penalty_temporal": 1.0, "hfr_reject_above": 3.0, "star_count_reject_below": null},
            "group": {
                "index": 0, "target_id": target_id, "target_name": "T", "filter_name": filter,
                "state": "ready", "total_candidates": 2, "eligible_frames": 2, "quality_excluded": 0,
                "missing_files": 0, "processed_frames": 2, "accepted_frames": 2, "rejected_frames": 0,
                "reference_image_id": 1, "total_exposure_seconds": 600.0, "preview_url": null, "fits_url": null,
                "error": null, "frames": [],
                "calibration": calibration,
                "sky_orientation": north_up.then(|| serde_json::json!({
                    "convention": seiza_stacking::SKY_ORIENTATION_NAME, "version": 1, "source": "sky_anchor",
                    "output_width": 10, "output_height": 10,
                    "source_to_output": seiza_stacking::AffineTransform::IDENTITY
                }))
            }
        })
    }

    #[test]
    fn mosaic_refresh_uses_every_panel_and_keeps_panel_builds_independent() {
        let _guard = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let old = BUILD_NEW_CHANNELS.swap(false, Ordering::Relaxed);
        let directory = tempfile::tempdir().unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch("INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Heart','profile','heart');
            INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid) VALUES(1,'Panel 1',1,1,10,20,0,0,100,'panel-1'),(2,'Panel 2',1,1,11,20,0,0,100,'panel-2');
            CREATE TABLE psf_guard_project_processing(project_key TEXT PRIMARY KEY,split_exposure_groups INTEGER NOT NULL,split_chosen INTEGER);
            INSERT INTO psf_guard_project_processing VALUES('guid:heart',0,1);
            INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,filtername) VALUES(1,1,1,1,'{}','Ha'),(2,1,2,1,'{}','Ha'),(3,1,2,1,'{}','Ha');").unwrap();
        let mut ctx = TestCatalog::new_for_test(conn);
        ctx.use_storage_for_test(directory.path());
        let mut mosaic = remembered(
            psf_stacking::ids::StackTarget(-1),
            "Ha",
            10,
            psf_stacking::calibration::CalibrationMode::Auto,
            true,
        );
        mosaic["group"]["target_name"] = serde_json::json!("Heart mosaic");
        mosaic["group"]["input_images"] = serde_json::json!([{"image_id":1,"grading_status":1},{"image_id":2,"grading_status":1}]);
        let latest = serde_json::json!({"schema_version":1,"database_id":ctx.id,"project_id":1,"updated_unix_seconds":1,"groups":[mosaic]});
        let path = latest_path(&ctx.stack_root, psf_stacking::ids::ProjectId(1));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(&latest).unwrap()).unwrap();
        let plan = plan_refresh_mode(&ctx, psf_stacking::ids::ProjectId(1), true)
            .unwrap()
            .unwrap();
        assert!(plan.request.mosaic);
        let mut ids = plan.request.image_ids.clone();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3].map(psf_stacking::ids::ImageId));
        assert_eq!(plan.channels.len(), 1);
        assert_eq!(
            plan.channels[0].target_id,
            psf_stacking::ids::StackTarget(-1)
        );
        assert_eq!(plan.expected.len(), 1);
        assert!(plan.expected[0].1.contains("Heart mosaic"));
        assert!(plan_refresh(&ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .is_none());
        BUILD_NEW_CHANNELS.store(old, Ordering::Relaxed);
    }

    #[test]
    fn a_waiting_refresh_names_only_the_channels_it_will_stack() {
        let _guard = POLICY_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let directory = tempfile::tempdir().unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch("INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Project','profile','project-one');
            INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
                VALUES(1,'T',1,1,10,20,0,0,100,'target-one');
            CREATE TABLE psf_guard_project_processing(project_key TEXT PRIMARY KEY,split_exposure_groups INTEGER NOT NULL,split_chosen INTEGER);
            INSERT INTO psf_guard_project_processing VALUES('guid:project-one',0,1);").unwrap();
        let now = chrono::Utc::now().timestamp();
        let long_ago = now - 400 * 86_400;
        // R was stacked from frames 1 and 2; G never was, and its frames are
        // recent; B never was, and its frames are old.
        for (id, filter, at) in [
            (1, "R", long_ago),
            (2, "R", long_ago),
            (3, "G", now),
            (4, "G", now),
            (5, "B", long_ago),
            (6, "B", long_ago),
        ] {
            conn.execute("INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,filtername)
                VALUES(?1,1,1,1,'{}',?2,?3)", rusqlite::params![id, at, filter]).unwrap();
        }
        let mut ctx = TestCatalog::new_for_test(conn);
        ctx.use_storage_for_test(directory.path());
        let ctx = Arc::new(ctx);
        let mut stacked = remembered(
            psf_stacking::ids::StackTarget(1),
            "R",
            10,
            psf_stacking::calibration::CalibrationMode::Auto,
            true,
        );
        stacked["group"]["input_images"] = serde_json::json!([
            {"image_id": 1, "grading_status": 1},
            {"image_id": 2, "grading_status": 1}
        ]);
        // Scored as the server's defaults, the built-in values here.
        stacked["scoring"] = serde_json::to_value(StackScoringSettings::default()).unwrap();
        let latest = serde_json::json!({
            "schema_version": 1, "database_id": ctx.id, "project_id": 1, "updated_unix_seconds": 5,
            "groups": [stacked]
        });
        let path = latest_path(&ctx.stack_root, psf_stacking::ids::ProjectId(1));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_vec(&latest).unwrap()).unwrap();

        // R is current: the refresh would only find cache hits, so it
        // expects nothing and the queue does not list it.
        configure(AutomationPolicy {
            enabled: true,
            ..AutomationPolicy::default()
        });
        let plan = plan_refresh(&ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .expect("R is followed");
        assert!(plan.expected.is_empty(), "{:?}", plan.expected);
        let names = |plan: &RefreshPlan| {
            plan.expected
                .iter()
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(plan.channels.len(), 1);

        // A card scored otherwise than the server's defaults restacks, and
        // the queue lists it, though no frame or grade moved.
        let mut scored_otherwise = latest.clone();
        scored_otherwise["groups"][0]["scoring"]["penalty_satellite"] = serde_json::json!(0.5);
        std::fs::write(&path, serde_json::to_vec(&scored_otherwise).unwrap()).unwrap();
        let plan = plan_refresh(&ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        assert_eq!(names(&plan), vec!["T · R".to_string()]);
        std::fs::write(&path, serde_json::to_vec(&latest).unwrap()).unwrap();

        // A new R frame, and R is due to restack.
        {
            let db = ctx.db();
            db.lock()
                .unwrap()
                .execute("INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,filtername)
                    VALUES(7,1,1,1,'{}',?1,'R')", [now])
                .unwrap();
        }
        let plan = plan_refresh(&ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        assert_eq!(names(&plan), ["T · R"]);

        // With new channels on, G's recent frames are stacked too; B's old
        // ones are left alone.
        configure(AutomationPolicy {
            enabled: true,
            build_new_channels: true,
            ..AutomationPolicy::default()
        });
        let plan = plan_refresh(&ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        assert_eq!(names(&plan), ["T · R", "T · G (new)"]);
        assert_eq!(plan.channels.len(), 2);
        // Every frame of the target goes in, so each channel's siblings vote
        // on the pier-side mapping.
        assert_eq!(plan.request.image_ids.len(), 7);

        // With no cutoff, B's old frames are stacked too.
        configure(AutomationPolicy {
            enabled: true,
            build_new_channels: true,
            new_channel_window_days: 0,
            ..AutomationPolicy::default()
        });
        let plan = plan_refresh(&ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        assert_eq!(names(&plan), ["T · R", "T · B (new)", "T · G (new)"]);
        configure(AutomationPolicy::default());
    }

    /// Project 1 of a database whose R card was stacked from frames 1 and
    /// 2, and which has a new R frame since: a refresh would restack R.
    fn project_with_a_stale_channel() -> (tempfile::TempDir, Arc<TestCatalog>) {
        let directory = tempfile::tempdir().unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch("INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Project','profile','project-one');
            INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
                VALUES(1,'T',1,1,10,20,0,0,100,'target-one');
            CREATE TABLE psf_guard_project_processing(project_key TEXT PRIMARY KEY,split_exposure_groups INTEGER NOT NULL,split_chosen INTEGER);
            INSERT INTO psf_guard_project_processing VALUES('guid:project-one',0,1);").unwrap();
        let now = chrono::Utc::now().timestamp();
        // The frames are on disk, so a refresh can start a build of them;
        // it fails once it reads them, which no test here waits for.
        let images = directory.path().join("images");
        std::fs::create_dir_all(&images).unwrap();
        for id in 1..=3 {
            let name = format!("r{id}.fits");
            std::fs::write(images.join(&name), b"not a fits").unwrap();
            let metadata = serde_json::json!({ "FileName": name }).to_string();
            conn.execute("INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,filtername)
                VALUES(?1,1,1,1,?2,?3,'R')", rusqlite::params![id, metadata, now]).unwrap();
        }
        let mut ctx = TestCatalog::new_for_test(conn);
        ctx.use_storage_for_test(directory.path());
        ctx.image_dirs = vec![images.to_string_lossy().into_owned()];
        ctx.image_dir_paths = vec![images];
        let mut stacked = remembered(
            psf_stacking::ids::StackTarget(1),
            "R",
            10,
            psf_stacking::calibration::CalibrationMode::Auto,
            true,
        );
        stacked["group"]["input_images"] = serde_json::json!([
            {"image_id": 1, "grading_status": 1},
            {"image_id": 2, "grading_status": 1}
        ]);
        let latest = serde_json::json!({
            "schema_version": 1, "database_id": ctx.id, "project_id": 1, "updated_unix_seconds": 5,
            "groups": [stacked]
        });
        let path = latest_path(&ctx.stack_root, psf_stacking::ids::ProjectId(1));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_vec(&latest).unwrap()).unwrap();
        (directory, Arc::new(ctx))
    }

    #[test]
    fn a_due_refresh_is_planned_after_a_persons_work() {
        // The policy is held outside the runtime: an async test cannot hold
        // a blocking lock across its awaits.
        let _policy = enabled(5, 15);
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(refresh_while_a_person_works());
        configure(AutomationPolicy::default());
    }

    async fn refresh_while_a_person_works() {
        let (_directory, ctx) = project_with_a_stale_channel();
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        state
            .databases
            .write()
            .unwrap()
            .insert(ctx.id.clone(), Arc::clone(&ctx));
        // A person's scan runs while the refresh comes due: the refresh is
        // not planned on the person's time, and is listed as waiting.
        let person = state.begin_named_interactive_job("a quality scan");
        state.auto_stacks().touch_projects(
            &ctx.id,
            [1].map(psf_stacking::ids::ProjectId),
            RefreshReason::Arrival,
        );
        let key = RefreshKey {
            database_id: ctx.id.clone(),
            project_id: Some(psf_stacking::ids::ProjectId(1)),
        };
        assert!(state.auto_stacks().run_now(&key));
        tick(&state).await;
        let automatic_build = || {
            state
                .stack_previews()
                .jobs
                .lock()
                .unwrap()
                .values()
                .find(|job| job.automatic && job.project_id == psf_stacking::ids::ProjectId(1))
                .cloned()
        };
        assert!(
            automatic_build().is_none(),
            "it was planned on the person's time"
        );
        let scheduled = state.auto_stacks().scheduled();
        assert!(scheduled[0].waiting);
        let listed = super::super::name_scheduled(
            state.as_ref(),
            scheduled,
            crate::activity::RefreshPlanning::Plan,
        );
        assert_eq!(listed[0].waiting_for.as_deref(), Some("a quality scan"));

        // Quiet for long enough: its build joins the line as automatic
        // work, and the refresh leaves the list, starting set and all.
        drop(person);
        state.interactive_ended_ago(RESUME_QUIET);
        tick(&state).await;
        let build = automatic_build().expect("the refresh queued no build");
        assert!(matches!(
            build.state,
            StackJobState::Queued | StackJobState::Running
        ));
        assert!(state.auto_stacks().scheduled().is_empty());
        assert!(state.auto_stacks().starting.lock().unwrap().is_empty());
        // It carries the default color pipeline, so the target gets its
        // first color preview once its channels are stacked.
        assert_eq!(
            serde_json::to_value(&build.color_defaults).unwrap(),
            serde_json::to_value(Some(state.default_color_processing())).unwrap()
        );
        state.stack_previews().request_cancel(&build.job_id);
    }

    /// A server whose setups file marks a Color setup whose red stretch
    /// aims at `target_median` as the default.
    fn state_with_default_color_setup(
        directory: &std::path::Path,
        target_median: f64,
    ) -> Arc<TestHost> {
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        let registry = directory.join("config.json");
        *state.registry.path.write().unwrap() = Some(registry.clone());
        mark_default_color_setup(&registry, target_median);
        state
    }

    fn mark_default_color_setup(registry: &std::path::Path, target_median: f64) {
        use psf_guard_studio_pictures::processing_setups::{
            ProcessingSetupKind, ProcessingSetupRecord, ProcessingSetupsRegistry,
        };
        let path = ProcessingSetupsRegistry::path_for_database_registry(registry);
        let mut setups = ProcessingSetupsRegistry::load(&path).unwrap();
        let name = format!("Median {target_median}");
        setups
            .upsert(ProcessingSetupRecord {
                name: name.clone(),
                kind: ProcessingSetupKind::Color,
                settings: serde_json::json!({
                    "input_stretches": { "red": [{
                        "model": { "type": "auto-mtf", "target_median": target_median,
                                   "shadows_clip": -2.8 },
                        "color_strategy": "linked",
                    }] },
                }),
                created_unix_seconds: 1,
                updated_unix_seconds: 1,
                other_fields: Default::default(),
            })
            .unwrap();
        setups.seed_default_color(serde_json::json!({}));
        setups.mark_default_color(&name).unwrap();
        setups.save(&path).unwrap();
    }

    fn red_median(request: &StackPreviewRequest) -> f64 {
        let defaults = request
            .color_defaults
            .as_ref()
            .expect("the refresh carries no color pipeline");
        serde_json::to_value(&defaults.input_stretches[&color::StackColorRole::Red]).unwrap()[0]
            ["model"]["target_median"]
            .as_f64()
            .unwrap()
    }

    #[test]
    fn a_refresh_carries_the_default_color_setup_as_it_is_now() {
        let (_directory, ctx) = project_with_a_stale_channel();
        let setups = tempfile::tempdir().unwrap();
        let state = state_with_default_color_setup(setups.path(), 0.1);
        let plan = plan_automatic_refresh(state.as_ref(), &ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        assert_eq!(red_median(&plan.request), 0.1);
        // Every channel has a stretch, whichever channels the setup named.
        assert_eq!(
            plan.request.color_defaults.unwrap().input_stretches.len(),
            7
        );

        // Another setup marked since: the next refresh reads it.
        mark_default_color_setup(&setups.path().join("config.json"), 0.3);
        let plan = plan_automatic_refresh(state.as_ref(), &ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        assert_eq!(red_median(&plan.request), 0.3);
    }

    #[test]
    fn a_refresh_that_builds_a_new_channel_carries_the_default_color_setup() {
        let guard = POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        configure(AutomationPolicy {
            enabled: true,
            build_new_channels: true,
            ..AutomationPolicy::default()
        });
        let (_directory, ctx) = project_with_a_stale_channel();
        // No card yet: R is a new channel.
        std::fs::remove_file(latest_path(
            &ctx.stack_root,
            psf_stacking::ids::ProjectId(1),
        ))
        .unwrap();
        let setups = tempfile::tempdir().unwrap();
        let state = state_with_default_color_setup(setups.path(), 0.15);
        let plan = plan_automatic_refresh(state.as_ref(), &ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap();
        configure(AutomationPolicy::default());
        drop(guard);
        assert_eq!(plan.expected.len(), 1, "{:?}", plan.expected);
        assert_eq!(red_median(&plan.request), 0.15);
    }

    #[test]
    fn a_finished_build_a_refresh_finds_takes_the_refreshs_color_pipeline_unless_a_person_chose_one(
    ) {
        let (_directory, ctx) = project_with_a_stale_channel();
        let setups = tempfile::tempdir().unwrap();
        let state = state_with_default_color_setup(setups.path(), 0.1);
        let request = plan_automatic_refresh(state.as_ref(), &ctx, psf_stacking::ids::ProjectId(1))
            .unwrap()
            .unwrap()
            .request;
        let mut chosen = request.color_defaults.clone().unwrap();
        chosen.input_stretches.insert(
            color::StackColorRole::Red,
            serde_json::from_value(serde_json::json!([{
                "model": { "type": "auto-mtf", "target_median": 0.4, "shadows_clip": -2.8 },
            }]))
            .unwrap(),
        );
        let finished = |automatic: bool, defaults: Option<&color::StackColorProcessing>| {
            let mut job: StackPreviewJob = serde_json::from_value(serde_json::json!({
                "schema_version": 2, "job_id": "f".repeat(64), "database_id": ctx.id,
                "project_id": 1, "state": "completed", "accepted_only": false,
                "created_unix_seconds": 1, "stacking_version": "", "groups": [], "error": null,
            }))
            .unwrap();
            job.automatic = automatic;
            job.color_defaults = defaults.cloned();
            with_refresh_color_defaults(job, &request)
        };
        let median = |job: StackPreviewJob| {
            red_median(&StackPreviewRequest {
                color_defaults: job.color_defaults,
                ..request.clone()
            })
        };
        // An automatic build carries the pipeline it was built with, or
        // none from before defaults: either way the refresh's applies.
        assert_eq!(median(finished(true, None)), 0.1);
        assert_eq!(median(finished(true, Some(&chosen))), 0.1);
        // A person's build keeps the pipeline they asked with.
        assert_eq!(median(finished(false, Some(&chosen))), 0.4);
        assert_eq!(median(finished(false, None)), 0.1);
    }

    #[test]
    fn a_refresh_being_started_is_still_listed_and_listed_once() {
        let _policy = enabled(5, 15);
        let refresh = AutomaticStackRefresh::default();
        refresh.touch_projects(
            "db-a",
            [7].map(psf_stacking::ids::ProjectId),
            RefreshReason::Arrival,
        );
        let key = RefreshKey {
            database_id: "db-a".into(),
            project_id: Some(psf_stacking::ids::ProjectId(7)),
        };
        assert!(refresh.run_now(&key));
        // The scheduler takes it to start: until its builds are in the line,
        // the list still shows it, waiting.
        let taken = refresh.take_due(Instant::now());
        refresh
            .starting
            .lock()
            .unwrap()
            .extend(taken.iter().cloned());
        let listed = refresh.scheduled();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].waiting);
        // Put back while still marked as starting, it is listed once.
        for (key, pending) in taken {
            refresh.hold(key, pending);
        }
        assert_eq!(refresh.scheduled().len(), 1);
        refresh.starting.lock().unwrap().clear();
        assert_eq!(refresh.scheduled().len(), 1);
        configure(AutomationPolicy::default());
    }

    #[test]
    fn a_settling_refresh_is_not_waiting() {
        let _policy = enabled(5, 15);
        let refresh = AutomaticStackRefresh::default();
        refresh.touch_projects(
            "db-a",
            [7].map(psf_stacking::ids::ProjectId),
            RefreshReason::Arrival,
        );
        let scheduled = refresh.scheduled();
        assert!(!scheduled[0].waiting, "still settling");
        assert!(scheduled[0].due_in_seconds > 0);
        configure(AutomationPolicy::default());
    }

    #[test]
    fn a_build_records_exactly_the_scoring_defaults_it_was_asked_for() {
        // The cards a refresh builds must record the server's defaults to
        // the bit, or the page would still show them out of date.
        for defaults in [
            StackScoringSettings::default(),
            StackScoringSettings {
                penalty_satellite: 0.3,
                penalty_pointing: 0.0,
                penalty_temporal: 2.0,
                penalty_hfr_rise: 1.5,
                penalty_star_loss: 0.7,
                hfr_reject_above: Some(2.55),
                star_count_reject_below: Some(505.0),
                star_source: psf_guard_quality::sequence_analysis::StarSource::Capture,
            },
        ] {
            assert_eq!(
                scoring_from_overrides(&scoring_overrides(&defaults)),
                defaults
            );
        }
    }

    #[test]
    fn a_refresh_asks_for_what_the_cards_remember_over_the_frames_the_project_holds_now() {
        let latest: LatestStackPreviews = serde_json::from_value(serde_json::json!({
            "schema_version": 1, "database_id": "db-one", "project_id": 1, "updated_unix_seconds": 5,
            "groups": [
                remembered(psf_stacking::ids::StackTarget(1), "R", 10, psf_stacking::calibration::CalibrationMode::Auto, false),
                remembered(psf_stacking::ids::StackTarget(1), "G", 12, psf_stacking::calibration::CalibrationMode::Off, true)
            ]
        }))
        .unwrap();
        let images = vec![
            image(1, psf_stacking::ids::TargetId(1), "R"),
            image(2, psf_stacking::ids::TargetId(1), "R"),
            image(3, psf_stacking::ids::TargetId(1), "G"),
            image(4, psf_stacking::ids::TargetId(1), "G"),
            image(5, psf_stacking::ids::TargetId(1), "G"),
            // A channel with no card is not part of the refresh.
            image(6, psf_stacking::ids::TargetId(1), "B"),
            // Nor is another target.
            image(7, psf_stacking::ids::TargetId(2), "R"),
        ];
        // The server's scoring defaults, not the cards' 50% satellite and
        // 3 px Max HFR.
        let server = StackScoringSettings {
            penalty_satellite: 0.3,
            hfr_reject_above: None,
            star_count_reject_below: Some(40.0),
            ..StackScoringSettings::default()
        };
        let request = refresh_request(&latest, &images, &server).expect("a request");
        assert_eq!(
            request.image_ids,
            [1, 2, 3, 4, 5].map(psf_stacking::ids::ImageId)
        );
        // The newest card's policies carry the request.
        assert!(request.accepted_only, "the G card at 12 was accepted-only");
        assert!(request.north_up);
        assert_eq!(
            request.method, None,
            "a refresh takes the server's current method"
        );
        assert_eq!(request.scoring.penalty_satellite, Some(0.3));
        assert_eq!(request.scoring.hfr_reject_above, None);
        assert_eq!(request.scoring.star_count_reject_below, Some(40.0));
        assert!(!request.force);
        // Only the card that chose something other than auto is an override.
        assert_eq!(request.calibration_overrides.len(), 1);
        assert_eq!(request.calibration_overrides[0].filter_name, "G");
        assert_eq!(
            request.calibration_overrides[0].calibration,
            psf_stacking::calibration::CalibrationMode::Off
        );
        assert!(
            refresh_request(&latest, &images[..1], &server).is_none(),
            "one frame cannot be stacked"
        );
    }
}
