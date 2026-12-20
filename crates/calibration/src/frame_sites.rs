//! The frame-sites job: reads the site of each calibration frame imported
//! before the catalog kept one ([`psf_stacking::calibration::backfill_frame_sites`]),
//! so its nights split at local noon where it was shot. A tracked
//! background job, one per catalog, on the patterns of
//! [`crate::flat_measure`]:
//!
//! - **Queued** at start and after a change that may bring frames; requests
//!   merge and the pass starts once they pause for [`SETTLE`].
//! - **Retried** while the server runs: a pass that found the volume away
//!   (no file it tried could be read, as with an unmounted NAS) or ended on
//!   an error is tried again after [`RETRY_FIRST`], doubling up to
//!   [`RETRY_MAX`], at most [`RETRY_LIMIT`] times. A frame whose file alone
//!   is away is marked and read again a week later ([`spawn_away_watch`]
//!   queues the pass), or on import.
//! - **Handed on as it goes.** The rigs it placed are graded again and
//!   their flat measuring queued ([`crate::flat_measure::sites_found`]) at
//!   most every [`psf_stacking::calibration::night::SITE_FLUSH_EVERY`] and once
//!   when the pass ends, so flat measuring does not wait for the whole pass
//!   and one that ends early has handed on what it placed.
//! - **Pause** holds the job until Resume or the next start, and a pass
//!   paused midway runs again at Resume (see
//!   [`psf_guard_core::job_line::catalog`]).
//! - **Background.** Before each chunk it waits for interactive work a
//!   person started, and says what it waits for.
//! - **Tracked.** [`status`] feeds the header's job line.

use crate::host::CalibrationHost;
use axum::extract::State;
use axum::Json;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};
use psf_stacking::calibration::{backfill_frame_sites, SiteBackfill, SiteBackfillOutcome};
use psf_stacking::concurrency::Stop;
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long requests must pause before a pass starts.
pub const SETTLE: Duration = Duration::from_secs(2);

/// The wait before a pass that could not finish is tried again; it doubles
/// with each try, up to [`RETRY_MAX`].
pub const RETRY_FIRST: Duration = Duration::from_secs(60);

/// The longest wait between tries.
pub const RETRY_MAX: Duration = Duration::from_secs(30 * 60);

/// Tries before the job waits for the next change, or the next start.
pub const RETRY_LIMIT: u32 = 6;

/// How often a waiting pass looks again.
const POLL: Duration = Duration::from_millis(250);

/// The longest nap of the runner while it waits.
const NAP_MAX: Duration = Duration::from_secs(1);

/// How long a commit waits for the catalog's write lock before the pass
/// tries it again itself.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// Where a catalog's frame-sites job stands, for the job line.
#[derive(Debug, Clone, Default, Serialize, PartialEq, ts_rs::TS)]
pub struct FrameSitesStatus {
    /// `idle`; `queued` while requests settle or a retry waits; `running`;
    /// or `paused` while a person paused the job.
    #[ts(type = "'idle' | 'queued' | 'running' | 'paused'")]
    pub state: String,
    /// The pass's progress in words, such as `Reading frame sites · 812 of
    /// 1,867 frames`, as pages and the header show it.
    pub label: String,
    /// Whether a pass found frames to read and reads them: what the job
    /// line shows.
    pub active: bool,
    pub done: usize,
    pub total: usize,
    /// While a pass runs, frames came since it began: another pass reads
    /// them after this one.
    pub next_pass: bool,
    /// What a person started that the pass waits for, while it does.
    pub waiting_for: Option<String>,
    /// When the next retry is due, Unix seconds.
    pub retry_at: Option<i64>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// What the last finished pass did.
    pub last: Option<SiteBackfillOutcome>,
    pub last_error: Option<String>,
}

#[derive(Debug, Default)]
pub struct Queue {
    pending: bool,
    /// When the last request came.
    last: Option<Instant>,
    running: bool,
    /// When a pass that could not finish is tried again.
    due: Option<Instant>,
    attempts: u32,
}

fn backoff(attempt: u32) -> Duration {
    RETRY_FIRST
        .saturating_mul(1 << attempt.saturating_sub(1).min(16))
        .min(RETRY_MAX)
}

impl Queue {
    /// The hourly watch's request: frames marked away are due again. It
    /// leaves a retry in flight and its tries alone.
    fn nudge(&mut self, now: Instant) {
        if self.running || self.due.is_some() {
            return;
        }
        self.pending = true;
        self.last = Some(now);
    }

    /// A change or a start: tries start again.
    fn add(&mut self, now: Instant) {
        self.pending = true;
        self.last = Some(now);
        self.attempts = 0;
        self.due = None;
    }

    fn next_step(&mut self, now: Instant) -> Step<()> {
        if let Some(due) = self.due
            && due <= now
        {
            self.due = None;
            self.pending = true;
        }
        if !self.pending {
            return match self.due {
                Some(due) => Step::Sleep(due.saturating_duration_since(now).clamp(POLL, NAP_MAX)),
                None => Step::Exit,
            };
        }
        let quiet = self
            .last
            .map_or(SETTLE, |last| now.saturating_duration_since(last));
        if quiet < SETTLE {
            return Step::Sleep((SETTLE - quiet).clamp(POLL, NAP_MAX));
        }
        self.pending = false;
        self.last = None;
        Step::Run(())
    }

    /// Try again later; false once the tries are spent.
    fn retry(&mut self, now: Instant) -> bool {
        self.attempts += 1;
        if self.attempts > RETRY_LIMIT {
            self.due = None;
            return false;
        }
        self.due = Some(now + backoff(self.attempts));
        true
    }
}

/// Frame site reads, run on one thread per catalog.
pub struct FrameSites<H>(PhantomData<fn() -> H>);

type Job<H> = CatalogJob<FrameSites<H>>;

impl<H: CalibrationHost> CatalogWork for FrameSites<H> {
    type Host = H;
    type Key = psf_guard_core::catalog::CatalogKey;
    type Queue = Queue;
    type Status = FrameSitesStatus;
    type Item = ();
    const RUNNER: &'static str = "frame-sites";
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some("frame sites");

    fn next(
        _: &H,
        _: &psf_guard_core::catalog::CatalogKey,
        queue: &mut Queue,
        now: Instant,
    ) -> Step<()> {
        let step = queue.next_step(now);
        if step == Step::Run(()) {
            queue.running = true;
        }
        step
    }

    fn run(
        state: &Arc<H>,
        path: &psf_guard_core::catalog::CatalogKey,
        job: &Job<H>,
        (): (),
        stop: &Stop,
    ) {
        run_logged(
            state,
            &psf_guard_core::catalog::CatalogKey::from_registry(path),
            job,
            stop,
        );
    }

    fn has_work(queue: &Queue) -> bool {
        queue.pending || queue.due.is_some()
    }

    fn runner_failed(queue: &mut Queue, status: &mut FrameSitesStatus) {
        queue.running = false;
        status.active = false;
        status.waiting_for = None;
        status.last_error = Some("reading frame sites stopped unexpectedly".into());
    }
}

fn job<H: CalibrationHost>(state: &H, path: &psf_guard_core::catalog::CatalogKey) -> Arc<Job<H>> {
    state.calibration_jobs().frame_sites.job(path)
}

fn unix_at(at: Instant) -> i64 {
    let ahead = at.saturating_duration_since(Instant::now());
    chrono::Utc::now().timestamp() + ahead.as_secs() as i64
}

/// Where the frame-sites job stands for the catalog at `path`.
pub fn status<H: CalibrationHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
) -> FrameSitesStatus {
    let job = job(state, path);
    let mut status = job.status();
    let queue = job.queue();
    status.retry_at = queue.due.map(unix_at);
    status.next_pass = queue.running && queue.pending;
    status.state = if queue.running {
        "running"
    } else if queue.paused() {
        "paused"
    } else if queue.pending || queue.due.is_some() {
        "queued"
    } else {
        "idle"
    }
    .into();
    if !queue.running {
        status.active = false;
    }
    status.label = label(status.done, status.total);
    status
}

/// `Reading frame sites · 812 of 1,867 frames`.
pub fn label(done: usize, total: usize) -> String {
    use psf_guard_core::job_text::{grouped, plural};
    if total == 0 {
        return "Reading frame sites".to_string();
    }
    format!(
        "Reading frame sites · {} of {} {}",
        grouped(done.min(total)),
        grouped(total),
        plural(total, "frame", "frames")
    )
}

/// Read the sites of the catalog at `path`'s frames that have none yet.
pub fn queue<H: CalibrationHost>(state: &Arc<H>, path: &psf_guard_core::catalog::CatalogKey) {
    request(state, path, Queue::add);
}

/// [`queue`] for the hourly watch: nothing while a retry waits, whose tries
/// it leaves alone ([`Queue::nudge`]).
pub fn nudge<H: CalibrationHost>(state: &Arc<H>, path: &psf_guard_core::catalog::CatalogKey) {
    request(state, path, Queue::nudge);
}

fn request<H: CalibrationHost>(
    state: &Arc<H>,
    path: &psf_guard_core::catalog::CatalogKey,
    ask: fn(&mut Queue, Instant),
) {
    if state.shutdown().is_stopping() {
        return;
    }
    state
        .calibration_jobs()
        .frame_sites
        .request(state, path, |queue| ask(queue, Instant::now()));
}

fn run_logged<H: CalibrationHost>(
    state: &Arc<H>,
    path: &psf_guard_core::catalog::CatalogKey,
    job: &Job<H>,
    stop: &Stop,
) {
    job.update(|status| {
        *status = FrameSitesStatus {
            started_at: Some(chrono::Utc::now().timestamp()),
            last: status.last.take(),
            ..Default::default()
        };
    });
    let result = run(state, path, job, stop);
    // Only a pause stops a pass: it runs again at Resume.
    let paused = stop.requested();
    let unfinished = match &result {
        Ok(outcome) => outcome.volume_away || outcome.error.is_some(),
        Err(_) => true,
    };
    {
        let mut queue = job.queue();
        queue.running = false;
        if paused {
            queue.pending = true;
        } else if unfinished {
            queue.retry(Instant::now());
        } else {
            queue.attempts = 0;
        }
    }
    match &result {
        Ok(outcome) if outcome.pending > 0 => tracing::info!(
            "Read calibration frame sites in {path}: {} by longitude, {} by clock, {} with \
             neither, {} with files away{}{}",
            outcome.located,
            outcome.clocked,
            outcome.unplaced,
            outcome.unreadable,
            if outcome.volume_away {
                "; no file could be read, as if its volume were away, so it is tried again"
            } else {
                ""
            },
            outcome
                .error
                .as_ref()
                .map(|error| format!("; stopped early ({error}), tried again shortly"))
                .unwrap_or_default(),
        ),
        Ok(_) => {}
        Err(error) if paused => tracing::info!(
            "Reading calibration frame sites in {path} ended at a pause: {error:#}. It runs \
             again at Resume."
        ),
        Err(error) => tracing::info!(
            "Could not finish reading calibration frame sites in {path}: {error:#}. It is \
             tried again shortly."
        ),
    }
    job.update(|status| {
        status.active = false;
        status.waiting_for = None;
        status.finished_at = Some(chrono::Utc::now().timestamp());
        match result {
            Ok(outcome) => {
                status.last_error = outcome.error.clone().or_else(|| {
                    outcome
                        .volume_away
                        .then(|| "no frame file could be read; is its volume mounted?".into())
                });
                status.last = Some(outcome);
            }
            Err(error) => status.last_error = Some(format!("{error:#}")),
        }
    });
}

fn run<H: CalibrationHost>(
    state: &Arc<H>,
    path: &psf_guard_core::catalog::CatalogKey,
    job: &Job<H>,
    stop: &Stop,
) -> anyhow::Result<SiteBackfillOutcome> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        return Ok(Default::default());
    }
    run_on(state, path, job, stop, &conn)
}

fn run_on<H: CalibrationHost>(
    state: &Arc<H>,
    path: &psf_guard_core::catalog::CatalogKey,
    job: &Job<H>,
    stop: &Stop,
    conn: &Connection,
) -> anyhow::Result<SiteBackfillOutcome> {
    let keep_going = || !state.shutdown().is_stopping() && !stop.requested();
    let yield_now = || {
        state.wait_for_interactive_work(POLL, |waiting_for| {
            job.update(|status| status.waiting_for = waiting_for.map(str::to_string));
        });
    };
    let mut progress = |done: usize, total: usize| {
        job.update(|status| {
            status.done = done;
            status.total = total;
            status.active |= total > 0 && done < total;
        });
    };
    let mut placed = |rigs: &[String]| {
        crate::flat_measure::sites_found(state, path, rigs.to_vec());
    };
    backfill_frame_sites(
        conn,
        SiteBackfill {
            keep_going: &keep_going,
            yield_now: &yield_now,
            progress: &mut progress,
            placed: &mut placed,
        },
    )
}

/// How often the server looks for frames marked away that are due to be
/// read again.
pub const AWAY_WATCH: Duration = Duration::from_secs(60 * 60);

/// Every [`AWAY_WATCH`], queue a pass for each catalog with frames marked
/// away a week or more ago, so they are read again without waiting for an
/// import or a restart.
pub fn spawn_away_watch<H: CalibrationHost>(state: &Arc<H>) {
    psf_guard_core::schedule::every(
        state,
        "away-frame watch",
        psf_guard_core::schedule::Every::period(AWAY_WATCH),
        |state| async move {
            let paths: Vec<psf_guard_core::catalog::CatalogKey> = state
                .all_databases()
                .into_iter()
                .map(|ctx| ctx.catalog().key())
                .collect();
            let due: Vec<psf_guard_core::catalog::CatalogKey> =
                tokio::task::spawn_blocking(move || {
                    paths
                        .into_iter()
                        .filter(|path| {
                            Connection::open_with_flags(
                                path,
                                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                            )
                            .is_ok_and(|conn| {
                                psf_stacking::calibration::night::away_frames_due(&conn)
                            })
                        })
                        .collect()
                })
                .await
                .unwrap_or_default();
            for path in due {
                nudge(&state, &path);
            }
        },
    );
}

// ---------------------------------------------------------------------------
// Routes.

/// `GET /api/db/{db}/calibrations/frame-sites` — where the job stands.
pub async fn get_status<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
) -> Json<ApiResponse<FrameSitesStatus>> {
    Json(ApiResponse::success(status(&*state, &ctx.catalog().key())))
}

#[cfg(test)]
mod tests;
