//! Work on a timer. Each run is a task of its own: a run that panics is
//! logged, and the next runs on time. The timer wakes as soon as its
//! shutdown signal stops, and holds the shared state weakly, so a state that
//! was replaced is not kept alive by its timers.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// When a timed task runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Every {
    /// The wait before the first run.
    pub first: Duration,
    /// The wait between the end of one run and the start of the next.
    pub then: Duration,
}

impl Every {
    /// Every `period`, the first run one period after the start.
    pub const fn period(period: Duration) -> Self {
        Self {
            first: period,
            then: period,
        }
    }

    /// The first run after `first`, then every `then`.
    pub const fn after(first: Duration, then: Duration) -> Self {
        Self { first, then }
    }
}

/// Run `run` on the `when` timer until the server stops or its state is
/// dropped. `name` identifies the timer in the log, as "automatic import".
pub fn every<H: crate::host::ServerRuntime, F, Fut>(
    state: &Arc<H>,
    name: &'static str,
    when: Every,
    run: F,
) -> tokio::task::JoinHandle<()>
where
    F: FnMut(Arc<H>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    every_until(state, state.shutdown(), name, when, run)
}

/// Run `run` on the `when` timer until `shutdown` stops or `state` is
/// dropped. Any shared state works, such as the server's or the planner's
/// host. `name` identifies the timer in the log, as "automatic import".
pub fn every_until<S, F, Fut>(
    state: &Arc<S>,
    shutdown: &Arc<crate::shutdown::Shutdown>,
    name: &'static str,
    when: Every,
    mut run: F,
) -> tokio::task::JoinHandle<()>
where
    S: Send + Sync + 'static,
    F: FnMut(Arc<S>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let shutdown = Arc::clone(shutdown);
    let state = Arc::downgrade(state);
    tokio::spawn(async move {
        let mut wait = when.first;
        loop {
            if !shutdown.sleep(wait).await {
                return;
            }
            wait = when.then;
            let Some(live) = state.upgrade() else {
                return;
            };
            if let Err(error) = tokio::spawn(run(live)).await
                && error.is_panic()
            {
                tracing::error!(
                    "The {name} timer's run panicked; it runs again in {:?}",
                    when.then
                );
            }
        }
    })
}
