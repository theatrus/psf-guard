//! A line's dispatchers: one async task per lane, started when work first
//! joins the line. Each dispatcher runs the next entry on this server when
//! the lane is free, and settles entries that were stopped while queued.

use std::sync::Arc;

use super::{Dispatch, JobLine, Lane, LineHost, LineServer, Worker};
use crate::concurrency::Priority;

/// How an entry runs, decided when it starts: a person can adopt
/// automatic work while it is queued.
pub struct Turn {
    pub priority: Priority,
    /// Whether background work pauses while the entry runs, and shows the
    /// entry as the reason. Set for a person's work on this server's cores.
    pub pauses_background_work: bool,
}

/// How the dispatchers of a line on a server of type `H` run its entries.
/// A line implements it on a type of its own.
pub trait DispatchRules<H>: 'static {
    /// The line's name in the log: `stack`, `WBPP`.
    const NAME: &'static str;
    /// The lanes that get a dispatcher.
    const LANES: &'static [Lane];
    /// The line, read from the server.
    fn line(state: &H) -> &JobLine;
    /// How the entry with the given id runs.
    fn turn(state: &H, id: &str) -> Turn;
    /// Whether an automatic entry may start now. While this returns false,
    /// such as while a person's work runs elsewhere on the server, the
    /// dispatcher passes over automatic entries.
    fn automatic_may_start(state: &H) -> bool;
}

impl JobLine {
    /// Start the dispatcher of each lane in `rules` that has none running.
    pub fn ensure_dispatching<H: LineHost, R: DispatchRules<H>>(&self, state: &Arc<H>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!("No runtime to dispatch the {} line on", R::NAME);
            return;
        };
        let mut dispatchers = self
            .dispatchers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for &lane in R::LANES {
            if dispatchers
                .get(&lane)
                .is_some_and(|dispatcher| !dispatcher.is_finished())
            {
                continue;
            }
            dispatchers.insert(
                lane,
                runtime.spawn(dispatch::<H, R>(Arc::clone(state), lane)),
            );
        }
    }
}

/// A lane's dispatcher: runs each entry in order on this server, and settles
/// each entry that was stopped while queued.
async fn dispatch<H: LineHost, R: DispatchRules<H>>(state: Arc<H>, lane: Lane) {
    let server = LineServer::new(Arc::clone(&state));
    loop {
        let next = R::line(&state)
            .next_when(lane, || R::automatic_may_start(&state))
            .await;
        let (state, server) = (Arc::clone(&state), server.clone());
        match next {
            Dispatch::Run {
                id,
                stop,
                mut task,
                lease,
            } => {
                if let Some(work) = task.take_future(&server, &stop) {
                    // Awaited on the runtime, which drops it when the
                    // server stops, as it drops other async work.
                    tokio::spawn(async move {
                        work.await;
                        drop(lease);
                    });
                    continue;
                }
                let turn = R::turn(&state, &id);
                let person = turn
                    .pauses_background_work
                    .then(|| state.begin_named_interactive_job(task.what()));
                tokio::task::spawn_blocking(move || {
                    let worker = Worker::this_server(&server, &stop, turn.priority);
                    task.run(&server, &worker);
                    drop(person);
                    drop(lease);
                });
            }
            Dispatch::Stopped { task, .. } => {
                tokio::task::spawn_blocking(move || task.stopped(&server));
            }
        }
    }
}
