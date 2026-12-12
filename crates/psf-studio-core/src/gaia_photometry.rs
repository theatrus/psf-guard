//! The Gaia catalogs a color calibration measures stars against.
//!
//! Three kinds of catalog can be installed:
//!
//! - the Gaia DR3 photometry catalog (`stars-gaia-photometry.bin`): every
//!   star to G 15, with calibrators to G 13;
//! - a Gaia DR4 science catalog (`gaia-dr4.bin`): each star's photometry
//!   with its uncertainties, for the whole sky or for one region, to the
//!   depth Seiza published it at;
//! - Gaia DR4 sky cells (`gaia-dr4-g20-science-pixel-NNNNNNNN.bin`): the
//!   same to G 20, one file for each of the 768 cells the sky is divided
//!   into.
//!
//! A DR4 catalog also gives the XP spectra of the sky cells whose packs
//! (`gaia-dr4-xp-pixel-NNNNNNNN.bin`) are installed beside it.
//!
//! [`GaiaPhotometry`] holds what is installed. A calibration measures
//! against the catalog whose calibrators reach the faintest stars among
//! those that cover the whole image ([`GaiaPhotometry::for_image`]). A
//! regional catalog does not cover an image outside its region, and a sky
//! cell does not cover an image that crosses its edge.

use seiza::catalog::gaia_dr4::GaiaDr4Catalog;
use seiza::catalog::PhotometryCatalog;
use seiza_compose::GaiaColors;

pub use crate::prepare::GaiaRelease;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The Gaia DR3 photometry catalog's file name.
pub const GAIA_PHOTOMETRY_FILE: &str = "stars-gaia-photometry.bin";

/// A Gaia DR4 science catalog's file name, as Seiza installs it.
pub const GAIA_DR4_FILE: &str = "gaia-dr4.bin";

/// How a Gaia DR4 sky cell's file name starts and ends, as Seiza installs
/// it: the cell's number, eight digits, is between them.
const DR4_CELL_FILE: (&str, &str) = ("gaia-dr4-g20-science-pixel-", ".bin");

/// How a Gaia DR4 XP pack's file name starts and ends.
const DR4_XP_PACK_FILE: (&str, &str) = ("gaia-dr4-xp-pixel-", ".bin");

/// The faintest calibrator the DR3 photometry catalog gives: Seiza fits
/// stars two magnitudes brighter than the catalog's faintest, G 15.
const DR3_CALIBRATOR_LIMIT: f32 = 13.0;

/// How much brighter than a DR4 catalog's faintest star its faintest
/// calibrator is, and the faintest a calibrator may be: Seiza's rule, so
/// that every neighbor that could disturb a calibrator is in the catalog.
const DR4_CALIBRATOR_MARGIN: f32 = 3.0;
const DR4_FAINTEST_CALIBRATOR: f32 = 20.0;

/// The faintest calibrator a DR4 catalog to G `limit` gives.
fn dr4_calibrator_limit(limit: f32) -> f32 {
    (limit - DR4_CALIBRATOR_MARGIN).min(DR4_FAINTEST_CALIBRATOR)
}

/// Where the installed Gaia catalogs are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GaiaFiles {
    /// The catalog Seiza finds first: a DR4 science catalog when one is
    /// installed, else the DR3 photometry catalog.
    pub primary: PathBuf,
    /// The DR3 photometry catalog, when `primary` is not it and it is
    /// installed too.
    pub dr3: Option<PathBuf>,
    /// The DR4 sky cells installed, sorted.
    pub cells: Vec<PathBuf>,
}

impl GaiaFiles {
    /// One catalog file and nothing else.
    pub fn only(primary: &Path) -> Self {
        Self {
            primary: primary.to_path_buf(),
            dr3: None,
            cells: Vec::new(),
        }
    }

    /// The catalog at `primary` with what is installed with it in
    /// `folders`: the DR3 photometry catalog, from the first folder that
    /// holds it, and the DR4 sky cells of every folder.
    pub fn in_folders(primary: &Path, folders: &[PathBuf]) -> Self {
        let dr3 = folders
            .iter()
            .map(|folder| folder.join(GAIA_PHOTOMETRY_FILE))
            .find(|path| path.is_file())
            .filter(|path| path != primary);
        let mut cells: Vec<PathBuf> = folders
            .iter()
            .flat_map(|folder| named_in(folder, DR4_CELL_FILE))
            .filter(|path| path != primary)
            .collect();
        cells.sort();
        cells.dedup();
        Self {
            primary: primary.to_path_buf(),
            dr3,
            cells,
        }
    }

    /// What identifies, in a cache key, the files a calibration reads
    /// besides `primary` itself: the DR4 sky cells, the XP packs of every
    /// DR4 catalog, and the DR3 catalog a DR4 one is installed with.
    /// `None` when the DR3 photometry catalog is all that is installed: it
    /// reads nothing else, so a key made before DR4 catalogs stays the
    /// same.
    pub fn companions_identity(&self) -> Option<String> {
        let primary_is_dr4 = is_dr4(&self.primary);
        if !primary_is_dr4 && self.cells.is_empty() {
            return None;
        }
        let mut packs: Vec<PathBuf> = primary_is_dr4
            .then_some(&self.primary)
            .into_iter()
            .chain(&self.cells)
            .flat_map(|catalog| xp_packs(catalog))
            .collect();
        packs.sort();
        packs.dedup();
        let mut parts: Vec<String> = self
            .cells
            .iter()
            .chain(&packs)
            .filter_map(|path| file_identity(path))
            .collect();
        parts.extend(
            self.dr3
                .as_deref()
                .and_then(file_identity)
                .map(|identity| format!("dr3={identity}")),
        );
        Some(parts.join(";"))
    }
}

/// The files of `folder` whose names start and end as `named` says.
fn named_in(folder: &Path, (start, end): (&str, &str)) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(start) && name.ends_with(end))
        })
        .collect()
}

/// The installed Gaia catalogs, open. It holds at least one.
pub struct GaiaPhotometry {
    dr3: Option<PhotometryCatalog>,
    /// The DR4 science catalog and the sky cells.
    dr4: Vec<GaiaDr4Catalog>,
    /// [`GaiaFiles::companions_identity`] of the files as they were opened.
    companions: Option<String>,
}

impl GaiaPhotometry {
    /// The DR3 photometry catalog alone.
    pub fn dr3(catalog: PhotometryCatalog) -> Self {
        Self {
            dr3: Some(catalog),
            dr4: Vec::new(),
            companions: None,
        }
    }

    /// Opens the installed catalogs. The catalog at `files.primary` must
    /// open, as either release. A DR3 catalog or a sky cell installed with
    /// it that cannot be read is logged and left out: the others still
    /// calibrate.
    pub fn open(files: &GaiaFiles) -> Result<Self, String> {
        let unreadable = |path: &Path, error: std::io::Error| {
            format!(
                "the Gaia photometry catalog {} could not be read: {error}",
                path.display()
            )
        };
        // Read before a DR4 catalog opens its packs, so that a pack
        // installed meanwhile makes these catalogs out of date.
        let companions = files.companions_identity();
        let logged = |path: &Path, error: std::io::Error| {
            tracing::warn!("{}", unreadable(path, error));
        };
        let mut dr3 = None;
        let mut dr4 = Vec::new();
        // The DR3 reader is tried first, as Seiza does, and its error is the
        // one reported: a file that is neither is most often a damaged DR3
        // catalog.
        match PhotometryCatalog::open(&files.primary) {
            Ok(catalog) => dr3 = Some(catalog),
            Err(error) => match GaiaDr4Catalog::open(&files.primary) {
                Ok(catalog) => dr4.push(catalog),
                Err(_) => return Err(unreadable(&files.primary, error)),
            },
        }
        if dr3.is_none()
            && let Some(path) = &files.dr3
        {
            dr3 = PhotometryCatalog::open(path)
                .map_err(|error| logged(path, error))
                .ok();
        }
        for path in &files.cells {
            match GaiaDr4Catalog::open(path) {
                Ok(catalog) => dr4.push(catalog),
                Err(error) => logged(path, error),
            }
        }
        Ok(Self {
            dr3,
            dr4,
            companions,
        })
    }

    /// What identified the other files read with the primary catalog when
    /// they were opened ([`GaiaFiles::companions_identity`]): `None` for
    /// the DR3 catalog alone.
    pub fn companions(&self) -> Option<&str> {
        self.companions.as_deref()
    }

    /// The faintest G magnitude of each open DR4 catalog, the deepest
    /// first.
    pub fn dr4_limits(&self) -> Vec<f32> {
        let mut limits: Vec<f32> = self
            .dr4
            .iter()
            .map(|catalog| catalog.coverage().max_mag)
            .collect();
        limits.sort_by(|a, b| b.total_cmp(a));
        limits
    }

    /// The releases of the open catalogs, in the order [`Self::in_order`]
    /// gives them.
    pub fn releases(&self) -> Vec<GaiaRelease> {
        self.in_order()
            .into_iter()
            .map(|(release, _)| release)
            .collect()
    }

    /// The open catalogs, the one whose calibrators reach the faintest
    /// stars first. The DR3 catalog comes before a DR4 catalog whose
    /// calibrators reach no fainter. There is always one.
    pub fn in_order(&self) -> Vec<(GaiaRelease, GaiaColors<'_>)> {
        let mut order: Vec<(f32, GaiaRelease, GaiaColors<'_>)> = self
            .dr3
            .iter()
            .map(|catalog| {
                (
                    DR3_CALIBRATOR_LIMIT,
                    GaiaRelease::Dr3,
                    GaiaColors::Catalog(catalog),
                )
            })
            .chain(self.dr4.iter().map(|catalog| {
                (
                    dr4_calibrator_limit(catalog.coverage().max_mag),
                    GaiaRelease::Dr4,
                    GaiaColors::Dr4Catalog(catalog),
                )
            }))
            .collect();
        // The sort keeps catalogs of equal reach in the order above.
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        order
            .into_iter()
            .map(|(_, release, colors)| (release, colors))
            .collect()
    }

    /// The catalog that calibrates a `width` × `height` image solved by
    /// `wcs`: the first of [`Self::in_order`] that covers the image. The
    /// DR3 catalog covers every image. When none covers the image, the
    /// first is returned, and a calibration against it says why it cannot
    /// run.
    pub fn for_image(
        &self,
        wcs: &seiza::Wcs,
        width: usize,
        height: usize,
    ) -> (GaiaRelease, GaiaColors<'_>) {
        let mut order = self.in_order();
        let covering = order.iter().position(|(release, colors)| {
            if matches!(colors, GaiaColors::Catalog(_)) {
                return true;
            }
            match colors.stars_on(wcs, width, height, seiza_compose::GaiaColorUse::Calibrate) {
                Ok(_) => true,
                Err(error) => {
                    tracing::debug!(
                        "the {} catalog does not serve this image: {error}",
                        release.label()
                    );
                    false
                }
            }
        });
        order.remove(covering.unwrap_or(0))
    }
}

/// The numbers of the published Gaia DR4 sky cells that a `width` ×
/// `height` image solved by `wcs` touches, sorted: the cells a calibration
/// against DR4 reads. An image inside one cell touches that cell alone,
/// and that cell's catalog serves it.
///
/// Seiza widens a calibration's catalog query for proper motion when the
/// calibration is given an observation epoch, and an image near a cell
/// edge then needs more cells. PSF Guard's calibrations give none
/// ([`GaiaPhotometry::for_image`] chooses a catalog without one too), so
/// the cells here are asked for without one. A calibration that passes an
/// epoch must ask for its cells with the same year.
pub fn dr4_cells(wcs: &seiza::Wcs, width: usize, height: usize) -> Vec<u16> {
    seiza_compose::gaia_dr4_cells(wcs, width, height, None)
        .into_iter()
        .filter_map(|cell| u16::try_from(cell.pixel).ok())
        .collect()
}

/// Whether the file at `path` is a Gaia DR4 science catalog, by the first
/// bytes of the file. `false` for a file that cannot be read.
pub fn is_dr4(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 7];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"SEIZAG4"
}

/// The XP packs Seiza reads with the DR4 catalog at `catalog`: the files
/// `gaia-dr4-xp-pixel-NNNNNNNN.bin` in its folder, and every `.bin` file in
/// the folder named as the catalog with the extension `xp`. Sorted.
pub fn xp_packs(catalog: &Path) -> Vec<PathBuf> {
    let mut packs = catalog
        .parent()
        .map(|folder| named_in(folder, DR4_XP_PACK_FILE))
        .unwrap_or_default();
    packs.extend(named_in(&catalog.with_extension("xp"), ("", ".bin")));
    packs.sort();
    packs
}

/// A file's name, size and modification time, as a cache key holds them.
fn file_identity(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs());
    Some(format!(
        "{}:{}:{modified}",
        path.file_name()?.to_string_lossy(),
        metadata.len()
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use seiza::catalog::gaia_dr4::{GaiaDr4Cone, GaiaDr4Star};

    /// Writes a regional DR4 catalog of `stars` to `path`, covering
    /// `radius_deg` about `(ra, dec)` to G `max_mag`.
    pub(crate) fn write_dr4(
        path: &Path,
        (ra, dec): (f64, f64),
        radius_deg: f64,
        max_mag: f32,
        stars: Vec<GaiaDr4Star>,
    ) {
        let file = std::fs::File::create(path).unwrap();
        GaiaDr4Catalog::write_regional(
            std::io::BufWriter::new(file),
            GaiaDr4Cone {
                ra,
                dec,
                radius_deg,
                max_mag,
            },
            stars,
        )
        .unwrap();
    }

    /// Writes an empty DR3 photometry catalog to `path`.
    pub(crate) fn write_dr3(path: &Path) {
        seiza::catalog::PhotometryCatalogBuilder::new(90, 2016.0, "test")
            .write_to(path)
            .unwrap();
    }

    /// The files of a folder that holds a catalog at `primary` and what
    /// else is installed there.
    fn files(primary: &Path) -> GaiaFiles {
        GaiaFiles::in_folders(primary, &[primary.parent().unwrap().to_path_buf()])
    }

    #[test]
    fn a_deep_dr4_catalog_is_tried_before_dr3_and_a_shallow_one_after() {
        let folder = tempfile::tempdir().unwrap();
        let dr3 = folder.path().join(GAIA_PHOTOMETRY_FILE);
        write_dr3(&dr3);
        for (limit, order) in [
            (17.0, [GaiaRelease::Dr4, GaiaRelease::Dr3]),
            // Calibrators to G 10 only: DR3's reach G 13.
            (13.0, [GaiaRelease::Dr3, GaiaRelease::Dr4]),
            // Calibrators to G 13, as DR3's: DR3 keeps its place.
            (16.0, [GaiaRelease::Dr3, GaiaRelease::Dr4]),
        ] {
            let dr4 = folder.path().join(GAIA_DR4_FILE);
            write_dr4(&dr4, (30.0, 10.0), 1.0, limit, Vec::new());
            let both = GaiaPhotometry::open(&files(&dr4)).unwrap();
            assert_eq!(both.releases(), order, "DR4 to G {limit}");
            assert_eq!(both.dr4_limits(), [limit]);
            let alone = GaiaPhotometry::open(&GaiaFiles::only(&dr4)).unwrap();
            assert_eq!(alone.releases(), [GaiaRelease::Dr4]);
        }
        let only_dr3 = GaiaPhotometry::open(&files(&dr3)).unwrap();
        assert_eq!(only_dr3.releases(), [GaiaRelease::Dr3]);
        assert!(only_dr3.dr4_limits().is_empty());
    }

    /// Sky cells installed beside the DR3 catalog, or beside a DR4
    /// catalog, are opened with it, and the deepest catalog is first.
    #[test]
    fn sky_cells_are_opened_with_the_catalog_they_are_installed_beside() {
        let folder = tempfile::tempdir().unwrap();
        let dr3 = folder.path().join(GAIA_PHOTOMETRY_FILE);
        write_dr3(&dr3);
        let cell = folder
            .path()
            .join("gaia-dr4-g20-science-pixel-00000211.bin");
        write_dr4(&cell, (30.0, 10.0), 1.0, 20.0, Vec::new());
        // A file that is no catalog is left out, and the others still open.
        let damaged = folder
            .path()
            .join("gaia-dr4-g20-science-pixel-00000212.bin");
        std::fs::write(&damaged, b"not a catalog").unwrap();

        let beside_dr3 = files(&dr3);
        assert_eq!(beside_dr3.dr3, None);
        assert_eq!(beside_dr3.cells, [cell.clone(), damaged.clone()]);
        let open = GaiaPhotometry::open(&beside_dr3).unwrap();
        assert_eq!(open.releases(), [GaiaRelease::Dr4, GaiaRelease::Dr3]);
        assert_eq!(open.dr4_limits(), [20.0]);

        let dr4 = folder.path().join(GAIA_DR4_FILE);
        write_dr4(&dr4, (30.0, 10.0), 1.0, 17.0, Vec::new());
        let beside_dr4 = files(&dr4);
        assert_eq!(beside_dr4.dr3, Some(dr3));
        let open = GaiaPhotometry::open(&beside_dr4).unwrap();
        assert_eq!(
            open.releases(),
            [GaiaRelease::Dr4, GaiaRelease::Dr4, GaiaRelease::Dr3]
        );
        assert_eq!(open.dr4_limits(), [20.0, 17.0]);
    }

    #[test]
    fn a_file_that_is_neither_catalog_is_reported_by_its_path() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(GAIA_DR4_FILE);
        std::fs::write(&path, b"not a catalog").unwrap();
        let error = GaiaPhotometry::open(&GaiaFiles::only(&path)).err().unwrap();
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(!is_dr4(&path));
        assert!(!is_dr4(&folder.path().join("missing.bin")));
    }

    #[test]
    fn the_catalogs_key_changes_with_the_packs_the_cells_and_the_dr3_catalog() {
        let folder = tempfile::tempdir().unwrap();
        let dr3 = folder.path().join(GAIA_PHOTOMETRY_FILE);
        write_dr3(&dr3);
        // A DR3 catalog alone reads nothing else.
        assert_eq!(files(&dr3).companions_identity(), None);

        let dr4 = folder.path().join(GAIA_DR4_FILE);
        write_dr4(&dr4, (30.0, 10.0), 1.0, 17.0, Vec::new());
        assert!(is_dr4(&dr4));
        assert_eq!(GaiaFiles::only(&dr4).companions_identity().unwrap(), "");
        let with_dr3 = files(&dr4).companions_identity().unwrap();
        assert!(
            with_dr3.starts_with("dr3=stars-gaia-photometry.bin:"),
            "{with_dr3}"
        );

        // A pack beside the catalog, and one in its `xp` folder.
        let beside = folder.path().join("gaia-dr4-xp-pixel-00000168.bin");
        std::fs::write(&beside, b"pack").unwrap();
        let inside = folder.path().join("gaia-dr4.xp");
        std::fs::create_dir(&inside).unwrap();
        std::fs::write(inside.join("fetched.bin"), b"another").unwrap();
        std::fs::write(folder.path().join("unrelated.bin"), b"no").unwrap();
        assert_eq!(xp_packs(&dr4), [beside.clone(), inside.join("fetched.bin")]);
        let with_packs = files(&dr4).companions_identity().unwrap();
        assert_ne!(with_packs, with_dr3);
        assert!(
            with_packs.contains("gaia-dr4-xp-pixel-00000168.bin:4:"),
            "{with_packs}"
        );
        assert!(with_packs.contains("fetched.bin:7:"), "{with_packs}");
        assert!(!with_packs.contains("unrelated"), "{with_packs}");

        // A sky cell, beside a DR4 catalog and beside the DR3 one.
        let cell = folder
            .path()
            .join("gaia-dr4-g20-science-pixel-00000168.bin");
        write_dr4(&cell, (30.0, 10.0), 1.0, 20.0, Vec::new());
        let with_cell = files(&dr4).companions_identity().unwrap();
        assert_ne!(with_cell, with_packs);
        assert!(
            with_cell.contains("gaia-dr4-g20-science-pixel-00000168.bin:"),
            "{with_cell}"
        );
        std::fs::remove_file(&dr4).unwrap();
        let beside_dr3 = files(&dr3).companions_identity().unwrap();
        assert!(
            beside_dr3.contains("gaia-dr4-g20-science-pixel-00000168.bin:"),
            "{beside_dr3}"
        );
        // The pack is read with the cell; the DR3 catalog is the primary.
        assert!(
            beside_dr3.contains("gaia-dr4-xp-pixel-00000168.bin:4:"),
            "{beside_dr3}"
        );
        assert!(!beside_dr3.contains("dr3="), "{beside_dr3}");
    }
}
