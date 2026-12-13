//! Installing Seiza's hosted catalogs: the leaf both PSF Guard's server and
//! PSF Studio's Settings call.
//!
//! Seiza downloads each file into its verified, content-addressed cache
//! and checks it against the manifest; the files are then placed in the
//! folder the caller names, which is the folder the programs read.

use seiza_download::{CachePolicy, CatalogManager, CatalogSet};
use std::path::Path;

pub use seiza_download::{Dataset, DownloadEvent, Dr4RegionalFile, Dr4RegionalKind};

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
    install_from(
        HostedSet::Standard,
        datasets,
        output,
        on_download,
        on_install,
    )
    .await
}

/// Which of the catalog sets Seiza hosts a download reads. Seiza hosts a
/// file of one name, such as `star-distances.bin`, in more than one set,
/// each to its own depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedSet {
    /// The set Seiza chooses for each catalog: Gaia DR4 to magnitude 13,
    /// and the Gaia DR3 set for the catalogs only that set holds.
    Standard,
    /// Gaia DR4 to magnitude 17: the larger files.
    GaiaDr4Deep,
}

/// Installs `datasets` as [`install`] does, from the hosted set `from`.
pub async fn install_from(
    from: HostedSet,
    datasets: &[Dataset],
    output: &Path,
    on_download: impl Fn(DownloadEvent) + Send + Sync + 'static,
    on_install: impl Fn(DownloadEvent) + Send + Sync + 'static,
) -> Result<String, String> {
    let selection = datasets
        .iter()
        .fold(CatalogSet::empty(), |set, dataset| set.with(*dataset));
    let manager = CatalogManager::builder().policy(CachePolicy::ForceRefresh);
    let manager = match from {
        HostedSet::Standard => manager,
        HostedSet::GaiaDr4Deep => manager.base_url(seiza_download::DR4_G17_BUNDLE_BASE_URL),
    };
    let manager = manager.build().map_err(|error| error.to_string())?;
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

/// Downloads the files `names` from Seiza's hosted catalogs and places
/// them in `output`, as [`install`] does for whole catalogs. A regional
/// Gaia DR4 file is read from the inventory that publishes it.
pub async fn install_named(
    names: &[String],
    output: &Path,
    on_download: impl Fn(DownloadEvent) + Send + Sync + 'static,
    on_install: impl Fn(DownloadEvent) + Send + Sync + 'static,
) -> Result<String, String> {
    // Seiza reads no names as every catalog it publishes.
    if names.is_empty() {
        return Err("no catalog file was named".into());
    }
    let selection = CatalogSet::from_names(names).map_err(|error| error.to_string())?;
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

/// What can be done to calibrate a picture against Gaia DR4 sky cells.
///
/// Seiza publishes Gaia DR4 to G 20 as one catalog for each of the 768
/// cells it divides the sky into, with a pack of XP spectra for some. A
/// cell's catalog serves a picture that lies inside the cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dr4Offer {
    /// The picture crosses the edges of these cells, so no cell's catalog
    /// serves it.
    CrossesCells(Vec<u16>),
    /// Seiza has not published the picture's cell.
    NotPublished(u16),
    /// Everything Seiza publishes for the picture's cell is installed.
    Installed(u16),
    /// These files of the picture's cell are not installed: its catalog,
    /// its XP pack, or both.
    Download {
        cell: u16,
        files: Vec<Dr4RegionalFile>,
    },
}

impl Dr4Offer {
    /// How many bytes [`Self::Download`] downloads; none for the others.
    pub fn bytes(&self) -> u64 {
        match self {
            Self::Download { files, .. } => files.iter().map(|file| file.bytes).sum(),
            _ => 0,
        }
    }

    /// The names of the files [`Self::Download`] downloads.
    pub fn names(&self) -> Vec<String> {
        match self {
            Self::Download { files, .. } => files.iter().map(|file| file.name.clone()).collect(),
            _ => Vec::new(),
        }
    }

    /// What `published` and `folder` allow for a picture that touches the
    /// sky cells `cells`. `published` is what Seiza publishes for those
    /// cells. A file is installed when `folder` holds it at the published
    /// size.
    pub fn of(cells: &[u16], published: &[Dr4RegionalFile], folder: &Path) -> Self {
        let &[cell] = cells else {
            return Self::CrossesCells(cells.to_vec());
        };
        let of_cell = || published.iter().filter(|file| file.pixel == cell);
        if !of_cell().any(|file| file.kind == Dr4RegionalKind::Science) {
            return Self::NotPublished(cell);
        }
        let files: Vec<Dr4RegionalFile> = of_cell()
            .filter(|file| {
                std::fs::metadata(folder.join(&file.name))
                    .map_or(true, |found| found.len() != file.bytes)
            })
            .cloned()
            .collect();
        if files.is_empty() {
            Self::Installed(cell)
        } else {
            Self::Download { cell, files }
        }
    }
}

/// What Seiza publishes of Gaia DR4 for the sky cells `cells`, read fresh
/// from its inventory.
pub async fn dr4_published(cells: &[u16]) -> Result<Vec<Dr4RegionalFile>, String> {
    CatalogManager::builder()
        .policy(CachePolicy::ForceRefresh)
        .build()
        .map_err(|error| error.to_string())?
        .dr4_regional_files(cells)
        .await
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn published(pixel: u16, kind: Dr4RegionalKind, bytes: u64) -> Dr4RegionalFile {
        let middle = match kind {
            Dr4RegionalKind::Science => "g20-science",
            Dr4RegionalKind::Xp => "xp",
        };
        Dr4RegionalFile {
            pixel,
            kind,
            name: format!("gaia-dr4-{middle}-pixel-{pixel:08}.bin"),
            bytes,
            max_g: Some(20),
        }
    }

    #[test]
    fn a_picture_is_offered_what_its_sky_cell_lacks() {
        let folder = tempfile::tempdir().unwrap();
        let science = published(211, Dr4RegionalKind::Science, 5);
        let pack = published(211, Dr4RegionalKind::Xp, 3);
        let other = published(162, Dr4RegionalKind::Science, 9);
        let all = [science.clone(), pack.clone(), other];
        let offer = |cells: &[u16]| Dr4Offer::of(cells, &all, folder.path());

        // Nothing is installed: both files of the picture's cell.
        let first = offer(&[211]);
        assert_eq!(
            first,
            Dr4Offer::Download {
                cell: 211,
                files: vec![science.clone(), pack.clone()]
            }
        );
        assert_eq!(first.bytes(), 8);
        assert_eq!(first.names(), [science.name.clone(), pack.name.clone()]);

        // With the catalog installed, the pack alone. A file of another
        // size is not the published one.
        std::fs::write(folder.path().join(&science.name), b"12345").unwrap();
        std::fs::write(folder.path().join(&pack.name), b"1").unwrap();
        assert_eq!(
            offer(&[211]),
            Dr4Offer::Download {
                cell: 211,
                files: vec![pack.clone()]
            }
        );
        std::fs::write(folder.path().join(&pack.name), b"123").unwrap();
        assert_eq!(offer(&[211]), Dr4Offer::Installed(211));

        // A cell with a pack and no catalog is not published, and a picture
        // across two cells is served by neither.
        let pack_alone = [published(7, Dr4RegionalKind::Xp, 3)];
        assert_eq!(
            Dr4Offer::of(&[7], &pack_alone, folder.path()),
            Dr4Offer::NotPublished(7)
        );
        assert_eq!(offer(&[300]), Dr4Offer::NotPublished(300));
        assert_eq!(offer(&[162, 211]), Dr4Offer::CrossesCells(vec![162, 211]));
        assert_eq!(offer(&[211]).names().len(), 0);
    }

    #[test]
    fn no_names_install_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let done = crate::run_download::until_stopped(
            install_named(&[], folder.path(), |_| {}, |_| {}),
            || false,
        )
        .unwrap()
        .expect("not stopped");
        assert_eq!(done, Err("no catalog file was named".to_string()));
    }

    /// Reads what Seiza publishes of Gaia DR4 for a small sky cell and
    /// installs it, through the runner PSF Studio uses. It reaches the
    /// network and writes Seiza's download cache under the home folder, so
    /// it runs only when asked for:
    /// `cargo test -p psf-studio-core --all-features -- --ignored`.
    #[test]
    #[ignore = "downloads about 14 MB from Seiza's public catalogs"]
    fn a_sky_cell_installs_from_seiza_s_public_downloads() {
        let folder = tempfile::tempdir().unwrap();
        let cell = 168;
        let listed = crate::run_download::until_stopped(dr4_published(&[cell]), || false)
            .unwrap()
            .expect("not stopped")
            .expect("listed");
        let offer = Dr4Offer::of(&[cell], &listed, folder.path());
        let Dr4Offer::Download { files, .. } = &offer else {
            panic!("{offer:?}");
        };
        assert!(files
            .iter()
            .any(|file| file.kind == Dr4RegionalKind::Science));
        let version = crate::run_download::until_stopped(
            install_named(&offer.names(), folder.path(), |_| {}, |_| {}),
            || false,
        )
        .unwrap()
        .expect("not stopped")
        .expect("installed");
        assert_eq!(
            Dr4Offer::of(&[cell], &listed, folder.path()),
            Dr4Offer::Installed(cell)
        );
        println!(
            "installed {:?} ({} bytes) from Seiza's catalogs {version}",
            offer.names(),
            offer.bytes()
        );
    }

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
