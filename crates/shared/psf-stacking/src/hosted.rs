//! The folder names and small rules the calibration library shares with
//! PSF Guard's server. Each lived in a server module before this crate
//! existed, and the server re-exports it from there.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The Seiza release whose stacking output this build reproduces. Stack
/// ids, checkpoints, reference scores and calibration masters key on it
/// rather than on the crate version, so a Seiza upgrade that changes no
/// output keeps every stack and master. Seiza moves it when its stacking
/// output changes, and holds it there with a test.
pub const SEIZA_STACKING_OUTPUT_VERSION: &str = seiza_stacking::OUTPUT_VERSION;

/// The folder below a calibration root that holds generated masters.
pub const CALIBRATION_MASTERS: &str = "calibration-masters";

/// `<calibration_root>/calibration-masters`.
pub fn calibration_masters(calibration_root: &Path) -> PathBuf {
    calibration_root.join(CALIBRATION_MASTERS)
}

/// The folder a storage root keeps removed rejects in until they are
/// deleted for good. A directory scan skips it.
pub const TRASH_DIR: &str = ".psf-guard-trash";

/// `path` made absolute, with `.` and `..` resolved by name. Nothing is
/// read from disk, so a path that does not exist normalizes too.
pub fn normalized(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut clean = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    clean
}

/// Whether two paths name the same folder, made absolute against the
/// working directory and with `.` and `..` resolved, without touching the
/// disk: either may not exist yet.
pub fn same_folder(left: &Path, right: &Path) -> bool {
    normalized(left) == normalized(right)
}

/// Whether one folder is inside the other, or they are the same.
pub fn overlaps(left: &Path, right: &Path) -> bool {
    let (left, right) = (normalized(left), normalized(right));
    left.starts_with(&right) || right.starts_with(&left)
}

/// How often serving a cached file moves its access time: well inside the
/// time the cache budget counts as recent, so a preview on someone's screen
/// always reads as recent.
const TOUCH_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Mark a cached file as just used, so the cache budget culls it last.
pub fn note_served(path: &Path) {
    let now = SystemTime::now();
    let stale = std::fs::metadata(path)
        .and_then(|metadata| metadata.accessed())
        .ok()
        .and_then(|accessed| now.duration_since(accessed).ok())
        .is_none_or(|age| age >= TOUCH_INTERVAL);
    if !stale {
        return;
    }
    // Only the access time moves: previews are identified by their content
    // and the modification time feeds the ETag.
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_times(std::fs::FileTimes::new().set_accessed(now));
    }
}

/// Where in the UTC day this catalog's nights are split, in seconds after
/// 00:00 UTC: the middle of the longest stretch of the day in which nothing
/// was ever captured. A site west of Greenwich captures in the small hours
/// UTC and is quiet around 18:00 UTC; a site far east captures around noon
/// UTC and is quiet around 03:00. The catalog does not record its site, and
/// this needs none. A catalog that captured in every hour, or none, splits
/// at noon UTC.
pub fn night_boundary(captures: impl IntoIterator<Item = i64>) -> i64 {
    let mut busy = [false; 24];
    let mut any = false;
    for at in captures {
        busy[(at.rem_euclid(86_400) / 3_600) as usize] = true;
        any = true;
    }
    if !any || busy.iter().all(|hour| *hour) {
        return 12 * 3_600;
    }
    // The longest circular run of quiet hours, earliest start winning ties.
    let mut best: Option<(usize, usize)> = None;
    for start in 0..24 {
        if busy[start] || !busy[(start + 23) % 24] {
            continue;
        }
        let mut length = 0;
        while length < 24 && !busy[(start + length) % 24] {
            length += 1;
        }
        if best.is_none_or(|(_, longest)| length > longest) {
            best = Some((start, length));
        }
    }
    let (start, length) = best.unwrap_or((12, 0));
    ((start * 3_600 + length * 1_800) % 86_400) as i64
}

/// The civil date a capture's night began on, for a catalog whose nights
/// split `boundary` seconds after 00:00 UTC: a local evening and the small
/// hours that follow it share one key.
pub fn night_of(captured_at: i64, boundary: i64) -> String {
    chrono::DateTime::from_timestamp(captured_at - boundary, 0)
        .map(|at| at.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| captured_at.to_string())
}

/// [`night_boundary`] over every light the catalog records.
pub fn catalog_night_boundary(conn: &rusqlite::Connection) -> rusqlite::Result<i64> {
    let mut statement =
        conn.prepare("SELECT acquireddate FROM acquiredimage WHERE acquireddate IS NOT NULL")?;
    let times = statement
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(night_boundary(times))
}

/// How an export arranges its files under the destination root.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ExportLayout {
    /// PSF Guard's own tree, grouped by target first:
    /// `<target>/LIGHT/<filter>/`, `<target>/FLAT/<filter>/`, and `BIAS/`,
    /// `DARK/`, `DARKFLAT/` at the root.
    #[default]
    Standard,
    /// One root per frame type, which is what WeightedBatchPreprocessing
    /// wants: `lights/`, `flats/`, `darks/`, `bias/`.
    ///
    /// Dark flats live under `darks/` beside the lights' darks, because WBPP
    /// has no dark-flat type — it matches a dark to a flat by exposure like
    /// any other. Keeping them apart, as the standard layout does, means
    /// adding one folder to WBPP twice.
    Wbpp,
}

/// The grouping keyword the WBPP layout writes into paths, and hands WBPP
/// as `keywords=SESSION`. WBPP reads a keyword's value out of a path
/// component shaped `SESSION_<value>`, and pairs lights with the flats
/// whose value matches; bias and darks carry no value and serve every
/// session.
pub const SESSION_KEYWORD: &str = "SESSION";

/// The path component that carries a session label to WBPP.
pub fn session_component(label: &str) -> String {
    format!("{SESSION_KEYWORD}_{}", sanitize_component(label))
}

/// Make a name safe as a single path component (target and filter names are
/// free text in the scheduler DB).
pub fn sanitize_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed
    }
}

/// Stack outputs and their indices, below the stack root.
pub const STACKS: &str = "stack-previews";

/// Folders below [`STACKS`] that are not stack jobs.
pub mod stack_kind {
    pub const COLOR: &str = "color";
    pub const COLOR_INPUTS: &str = "color-inputs";
    pub const STRETCH: &str = "stretch";
    pub const DECONVOLUTION: &str = "deconvolution";
    pub const RC_ASTRO: &str = "rc-astro";
    pub const ARTIFACT_SEARCHES: &str = "artifact-searches";
    pub const REFERENCE_SCORES: &str = "reference-scores";
    pub const RESUME: &str = "resume";
}

/// `<stack_root>/stack-previews`.
pub fn stacks(stack_root: &Path) -> PathBuf {
    stack_root.join(STACKS)
}

/// `<stack_root>/stack-previews/<kind>`, for one of [`stack_kind`].
pub fn stack_folder(stack_root: &Path, kind: &str) -> PathBuf {
    stacks(stack_root).join(kind)
}

/// Saved stretch and processing choices per stack, below the stack root.
pub const STACK_PROCESSING: &str = "stack-processing";
/// Scratch files a stack's final pass keeps while it runs, below the stack
/// root: one folder per pass, which Seiza removes when the pass ends.
pub const STACK_SCRATCH: &str = "stack-scratch";

/// The canvas each target's fused stacks are placed on, below the stack
/// root.
pub const STACK_CANVASES: &str = "stack-canvases";

/// `<stack_root>/stack-canvases`.
pub fn stack_canvases(stack_root: &Path) -> PathBuf {
    stack_root.join(STACK_CANVASES)
}

/// `<stack_root>/stack-scratch`.
pub fn stack_scratch(stack_root: &Path) -> PathBuf {
    stack_root.join(STACK_SCRATCH)
}

/// `<stack_root>/stack-processing`.
pub fn stack_processing(stack_root: &Path) -> PathBuf {
    stack_root.join(STACK_PROCESSING)
}

/// Wrap a rotation difference into (-90, 90]: a half turn is the same
/// framing, since a meridian flip turns the field by exactly that.
pub fn wrap_half_turn(degrees: f64) -> f64 {
    let wrapped = (degrees + 90.0).rem_euclid(180.0) - 90.0;
    if wrapped <= -90.0 {
        wrapped + 180.0
    } else {
        wrapped
    }
}

/// A volume's space as `df` reports it.
#[derive(Debug, Clone, Copy)]
pub struct Usage {
    pub total: u64,
    pub used: u64,
    /// What an unprivileged writer may still use.
    pub available: u64,
}

impl Usage {
    pub fn percent(&self) -> f64 {
        let usable = self.used + self.available;
        if usable == 0 {
            0.0
        } else {
            self.used as f64 * 100.0 / usable as f64
        }
    }

    /// Bytes to free to bring use down to `percent`.
    pub fn bytes_over(&self, percent: f64) -> u64 {
        let usable = (self.used + self.available) as f64;
        let allowed = usable * percent / 100.0;
        (self.used as f64 - allowed).max(0.0) as u64
    }
}

/// The bytes the files under `path` take, or the file's size when `path`
/// is a file. Links are not followed, and what cannot be read counts as
/// nothing.
pub fn tree_bytes(path: &Path) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !metadata.is_dir() {
        return metadata.len();
    }
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| tree_bytes(&entry.path()))
                .sum()
        })
        .unwrap_or(0)
}

/// Bytes free to this process on the volume holding `path`, when the
/// platform says.
pub fn available_bytes(path: &Path) -> Option<u64> {
    volume_usage(path).map(|usage| usage.available)
}

/// Bytes free on the volume that holds `path` or, when `path` does not
/// exist yet, its nearest parent that does: room for files a run is about
/// to write there.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    available_bytes(probe)
}

#[cfg(unix)]
pub fn volume_usage(path: &Path) -> Option<Usage> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid NUL-terminated path and a zeroed statvfs to fill.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    let block = stats.f_frsize as u64;
    let total = stats.f_blocks as u64 * block;
    let free = stats.f_bfree as u64 * block;
    Some(Usage {
        total,
        used: total.saturating_sub(free),
        available: stats.f_bavail as u64 * block,
    })
}

#[cfg(windows)]
pub fn volume_usage(path: &Path) -> Option<Usage> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: a NUL-terminated path and three writable counters.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            &mut total,
            &mut free,
        )
    } == 0
    {
        return None;
    }
    Some(Usage {
        total,
        available,
        used: total.saturating_sub(free),
    })
}

#[cfg(not(any(unix, windows)))]
pub fn volume_usage(_path: &Path) -> Option<Usage> {
    None
}
