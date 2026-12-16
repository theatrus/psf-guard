//! Helpers the calibration tests share, and tests of what the module itself
//! holds.

use super::*;
use crate::test_support::{fits_card, write_test_fits};
pub use crate::test_support::{Pairs, RulesInForce, POLICY_LOCK};
use rusqlite::Connection;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The server's matching tolerances, for tests that set them; matching
/// itself reads each light's own ([`Rules::tolerances`]).
pub(super) fn tolerances() -> seiza_calibration::MatchTolerances {
    rule_book().global().tolerances()
}

/// The server's rules, as the tests' `configure_*` calls left them.
pub(super) fn global_rules() -> Arc<Rules> {
    rule_book().global()
}

pub(super) fn frame(path: &str, kind: &str) -> FrameMeta {
    FrameMeta {
        path: PathBuf::from(path),
        readable: true,
        image_type: Some(kind.into()),
        telescope: Some("Scope".into()),
        camera: Some("Camera".into()),
        width: Some(3000),
        height: Some(2000),
        channels: Some(1),
        binning_x: Some(1),
        binning_y: Some(1),
        gain: Some(100),
        offset: Some(20),
        exposure_s: Some(300.0),
        camera_temp: Some(-10.0),
        filter: Some("Ha".into()),
        ..Default::default()
    }
}

/// A catalog exactly as an older build left it: the tables, the version
/// row saying 1, and no `rotation` column.
pub(super) fn version_one_catalog() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        r#"
            CREATE TABLE psf_guard_calibration_schema (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                version   INTEGER NOT NULL
            );
            INSERT INTO psf_guard_calibration_schema (singleton, version) VALUES (1, 1);
            CREATE TABLE psf_guard_calibration_frame (
                id                 INTEGER PRIMARY KEY AUTOINCREMENT,
                frame_uuid         TEXT NOT NULL UNIQUE,
                rig_uuid           TEXT NOT NULL,
                kind               TEXT NOT NULL,
                source_path        TEXT NOT NULL UNIQUE,
                source_fingerprint TEXT NOT NULL,
                captured_at        INTEGER,
                image_type_raw     TEXT,
                telescope          TEXT,
                camera             TEXT,
                width              INTEGER,
                height             INTEGER,
                channels           INTEGER,
                binning_x          INTEGER,
                binning_y          INTEGER,
                gain               INTEGER,
                offset             INTEGER,
                readout_mode       INTEGER,
                bayer_pattern      TEXT,
                bayer_x_offset     INTEGER,
                bayer_y_offset     INTEGER,
                exposure_s         REAL,
                camera_temp        REAL,
                filter_name        TEXT,
                focal_length_mm    REAL,
                file_size          INTEGER,
                file_mtime_ns      TEXT,
                added_at           INTEGER NOT NULL,
                updated_at         INTEGER NOT NULL
            );
            "#,
    )
    .unwrap();
    conn
}

/// Darks with these capture times, all otherwise alike, in one library.
pub(super) fn dark_library(temp: &tempfile::TempDir, times: &[i64]) -> Connection {
    let mut metas = Vec::new();
    for (index, at) in times.iter().enumerate() {
        let path = temp.path().join(format!("dark-{index}.fits"));
        write_test_fits(&path, "DARK", 1_000);
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(*at);
        metas.push(meta);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, &metas, Some("profile")).unwrap();
    tx.commit().unwrap();
    conn
}

pub(super) fn test_light(temp: &tempfile::TempDir, at: i64) -> FrameMeta {
    let path = temp.path().join("light.fits");
    write_test_fits(&path, "LIGHT", 1_100);
    let mut light = crate::frame_headers::read_frame_meta(&path);
    light.timestamp = Some(at);
    light
}

/// A master as PixInsight's WBPP writes one: 32-bit float samples
/// normalized to 0..1, `IMAGETYP` naming the master, exposure, camera,
/// binning and optics kept — and no GAIN, OFFSET or CCD-TEMP.
pub(super) fn write_pixinsight_master(
    path: &Path,
    image_type: &str,
    value: f32,
    filter: Option<&str>,
) {
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                  -32");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, "NAXIS1  =                    4");
    fits_card(&mut header, "NAXIS2  =                    4");
    fits_card(&mut header, &format!("IMAGETYP= '{image_type}'"));
    fits_card(&mut header, "XBINNING=                    1");
    fits_card(&mut header, "YBINNING=                    1");
    if let Some(filter) = filter {
        fits_card(&mut header, &format!("FILTER  = '{filter}'"));
    } else {
        fits_card(&mut header, "FILTER  = ''");
    }
    fits_card(&mut header, "EXPTIME =              300.000");
    fits_card(&mut header, "INSTRUME= 'Camera'");
    fits_card(&mut header, "TELESCOP= 'Scope'");
    fits_card(&mut header, "FOCALLEN=                  530");
    fits_card(&mut header, "DATE-OBS= '2025-11-11T08:52:21.616'");
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::new();
    for _ in 0..16 {
        payload.extend(value.to_be_bytes());
    }
    payload.resize(2880, 0);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();
}

#[test]
fn classifies_calibration_headers() {
    assert_eq!(
        kind_from_meta(&frame("/bias.fits", "BIAS FRAME")),
        Some(CalibrationKind::Bias)
    );
    assert_eq!(
        kind_from_meta(&frame("/dark-flat.fits", "DARK FLAT")),
        Some(CalibrationKind::DarkFlat)
    );
    assert_eq!(
        kind_from_meta(&frame("/flat-dark.fits", "FLAT DARK")),
        Some(CalibrationKind::DarkFlat)
    );
    assert_eq!(
        kind_from_meta(&frame("/flat.fits", "FLAT")),
        Some(CalibrationKind::Flat)
    );
}

#[test]
fn a_header_that_reads_as_not_a_number_recorded_nothing() {
    // A NaN temperature is not a temperature. Left in place it would read
    // as "unknown, accepts anything" and pair a light of no known
    // temperature with a dark of any temperature at all — a +20 °C dark
    // under a -10 °C light, silently, which is worse than no dark.
    let mut file = Vec::new();
    fits_card(&mut file, "SIMPLE  =                    T");
    fits_card(&mut file, "BITPIX  =                   16");
    fits_card(&mut file, "NAXIS   =                    2");
    fits_card(&mut file, "NAXIS1  =                  100");
    fits_card(&mut file, "NAXIS2  =                  100");
    fits_card(&mut file, "IMAGETYP= 'LIGHT'");
    fits_card(&mut file, "CCD-TEMP=                  nan");
    fits_card(&mut file, "ROTATANG=                  nan");
    fits_card(&mut file, "END");
    file.resize(file.len().div_ceil(2880) * 2880, b' ');
    file.resize(file.len() + 2880 * 4, 0);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nan.fits");
    std::fs::write(&path, &file).unwrap();
    let meta = crate::frame_headers::read_frame_meta(&path);
    assert!(meta.readable, "the frame parses");
    assert_eq!(meta.camera_temp, None, "NaN is absent, not a reading");
    assert_eq!(meta.rotator_position, None);
}

/// A frame with real dimensions and per-pixel values, for tests that
/// exercise the pedestal fit. BITPIX 16, so values must stay below
/// `i16::MAX`.
pub(super) fn write_gradient_fits(
    path: &Path,
    kind: &str,
    width: usize,
    height: usize,
    camera: &str,
    offset: i64,
    pixel: impl Fn(usize, usize) -> f64,
) {
    write_gradient_fits_with(
        path,
        GradientFrame {
            kind,
            width,
            height,
            camera,
            offset,
        },
        &[],
        pixel,
    );
}

/// The cards [`write_gradient_fits_with`] writes from its arguments.
#[derive(Clone, Copy)]
pub(super) struct GradientFrame<'a> {
    pub(super) kind: &'a str,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) camera: &'a str,
    pub(super) offset: i64,
}

/// [`write_gradient_fits`] with more cards, each a whole card's text.
pub(super) fn write_gradient_fits_with(
    path: &Path,
    frame: GradientFrame<'_>,
    extra: &[&str],
    pixel: impl Fn(usize, usize) -> f64,
) {
    let GradientFrame {
        kind,
        width,
        height,
        camera,
        offset,
    } = frame;
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                   16");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, &format!("NAXIS1  = {width:20}"));
    fits_card(&mut header, &format!("NAXIS2  = {height:20}"));
    fits_card(&mut header, &format!("IMAGETYP= '{kind}'"));
    fits_card(&mut header, "FILTER  = 'Ha'");
    fits_card(&mut header, "EXPTIME =                300.0");
    fits_card(&mut header, "GAIN    =                  100");
    fits_card(&mut header, &format!("OFFSET  = {offset:20}"));
    fits_card(&mut header, "XBINNING=                    1");
    fits_card(&mut header, "YBINNING=                    1");
    fits_card(&mut header, "CCD-TEMP=                -10.0");
    fits_card(&mut header, "TELESCOP= 'Scope'");
    fits_card(&mut header, &format!("INSTRUME= '{camera}'"));
    for card in extra {
        fits_card(&mut header, card);
    }
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::new();
    for y in 0..height {
        for x in 0..width {
            payload.extend((pixel(x, y) as i16).to_be_bytes());
        }
    }
    payload.resize(payload.len().div_ceil(2880) * 2880, 0);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();
}

/// A flats-only library with a strong vignette and lights whose
/// background is `sky * vignette + pedestal`. Returns the connection,
/// cache directory, and light paths, ready for `resolve_or_build_masters`.
pub(super) fn vignetted_flat_only_library(
    temp: &tempfile::TempDir,
    camera: &str,
    offset: i64,
    pedestal: f64,
) -> (Connection, PathBuf, Vec<PathBuf>) {
    const SIZE: usize = 256;
    let vignette = |x: usize| 0.7 + 0.6 * x as f64 / (SIZE - 1) as f64;
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_gradient_fits(&path, "FLAT", SIZE, SIZE, camera, offset, |x, _| {
            20_000.0 * vignette(x) + index as f64
        });
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let mut light_paths = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("light-{index}.fits"));
        write_gradient_fits(&path, "LIGHT", SIZE, SIZE, camera, offset, |x, _| {
            pedestal + 100.0 * vignette(x) + index as f64
        });
        light_paths.push(path);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    (conn, temp.path().join("cache"), light_paths)
}

/// A flat library with a bias pair, `wet` flats whose 8x8 spot at
/// (20..28, 30..38) reads `factor(index)` of its surround, optional clean
/// flats from three nights earlier, and one light. Returns the connection,
/// cache root, and light path, ready for `resolve_or_build_masters`.
pub(super) fn spotted_flat_library(
    temp: &tempfile::TempDir,
    wet: usize,
    factor: impl Fn(usize) -> f64,
    dry_earlier: usize,
) -> (Connection, PathBuf, PathBuf) {
    const SIZE: usize = 64;
    let night = 1_750_000_000i64;
    let vignette = |x: usize| 0.7 + 0.6 * x as f64 / (SIZE - 1) as f64;
    let in_spot = |x: usize, y: usize| (20..28).contains(&x) && (30..38).contains(&y);
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_gradient_fits(&path, "BIAS", SIZE, SIZE, "Camera", 30, |x, y| {
            100.0 + ((x * 31 + y * 17 + index) % 13) as f64 / 13.0
        });
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(night);
        calibration_meta.push(meta);
    }
    for index in 0..wet {
        let factor = factor(index);
        let path = temp.path().join(format!("flat-wet-{index}.fits"));
        write_gradient_fits(&path, "FLAT", SIZE, SIZE, "Camera", 30, move |x, y| {
            let response = 100.0 + 20_000.0 * vignette(x) + ((x * 7 + y * 3 + index) % 11) as f64;
            if in_spot(x, y) {
                100.0 + (response - 100.0) * factor
            } else {
                response
            }
        });
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(night + 60 + index as i64 * 5);
        calibration_meta.push(meta);
    }
    for index in 0..dry_earlier {
        let path = temp.path().join(format!("flat-dry-{index}.fits"));
        write_gradient_fits(&path, "FLAT", SIZE, SIZE, "Camera", 30, move |x, y| {
            100.0 + 20_000.0 * vignette(x) + ((x * 7 + y * 3 + index) % 11) as f64
        });
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(night - 3 * 86_400 + index as i64 * 5);
        calibration_meta.push(meta);
    }
    let light_path = temp.path().join("light.fits");
    write_gradient_fits(&light_path, "LIGHT", SIZE, SIZE, "Camera", 30, |x, _| {
        400.0 + 100.0 * vignette(x)
    });
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    (conn, temp.path().join("cache"), light_path)
}

/// The spotted library with new dust measured between the clean flats
/// and the wet ones, and the light dated two hours after the wet ones:
/// the clean flats lie on the far side of the change.
pub(super) fn spotted_library_after_a_change(
    temp: &tempfile::TempDir,
    factor: impl Fn(usize) -> f64,
) -> (Connection, PathBuf, PathBuf) {
    let (conn, cache, light) = spotted_flat_library(temp, 6, factor, 4);
    // 1_750_000_000 + 2 h, as the flats count time.
    write_gradient_fits_with(
        &light,
        GradientFrame {
            kind: "LIGHT",
            width: 64,
            height: 64,
            camera: "Camera",
            offset: 30,
        },
        &["DATE-OBS= '2025-06-15T17:06:40'"],
        |x, _| 400.0 + 100.0 * (0.7 + 0.6 * x as f64 / 63.0),
    );
    flat_groups::testing::measure_as(&conn, |a, b| if a.night == b.night { 0.0 } else { 0.02 });
    (conn, cache, light)
}
