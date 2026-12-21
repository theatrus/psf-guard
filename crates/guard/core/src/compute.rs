//! What every CPU-heavy job shares: the worker policy, the worker budgets it
//! leases from, and the interactive jobs that background work yields to.
//! The server owns one [`Compute`], and a test host can own its own.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use psf_stacking::concurrency::{Priority, WorkerBudgets, WorkerLease, WorkerPolicy};

use crate::host::INTERACTIVE_WORK;

/// How long background work waits before it says it is waiting. A preview
/// takes a moment; a job that stepped aside for it is not worth listing as
/// waiting and then as running again.
pub const WAIT_NOTE_AFTER: Duration = Duration::from_secs(1);

/// The worker policy and budgets, and the interactive jobs running now.
#[derive(Default)]
pub struct Compute {
    /// Tuning policy for the parallel scans and background pre-generation
    /// (see `concurrency::WorkerPolicy`): the configured policy with any
    /// shares chosen in Settings over it.
    policy: RwLock<WorkerPolicy>,
    /// The policy the server config file gave, before any shares chosen in
    /// Settings; what "use the default" goes back to.
    configured_policy: RwLock<WorkerPolicy>,
    /// Interactive (user-triggered) CPU-heavy jobs running now, each with a
    /// name a person reads. An `Arc` so an [`InteractiveJobGuard`] can
    /// remove its job on drop from a `spawn_blocking` task.
    interactive_jobs: Arc<InteractiveJobs>,
    /// The interactive and background worker budgets every CPU-heavy job
    /// leases its workers from.
    budgets: Arc<WorkerBudgets>,
}

/// The interactive jobs running now, oldest first, by the order they began.
#[derive(Default)]
struct InteractiveJobs {
    next: AtomicU64,
    running: Mutex<BTreeMap<u64, String>>,
    /// When the last interactive job ended, so background work can wait for
    /// a quiet moment rather than slip in between a person's jobs.
    last_ended: Mutex<Option<Instant>>,
}

/// Marks an interactive CPU-heavy job as running. Registers the job on
/// creation and removes it on drop, so background work yields for exactly
/// the job's lifetime even if it panics.
pub struct InteractiveJobGuard {
    jobs: Arc<InteractiveJobs>,
    id: u64,
}

impl Drop for InteractiveJobGuard {
    fn drop(&mut self) {
        self.jobs
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.id);
        *self
            .jobs
            .last_ended
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
    }
}

impl Compute {
    /// Set the configured worker policy. It is also the base that shares
    /// chosen in Settings apply over.
    pub fn set_worker_policy(&self, policy: WorkerPolicy) {
        *self.configured_policy.write().unwrap() = policy;
        *self.policy.write().unwrap() = policy;
    }

    /// The configured policy, before Settings.
    pub fn configured_worker_policy(&self) -> WorkerPolicy {
        *self.configured_policy.read().unwrap()
    }

    /// Put the shares chosen in Settings over the configured policy, for
    /// every pool sized from now on.
    pub fn apply_worker_settings(&self, settings: Option<&crate::db_registry::WorkerSettings>) {
        let base = self.configured_worker_policy();
        *self.policy.write().unwrap() = settings.map_or(base, |settings| settings.apply(base));
    }

    /// The worker tuning policy in effect.
    pub fn worker_policy(&self) -> WorkerPolicy {
        *self.policy.read().unwrap()
    }

    /// Lease up to `wanted` workers from the shared budget for `priority`.
    /// Hold the lease for as long as the job runs that many workers.
    pub fn lease_workers(&self, priority: Priority, wanted: usize) -> WorkerLease {
        self.budgets.lease(&self.worker_policy(), priority, wanted)
    }

    /// Workers leased at `priority` now.
    pub fn leased_workers(&self, priority: Priority) -> usize {
        self.budgets.in_use(priority)
    }

    /// Mark the start of an interactive CPU-heavy job, named for the
    /// background work that waits on it: `a stack build` reads as "Waiting
    /// for a stack build". Hold the returned guard for the job's lifetime.
    pub fn begin_named_interactive_job(&self, name: impl Into<String>) -> InteractiveJobGuard {
        let jobs = &self.interactive_jobs;
        let id = jobs.next.fetch_add(1, Ordering::SeqCst);
        jobs.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id, name.into());
        InteractiveJobGuard {
            jobs: Arc::clone(jobs),
            id,
        }
    }

    /// [`Self::begin_named_interactive_job`] under [`INTERACTIVE_WORK`].
    pub fn begin_interactive_job(&self) -> InteractiveJobGuard {
        self.begin_named_interactive_job(INTERACTIVE_WORK)
    }

    /// Whether any interactive CPU-heavy job is running now.
    pub fn interactive_job_active(&self) -> bool {
        !self
            .interactive_jobs
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
    }

    /// The name of the oldest interactive job running, which background
    /// work reports it waits for; `None` when none runs.
    pub fn interactive_job_name(&self) -> Option<String> {
        self.interactive_jobs
            .running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .next()
            .cloned()
    }

    /// How long no interactive work has run: `None` while some runs, and
    /// `Duration::MAX` when none has run since this `Compute` was made.
    pub fn interactive_quiet_for(&self) -> Option<Duration> {
        if self.interactive_job_active() {
            return None;
        }
        let ended = *self
            .interactive_jobs
            .last_ended
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(ended.map_or(Duration::MAX, |ended| ended.elapsed()))
    }

    /// Pretend the last interactive job ended `ago`, for a test of what
    /// waits for a quiet moment.
    #[doc(hidden)]
    pub fn pretend_interactive_ended_ago(&self, ago: Duration) {
        *self.interactive_jobs.last_ended.lock().unwrap() = Some(Instant::now() - ago);
    }

    /// Block a background thread while interactive work runs, checking
    /// every `nap`, until `stop` says to end early. `note` hears what it
    /// waits for once the wait has lasted [`WAIT_NOTE_AFTER`] or the job it
    /// waits for changes, and `None` when it may go on, so a job's status
    /// can list it as waiting rather than running, but not for every
    /// passing preview.
    pub fn wait_for_interactive_work_unless(
        &self,
        nap: Duration,
        stop: impl Fn() -> bool,
        mut note: impl FnMut(Option<&str>),
    ) {
        let began = Instant::now();
        let mut noted: Option<String> = None;
        while let Some(name) = self.interactive_job_name() {
            if stop() {
                break;
            }
            if began.elapsed() >= WAIT_NOTE_AFTER && noted.as_deref() != Some(name.as_str()) {
                note(Some(&name));
                noted = Some(name);
            }
            std::thread::sleep(nap);
        }
        if noted.is_some() {
            note(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_job_gauge_tracks_guard_lifetime() {
        let compute = Compute::default();
        // No interactive work initially — background may run.
        assert!(!compute.interactive_job_active());
        {
            let _guard = compute.begin_interactive_job();
            // A live guard means background work should yield.
            assert!(compute.interactive_job_active());
        }
        // Guard dropped -> gauge clears -> background may resume.
        assert!(!compute.interactive_job_active());
    }

    #[test]
    fn interactive_job_gauge_nests() {
        // Concurrent scans (e.g. across databases) must both have to finish
        // before background work resumes; the gauge is a count, not a flag.
        let compute = Compute::default();
        let g1 = compute.begin_interactive_job();
        let g2 = compute.begin_interactive_job();
        assert!(compute.interactive_job_active());
        drop(g1);
        assert!(
            compute.interactive_job_active(),
            "still active while one job remains"
        );
        drop(g2);
        assert!(!compute.interactive_job_active());
    }

    #[test]
    fn interactive_jobs_are_named_oldest_first() {
        let compute = Compute::default();
        assert_eq!(compute.interactive_job_name(), None);
        let build = compute.begin_named_interactive_job("a stack build");
        let preview = compute.begin_named_interactive_job("a preview");
        assert_eq!(
            compute.interactive_job_name().as_deref(),
            Some("a stack build")
        );
        drop(build);
        assert_eq!(compute.interactive_job_name().as_deref(), Some("a preview"));
        drop(preview);
        assert_eq!(compute.interactive_job_name(), None);
        let unnamed = compute.begin_interactive_job();
        assert_eq!(
            compute.interactive_job_name().as_deref(),
            Some(INTERACTIVE_WORK)
        );
        drop(unnamed);
    }

    #[test]
    fn background_work_hears_what_it_waits_for_and_when_it_may_go_on() {
        let compute = Arc::new(Compute::default());
        let person = compute.begin_named_interactive_job("a stack build");
        let heard = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
        let waiter = {
            let compute = Arc::clone(&compute);
            let heard = Arc::clone(&heard);
            std::thread::spawn(move || {
                compute.wait_for_interactive_work_unless(
                    Duration::from_millis(5),
                    || false,
                    |name| heard.lock().unwrap().push(name.map(str::to_string)),
                )
            })
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while heard.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the wait never began");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !waiter.is_finished(),
            "it waits while the person's job runs"
        );
        drop(person);
        waiter.join().unwrap();
        assert_eq!(
            *heard.lock().unwrap(),
            vec![Some("a stack build".to_string()), None]
        );
        // With nothing running, it neither waits nor says anything.
        compute.wait_for_interactive_work_unless(
            Duration::from_millis(5),
            || false,
            |_| panic!("nothing to wait for"),
        );
    }

    #[test]
    fn a_moment_of_interactive_work_is_waited_out_without_a_word() {
        let compute = Arc::new(Compute::default());
        assert_eq!(compute.interactive_quiet_for(), Some(Duration::MAX));
        let preview = compute.begin_named_interactive_job("a preview");
        assert_eq!(compute.interactive_quiet_for(), None);
        let waiter = {
            let compute = Arc::clone(&compute);
            std::thread::spawn(move || {
                compute.wait_for_interactive_work_unless(
                    Duration::from_millis(5),
                    || false,
                    |name| panic!("a passing preview was reported: {name:?}"),
                )
            })
        };
        std::thread::sleep(WAIT_NOTE_AFTER / 4);
        drop(preview);
        waiter.join().unwrap();
        assert!(compute.interactive_quiet_for().unwrap() < Duration::from_secs(5));
    }

    #[test]
    fn interactive_guard_decrements_even_on_panic() {
        // The whole point of the guard: a panicking scan must not leave the
        // gauge stuck > 0 and permanently starve background pre-generation.
        let compute = Arc::new(Compute::default());
        let held = Arc::clone(&compute);
        let handle = std::thread::spawn(move || {
            let _guard = held.begin_interactive_job();
            assert!(held.interactive_job_active());
            panic!("scan blew up");
        });
        assert!(handle.join().is_err(), "thread should have panicked");
        assert!(
            !compute.interactive_job_active(),
            "guard must decrement while unwinding"
        );
    }
}
