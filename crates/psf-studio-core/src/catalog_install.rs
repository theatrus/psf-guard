//! Installing Seiza's hosted catalogs: the leaf both PSF Guard's server and
//! PSF Studio's Settings call.
//!
//! Seiza downloads each file into its verified, content-addressed cache
//! and checks it against the manifest; the files are then placed in the
//! folder the caller names, which is the folder the programs read.

use seiza_download::{CachePolicy, CatalogManager, CatalogSet};
use std::path::Path;

pub use seiza_download::{Dataset, DownloadEvent};

/// What an event says, for a line of progress: the words, and the bytes
/// downloaded with the file's size when the event has them. `None` for an
/// event that adds nothing to the line before it.
pub fn progress_of(event: &DownloadEvent) -> Option<(String, Option<(u64, u64)>)> {
    Some(match event {
        DownloadEvent::FetchingManifest { .. } => {
            ("Checking the Seiza catalog manifest…".to_string(), None)
        }
        DownloadEvent::CacheHit { name, .. } => {
            (format!("Found {name} in the download cache."), None)
        }
        DownloadEvent::DownloadStarted { name, bytes } => {
            (format!("Downloading {name}…"), Some((0, *bytes)))
        }
        DownloadEvent::DownloadProgress {
            name,
            downloaded,
            total,
            ..
        } => (format!("Downloading {name}…"), Some((*downloaded, *total))),
        DownloadEvent::Verifying { name } => (format!("Verifying {name}…"), None),
        DownloadEvent::Installing { name, .. } => (format!("Installing {name}…"), None),
        _ => return None,
    })
}

/// Downloads `datasets` from Seiza's hosted catalogs and places them in
/// `output`. `on_download` hears each event while the files are fetched and
/// verified, and `on_install` each event while they are placed. Returns
/// the version of the catalog bundle installed.
///
/// The manifest is read fresh, so the files are the ones Seiza publishes
/// now. A file the cache already holds, verified, is not downloaded again.
pub async fn install(
    datasets: &[Dataset],
    output: &Path,
    on_download: impl Fn(DownloadEvent) + Send + Sync + 'static,
    on_install: impl Fn(DownloadEvent) + Send + Sync + 'static,
) -> Result<String, String> {
    let selection = datasets
        .iter()
        .fold(CatalogSet::empty(), |set, dataset| set.with(*dataset));
    let manager = CatalogManager::builder()
        .policy(CachePolicy::ForceRefresh)
        .build()
        .map_err(|error| error.to_string())?;
    let bundle = manager
        .ensure_with(&selection, on_download)
        .await
        .map_err(|error| error.to_string())?;
    let version = bundle.version.clone();
    bundle
        .materialize_with(output, on_install)
        .await
        .map_err(|error| {
            format!(
                "failed to install catalogs in {}: {error}",
                output.display()
            )
        })?;
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_event_reads_as_a_line_of_progress() {
        let started = DownloadEvent::DownloadStarted {
            name: "stars.bin".into(),
            bytes: 1000,
        };
        assert_eq!(
            progress_of(&started),
            Some(("Downloading stars.bin…".to_string(), Some((0, 1000))))
        );
        let part = DownloadEvent::DownloadProgress {
            name: "stars.bin".into(),
            downloaded: 400,
            total: 1000,
            written: 400,
        };
        assert_eq!(
            progress_of(&part),
            Some(("Downloading stars.bin…".to_string(), Some((400, 1000))))
        );
        let verifying = DownloadEvent::Verifying {
            name: "stars.bin".into(),
        };
        assert_eq!(
            progress_of(&verifying),
            Some(("Verifying stars.bin…".to_string(), None))
        );
        // A file that finished adds nothing to the line before it.
        let complete = DownloadEvent::DownloadComplete {
            name: "stars.bin".into(),
            path: "/cache/stars.bin".into(),
        };
        assert_eq!(progress_of(&complete), None);
    }

    /// Installs Seiza's smallest catalog from its public downloads, through
    /// the runner PSF Studio uses. It reaches the network and writes
    /// Seiza's download cache under the home folder, so it runs only when
    /// asked for: `cargo test -p psf-studio-core --all-features -- --ignored`.
    #[test]
    #[ignore = "downloads about 5 MB from Seiza's public catalogs"]
    fn a_small_catalog_installs_from_seiza_s_public_downloads() {
        let folder = tempfile::tempdir().unwrap();
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let lines = heard.clone();
        let version = crate::run_download::until_stopped(
            install(
                &[Dataset::Transients],
                folder.path(),
                move |event| {
                    if let Some((line, _)) = progress_of(&event) {
                        lines.lock().unwrap().push(line);
                    }
                },
                |_| {},
            ),
            || false,
        )
        .unwrap()
        .expect("not stopped")
        .expect("installed");
        assert!(!version.is_empty());
        let installed = folder.path().join("transients.bin");
        let bytes = std::fs::metadata(&installed).unwrap().len();
        assert!(bytes > 1_000_000, "{bytes}");
        println!(
            "installed {} ({bytes} bytes) from Seiza's catalogs {version}: {:?}",
            installed.display(),
            heard.lock().unwrap()
        );
    }
}
