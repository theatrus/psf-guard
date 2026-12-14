//! Installing Seiza's hosted catalogs: the leaf both PSF Guard's server and
//! PSF Studio's Settings call.
//!
//! Seiza downloads each file into its verified, content-addressed cache
//! and checks it against the manifest; the files are then placed in the
//! folder the caller names, which is the folder the programs read.

use seiza_download::{CachePolicy, CatalogManager, CatalogSet, GaiaRelease};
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
    /// Gaia DR3: the catalogs Seiza hosted before Gaia DR4.
    GaiaDr3,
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
        HostedSet::GaiaDr4Deep => manager.gaia_release(GaiaRelease::Dr4G17),
        HostedSet::GaiaDr3 => manager.gaia_release(GaiaRelease::Dr3),
    };
    let manager = manager.build().map_err(|error| error.to_string())?;
    let names: Vec<&str> = datasets.iter().map(|dataset| dataset.file_name()).collect();
    let partial = PartialFiles::of(&manager, &names);
    let bundle = manager.ensure_with(&selection, on_download).await;
    partial.ended();
    let bundle = bundle.map_err(|error| error.to_string())?;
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

/// The files a download writes in Seiza's cache while it runs, removed
/// when the download is dropped before its end.
///
/// Seiza downloads each file to `partial/` in its cache, under the file's
/// hash, this program's process number, a count and the file's name, and
/// moves it into place once it is whole. Seiza removes the partial file
/// when the download fails, but not when the download is dropped, which is
/// how PSF Studio stops one ([`crate::run_download::until_stopped`]). A
/// stopped download of an 11.6 GB catalog would otherwise leave what it
/// had downloaded in the cache, where nothing reads it again.
struct PartialFiles {
    folder: std::path::PathBuf,
    /// How the partial file of each downloaded file ends.
    endings: Vec<String>,
}

impl PartialFiles {
    /// The partial files of a download by `manager` of the files `names`.
    fn of(manager: &CatalogManager, names: &[&str]) -> Self {
        Self {
            folder: manager.cache_dir().join("partial"),
            endings: names.iter().map(|name| format!("-{name}.part")).collect(),
        }
    }

    /// The download ran to its end, so Seiza has moved or removed its
    /// partial files itself.
    fn ended(mut self) {
        self.endings.clear();
    }
}

impl Drop for PartialFiles {
    fn drop(&mut self) {
        if self.endings.is_empty() {
            return;
        }
        let ours = format!("-{}-", std::process::id());
        for entry in std::fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.contains(&ours) && self.endings.iter().any(|ending| name.ends_with(ending)) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// One of the two sets of Gaia DR4 catalogs Seiza hosts. Each holds the
/// star catalog a plate solve reads, with its proper motions and its blind
/// index, the catalog a color calibration reads, and the star distances.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dr4Set {
    /// Stars to magnitude 13.
    Smaller,
    /// Stars to magnitude 17.
    Bigger,
}

/// The folder inside the catalog folder that Seiza reads the bigger set
/// from. Seiza's setup installs the set there, and
/// [`seiza::data_paths::search_dirs`] looks there first.
const BIGGER_SET_FOLDER: &str = "gaia-dr4-g17";

impl Dr4Set {
    pub const ALL: [Dr4Set; 2] = [Dr4Set::Smaller, Dr4Set::Bigger];

    /// The set's name in a control command.
    pub fn key(self) -> &'static str {
        match self {
            Dr4Set::Smaller => "smaller",
            Dr4Set::Bigger => "bigger",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|set| set.key() == key)
    }

    /// The faintest Gaia G magnitude the set's stars reach.
    pub fn faintest(self) -> u8 {
        match self {
            Dr4Set::Smaller => 13,
            Dr4Set::Bigger => 17,
        }
    }

    /// About how much the set downloads, in words.
    pub fn size_words(self) -> &'static str {
        match self {
            Dr4Set::Smaller => "1.6 GB",
            Dr4Set::Bigger => "17 GB",
        }
    }

    /// Which of Seiza's hosted sets holds this set's files.
    pub fn hosted(self) -> HostedSet {
        match self {
            Dr4Set::Smaller => HostedSet::Standard,
            Dr4Set::Bigger => HostedSet::GaiaDr4Deep,
        }
    }

    /// The set's blind index.
    fn blind_index(self) -> Dataset {
        match self {
            Dr4Set::Smaller => Dataset::BlindGaia13,
            Dr4Set::Bigger => Dataset::BlindGaia17,
        }
    }

    /// The set's files in the order they are installed, in the groups
    /// they are installed in. Seiza reads the smaller set only when the
    /// folder holds all of it, so it is one group. Seiza reads the bigger
    /// set once the folder holds its star catalog and blind index, so
    /// those come first, then the star distances, then the 11.6 GB
    /// catalog a color calibration reads: a person who stops the install
    /// keeps the groups that finished.
    pub fn groups(self) -> Vec<Vec<Dataset>> {
        let solver = vec![
            Dataset::StarsGaia,
            Dataset::GaiaProperMotions,
            self.blind_index(),
        ];
        match self {
            Dr4Set::Smaller => {
                vec![[solver, vec![Dataset::StarDistances, Dataset::GaiaDr4]].concat()]
            }
            Dr4Set::Bigger => vec![solver, vec![Dataset::StarDistances], vec![Dataset::GaiaDr4]],
        }
    }

    /// Every file of the set.
    pub fn files(self) -> Vec<Dataset> {
        self.groups().concat()
    }

    /// The files Seiza must find in a folder to read this set there.
    fn read_with(self) -> Vec<Dataset> {
        match self {
            Dr4Set::Smaller => self.files(),
            Dr4Set::Bigger => vec![Dataset::StarsGaia, self.blind_index()],
        }
    }

    /// The folder the set is installed in, given the catalog folder
    /// `root`. Seiza reads each set from a folder of its own inside the
    /// catalog folder, ahead of the catalog folder itself. When
    /// `SEIZA_CATALOG_DIR` gives the catalog folder ([`one_catalog_folder`]),
    /// Seiza looks in no folder inside it, and the set goes in `root`.
    pub fn folder(self, root: &Path, one_folder: bool) -> std::path::PathBuf {
        if one_folder {
            return root.to_path_buf();
        }
        root.join(match self {
            Dr4Set::Smaller => seiza::data_paths::GAIA_DR4_SUBDIRECTORY,
            Dr4Set::Bigger => BIGGER_SET_FOLDER,
        })
    }
}

/// Whether `SEIZA_CATALOG_DIR` gives the catalog folder. Seiza then reads
/// that folder alone, and none inside it.
pub fn one_catalog_folder() -> bool {
    std::env::var_os(seiza::data_paths::CATALOG_DIR_ENV).is_some_and(|value| !value.is_empty())
}

/// A Gaia DR4 set on this computer that Seiza reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dr4Installed {
    pub set: Dr4Set,
    /// The folder the set is in.
    pub folder: std::path::PathBuf,
    /// The bytes of the set's files that are there.
    pub bytes: u64,
    /// The files of the set that are not there. Seiza reads the bigger
    /// set without its star distances or the catalog a color calibration
    /// reads, and looks for those in the folders it reads next.
    pub missing: Vec<Dataset>,
}

impl Dr4Installed {
    /// The set Seiza reads from the catalog folder `root`: the bigger set
    /// when both are there, as Seiza reads that one first. `None` when
    /// neither set is there, or the files that are there are too few for
    /// Seiza to read the set.
    pub fn in_folder(root: &Path, one_folder: bool) -> Option<Self> {
        [Dr4Set::Bigger, Dr4Set::Smaller]
            .into_iter()
            .find_map(|set| {
                let folder = set.folder(root, one_folder);
                let size = |dataset: &Dataset| {
                    std::fs::metadata(folder.join(dataset.file_name()))
                        .ok()
                        .filter(|file| file.is_file())
                        .map(|file| file.len())
                };
                if !set
                    .read_with()
                    .iter()
                    .all(|dataset| size(dataset).is_some())
                {
                    return None;
                }
                let files = set.files();
                Some(Self {
                    set,
                    bytes: files.iter().filter_map(size).sum(),
                    missing: files
                        .into_iter()
                        .filter(|dataset| size(dataset).is_none())
                        .collect(),
                    folder,
                })
            })
    }
}

/// The Gaia DR4 star catalog to magnitude 20 for the whole sky, with the
/// blind index a plate solve reads with it. Seiza publishes it beside the
/// bigger set. It holds no star colors and no star distances, so it adds
/// to a set ([`Dr4Set`]) and does not replace one.
pub struct Dr4Deepest;

/// The folder inside the catalog folder that Seiza reads the magnitude 20
/// star catalog from, ahead of both sets.
const DEEPEST_FOLDER: &str = "gaia-dr4-g20";

impl Dr4Deepest {
    /// The faintest Gaia G magnitude the catalog's stars reach.
    pub const FAINTEST: u8 = 20;

    /// About how much the catalog and its blind index download, in words.
    pub const SIZE_WORDS: &'static str = "12 GB";

    /// The files, in the order they are installed. Seiza reads the folder
    /// once it holds both.
    pub const FILES: [Dataset; 2] = [Dataset::BlindGaia17, Dataset::StarsDeepDr4Gaia20];

    /// The folder the catalog is installed in, given the catalog folder
    /// `root`: a folder of its own, or `root` when Seiza reads one catalog
    /// folder ([`one_catalog_folder`]).
    pub fn folder(root: &Path, one_folder: bool) -> std::path::PathBuf {
        if one_folder {
            root.to_path_buf()
        } else {
            root.join(DEEPEST_FOLDER)
        }
    }

    /// Where the catalog is, with the bytes of its files, when Seiza reads
    /// it from the catalog folder `root`: both files must be there.
    pub fn in_folder(root: &Path, one_folder: bool) -> Option<(std::path::PathBuf, u64)> {
        let folder = Self::folder(root, one_folder);
        let mut bytes = 0;
        for dataset in Self::FILES {
            let file = std::fs::metadata(folder.join(dataset.file_name())).ok()?;
            if !file.is_file() {
                return None;
            }
            bytes += file.len();
        }
        Some((folder, bytes))
    }

    /// Downloads the catalog and its blind index from Seiza's hosted
    /// catalogs and places them in `folder` ([`Self::folder`]), as
    /// [`install`] does. Returns the version of the catalog bundle
    /// installed.
    pub async fn install(
        folder: &Path,
        on_download: impl Fn(DownloadEvent) + Send + Sync + 'static,
        on_install: impl Fn(DownloadEvent) + Send + Sync + 'static,
    ) -> Result<String, String> {
        install_from(
            HostedSet::GaiaDr4Deep,
            &Self::FILES,
            folder,
            on_download,
            on_install,
        )
        .await
    }
}

/// Downloads the Gaia DR4 set `set` from Seiza's hosted catalogs and
/// places it in `folder` ([`Dr4Set::folder`]), one group of
/// [`Dr4Set::groups`] after another, as [`install`] does. A group whose
/// files finished stays installed when a later group fails or the install
/// is stopped. Returns the version of the catalog bundle installed.
pub async fn install_dr4_set(
    set: Dr4Set,
    folder: &Path,
    on_download: impl Fn(DownloadEvent) + Send + Sync + 'static,
    on_install: impl Fn(DownloadEvent) + Send + Sync + 'static,
) -> Result<String, String> {
    let on_download = std::sync::Arc::new(on_download);
    let on_install = std::sync::Arc::new(on_install);
    let mut version = String::new();
    for group in set.groups() {
        let (download, place) = (on_download.clone(), on_install.clone());
        version = install_from(
            set.hosted(),
            &group,
            folder,
            move |event| download(event),
            move |event| place(event),
        )
        .await?;
    }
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
    let partial = PartialFiles::of(
        &manager,
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let bundle = manager.ensure_with(&selection, on_download).await;
    partial.ended();
    let bundle = bundle.map_err(|error| error.to_string())?;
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
    fn a_gaia_dr4_set_is_read_from_the_folder_seiza_reads_it_in() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        assert_eq!(Dr4Set::Smaller.folder(root, false), root.join("gaia-dr4"));
        assert_eq!(
            Dr4Set::Bigger.folder(root, false),
            root.join("gaia-dr4-g17")
        );
        // With the catalog folder given by SEIZA_CATALOG_DIR, Seiza reads
        // no folder inside it.
        assert_eq!(Dr4Set::Bigger.folder(root, true), root);
        assert_eq!(Dr4Installed::in_folder(root, false), None);

        let write = |set: Dr4Set, dataset: Dataset, bytes: usize| {
            let folder = set.folder(root, false);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(dataset.file_name()), vec![0; bytes]).unwrap();
        };
        // Seiza reads the smaller set only when all of it is there.
        let smaller = Dr4Set::Smaller.files();
        assert_eq!(smaller.len(), 5);
        for dataset in &smaller[..4] {
            write(Dr4Set::Smaller, *dataset, 2);
        }
        assert_eq!(Dr4Installed::in_folder(root, false), None);
        write(Dr4Set::Smaller, smaller[4], 2);
        assert_eq!(
            Dr4Installed::in_folder(root, false),
            Some(Dr4Installed {
                set: Dr4Set::Smaller,
                folder: root.join("gaia-dr4"),
                bytes: 10,
                missing: Vec::new(),
            })
        );

        // The bigger set is read once its star catalog and its blind index
        // are there, and is read before the smaller set.
        write(Dr4Set::Bigger, Dataset::StarsGaia, 3);
        assert_eq!(
            Dr4Installed::in_folder(root, false).map(|found| found.set),
            Some(Dr4Set::Smaller)
        );
        write(Dr4Set::Bigger, Dataset::BlindGaia17, 4);
        assert_eq!(
            Dr4Installed::in_folder(root, false),
            Some(Dr4Installed {
                set: Dr4Set::Bigger,
                folder: root.join("gaia-dr4-g17"),
                bytes: 7,
                missing: vec![
                    Dataset::GaiaProperMotions,
                    Dataset::StarDistances,
                    Dataset::GaiaDr4
                ],
            })
        );
    }

    #[test]
    fn the_bigger_set_installs_what_a_plate_solve_reads_first() {
        assert_eq!(
            Dr4Set::Bigger.groups(),
            [
                vec![
                    Dataset::StarsGaia,
                    Dataset::GaiaProperMotions,
                    Dataset::BlindGaia17
                ],
                vec![Dataset::StarDistances],
                vec![Dataset::GaiaDr4],
            ]
        );
        assert_eq!(Dr4Set::Smaller.groups().len(), 1);
        assert!(Dr4Set::Smaller.files().contains(&Dataset::BlindGaia13));
        for set in Dr4Set::ALL {
            assert_eq!(Dr4Set::from_key(set.key()), Some(set));
        }
        assert_eq!(Dr4Set::from_key("huge"), None);
    }

    #[test]
    fn the_magnitude_20_star_catalog_is_read_once_its_blind_index_is_beside_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let folder = Dr4Deepest::folder(root, false);
        assert_eq!(folder, root.join("gaia-dr4-g20"));
        assert_eq!(Dr4Deepest::folder(root, true), root);
        assert_eq!(Dr4Deepest::in_folder(root, false), None);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("blind-gaia17.idx"), [0; 3]).unwrap();
        assert_eq!(Dr4Deepest::in_folder(root, false), None);
        std::fs::write(folder.join("stars-deep-dr4-gaia20.bin"), [0; 4]).unwrap();
        assert_eq!(Dr4Deepest::in_folder(root, false), Some((folder, 7)));
        // In one catalog folder the files are in the folder itself.
        assert_eq!(Dr4Deepest::in_folder(root, true), None);
        let names: Vec<&str> = Dr4Deepest::FILES
            .iter()
            .map(|dataset| dataset.file_name())
            .collect();
        assert_eq!(names, ["blind-gaia17.idx", "stars-deep-dr4-gaia20.bin"]);
    }

    #[test]
    fn a_dropped_download_removes_its_partial_files_from_the_cache() {
        let cache = tempfile::tempdir().unwrap();
        let manager = CatalogManager::builder()
            .cache_dir(cache.path())
            .build()
            .unwrap();
        let folder = cache.path().join("partial");
        std::fs::create_dir_all(&folder).unwrap();
        let pid = std::process::id();
        let ours = folder.join(format!("abc-{pid}-3-gaia-dr4.bin.part"));
        // Another file of this program, and the same file of another.
        let other_file = folder.join(format!("abc-{pid}-4-objects.bin.part"));
        let other_program = folder.join(format!("abc-{}-3-gaia-dr4.bin.part", pid + 1));
        let write = || {
            for path in [&ours, &other_file, &other_program] {
                std::fs::write(path, b"part").unwrap();
            }
        };

        // A download that ran to its end leaves the folder to Seiza.
        write();
        PartialFiles::of(&manager, &["gaia-dr4.bin"]).ended();
        assert!(ours.exists());

        // A download dropped before its end removes its own file alone.
        drop(PartialFiles::of(&manager, &["gaia-dr4.bin"]));
        assert!(!ours.exists());
        assert!(other_file.exists());
        assert!(other_program.exists());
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

    /// Installs the star distances of the standard set from Seiza's public
    /// downloads. Seiza hosts that file to magnitude 13 under a name of
    /// its own beside the file to magnitude 17, and installs it under the
    /// name every reader opens. It reaches the network and writes Seiza's
    /// download cache, so it runs only when asked for:
    /// `cargo test -p psf-studio-core --all-features -- --ignored`.
    #[test]
    #[ignore = "downloads about 100 MB from Seiza's public catalogs"]
    fn the_standard_set_installs_the_smaller_star_distances_under_the_usual_name() {
        let folder = tempfile::tempdir().unwrap();
        crate::run_download::until_stopped(
            install_from(
                HostedSet::Standard,
                &[Dataset::StarDistances],
                folder.path(),
                |_| {},
                |_| {},
            ),
            || false,
        )
        .unwrap()
        .expect("not stopped")
        .expect("installed");
        let names: Vec<String> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [Dataset::StarDistances.file_name()]);
        // The file to magnitude 17 is about 2 GB.
        let bytes = std::fs::metadata(folder.path().join(&names[0]))
            .unwrap()
            .len();
        assert!((50_000_000..500_000_000).contains(&bytes), "{bytes}");
        println!("installed {} ({bytes} bytes)", names[0]);
    }
}
