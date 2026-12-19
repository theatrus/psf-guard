//! What a WBPP run leaves in its output folder: master lights in `master/`
//! and the run's log in `logs/`.
//!
//! A folder import finds master lights among the files it scans; WBPP's log
//! beside them says which lights each master integrated. Those lights tell
//! PSF Guard which target a master belongs to more reliably than the
//! master's OBJECT keyword, which WBPP copies from one frame and which can
//! be anything the capture program wrote.

use std::path::{Path, PathBuf};

/// What a master light's name says. WBPP writes, for example,
/// `masterLight_BIN-1_6248x4176_EXPOSURE-75.00s_FILTER-L_mono_autocrop.xisf`.
#[derive(Debug, Clone, PartialEq)]
pub struct MasterName {
    pub filter: String,
    pub exposure_seconds: Option<f64>,
    pub drizzle: bool,
    pub autocrop: bool,
}

pub fn parse_master_name(file_name: &str) -> Option<MasterName> {
    let stem = file_name
        .strip_suffix(".xisf")
        .or_else(|| file_name.strip_suffix(".fits"))
        .or_else(|| file_name.strip_suffix(".fit"))?;
    let rest = stem.strip_prefix("masterLight")?;
    let parts = rest
        .split('_')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let filter = parts
        .iter()
        .find_map(|part| part.strip_prefix("FILTER-"))
        .map(str::to_string)
        .unwrap_or_default();
    let exposure_seconds = parts
        .iter()
        .find_map(|part| part.strip_prefix("EXPOSURE-"))
        .and_then(|value| value.trim_end_matches('s').parse::<f64>().ok());
    Some(MasterName {
        filter,
        exposure_seconds,
        drizzle: parts.iter().any(|part| part.starts_with("drizzle")),
        autocrop: parts.contains(&"autocrop"),
    })
}

/// One master per filter and exposure. Without drizzle comes first, since
/// drizzle changes the scale and color composition aligns channels of one
/// scale; then cropped, since the edges WBPP crops are the thin ones.
pub fn choose_masters(files: &[PathBuf]) -> Vec<(PathBuf, MasterName)> {
    let mut chosen: Vec<(PathBuf, MasterName)> = Vec::new();
    let rank = |name: &MasterName| (name.drizzle, !name.autocrop);
    for path in files {
        let Some(name) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(parse_master_name)
        else {
            continue;
        };
        let key = |other: &MasterName| {
            other.filter == name.filter && other.exposure_seconds == name.exposure_seconds
        };
        match chosen.iter_mut().find(|(_, existing)| key(existing)) {
            Some(slot) if rank(&name) < rank(&slot.1) => *slot = (path.clone(), name),
            Some(_) => {}
            None => chosen.push((path.clone(), name)),
        }
    }
    chosen.sort_by(|left, right| left.1.filter.cmp(&right.1.filter));
    chosen
}

/// Whether a scanned frame is a master light WBPP wrote: an integration
/// whose name WBPP gave it, or, for a master renamed after the run, an
/// integration whose processing history names WBPP's host program and whose
/// image type says so. WBPP's local
/// normalization references (`LN_Reference_Light_...`) carry the same image
/// type, but they integrate only the best few lights and are not stacks to
/// keep.
pub fn is_master_light(frame: &crate::commands::import::headers::FrameMeta) -> bool {
    if frame.class.kind != psf_studio_core::image_io::FrameKind::Integration {
        return false;
    }
    let Some(name) = frame.path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if name.starts_with("LN_Reference") {
        return false;
    }
    parse_master_name(name).is_some()
        || (frame.class.producer == psf_studio_core::image_io::Producer::Pixinsight
            && frame
                .image_type
                .as_deref()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("MASTER LIGHT")))
}

/// The run folder a master came from: the folder holding WBPP's `master/`,
/// or the master's own folder when it was moved out of one.
pub fn output_dir_of(master: &Path) -> PathBuf {
    let parent = master.parent().unwrap_or_else(|| Path::new(""));
    let in_master = parent
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("master"));
    match (in_master, parent.parent()) {
        (true, Some(run)) => run.to_path_buf(),
        _ => parent.to_path_buf(),
    }
}

/// The run's log: the newest `.log` in the run folder's `logs/`. WBPP names
/// each log by the time the run started, and writes one per run.
pub fn find_log(output_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(output_dir.join("logs")).ok()?;
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
        })
        .max_by(|left, right| {
            let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
            modified(left)
                .cmp(&modified(right))
                .then_with(|| left.file_name().cmp(&right.file_name()))
        })
}

/// One master light the log records, with the lights it integrated.
#[derive(Debug, Clone, PartialEq)]
pub struct LoggedMaster {
    /// The master's file name.
    pub file: String,
    /// The integrated lights, as the base names of the raw frames
    /// (`2026-07-10_22-15-02_B_0000` for `..._0000_c_r.xisf`).
    pub frames: Vec<String>,
}

/// What a WBPP log says about the masters it wrote.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WbppLog {
    pub masters: Vec<LoggedMaster>,
}

impl WbppLog {
    /// The lights a master integrated. A cropped or drizzled master was
    /// made from the same lights as the master WBPP first wrote, so it is
    /// found by that master's name.
    pub fn frames_for(&self, master_file: &str) -> Option<&[String]> {
        let key = base_master_key(master_file);
        self.masters
            .iter()
            .find(|master| base_master_key(&master.file) == key)
            .map(|master| master.frames.as_slice())
    }
}

/// A master's name without its extension and WBPP's treatment marks.
fn base_master_key(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name);
    let mut parts = Vec::new();
    let mut tokens = stem.split('_').peekable();
    while let Some(token) = tokens.next() {
        if token == "autocrop" {
            continue;
        }
        if token == "drizzle" {
            // `drizzle_2x`: the factor follows.
            if tokens.peek().is_some_and(|next| next.ends_with('x')) {
                tokens.next();
            }
            continue;
        }
        if token.starts_with("drizzle") {
            continue;
        }
        parts.push(token);
    }
    parts.join("_")
}

/// The file name in a log path, across either separator: the log records
/// the paths of the machine that ran WBPP.
fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Read a WBPP log. Each light integration lists its frames
/// (`II.images = [ [true, "path", ...], ... ]`, `false` for a frame left
/// out) and ends by writing its master after `* Writing master Light
/// frame:`. Integrations that write no master, such as a local
/// normalization reference, are passed over.
pub fn parse_log(text: &str) -> WbppLog {
    let mut log = WbppLog::default();
    let mut in_integration = false;
    let mut frames: Vec<String> = Vec::new();
    let mut master_next = false;
    for line in text.lines() {
        // Every line starts with `[date time] `.
        let line = match line.split_once("] ") {
            Some((stamp, rest)) if stamp.starts_with('[') => rest,
            _ => line,
        }
        .trim();
        if line.starts_with("* Begin integration of Light frames") {
            in_integration = true;
            frames.clear();
            master_next = false;
            continue;
        }
        if !in_integration {
            continue;
        }
        if line.starts_with("* End integration of Light frames") {
            in_integration = false;
            continue;
        }
        if master_next {
            master_next = false;
            let file = file_name_of(line);
            if parse_master_name(file).is_some() && !frames.is_empty() {
                log.masters.push(LoggedMaster {
                    file: file.to_string(),
                    frames: std::mem::take(&mut frames),
                });
            }
            continue;
        }
        if line.starts_with("* Writing master Light frame") {
            master_next = true;
            continue;
        }
        if let Some(entry) = line.strip_prefix('[') {
            let mut fields = entry.splitn(3, ',');
            let enabled = fields.next().map(str::trim) == Some("true");
            let path = fields
                .next()
                .map(|field| field.trim().trim_matches('"'))
                .unwrap_or_default();
            if enabled && !path.is_empty() {
                let stem = Path::new(file_name_of(path))
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default();
                let base = psf_studio_core::image_io::derivative_base_stem(stem);
                if !base.is_empty() {
                    frames.push(base.to_string());
                }
            }
        }
    }
    log
}

/// Read and parse a run's log, if it has one.
pub fn read_log(output_dir: &Path) -> Option<(PathBuf, WbppLog)> {
    let path = find_log(output_dir)?;
    let bytes = std::fs::read(&path).ok()?;
    let log = parse_log(&String::from_utf8_lossy(&bytes));
    Some((path, log))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_master_name_says_its_filter_exposure_and_treatment() {
        assert_eq!(
            parse_master_name(
                "masterLight_BIN-1_6248x4176_EXPOSURE-75.00s_FILTER-L_mono_autocrop.xisf"
            ),
            Some(MasterName {
                filter: "L".into(),
                exposure_seconds: Some(75.0),
                drizzle: false,
                autocrop: true,
            })
        );
        let drizzled = parse_master_name(
            "masterLight_BIN-1_6248x4176_EXPOSURE-300.00s_FILTER-Ha_mono_drizzle_2x_autocrop.xisf",
        )
        .unwrap();
        assert!(drizzled.drizzle && drizzled.autocrop);
        assert_eq!(drizzled.filter, "Ha");
        assert_eq!(
            parse_master_name("masterDark_BIN-1_EXPOSURE-300.00s.xisf"),
            None
        );
        assert_eq!(parse_master_name("notes.txt"), None);
    }

    #[test]
    fn one_master_per_filter_preferring_no_drizzle_then_cropped() {
        let files = [
            "masterLight_BIN-1_EXPOSURE-75.00s_FILTER-L_mono_drizzle_2x_autocrop.xisf",
            "masterLight_BIN-1_EXPOSURE-75.00s_FILTER-L_mono.xisf",
            "masterLight_BIN-1_EXPOSURE-75.00s_FILTER-L_mono_autocrop.xisf",
            "masterLight_BIN-1_EXPOSURE-75.00s_FILTER-R_mono_drizzle_2x.xisf",
        ]
        .map(PathBuf::from);
        let chosen = choose_masters(&files);
        let names = chosen
            .iter()
            .map(|(path, _)| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "masterLight_BIN-1_EXPOSURE-75.00s_FILTER-L_mono_autocrop.xisf",
                // A drizzled master is taken when it is the only one.
                "masterLight_BIN-1_EXPOSURE-75.00s_FILTER-R_mono_drizzle_2x.xisf",
            ]
        );
    }

    #[test]
    fn a_reference_frame_is_not_a_master() {
        let frame = |name: &str| crate::commands::import::headers::FrameMeta {
            path: PathBuf::from("/w/master").join(name),
            image_type: Some("MASTER LIGHT".into()),
            class: psf_studio_core::image_io::FrameClass {
                kind: psf_studio_core::image_io::FrameKind::Integration,
                producer: psf_studio_core::image_io::Producer::Pixinsight,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(is_master_light(&frame("masterLight_FILTER-B_mono.xisf")));
        assert!(is_master_light(&frame("M81 blue.xisf")));
        // Another tool's master light is a stack, not a WBPP master.
        let other = crate::commands::import::headers::FrameMeta {
            class: psf_studio_core::image_io::FrameClass {
                kind: psf_studio_core::image_io::FrameKind::Integration,
                ..Default::default()
            },
            ..frame("M81 blue.fits")
        };
        assert!(!is_master_light(&other));
        assert!(!is_master_light(&frame(
            "LN_Reference_Light_BIN-1_EXPOSURE-60.00s_FILTER-B_mono.xisf"
        )));
        let raw = crate::commands::import::headers::FrameMeta {
            class: Default::default(),
            ..frame("masterLight_FILTER-B_mono.xisf")
        };
        assert!(!is_master_light(&raw));
    }

    #[test]
    fn the_run_folder_holds_master_and_logs() {
        assert_eq!(
            output_dir_of(Path::new("/work/m31/master/masterLight_FILTER-L.xisf")),
            PathBuf::from("/work/m31")
        );
        assert_eq!(
            output_dir_of(Path::new("/work/m31/finals/masterLight_FILTER-L.xisf")),
            PathBuf::from("/work/m31/finals")
        );
    }

    const LOG: &str = "\
[2026-07-11 05:24:12] * Begin integration of Light frames
[2026-07-11 05:24:12] Group of 3 Light frames (3 active)
[2026-07-11 05:24:12] II.images = [ // enabled, path, drizzlePath, localNormalizationDataPath
[2026-07-11 05:24:12]    [true, \"/w/registered/a_0001_c_r.xisf\", \"\", \"\"],
[2026-07-11 05:24:12] ];
[2026-07-11 05:24:23] Writing image 'integration': w=6248 h=4176 n=1 Gray Float32
[2026-07-11 05:24:23] * End integration of Light frames
[2026-07-11 05:25:55] * Begin integration of Light frames
[2026-07-11 05:25:55] Group of 3 Light frames (2 active)
[2026-07-11 05:25:55] II.images = [ // enabled, path, drizzlePath, localNormalizationDataPath
[2026-07-11 05:25:55]    [true, \"/w/registered/2026-07-10_22-15-02_B_0000_c_r.xisf\", \"/w/x.xdrz\", \"\"],
[2026-07-11 05:25:55]    [false, \"/w/registered/2026-07-10_22-16-12_B_0000_c_r.xisf\", \"\", \"\"],
[2026-07-11 05:25:55]    [true, \"C:\\\\w\\\\registered\\\\2026-07-10_22-17-49_B_0000_r.xisf\", \"\", \"\"],
[2026-07-11 05:25:55] ];
[2026-07-11 05:26:00] * Writing master Light frame:
[2026-07-11 05:26:00] /w/master/masterLight_BIN-1_6248x4176_EXPOSURE-60.00s_FILTER-B_mono.xisf
[2026-07-11 05:26:00] Writing image 'integration': w=6248 h=4176 n=1 Gray Float32
[2026-07-11 05:26:01] * End integration of Light frames
";

    #[test]
    fn a_log_lists_the_lights_each_master_integrated() {
        let log = parse_log(LOG);
        // The local normalization reference writes no master.
        assert_eq!(log.masters.len(), 1);
        let master = &log.masters[0];
        assert_eq!(
            master.file,
            "masterLight_BIN-1_6248x4176_EXPOSURE-60.00s_FILTER-B_mono.xisf"
        );
        // A frame left out (`false`) is not counted.
        assert_eq!(
            master.frames,
            ["2026-07-10_22-15-02_B_0000", "2026-07-10_22-17-49_B_0000"]
        );
        // The cropped and drizzled masters were made from the same lights.
        for name in [
            "masterLight_BIN-1_6248x4176_EXPOSURE-60.00s_FILTER-B_mono_autocrop.xisf",
            "masterLight_BIN-1_6248x4176_EXPOSURE-60.00s_FILTER-B_mono_drizzle_2x_autocrop.xisf",
        ] {
            assert_eq!(log.frames_for(name).map(<[String]>::len), Some(2), "{name}");
        }
        assert_eq!(
            log.frames_for("masterLight_BIN-1_6248x4176_EXPOSURE-60.00s_FILTER-R_mono.xisf"),
            None
        );
    }

    #[test]
    fn the_newest_log_is_the_runs() {
        let temp = tempfile::tempdir().unwrap();
        let logs = temp.path().join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("20260711052333.log"), LOG).unwrap();
        std::fs::write(logs.join("20260711052333_ProcessContainer.xpsm"), "x").unwrap();
        let (path, log) = read_log(temp.path()).unwrap();
        assert_eq!(path, logs.join("20260711052333.log"));
        assert_eq!(log.masters.len(), 1);
        assert!(read_log(&logs).is_none());
    }
}
