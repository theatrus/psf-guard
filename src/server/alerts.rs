//! Night alerts: short messages to a phone or a chat when the frames of a
//! target turn bad, a target reaches its goal, a night's frames have been
//! stacked, or a rig's site nears dusk. See `docs/design/night-alerts.md` and
//! `docs/ALERTS.md`.
//!
//! The settings are one block in the registry ([`AlertSettings`]), shared
//! by every database. Each database has one alerts job ([`Alerts`]) that
//! checks the catalog after frames arrive, after the quality analysis
//! finishes, and every few minutes while an alert is on, since N.I.N.A.
//! writes frames into a Target Scheduler database without telling PSF Guard.
//! A look every few minutes checks only when the catalog changed. The job
//! reads the catalog read-only, scores frames as the automatic stacks do,
//! and writes only its own memory of what it sent, in the database's cache
//! folder.
//!
//! The plan for tonight is the exception: it is one message for each rig,
//! sent on a timer from the night plans
//! (`director::night_plans::tonights_plan`).

mod chatstronomy;
mod deliver;
pub mod routes;
mod stacks;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::concurrency::Stop;
use crate::db::Database;
use crate::sequence_analysis::{ImageQualityResult, IssueCategory};
use crate::server::database_context::DatabaseContext;
use crate::server::job_line::catalog::{CatalogJob, CatalogWork, Settling, Step};
use crate::server::state::AppState;

pub(crate) use deliver::send_to_all;
pub use deliver::Delivery;

/// How long the job waits after the last change, so a batch of frames is
/// checked once.
const SETTLE: Duration = Duration::from_secs(3 * 60);
/// The longest a steady stream of changes holds a check back.
const SETTLE_LONGEST: Duration = Duration::from_secs(10 * 60);
/// How often the job looks for frames written while no one told it.
const LOOK_EVERY: Duration = Duration::from_secs(5 * 60);
/// How far back a check looks for frames of the night.
const NIGHT: i64 = 12 * 60 * 60;
/// How recent the newest bad frame must be, so an import of an old night
/// sends nothing.
const FRESH: i64 = 2 * 60 * 60;
/// How long before the same target and filter alert again while their
/// frames stay bad.
const REPEAT_AFTER: i64 = 6 * 60 * 60;
/// How old the goal memory may be before a check starts a new baseline
/// rather than announce every target completed meanwhile.
const GOAL_MEMORY_FOR: i64 = 24 * 60 * 60;
/// The file that keeps what the job sent, in the database's cache folder.
const MEMORY_FILE: &str = "alerts-state.json";

/// The fewest and most bad frames in a row a person can ask for.
pub const MIN_BAD_FRAMES: u32 = 2;
pub const MAX_BAD_FRAMES: u32 = 20;
const DEFAULT_BAD_FRAMES: u32 = 3;

/// The longest before dusk a person can ask for tonight's plan, in minutes.
pub const MAX_MINUTES_BEFORE_DUSK: u32 = 6 * 60;
const DEFAULT_MINUTES_BEFORE_DUSK: u32 = 60;

// ----------------------------------------------------------------------
// Settings
// ----------------------------------------------------------------------

/// The alerts settings: where messages go and which alerts are on. Stored
/// in the registry as `alerts`; absent means every alert is off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AlertSettings {
    #[serde(default)]
    pub destinations: Vec<Destination>,
    #[serde(default)]
    pub frames_turning_bad: FramesTurningBad,
    #[serde(default)]
    pub goal_reached: GoalReached,
    #[serde(default)]
    pub stacks_refreshed: StacksRefreshed,
    #[serde(default)]
    pub tonights_plan: TonightsPlan,
    /// The address a phone reaches this server at, such as
    /// `https://guard.example.net`. When set, messages link to the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_address: Option<String>,
}

/// One place messages go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Destination {
    pub id: String,
    pub name: String,
    pub kind: DestinationKind,
    pub url: String,
    /// An access token, sent as `Authorization: Bearer` to ntfy and to a
    /// webhook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default = "on")]
    pub on: bool,
    /// A Chatstronomy destination's pairing with the Hub. Kept in the
    /// registry; never sent to the browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub pairing: Option<chatstronomy::Pairing>,
}

fn on() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Ntfy,
    Discord,
    Slack,
    Webhook,
    /// The Chatstronomy Hub, which posts in a telescope's Discord channels.
    Chatstronomy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FramesTurningBad {
    #[serde(default)]
    pub on: bool,
    /// How many of the newest frames of one filter must all be bad.
    #[serde(default = "default_bad_frames")]
    pub frames: u32,
}

impl Default for FramesTurningBad {
    fn default() -> Self {
        Self {
            on: false,
            frames: DEFAULT_BAD_FRAMES,
        }
    }
}

fn default_bad_frames() -> u32 {
    DEFAULT_BAD_FRAMES
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GoalReached {
    #[serde(default)]
    pub on: bool,
}

/// A message when a night's frames have been stacked: once automatic
/// refreshes finish and no frame has arrived for a while.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StacksRefreshed {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub send: StacksMessages,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StacksMessages {
    /// One message for each target, with its picture.
    #[default]
    EachTarget,
    /// One message for each database, listing every target.
    Summary,
}

/// A message for each rig before dusk at its site: what the rig is planned
/// to shoot tonight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TonightsPlan {
    #[serde(default)]
    pub on: bool,
    /// How long before dusk at the rig's site the message is sent.
    #[serde(default = "default_minutes_before_dusk")]
    pub minutes_before_dusk: u32,
}

impl Default for TonightsPlan {
    fn default() -> Self {
        Self {
            on: false,
            minutes_before_dusk: DEFAULT_MINUTES_BEFORE_DUSK,
        }
    }
}

fn default_minutes_before_dusk() -> u32 {
    DEFAULT_MINUTES_BEFORE_DUSK
}

impl AlertSettings {
    /// Drop any pairing these settings carry, and keep each one `stored`
    /// has for the same destination, kind and Hub address. A destination
    /// moved to another Hub must pair again.
    pub(crate) fn keep_pairings(&mut self, stored: Option<&AlertSettings>) {
        for destination in &mut self.destinations {
            destination.pairing = stored
                .into_iter()
                .flat_map(|stored| &stored.destinations)
                .find(|old| {
                    old.id == destination.id
                        && old.kind == destination.kind
                        && old.url == destination.url
                })
                .and_then(|old| old.pairing.clone());
        }
    }

    /// Whether a destination of `kind` is on.
    fn sends_to(&self, kind: DestinationKind) -> bool {
        self.destinations
            .iter()
            .any(|destination| destination.on && destination.kind == kind)
    }

    /// Whether any alert can be sent: an alert is on and a destination is.
    pub fn any_on(&self) -> bool {
        self.catalog_alerts_on() || self.sends_tonights_plan()
    }

    /// Whether an alert that reads a database's frames, plans or stacks can
    /// be sent. Each database's alerts job runs only for these.
    pub fn catalog_alerts_on(&self) -> bool {
        (self.frames_turning_bad.on || self.goal_reached.on || self.stacks_refreshed.on)
            && self.destinations.iter().any(|destination| destination.on)
    }

    /// Whether tonight's plan can be sent: it is on and a destination is.
    pub fn sends_tonights_plan(&self) -> bool {
        self.tonights_plan.on && self.destinations.iter().any(|destination| destination.on)
    }

    /// The settings as saved: names and addresses trimmed, a blank server
    /// address removed, and the frame count kept in range. An error explains
    /// the first destination that cannot be used.
    pub fn checked(mut self) -> Result<Self, String> {
        self.frames_turning_bad.frames = self
            .frames_turning_bad
            .frames
            .clamp(MIN_BAD_FRAMES, MAX_BAD_FRAMES);
        self.tonights_plan.minutes_before_dusk = self
            .tonights_plan
            .minutes_before_dusk
            .min(MAX_MINUTES_BEFORE_DUSK);
        self.server_address = self
            .server_address
            .map(|address| address.trim().trim_end_matches('/').to_owned())
            .filter(|address| !address.is_empty());
        if let Some(address) = &self.server_address {
            web_address(address).map_err(|error| format!("Server address: {error}"))?;
        }
        let mut ids = BTreeSet::new();
        for destination in &mut self.destinations {
            destination.name = destination.name.trim().to_owned();
            destination.url = destination.url.trim().to_owned();
            destination.token = destination
                .token
                .take()
                .map(|token| token.trim().to_owned())
                .filter(|token| !token.is_empty() && destination.kind.takes_token());
            if destination.name.is_empty() {
                destination.name = destination.kind.label().to_owned();
            }
            if destination.id.trim().is_empty() || !ids.insert(destination.id.clone()) {
                return Err(format!(
                    "{}: each destination needs its own id",
                    destination.name
                ));
            }
            destination
                .check_url()
                .map_err(|error| format!("{}: {error}", destination.name))?;
        }
        Ok(self)
    }
}

impl DestinationKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ntfy => "ntfy",
            Self::Discord => "Discord",
            Self::Slack => "Slack",
            Self::Webhook => "Webhook",
            Self::Chatstronomy => "Chatstronomy",
        }
    }

    /// Whether an access token entered for this kind is sent. Discord and
    /// Slack webhook addresses are their own secret; Chatstronomy uses its
    /// pairing.
    fn takes_token(self) -> bool {
        matches!(self, Self::Ntfy | Self::Webhook)
    }
}

impl Destination {
    /// Whether the URL can take messages: an `http` or `https` address, and
    /// `https` for Discord and Slack, whose webhooks are only served so.
    pub fn check_url(&self) -> Result<url::Url, String> {
        let url = web_address(&self.url)?;
        if matches!(self.kind, DestinationKind::Discord | DestinationKind::Slack)
            && url.scheme() != "https"
        {
            return Err(format!(
                "a {} webhook address starts with https://",
                self.kind.label()
            ));
        }
        // A Hub on this computer, for trying one out, may use http://.
        if self.kind == DestinationKind::Chatstronomy
            && url.scheme() != "https"
            && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        {
            return Err("a Chatstronomy Hub address starts with https://".into());
        }
        Ok(url)
    }
}

fn web_address(text: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(text).map_err(|_| "enter a full address, such as https://…")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("enter an address that starts with http:// or https://".into());
    }
    Ok(url)
}

static CURRENT: RwLock<Option<AlertSettings>> = RwLock::new(None);

/// Use the registry's alerts settings. A block that cannot be used leaves
/// every alert off, with a warning.
pub fn configure(stored: Option<&AlertSettings>) {
    let usable = stored.and_then(|settings| {
        settings
            .clone()
            .checked()
            .inspect_err(|error| tracing::warn!("Alerts settings ignored ({error})"))
            .ok()
    });
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = usable;
}

/// The alerts settings in force.
pub fn current() -> AlertSettings {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_default()
}

// ----------------------------------------------------------------------
// The job
// ----------------------------------------------------------------------

/// The alerts checks of one database, on one runner thread.
pub(crate) struct Alerts;

type Job = CatalogJob<Alerts>;

/// Why a check runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// Frames arrived or their scores changed: check.
    Changes,
    /// The regular look: check when the catalog changed since the last.
    Look,
}

#[derive(Debug, Default)]
pub(crate) struct Queue {
    changes: Settling,
    look_at: Option<Instant>,
    /// The catalog as the last check saw it.
    seen: Option<CatalogMark>,
}

impl CatalogWork for Alerts {
    type Queue = Queue;
    type Status = ();
    type Item = Check;
    const RUNNER: &'static str = "alerts";
    /// A check reads the catalog and sends messages; it writes only its own
    /// memory, atomically.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(_: &AppState, _: &str, queue: &mut Queue, now: Instant) -> Step<Check> {
        next_check(queue, now)
    }

    fn run(state: &Arc<AppState>, database_id: &str, job: &Job, check: Check, stop: &Stop) {
        let settings = current();
        if !settings.catalog_alerts_on() {
            // Nothing to send: the runner exits, and turning an alert on
            // starts it again.
            job.queue().look_at = None;
            return;
        }
        let Some(ctx) = state.get_database(database_id) else {
            // The database was removed: stop looking at it.
            job.queue().look_at = None;
            return;
        };
        job.queue().look_at = Some(Instant::now() + LOOK_EVERY);
        if !state.wait_for_interactive_work_unless(
            Duration::from_secs(2),
            || stop.requested(),
            |_| {},
        ) {
            return;
        }
        let mark = catalog_mark(&ctx);
        // Stacks finish after the last frame arrives, so their check runs
        // at every look; the frame and goal checks only when the catalog
        // changed.
        let catalog_changed = !(check == Check::Look && mark.is_some() && job.queue().seen == mark);
        if !catalog_changed && !settings.stacks_refreshed.on {
            return;
        }
        let stack_work = stacks::StackWork::of(state, database_id);
        let memory_path = ctx.cache_dir_path.join(MEMORY_FILE);
        let before = Memory::load(&memory_path);
        let mut memory = before.clone();
        let now = unix_now();
        let looked = Looked {
            catalog_changed,
            stack_work: &stack_work,
        };
        let alerts = match check_catalog(&ctx, &settings, &mut memory, now, looked) {
            Ok(alerts) => alerts,
            Err(error) => {
                tracing::warn!(db = %database_id, %error, "Alerts check could not read the catalog");
                return;
            }
        };
        let mut undelivered = false;
        for alert in &alerts {
            let deliveries = deliver::send_all(&settings, alert);
            for delivery in deliveries.iter().filter(|delivery| !delivery.sent) {
                tracing::warn!(
                    db = %database_id,
                    destination = %delivery.destination,
                    error = %delivery.error.as_deref().unwrap_or("not sent"),
                    "Alert was not delivered"
                );
            }
            let sent = deliveries.iter().filter(|delivery| delivery.sent).count();
            if sent == 0 {
                // No destination took it: forget it was sent, so the next
                // look tries again.
                memory.forget(&alert.key, &before);
                undelivered = true;
            } else {
                tracing::info!(
                    db = %database_id,
                    title = %alert.title,
                    "Alert sent to {sent} of {} destinations",
                    deliveries.len()
                );
            }
        }
        job.queue().seen = if undelivered { None } else { mark };
        if let Err(error) = memory.save(&memory_path) {
            tracing::warn!(db = %database_id, %error, "Alerts memory was not saved");
        }
    }

    fn has_work(queue: &Queue) -> bool {
        queue.changes.is_pending() || queue.look_at.is_some()
    }

    fn runner_failed(queue: &mut Queue, _: &mut ()) {
        queue.look_at = None;
        queue.changes = Settling::default();
    }
}

fn next_check(queue: &mut Queue, now: Instant) -> Step<Check> {
    let changes_at = queue.changes.due_at(SETTLE, Some(SETTLE_LONGEST));
    let Some(due) = [changes_at, queue.look_at].into_iter().flatten().min() else {
        return Step::Exit;
    };
    if now < due {
        return Step::Sleep(due - now);
    }
    queue.look_at = None;
    if changes_at.is_some_and(|at| at <= now) {
        queue.changes = Settling::default();
        Step::Run(Check::Changes)
    } else {
        Step::Run(Check::Look)
    }
}

/// Frames arrived in a database, or its scores changed. Cheap: the check
/// runs once changes settle, and only while an alert is on.
pub fn note_change(state: &Arc<AppState>, database_id: &str) {
    if !current().catalog_alerts_on() {
        return;
    }
    state
        .jobs
        .catalogs
        .alerts
        .request(state, database_id, |queue| {
            queue.changes.touch(Instant::now())
        });
}

/// Start the regular look of every database while an alert is on. At
/// server start and after the settings are saved.
pub fn note_start(state: &Arc<AppState>) {
    for ctx in state.all_databases() {
        note_database(state, &ctx.id);
    }
}

/// Start the regular look of one database while an alert is on: one the
/// server serves from now on.
pub fn note_database(state: &Arc<AppState>, database_id: &str) {
    if !current().catalog_alerts_on() {
        return;
    }
    state
        .jobs
        .catalogs
        .alerts
        .request(state, database_id, |queue| {
            queue.look_at.get_or_insert_with(Instant::now);
        });
}

// ----------------------------------------------------------------------
// The checks
// ----------------------------------------------------------------------

/// What an alert's memory entry is, so an alert no destination took can be
/// forgotten.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AlertKey {
    /// A target and filter's bad frames: `target:filter`.
    BadFrames(String),
    /// A target's goal.
    Goal(i32),
    /// The targets a stacks-refreshed message announced.
    Stacks(Vec<i32>),
    /// A rig's plan for tonight. Its memory is the timer's own.
    TonightsPlan,
    Test,
}

/// One message to send.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alert {
    #[serde(skip)]
    pub(crate) key: AlertKey,
    /// The N.I.N.A. profile of the rig the alert is about: Chatstronomy
    /// posts in the channels of the telescope paired from it.
    #[serde(skip)]
    pub(crate) profile_id: Option<String>,
    /// A cached preview of the newest bad frame, for Chatstronomy.
    #[serde(skip)]
    pub(crate) preview: Option<PathBuf>,
    /// `frames_turning_bad`, `goal_reached`, `stacks_refreshed`,
    /// `tonights_plan` or `test`.
    pub event: &'static str,
    pub title: String,
    pub message: String,
    pub database: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// When PSF Guard noticed, in RFC 3339.
    pub at: String,
}

/// A cheap summary of the catalog: it changes when frames arrive, grades
/// change, or a plan's counts change.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CatalogMark {
    frames: (i64, i64, i64, i64),
    plans: (i64, i64, i64),
}

fn open_read_only(ctx: &DatabaseContext) -> rusqlite::Result<rusqlite::Connection> {
    crate::server::database_context::open_scheduler_connection_with_flags(
        &ctx.database_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

fn catalog_mark(ctx: &DatabaseContext) -> Option<CatalogMark> {
    let conn = open_read_only(ctx).ok()?;
    let frames = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(MAX(Id), 0), COALESCE(MAX(acquireddate), 0),
                    COALESCE(SUM(gradingStatus), 0)
             FROM acquiredimage",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .ok()?;
    let plans = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(desired), 0), COALESCE(SUM(accepted), 0)
             FROM exposureplan",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok()?;
    Some(CatalogMark { frames, plans })
}

/// What one database's job remembers between checks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Memory {
    /// When the goals were last checked, in Unix seconds. `None` until the
    /// first check, which records a baseline and sends nothing.
    #[serde(default)]
    goals_checked_at: Option<i64>,
    /// The targets that had reached their goal at that check.
    #[serde(default)]
    complete: BTreeSet<i32>,
    /// The last bad-frames alert of each target and filter.
    #[serde(default)]
    bad: BTreeMap<String, BadAlert>,
    /// The stacks of each target, as last announced and as last seen.
    #[serde(default)]
    stacks: stacks::StacksMemory,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct BadAlert {
    /// When the alert was sent, in Unix seconds.
    sent_at: i64,
    /// The capture time of the newest bad frame it reported.
    newest_capture: i64,
}

impl Memory {
    /// Put `key`'s entry back as it was `before` this check.
    fn forget(&mut self, key: &AlertKey, before: &Memory) {
        match key {
            AlertKey::BadFrames(key) => match before.bad.get(key) {
                Some(last) => {
                    self.bad.insert(key.clone(), last.clone());
                }
                None => {
                    self.bad.remove(key);
                }
            },
            AlertKey::Goal(target_id) => {
                self.complete.remove(target_id);
            }
            AlertKey::Stacks(targets) => self.stacks.forget(targets, &before.stacks),
            AlertKey::TonightsPlan | AlertKey::Test => {}
        }
    }

    fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = partial_path(path);
        std::fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&temporary, path)
    }
}

pub(crate) fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    path.with_file_name(name)
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

pub(crate) fn rfc3339(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// What a check knows beyond the catalog.
#[derive(Clone, Copy)]
struct Looked<'a> {
    /// Whether frames, grades or plans changed since the last check.
    catalog_changed: bool,
    /// The stack work queued or running for the database.
    stack_work: &'a stacks::StackWork,
}

/// Check one database and update `memory`. Returns the alerts to send.
fn check_catalog(
    ctx: &DatabaseContext,
    settings: &AlertSettings,
    memory: &mut Memory,
    now: i64,
    looked: Looked<'_>,
) -> anyhow::Result<Vec<Alert>> {
    let conn = open_read_only(ctx)?;
    let mut alerts = Vec::new();
    if !settings.frames_turning_bad.on {
        memory.bad.clear();
    } else if looked.catalog_changed {
        alerts.extend(check_frames(ctx, &conn, settings, memory, now)?);
    }
    if !settings.goal_reached.on {
        // Turning the alert on again starts a new baseline.
        memory.goals_checked_at = None;
        memory.complete.clear();
    } else if looked.catalog_changed {
        let targets = target_goals(&conn)?;
        alerts.extend(check_goals(ctx, settings, &targets, memory, now));
    }
    if settings.stacks_refreshed.on {
        alerts.extend(stacks::check(
            ctx,
            &conn,
            settings,
            &mut memory.stacks,
            now,
            looked.stack_work,
        )?);
    } else {
        memory.stacks = stacks::StacksMemory::default();
    }
    Ok(alerts)
}

fn check_frames(
    ctx: &DatabaseContext,
    conn: &rusqlite::Connection,
    settings: &AlertSettings,
    memory: &mut Memory,
    now: i64,
) -> anyhow::Result<Vec<Alert>> {
    let mut statement = conn.prepare(
        "SELECT DISTINCT projectId, targetId FROM acquiredimage WHERE acquireddate >= ?",
    )?;
    let recent: Vec<(i32, i32)> = statement
        .query_map([now - NIGHT], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    memory
        .bad
        .retain(|_, alert| now - alert.sent_at < 2 * REPEAT_AFTER);
    if recent.is_empty() {
        return Ok(Vec::new());
    }
    let mut targets_by_project: BTreeMap<i32, BTreeSet<i32>> = BTreeMap::new();
    for (project_id, target_id) in recent {
        targets_by_project
            .entry(project_id)
            .or_default()
            .insert(target_id);
    }
    let db = Database::new(conn);
    let mut alerts = Vec::new();
    for (project_id, targets) in targets_by_project {
        let images: Vec<_> = db
            .get_images_by_project_id(project_id)?
            .into_iter()
            .filter(|(image, _, _)| targets.contains(&image.target_id))
            .collect();
        if images.is_empty() {
            continue;
        }
        let scores = crate::server::stack_preview::score_with_defaults(ctx, conn, &images)
            .map_err(|error| anyhow::anyhow!("{error:?}"))?;
        let scores: HashMap<i32, ImageQualityResult> = scores
            .into_iter()
            .map(|result| (result.image_id, result))
            .collect();
        let mut frames: BTreeMap<(i32, String), Vec<Frame>> = BTreeMap::new();
        let mut names: HashMap<i32, (String, String)> = HashMap::new();
        for (image, project_name, target_name) in &images {
            let Some(captured) = image.acquired_date else {
                continue;
            };
            names.insert(image.target_id, (project_name.clone(), target_name.clone()));
            // A rejected frame counts as bad: Target Scheduler's grader
            // rejects frames as they are captured.
            let reason = if image.grading_status == 2 {
                Some(rejected_reason(image.reject_reason.as_deref()))
            } else {
                scores.get(&image.id).and_then(|result| {
                    bad_reason(result.regrade_reason.as_deref(), result.category.as_ref())
                })
            };
            frames
                .entry((image.target_id, image.filter_name.clone()))
                .or_default()
                .push(Frame {
                    captured,
                    reason,
                    image_id: image.id,
                });
        }
        for ((target_id, filter), mut frames) in frames {
            frames.sort_by_key(|frame| std::cmp::Reverse(frame.captured));
            let Some(streak) = bad_streak(&frames, settings.frames_turning_bad.frames as usize)
            else {
                continue;
            };
            if now - streak.newest > FRESH {
                continue;
            }
            let key = bad_frames_key(target_id, &filter);
            let repeat = memory.bad.get(&key).is_some_and(|last| {
                // A streak that began at or before the last alert's newest
                // frame had no passing frame since: it is the same streak.
                // It alerts again only after REPEAT_AFTER, and only for
                // frames newer than those already reported.
                let same_streak = streak.oldest <= last.newest_capture;
                same_streak
                    && (now - last.sent_at < REPEAT_AFTER || streak.newest <= last.newest_capture)
            });
            if repeat {
                continue;
            }
            memory.bad.insert(
                key.clone(),
                BadAlert {
                    sent_at: now,
                    newest_capture: streak.newest,
                },
            );
            let (project_name, target_name) = names.get(&target_id).cloned().unwrap_or_default();
            let mut alert = bad_frames_alert(
                ctx,
                settings,
                (project_id, &project_name),
                (target_id, &target_name),
                &filter,
                &streak,
                now,
            );
            let newest = images
                .iter()
                .map(|(image, _, _)| image)
                .find(|image| image.id == streak.newest_image_id);
            alert.profile_id = newest.and_then(|image| image.profile_id.clone());
            if settings.sends_to(DestinationKind::Chatstronomy) {
                alert.preview = newest.and_then(|image| chatstronomy::cached_preview(ctx, image));
            }
            alerts.push(alert);
        }
    }
    Ok(alerts)
}

struct Frame {
    captured: i64,
    /// Why the frame is bad; `None` when it passes.
    reason: Option<String>,
    image_id: i32,
}

/// A rejected frame's reason, as Target Scheduler or a person wrote it.
fn rejected_reason(reject_reason: Option<&str>) -> String {
    reject_reason
        .map(short_reason)
        .filter(|reason| !reason.is_empty())
        .unwrap_or_else(|| "Rejected".to_owned())
}

/// The newest frames of one filter that are all bad.
#[derive(Debug, PartialEq)]
struct Streak {
    count: usize,
    newest: i64,
    newest_image_id: i32,
    oldest: i64,
    /// The reason most of the frames share.
    reason: String,
}

/// The run of bad frames at the head of `newest_first`, when it holds at
/// least `needed` frames.
fn bad_streak(newest_first: &[Frame], needed: usize) -> Option<Streak> {
    let run: Vec<&Frame> = newest_first
        .iter()
        .take_while(|frame| frame.reason.is_some())
        .collect();
    if run.len() < needed.max(1) {
        return None;
    }
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for frame in &run {
        if let Some(reason) = frame.reason.as_deref() {
            *counts.entry(reason).or_default() += 1;
        }
    }
    let reason = counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(reason, _)| reason.to_owned())
        .unwrap_or_default();
    Some(Streak {
        count: run.len(),
        newest: run.first()?.captured,
        newest_image_id: run.first()?.image_id,
        oldest: run.last()?.captured,
        reason,
    })
}

/// Why a frame is bad, in a few words, or `None` when it passes. A frame is
/// bad when the Sequence page's Recommended or Clouded selection would pick
/// it: it has a reject reason, or clouds, an obstruction or no stars were
/// detected.
fn bad_reason(regrade_reason: Option<&str>, category: Option<&IssueCategory>) -> Option<String> {
    if let Some(reason) = regrade_reason {
        return Some(short_reason(reason));
    }
    match category? {
        IssueCategory::LikelyClouds => Some("Likely clouds".to_owned()),
        IssueCategory::PossibleObstruction => Some("Possible obstruction".to_owned()),
        IssueCategory::NoStarsDetected => Some("No stars detected".to_owned()),
        _ => None,
    }
}

/// The first reject reason, without its `[Auto]` mark and its numbers:
/// `[Auto] Max HFR - 3.4 px over limit 3` reads `Max HFR`.
fn short_reason(reason: &str) -> String {
    let first = reason.split("; ").next().unwrap_or(reason);
    let first = first.trim_start_matches("[Auto]").trim();
    let first = first.split(" - ").next().unwrap_or(first).trim();
    first.to_owned()
}

fn link(
    settings: &AlertSettings,
    ctx: &DatabaseContext,
    page: &str,
    query: &str,
) -> Option<String> {
    let address = settings.server_address.as_deref()?;
    let db = url::form_urlencoded::byte_serialize(ctx.id.as_bytes()).collect::<String>();
    Some(format!("{address}/#/{page}?db={db}&{query}"))
}

/// A target and filter's entry in the memory of bad-frames alerts.
fn bad_frames_key(target_id: i32, filter: &str) -> String {
    format!("{target_id}:{filter}")
}

fn bad_frames_alert(
    ctx: &DatabaseContext,
    settings: &AlertSettings,
    (project_id, project_name): (i32, &str),
    (target_id, target_name): (i32, &str),
    filter: &str,
    streak: &Streak,
    now: i64,
) -> Alert {
    // Reasons keep their own capitals: Target Scheduler writes "HFR".
    let reason = if streak.reason.is_empty() {
        String::new()
    } else {
        format!(" Main reason: {}.", streak.reason)
    };
    let minutes_ago = ((now - streak.newest) / 60).max(0);
    let when = if minutes_ago < 2 {
        "just now".to_owned()
    } else {
        format!("{minutes_ago} minutes ago")
    };
    Alert {
        key: AlertKey::BadFrames(bad_frames_key(target_id, filter)),
        profile_id: None,
        preview: None,
        event: "frames_turning_bad",
        title: format!("{target_name}: {filter} frames are failing"),
        message: format!(
            "The last {} {filter} frames of {target_name} ({project_name}) failed screening.{reason} \
             The newest was captured {when}.",
            streak.count
        ),
        database: ctx.name.clone(),
        target: Some(target_name.to_owned()),
        filter: Some(filter.to_owned()),
        link: link(
            settings,
            ctx,
            "sequence",
            &format!("project={project_id}&target={target_id}"),
        ),
        at: rfc3339(now),
    }
}

/// One target's plans.
#[derive(Debug, Clone, PartialEq)]
struct TargetGoal {
    target_id: i32,
    target_name: String,
    project_id: i32,
    project_name: String,
    /// The project's N.I.N.A. profile.
    profile_id: Option<String>,
    /// (filter, desired, accepted) of each plan that asks for frames.
    plans: Vec<(String, i32, i32)>,
}

impl TargetGoal {
    fn complete(&self) -> bool {
        !self.plans.is_empty()
            && self
                .plans
                .iter()
                .all(|(_, desired, accepted)| accepted >= desired)
    }
}

fn target_goals(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<TargetGoal>> {
    // Target Scheduler added `enabled` to plans later; a disabled plan asks
    // for nothing.
    let has_enabled: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('exposureplan') WHERE name = 'enabled'",
        [],
        |row| row.get(0),
    )?;
    let enabled = if has_enabled {
        "AND COALESCE(ep.enabled, 1) != 0"
    } else {
        ""
    };
    let mut statement = conn.prepare(&format!(
        "SELECT t.Id, t.name, p.Id, p.name, COALESCE(et.filtername, ''), ep.desired,
                COALESCE(ep.accepted, 0), p.profileId
         FROM exposureplan ep
         JOIN target t ON ep.targetid = t.Id
         JOIN project p ON t.projectId = p.Id
         LEFT JOIN exposuretemplate et ON ep.exposureTemplateId = et.Id
         WHERE COALESCE(ep.desired, 0) > 0 {enabled}
         ORDER BY t.Id, et.filtername"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i32>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i32>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i32>(5)?,
            row.get::<_, i32>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut targets: Vec<TargetGoal> = Vec::new();
    for row in rows {
        let (
            target_id,
            target_name,
            project_id,
            project_name,
            filter,
            desired,
            accepted,
            profile_id,
        ) = row?;
        match targets.last_mut() {
            Some(target) if target.target_id == target_id => {
                target.plans.push((filter, desired, accepted));
            }
            _ => targets.push(TargetGoal {
                target_id,
                target_name,
                project_id,
                project_name,
                profile_id,
                plans: vec![(filter, desired, accepted)],
            }),
        }
    }
    Ok(targets)
}

fn check_goals(
    ctx: &DatabaseContext,
    settings: &AlertSettings,
    targets: &[TargetGoal],
    memory: &mut Memory,
    now: i64,
) -> Vec<Alert> {
    let complete: BTreeSet<i32> = targets
        .iter()
        .filter(|target| target.complete())
        .map(|target| target.target_id)
        .collect();
    let baseline = memory
        .goals_checked_at
        .is_none_or(|checked| now - checked > GOAL_MEMORY_FOR);
    let alerts = if baseline {
        Vec::new()
    } else {
        targets
            .iter()
            .filter(|target| {
                complete.contains(&target.target_id) && !memory.complete.contains(&target.target_id)
            })
            .map(|target| goal_alert(ctx, settings, target, now))
            .collect()
    };
    memory.goals_checked_at = Some(now);
    memory.complete = complete;
    alerts
}

fn goal_alert(
    ctx: &DatabaseContext,
    settings: &AlertSettings,
    target: &TargetGoal,
    now: i64,
) -> Alert {
    let plans = target
        .plans
        .iter()
        .map(|(filter, desired, accepted)| {
            if filter.is_empty() {
                format!("{accepted}/{desired}")
            } else {
                format!("{filter} {accepted}/{desired}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    Alert {
        key: AlertKey::Goal(target.target_id),
        profile_id: target.profile_id.clone(),
        preview: None,
        event: "goal_reached",
        title: format!("{}: goal reached", target.target_name),
        message: format!(
            "{} ({}) has every accepted frame its plans ask for: {plans}.",
            target.target_name, target.project_name
        ),
        database: ctx.name.clone(),
        target: Some(target.target_name.clone()),
        filter: None,
        link: link(
            settings,
            ctx,
            "grid",
            &format!("project={}&target={}", target.project_id, target.target_id),
        ),
        at: rfc3339(now),
    }
}

#[cfg(test)]
mod tests;
