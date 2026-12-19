use super::*;
use serde_json::json;

const ORIGIN: &str = "11111111-1111-4111-8111-111111111111";
const OTHER_ORIGIN: &str = "22222222-2222-4222-8222-222222222222";
const TARGET: &str = "33333333-3333-4333-8333-333333333333";

fn scope() -> Scope {
    Scope {
        protocol_version: 1,
        catalog_id: "test".into(),
        origin_id: ORIGIN.into(),
    }
}

fn capture(id: i64) -> CaptureRecord {
    CaptureRecord {
        source_row_id: id,
        fingerprint: format!("{id:064x}"),
        target_guid: Some(TARGET.into()),
        target_name: Some("M31".into()),
        profile_id: "profile-one".into(),
        light_session_date: Some(100),
        light_session_id: 42,
        flats_taken_date: Some(200 + id),
        flats_type: Some("AFTER".into()),
        filter_name: Some("L".into()),
        gain: Some(100),
        offset: Some(50),
        bin: Some(1),
        readout_mode: Some(0),
        rotation: Some(0.0),
        roi: Some(1.0),
    }
}

fn snapshot_request(records: Vec<CaptureRecord>) -> SnapshotRequest {
    SnapshotRequest {
        scope: scope(),
        source_name: "C925".into(),
        records,
    }
}

fn records(conn: &Connection) -> Vec<HistoryRecord> {
    list_records(conn, &ListQuery::default()).unwrap().records
}

fn invalidate_one(conn: &mut Connection, record_id: &str) {
    assert_eq!(
        invalidate_records(
            conn,
            &InvalidateRequest {
                record_ids: vec![record_id.into()],
                reason: "Bad illumination".into()
            },
            300
        )
        .unwrap(),
        1
    );
}

fn acknowledgement(record: &HistoryRecord, status: AcknowledgeStatus) -> AcknowledgeRequest {
    AcknowledgeRequest {
        scope: scope(),
        results: vec![AcknowledgeResult {
            record_id: record.record_id.clone(),
            source_row_id: record.capture.source_row_id,
            fingerprint: record.capture.fingerprint.clone(),
            status,
            detail: Some("Native coverage row removed".into()),
        }],
    }
}

#[test]
fn reads_of_an_uninitialized_catalog_do_not_create_tables() {
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "query_only", true).unwrap();
    assert_eq!(list_records(&conn, &ListQuery::default()).unwrap().total, 0);
    assert!(pending_decisions(
        &conn,
        &PendingRequest {
            scope: scope(),
            target_guid: None
        }
    )
    .unwrap()
    .is_empty());
    assert!(!schema_exists(&conn).unwrap());
}

#[test]
fn snapshot_replay_and_target_rename_preserve_identity_and_decisions() {
    let mut conn = Connection::open_in_memory().unwrap();
    let mut request = snapshot_request(vec![capture(1)]);
    store_snapshot(&mut conn, &request, 100).unwrap();
    let id = records(&conn)[0].record_id.clone();
    invalidate_one(&mut conn, &id);
    request.source_name = "Renamed telescope".into();
    request.records[0].target_name = Some("Andromeda".into());
    store_snapshot(&mut conn, &request, 500).unwrap();
    let current = records(&conn).remove(0);
    assert_eq!(current.record_id, id);
    assert_eq!(current.state, HistoryState::Pending);
    assert_eq!(current.reason.as_deref(), Some("Bad illumination"));
    assert_eq!(current.invalidated_at, Some(300));
    assert_eq!(current.capture.target_name.as_deref(), Some("Andromeda"));
    assert_eq!(current.source_name, "Renamed telescope");
    assert_eq!(current.last_seen, 500);
    assert_eq!(
        invalidate_records(
            &mut conn,
            &InvalidateRequest {
                record_ids: vec![id],
                reason: "Changed reason".into()
            },
            600
        )
        .unwrap(),
        0
    );
    assert_eq!(
        records(&conn)[0].reason.as_deref(),
        Some("Bad illumination")
    );
}

#[test]
fn reused_ids_never_erase_pending_decisions_or_revive_superseded_generations() {
    let mut conn = Connection::open_in_memory().unwrap();
    let old = snapshot_request(vec![capture(1), capture(2)]);
    store_snapshot(&mut conn, &old, 100).unwrap();
    let first_id = records(&conn)
        .iter()
        .find(|r| r.capture.source_row_id == 1)
        .unwrap()
        .record_id
        .clone();
    invalidate_one(&mut conn, &first_id);
    let mut new = snapshot_request(vec![capture(1), capture(2)]);
    for record in &mut new.records {
        record.fingerprint = "a".repeat(64);
        record.flats_taken_date = Some(900);
    }
    store_snapshot(&mut conn, &new, 400).unwrap();
    store_snapshot(&mut conn, &old, 500).unwrap();
    let all = records(&conn);
    assert_eq!(all.len(), 4);
    assert_eq!(
        all.iter()
            .filter(|r| r.state == HistoryState::Recorded)
            .count(),
        2
    );
    assert_eq!(
        all.iter()
            .filter(|r| r.state == HistoryState::Superseded)
            .count(),
        1
    );
    let pending = pending_decisions(
        &conn,
        &PendingRequest {
            scope: scope(),
            target_guid: None,
        },
    )
    .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].record_id, first_id);
    assert_eq!(pending[0].fingerprint, format!("{:064x}", 1));
}

#[test]
fn capture_metadata_cannot_change_under_an_existing_fingerprint_and_batch_rolls_back() {
    let mut conn = Connection::open_in_memory().unwrap();
    let initial = snapshot_request(vec![capture(1)]);
    store_snapshot(&mut conn, &initial, 100).unwrap();
    let mut changed = capture(1);
    changed.gain = Some(200);
    assert!(matches!(
        store_snapshot(&mut conn, &snapshot_request(vec![capture(2), changed]), 200),
        Err(AppError::Conflict(_))
    ));
    assert_eq!(records(&conn).len(), 1);
    assert_eq!(records(&conn)[0].last_seen, 100);
    assert!(matches!(
        store_snapshot(
            &mut conn,
            &snapshot_request(vec![capture(2), capture(2)]),
            300
        ),
        Err(AppError::BadRequest(_))
    ));
    assert_eq!(records(&conn).len(), 1);
}

#[test]
fn float_parsing_jitter_is_not_a_new_capture_but_a_real_change_is() {
    // The plugin widens the rotator's float32 to double and sends its
    // shortest form. A server whose JSON parser was not correctly rounded
    // stored the value two ULPs away; once the parser became exact, the
    // stored and incoming strings no longer parsed to the same double.
    let stored_form: f64 = serde_json::from_str("103.94000244140624").unwrap();
    let plugin_form: f64 = serde_json::from_str("103.94000244140625").unwrap();
    assert_ne!(
        stored_form.to_bits(),
        plugin_form.to_bits(),
        "the fixture needs the exact parser this build has"
    );
    let mut conn = Connection::open_in_memory().unwrap();
    let mut first = capture(1);
    first.rotation = Some(stored_form);
    first.roi = Some(serde_json::from_str("104.31990051269533").unwrap());
    store_snapshot(&mut conn, &snapshot_request(vec![first]), 100).unwrap();

    let mut replay = capture(1);
    replay.rotation = Some(plugin_form);
    replay.roi = Some(serde_json::from_str("104.31990051269531").unwrap());
    store_snapshot(&mut conn, &snapshot_request(vec![replay]), 200).unwrap();
    let current = records(&conn).remove(0);
    assert_eq!(current.last_seen, 200);
    assert_eq!(
        current.capture.rotation.map(f64::to_bits),
        Some(plugin_form.to_bits()),
        "the replay rewrites the stored value in the exact form"
    );

    let mut moved = capture(1);
    moved.rotation = Some(103.95);
    moved.roi = Some(serde_json::from_str("104.31990051269531").unwrap());
    assert!(matches!(
        store_snapshot(&mut conn, &snapshot_request(vec![moved]), 300),
        Err(AppError::Conflict(_))
    ));
    let mut cleared = capture(1);
    cleared.rotation = None;
    assert!(matches!(
        store_snapshot(&mut conn, &snapshot_request(vec![cleared]), 400),
        Err(AppError::Conflict(_))
    ));
}

#[test]
fn missing_rows_are_not_treated_as_invalidations() {
    let mut conn = Connection::open_in_memory().unwrap();
    store_snapshot(&mut conn, &snapshot_request(vec![capture(1)]), 100).unwrap();
    store_snapshot(&mut conn, &snapshot_request(Vec::new()), 200).unwrap();
    assert_eq!(records(&conn)[0].state, HistoryState::Recorded);
    assert!(pending_decisions(
        &conn,
        &PendingRequest {
            scope: scope(),
            target_guid: None
        }
    )
    .unwrap()
    .is_empty());
}

#[test]
fn pending_is_scoped_to_origin_and_exact_target_but_includes_profile_coverage() {
    let mut conn = Connection::open_in_memory().unwrap();
    let mut profile = capture(2);
    profile.target_guid = None;
    profile.target_name = None;
    store_snapshot(&mut conn, &snapshot_request(vec![capture(1), profile]), 100).unwrap();
    let mut other = snapshot_request(vec![capture(1)]);
    other.scope.origin_id = OTHER_ORIGIN.into();
    store_snapshot(&mut conn, &other, 100).unwrap();
    for record in records(&conn) {
        invalidate_one(&mut conn, &record.record_id);
    }
    let all = pending_decisions(
        &conn,
        &PendingRequest {
            scope: scope(),
            target_guid: None,
        },
    )
    .unwrap();
    assert_eq!(all.len(), 2);
    let selected = pending_decisions(
        &conn,
        &PendingRequest {
            scope: scope(),
            target_guid: Some(TARGET.into()),
        },
    )
    .unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].source_row_id, 1);
    let other = pending_decisions(
        &conn,
        &PendingRequest {
            scope: other.scope,
            target_guid: None,
        },
    )
    .unwrap();
    assert_eq!(other.len(), 1);
    assert_ne!(selected[0].record_id, other[0].record_id);
}

#[test]
fn acknowledgement_is_idempotent_and_preserves_first_audit_details() {
    let mut conn = Connection::open_in_memory().unwrap();
    store_snapshot(&mut conn, &snapshot_request(vec![capture(1)]), 100).unwrap();
    let record = records(&conn).remove(0);
    invalidate_one(&mut conn, &record.record_id);
    let mut ack = acknowledgement(&record, AcknowledgeStatus::Removed);
    assert_eq!(acknowledge_records(&mut conn, &ack, 400).unwrap(), 1);
    ack.results[0].detail = Some("Retry".into());
    assert_eq!(acknowledge_records(&mut conn, &ack, 500).unwrap(), 1);
    store_snapshot(&mut conn, &snapshot_request(vec![capture(1)]), 600).unwrap();
    let result = records(&conn).remove(0);
    assert_eq!(result.state, HistoryState::Removed);
    assert_eq!(result.acknowledged_at, Some(400));
    assert_eq!(
        result.detail.as_deref(),
        Some("Native coverage row removed")
    );
    assert_eq!(result.reason.as_deref(), Some("Bad illumination"));
    assert!(pending_decisions(
        &conn,
        &PendingRequest {
            scope: scope(),
            target_guid: None
        }
    )
    .unwrap()
    .is_empty());
    ack.results[0].status = AcknowledgeStatus::Absent;
    assert_eq!(acknowledge_records(&mut conn, &ack, 700).unwrap(), 1);
    assert_eq!(records(&conn)[0].state, HistoryState::Removed);
    assert_eq!(records(&conn)[0].acknowledged_at, Some(400));
    ack.results[0].status = AcknowledgeStatus::Conflict;
    assert!(matches!(
        acknowledge_records(&mut conn, &ack, 700),
        Err(AppError::Conflict(_))
    ));
}

#[test]
fn acknowledgement_refuses_wrong_origin_mismatched_identity_and_unrequested_rows() {
    let mut conn = Connection::open_in_memory().unwrap();
    store_snapshot(&mut conn, &snapshot_request(vec![capture(1)]), 100).unwrap();
    let record = records(&conn).remove(0);
    let mut ack = acknowledgement(&record, AcknowledgeStatus::Conflict);
    assert!(matches!(
        acknowledge_records(&mut conn, &ack, 200),
        Err(AppError::Conflict(_))
    ));
    invalidate_one(&mut conn, &record.record_id);
    ack.scope.origin_id = OTHER_ORIGIN.into();
    assert!(matches!(
        acknowledge_records(&mut conn, &ack, 400),
        Err(AppError::Forbidden(_))
    ));
    ack.scope.origin_id = ORIGIN.into();
    ack.results[0].fingerprint = "f".repeat(64);
    assert!(matches!(
        acknowledge_records(&mut conn, &ack, 400),
        Err(AppError::Conflict(_))
    ));
    ack.results[0].fingerprint = record.capture.fingerprint;
    ack.results[0].source_row_id = 3;
    assert!(matches!(
        acknowledge_records(&mut conn, &ack, 400),
        Err(AppError::Conflict(_))
    ));
    assert_eq!(records(&conn)[0].state, HistoryState::Pending);
}

#[test]
fn invalidation_and_acknowledgement_batches_are_atomic() {
    let mut conn = Connection::open_in_memory().unwrap();
    store_snapshot(
        &mut conn,
        &snapshot_request(vec![capture(1), capture(2)]),
        100,
    )
    .unwrap();
    let all = records(&conn);
    assert!(matches!(
        invalidate_records(
            &mut conn,
            &InvalidateRequest {
                record_ids: vec![all[0].record_id.clone(), Uuid::new_v4().to_string()],
                reason: "Bad flats".into(),
            },
            200
        ),
        Err(AppError::NotFound)
    ));
    assert!(records(&conn)
        .iter()
        .all(|r| r.state == HistoryState::Recorded));
    for record in &all {
        invalidate_one(&mut conn, &record.record_id);
    }
    let mut ack = acknowledgement(&all[0], AcknowledgeStatus::Removed);
    ack.results
        .extend(acknowledgement(&all[1], AcknowledgeStatus::Absent).results);
    ack.results[1].fingerprint = "f".repeat(64);
    assert!(acknowledge_records(&mut conn, &ack, 400).is_err());
    assert!(records(&conn)
        .iter()
        .all(|r| r.state == HistoryState::Pending));
}

#[test]
fn pagination_filters_totals_and_treats_search_wildcards_literally() {
    let mut conn = Connection::open_in_memory().unwrap();
    let mut literal = capture(1);
    literal.target_name = Some("100%_Target".into());
    let mut null_date = capture(3);
    null_date.flats_taken_date = None;
    store_snapshot(
        &mut conn,
        &snapshot_request(vec![literal, capture(2), null_date]),
        100,
    )
    .unwrap();
    let first = list_records(
        &conn,
        &ListQuery {
            limit: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(first.total, 3);
    assert_eq!(first.records[0].capture.source_row_id, 2);
    let last = list_records(
        &conn,
        &ListQuery {
            limit: Some(1),
            offset: Some(2),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(last.records[0].capture.source_row_id, 3);
    let literal = list_records(
        &conn,
        &ListQuery {
            q: Some("%_".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(literal.total, 1);
    invalidate_one(&mut conn, &literal.records[0].record_id);
    let filtered = list_records(
        &conn,
        &ListQuery {
            state: Some(HistoryState::Pending),
            q: Some("c925".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.records[0].capture.source_row_id, 1);
    assert!(list_records(
        &conn,
        &ListQuery {
            limit: Some(0),
            ..Default::default()
        }
    )
    .is_err());
    assert!(list_records(
        &conn,
        &ListQuery {
            q: Some("x".repeat(201)),
            ..Default::default()
        }
    )
    .is_err());
}

#[test]
fn request_validation_bounds_strings_counts_ids_and_finite_values() {
    let mut conn = Connection::open_in_memory().unwrap();
    assert!(store_snapshot(
        &mut conn,
        &snapshot_request((1..=1001).map(capture).collect()),
        100
    )
    .is_err());
    let mut record = capture(1);
    record.rotation = Some(f64::INFINITY);
    assert!(validate_capture(&record).is_err());
    record.rotation = Some(0.0);
    record.fingerprint = "A".repeat(64);
    assert!(validate_capture(&record).is_err());
    record.fingerprint = "a".repeat(64);
    record.source_row_id = 0;
    assert!(validate_capture(&record).is_err());
    assert!(!schema_exists(&conn).unwrap());
    let legacy = json!({"source_row_id":1,"fingerprint":"a".repeat(64),"target_guid":null,"profile_id":"profile"});
    let legacy: CaptureRecord = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.light_session_id, 0);
    assert_eq!(legacy.flats_taken_date, None);
    assert!(validate_capture(&legacy).is_ok());
}
