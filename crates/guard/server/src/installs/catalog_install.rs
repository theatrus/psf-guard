//! Background installation of hosted Seiza catalog packages.
//!
//! Downloads are explicit and management-gated by the HTTP handler. The
//! installer uses Seiza's verified, content-addressed cache and materializes
//! the chosen package into the directory PSF Guard already searches.

use psf_studio_core::catalog_install::{Dr4Deepest, Dr4Set, HostedSet};
use seiza_download::{Dataset, DownloadEvent};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use psf_guard_core::compute::InteractiveJobGuard;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum CatalogInstallPreset {
    SolverLite,
    SolverGaia,
    BlindDeep,
    BlindDeepGaia20,
    /// Gaia DR3 colors for color calibration; an addition to a solver
    /// package, not a solver package itself.
    GaiaPhotometry,
    /// Gaia DR3 XP spectra, which a calibration through filter and sensor
    /// curves predicts stars from; an addition, like Gaia colors.
    GaiaSpectra,
    /// The Gaia DR4 sky cell a picture lies in: its catalog to G 20 and
    /// its XP pack, where Seiza publishes them. The request gives the
    /// cells the picture touches.
    GaiaDr4,
    /// The smaller set of Gaia DR4 catalogs, stars to G 13: the star
    /// catalog with its proper motions and blind index, Gaia colors and
    /// the star distances, with the objects a solver package installs.
    GaiaDr4Smaller,
    /// The bigger set of Gaia DR4 catalogs, stars to G 17.
    GaiaDr4Bigger,
    /// The Gaia DR4 star catalog to G 20 for the whole sky, with its
    /// blind index; an addition to a set.
    GaiaDr4Deepest,
}

/// What every solver package installs beside its stars: the objects and
/// the star identifiers an overlay reads.
const BESIDE_THE_STARS: [Dataset; 4] = [
    Dataset::Objects,
    Dataset::MinorBodies,
    Dataset::Transients,
    Dataset::StarsLiteTycho2Identifiers,
];

/// One part of an installation: files of one of Seiza's hosted sets,
/// placed in one folder. A part that finished stays installed when a
/// later part fails or the installation is stopped.
struct Part {
    from: HostedSet,
    files: Files,
    folder: PathBuf,
}

impl CatalogInstallPreset {
    /// The Gaia DR4 set the package installs, when it installs one.
    fn gaia_dr4_set(self) -> Option<Dr4Set> {
        match self {
            Self::GaiaDr4Smaller => Some(Dr4Set::Smaller),
            Self::GaiaDr4Bigger => Some(Dr4Set::Bigger),
            _ => None,
        }
    }

    /// The parts the package is installed in, given the catalog folder
    /// `output_dir`. Seiza reads a Gaia DR4 set, and the star catalog to
    /// G 20, from a folder of its own inside the catalog folder, ahead of
    /// the catalog folder. With `one_folder`, Seiza reads the catalog
    /// folder alone, and every file goes there.
    fn parts(self, output_dir: &Path, one_folder: bool) -> Vec<Part> {
        let part = |from, files: &[Dataset], folder: PathBuf| Part {
            from,
            files: Files::Datasets(files.to_vec()),
            folder,
        };
        if let Some(set) = self.gaia_dr4_set() {
            let folder = set.folder(output_dir, one_folder);
            let mut parts = vec![part(
                HostedSet::Standard,
                &BESIDE_THE_STARS,
                output_dir.to_path_buf(),
            )];
            parts.extend(
                set.groups()
                    .iter()
                    .map(|group| part(set.hosted(), group, folder.clone())),
            );
            return parts;
        }
        if self == Self::GaiaDr4Deepest {
            return vec![part(
                HostedSet::GaiaDr4Deep,
                &Dr4Deepest::FILES,
                Dr4Deepest::folder(output_dir, one_folder),
            )];
        }
        vec![part(
            HostedSet::Standard,
            self.datasets(),
            output_dir.to_path_buf(),
        )]
    }

    /// The files of a package that goes in the catalog folder whole. A
    /// Gaia DR4 package has its files in [`Self::parts`].
    fn datasets(self) -> &'static [Dataset] {
        match self {
            Self::SolverLite => &[
                Dataset::Objects,
                Dataset::MinorBodies,
                Dataset::Transients,
                Dataset::StarsLiteTycho2,
                Dataset::StarsLiteTycho2Identifiers,
            ],
            Self::SolverGaia => &[
                Dataset::Objects,
                Dataset::MinorBodies,
                Dataset::Transients,
                Dataset::StarsGaia,
                Dataset::StarsLiteTycho2Identifiers,
            ],
            Self::BlindDeep => &[
                Dataset::Objects,
                Dataset::MinorBodies,
                Dataset::Transients,
                Dataset::StarsDeepGaia17,
                Dataset::BlindGaia16,
                Dataset::StarsLiteTycho2Identifiers,
            ],
            Self::BlindDeepGaia20 => &[
                Dataset::Objects,
                Dataset::MinorBodies,
                Dataset::Transients,
                Dataset::StarsDeepGaia20,
                Dataset::BlindGaia16,
                Dataset::StarsLiteTycho2Identifiers,
            ],
            Self::GaiaPhotometry => &[Dataset::GaiaPhotometry],
            Self::GaiaSpectra => &[Dataset::GaiaSpectra],
            // Its files are found for the request's sky cells.
            Self::GaiaDr4 => &[],
            Self::GaiaDr4Smaller | Self::GaiaDr4Bigger | Self::GaiaDr4Deepest => &[],
        }
    }

    fn file_count(self) -> usize {
        self.parts(Path::new(""), false)
            .iter()
            .map(|part| part.files.count())
            .sum()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CatalogInstallRequest {
    pub preset: CatalogInstallPreset,
    /// For [`CatalogInstallPreset::GaiaDr4`]: the Gaia DR4 sky cells the
    /// picture touches, as its calibration report lists them.
    #[serde(default)]
    pub gaia_dr4_cells: Vec<u16>,
}

/// How many sky cells Seiza divides the sky into for Gaia DR4.
const GAIA_DR4_CELLS: u16 = 768;

/// `cells` as a request gave them, when they are sky cells: at least one,
/// each a cell's number.
pub fn gaia_dr4_cells(cells: &[u16]) -> Result<&[u16], String> {
    if cells.is_empty() {
        return Err("the request lists no Gaia DR4 sky cell".into());
    }
    match cells.iter().find(|cell| **cell >= GAIA_DR4_CELLS) {
        Some(cell) => Err(format!("{cell} is not a Gaia DR4 sky cell")),
        None => Ok(cells),
    }
}

/// What can be installed to calibrate a picture against Gaia DR4, as the
/// preview card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum GaiaDr4Offer {
    /// These files of the picture's sky cell are not installed.
    Download {
        cell: u16,
        bytes: u64,
        files: Vec<String>,
    },
    /// Everything Seiza publishes for the cell is installed.
    Installed { cell: u16 },
    /// Seiza has not published the cell.
    NotPublished { cell: u16 },
    /// The picture crosses the edges of these cells, so no cell's catalog
    /// serves it.
    CrossesCells { cells: Vec<u16> },
}

impl From<psf_studio_core::catalog_install::Dr4Offer> for GaiaDr4Offer {
    fn from(offer: psf_studio_core::catalog_install::Dr4Offer) -> Self {
        use psf_studio_core::catalog_install::Dr4Offer;
        let (bytes, files) = (offer.bytes(), offer.names());
        match offer {
            Dr4Offer::Download { cell, .. } => Self::Download { cell, bytes, files },
            Dr4Offer::Installed(cell) => Self::Installed { cell },
            Dr4Offer::NotPublished(cell) => Self::NotPublished { cell },
            Dr4Offer::CrossesCells(cells) => Self::CrossesCells { cells },
        }
    }
}

/// What Seiza publishes of Gaia DR4 for a picture that touches `cells`,
/// and what of it `folder` lacks. Reads Seiza's inventory over the
/// network.
pub async fn gaia_dr4_offer(
    cells: &[u16],
    folder: &std::path::Path,
) -> Result<psf_studio_core::catalog_install::Dr4Offer, String> {
    let published = psf_studio_core::catalog_install::dr4_published(cells).await?;
    Ok(psf_studio_core::catalog_install::Dr4Offer::of(
        cells, &published, folder,
    ))
}

/// The files an installation downloads.
enum Files {
    Datasets(Vec<Dataset>),
    Named(Vec<String>),
}

impl Files {
    fn count(&self) -> usize {
        match self {
            Self::Datasets(datasets) => datasets.len(),
            Self::Named(names) => names.len(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum CatalogInstallPhase {
    Idle,
    Manifest,
    Downloading,
    Installing,
    Complete,
    Error,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct CatalogInstallProgress {
    pub running: bool,
    pub phase: CatalogInstallPhase,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preset: Option<CatalogInstallPreset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub output_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub file_name: Option<String>,
    pub files_completed: usize,
    pub files_total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bytes_completed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bytes_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub written_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub installed_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finished_at: Option<u64>,
}

impl Default for CatalogInstallProgress {
    fn default() -> Self {
        Self {
            running: false,
            phase: CatalogInstallPhase::Idle,
            message: "No catalog installation has run.".into(),
            preset: None,
            output_dir: None,
            file_name: None,
            files_completed: 0,
            files_total: 0,
            bytes_completed: None,
            bytes_total: None,
            written_bytes: None,
            installed_version: None,
            error: None,
            started_at: None,
            finished_at: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct CatalogInstallStatus {
    pub started: bool,
    pub progress: CatalogInstallProgress,
}

#[derive(Clone, Default)]
pub struct CatalogInstallManager {
    progress: Arc<RwLock<CatalogInstallProgress>>,
    /// The stop of the installation under way, or of the last one.
    stop: Arc<RwLock<psf_stacking::concurrency::Stop>>,
}

impl CatalogInstallManager {
    pub fn status(&self) -> CatalogInstallStatus {
        let progress = self.progress.read().unwrap().clone();
        CatalogInstallStatus {
            started: progress.running,
            progress,
        }
    }

    /// Start installing `preset` in the background and return at once. While
    /// one installation runs, another start returns its status without
    /// starting a second download. Stop, or the server stopping, ends it.
    /// `one_folder` is whether Seiza reads `output_dir` alone, and no
    /// folder inside it.
    pub fn start(
        &self,
        preset: CatalogInstallPreset,
        output_dir: PathBuf,
        one_folder: bool,
        guard: InteractiveJobGuard,
        shutdown: &Arc<psf_guard_core::shutdown::Shutdown>,
    ) -> CatalogInstallStatus {
        let hold = shutdown.hold("a star catalog installation");
        let shutdown = Arc::clone(shutdown);
        self.start_with(
            preset,
            output_dir,
            (guard, hold),
            async move { shutdown.begun().await },
            move |manager, preset, output_dir| async move {
                manager.install(preset, output_dir, one_folder).await
            },
        )
    }

    /// Start installing what Seiza publishes of Gaia DR4 for a picture
    /// that touches the sky cells `cells`, as [`Self::start`] does a
    /// package. The files are found once the work has started, so the
    /// request returns at once.
    pub fn start_gaia_dr4(
        &self,
        cells: Vec<u16>,
        output_dir: PathBuf,
        guard: InteractiveJobGuard,
        shutdown: &Arc<psf_guard_core::shutdown::Shutdown>,
    ) -> CatalogInstallStatus {
        let hold = shutdown.hold("a Gaia DR4 installation");
        let shutdown = Arc::clone(shutdown);
        self.start_with(
            CatalogInstallPreset::GaiaDr4,
            output_dir,
            (guard, hold),
            async move { shutdown.begun().await },
            |manager, _, output_dir| async move {
                manager.install_gaia_dr4(&cells, output_dir).await
            },
        )
    }

    /// Stop the installation under way. False when none runs.
    pub fn stop(&self) -> bool {
        if !self.progress.read().unwrap().running {
            return false;
        }
        self.stop.read().unwrap().request();
        true
    }

    /// [`Self::start`], with the work that installs, and what else ends
    /// it, given.
    fn start_with<G, E, F, Fut>(
        &self,
        preset: CatalogInstallPreset,
        output_dir: PathBuf,
        guard: G,
        server_stop: E,
        install: F,
    ) -> CatalogInstallStatus
    where
        G: Send + 'static,
        E: std::future::Future<Output = ()> + Send + 'static,
        F: FnOnce(Self, CatalogInstallPreset, PathBuf) -> Fut,
        Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        {
            let mut progress = self.progress.write().unwrap();
            if progress.running {
                return CatalogInstallStatus {
                    started: false,
                    progress: progress.clone(),
                };
            }
            *progress = CatalogInstallProgress {
                running: true,
                phase: CatalogInstallPhase::Manifest,
                message: "Checking the Seiza catalog manifest…".into(),
                preset: Some(preset),
                output_dir: Some(output_dir.to_string_lossy().into_owned()),
                file_name: None,
                files_completed: 0,
                files_total: preset.file_count(),
                bytes_completed: None,
                bytes_total: None,
                written_bytes: None,
                installed_version: None,
                error: None,
                started_at: Some(unix_now()),
                finished_at: None,
            };
        }

        let stop = psf_stacking::concurrency::Stop::new();
        *self.stop.write().unwrap() = stop.clone();
        let manager = self.clone();
        let work = install(self.clone(), preset, output_dir);
        tokio::spawn(async move {
            let _guard = guard;
            let ended = tokio::select! {
                ended = work => ended,
                () = stop.stopped() => Err("Stopped.".to_string()),
                () = server_stop => Err("The server stopped.".to_string()),
            };
            match ended {
                Ok(()) => {}
                Err(_) if stop.requested() => manager.finish_stopped(),
                Err(error) => manager.finish_with_error(error),
            }
        });

        CatalogInstallStatus {
            started: true,
            progress: self.progress.read().unwrap().clone(),
        }
    }

    async fn install(
        &self,
        preset: CatalogInstallPreset,
        output_dir: PathBuf,
        one_folder: bool,
    ) -> Result<(), String> {
        for part in preset.parts(&output_dir, one_folder) {
            self.install_part(part).await?;
        }
        self.finish(&output_dir);
        Ok(())
    }

    /// Installs the files of the picture's sky cell that are not
    /// installed. A picture no sky cell serves ends with the reason.
    async fn install_gaia_dr4(&self, cells: &[u16], output_dir: PathBuf) -> Result<(), String> {
        use psf_studio_core::catalog_install::Dr4Offer;
        let offer = gaia_dr4_offer(cells, &output_dir).await?;
        match &offer {
            Dr4Offer::Download { .. } => {
                let names = offer.names();
                self.install_part(Part {
                    from: HostedSet::Standard,
                    files: Files::Named(names),
                    folder: output_dir.clone(),
                })
                .await?;
                self.finish(&output_dir);
                Ok(())
            }
            Dr4Offer::Installed(_) => {
                self.finish(&output_dir);
                Ok(())
            }
            Dr4Offer::NotPublished(_) => {
                Err("Seiza has not published Gaia DR4 for this part of the sky yet".into())
            }
            Dr4Offer::CrossesCells(_) => Err(
                "the picture crosses the edge of a Gaia DR4 sky cell, so no sky cell serves it"
                    .into(),
            ),
        }
    }

    /// Downloads one part's files and places them in its folder. The
    /// progress counts the part's files.
    async fn install_part(&self, part: Part) -> Result<(), String> {
        {
            let mut progress = self.progress.write().unwrap();
            progress.phase = CatalogInstallPhase::Manifest;
            progress.files_total = part.files.count();
            progress.files_completed = 0;
        }
        // The download and the placing of the files are the shared crate's,
        // which PSF Studio's Settings call too. The first file placed ends
        // the download phase.
        let downloaded = Arc::new(AtomicUsize::new(0));
        let progress = Arc::clone(&self.progress);
        let download_count = Arc::clone(&downloaded);
        let installed = Arc::new(AtomicUsize::new(0));
        let installing = Arc::clone(&self.progress);
        let install_count = Arc::clone(&installed);
        let on_download = move |event| report_download_event(&progress, &download_count, event);
        let on_install = move |event| {
            {
                let mut progress = installing.write().unwrap();
                if progress.phase != CatalogInstallPhase::Installing {
                    progress.phase = CatalogInstallPhase::Installing;
                    progress.message = "Installing the catalog bundle…".into();
                    progress.file_name = None;
                    progress.files_completed = 0;
                    progress.bytes_completed = None;
                    progress.bytes_total = None;
                    progress.written_bytes = None;
                }
            }
            report_install_event(&installing, &install_count, event);
        };
        use psf_studio_core::catalog_install::{install_from, install_named};
        let version = match &part.files {
            Files::Datasets(datasets) => {
                install_from(part.from, datasets, &part.folder, on_download, on_install).await
            }
            Files::Named(names) => {
                install_named(names, &part.folder, on_download, on_install).await
            }
        }?;
        self.progress.write().unwrap().installed_version = Some(version);
        Ok(())
    }

    fn finish(&self, output_dir: &std::path::Path) {
        let mut progress = self.progress.write().unwrap();
        progress.running = false;
        progress.phase = CatalogInstallPhase::Complete;
        progress.message = format!("Catalogs are ready in {}.", output_dir.display());
        progress.file_name = None;
        progress.files_completed = progress.files_total;
        progress.bytes_completed = None;
        progress.bytes_total = None;
        progress.written_bytes = None;
        progress.finished_at = Some(unix_now());
    }

    fn finish_stopped(&self) {
        tracing::info!("Seiza catalog installation stopped");
        let mut progress = self.progress.write().unwrap();
        progress.running = false;
        progress.phase = CatalogInstallPhase::Error;
        progress.message = "Catalog installation stopped. Catalogs installed before stay.".into();
        progress.error = Some("Stopped.".into());
        progress.finished_at = Some(unix_now());
    }

    fn finish_with_error(&self, error: String) {
        tracing::error!("Seiza catalog installation failed: {error}");
        let mut progress = self.progress.write().unwrap();
        progress.running = false;
        progress.phase = CatalogInstallPhase::Error;
        progress.message = format!("Catalog installation failed: {error}");
        progress.error = Some(error);
        progress.finished_at = Some(unix_now());
    }
}

fn report_download_event(
    progress: &RwLock<CatalogInstallProgress>,
    completed: &AtomicUsize,
    event: DownloadEvent,
) {
    let mut progress = progress.write().unwrap();
    match event {
        DownloadEvent::FetchingManifest { .. } => {
            progress.phase = CatalogInstallPhase::Manifest;
            progress.message = "Checking the Seiza catalog manifest…".into();
            progress.file_name = None;
        }
        DownloadEvent::UsingCachedManifest { version, stale } => {
            progress.phase = CatalogInstallPhase::Manifest;
            progress.message = if stale {
                format!("Using cached catalog manifest {version} while offline.")
            } else {
                format!("Using catalog manifest {version}.")
            };
            progress.file_name = None;
        }
        DownloadEvent::CacheHit { name, .. } => {
            progress.phase = CatalogInstallPhase::Downloading;
            progress.message = format!("Found {name} in the download cache.");
            progress.file_name = Some(name);
            progress.files_completed = completed.fetch_add(1, Ordering::Relaxed) + 1;
            clear_byte_progress(&mut progress);
        }
        DownloadEvent::DownloadStarted { name, bytes } => {
            progress.phase = CatalogInstallPhase::Downloading;
            progress.message = format!("Downloading {name}…");
            progress.file_name = Some(name);
            progress.bytes_completed = Some(0);
            progress.bytes_total = Some(bytes);
            progress.written_bytes = Some(0);
        }
        DownloadEvent::DownloadProgress {
            name,
            downloaded,
            total,
            written,
        } => {
            progress.phase = CatalogInstallPhase::Downloading;
            progress.message = format!("Downloading {name}…");
            progress.file_name = Some(name);
            progress.bytes_completed = Some(downloaded);
            progress.bytes_total = Some(total);
            progress.written_bytes = Some(written);
        }
        DownloadEvent::DownloadComplete { name, .. } => {
            progress.phase = CatalogInstallPhase::Downloading;
            progress.message = format!("Downloaded {name}.");
            progress.file_name = Some(name);
            progress.files_completed = completed.fetch_add(1, Ordering::Relaxed) + 1;
            clear_byte_progress(&mut progress);
        }
        DownloadEvent::Verifying { name } => {
            progress.phase = CatalogInstallPhase::Downloading;
            progress.message = format!("Verifying {name}…");
            progress.file_name = Some(name);
            clear_byte_progress(&mut progress);
        }
        DownloadEvent::Installing { .. } | DownloadEvent::InstallComplete { .. } => {}
    }
}

fn report_install_event(
    progress: &RwLock<CatalogInstallProgress>,
    completed: &AtomicUsize,
    event: DownloadEvent,
) {
    let mut progress = progress.write().unwrap();
    match event {
        DownloadEvent::Installing { name, .. } => {
            progress.phase = CatalogInstallPhase::Installing;
            progress.message = format!("Installing {name}…");
            progress.file_name = Some(name);
        }
        DownloadEvent::InstallComplete { name, .. } => {
            progress.phase = CatalogInstallPhase::Installing;
            progress.message = format!("Installed {name}.");
            progress.file_name = Some(name);
            progress.files_completed = completed.fetch_add(1, Ordering::Relaxed) + 1;
        }
        _ => {}
    }
}

fn clear_byte_progress(progress: &mut CatalogInstallProgress) {
    progress.bytes_completed = None;
    progress.bytes_total = None;
    progress.written_bytes = None;
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gaia_dr4_request_lists_sky_cells() {
        assert_eq!(gaia_dr4_cells(&[211]), Ok(&[211][..]));
        assert_eq!(gaia_dr4_cells(&[0, 767]), Ok(&[0, 767][..]));
        assert_eq!(
            gaia_dr4_cells(&[]),
            Err("the request lists no Gaia DR4 sky cell".to_string())
        );
        assert_eq!(
            gaia_dr4_cells(&[211, 768]),
            Err("768 is not a Gaia DR4 sky cell".to_string())
        );
        // The request names the preset and the cells; a package's request
        // has none.
        let request: CatalogInstallRequest =
            serde_json::from_str(r#"{"preset":"gaia_dr4","gaia_dr4_cells":[211]}"#).unwrap();
        assert_eq!(request.preset, CatalogInstallPreset::GaiaDr4);
        assert_eq!(request.gaia_dr4_cells, [211]);
        let package: CatalogInstallRequest =
            serde_json::from_str(r#"{"preset":"gaia_spectra"}"#).unwrap();
        assert!(package.gaia_dr4_cells.is_empty());
        assert_eq!(CatalogInstallPreset::GaiaDr4.file_count(), 0);
    }

    #[test]
    fn a_gaia_dr4_offer_reaches_the_card_with_its_size() {
        use psf_studio_core::catalog_install::{Dr4Offer, Dr4RegionalFile, Dr4RegionalKind};
        let file = |kind, name: &str, bytes| Dr4RegionalFile {
            pixel: 211,
            kind,
            name: name.to_string(),
            bytes,
            max_g: Some(20),
        };
        let download = Dr4Offer::Download {
            cell: 211,
            files: vec![
                file(Dr4RegionalKind::Science, "science.bin", 200),
                file(Dr4RegionalKind::Xp, "xp.bin", 13),
            ],
        };
        assert_eq!(
            serde_json::to_value(GaiaDr4Offer::from(download)).unwrap(),
            serde_json::json!({
                "state": "download",
                "cell": 211,
                "bytes": 213,
                "files": ["science.bin", "xp.bin"],
            })
        );
        for (offer, expected) in [
            (
                Dr4Offer::Installed(211),
                serde_json::json!({ "state": "installed", "cell": 211 }),
            ),
            (
                Dr4Offer::NotPublished(305),
                serde_json::json!({ "state": "not_published", "cell": 305 }),
            ),
            (
                Dr4Offer::CrossesCells(vec![162, 211]),
                serde_json::json!({ "state": "crosses_cells", "cells": [162, 211] }),
            ),
        ] {
            assert_eq!(
                serde_json::to_value(GaiaDr4Offer::from(offer)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn presets_request_the_expected_files() {
        let presets = [
            (CatalogInstallPreset::SolverLite, 5),
            (CatalogInstallPreset::SolverGaia, 5),
            (CatalogInstallPreset::BlindDeep, 6),
            (CatalogInstallPreset::BlindDeepGaia20, 6),
        ];

        for (preset, file_count) in presets {
            assert_eq!(preset.file_count(), file_count);
            assert!(!preset.datasets().contains(&Dataset::GaiaPhotometry));
            assert!(!preset.datasets().contains(&Dataset::GaiaSpectra));
            assert!(
                preset
                    .datasets()
                    .contains(&Dataset::StarsLiteTycho2Identifiers),
                "{preset:?} must install the star identifier catalog"
            );
        }
    }

    #[test]
    fn a_gaia_dr4_package_goes_in_the_folder_seiza_reads_it_from() {
        let root = Path::new("/catalogs");
        let folders = |preset: CatalogInstallPreset, one_folder| -> Vec<(PathBuf, usize)> {
            preset
                .parts(root, one_folder)
                .iter()
                .map(|part| (part.folder.clone(), part.files.count()))
                .collect()
        };
        // The objects go in the catalog folder, the set in its own, whole.
        assert_eq!(
            folders(CatalogInstallPreset::GaiaDr4Smaller, false),
            [(root.to_path_buf(), 4), (root.join("gaia-dr4"), 5)]
        );
        // The bigger set: what a plate solve reads, then the star
        // distances, then Gaia colors.
        assert_eq!(
            folders(CatalogInstallPreset::GaiaDr4Bigger, false),
            [
                (root.to_path_buf(), 4),
                (root.join("gaia-dr4-g17"), 3),
                (root.join("gaia-dr4-g17"), 1),
                (root.join("gaia-dr4-g17"), 1),
            ]
        );
        assert_eq!(
            folders(CatalogInstallPreset::GaiaDr4Deepest, false),
            [(root.join("gaia-dr4-g20"), 2)]
        );
        // A catalog folder Seiza reads alone holds every file itself.
        for preset in [
            CatalogInstallPreset::GaiaDr4Smaller,
            CatalogInstallPreset::GaiaDr4Bigger,
            CatalogInstallPreset::GaiaDr4Deepest,
        ] {
            assert!(
                folders(preset, true)
                    .iter()
                    .all(|(folder, _)| folder == root),
                "{preset:?}"
            );
        }
        assert_eq!(CatalogInstallPreset::GaiaDr4Smaller.file_count(), 9);
        assert_eq!(CatalogInstallPreset::GaiaDr4Bigger.file_count(), 9);
        assert_eq!(CatalogInstallPreset::GaiaDr4Deepest.file_count(), 2);
        // The bigger set and the star catalog to G 20 are Seiza's deeper
        // downloads; the smaller set is its standard one.
        let from = |preset: CatalogInstallPreset| -> Vec<HostedSet> {
            preset
                .parts(root, false)
                .iter()
                .map(|part| part.from)
                .collect()
        };
        assert_eq!(
            from(CatalogInstallPreset::GaiaDr4Smaller),
            [HostedSet::Standard; 2]
        );
        assert_eq!(
            from(CatalogInstallPreset::GaiaDr4Bigger)[1..],
            [HostedSet::GaiaDr4Deep; 3]
        );
        assert_eq!(
            from(CatalogInstallPreset::GaiaDr4Deepest),
            [HostedSet::GaiaDr4Deep]
        );
        for (name, preset) in [
            ("gaia_dr4_smaller", CatalogInstallPreset::GaiaDr4Smaller),
            ("gaia_dr4_bigger", CatalogInstallPreset::GaiaDr4Bigger),
            ("gaia_dr4_deepest", CatalogInstallPreset::GaiaDr4Deepest),
        ] {
            let read: CatalogInstallPreset = serde_json::from_str(&format!("\"{name}\"")).unwrap();
            assert_eq!(read, preset);
        }
    }

    #[test]
    fn gaia_colors_install_alone() {
        assert_eq!(
            CatalogInstallPreset::GaiaPhotometry.datasets(),
            &[Dataset::GaiaPhotometry]
        );
        let preset: CatalogInstallPreset = serde_json::from_str("\"gaia_photometry\"").unwrap();
        assert_eq!(preset, CatalogInstallPreset::GaiaPhotometry);
        assert_eq!(
            CatalogInstallPreset::GaiaSpectra.datasets(),
            &[Dataset::GaiaSpectra]
        );
        let preset: CatalogInstallPreset = serde_json::from_str("\"gaia_spectra\"").unwrap();
        assert_eq!(preset, CatalogInstallPreset::GaiaSpectra);
    }

    /// Starting returns at once, while the download runs in the background
    /// and reports through the same status as every other package; a second
    /// start does not begin a second download.
    #[tokio::test]
    async fn an_install_returns_at_once_and_reports_progress_while_it_runs() {
        let manager = CatalogInstallManager::default();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let status = manager.start_with(
            CatalogInstallPreset::GaiaPhotometry,
            PathBuf::from("/catalogs"),
            (),
            std::future::pending(),
            |manager, _, output_dir| async move {
                report_download_event(
                    &manager.progress,
                    &AtomicUsize::new(0),
                    DownloadEvent::DownloadProgress {
                        name: "stars-gaia-photometry.bin".into(),
                        downloaded: 100,
                        total: 476,
                        written: 100,
                    },
                );
                released.await.map_err(|error| error.to_string())?;
                manager.finish(&output_dir);
                Ok(())
            },
        );
        assert!(status.started);
        assert!(status.progress.running);
        assert_eq!(
            status.progress.preset,
            Some(CatalogInstallPreset::GaiaPhotometry)
        );
        assert_eq!(status.progress.files_total, 1);

        let started_twice = manager.start_with(
            CatalogInstallPreset::BlindDeep,
            PathBuf::from("/catalogs"),
            (),
            std::future::pending(),
            |_, _, _| async { Err("a second download must not start".to_string()) },
        );
        assert!(!started_twice.started);
        assert_eq!(
            started_twice.progress.preset,
            Some(CatalogInstallPreset::GaiaPhotometry)
        );

        while manager.status().progress.bytes_completed.is_none() {
            tokio::task::yield_now().await;
        }
        let running = manager.status().progress;
        assert_eq!(running.phase, CatalogInstallPhase::Downloading);
        assert_eq!(
            (running.bytes_completed, running.bytes_total),
            (Some(100), Some(476))
        );

        release.send(()).unwrap();
        while manager.status().progress.running {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            manager.status().progress.phase,
            CatalogInstallPhase::Complete
        );
    }

    #[tokio::test]
    async fn stop_ends_an_installation_under_way() {
        let manager = CatalogInstallManager::default();
        assert!(!manager.stop(), "nothing runs");
        manager.start_with(
            CatalogInstallPreset::GaiaPhotometry,
            PathBuf::from("/catalogs"),
            (),
            std::future::pending(),
            |_, _, _| std::future::pending(),
        );
        assert!(manager.stop());
        while manager.status().progress.running {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let progress = manager.status().progress;
        assert_eq!(progress.phase, CatalogInstallPhase::Error);
        assert_eq!(progress.error.as_deref(), Some("Stopped."));
    }

    #[test]
    fn progress_events_track_bytes_and_completed_files() {
        let progress = RwLock::new(CatalogInstallProgress {
            running: true,
            files_total: 1,
            ..Default::default()
        });
        let completed = AtomicUsize::new(0);
        report_download_event(
            &progress,
            &completed,
            DownloadEvent::DownloadProgress {
                name: "objects.bin".into(),
                downloaded: 25,
                total: 100,
                written: 40,
            },
        );
        assert_eq!(progress.read().unwrap().bytes_completed, Some(25));

        report_download_event(
            &progress,
            &completed,
            DownloadEvent::DownloadComplete {
                name: "objects.bin".into(),
                path: PathBuf::from("/cache/objects.bin"),
            },
        );
        let progress = progress.read().unwrap();
        assert_eq!(progress.files_completed, 1);
        assert_eq!(progress.bytes_completed, None);
    }
}
