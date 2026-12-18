use psf_guard_director_core::night::NightDate;
use psf_guard_director_meta::{
    night_forecast::{NightForecast, PlannedRow},
    preferences::TimingValues,
    MetaStore, Uuid,
};
use tempfile::TempDir;

fn forecast(date: &str, frames: u32) -> NightForecast {
    NightForecast {
        date: date.parse().unwrap(),
        saved_at_ms: 1_000,
        runtime: "target_scheduler".into(),
        timing: TimingValues::default(),
        rows: vec![PlannedRow {
            project_id: 7,
            project_name: "Sample".into(),
            target_id: 70,
            target_name: "Sample target".into(),
            filter: "Ha".into(),
            frames,
            exposure_seconds: f64::from(frames) * 300.0,
        }],
    }
}

/// A night's forecast is saved in place of the one before, one rig's never
/// shows for another, nothing plans from it, and nights over 400 nights
/// before a newly saved one are deleted.
#[test]
fn a_saved_night_forecast_replaces_the_last_and_old_ones_are_deleted() {
    let dir = TempDir::new().unwrap();
    let mut store = MetaStore::create(&dir.path().join("meta.sqlite")).unwrap();
    let rig = store.create_rig(Uuid::new_v4(), "Rig").unwrap().id;
    let other = store.create_rig(Uuid::new_v4(), "Other").unwrap().id;
    let night: NightDate = "2027-09-24".parse().unwrap();
    assert_eq!(store.night_forecast(rig, night).unwrap(), None);

    let planning = store.planning_rows_written();
    store
        .save_night_forecast(rig, &forecast("2026-08-01", 3))
        .unwrap();
    store
        .save_night_forecast(rig, &forecast("2027-09-24", 10))
        .unwrap();
    store
        .save_night_forecast(rig, &forecast("2027-09-24", 12))
        .unwrap();
    assert_eq!(store.planning_rows_written(), planning);

    assert_eq!(
        store.night_forecast(rig, night).unwrap(),
        Some(forecast("2027-09-24", 12))
    );
    assert_eq!(store.night_forecast(other, night).unwrap(), None);
    // 2026-08-01 is 419 nights before 2027-09-24.
    assert_eq!(
        store
            .night_forecast(rig, "2026-08-01".parse().unwrap())
            .unwrap(),
        None
    );

    let mut wrong = forecast("2027-09-25", 1);
    wrong.runtime = "elsewhere".into();
    assert!(store.save_night_forecast(rig, &wrong).is_err());
    wrong = forecast("2027-09-25", 1);
    wrong.rows[0].exposure_seconds = f64::NAN;
    assert!(store.save_night_forecast(rig, &wrong).is_err());
}
