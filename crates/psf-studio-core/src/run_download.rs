//! Runs a download on the calling thread, for a program with no async
//! runtime of its own: PSF Studio, which starts each install on a thread.
//!
//! The downloads in [`crate::catalog_install`] and
//! [`crate::noise_model::install`] are futures. PSF Guard's server awaits
//! them on its own runtime. PSF Studio calls [`until_stopped`], which
//! starts a runtime for the one download and drops the download when a
//! person stops it. A dropped catalog download removes its partial files
//! from Seiza's cache (`PartialFiles` in [`crate::catalog_install`]).

use std::future::Future;
use std::time::Duration;

/// How often `stopped` is asked while a download runs.
const ASK_EVERY: Duration = Duration::from_millis(200);

/// Runs `download` to its end and returns what it returned, or `None`
/// when `stopped` answered true first. The error is a runtime that could
/// not start.
pub fn until_stopped<T>(
    download: impl Future<Output = T>,
    stopped: impl Fn() -> bool,
) -> Result<Option<T>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("The download could not start: {error}"))?;
    Ok(runtime.block_on(async {
        tokio::pin!(download);
        let mut ask = tokio::time::interval(ASK_EVERY);
        loop {
            tokio::select! {
                done = &mut download => return Some(done),
                _ = ask.tick() => {
                    if stopped() {
                        return None;
                    }
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_download_runs_to_its_end() {
        let done = until_stopped(
            async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                7
            },
            || false,
        );
        assert_eq!(done, Ok(Some(7)));
    }

    #[test]
    fn a_stopped_download_is_dropped() {
        struct Dropped(Arc<AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let dropped = Arc::new(AtomicBool::new(false));
        let held = Dropped(dropped.clone());
        let done = until_stopped(
            async move {
                let _held = held;
                tokio::time::sleep(Duration::from_secs(3600)).await;
            },
            || true,
        );
        assert_eq!(done, Ok(None));
        assert!(dropped.load(Ordering::SeqCst));
    }
}
