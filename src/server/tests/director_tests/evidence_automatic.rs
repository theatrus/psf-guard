//! Tests of `psf_guard_director::collaboration_auth::workflows::evidence::automatic` that need the server.
use super::*;
use psf_guard_director::collaboration_auth::workflows::evidence::automatic::*;
use serde_json::json;
#[test]
fn large_history_is_scoped_to_activation_and_split_into_capture_nights() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let mut conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE acquiredimage(Id INTEGER PRIMARY KEY,guid TEXT,gradingStatus INTEGER,filtername TEXT,metadata TEXT,acquireddate INTEGER,targetId INTEGER DEFAULT 1,projectId INTEGER DEFAULT 1,profileId TEXT);
        CREATE TABLE target(Id INTEGER PRIMARY KEY,guid TEXT,name TEXT DEFAULT 'Target');
        INSERT INTO target(Id,guid) VALUES(1,'11111111-1111-4111-8111-111111111111');").unwrap();
    conn.execute_batch(psf_guard_director::collaboration_activation::DDL)
        .unwrap();
    let import = Uuid::new_v4();
    let start = 1791171000i64;
    conn.execute("INSERT INTO psf_guard_collaboration_plan VALUES('plan','11111111-1111-4111-8111-111111111111',?1,'revision',0,'H',300000,?2,NULL,11)",
        rusqlite::params![import.to_string(), start * 1000]).unwrap();
    let tx = conn.transaction().unwrap();
    {
        let mut insert = tx.prepare("INSERT INTO acquiredimage(Id,guid,gradingStatus,filtername,metadata,acquireddate) VALUES(?1,?2,1,'Ha',?3,?4)").unwrap();
        for id in 0..10_000 {
            let time = if id < 5000 {
                start - 86400
            } else {
                start + (id % 2) * 86400
            };
            insert
                .execute(rusqlite::params![
                    id,
                    Uuid::new_v4().to_string(),
                    json!({"FileName":"saved.fits"}).to_string(),
                    time
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    // Selection only verifies path presence; scientific review must still
    // refuse this placeholder because it has no saved pixels or solve.
    std::fs::write(dir.path().join("saved.fits"), b"selection-only fixture").unwrap();
    let catalog = crate::server::databases::database_context::DatabaseContext::new(
        "catalog".into(),
        "Catalog".into(),
        path.to_string_lossy().into(),
        crate::server::databases::database_context::DatabaseFolders::images(vec![dir
            .path()
            .to_string_lossy()
            .into()]),
        dir.path().join("cache"),
    )
    .unwrap();
    let selected = selections(&catalog, import, -105.0).unwrap();
    assert_eq!(selected.len(), 2);
    assert!(selected
        .iter()
        .all(|(_, group)| group.image_guids.len() == 2500));
    assert_ne!(selected[0].1.observing_night, selected[1].1.observing_night);
    conn.execute(
        "UPDATE psf_guard_collaboration_plan SET end_at_ms=?1",
        [(start + 86400) * 1000],
    )
    .unwrap();
    assert_eq!(selections(&catalog, import, -105.0).unwrap().len(), 1);
    conn.execute(
        "UPDATE acquiredimage SET acquireddate=?1 WHERE acquireddate>=?1",
        [start],
    )
    .unwrap();
    assert!(selections(&catalog, import, -105.0).is_err());
    let transfer = transfer_selections(&catalog, import, -105.0).unwrap();
    assert_eq!(transfer.len(), 1);
    assert_eq!(transfer[0].1.image_guids.len(), 5000);
}
#[test]
fn reports_follow_the_capture_night_at_the_rig_not_the_import_date() {
    let timestamp = chrono::DateTime::parse_from_rfc3339("2026-10-08T06:00:00Z")
        .unwrap()
        .timestamp();
    assert_eq!(observing_date(timestamp, -105.0).unwrap(), "2026-10-07");
    assert_eq!(observing_date(timestamp, 150.0).unwrap(), "2026-10-08");
}
