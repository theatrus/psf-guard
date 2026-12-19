//! Tests of `psf_guard_director::collaboration_auth::transfers::prepare` that need the server.
use super::*;
use psf_guard_director::collaboration_auth::transfers::prepare::*;
use psf_guard_director::collaboration_auth::transfers::Request;
use psf_guard_director::collaboration_auth::workflows::evidence::Selection;
use psf_guard_director_interop::astrocollab::Source;
use psf_stacking::calibration::{self};
use seiza_fits::{F32ImageData, HeaderValue, WriteHeaderCard};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
fn frame(path: &std::path::Path, kind: &str, filter: &str, exposure: f64, date: &str) {
    seiza_fits::write_f32_image(
        path,
        20,
        20,
        F32ImageData::Mono(&vec![1000.0; 400]),
        &[
            WriteHeaderCard::new("IMAGETYP", HeaderValue::String(kind.into())),
            WriteHeaderCard::new("FILTER", HeaderValue::String(filter.into())),
            WriteHeaderCard::new("EXPTIME", HeaderValue::Float(exposure)),
            WriteHeaderCard::new("DATE-OBS", HeaderValue::String(date.into())),
            WriteHeaderCard::new("INSTRUME", HeaderValue::String("Test camera".into())),
            WriteHeaderCard::new("GAIN", HeaderValue::Integer(100)),
            WriteHeaderCard::new("OFFSET", HeaderValue::Integer(30)),
            WriteHeaderCard::new("XBINNING", HeaderValue::Integer(1)),
            WriteHeaderCard::new("YBINNING", HeaderValue::Integer(1)),
        ],
    )
    .unwrap();
}

#[test]
fn transfer_package_matches_export_inputs_and_rechecks_grades() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("catalog.sqlite");
    let mut conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,guid TEXT,gradingStatus INTEGER,filtername TEXT,metadata TEXT,acquireddate INTEGER,targetId INTEGER DEFAULT 1,projectId INTEGER DEFAULT 1,profileId TEXT); CREATE TABLE target(Id INTEGER PRIMARY KEY,guid TEXT,name TEXT DEFAULT 'Target'); INSERT INTO target(Id,guid) VALUES(1,'11111111-1111-4111-8111-111111111111')").unwrap();
    let source = Source::new("https://example.com/", "000000000001", false).unwrap();
    let import = psf_guard_director_interop::collaboration::prepare_import(
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/director-interop/tests/fixtures/starfront-tonight.json"
        )),
        &source,
        "2026-10-05",
        "000000000004",
    )
    .unwrap();
    conn.execute_batch(psf_guard_director::collaboration_activation::DDL)
        .unwrap();
    conn.execute("INSERT INTO psf_guard_collaboration_plan VALUES('plan','11111111-1111-4111-8111-111111111111',?1,?2,0,'O',300000,1791170000000,NULL,11)",rusqlite::params![import.import_id().to_string(),import.digest()]).unwrap();
    let guid = Uuid::new_v4();
    let light = dir.path().join("light.fits");
    frame(&light, "LIGHT", "OIII", 300.0, "2026-10-05T04:50:00");
    conn.execute("INSERT INTO acquiredimage(Id,guid,gradingStatus,filtername,metadata,acquireddate) VALUES(1,?1,1,'OIII',?2,1791171000)",rusqlite::params![guid.to_string(),json!({"FileName":"light.fits"}).to_string()]).unwrap();
    let mut calibration_frames = Vec::new();
    for (name, kind, filter, exposure) in [
        ("flat", "FLAT", "OIII", 1.0),
        ("unrelated", "FLAT", "R", 1.0),
        ("darkflat", "DARKFLAT", "OIII", 1.0),
        ("dark", "DARK", "OIII", 300.0),
        ("bias", "BIAS", "OIII", 0.0),
    ] {
        let path = dir.path().join(format!("{name}.fits"));
        frame(&path, kind, filter, exposure, "2026-10-05T12:00:00");
        calibration_frames.push(psf_guard_core::commands::import::headers::read_frame_meta(
            &path,
        ));
    }
    let tx = conn.transaction().unwrap();
    calibration::import_calibration_frames(&tx, &calibration_frames, Some("profile")).unwrap();
    tx.commit().unwrap();
    let catalog = crate::server::database_context::DatabaseContext::new(
        "catalog".into(),
        "Catalog".into(),
        db_path.to_string_lossy().into(),
        crate::server::database_context::DatabaseFolders::images(vec![dir
            .path()
            .to_string_lossy()
            .into()]),
        dir.path().join("cache"),
    )
    .unwrap();
    let request = Request {
        selection: Selection {
            import_id: import.import_id(),
            catalog: "catalog".into(),
            panel: 0,
            image_guids: vec![guid],
            source_digest: None,
            observing_night: None,
        },
        output: None,
        confirm_wbpp_membership: false,
        automatic: false,
        upload_pending: false,
        attempt: None,
        source_versions: BTreeMap::new(),
    };
    let mut pending = request.clone();
    pending.upload_pending = true;
    assert!(!pending.review_required(&json!({"review_reasons":[]})));
    assert!(!pending.review_required(&json!({"warnings":["Calibration manifest stays local"]})));
    assert!(pending.review_required(&json!({"review_reasons":["Incomplete calibration"]})));
    assert!(request.review_required(&json!({"review_reasons":[]}))); // old Prepare requests retain their consent boundary
    let mut automatic = request.clone();
    automatic.automatic = true;
    assert!(!automatic.review_required(&json!({"review_reasons":[]})));
    assert!(automatic.review_required(&json!({"review_reasons":["Incomplete calibration"]})));
    let (snapshot, paths, _) = manifest(&catalog, &import, &request, || false).unwrap();
    let meta = psf_guard_core::commands::import::headers::read_frame_meta(&light);
    let export = calibration::export_destinations(
        &conn,
        &meta,
        "Target",
        None,
        psf_guard_core::commands::export::ExportLayout::Standard,
        &calibration::Nights::load(&conn),
        false,
    )
    .unwrap();
    let expected = export
        .items
        .iter()
        .map(|(_, frame, _)| frame.source_path.clone())
        .collect::<BTreeSet<_>>();
    let actual = paths
        .iter()
        .filter(|(kind, _)| kind != "light")
        .map(|(_, path)| path.clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, expected);
    assert!(!actual.contains(&dir.path().join("unrelated.fits")));
    assert!(!actual.is_empty());
    assert_eq!(snapshot["lights"][0]["image_guid"], guid.to_string());
    let second_guid = Uuid::new_v4();
    std::fs::copy(&light, dir.path().join("second.fits")).unwrap();
    conn.execute("INSERT INTO acquiredimage(Id,guid,gradingStatus,filtername,metadata,acquireddate) VALUES(2,?1,1,'OIII',?2,1791171000)", rusqlite::params![second_guid.to_string(), json!({"FileName":"second.fits","UnrelatedQualityCache":"x".repeat(100000)}).to_string()]).unwrap();
    let mut combined = request.clone();
    combined.selection.image_guids.push(second_guid);
    let (compact, _, _) = manifest(&catalog, &import, &combined, || false).unwrap();
    assert_eq!(compact["calibration_sets"].as_object().unwrap().len(), 1);
    assert_eq!(
        compact["lights"][0]["calibration_set"],
        compact["lights"][1]["calibration_set"]
    );
    assert!(serde_json::to_vec(&compact).unwrap().len() < 20000);
    let mut large = request.selection.clone();
    let tx = conn.transaction().unwrap();
    for id in 3..5003 {
        let guid = Uuid::new_v4();
        large.image_guids.push(guid);
        tx.execute("INSERT INTO acquiredimage(Id,guid,gradingStatus,filtername,metadata,acquireddate) VALUES(?1,?2,1,'OIII',?3,1791171000)", rusqlite::params![id,guid.to_string(),json!({"FileName":"light.fits"}).to_string()]).unwrap();
    }
    tx.commit().unwrap();
    assert_eq!(source_versions(&catalog, &large).unwrap().len(), 5001);
    let before = source_versions(&catalog, &request.selection).unwrap();
    let package = build(
        &catalog,
        &import,
        &request,
        Uuid::new_v4(),
        Uuid::new_v4(),
        || false,
    )
    .unwrap();
    assert!(package.artifacts.iter().any(|a| a.kind == "light"));
    assert!(package.artifacts.iter().all(|a| a.name.contains(&a.hash)));
    assert!(build(
        &catalog,
        &import,
        &request,
        Uuid::new_v4(),
        Uuid::new_v4(),
        || true
    )
    .is_err());
    conn.execute("UPDATE acquiredimage SET gradingStatus=2", [])
        .unwrap();
    assert!(manifest(&catalog, &import, &request, || false).is_err());
    conn.execute("UPDATE acquiredimage SET gradingStatus=1", [])
        .unwrap();
    frame(&light, "LIGHT", "OIII", 150.0, "2026-10-05T04:50:00");
    assert_ne!(
        source_versions(&catalog, &request.selection).unwrap(),
        before
    );
    let error = manifest(&catalog, &import, &request, || false).unwrap_err();
    assert!(error.1.contains("exposure does not match"));
}
