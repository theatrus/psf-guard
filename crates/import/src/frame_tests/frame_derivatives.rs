use psf_guard_frames::frame_derivatives::*;
use psf_studio_core::image_io::FrameKind;
use rusqlite::Connection;
use std::collections::HashMap;

/// A minimal FITS light with the acquisition keywords N.I.N.A. writes.
fn write_light(
    folder: &std::path::Path,
    name: &str,
    bitpix: i32,
    extra: &[&str],
) -> std::path::PathBuf {
    let mut cards: Vec<String> = vec![
        "SIMPLE  =                    T".into(),
        format!("BITPIX  = {bitpix:>20}"),
        "NAXIS   =                    2".into(),
        "NAXIS1  =                    4".into(),
        "NAXIS2  =                    3".into(),
        "IMAGETYP= 'LIGHT'".into(),
        "DATE-OBS= '2026-06-07T10:20:00.6712661'".into(),
        "EXPOSURE=                 75.0".into(),
        "FILTER  = 'B'".into(),
        "OBJECT  = 'NGC 6543'".into(),
        "INSTRUME= 'ZWO ASI2600MM Pro'".into(),
        "RA      =             269.6393".into(),
        "DEC     =              66.6332".into(),
    ];
    cards.extend(extra.iter().map(|card| card.to_string()));
    cards.push("END".into());
    let mut bytes: Vec<u8> = cards
        .iter()
        .flat_map(|card| format!("{card:<80}").into_bytes())
        .collect();
    bytes.resize(2880, b' ');
    bytes.resize(2880 * 2, 0);
    let path = folder.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn the_background_pass_pairs_copies_already_on_disk() {
    let folder = tempfile::tempdir().unwrap();
    let raw = write_light(folder.path(), "frame_0115.fits", 16, &[]);
    let calibrated = write_light(folder.path(), "frame_0115_c.fits", -32, &[]);
    // Named like a copy, but camera integers: an r-filter raw.
    let lookalike = write_light(folder.path(), "frame_0116_r.fits", 16, &[]);

    let mut conn = Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    let frames = crate::commands::import::scan_frames(std::slice::from_ref(&raw));
    crate::commands::import::import_frames(
        &mut conn,
        frames,
        &crate::commands::import::ImportOptions::default(),
    )
    .unwrap();

    let files = vec![raw.clone(), calibrated.clone(), lookalike.clone()];
    let mut checked = HashMap::new();
    let report = pair_files_on_disk(&mut conn, &files, &mut checked, || true).unwrap();
    assert_eq!(report.paired, 1);
    assert_eq!(checked.len(), 1, "the lookalike is remembered as read");
    assert!(checked.contains_key(&lookalike));
    let guid: String = conn
        .query_row("SELECT guid FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    let records = derivatives_for_light(&conn, &guid).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].file_name, "frame_0115_c.fits");
    assert_eq!(records[0].kind, FrameKind::Calibrated);
    assert!(records[0].size.is_some());

    // Nothing new on the next pass: no header is read again.
    let again = pair_files_on_disk(&mut conn, &files, &mut checked, || true).unwrap();
    assert_eq!(again, PairingReport::default());
    let lights: i64 = conn
        .query_row("SELECT COUNT(*) FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(lights, 1, "the pass never adds a light");
}

#[test]
fn a_stopped_pass_reads_no_more_headers() {
    let folder = tempfile::tempdir().unwrap();
    let raw = write_light(folder.path(), "frame_0115.fits", 16, &[]);
    let calibrated = write_light(folder.path(), "frame_0115_c.fits", -32, &[]);
    let mut conn = Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    let frames = crate::commands::import::scan_frames(std::slice::from_ref(&raw));
    crate::commands::import::import_frames(
        &mut conn,
        frames,
        &crate::commands::import::ImportOptions::default(),
    )
    .unwrap();

    let mut checked = HashMap::new();
    let report = pair_files_on_disk(
        &mut conn,
        std::slice::from_ref(&calibrated),
        &mut checked,
        || false,
    )
    .unwrap();
    assert_eq!(report, PairingReport::default());
    assert!(checked.is_empty(), "no header was read");
    // The next pass pairs it.
    let report = pair_files_on_disk(&mut conn, &[calibrated], &mut checked, || true).unwrap();
    assert_eq!(report.paired, 1);
}
