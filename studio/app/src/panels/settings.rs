//! Settings: the catalogs and models Studio reads, and installing them.
//!
//! Color calibration reads Gaia's photometry, a plate solve of a stack file
//! reads the star catalog and the blind index, and the Seiza noise model,
//! Seiza sharpen model and Seiza star removal model tools each run a model
//! through ONNX Runtime. The page lists them, shows where each is on this
//! computer, and installs the ones that are missing.
//!
//! A file can come from three places, in this order of preference:
//!
//! 1. **A PSF Guard server on this computer** that Studio is connected to.
//!    Studio asks the server which folders it reads and reads the files
//!    there. Nothing is copied. Studio keeps the folders in
//!    `catalogs.json` in its settings folder, so the files are found again
//!    when the server is not running.
//! 2. **A PSF Guard server on another computer.** Studio downloads the
//!    server's copy, a file at a time, through a partial file that is
//!    renamed once it is whole. A download that broke off goes on from the
//!    bytes it has when the server answers with the range asked for.
//! 3. **Seiza's public downloads**, checked against Seiza's manifest, and
//!    for ONNX Runtime its release archive, checked against its SHA-256:
//!    the code PSF Guard's own installer runs, in `psf_studio_core`.
//!
//! Catalogs are installed into Seiza's standard folder, and the models and
//! ONNX Runtime into the noise model folder PSF Guard uses, so a PSF Guard
//! on this computer reads what Studio installed.

use super::page::{ListRow, Page};
use super::panes::{QUIET, SELECTED};
use super::servers::{self, Client, Failure, ServedFile, ServedFiles};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use psf_studio_core::calibration::{
    catalog_files, standard_catalog_folder, GaiaSource, StarDistanceFile,
};
use psf_studio_core::catalog_install::{Dataset, Dr4Deepest, Dr4Installed, Dr4Set, HostedSet};
use psf_studio_core::noise_model as model;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Set to treat every connected server as one on another computer, so a
/// download from a server on this computer can be tested: Studio then
/// reads no server's folder in place.
pub const TREAT_AS_REMOTE: &str = "PSF_STUDIO_SERVERS_ARE_REMOTE";

/// How often the page reads the disk again while it shows.
const READ_AGAIN: Duration = Duration::from_secs(2);
/// How often Studio reads the disk again while the page does not show.
const READ_AGAIN_HIDDEN: Duration = Duration::from_secs(60);
/// How many times a download from a server goes on after its connection
/// broke off, before the install fails.
const MOST_RESUMES: usize = 4;

/// One thing the page lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    GaiaDr4,
    GaiaPhotometry,
    GaiaSpectra,
    StarCatalog,
    BlindIndex,
    ObjectCatalog,
    StarDistances,
    ObjectDistances,
    NoiseModel,
    SharpenModel,
    StarlessModel,
    OnnxRuntime,
}

impl Item {
    pub const ALL: [Item; 12] = [
        Item::GaiaDr4,
        Item::GaiaPhotometry,
        Item::GaiaSpectra,
        Item::StarCatalog,
        Item::BlindIndex,
        Item::ObjectCatalog,
        Item::StarDistances,
        Item::ObjectDistances,
        Item::NoiseModel,
        Item::SharpenModel,
        Item::StarlessModel,
        Item::OnnxRuntime,
    ];

    /// The item's key: in the control commands, and for a catalog the key
    /// a PSF Guard server lists it by.
    pub fn key(self) -> &'static str {
        match self {
            Item::GaiaDr4 => "gaia_dr4",
            Item::GaiaPhotometry => "gaia_photometry",
            Item::GaiaSpectra => "gaia_spectra",
            Item::StarCatalog => "star_catalog",
            Item::BlindIndex => "blind_index",
            Item::ObjectCatalog => "object_catalog",
            Item::StarDistances => "star_distances",
            Item::ObjectDistances => "object_distances",
            Item::NoiseModel => "noise_model",
            Item::SharpenModel => "sharpen_model",
            Item::StarlessModel => "starless_model",
            Item::OnnxRuntime => "onnx_runtime",
        }
    }

    /// The Seiza model the item is, when it is one. A model's key is also
    /// the kind a PSF Guard server lists the model's files by.
    pub fn model(self) -> Option<model::Model> {
        match self {
            Item::NoiseModel => Some(model::Model::Noise),
            Item::SharpenModel => Some(model::Model::Sharpen),
            Item::StarlessModel => Some(model::Model::Starless),
            _ => None,
        }
    }

    /// The row with this key. The control socket, which is on macOS only,
    /// asks for rows by key.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Item::GaiaDr4 => "Gaia DR4 catalogs",
            Item::GaiaPhotometry => "Gaia photometry",
            Item::GaiaSpectra => "Gaia spectra",
            Item::StarCatalog => "Star catalog",
            Item::BlindIndex => "Blind index",
            Item::ObjectCatalog => "Object catalog",
            Item::StarDistances => "Star distances",
            Item::ObjectDistances => "Object distances",
            Item::NoiseModel => model::NAME,
            Item::SharpenModel => model::SHARPEN_NAME,
            Item::StarlessModel => model::STARLESS_NAME,
            Item::OnnxRuntime => "ONNX Runtime",
        }
    }

    /// What Studio does with the item.
    pub fn used_for(self) -> &'static str {
        match self {
            Item::GaiaDr4 => {
                "Star positions, colors and distances from Gaia DR4, in two sizes. Studio plate solves and color calibrates your pictures with them, and places stars by their distances in a depth mask and a fly-through video. The smaller set holds stars to magnitude 13 and the bigger set to magnitude 17. A narrow field holds few bright stars, so it needs the bigger set."
            }
            Item::GaiaPhotometry => {
                "Color calibration compares your stars with colors measured by Gaia."
            }
            Item::GaiaSpectra => {
                "Optional Gaia DR3 spectra for stars down to magnitude 13. With filter and sensor curves, Studio can predict star colors from measured spectra. Without spectra, it uses a black-body model."
            }
            Item::StarCatalog => {
                "Studio uses these star positions to plate solve your stacks. Color calibration needs that solution."
            }
            Item::BlindIndex => {
                "Use the blind index to plate solve stacks with no sky position in the header."
            }
            Item::ObjectCatalog => {
                "The galaxies, nebulae and clusters in your picture. Studio masks them, and keeps them out of a background extraction."
            }
            Item::StarDistances => {
                "The distances Gaia measured for stars. A fly-through video moves each star by its distance, and a depth mask finds dust clouds in front of a nebula and behind it."
            }
            Item::ObjectDistances => {
                "The distances of catalogued nebulae. A fly-through video and a depth mask use them to find nebulae nearer or farther than a picture's main nebula. They need the Object catalog."
            }
            Item::NoiseModel => "Reduces noise in a channel stack.",
            Item::SharpenModel => {
                "Sharpens stars and fine detail in a channel stack."
            }
            Item::StarlessModel => {
                "Removes the stars from a channel stack before the stretch and keeps them as an image of their own. It takes out the stars the Star catalog lists, so it needs the Star catalog. With the Object catalog it leaves a galaxy's bright knots in place."
            }
            Item::OnnxRuntime => "Runs the Seiza models.",
        }
    }

    /// The catalog's place in [`catalog_files`]' list.
    fn catalog(self) -> Option<usize> {
        match self {
            Item::GaiaPhotometry => Some(0),
            Item::StarCatalog => Some(1),
            Item::BlindIndex => Some(2),
            Item::GaiaSpectra => Some(3),
            Item::ObjectCatalog => Some(4),
            Item::StarDistances => Some(5),
            Item::ObjectDistances => Some(6),
            Item::GaiaDr4
            | Item::NoiseModel
            | Item::SharpenModel
            | Item::StarlessModel
            | Item::OnnxRuntime => None,
        }
    }

    /// Whether the catalog comes with the Gaia DR4 catalogs. Seiza reads
    /// a set's files together, so the row's own install is the Gaia DR3
    /// file, which Seiza reads from the catalog folder after a set.
    pub fn in_gaia_dr4(self) -> bool {
        matches!(
            self,
            Item::GaiaPhotometry | Item::StarCatalog | Item::BlindIndex | Item::StarDistances
        )
    }

    /// Whether the row is of several things, for a sentence about it.
    fn plural(self) -> bool {
        self == Item::GaiaDr4
    }

    /// What the row's own install downloads from Seiza's public
    /// catalogs: the Gaia DR3 file for a catalog that comes with the Gaia
    /// DR4 catalogs ([`Self::in_gaia_dr4`]). None for the Gaia DR4
    /// catalogs row, which installs a set ([`Dr4Set`]).
    fn datasets(self) -> &'static [Dataset] {
        match self {
            Item::GaiaPhotometry => &[Dataset::GaiaPhotometry],
            Item::GaiaSpectra => &[Dataset::GaiaSpectra],
            Item::StarCatalog => &[Dataset::StarsDeepGaia17],
            Item::BlindIndex => &[Dataset::BlindGaia16],
            Item::ObjectCatalog => &[Dataset::Objects],
            Item::StarDistances => &[Dataset::StarDistances],
            Item::ObjectDistances => &[Dataset::ObjectDistances],
            _ => &[],
        }
    }

    /// Which of Seiza's hosted catalog sets the row's own install reads.
    /// Seiza hosts `star-distances.bin` in each set, so the Gaia DR3 file
    /// is asked of the Gaia DR3 set.
    fn hosted_set(self) -> HostedSet {
        if self.in_gaia_dr4() {
            HostedSet::GaiaDr3
        } else {
            HostedSet::Standard
        }
    }

    /// What the Gaia DR3 file of the row's own install holds, for a
    /// catalog that comes with the Gaia DR4 catalogs.
    fn dr3_words(self) -> Option<&'static str> {
        match self {
            Item::GaiaPhotometry => Some("Gaia DR3 to magnitude 15"),
            Item::StarCatalog => Some("Gaia DR3 to magnitude 17"),
            Item::BlindIndex => Some("Gaia DR3"),
            Item::StarDistances => Some("Gaia DR3 stars to magnitude 16"),
            _ => None,
        }
    }

    /// About how much the row's own install downloads. ONNX Runtime's
    /// archive differs by computer, so its row gives no size until the
    /// download starts.
    fn public_size(self) -> &'static str {
        match self {
            Item::GaiaPhotometry => "480 MB",
            Item::GaiaSpectra => "720 MB",
            Item::StarCatalog => "1.5 GB",
            Item::BlindIndex => "1.6 GB",
            Item::StarDistances => "1 GB",
            Item::ObjectCatalog => "240 MB",
            Item::ObjectDistances => "10 MB",
            Item::NoiseModel => "560 MB",
            Item::SharpenModel => "1 GB",
            Item::StarlessModel => "60 MB",
            _ => "",
        }
    }
}

/// The Gaia DR4 set Seiza reads from where `standard` looks: the catalog
/// folder, or the one folder `standard` is.
pub fn gaia_dr4_installed(standard: &GaiaSource) -> Option<Dr4Installed> {
    match standard {
        GaiaSource::Standard => Dr4Installed::in_folder(
            &standard_catalog_folder(),
            psf_studio_core::catalog_install::one_catalog_folder(),
        ),
        GaiaSource::At(folder) => Dr4Installed::in_folder(folder, true),
    }
}

/// Where the Gaia DR4 star catalog to magnitude 20 is, with its bytes,
/// when Seiza reads it from where `standard` looks.
pub fn gaia_dr4_deepest(standard: &GaiaSource) -> Option<(PathBuf, u64)> {
    match standard {
        GaiaSource::Standard => Dr4Deepest::in_folder(
            &standard_catalog_folder(),
            psf_studio_core::catalog_install::one_catalog_folder(),
        ),
        GaiaSource::At(folder) => Dr4Deepest::in_folder(folder, true),
    }
}

/// What the Gaia DR4 catalogs row shows as installed: the set, the star
/// catalog to magnitude 20, or both.
fn gaia_dr4_row_words(set: Option<&Dr4Installed>, deepest: bool) -> String {
    let deepest_words = format!("the star catalog to magnitude {}", Dr4Deepest::FAINTEST);
    match (set, deepest) {
        (Some(set), true) => format!("{}, and {deepest_words}", dr4_words(set)),
        (Some(set), false) => dr4_words(set),
        (None, _) => format!("No set. Only {deepest_words}"),
    }
}

/// A file of a Gaia DR4 set, as a sentence names it, with about how much
/// the bigger set's file is.
fn dr4_file_words(dataset: Dataset) -> (&'static str, &'static str) {
    match dataset {
        Dataset::GaiaProperMotions => ("the stars' proper motions", "630 MB"),
        Dataset::StarDistances => ("the star distances", "2 GB"),
        Dataset::GaiaDr4 => ("Gaia photometry", "11.6 GB"),
        Dataset::StarsGaia => ("the star catalog", "1.6 GB"),
        _ => ("the blind index", "1.5 GB"),
    }
}

/// `words` as a list in a sentence: `a`, `a and b`, `a, b and c`.
fn listed(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What an installed Gaia DR4 set holds, for its row.
fn dr4_words(installed: &Dr4Installed) -> String {
    let mut words = format!("Stars to magnitude {}", installed.set.faintest());
    if !installed.missing.is_empty() {
        let missing: Vec<&str> = installed
            .missing
            .iter()
            .map(|dataset| dr4_file_words(*dataset).0)
            .collect();
        words.push_str(&format!(", without {}", listed(&missing)));
    }
    words
}

/// The Gaia DR4 set whose folder the catalog file at `path` is in, where
/// `standard` looks. In one catalog folder that holds a set among other
/// files, the set is the one installed there.
fn set_of(path: &Path, standard: &GaiaSource) -> Option<Dr4Set> {
    let folder = path.parent()?;
    let own_folders = *standard == GaiaSource::Standard
        && !psf_studio_core::catalog_install::one_catalog_folder();
    if own_folders {
        let root = standard_catalog_folder();
        return Dr4Set::ALL
            .into_iter()
            .find(|set| set.folder(&root, false) == folder);
    }
    let installed = gaia_dr4_installed(standard)?;
    let of_set = installed
        .set
        .files()
        .iter()
        .any(|dataset| path.file_name() == Some(dataset.file_name().as_ref()));
    (installed.folder == folder && of_set).then_some(installed.set)
}

/// The Gaia release and depth of the catalog file at `path`, for its row:
/// from the Gaia DR4 set the file is in, else from the name Seiza gives a
/// file of one release and depth.
fn catalog_words(path: &Path, standard: &GaiaSource) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if let Some(set) = set_of(path, standard) {
        return Some(format!("Gaia DR4 to magnitude {}", set.faintest()));
    }
    Some(
        match name {
            "stars-deep-gaia17.bin" => "Gaia DR3 to magnitude 17",
            "stars-deep-gaia20.bin" => "Gaia DR3 to magnitude 20",
            "stars-deep-dr4-gaia20.bin" => "Gaia DR4 to magnitude 20",
            "stars-gaia-photometry.bin" => "Gaia DR3 to magnitude 15",
            "stars-gaia-spectra.bin" => "Gaia DR3 to magnitude 13",
            "blind-gaia16.idx" => "Gaia DR3",
            "blind-gaia13.idx" => "Gaia DR4 to magnitude 13",
            "blind-gaia17.idx" => "Gaia DR4 to magnitude 17",
            "gaia-dr4.bin" => "Gaia DR4",
            _ => return None,
        }
        .to_string(),
    )
}

/// The faintest magnitude of the Gaia DR3 star catalog at `path`, when the
/// file is one: a plate solve with it reads fainter stars than the smaller
/// Gaia DR4 set holds.
fn deep_dr3_magnitude(path: &Path) -> Option<u8> {
    match path.file_name()?.to_str()? {
        "stars-deep-gaia17.bin" => Some(17),
        "stars-deep-gaia20.bin" => Some(20),
        _ => None,
    }
}

/// A size in words, in the decimal units a file listing uses.
pub fn size_words(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.0} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

/// What Studio remembers, in `catalogs.json` in its settings folder: the
/// folders of a PSF Guard server on this computer, which Studio reads in
/// place.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The folder the server keeps its catalogs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_folder: Option<PathBuf>,
    /// The folder the server keeps its noise model, its sharpen model and
    /// ONNX Runtime in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_model_folder: Option<PathBuf>,
    /// The server the folders came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
}

impl Kept {
    pub fn path() -> PathBuf {
        servers::settings_folder().join("catalogs.json")
    }

    /// What `path` holds; nothing when there is no file or it cannot be
    /// read.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the file beside `path` and renames it over.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let temporary = path.with_extension("json.saving");
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, path))
            .map_err(|error| error.to_string())
    }

    /// The folders Studio reads now: the ones the file holds, or none
    /// while [`TREAT_AS_REMOTE`] is set.
    pub fn in_use() -> Self {
        if treats_servers_as_remote() {
            Self::default()
        } else {
            Self::load(&Self::path())
        }
    }
}

fn treats_servers_as_remote() -> bool {
    std::env::var_os(TREAT_AS_REMOTE).is_some_and(|value| !value.is_empty())
}

/// Where the catalog at `index` of [`catalog_files`]' list is read from:
/// `standard` when it has the catalog, else the folder of the server on
/// this computer when that has it. With the catalog in neither, the answer
/// is `standard`, so the reason a person reads names the folder an install
/// goes to.
pub fn catalog_source(index: usize, standard: &GaiaSource, kept: &Kept) -> GaiaSource {
    let has = |source: &GaiaSource| {
        catalog_files(source)
            .get(index)
            .is_some_and(|catalog| catalog.path.is_some())
    };
    if has(standard) {
        return standard.clone();
    }
    match &kept.catalog_folder {
        Some(folder) if has(&GaiaSource::At(folder.clone())) => GaiaSource::At(folder.clone()),
        _ => standard.clone(),
    }
}

/// Where color calibration reads Gaia's photometry.
pub(super) fn photometry_source() -> GaiaSource {
    catalog_source(0, &GaiaSource::Standard, &Kept::in_use())
}

/// Where color calibration reads Gaia's spectra: this computer's catalogs,
/// or a PSF Guard server's on this computer when only it has them.
pub(super) fn spectra_source() -> GaiaSource {
    catalog_source(3, &GaiaSource::Standard, &Kept::in_use())
}

/// Where the objects on a picture are read from.
pub(super) fn object_source() -> GaiaSource {
    catalog_source(4, &GaiaSource::Standard, &Kept::in_use())
}

/// Whether the star catalog a plate solve reads is on this computer.
pub(super) fn star_catalog_installed() -> bool {
    let source = catalog_source(1, &GaiaSource::Standard, &Kept::in_use());
    catalog_files(&source)
        .get(1)
        .is_some_and(|catalog| catalog.path.is_some())
}

/// Where the distances of the catalog's objects are read from.
pub(super) fn object_distance_source() -> GaiaSource {
    catalog_source(6, &GaiaSource::Standard, &Kept::in_use())
}

/// Where the distances Gaia measured for the stars are read from.
pub(super) fn star_distance_source() -> GaiaSource {
    catalog_source(5, &GaiaSource::Standard, &Kept::in_use())
}

/// The folder a plate solve reads the star catalog and the blind index
/// from, or `None` for Seiza's standard places.
pub(super) fn solve_folder() -> Option<PathBuf> {
    match catalog_source(1, &GaiaSource::Standard, &Kept::in_use()) {
        GaiaSource::At(folder) => Some(folder),
        GaiaSource::Standard => None,
    }
}

/// Studio's own noise model folders: where it installs the models and ONNX
/// Runtime, which is the folder PSF Guard on this computer uses.
fn own_noise_config() -> model::Config {
    let mut config =
        model::Config::new(None, true).with_both_engines(super::model_settings::both_engines());
    config.program = "PSF Studio".to_string();
    config.onnxruntime = std::env::current_exe()
        .ok()
        .and_then(|program| runtime_in_app(&program));
    config
}

/// ONNX Runtime's library inside the app that `program` is the program of,
/// when the app has one: `Contents/Frameworks` beside `Contents/MacOS`.
/// PSF Studio.app for macOS carries the library, signed as the app is.
/// macOS does not let an app signed for the hardened runtime load a
/// library that someone else signed, which the library a person downloads
/// is.
pub fn runtime_in_app(program: &Path) -> Option<PathBuf> {
    let library = program
        .parent()?
        .parent()?
        .join("Frameworks")
        .join(model::LIBRARY_FILE);
    library.is_file().then_some(library)
}

/// What Settings shows for the ONNX Runtime inside the app.
const IN_APP: &str = "Inside PSF Studio";

/// The models' folders as Studio reads them: `own`, with a model or the
/// ONNX Runtime of the server on this computer where `own` has none. Each
/// model is looked for on its own, so Studio's noise model and the
/// server's sharpen model are both read.
pub fn noise_config_from(own: model::Config, server: Option<&Path>) -> model::Config {
    let mut config = own;
    let Some(server) = server.filter(|folder| *folder != config.folder && folder.is_dir()) else {
        return config;
    };
    let mut at_server = config.clone();
    at_server.folder = server.to_path_buf();
    config.more_models = Some(at_server.models());
    let runtime_in = |folder: &Path| model::current_folder(folder).filter(|found| found.is_dir());
    if config.onnxruntime.is_none() && runtime_in(&config.folder).is_none() {
        config.onnxruntime = runtime_in(server);
    }
    config
}

/// The models' folders as Studio reads them now.
pub(super) fn noise_config() -> model::Config {
    noise_config_from(
        own_noise_config(),
        Kept::in_use().noise_model_folder.as_deref(),
    )
}

/// The bytes of every file under `folder`.
fn folder_bytes(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(file) if file.is_dir() => folder_bytes(&entry.path()),
            Ok(file) => file.len(),
            Err(_) => 0,
        })
        .sum()
}

/// An item that is on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub bytes: Option<u64>,
    /// Whether it is read in the folder of a PSF Guard server on this
    /// computer, in place of a copy of Studio's own.
    pub from_server: bool,
    /// The model's name, ONNX Runtime's version, or what a catalog holds.
    pub detail: Option<String>,
}

/// Where `item` is on this computer, if it is. `standard` is where
/// catalogs are installed and `own` where the models and ONNX Runtime are.
pub fn found_in(
    item: Item,
    standard: &GaiaSource,
    own: &model::Config,
    kept: &Kept,
) -> Option<Found> {
    if item == Item::GaiaDr4 {
        let set = gaia_dr4_installed(standard);
        let deepest = gaia_dr4_deepest(standard);
        if set.is_none() && deepest.is_none() {
            return None;
        }
        let bytes = set.as_ref().map_or(0, |set| set.bytes)
            + deepest.as_ref().map_or(0, |(_, bytes)| *bytes);
        return Some(Found {
            bytes: Some(bytes),
            from_server: false,
            detail: Some(gaia_dr4_row_words(set.as_ref(), deepest.is_some())),
            path: set
                .map(|set| set.folder)
                .or(deepest.map(|(folder, _)| folder))?,
        });
    }
    if let Some(index) = item.catalog() {
        let source = catalog_source(index, standard, kept);
        let catalog = catalog_files(&source).into_iter().nth(index)?;
        let path = catalog.path?;
        // A star distance file records its release and depth; the others
        // are known by their set or their name.
        let detail = if item == Item::StarDistances {
            StarDistanceFile::read(&path).map(|file| file.words())
        } else {
            catalog_words(&path, standard)
        };
        // Color calibration reads Gaia DR3 photometry beside a Gaia DR4
        // catalog, and measures a picture against the one that gives it
        // the faintest stars.
        let beside = (item == Item::GaiaPhotometry)
            .then(|| standard.gaia_files().ok()?.dr3)
            .flatten()
            .and_then(|dr3| catalog_words(&dr3, standard));
        let detail = match (detail, beside) {
            (Some(detail), Some(beside)) => Some(format!("{detail}, and {beside}")),
            (detail, _) => detail,
        };
        return Some(Found {
            bytes: catalog.bytes,
            from_server: source != *standard,
            detail,
            path,
        });
    }
    let config = noise_config_from(own.clone(), kept.noise_model_folder.as_deref());
    let in_server = |path: &Path| {
        kept.noise_model_folder
            .as_deref()
            .is_some_and(|server| server != own.folder && path.starts_with(server))
    };
    if let Some(model) = item.model() {
        let bundle = config.bundle(model).ok()?;
        let (name, path) = (bundle.card().name.clone(), bundle.root().to_path_buf());
        return Some(Found {
            bytes: Some(folder_bytes(&path)),
            from_server: in_server(&path),
            path,
            detail: Some(name),
        });
    }
    let library = config.library().ok()?;
    let folder = library.parent()?.to_path_buf();
    let version = folder
        .parent()
        .and_then(model::installed_version)
        .map(|version| format!("ONNX Runtime {version}"))
        .or_else(|| (own.onnxruntime.as_ref() == Some(&library)).then(|| IN_APP.to_string()));
    Some(Found {
        bytes: Some(folder_bytes(&folder)),
        from_server: in_server(&library),
        path: library,
        detail: version,
    })
}

/// What one connected server has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerFiles {
    pub address: String,
    /// Whether the server's folders are on this computer and read in
    /// place.
    pub local: bool,
    pub files: ServedFiles,
}

/// Whether a server at `address` that lists `files` keeps them in folders
/// this computer reads: its address is this computer's, and a file it
/// lists is on this disk where the server says, with the size it says. An
/// address of this computer that forwards to another one fails the second
/// test.
pub fn reads_in_place(address: &str, files: &ServedFiles) -> bool {
    if treats_servers_as_remote() || !servers::on_this_computer(address) {
        return false;
    }
    let same = |path: PathBuf, bytes: u64| {
        std::fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() == bytes)
    };
    files.files.iter().any(|file| match file.kind.as_str() {
        "catalog" => files
            .catalog_folder
            .as_ref()
            .is_some_and(|folder| same(folder.join(&file.name), file.bytes)),
        "noise_model" | "sharpen_model" => {
            files.noise_model_folder.as_ref().is_some_and(|folder| {
                plain_parts(&file.name).is_some_and(|parts| {
                    same(
                        parts
                            .iter()
                            .fold(folder.join("models"), |at, part| at.join(part)),
                        file.bytes,
                    )
                })
            })
        }
        _ => false,
    })
}

/// What `kept` becomes once `servers` have answered: the folders of the
/// first server on this computer, when it has any. With no such server,
/// `kept` stays as it is, so the folders are read while the server is not
/// running.
pub fn adopted(kept: &Kept, servers: &[ServerFiles]) -> Kept {
    let Some(server) = servers.iter().find(|server| server.local) else {
        return kept.clone();
    };
    let there = |folder: &Option<PathBuf>| folder.clone().filter(|folder| folder.is_dir());
    Kept {
        catalog_folder: there(&server.files.catalog_folder),
        noise_model_folder: there(&server.files.noise_model_folder),
        server: Some(server.address.clone()),
    }
}

/// The parts of a name a server gave, when each is a plain file or folder
/// name: none empty, hidden, `..`, or with a separator in it. Studio
/// writes a downloaded file under a name only when this passes.
fn plain_parts(name: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = name.split('/').collect();
    parts
        .iter()
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':', '\0']))
        .then_some(parts)
}

/// Where an install's files come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A connected PSF Guard server's copy, downloaded.
    Server {
        address: String,
        files: Vec<ServedFile>,
    },
    /// Seiza's public downloads; for ONNX Runtime, its release archive.
    Public,
    /// One of the Gaia DR4 sets, from Seiza's public downloads.
    GaiaDr4(Dr4Set),
    /// The Gaia DR4 star catalog to magnitude 20 with its blind index,
    /// from Seiza's public downloads.
    GaiaDr4Deepest,
}

/// One way to install an item: a button, and what it would download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub source: Source,
    /// The button's label.
    pub label: String,
    /// What the button downloads, from where.
    pub note: String,
    /// The bytes it downloads, when they are known exactly.
    pub bytes: Option<u64>,
}

/// A server's address without its scheme, for a button.
fn host_of(address: &str) -> &str {
    address.split_once("://").map_or(address, |(_, host)| host)
}

/// The ways to install `item`, the preferred one first: each connected
/// server that has it, then the public download. `runtime_release` is
/// whether ONNX Runtime publishes an archive for this computer.
pub fn offers(item: Item, servers: &[ServerFiles], runtime_release: bool) -> Vec<Offer> {
    let mut offers: Vec<Offer> = servers
        .iter()
        .filter_map(|server| {
            let files: Vec<ServedFile> = server
                .files
                .files
                .iter()
                .filter(|file| match item {
                    // A server lists a model's files under the item's key.
                    Item::NoiseModel | Item::SharpenModel | Item::StarlessModel => {
                        file.kind == item.key()
                    }
                    // ONNX Runtime is built for one kind of computer, so a
                    // server's copy is not offered.
                    Item::OnnxRuntime => false,
                    _ => file.kind == "catalog" && file.key == item.key(),
                })
                .filter(|file| plain_parts(&file.name).is_some())
                .cloned()
                .collect();
            if files.is_empty() {
                return None;
            }
            let bytes = files.iter().map(|file| file.bytes).sum();
            Some(Offer {
                label: format!("Download from {}", host_of(&server.address)),
                note: format!(
                    "{} from the PSF Guard server {}",
                    size_words(bytes),
                    server.address
                ),
                bytes: Some(bytes),
                source: Source::Server {
                    address: server.address.clone(),
                    files,
                },
            })
        })
        .collect();
    let public = match item {
        // A Gaia DR4 set is offered by [`gaia_dr4_offers`].
        Item::GaiaDr4 => None,
        Item::OnnxRuntime if !runtime_release => None,
        Item::OnnxRuntime => Some(format!(
            "ONNX Runtime {} for this computer, from its release, checked against its SHA-256",
            model::install::ONNXRUNTIME_VERSION
        )),
        Item::NoiseModel | Item::SharpenModel | Item::StarlessModel => Some(format!(
            "The latest {} Seiza publishes, about {}, checked against Seiza's manifest",
            item.model().map_or("model", model::Model::noun),
            item.public_size()
        )),
        _ => Some(match item.dr3_words() {
            // The Gaia DR4 catalogs row installs the newer catalog.
            Some(holds) => format!(
                "{holds}: about {} from Seiza's downloads, checked against Seiza's manifest. Studio reads a Gaia DR4 set first when one is installed.",
                item.public_size()
            ),
            None => format!(
                "About {} from Seiza's downloads, checked against Seiza's manifest",
                item.public_size()
            ),
        }),
    };
    if let Some(note) = public {
        offers.push(Offer {
            source: Source::Public,
            label: if item.in_gaia_dr4() {
                "Install Gaia DR3"
            } else {
                "Install"
            }
            .to_string(),
            note,
            bytes: None,
        });
    }
    offers
}

/// The name of the star catalog to magnitude 20 in a control command,
/// beside the sets' names ([`Dr4Set::key`]).
const DEEPEST_KEY: &str = "deepest";

/// The Gaia DR4 star catalog to magnitude 20, offered in the Gaia DR4
/// catalogs row after the sets while it is not installed.
pub fn gaia_dr4_deepest_offer(installed: bool) -> Option<Offer> {
    (!installed).then(|| Offer {
        source: Source::GaiaDr4Deepest,
        label: format!("Install stars to magnitude {}", Dr4Deepest::FAINTEST),
        note: format!(
            "The star catalog to magnitude {} for the whole sky, with its blind index: about {} from Seiza's downloads, checked against Seiza's manifest. Studio plate solves with it. It holds no star colors or distances, so install a set as well.",
            Dr4Deepest::FAINTEST,
            Dr4Deepest::SIZE_WORDS
        ),
        bytes: None,
    })
}

/// Gaia DR3 photometry, offered beside the Gaia photometry of the smaller
/// Gaia DR4 set at `found`, when no Gaia DR3 photometry is installed.
/// Color calibration measures against stars three magnitudes brighter
/// than a Gaia DR4 catalog's faintest, magnitude 10 for the smaller set,
/// and to magnitude 13 with Gaia DR3 photometry, so a picture has more
/// stars to measure with both installed.
pub fn dr3_photometry_offer(found: &Found, standard: &GaiaSource) -> Option<Offer> {
    let of_smaller_set = set_of(&found.path, standard) == Some(Dr4Set::Smaller);
    let has_dr3 = standard.gaia_files().is_ok_and(|files| files.dr3.is_some());
    (of_smaller_set && !found.from_server && !has_dr3).then(|| Offer {
        source: Source::Public,
        label: "Install Gaia DR3".to_string(),
        note: format!(
            "Gaia DR3 to magnitude 15: about {} from Seiza's downloads, checked against Seiza's manifest. Color calibration measures stars to magnitude 13 with it, and to magnitude 10 with the smaller Gaia DR4 set.",
            Item::GaiaPhotometry.public_size()
        ),
        bytes: None,
    })
}

/// The Gaia DR4 sets to install, the one Studio prefers first, given the
/// set `installed` now: both sets when there is none, the bigger set when
/// the smaller is there, and the rest of the bigger set when some of its
/// files are not there. `deep_dr3` is the magnitude the Gaia DR3 star
/// catalog in use reaches, when one is: Seiza reads a Gaia DR4 set first,
/// so the smaller set would give a plate solve fewer stars.
pub fn gaia_dr4_offers(installed: Option<&Dr4Installed>, deep_dr3: Option<u8>) -> Vec<Offer> {
    let from = "from Seiza's downloads, checked against Seiza's manifest";
    let whole = |set: Dr4Set| {
        let mut note = format!(
            "Stars to magnitude {}: about {} {from}.",
            set.faintest(),
            set.size_words()
        );
        match (set, deep_dr3) {
            (Dr4Set::Smaller, Some(reaches)) => note.push_str(&format!(
                " Studio would plate solve with it in place of the Gaia DR3 star catalog in use now, which reaches magnitude {reaches}."
            )),
            (Dr4Set::Smaller, None) => {}
            (Dr4Set::Bigger, _) => note.push_str(
                " Studio installs the star catalog and the blind index first, then the star distances, then Gaia photometry.",
            ),
        }
        Offer {
            source: Source::GaiaDr4(set),
            label: format!("Install {} set", set.key()),
            note,
            bytes: None,
        }
    };
    match installed {
        None if deep_dr3.is_some() => vec![whole(Dr4Set::Bigger), whole(Dr4Set::Smaller)],
        None => vec![whole(Dr4Set::Smaller), whole(Dr4Set::Bigger)],
        Some(found) if found.set == Dr4Set::Smaller => vec![whole(Dr4Set::Bigger)],
        Some(found) if found.missing.is_empty() => Vec::new(),
        Some(found) => {
            let files: Vec<String> = found
                .missing
                .iter()
                .map(|dataset| {
                    let (name, size) = dr4_file_words(*dataset);
                    format!("{name} ({size})")
                })
                .collect();
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            vec![Offer {
                source: Source::GaiaDr4(Dr4Set::Bigger),
                label: "Install the rest".to_string(),
                note: format!(
                    "The files of the bigger set that are not installed, {from}: {}.",
                    listed(&files)
                ),
                bytes: None,
            }]
        }
    }
}

/// How an install ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// Installed, with what to tell the person.
    Done(String),
    /// A person stopped it.
    Stopped,
    Failed(String),
}

/// An install under way, as its thread reports it.
#[derive(Debug, Default)]
pub struct Progress {
    line: String,
    /// The bytes downloaded and the bytes in all, when they are known.
    bytes: Option<(u64, u64)>,
    stopped: bool,
    end: Option<End>,
}

type Shared = Arc<Mutex<Progress>>;

fn report(shared: &Shared, line: &str, bytes: Option<(u64, u64)>) {
    let mut progress = shared.lock().expect("install progress");
    progress.line = line.to_string();
    progress.bytes = bytes;
}

fn is_stopped(shared: &Shared) -> bool {
    shared.lock().map_or(true, |progress| progress.stopped)
}

/// The partial file of a download of `file` into `folder` under `name`.
/// The size and the time the server gave are in its name, so a partial
/// file of an older copy is never gone on from.
fn partial_path(folder: &Path, name: &str, file: &ServedFile) -> PathBuf {
    folder.join(format!(".{name}.{}-{}.part", file.bytes, file.modified))
}

/// Removes the partial files of other copies of `name` in `folder`.
fn remove_other_partials(folder: &Path, name: &str, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let start = format!(".{name}.");
    for entry in entries.flatten() {
        let path = entry.path();
        let other = entry.file_name().to_string_lossy().into_owned();
        if other.starts_with(&start) && other.ends_with(".part") && path != keep {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Downloads one of a server's files to `path`, going on after a broken
/// connection up to [`MOST_RESUMES`] times. `before` is the bytes of the
/// install's earlier files and `total` the bytes of all of them, for the
/// progress line. `Ok(false)` when a person stopped it; the partial file
/// is removed then, and kept after a failure for the next try.
fn download_one(
    client: &Client,
    file: &ServedFile,
    partial: &Path,
    path: &Path,
    (before, total): (u64, u64),
    shared: &Shared,
) -> Result<bool, String> {
    let line = format!("Downloading {}…", file.name);
    let mut resumes = 0;
    loop {
        let at = std::cell::Cell::new(0_u64);
        let outcome = client.download_served_file(file, partial, path, &|bytes| {
            at.set(bytes);
            report(shared, &line, Some((before + bytes, total)));
            !is_stopped(shared)
        });
        match outcome {
            Ok(true) => return Ok(true),
            Ok(false) => {
                let _ = std::fs::remove_file(partial);
                return Ok(false);
            }
            Err(Failure::Unreachable(_)) if is_stopped(shared) => {
                let _ = std::fs::remove_file(partial);
                return Ok(false);
            }
            // A connection that broke off after sending something is gone
            // on from where it stopped.
            Err(Failure::Unreachable(_)) if at.get() > 0 && resumes < MOST_RESUMES => {
                resumes += 1;
                report(
                    shared,
                    &format!("The connection broke off. Going on with {}…", file.name),
                    Some((before + at.get(), total)),
                );
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(failure) => return Err(failure.to_string()),
        }
    }
}

/// Downloads a catalog from a server into `folder`.
fn catalog_from_server(
    client: &Client,
    file: &ServedFile,
    folder: &Path,
    shared: &Shared,
) -> Result<End, String> {
    let name = plain_parts(&file.name)
        .filter(|parts| parts.len() == 1)
        .map(|parts| parts[0])
        .ok_or_else(|| {
            format!(
                "The server gave a file name Studio does not write: {}",
                file.name
            )
        })?;
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("{} could not be made: {error}", folder.display()))?;
    let partial = partial_path(folder, name, file);
    remove_other_partials(folder, name, &partial);
    let path = folder.join(name);
    if !download_one(client, file, &partial, &path, (0, file.bytes), shared)? {
        return Ok(End::Stopped);
    }
    Ok(End::Done(format!(
        "Installed in {} ({}).",
        path.display(),
        size_words(file.bytes)
    )))
}

/// Downloads a server's copy of a model into `models`, Studio's own models
/// folder. The files are gathered in a folder beside the models and moved
/// into place once every one is whole, so a model is never half there.
/// `noun` is the model in the progress line: "noise model". Each model
/// gathers in a folder of its own, so the two can download at once.
fn model_from_server(
    client: &Client,
    files: &[ServedFile],
    models: &Path,
    noun: &str,
    shared: &Shared,
) -> Result<End, String> {
    let staging = models.join(format!(".incoming-{}", noun.replace(' ', "-")));
    let total: u64 = files.iter().map(|file| file.bytes).sum();
    let mut before = 0;
    let mut names: Vec<String> = Vec::new();
    for file in files {
        let parts = plain_parts(&file.name)
            .filter(|parts| parts.len() >= 2)
            .ok_or_else(|| {
                format!(
                    "The server gave a file name Studio does not write: {}",
                    file.name
                )
            })?;
        if !names.iter().any(|name| name == parts[0]) {
            names.push(parts[0].to_string());
        }
        let path = parts.iter().fold(staging.clone(), |at, part| at.join(part));
        let folder = path.parent().unwrap_or(&staging).to_path_buf();
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("{} could not be made: {error}", folder.display()))?;
        let whole = std::fs::metadata(&path).is_ok_and(|kept| kept.len() == file.bytes);
        if !whole {
            let name = parts[parts.len() - 1];
            let partial = partial_path(&folder, name, file);
            remove_other_partials(&folder, name, &partial);
            if !download_one(client, file, &partial, &path, (before, total), shared)? {
                let _ = std::fs::remove_dir_all(&staging);
                return Ok(End::Stopped);
            }
        }
        before += file.bytes;
    }
    report(shared, &format!("Installing the {noun}…"), None);
    for name in &names {
        let (from, to) = (staging.join(name), models.join(name));
        if to.exists() {
            std::fs::remove_dir_all(&to)
                .map_err(|error| format!("{} could not be replaced: {error}", to.display()))?;
        }
        std::fs::rename(&from, &to)
            .map_err(|error| format!("{} could not be written: {error}", to.display()))?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    Ok(End::Done(format!(
        "Installed {} in {} ({}).",
        names.join(" and "),
        models.display(),
        size_words(total)
    )))
}

/// Installs `item` from Seiza's public downloads, with the code PSF
/// Guard's installer runs.
fn public_install(item: Item, shared: &Shared) -> Result<End, String> {
    use psf_studio_core::run_download::until_stopped;
    let stopped = || is_stopped(shared);
    let step = |step: model::install::Step| {
        report(shared, &step.message, step.bytes_done.zip(step.bytes_total))
    };
    let config = own_noise_config();
    match item {
        Item::OnnxRuntime => {
            let done = until_stopped(
                model::install::download_runtime(&config, false, &step),
                stopped,
            )?;
            let Some(done) = done else {
                return Ok(End::Stopped);
            };
            let installed = done?;
            Ok(End::Done(format!(
                "Installed ONNX Runtime {} at {}.",
                model::install::ONNXRUNTIME_VERSION,
                installed.library.display()
            )))
        }
        Item::NoiseModel | Item::SharpenModel | Item::StarlessModel => {
            let wanted = item.model().expect("the item is a model");
            let done = until_stopped(
                model::install::download_model(&config, wanted, &step),
                stopped,
            )?;
            let Some(done) = done else {
                return Ok(End::Stopped);
            };
            Ok(End::Done(format!(
                "Installed {} in {}.",
                done?,
                config.models().display()
            )))
        }
        _ => {
            let folder = standard_catalog_folder();
            let heard = |shared: &Shared| {
                let shared = shared.clone();
                move |event| {
                    if let Some((line, bytes)) =
                        psf_studio_core::catalog_install::progress_of(&event)
                    {
                        report(&shared, &line, bytes);
                    }
                }
            };
            let done = until_stopped(
                psf_studio_core::catalog_install::install_from(
                    item.hosted_set(),
                    item.datasets(),
                    &folder,
                    heard(shared),
                    heard(shared),
                ),
                stopped,
            )?;
            let Some(done) = done else {
                return Ok(End::Stopped);
            };
            Ok(End::Done(format!(
                "Installed in {} from Seiza's catalogs {}.",
                folder.display(),
                done?
            )))
        }
    }
}

/// Installs the Gaia DR4 set `set` from Seiza's public downloads, in the
/// folder Seiza reads that set from.
fn gaia_dr4_install(set: Dr4Set, shared: &Shared) -> Result<End, String> {
    use psf_studio_core::catalog_install::{install_dr4_set, one_catalog_folder, progress_of};
    let folder = set.folder(&standard_catalog_folder(), one_catalog_folder());
    let heard = |shared: &Shared| {
        let shared = shared.clone();
        move |event| {
            if let Some((line, bytes)) = progress_of(&event) {
                report(&shared, &line, bytes);
            }
        }
    };
    let done = psf_studio_core::run_download::until_stopped(
        install_dr4_set(set, &folder, heard(shared), heard(shared)),
        || is_stopped(shared),
    )?;
    let Some(done) = done else {
        return Ok(End::Stopped);
    };
    Ok(End::Done(format!(
        "Installed Gaia DR4 stars to magnitude {} in {} from Seiza's catalogs {}.",
        set.faintest(),
        folder.display(),
        done?
    )))
}

/// Installs the Gaia DR4 star catalog to magnitude 20 and its blind index
/// from Seiza's public downloads, in the folder Seiza reads them from.
fn gaia_dr4_deepest_install(shared: &Shared) -> Result<End, String> {
    use psf_studio_core::catalog_install::{one_catalog_folder, progress_of};
    let folder = Dr4Deepest::folder(&standard_catalog_folder(), one_catalog_folder());
    let heard = |shared: &Shared| {
        let shared = shared.clone();
        move |event| {
            if let Some((line, bytes)) = progress_of(&event) {
                report(&shared, &line, bytes);
            }
        }
    };
    let done = psf_studio_core::run_download::until_stopped(
        Dr4Deepest::install(&folder, heard(shared), heard(shared)),
        || is_stopped(shared),
    )?;
    let Some(done) = done else {
        return Ok(End::Stopped);
    };
    Ok(End::Done(format!(
        "Installed Gaia DR4 stars to magnitude {} in {} from Seiza's catalogs {}.",
        Dr4Deepest::FAINTEST,
        folder.display(),
        done?
    )))
}

/// One row of the page, as it is drawn and as the control socket gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub item: Item,
    pub found: Option<Found>,
    /// The ways to install it, when it is missing. For an item that is
    /// installed, the larger file Seiza hosts, when it hosts one.
    pub offers: Vec<Offer>,
    /// Why there is no way to install it here, when there is none.
    pub no_offer: Option<String>,
}

/// An install under way.
struct Running {
    item: Item,
    shared: Shared,
}

/// What asking the connected servers returned.
type Asked = Vec<(String, Result<ServedFiles, Failure>)>;

/// The Settings page's state.
#[derive(Default)]
pub struct Settings {
    shown: bool,
    kept: Kept,
    /// What each connected server has, as it last answered.
    servers: Vec<ServerFiles>,
    /// The connected servers that could not be asked, each with why.
    unasked: Vec<(String, String)>,
    asking: Option<Arc<Mutex<Option<Asked>>>>,
    /// The servers in the list when they were last asked.
    asked_of: Option<Vec<String>>,
    rows: Vec<RowView>,
    read: Option<Instant>,
    running: Vec<Running>,
    /// How the last install of each item ended.
    ended: Vec<(Item, End)>,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            kept: Kept::in_use(),
            ..Self::default()
        }
    }
}

/// The version of this build of PSF Studio.
pub(super) const BUILD_VERSION: &str = env!("PSF_STUDIO_BUILD_VERSION");
/// The commit this build was made from. Empty when the build had no
/// checkout to read it from.
pub(super) const BUILD_COMMIT: &str = env!("PSF_STUDIO_BUILD_COMMIT");

/// This build's version and commit, as Settings shows them.
pub(super) fn build_words() -> String {
    words_of(BUILD_VERSION, BUILD_COMMIT)
}

fn words_of(version: &str, commit: &str) -> String {
    if commit.is_empty() {
        format!("Version {version}. The build records no commit.")
    } else {
        format!("Version {version}, built from commit {commit}.")
    }
}

impl Studio {
    /// Whether the Settings page shows.
    pub(super) fn settings_shown(&self) -> bool {
        self.settings.shown
    }

    /// Shows the Settings page over the picture or the start page, or
    /// takes it away.
    pub(super) fn show_settings(&mut self, shown: bool) {
        self.settings.shown = shown;
        self.open_menu = None;
        if shown {
            self.setup_open = false;
            // The PSF Guard panel would cover the page.
            self.servers.open = false;
            self.read_settings();
            self.ask_servers(true);
        } else if self.video.open
            && self
                .video
                .refusal()
                .is_some_and(settings_installs_for_video)
        {
            // The video waited for a catalog this page installs.
            self.prepare_video_again();
        }
    }

    /// The catalogs a new picture is plate solved and color calibrated
    /// with that are not on this computer, by name: the star catalog, the
    /// blind index and Gaia photometry. Looks at the disk.
    pub(super) fn catalogs_missing(&self) -> Vec<&'static str> {
        self.missing_among(&[Item::StarCatalog, Item::BlindIndex, Item::GaiaPhotometry])
    }

    /// The catalogs a fly-through video places stars and nebulae with that
    /// are not on this computer, by name: the star distances, the object
    /// distances and the object catalog. Looks at the disk.
    pub(super) fn distance_catalogs_missing(&self) -> Vec<&'static str> {
        self.missing_among(&[
            Item::StarDistances,
            Item::ObjectDistances,
            Item::ObjectCatalog,
        ])
    }

    /// The catalogs among `items` that are not on this computer, by name.
    fn missing_among(&self, items: &[Item]) -> Vec<&'static str> {
        let kept = if treats_servers_as_remote() {
            Kept::default()
        } else {
            self.settings.kept.clone()
        };
        items
            .iter()
            .copied()
            .filter(|item| {
                item.catalog().is_some_and(|index| {
                    let source = catalog_source(index, &GaiaSource::Standard, &kept);
                    catalog_files(&source)
                        .into_iter()
                        .nth(index)
                        .and_then(|catalog| catalog.path)
                        .is_none()
                })
            })
            .map(Item::name)
            .collect()
    }

    /// Reads from disk where each item is.
    fn read_settings(&mut self) {
        let kept = if treats_servers_as_remote() {
            Kept::default()
        } else {
            self.settings.kept.clone()
        };
        let own = own_noise_config();
        let release = model::install::release().is_some();
        let dr4 = gaia_dr4_installed(&GaiaSource::Standard);
        let deepest = gaia_dr4_deepest(&GaiaSource::Standard).is_some();
        // The Gaia DR3 star catalog a plate solve reads now, when it is
        // deeper than the smaller Gaia DR4 set.
        let deep_dr3 = found_in(Item::StarCatalog, &GaiaSource::Standard, &own, &kept)
            .and_then(|found| deep_dr3_magnitude(&found.path));
        self.settings.rows = Item::ALL
            .into_iter()
            .map(|item| {
                let found = found_in(item, &GaiaSource::Standard, &own, &kept);
                let offers = match (item, &found) {
                    (Item::GaiaDr4, _) => gaia_dr4_offers(dr4.as_ref(), deep_dr3)
                        .into_iter()
                        .chain(gaia_dr4_deepest_offer(deepest))
                        .collect(),
                    (_, None) => offers(item, &self.settings.servers, release),
                    (Item::GaiaPhotometry, Some(found)) => {
                        dr3_photometry_offer(found, &GaiaSource::Standard)
                            .into_iter()
                            .collect()
                    }
                    (_, Some(_)) => Vec::new(),
                };
                let no_offer = (found.is_none() && offers.is_empty()).then(|| {
                    "There is no ONNX Runtime download for this computer. Install ONNX Runtime 1.17 or later and set SEIZA_ONNXRUNTIME to the path of its library before starting PSF Studio.".to_string()
                });
                RowView {
                    item,
                    found,
                    offers,
                    no_offer,
                }
            })
            .collect();
        self.settings.read = Some(Instant::now());
    }

    /// Asks the connected servers which catalog and model files they have,
    /// on a thread. With `every` false, only the servers that need no
    /// token are asked, so that starting Studio reads no token.
    fn ask_servers(&mut self, every: bool) {
        if self.settings.asking.is_some() {
            return;
        }
        let records = self.servers.records().to_vec();
        self.settings.asked_of = Some(
            records
                .iter()
                .map(|record| record.address.clone())
                .collect(),
        );
        let mut unasked = Vec::new();
        let clients: Vec<Client> = records
            .iter()
            .filter(|record| every || !record.signs_in)
            .filter_map(|record| {
                let client = self.servers.client(&record.address);
                if client.is_none() {
                    unasked.push((record.address.clone(), Failure::SignedOut.to_string()));
                }
                client
            })
            .collect();
        self.settings.unasked = unasked;
        if clients.is_empty() {
            self.settings.servers.clear();
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        std::thread::spawn(move || {
            let asked: Asked = clients
                .iter()
                .map(|client| (client.address.clone(), client.served_files()))
                .collect();
            *filled.lock().expect("asked servers") = Some(asked);
        });
        self.settings.asking = Some(slot);
    }

    /// Takes in what the servers answered, and remembers the folders of
    /// one on this computer.
    fn take_asked(&mut self) {
        let Some(asked) = self
            .settings
            .asking
            .as_ref()
            .and_then(|slot| slot.lock().expect("asked servers").take())
        else {
            return;
        };
        self.settings.asking = None;
        self.settings.servers.clear();
        for (address, answer) in asked {
            match answer {
                Ok(files) => {
                    let local = reads_in_place(&address, &files);
                    self.settings.servers.push(ServerFiles {
                        address,
                        local,
                        files,
                    });
                }
                // A server from before the list existed has no such route.
                Err(Failure::Failed(why)) => self.settings.unasked.push((
                    address,
                    format!(
                        "The server did not list its catalog files ({why}). PSF Guard 0.15 and later list them."
                    ),
                )),
                Err(failure) => self.settings.unasked.push((address, failure.to_string())),
            }
        }
        let adopted = adopted(&self.settings.kept, &self.settings.servers);
        if adopted != self.settings.kept {
            self.settings.kept = adopted;
            if let Err(error) = self.settings.kept.save(&Kept::path()) {
                self.say(&format!("Settings were not saved: {error}"));
            }
            // A model's folder or a catalog's folder moved.
            self.read_tools_again();
        }
        self.read_settings();
    }

    /// Keeps the page in step with the servers, the installs and the disk:
    /// called a few times a second.
    pub(super) fn follow_settings(&mut self) {
        self.take_asked();
        // A server connected or removed since the servers were asked.
        let listed: Vec<String> = self
            .servers
            .records()
            .iter()
            .map(|record| record.address.clone())
            .collect();
        match &self.settings.asked_of {
            // As Studio starts, the servers that need no token are asked.
            None => self.ask_servers(false),
            Some(asked) if *asked != listed => self.ask_servers(true),
            Some(_) => {}
        }
        // Installs that ended.
        let mut ended = Vec::new();
        self.settings.running.retain(|running| {
            let end = running.shared.lock().expect("install progress").end.clone();
            match end {
                Some(end) => {
                    ended.push((running.item, end));
                    false
                }
                None => true,
            }
        });
        let any_ended = !ended.is_empty();
        for (item, end) in ended {
            match &end {
                End::Done(_) => {
                    let verb = if item.plural() { "are" } else { "is" };
                    self.say(&format!("{} {verb} installed.", item.name()));
                    // A model's tool can run now, or the star removal
                    // model reads the catalog that was installed.
                    self.read_tools_again();
                    if matches!(
                        item,
                        Item::GaiaDr4
                            | Item::StarDistances
                            | Item::ObjectDistances
                            | Item::ObjectCatalog
                    ) {
                        // A fly-through prepared with the catalogs as they
                        // were places its stars and nebulae by them.
                        self.forget_fly_through_scenes();
                    }
                }
                End::Stopped => self.say(&format!("Stopped installing {}.", item.name())),
                End::Failed(why) => {
                    let verb = if item.plural() { "were" } else { "was" };
                    self.say(&format!("{} {verb} not installed: {why}", item.name()));
                }
            }
            self.settings.ended.retain(|(other, _)| *other != item);
            self.settings.ended.push((item, end));
        }
        // The disk is read again every moment while the page shows, and now
        // and then while it does not, for the notes that lead to it.
        let again = if self.settings.shown {
            READ_AGAIN
        } else {
            READ_AGAIN_HIDDEN
        };
        if any_ended
            || self
                .settings
                .read
                .is_none_or(|read| read.elapsed() >= again)
        {
            self.read_settings();
        }
    }

    /// Starts installing `item` from `source` on a thread of its own.
    pub(super) fn start_install(&mut self, item: Item, source: Source) -> Result<(), String> {
        if self
            .settings
            .running
            .iter()
            .any(|running| running.item == item)
        {
            return Err(format!("{} is being installed already", item.name()));
        }
        let client = match &source {
            Source::Server { address, .. } => Some(
                self.servers
                    .client(address)
                    .ok_or_else(|| format!("Studio is signed out of {address}"))?,
            ),
            Source::Public | Source::GaiaDr4(_) | Source::GaiaDr4Deepest => None,
        };
        let shared: Shared = Arc::new(Mutex::new(Progress {
            line: "Starting…".to_string(),
            ..Progress::default()
        }));
        self.settings.ended.retain(|(other, _)| *other != item);
        self.settings.running.push(Running {
            item,
            shared: shared.clone(),
        });
        std::thread::spawn(move || {
            let job = || match (&source, &client) {
                (Source::Server { files, .. }, Some(client)) if item.model().is_some() => {
                    let noun = item.model().map_or("model", model::Model::noun);
                    model_from_server(client, files, &own_noise_config().models(), noun, &shared)
                }
                (Source::Server { files, .. }, Some(client)) => match files.first() {
                    Some(file) => {
                        catalog_from_server(client, file, &standard_catalog_folder(), &shared)
                    }
                    None => Err("The server lists no such file".to_string()),
                },
                (Source::GaiaDr4(set), _) => gaia_dr4_install(*set, &shared),
                (Source::GaiaDr4Deepest, _) => gaia_dr4_deepest_install(&shared),
                _ => public_install(item, &shared),
            };
            // An install that panics ends with an error, so the row can be
            // tried again.
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                .unwrap_or_else(|_| Err("the install stopped unexpectedly".to_string()))
                .unwrap_or_else(End::Failed);
            // A person's Stop is the reason, whatever the download said as
            // it was dropped.
            let end = match end {
                End::Failed(_) if is_stopped(&shared) => End::Stopped,
                end => end,
            };
            shared.lock().expect("install progress").end = Some(end);
        });
        Ok(())
    }

    /// Stops the install of `item`, or every install with `None`. Returns
    /// the items whose installs were told to stop.
    pub(super) fn stop_install(&mut self, item: Option<Item>) -> Vec<Item> {
        self.settings
            .running
            .iter()
            .filter(|running| item.is_none_or(|item| item == running.item))
            .map(|running| {
                running.shared.lock().expect("install progress").stopped = true;
                running.item
            })
            .collect()
    }

    /// Whether an install's thread is still at work: Studio waits a moment
    /// for it as it quits, so a stopped install removes its partial file.
    pub(super) fn installs_running(&self) -> bool {
        self.settings.running.iter().any(|running| {
            running
                .shared
                .lock()
                .is_ok_and(|progress| progress.end.is_none())
        })
    }

    /// The install of `item` under way: its line, and the bytes done of
    /// the bytes in all.
    fn install_progress(&self, item: Item) -> Option<(String, Option<(u64, u64)>)> {
        let running = self
            .settings
            .running
            .iter()
            .find(|running| running.item == item)?;
        let progress = running.shared.lock().expect("install progress");
        Some((progress.line.clone(), progress.bytes))
    }

    /// The page, for the control socket: each row with where it is, the
    /// install under way, how the last one ended, and the ways to install
    /// it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_settings(&mut self) -> Value {
        self.read_settings();
        let rows: Vec<Value> = self
            .settings
            .rows
            .iter()
            .map(|row| {
                let progress = self.install_progress(row.item);
                let ended = self
                    .settings
                    .ended
                    .iter()
                    .find(|(item, _)| *item == row.item)
                    .map(|(_, end)| end);
                let state = match (&progress, &row.found, ended) {
                    (Some(_), _, _) => "installing",
                    (None, Some(found), _) if found.from_server => "read_from_server",
                    (None, Some(_), _) => "installed",
                    (None, None, Some(End::Failed(_))) => "failed",
                    (None, None, _) => "not_installed",
                };
                json!({
                    "key": row.item.key(),
                    "name": row.item.name(),
                    "used_for": row.item.used_for(),
                    "state": state,
                    "path": row.found.as_ref().map(|found| found.path.clone()),
                    "bytes": row.found.as_ref().and_then(|found| found.bytes),
                    "detail": row.found.as_ref().and_then(|found| found.detail.clone()),
                    "progress": progress.map(|(line, bytes)| json!({
                        "line": line,
                        "bytes_done": bytes.map(|bytes| bytes.0),
                        "bytes_total": bytes.map(|bytes| bytes.1),
                    })),
                    "last_install": ended.map(|end| match end {
                        End::Done(said) => json!({ "ended": "done", "message": said }),
                        End::Stopped => json!({ "ended": "stopped" }),
                        End::Failed(why) => json!({ "ended": "failed", "message": why }),
                    }),
                    "sources": row.offers.iter().map(|offer| json!({
                        "source": match &offer.source {
                            Source::Server { .. } => "server",
                            _ => "public",
                        },
                        "address": match &offer.source {
                            Source::Server { address, .. } => Some(address.clone()),
                            _ => None,
                        },
                        "set": match &offer.source {
                            Source::GaiaDr4(set) => Some(set.key()),
                            Source::GaiaDr4Deepest => Some(DEEPEST_KEY),
                            _ => None,
                        },
                        "label": offer.label,
                        "note": offer.note,
                        "bytes": offer.bytes,
                    })).collect::<Vec<_>>(),
                    "no_source": row.no_offer,
                })
            })
            .collect();
        json!({
            "shown": self.settings.shown,
            "version": BUILD_VERSION,
            "commit": BUILD_COMMIT,
            "asking_servers": self.settings.asking.is_some(),
            "catalogs_install_into": standard_catalog_folder(),
            "models_install_into": own_noise_config().folder,
            "models_on_both_engines": super::model_settings::both_engines(),
            "offers_both_engines": super::model_settings::offers_both_engines(),
            "read_in_place": {
                "catalog_folder": self.settings.kept.catalog_folder,
                "noise_model_folder": self.settings.kept.noise_model_folder,
                "server": self.settings.kept.server,
            },
            "treats_servers_as_remote": treats_servers_as_remote(),
            "servers": self.settings.servers.iter().map(|server| json!({
                "address": server.address,
                "on_this_computer": server.local,
                "files": server.files.files.len(),
            })).collect::<Vec<_>>(),
            "servers_not_asked": self.settings.unasked.iter().map(|(address, why)| json!({
                "address": address,
                "why": why,
            })).collect::<Vec<_>>(),
            "rows": rows,
        })
    }

    /// Starts an install for the control socket: of the row `key`, from
    /// the preferred source, or from `source` (`server` or `public`) and a
    /// server's `address` when they are given. `set` chooses what the row
    /// `gaia_dr4` installs: the `smaller` or the `bigger` set, or the
    /// `deepest` star catalog.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_install(&mut self, params: &Value) -> Result<Value, String> {
        let key = params["key"].as_str().ok_or("install needs a key")?;
        let item = Item::from_key(key).ok_or_else(|| format!("{key} is not a row of Settings"))?;
        self.read_settings();
        let row = self
            .settings
            .rows
            .iter()
            .find(|row| row.item == item)
            .ok_or("Settings has no such row")?;
        // An installed item is installed again only for what its row
        // offers: the bigger set, the rest of a set, or Gaia DR3
        // photometry beside the smaller set.
        if let Some(found) = row.found.as_ref().filter(|_| row.offers.is_empty()) {
            return Err(format!(
                "{} is installed already, at {}",
                item.name(),
                found.path.display()
            ));
        }
        let wanted = params["source"].as_str();
        let address = params["address"].as_str();
        // `set` chooses among what the Gaia DR4 catalogs row installs.
        let set = match params["set"].as_str() {
            Some(DEEPEST_KEY) => Some(Source::GaiaDr4Deepest),
            Some(key) => Some(Source::GaiaDr4(Dr4Set::from_key(key).ok_or_else(|| {
                format!("{key} is not a Gaia DR4 install: smaller, bigger or {DEEPEST_KEY}")
            })?)),
            None => None,
        };
        let offer = row
            .offers
            .iter()
            .filter(|offer| set.as_ref().is_none_or(|set| offer.source == *set))
            .find(|offer| match (&offer.source, wanted) {
                (_, None) => true,
                (Source::Public | Source::GaiaDr4(_) | Source::GaiaDr4Deepest, Some("public")) => {
                    true
                }
                (Source::Server { address: at, .. }, Some("server")) => {
                    address.is_none_or(|address| address == at)
                }
                _ => false,
            })
            .cloned()
            .ok_or_else(|| {
                row.no_offer.clone().unwrap_or_else(|| {
                    format!("{} has no such source; see the row's sources", item.name())
                })
            })?;
        self.start_install(item, offer.source.clone())?;
        Ok(json!({ "started": true, "label": offer.label, "note": offer.note }))
    }

    fn seiza_badge() -> impl IntoElement {
        static BADGE: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
        let badge = BADGE.get_or_init(|| {
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../../../../static/src/assets/powered-by-seiza.png").to_vec(),
            ))
        });
        div()
            .id("powered-by-seiza")
            .role(gpui::Role::Link)
            .aria_label("Powered by Seiza")
            .tab_index(0)
            .cursor_pointer()
            .rounded_md()
            .focus_visible(|style| style.border_1().border_color(rgb(SELECTED)))
            .child(gpui::img(badge.clone()).w(px(146.0)).h(px(48.0)))
            .on_click(|_, _, cx| cx.open_url("https://seiza.fyi/"))
    }

    /// The top bar's Settings button and the start page's lead to this.
    pub(super) fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows: Vec<AnyElement> = self
            .settings
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.settings_row(index, row, cx))
            .collect();
        let mut servers: Vec<String> = self
            .settings
            .servers
            .iter()
            .map(|server| {
                if server.local {
                    format!(
                        "{} is on this computer. Studio reads its files in place.",
                        server.address
                    )
                } else if server.files.files.is_empty() {
                    format!("{} has none of these files.", server.address)
                } else {
                    format!(
                        "{} has {} that Studio can download.",
                        server.address,
                        super::panes::counted(server.files.files.len(), "file")
                    )
                }
            })
            .collect();
        servers.extend(
            self.settings
                .unasked
                .iter()
                .map(|(address, why)| format!("{address}: {why}")),
        );
        if self.settings.asking.is_some() {
            servers.push("Checking which files the connected servers have…".to_string());
        } else if servers.is_empty() {
            servers.push(
                "No PSF Guard server is connected. Click PSF Guard in the top bar to connect one. Studio can use files from that server."
                    .to_string(),
            );
        }
        let has_picture = self.has_picture();
        Page::new("settings", "Settings")
            .width(760.0)
            .end(Self::action(Self::act(
                if has_picture {
                    "Back to the picture"
                } else {
                    "Back"
                },
                "settings-back",
                false,
                cx,
                |this| this.show_settings(false),
            )))
            .with_all(self.update_settings_block(cx))
            .card("Catalogs and models")
            .child(Self::note(
                "Studio uses local catalogs to solve images and calibrate color. The Seiza models sharpen detail, reduce noise and remove stars. Click Install or Download to get missing files.",
            ))
            .children(rows)
            .card("Where Studio installs")
            .child(Self::note(format!(
                "Catalogs: {}.{} The Seiza models and ONNX Runtime: {}. PSF Guard on this computer reads the same folders.",
                standard_catalog_folder().display(),
                if psf_studio_core::catalog_install::one_catalog_folder() {
                    ""
                } else {
                    " A Gaia DR4 set is in a folder of its own inside it, which Studio reads first."
                },
                own_noise_config().folder.display()
            )))
            .child(Self::note(
                "Studio calibrates color when it prepares a picture. To use a new catalog in the open picture, select an input. Under Tools, click Run tools.",
            ))
            .card("PSF Guard servers")
            .children(servers.into_iter().map(Self::note))
            .with_all(self.model_settings_block(cx))
            .with(self.canvas_settings_block(cx))
            .with(self.color_settings_block(cx))
            .with(self.editor_settings_block(cx))
            .card("About PSF Studio")
            .card_end(Self::seiza_badge())
            .child(Self::note("Created by Yann Ramin (@theatrus)."))
            .child(Self::note("Open source under the Apache License 2.0 or the MIT License."))
            .child(Self::note(build_words()))
            .child(self.update_check_field(cx))
            .into_any_element()
    }

    /// One row of Catalogs and models.
    fn settings_row(&self, index: usize, row: &RowView, cx: &mut Context<Self>) -> AnyElement {
        let item = row.item;
        let progress = self.install_progress(item);
        let ended = self
            .settings
            .ended
            .iter()
            .find(|(other, _)| *other == item)
            .map(|(_, end)| end.clone());
        let state = match (&progress, &row.found) {
            (Some(_), _) => "Installing…",
            (None, Some(found)) if found.from_server => {
                "Read from the PSF Guard server on this computer"
            }
            (None, Some(_)) => "Installed",
            (None, None) => "Not installed",
        };
        let mut lines: Vec<AnyElement> = Vec::new();
        if let Some(found) = &row.found {
            let mut where_it_is = found.path.display().to_string();
            if let Some(bytes) = found.bytes {
                where_it_is.push_str(&format!(" · {}", size_words(bytes)));
            }
            if let Some(detail) = &found.detail {
                where_it_is = format!("{detail} · {where_it_is}");
            }
            lines.push(div().text_xs().child(where_it_is).into_any_element());
            if found.from_server {
                lines.push(
                    Self::note("Studio reads the server's file where it is and keeps no copy.")
                        .into_any_element(),
                );
            }
        }
        if let Some((line, bytes)) = &progress {
            let share = bytes.map(|(done, total)| done as f32 / total.max(1) as f32);
            let mut words = line.clone();
            if let Some((done, total)) = bytes {
                words.push_str(&format!(" {} of {}", size_words(*done), size_words(*total)));
            }
            lines.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    // Without a share the bar stays full.
                    .child(Self::progress_bar(
                        160.0,
                        Some(share.unwrap_or(1.0)),
                        Duration::ZERO,
                    ))
                    .child(div().flex_1().text_xs().child(words))
                    .child(
                        Self::action(Self::act(
                            "Stop",
                            ("settings-stop", index),
                            false,
                            cx,
                            move |this| {
                                this.stop_install(Some(item));
                            },
                        ))
                        .flex_none(),
                    )
                    .into_any_element(),
            );
        } else if row.found.is_none() || !row.offers.is_empty() {
            match &ended {
                Some(End::Failed(why)) => lines.push(
                    div()
                        .text_xs()
                        .child(format!("The last install failed: {why}"))
                        .into_any_element(),
                ),
                Some(End::Stopped) => lines.push(
                    Self::note(if item == Item::GaiaDr4 {
                        "The last install was stopped. The files that had finished stay installed."
                    } else if row.found.is_some() {
                        "The last install was stopped. The installed file is unchanged."
                    } else {
                        "The last install was stopped. Nothing was installed."
                    })
                    .into_any_element(),
                ),
                _ => {}
            }
            for (at, offer) in row.offers.iter().enumerate() {
                let source = offer.source.clone();
                let install = Self::act(
                    offer.label.clone(),
                    ("settings-install", index * 10 + at),
                    false,
                    cx,
                    move |this| {
                        if let Err(error) = this.start_install(item, source.clone()) {
                            this.say(&error);
                        }
                    },
                )
                .flex_none()
                .min_w(px(if item == Item::GaiaDr4 { 196.0 } else { 96.0 }))
                .text_center();
                lines.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        // The source Studio prefers is the first.
                        .child(if at == 0 {
                            Self::action(Self::main_action(install))
                        } else {
                            Self::action(install)
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Self::note(offer.note.clone())),
                        )
                        .into_any_element(),
                );
            }
            if let Some(why) = &row.no_offer {
                lines.push(Self::note(why.clone()).into_any_element());
            }
        }
        ListRow::new(item.name())
            .strong()
            .note(item.used_for())
            .end(
                div()
                    .text_xs()
                    .when(row.found.is_some(), |state| state.text_color(rgb(QUIET)))
                    .child(SharedString::from(state)),
            )
            .children(lines)
            .into_any_element()
    }

    /// Whether the inspector's calibration note is about something
    /// Settings installs: the note says a catalog is not installed, or the
    /// picture has no plate solve and the star catalog that a solve needs
    /// is missing.
    pub(super) fn calibration_needs_settings(&self, note: &str) -> bool {
        if !note.starts_with("Not calibrated") {
            return false;
        }
        let missing = |item: Item| {
            self.settings
                .rows
                .iter()
                .any(|row| row.item == item && row.found.is_none())
        };
        settings_installs(note) || (note.contains("no plate solve") && missing(Item::StarCatalog))
    }

    /// A button that opens Settings, for a note that says a catalog or a
    /// model is missing.
    pub(super) fn open_settings_button(
        id: impl Into<gpui::ElementId>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::act("Open Settings", id, false, cx, |this| {
            this.show_settings(true)
        })
    }
}

/// Whether the reason a video's scene was refused is one Settings ends:
/// a catalog to install there.
pub fn settings_installs_for_video(reason: &str) -> bool {
    reason.contains("in Settings")
}

/// Whether a reason Studio shows is about a catalog or a model that
/// Settings installs: the Gaia photometry, the star catalog, or the noise
/// model, the sharpen model and ONNX Runtime.
pub fn settings_installs(reason: &str) -> bool {
    reason.contains("is not installed")
        || (reason.contains("model cannot run here") && reason.contains("not on this computer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_shows_the_build_s_version_and_commit() {
        assert_eq!(
            words_of("0.15.0", "0511b44f1234"),
            "Version 0.15.0, built from commit 0511b44f1234."
        );
        assert_eq!(
            words_of("0.15.0", ""),
            "Version 0.15.0. The build records no commit."
        );
        // This build has a version; a checkout gives it a commit too.
        assert!(!BUILD_VERSION.is_empty() && BUILD_VERSION != "0.0.0");
        assert!(build_words().starts_with("Version "));
    }

    fn served(key: &str, kind: &str, name: &str, bytes: u64) -> ServedFile {
        ServedFile {
            key: key.to_string(),
            kind: kind.to_string(),
            name: name.to_string(),
            bytes,
            modified: 1,
        }
    }

    fn own_at(folder: &Path) -> model::Config {
        let mut config = model::Config::new(None, true);
        config.folder = folder.to_path_buf();
        config
    }

    #[test]
    fn a_catalog_is_read_from_studio_s_folder_before_a_server_s() {
        let (own, server) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let standard = GaiaSource::At(own.path().to_path_buf());
        let file = psf_studio_core::calibration::GAIA_PHOTOMETRY_FILE;
        let kept = Kept {
            catalog_folder: Some(server.path().to_path_buf()),
            ..Kept::default()
        };
        let config = own_at(own.path());
        // In neither: missing, and the source is Studio's own folder.
        assert_eq!(catalog_source(0, &standard, &kept), standard);
        assert_eq!(
            found_in(Item::GaiaPhotometry, &standard, &config, &kept),
            None
        );
        // In the server's folder: read there, with no copy.
        std::fs::write(server.path().join(file), b"gaia").unwrap();
        assert_eq!(
            catalog_source(0, &standard, &kept),
            GaiaSource::At(server.path().to_path_buf())
        );
        let found = found_in(Item::GaiaPhotometry, &standard, &config, &kept).unwrap();
        assert!(found.from_server);
        assert_eq!(found.bytes, Some(4));
        assert!(!own.path().join(file).exists());
        // The star catalog is not there, so it is still missing.
        assert_eq!(found_in(Item::StarCatalog, &standard, &config, &kept), None);
        // With no folder remembered, the server's copy is not read.
        assert_eq!(
            found_in(Item::GaiaPhotometry, &standard, &config, &Kept::default()),
            None
        );
        // Studio's own copy comes first.
        std::fs::write(own.path().join(file), b"studio").unwrap();
        let found = found_in(Item::GaiaPhotometry, &standard, &config, &kept).unwrap();
        assert!(!found.from_server);
        assert_eq!(found.path, own.path().join(file));
    }

    #[test]
    fn an_installed_star_distance_file_shows_its_release_and_depth() {
        use seiza::catalog::{DistanceStar, StarDistanceCatalogBuilder};
        let own = tempfile::tempdir().unwrap();
        let standard = GaiaSource::At(own.path().to_path_buf());
        let config = own_at(own.path());
        let path = own.path().join(Dataset::StarDistances.file_name());
        let write = |faintest: f32, credit: &str| {
            let mut catalog = StarDistanceCatalogBuilder::new(180, 2017.5, faintest, credit);
            catalog.add(DistanceStar {
                ra: 20.0,
                dec: 10.0,
                mag: 12.0,
                distance_pc: Some(500.0),
                hipparcos: false,
            });
            catalog.write_to(&path).unwrap();
            found_in(Item::StarDistances, &standard, &config, &Kept::default()).unwrap()
        };
        for (faintest, credit, words) in [
            (
                16.0,
                "Gaia DR3 (ESA/Gaia/DPAC)",
                "Gaia DR3 stars to magnitude 16",
            ),
            (
                17.0,
                "Gaia DR4 (ESA/Gaia/DPAC)",
                "Gaia DR4 stars to magnitude 17",
            ),
        ] {
            assert_eq!(write(faintest, credit).detail.as_deref(), Some(words));
        }
    }

    /// Writes `dataset`'s file, of `bytes` bytes, in `folder`.
    fn catalog_file(folder: &Path, dataset: Dataset, bytes: usize) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(dataset.file_name()), vec![0; bytes]).unwrap();
    }

    #[test]
    fn the_gaia_dr4_row_offers_both_sets_then_the_bigger_then_nothing() {
        let labels = |offers: &[Offer]| -> Vec<String> {
            offers.iter().map(|offer| offer.label.clone()).collect()
        };
        // Nothing installed: the smaller set first.
        let both = gaia_dr4_offers(None, None);
        assert_eq!(labels(&both), ["Install smaller set", "Install bigger set"]);
        assert_eq!(both[0].source, Source::GaiaDr4(Dr4Set::Smaller));
        assert!(both[0]
            .note
            .starts_with("Stars to magnitude 13: about 1.6 GB"));
        assert!(both[1]
            .note
            .starts_with("Stars to magnitude 17: about 17 GB"));
        // A Gaia DR3 star catalog in use is deeper than the smaller set,
        // so the bigger set comes first and the smaller set says so.
        let over_dr3 = gaia_dr4_offers(None, Some(17));
        assert_eq!(
            labels(&over_dr3),
            ["Install bigger set", "Install smaller set"]
        );
        assert!(over_dr3[1].note.contains(
            "in place of the Gaia DR3 star catalog in use now, which reaches magnitude 17"
        ));

        let folder = tempfile::tempdir().unwrap();
        let standard = GaiaSource::At(folder.path().to_path_buf());
        let own = own_at(folder.path());
        let row = || found_in(Item::GaiaDr4, &standard, &own, &Kept::default());
        assert_eq!(row(), None);

        // The smaller set, whole: the bigger set is offered.
        for dataset in Dr4Set::Smaller.files() {
            catalog_file(folder.path(), dataset, 3);
        }
        let smaller = gaia_dr4_installed(&standard).unwrap();
        assert_eq!(smaller.set, Dr4Set::Smaller);
        let found = row().unwrap();
        assert_eq!(found.detail.as_deref(), Some("Stars to magnitude 13"));
        assert_eq!(found.bytes, Some(15));
        assert_eq!(found.path, folder.path());
        assert_eq!(
            labels(&gaia_dr4_offers(Some(&smaller), None)),
            ["Install bigger set"]
        );

        // The bigger set's star catalog and blind index alone: the rest
        // is offered, by name and size.
        let folder = tempfile::tempdir().unwrap();
        let standard = GaiaSource::At(folder.path().to_path_buf());
        catalog_file(folder.path(), Dataset::StarsGaia, 1);
        catalog_file(folder.path(), Dataset::GaiaProperMotions, 1);
        catalog_file(folder.path(), Dataset::BlindGaia17, 1);
        let part = gaia_dr4_installed(&standard).unwrap();
        assert_eq!(
            dr4_words(&part),
            "Stars to magnitude 17, without the star distances and Gaia photometry"
        );
        let rest = gaia_dr4_offers(Some(&part), None);
        assert_eq!(labels(&rest), ["Install the rest"]);
        // The star catalog to magnitude 20 is offered until it is there:
        // it needs its blind index, which is the bigger set's.
        let deepest = gaia_dr4_deepest_offer(false).unwrap();
        assert_eq!(deepest.label, "Install stars to magnitude 20");
        assert_eq!(deepest.source, Source::GaiaDr4Deepest);
        assert!(deepest.note.contains("about 12 GB"), "{}", deepest.note);
        assert_eq!(gaia_dr4_deepest(&standard), None);
        catalog_file(folder.path(), Dataset::StarsDeepDr4Gaia20, 5);
        assert_eq!(
            gaia_dr4_deepest(&standard),
            Some((folder.path().to_path_buf(), 6))
        );
        assert_eq!(gaia_dr4_deepest_offer(true), None);
        assert_eq!(
            found_in(Item::GaiaDr4, &standard, &own, &Kept::default())
                .unwrap()
                .detail
                .as_deref(),
            Some("Stars to magnitude 17, without the star distances and Gaia photometry, and the star catalog to magnitude 20")
        );
        assert_eq!(
            gaia_dr4_row_words(None, true),
            "No set. Only the star catalog to magnitude 20"
        );
        assert_eq!(rest[0].source, Source::GaiaDr4(Dr4Set::Bigger));
        assert!(rest[0]
            .note
            .ends_with("the star distances (2 GB) and Gaia photometry (11.6 GB)."));

        // The bigger set, whole: nothing more to install.
        catalog_file(folder.path(), Dataset::StarDistances, 1);
        catalog_file(folder.path(), Dataset::GaiaDr4, 1);
        let whole = gaia_dr4_installed(&standard).unwrap();
        assert_eq!(dr4_words(&whole), "Stars to magnitude 17");
        assert!(gaia_dr4_offers(Some(&whole), None).is_empty());
    }

    #[test]
    fn a_catalog_of_a_gaia_dr4_set_installs_its_gaia_dr3_file_on_its_own() {
        for item in [
            Item::GaiaPhotometry,
            Item::StarCatalog,
            Item::BlindIndex,
            Item::StarDistances,
        ] {
            assert!(item.in_gaia_dr4());
            let own = offers(item, &[], true);
            assert_eq!(own.len(), 1, "{}", item.name());
            assert_eq!(own[0].source, Source::Public);
            assert_eq!(own[0].label, "Install Gaia DR3");
            assert!(own[0].note.starts_with("Gaia DR3"), "{}", own[0].note);
            assert_eq!(item.hosted_set(), HostedSet::GaiaDr3);
            assert_eq!(item.datasets().len(), 1);
        }
        assert_eq!(
            offers(Item::StarCatalog, &[], true)[0].note,
            "Gaia DR3 to magnitude 17: about 1.5 GB from Seiza's downloads, checked against Seiza's manifest. Studio reads a Gaia DR4 set first when one is installed."
        );
        // The catalogs that are in no set install the file Seiza chooses.
        for item in [
            Item::GaiaSpectra,
            Item::ObjectCatalog,
            Item::ObjectDistances,
        ] {
            let own = offers(item, &[], true);
            assert_eq!(own.len(), 1, "{}", item.name());
            assert_eq!(own[0].source, Source::Public);
            assert_eq!(own[0].label, "Install");
            assert_eq!(item.hosted_set(), HostedSet::Standard);
            assert!(!item.datasets().is_empty());
        }
        assert!(offers(Item::GaiaDr4, &[], true).is_empty());
    }

    #[test]
    fn gaia_dr3_photometry_is_offered_beside_the_smaller_set_alone() {
        let root = tempfile::tempdir().unwrap();
        let standard = GaiaSource::At(root.path().to_path_buf());
        let found = |name: &str| Found {
            path: root.path().join(name),
            bytes: Some(1),
            from_server: false,
            detail: None,
        };
        // Gaia DR3 photometry on its own, or with no set: nothing to add.
        catalog_file(root.path(), Dataset::GaiaDr4, 1);
        assert_eq!(
            dr3_photometry_offer(&found("gaia-dr4.bin"), &standard),
            None
        );
        // The smaller set is read once all of it is there.
        for dataset in Dr4Set::Smaller.files() {
            catalog_file(root.path(), dataset, 1);
        }
        let offer = dr3_photometry_offer(&found("gaia-dr4.bin"), &standard).unwrap();
        assert_eq!(offer.label, "Install Gaia DR3");
        assert_eq!(offer.source, Source::Public);
        // The bigger set's calibration stars reach fainter than Gaia
        // DR3's, so it gets no such offer.
        catalog_file(root.path(), Dataset::BlindGaia17, 1);
        assert_eq!(
            dr3_photometry_offer(&found("gaia-dr4.bin"), &standard),
            None
        );
        std::fs::remove_file(root.path().join("blind-gaia17.idx")).unwrap();
        // With Gaia DR3 photometry installed, there is nothing to offer.
        catalog_file(root.path(), Dataset::GaiaPhotometry, 1);
        assert_eq!(
            dr3_photometry_offer(&found("gaia-dr4.bin"), &standard),
            None
        );
    }

    #[test]
    fn a_catalog_file_shows_its_gaia_release() {
        // One catalog folder that holds the bigger set among Gaia DR3
        // files: a file of the set shows the set's depth.
        let root = tempfile::tempdir().unwrap();
        let standard = GaiaSource::At(root.path().to_path_buf());
        let words = |name: &str| catalog_words(&root.path().join(name), &standard);
        assert_eq!(words("stars-gaia.bin"), None);
        assert_eq!(words("gaia-dr4.bin").as_deref(), Some("Gaia DR4"));
        catalog_file(root.path(), Dataset::StarsGaia, 1);
        catalog_file(root.path(), Dataset::BlindGaia17, 1);
        for name in ["stars-gaia.bin", "blind-gaia17.idx", "gaia-dr4.bin"] {
            assert_eq!(
                words(name).as_deref(),
                Some("Gaia DR4 to magnitude 17"),
                "{name}"
            );
        }
        // The other files are known by their names.
        assert_eq!(
            words("stars-deep-gaia17.bin").as_deref(),
            Some("Gaia DR3 to magnitude 17")
        );
        assert_eq!(words("blind-gaia16.idx").as_deref(), Some("Gaia DR3"));
        assert_eq!(
            words("stars-gaia-photometry.bin").as_deref(),
            Some("Gaia DR3 to magnitude 15")
        );
        assert_eq!(words("objects.bin"), None);
        assert_eq!(
            deep_dr3_magnitude(&root.path().join("stars-deep-gaia17.bin")),
            Some(17)
        );
        assert_eq!(
            deep_dr3_magnitude(&root.path().join("stars-gaia.bin")),
            None
        );
    }

    #[test]
    fn gaia_spectra_are_found_where_color_calibration_reads_them() {
        let (own, server) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let standard = GaiaSource::At(own.path().to_path_buf());
        let file = psf_studio_core::gaia_spectra::GAIA_SPECTRA_FILE;
        let kept = Kept {
            catalog_folder: Some(server.path().to_path_buf()),
            ..Kept::default()
        };
        let config = own_at(own.path());
        // The row is the catalog list's Gaia spectra, which Seiza's public
        // downloads install by name.
        let index = Item::GaiaSpectra.catalog().unwrap();
        assert_eq!(
            catalog_files(&standard)[index].name,
            Item::GaiaSpectra.name()
        );
        assert_eq!(Item::GaiaSpectra.datasets(), &[Dataset::GaiaSpectra]);
        assert_eq!(Dataset::GaiaSpectra.file_name(), file);
        assert_eq!(found_in(Item::GaiaSpectra, &standard, &config, &kept), None);
        // Only the server on this computer has it: the row says so, and
        // color calibration reads it there, though Studio has its own
        // Gaia photometry.
        std::fs::write(
            own.path()
                .join(psf_studio_core::calibration::GAIA_PHOTOMETRY_FILE),
            b"gaia",
        )
        .unwrap();
        std::fs::write(server.path().join(file), b"spectra").unwrap();
        let found = found_in(Item::GaiaSpectra, &standard, &config, &kept).unwrap();
        assert!(found.from_server);
        assert_eq!(catalog_source(0, &standard, &kept), standard);
        assert_eq!(
            catalog_source(index, &standard, &kept),
            GaiaSource::At(server.path().to_path_buf())
        );
        assert!(
            psf_studio_core::gaia_spectra::catalog_identity(&catalog_source(
                index, &standard, &kept
            ))
            .is_some()
        );
    }

    #[test]
    fn the_folders_studio_remembers_are_written_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings").join("catalogs.json");
        assert_eq!(Kept::load(&path), Kept::default());
        let kept = Kept {
            catalog_folder: Some("/guard/catalogs".into()),
            noise_model_folder: None,
            server: Some("http://localhost:3000".into()),
        };
        kept.save(&path).unwrap();
        assert_eq!(Kept::load(&path), kept);
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Kept::load(&path), Kept::default());
    }

    #[test]
    fn a_server_on_this_computer_is_read_in_place_when_its_files_are_on_this_disk() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("stars-gaia-photometry.bin"), b"gaia").unwrap();
        let files = ServedFiles {
            catalog_folder: Some(folder.path().to_path_buf()),
            noise_model_folder: None,
            files: vec![served(
                "gaia_photometry",
                "catalog",
                "stars-gaia-photometry.bin",
                4,
            )],
        };
        assert!(reads_in_place("http://localhost:3000", &files));
        assert!(reads_in_place("http://127.0.0.1:3000", &files));
        // Another computer's files are downloaded, wherever it says they are.
        assert!(!reads_in_place("https://guard.example.com", &files));
        // An address of this computer that forwards to another one lists
        // files this disk does not have, or has in another size.
        let elsewhere = ServedFiles {
            catalog_folder: Some("/srv/guard/catalogs".into()),
            ..files.clone()
        };
        assert!(!reads_in_place("http://localhost:3000", &elsewhere));
        let other_size = ServedFiles {
            files: vec![served(
                "gaia_photometry",
                "catalog",
                "stars-gaia-photometry.bin",
                400,
            )],
            ..files.clone()
        };
        assert!(!reads_in_place("http://localhost:3000", &other_size));

        // The folders of the server on this computer are remembered, and
        // kept when no such server answers.
        let local = ServerFiles {
            address: "http://localhost:3000".into(),
            local: true,
            files: files.clone(),
        };
        let remote = ServerFiles {
            address: "https://guard.example.com".into(),
            local: false,
            files,
        };
        let kept = adopted(&Kept::default(), &[remote.clone(), local]);
        assert_eq!(kept.catalog_folder.as_deref(), Some(folder.path()));
        assert_eq!(kept.server.as_deref(), Some("http://localhost:3000"));
        assert_eq!(adopted(&kept, &[remote]), kept);
        assert_eq!(adopted(&kept, &[]), kept);
    }

    #[test]
    fn a_missing_item_is_offered_from_each_server_that_has_it_then_from_seiza() {
        let remote = ServerFiles {
            address: "https://guard.example.com".into(),
            local: false,
            files: ServedFiles {
                catalog_folder: None,
                noise_model_folder: None,
                files: vec![
                    served(
                        "gaia_photometry",
                        "catalog",
                        "stars-gaia-photometry.bin",
                        476_281_780,
                    ),
                    served(
                        "noise_model/v1/card.json",
                        "noise_model",
                        "v1/card.json",
                        995,
                    ),
                    served(
                        "noise_model/v1/model.onnx",
                        "noise_model",
                        "v1/model.onnx",
                        5_000_000,
                    ),
                    // A name Studio would not write is not offered.
                    served("star_catalog", "catalog", "../stars.bin", 9),
                ],
            },
        };
        let all = std::slice::from_ref(&remote);
        // The server's copy comes before Seiza's download.
        let gaia = offers(Item::GaiaPhotometry, all, true);
        assert_eq!(gaia.len(), 2);
        assert_eq!(gaia[1].source, Source::Public);
        assert_eq!(gaia[1].label, "Install Gaia DR3");
        assert_eq!(gaia[0].label, "Download from guard.example.com");
        assert_eq!(
            gaia[0].note,
            "476 MB from the PSF Guard server https://guard.example.com"
        );
        assert_eq!(gaia[0].bytes, Some(476_281_780));
        // The model is every one of its files.
        let noise = offers(Item::NoiseModel, all, true);
        assert_eq!(noise[0].bytes, Some(5_000_995));
        // The server has no sharpen model, so the noise model's files are
        // not offered for it: Seiza's download alone.
        let sharpen = offers(Item::SharpenModel, all, true);
        assert_eq!(sharpen.len(), 1);
        assert_eq!(sharpen[0].source, Source::Public);
        assert_eq!(
            sharpen[0].note,
            "The latest sharpen model Seiza publishes, about 1 GB, checked against Seiza's manifest"
        );
        // A server that has one offers its files, and those alone.
        let mut with_sharpen = remote.clone();
        with_sharpen.files.files.push(served(
            "sharpen_model/s1/body-f32.onnx",
            "sharpen_model",
            "s1/body-f32.onnx",
            7_000_000,
        ));
        let both = std::slice::from_ref(&with_sharpen);
        let sharpen = offers(Item::SharpenModel, both, true);
        assert_eq!(sharpen.len(), 2);
        assert_eq!(sharpen[0].bytes, Some(7_000_000));
        assert_eq!(
            offers(Item::NoiseModel, both, true)[0].bytes,
            Some(5_000_995)
        );
        // The star catalog's name was refused, and the blind index is not
        // on the server: Seiza's download alone.
        assert_eq!(offers(Item::StarCatalog, all, true).len(), 1);
        assert_eq!(offers(Item::BlindIndex, all, true).len(), 1);
        // ONNX Runtime comes from its release, where there is one.
        let runtime = offers(Item::OnnxRuntime, all, true);
        assert_eq!(runtime.len(), 1);
        assert_eq!(runtime[0].source, Source::Public);
        assert!(offers(Item::OnnxRuntime, all, false).is_empty());
    }

    #[test]
    fn a_server_s_file_name_is_written_only_when_it_is_plain() {
        assert_eq!(plain_parts("stars.bin"), Some(vec!["stars.bin"]));
        assert_eq!(plain_parts("v1/model.onnx"), Some(vec!["v1", "model.onnx"]));
        for name in [
            "",
            "../stars.bin",
            "v1/../x",
            "/etc/passwd",
            ".hidden",
            "a//b",
            "c:\\x",
            "a\\b",
        ] {
            assert_eq!(plain_parts(name), None, "{name}");
        }
    }

    /// Writes the card of a model named `name` under `folder`'s models:
    /// what Settings finds a model by.
    fn write_model(folder: &Path, name: &str, sharpen: bool) {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/shared/psf-studio-core/tests/fixtures/models");
        let card = std::fs::read_to_string(fixtures.join(if sharpen {
            "sharpen-card.json"
        } else {
            "noise-card.json"
        }))
        .unwrap();
        let model = folder.join("models").join(name);
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("card.json"), card.replace("NAME", name)).unwrap();
    }

    #[test]
    fn each_model_is_found_in_studio_s_folder_or_the_server_s() {
        let (own, server) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let standard = GaiaSource::At(own.path().to_path_buf());
        let config = own_at(own.path());
        let kept = Kept {
            noise_model_folder: Some(server.path().to_path_buf()),
            ..Kept::default()
        };
        let found = |item: Item| found_in(item, &standard, &config, &kept);
        assert_eq!(found(Item::NoiseModel), None);
        assert_eq!(found(Item::SharpenModel), None);
        // Studio has the noise model and the server the sharpen model:
        // each row shows its own, and the server's is read in place.
        write_model(own.path(), "noise-here", false);
        write_model(server.path(), "sharpen-there", true);
        let noise = found(Item::NoiseModel).unwrap();
        assert_eq!(noise.detail.as_deref(), Some("noise-here"));
        assert!(!noise.from_server);
        let sharpen = found(Item::SharpenModel).unwrap();
        assert_eq!(sharpen.detail.as_deref(), Some("sharpen-there"));
        assert!(sharpen.from_server);
        assert_eq!(
            sharpen.path,
            server.path().join("models").join("sharpen-there")
        );
        // With no folder remembered, the server's model is not read.
        assert_eq!(
            found_in(Item::SharpenModel, &standard, &config, &Kept::default()),
            None
        );
        // Studio's own copy comes first.
        write_model(own.path(), "sharpen-here", true);
        let sharpen = found(Item::SharpenModel).unwrap();
        assert_eq!(sharpen.detail.as_deref(), Some("sharpen-here"));
        assert!(!sharpen.from_server);
    }

    #[test]
    fn every_row_has_a_key_the_control_socket_finds_it_by() {
        for item in Item::ALL {
            assert_eq!(Item::from_key(item.key()), Some(item));
        }
        assert_eq!(Item::SharpenModel.key(), "sharpen_model");
        assert_eq!(Item::SharpenModel.name(), "Seiza sharpen model");
        assert_eq!(Item::SharpenModel.model(), Some(model::Model::Sharpen));
        assert_eq!(Item::StarlessModel.key(), "starless_model");
        assert_eq!(Item::StarlessModel.name(), "Seiza star removal model");
        assert_eq!(Item::StarlessModel.model(), Some(model::Model::Starless));
        assert_eq!(Item::from_key("starless_model"), Some(Item::StarlessModel));
        // No PSF Guard server lists a star removal model, so its one
        // offer is Seiza's download.
        let offered = offers(Item::StarlessModel, &[], true);
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].source, Source::Public);
        assert_eq!(
            offered[0].note,
            "The latest star removal model Seiza publishes, about 60 MB, checked against Seiza's manifest"
        );
        assert_eq!(Item::OnnxRuntime.model(), None);
        // A reason that leads to Settings, for either model.
        for name in ["noise", "sharpen"] {
            assert!(settings_installs(&format!(
                "The Seiza {name} model cannot run here: the model's files are not on this computer. Install it in PSF Studio's Settings, under Catalogs and models"
            )));
        }
        assert!(!settings_installs(
            "The Seiza sharpen model cannot run here: the library is damaged"
        ));
    }

    /// An app that carries ONNX Runtime reads it from `Contents/Frameworks`;
    /// a program outside an app, or an app without the library, reads the
    /// downloaded one.
    #[test]
    fn onnx_runtime_inside_the_app_is_read_when_the_app_has_one() {
        let folder = tempfile::tempdir().unwrap();
        let contents = folder.path().join("PSF Studio.app").join("Contents");
        let program = contents.join("MacOS").join("psf-studio");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        assert_eq!(runtime_in_app(&program), None);
        let library = contents.join("Frameworks").join(model::LIBRARY_FILE);
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::write(&library, b"library").unwrap();
        assert_eq!(runtime_in_app(&program), Some(library));
    }

    #[test]
    fn the_noise_model_is_read_from_a_server_s_folder_where_studio_has_none() {
        let (own, server) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // With neither a model nor a runtime anywhere, Studio's folder,
        // with the server's models read where Studio has none.
        let config = noise_config_from(own_at(own.path()), Some(server.path()));
        assert_eq!(config.folder, own.path());
        assert_eq!(
            config.more_models.as_deref(),
            Some(server.path().join("models").as_path())
        );
        assert_eq!(config.onnxruntime, None);
        // The server's ONNX Runtime is used where Studio has none.
        let runtime = server.path().join("onnxruntime-1.31.1-test");
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(
            server.path().join(model::CURRENT),
            "onnxruntime-1.31.1-test",
        )
        .unwrap();
        let config = noise_config_from(own_at(own.path()), Some(server.path()));
        assert_eq!(config.folder, own.path());
        assert_eq!(config.onnxruntime.as_deref(), Some(runtime.as_path()));
        // No folder remembered, or the same folder: Studio's own.
        for server in [None, Some(own.path())] {
            let config = noise_config_from(own_at(own.path()), server);
            assert_eq!(config.onnxruntime, None);
            assert_eq!(config.more_models, None);
        }
    }

    /// A server that serves each of `files` by its key, as PSF Guard's
    /// `/api/astrometry/catalogs/files/KEY` does, and 404 for any other.
    fn file_server(files: Vec<(&'static str, &'static [u8])>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                let mut asked = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    if let Some(path) = line.strip_prefix("GET /api/astrometry/catalogs/files/") {
                        asked = path.split(' ').next().unwrap_or_default().to_string();
                    }
                    line.clear();
                }
                let reply = match files.iter().find(|(key, _)| *key == asked) {
                    Some((_, body)) => {
                        let mut reply = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        reply.extend_from_slice(body);
                        reply
                    }
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                };
                let _ = stream.write_all(&reply);
                let _ = stream.flush();
            }
        });
        address
    }

    fn shared() -> Shared {
        Arc::new(Mutex::new(Progress::default()))
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn a_catalog_is_downloaded_from_a_server_into_the_catalog_folder() {
        let client = Client::new(
            &file_server(vec![("gaia_photometry", b"gaia colors")]),
            None,
        );
        let folder = tempfile::tempdir().unwrap();
        let catalogs = folder.path().join("catalogs");
        let file = served(
            "gaia_photometry",
            "catalog",
            "stars-gaia-photometry.bin",
            11,
        );
        // The partial file of an older copy is in the folder.
        std::fs::create_dir_all(&catalogs).unwrap();
        std::fs::write(catalogs.join(".stars-gaia-photometry.bin.9-0.part"), b"old").unwrap();

        // A person's Stop leaves nothing behind for the next install.
        let stopped = shared();
        stopped.lock().unwrap().stopped = true;
        assert_eq!(
            catalog_from_server(&client, &file, &catalogs, &stopped),
            Ok(End::Stopped)
        );
        assert_eq!(names_in(&catalogs), Vec::<String>::new());

        let progress = shared();
        let end = catalog_from_server(&client, &file, &catalogs, &progress).unwrap();
        assert!(
            matches!(&end, End::Done(said) if said.contains("11 bytes")),
            "{end:?}"
        );
        assert_eq!(names_in(&catalogs), ["stars-gaia-photometry.bin"]);
        assert_eq!(
            std::fs::read(catalogs.join("stars-gaia-photometry.bin")).unwrap(),
            b"gaia colors"
        );
        assert_eq!(progress.lock().unwrap().bytes, Some((11, 11)));

        // A file the server no longer has fails with the server's reason,
        // and a name Studio would not write is refused before any request.
        let gone = served("blind_index", "catalog", "blind-gaia16.idx", 5);
        let why = catalog_from_server(&client, &gone, &catalogs, &shared()).unwrap_err();
        assert!(why.contains("no longer has blind-gaia16.idx"), "{why}");
        let unsafe_name = served("gaia_photometry", "catalog", "../escape.bin", 11);
        assert!(catalog_from_server(&client, &unsafe_name, &catalogs, &shared()).is_err());
        assert!(!folder.path().join("escape.bin").exists());
    }

    #[test]
    fn a_server_s_noise_model_is_moved_into_place_once_every_file_is_whole() {
        let client = Client::new(
            &file_server(vec![
                ("noise_model/v1/card.json", b"{}"),
                ("noise_model/v1/model.onnx", b"weights"),
            ]),
            None,
        );
        let folder = tempfile::tempdir().unwrap();
        let models = folder.path().join("models");
        let files = [
            served("noise_model/v1/card.json", "noise_model", "v1/card.json", 2),
            served(
                "noise_model/v1/model.onnx",
                "noise_model",
                "v1/model.onnx",
                7,
            ),
        ];
        // Stopped: no model, and nothing gathered for one.
        let stopped = shared();
        stopped.lock().unwrap().stopped = true;
        assert_eq!(
            model_from_server(&client, &files, &models, "noise model", &stopped),
            Ok(End::Stopped)
        );
        assert_eq!(names_in(&models), Vec::<String>::new());

        // An older copy of the model is replaced whole.
        std::fs::create_dir_all(models.join("v1")).unwrap();
        std::fs::write(models.join("v1").join("old.onnx"), b"old").unwrap();
        let end = model_from_server(&client, &files, &models, "noise model", &shared()).unwrap();
        assert!(
            matches!(&end, End::Done(said) if said.contains("v1")),
            "{end:?}"
        );
        assert_eq!(names_in(&models), ["v1"]);
        assert_eq!(names_in(&models.join("v1")), ["card.json", "model.onnx"]);
        assert_eq!(
            std::fs::read(models.join("v1/model.onnx")).unwrap(),
            b"weights"
        );

        // A model one of whose files the server lacks is not installed.
        let more = [
            served("noise_model/v2/card.json", "noise_model", "v2/card.json", 2),
            served(
                "noise_model/v2/absent.onnx",
                "noise_model",
                "v2/absent.onnx",
                7,
            ),
        ];
        let client = Client::new(
            &file_server(vec![("noise_model/v2/card.json", b"{}")]),
            None,
        );
        assert!(model_from_server(&client, &more, &models, "noise model", &shared()).is_err());
        assert!(!models.join("v2").exists());

        // A sharpen model gathers in a folder of its own beside the noise
        // model's, and is moved into place the same way.
        let client = Client::new(
            &file_server(vec![
                ("sharpen_model/s1/card.json", b"{}"),
                ("sharpen_model/s1/body-f32.onnx", b"body"),
            ]),
            None,
        );
        let sharpen = [
            served(
                "sharpen_model/s1/card.json",
                "sharpen_model",
                "s1/card.json",
                2,
            ),
            served(
                "sharpen_model/s1/body-f32.onnx",
                "sharpen_model",
                "s1/body-f32.onnx",
                4,
            ),
        ];
        let progress = shared();
        let end = model_from_server(&client, &sharpen, &models, "sharpen model", &progress);
        assert!(
            matches!(&end, Ok(End::Done(said)) if said.contains("s1")),
            "{end:?}"
        );
        assert_eq!(
            progress.lock().unwrap().line,
            "Installing the sharpen model…"
        );
        // The noise model stays, and what the failed install gathered is
        // kept for its next try.
        assert_eq!(names_in(&models), [".incoming-noise-model", "s1", "v1"]);
        assert_eq!(names_in(&models.join("s1")), ["body-f32.onnx", "card.json"]);
    }

    #[test]
    fn sizes_and_reasons_read_as_a_person_expects() {
        assert_eq!(size_words(995), "995 bytes");
        assert_eq!(size_words(476_281_780), "476 MB");
        assert_eq!(size_words(1_541_288_228), "1.54 GB");
        assert!(settings_installs(
            "the Gaia photometry catalog (stars-gaia-photometry.bin) is not installed; looked in /x"
        ));
        assert!(settings_installs(
            "The Seiza noise model cannot run here: the model's files are not on this computer. Install it in PSF Studio's Settings, under Catalogs and models"
        ));
        assert!(!settings_installs("too few stars matched the catalog"));
        for item in Item::ALL {
            assert_eq!(Item::from_key(item.key()), Some(item));
        }
    }
}
