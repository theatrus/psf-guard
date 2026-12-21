//! Tests of `psf_guard_director::collaboration_auth::workflows::evidence` that need the server.
use super::*;
use psf_guard_director::collaboration_auth::workflows::evidence::*;
use psf_guard_director_interop::astrocollab::Source;
use psf_guard_director_interop::collaboration;
use psf_guard_quality::astrometry::AstrometrySolutionResponse;
use psf_stacking::ids::ImageId;
use serde_json::json;

#[test]
fn batched_guid_lookup_handles_large_unindexed_catalogs_and_duplicate_identity() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,guid TEXT,gradingStatus INTEGER,filtername TEXT,metadata TEXT,acquireddate INTEGER,targetId INTEGER DEFAULT 1,projectId INTEGER DEFAULT 1,profileId TEXT);
        CREATE TABLE target(Id INTEGER PRIMARY KEY,guid TEXT,name TEXT);").unwrap();
    let mut selected = Vec::new();
    let tx = conn.transaction().unwrap();
    {
        let mut insert = tx
            .prepare("INSERT INTO acquiredimage(Id,guid) VALUES(?1,?2)")
            .unwrap();
        for id in 0..10_000 {
            let guid = Uuid::new_v4();
            insert
                .execute(rusqlite::params![id, guid.to_string().to_uppercase()])
                .unwrap();
            if id >= 5904 {
                selected.push(guid);
            }
        }
    }
    tx.commit().unwrap();
    // Fill the required fields without inventing FITS evidence. This test
    // exercises the row lookup only, not scientific contribution review.
    conn.execute(
        "UPDATE acquiredimage SET gradingStatus=1,filtername='Ha',metadata='{}'",
        [],
    )
    .unwrap();
    let rows = selected_rows(&conn, &selected).unwrap();
    assert_eq!(rows.len(), collaboration::MAX_REPORT_FRAMES);
    assert!(rows.windows(2).all(|pair| pair[0].0 < pair[1].0));
    conn.execute("INSERT INTO acquiredimage(Id,guid,gradingStatus,filtername,metadata) VALUES(10001,?1,1,'Ha','{}')", [selected[0].to_string()]).unwrap();
    assert!(selected_rows(&conn, &selected).is_err());
    conn.execute("DELETE FROM acquiredimage WHERE Id>=5904", [])
        .unwrap();
    assert!(selected_rows(&conn, &selected).is_err());
}
#[test]
fn director_receipt_requires_exact_identity_without_treating_trigger_time_as_capture_time() {
    use psf_guard_director_meta::inbox::Receipt;
    let capture = DirectorCapture {
        id: Uuid::new_v4(),
        goal: Uuid::new_v4(),
        assignment_start_ms: 9_000,
        assignment_end_ms: Some(11_000),
        captured_at_ms: 10_000,
        exposure_ms: 300_000,
    };
    let receipt = Receipt {
        rig_id: Uuid::new_v4(),
        ledger_id: "ledger".into(),
        sequence: 2,
        capture_id: capture.id.to_string(),
        goal_id: capture.goal.to_string(),
        state: "saved".into(),
        received_at_ms: 500_000,
        payload: json!({"attempt":{"capture_id":capture.id,"goal_id":capture.goal,
            "reserved_at_ms":10_000,"evidence":{"state":"saved","image_id":capture.id,"elapsed_ms":301_000}}}),
    };
    assert!(capture.matches(&receipt));
    for (key, bad) in [
        ("capture_id", json!(Uuid::new_v4())),
        ("goal_id", json!(Uuid::new_v4())),
        ("reserved_at_ms", json!(20_000)),
    ] {
        let mut invalid = receipt.clone();
        invalid.payload["attempt"][key] = bad;
        assert!(!capture.matches(&invalid));
    }
    for (key, bad) in [
        ("image_id", json!(Uuid::new_v4())),
        ("state", json!("uncertain")),
        ("elapsed_ms", json!(1)),
    ] {
        let mut invalid = receipt.clone();
        invalid.payload["attempt"]["evidence"][key] = bad;
        assert!(!capture.matches(&invalid));
    }
    let mut after_flip = capture;
    after_flip.captured_at_ms = 400_000;
    assert!(after_flip.matches(&receipt));
    after_flip.assignment_start_ms = 10_001;
    assert!(!after_flip.matches(&receipt));
    after_flip.assignment_start_ms = 9_000;
    after_flip.assignment_end_ms = Some(10_000);
    assert!(!after_flip.matches(&receipt));
}

fn solution(ra: f64) -> AstrometrySolutionResponse {
    serde_json::from_value(json!({"center_ra_deg":ra,"center_dec_deg":20.0,"pixel_scale_arcsec_per_pixel":3.6,"matched_stars":30,"rms_arcsec":0.2,"image_width":1000,"image_height":1000,
        "wcs":{"crval":[ra,20.0],"crpix":[500.0,500.0],"cd":[[-0.001,0.0],[0.0,0.001]],"ctype":["RA---TAN","DEC--TAN"],"cunit":["deg","deg"],"radesys":"ICRS","equinox":2000.0},"footprint":[],"objects":[]})).unwrap()
}
#[test]
fn common_coverage_shrinks_with_offsets_and_holds_disjoint_fields() {
    let one = common_footprint(&[solution(359.9)]).unwrap();
    let two = common_footprint(&[solution(359.9), solution(0.05)]).unwrap();
    assert!(two.width < one.width);
    assert!(common_footprint(&[solution(10.0), solution(30.0)]).is_none());
}
#[test]
fn colour_requires_saved_pixel_evidence() {
    use seiza_fits::HeaderValue;
    use seiza_image_io::FitsHeader;
    assert!(!frame_is_colour(&FitsHeader::default()));
    for (key, value) in [
        ("BAYERPAT", HeaderValue::String("RGGB".into())),
        ("BAYERPAT", HeaderValue::Raw("rggb".into())),
        ("BAYERPAT", HeaderValue::String("'GR BG'".into())),
        ("COLORTYP", HeaderValue::String("BGGR".into())),
        ("NAXIS3", HeaderValue::Integer(3)),
    ] {
        assert!(frame_is_colour(&FitsHeader {
            cards: vec![(key.into(), value)],
            ..Default::default()
        }));
    }
    for (key, value) in [
        ("BAYERPAT", HeaderValue::String(" ".into())),
        ("COLORTYP", HeaderValue::String("MONO".into())),
        ("NAXIS3", HeaderValue::Integer(1)),
    ] {
        assert!(!frame_is_colour(&FitsHeader {
            cards: vec![(key.into(), value)],
            ..Default::default()
        }));
    }
}
#[test]
fn catalog_evidence_uses_actual_headers_and_holds_duplicate_or_stale_sources() {
    use seiza_fits::{F32ImageData, HeaderValue, WriteHeaderCard};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.fits");
    seiza_fits::write_f32_image(
        &path,
        20,
        20,
        F32ImageData::Mono(&vec![1.0; 400]),
        &[
            WriteHeaderCard::new("EXPTIME", HeaderValue::Float(300.0)),
            WriteHeaderCard::new("IMAGETYP", HeaderValue::String("LIGHT".into())),
        ],
    )
    .unwrap();
    let db_path = dir.path().join("catalog.sqlite");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,guid TEXT,gradingStatus INTEGER,filtername TEXT,metadata TEXT,acquireddate INTEGER,targetId INTEGER DEFAULT 1,projectId INTEGER DEFAULT 1,profileId TEXT); CREATE TABLE target(Id INTEGER PRIMARY KEY,guid TEXT,name TEXT DEFAULT 'Target'); INSERT INTO target(Id,guid) VALUES(1,'11111111-1111-4111-8111-111111111111')").unwrap();
    let guid = Uuid::new_v4();
    conn.execute(
        "INSERT INTO acquiredimage(Id,guid,gradingStatus,filtername,metadata,acquireddate) VALUES(1,?1,1,'Ha',?2,1791171000)",
        rusqlite::params![
            guid.to_string(),
            json!({"FileName":"saved.fits","HFR":2.0}).to_string()
        ],
    )
    .unwrap();
    let empty = dir.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let catalog = crate::server::databases::database_context::DatabaseContext::new(
        "catalog".into(),
        "Catalog".into(),
        db_path.to_string_lossy().into(),
        crate::server::databases::database_context::DatabaseFolders::images(vec![
            empty.to_string_lossy().into(),
            dir.path().to_string_lossy().into(),
        ]),
        dir.path().join("cache"),
    )
    .unwrap();
    let source = path.canonicalize().unwrap();
    let metadata = std::fs::metadata(&source).unwrap();
    let modified = metadata
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let mut solved = solution(10.0);
    solved.image_width = 20;
    solved.image_height = 20;
    solved.wcs.crpix = [10.0, 10.0];
    let analysis = serde_json::from_value(json!({"image_id":1,"status":"solved","mode":"hinted","solution":solved,
        "source_fingerprint":{"canonical_path":source.to_string_lossy(),"size_bytes":metadata.len(),"modified_unix_seconds":modified.as_secs(),"modified_subsec_nanos":modified.subsec_nanos()},
        "solve_attempt":{"outcome":"solved","modes_attempted":["hinted"],"detected_stars":30,"duration_ms":5,"image_quality_evidence":true,"cacheable":true},"computed_at":1791171000})).unwrap();
    psf_guard_quality::astrometry::persist_pixel_analysis(&catalog.cache_dir_path, &analysis)
        .unwrap();
    let source = Source::new("https://collab.example/", "000000000001", false).unwrap();
    let import = collaboration::prepare_import(
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/crates/director/interop/tests/fixtures/starfront-tonight.json"
        )),
        &source,
        "2026-10-05",
        "000000000004",
    )
    .unwrap();
    let selection = Selection {
        import_id: import.import_id(),
        catalog: "catalog".into(),
        panel: 0,
        image_guids: vec![guid],
        source_digest: None,
        observing_night: None,
    };
    let extracted = frames(&catalog, &import, &selection).unwrap();
    assert_eq!(extracted.frames[0].exposure_ms, 300_000);
    assert_eq!(extracted.frames[0].hfr_arcsec, Some(7.2));
    assert!(!extracted.frames[0].calibrated);
    assert!(!extracted.frames[0].colour);
    conn.execute_batch(psf_guard_director::collaboration_activation::DDL)
        .unwrap();
    conn.execute("INSERT INTO psf_guard_collaboration_plan VALUES('plan','11111111-1111-4111-8111-111111111111',?1,?2,0,'H',300000,1791170000000,NULL,11)",
        rusqlite::params![import.import_id().to_string(),import.digest()]).unwrap();
    assert!(frames(&catalog, &import, &selection).is_ok());
    conn.execute(
        "UPDATE acquiredimage SET acquireddate=acquireddate+7*86400",
        [],
    )
    .unwrap();
    assert!(frames(&catalog, &import, &selection).is_err());
    let late = Selection {
        observing_night: Some("2026-10-12".into()),
        ..selection.clone()
    };
    assert!(frames(&catalog, &import, &late).is_ok());
    conn.execute(
        "UPDATE acquiredimage SET acquireddate=acquireddate-7*86400",
        [],
    )
    .unwrap();
    let wrong_panel = Selection {
        panel: 1,
        ..selection.clone()
    };
    assert!(frames(&catalog, &import, &wrong_panel).is_err());
    conn.execute(
        "UPDATE psf_guard_collaboration_plan SET end_at_ms=1791171000000",
        [],
    )
    .unwrap();
    assert!(frames(&catalog, &import, &selection).is_err());
    conn.execute(
        "UPDATE psf_guard_collaboration_plan SET end_at_ms=1791180000000,exposure_ms=2000",
        [],
    )
    .unwrap();
    assert!(frames(&catalog, &import, &selection).is_err());
    conn.execute(
        "UPDATE psf_guard_collaboration_plan SET exposure_ms=300000",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO acquiredimage SELECT 2,guid,gradingStatus,filtername,metadata,acquireddate,targetId,projectId,profileId FROM acquiredimage WHERE Id=1", []).unwrap();
    assert!(frames(&catalog, &import, &selection).is_err());
    let duplicate_guid = Uuid::new_v4();
    conn.execute(
        "UPDATE acquiredimage SET guid=?1 WHERE Id=2",
        [duplicate_guid.to_string()],
    )
    .unwrap();
    let mut duplicate_analysis = analysis.clone();
    duplicate_analysis.image_id = ImageId(2);
    psf_guard_quality::astrometry::persist_pixel_analysis(
        &catalog.cache_dir_path,
        &duplicate_analysis,
    )
    .unwrap();
    assert!(frames(
        &catalog,
        &import,
        &Selection {
            image_guids: vec![guid, duplicate_guid],
            ..selection.clone()
        }
    )
    .is_err());
    conn.execute("DELETE FROM acquiredimage WHERE Id=2", [])
        .unwrap();
    std::fs::write(&path, b"replaced image").unwrap();
    assert!(frames(&catalog, &import, &selection).is_err());
}
