use psf_guard_frames::commands::template_removal::tests::{scheduler, HA};
use psf_guard_frames::commands::template_removal::*;
use psf_stacking::ts_schema::table_exists;
use rusqlite::Connection;
use std::collections::HashSet;

fn templates(conn: &Connection) -> Vec<String> {
    let mut statement = conn
        .prepare("SELECT name FROM exposuretemplate ORDER BY name")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn pull(dry_run: bool) -> crate::commands::sync::PullOptions {
    crate::commands::sync::PullOptions {
        dry_run,
        with_image_data: false,
        project_filter: None,
        deletions: Default::default(),
    }
}

fn has(changes: &[String], line: &str) -> bool {
    changes.iter().any(|change| change == line)
}

/// The rig still has a template deleted here: a pull leaves it out
/// until a plan from the rig uses it, and then it comes back for good.
#[test]
fn a_pull_leaves_out_a_template_deleted_here_until_a_plan_needs_it() {
    use crate::commands::sync::sync_pull;
    let mut local = scheduler();
    remove(&mut local, 2).unwrap().unwrap();
    let rig = scheduler();

    let summary = sync_pull(&rig, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["L"]);
    assert!(
        has(
            &summary.changes,
            "leave out exposuretemplate \"Ha\": deleted in this catalog"
        ),
        "{:?}",
        summary.changes
    );

    rig.execute(
        "INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, guid)
         VALUES (101, 'p', 300, 10, 0, 0, 10, 2, 'eg-ha')",
        [],
    )
    .unwrap();
    let summary = sync_pull(&rig, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["Ha", "L"]);
    assert!(has(
        &summary.changes,
        "bring back exposuretemplate \"Ha\": deleted in this catalog, but a plan from the source uses it"
    ));
    assert_eq!(
        local
            .query_row(
                "SELECT t.name FROM exposureplan p JOIN exposuretemplate t ON t.Id = p.exposureTemplateId WHERE p.guid = 'eg-ha'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "Ha"
    );
    assert!(removed_template_guids(&local).unwrap().is_empty());
}

/// The automatic capture import leaves a deleted template out without
/// a change line for it on every run.
#[test]
fn the_capture_import_leaves_a_deleted_template_out_quietly() {
    let mut local = scheduler();
    remove(&mut local, 2).unwrap().unwrap();
    let rig = scheduler();
    let tx = local.transaction().unwrap();
    let summary =
        crate::commands::sync::sync_arrivals(&rig, &tx, &HashSet::new(), &Default::default())
            .unwrap();
    tx.commit().unwrap();
    assert_eq!(templates(&local), ["L"]);
    assert!(
        !summary.changes.iter().any(|change| change.contains("Ha")),
        "{:?}",
        summary.changes
    );
}

/// A pull from a catalog that deleted a template deletes the copy here
/// when no plan here uses it, and records the deletion with the
/// source's date, so the rig does not bring it back.
#[test]
fn a_pull_deletes_a_template_the_source_catalog_deleted() {
    use crate::commands::sync::sync_pull;
    let mut source = scheduler();
    remove(&mut source, 2).unwrap().unwrap();
    source
        .execute(&format!("UPDATE {TABLE} SET removed_at = 1700000000"), [])
        .unwrap();

    let local = scheduler();
    let preview = sync_pull(&source, &local, &pull(true)).unwrap();
    assert_eq!(preview.exposuretemplate.deleted, 1);
    assert_eq!(preview.deleted_template_guids, [HA]);
    assert_eq!(templates(&local), ["Ha", "L"], "a dry run deletes nothing");

    let summary = sync_pull(&source, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["L"]);
    assert!(has(
        &summary.changes,
        "delete exposuretemplate \"Ha\": deleted in the source catalog"
    ));
    assert_eq!(
        local
            .query_row(
                &format!("SELECT removed_at, origin FROM {TABLE}"),
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .unwrap(),
        (1_700_000_000, "sync".to_string())
    );
    let rig = scheduler();
    sync_pull(&rig, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["L"], "the rig does not bring it back");

    // A plan here keeps the template.
    let local = scheduler();
    local
        .execute(
            "INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, guid)
             VALUES (101, 'p', 300, 10, 0, 0, 10, 2, 'eg-local')",
            [],
        )
        .unwrap();
    let summary = sync_pull(&source, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["Ha", "L"]);
    assert!(has(
        &summary.changes,
        "keep exposuretemplate \"Ha\": deleted in the source catalog, but 1 exposure plan here uses it"
    ));
}

/// A source that has the template again does not mean to delete it,
/// and an apply deletes only what its preview listed.
#[test]
fn a_live_template_or_one_missing_from_the_preview_stays() {
    use crate::commands::sync::sync_pull;
    let mut source = scheduler();
    remove(&mut source, 2).unwrap().unwrap();
    let local = scheduler();
    let mut options = pull(false);
    options.deletions.previewed = Some(HashSet::new());
    let summary = sync_pull(&source, &local, &options).unwrap();
    assert_eq!(templates(&local), ["Ha", "L"]);
    assert!(has(
        &summary.changes,
        "keep exposuretemplate \"Ha\": deleted in the source catalog, but it was not in the preview; preview again"
    ));

    source
        .execute(
            &format!("INSERT INTO exposuretemplate (Id, profileId, name, filtername, guid) VALUES (2, 'p', 'Ha', 'Ha', '{HA}')"),
            [],
        )
        .unwrap();
    let summary = sync_pull(&source, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["Ha", "L"]);
    assert_eq!(summary.exposuretemplate.deleted, 0);
}

/// A planning push into a rig's Target Scheduler database deletes the
/// template there and writes no PSF Guard table.
#[test]
fn a_planning_push_deletes_the_template_on_the_rig_without_a_record() {
    use crate::commands::sync::{sync_planning, PlanningOptions, SyncDestination};
    let mut source = scheduler();
    remove(&mut source, 2).unwrap().unwrap();
    let rig = scheduler();
    let summary = sync_planning(
        &source,
        &rig,
        &PlanningOptions {
            dry_run: false,
            project_filter: None,
            destination: SyncDestination::Scheduler,
            deletions: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(summary.exposuretemplate.deleted, 1);
    assert_eq!(templates(&rig), ["L"]);
    assert!(!table_exists(&rig, TABLE));
}

/// The rig's copy of a template can have another GUID (two copies of
/// one Target Scheduler database fill GUIDs in apart). A pull finds it
/// by its settings and leaves it out, and the record takes its GUID so
/// the next export deletes it on the rig.
#[test]
fn a_copy_under_another_guid_stays_out_and_the_record_takes_its_guid() {
    use crate::commands::sync::sync_pull;
    const RIG_HA: &str = "55555555-5555-4555-8555-555555555555";
    let mut local = scheduler();
    remove(&mut local, 2).unwrap().unwrap();
    let rig = scheduler();
    rig.execute(
        &format!("UPDATE exposuretemplate SET guid = '{RIG_HA}' WHERE Id = 2"),
        [],
    )
    .unwrap();
    let summary = sync_pull(&rig, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["L"], "{:?}", summary.changes);
    assert_eq!(
        removed_template_guids(&local).unwrap(),
        HashSet::from([RIG_HA.to_string()])
    );
    // A template with other settings and its own GUID is another
    // template, and arrives.
    rig.execute(
        "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, guid)
         VALUES (3, 'p', 'Ha', 'Ha', 120, '66666666-6666-4666-8666-666666666666')",
        [],
    )
    .unwrap();
    sync_pull(&rig, &local, &pull(false)).unwrap();
    assert_eq!(templates(&local), ["Ha", "L"]);
}

/// Templates belong to no project: a sync limited to some projects
/// leaves the source's template deletions for a full one.
#[test]
fn a_sync_limited_to_some_projects_deletes_no_template() {
    use crate::commands::sync::sync_pull;
    let mut source = scheduler();
    remove(&mut source, 2).unwrap().unwrap();
    let local = scheduler();
    let mut options = pull(false);
    options.project_filter = Some("M31".into());
    let summary = sync_pull(&source, &local, &options).unwrap();
    assert_eq!(summary.exposuretemplate.deleted, 0);
    assert_eq!(templates(&local), ["Ha", "L"]);
}

/// A deletion record sent without a date is dated when it arrives, not
/// 1970.
#[test]
fn a_record_without_a_date_is_dated_on_arrival() {
    use crate::commands::sync::sync_pull;
    let source = scheduler();
    source
        .execute_batch(&format!(
            "DELETE FROM exposuretemplate WHERE Id = 2;
             CREATE TABLE {TABLE} (template_guid TEXT, name TEXT);
             INSERT INTO {TABLE} VALUES ('{HA}', 'Ha');"
        ))
        .unwrap();
    let local = scheduler();
    sync_pull(&source, &local, &pull(false)).unwrap();
    let removed_at: i64 = local
        .query_row(&format!("SELECT removed_at FROM {TABLE}"), [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(removed_at > 1_700_000_000, "{removed_at}");
}
