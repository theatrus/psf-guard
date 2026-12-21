use crate::commands::import::{import_frames, ImportOptions};
use psf_guard_frames::renamed_lights::*;
use psf_stacking::frame_headers::FrameMeta;
use rusqlite::params;
use rusqlite::Connection;
#[cfg(test)]
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

pub const TARGET: &str = "Jellyfish Nebula SHO";
pub const OLD_NAME: &str =
    "Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_Session_2026-10-27_0051.fits";
pub const NEW_NAME: &str =
    "Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_Session_2026-10-27A_0051.fits";
pub const CAPTURED: &str = "2026-10-27T23:06:46";

pub fn frame(path: &Path) -> FrameMeta {
    FrameMeta {
        path: path.to_path_buf(),
        readable: true,
        image_type: Some("LIGHT".into()),
        object: Some(TARGET.into()),
        filter: Some("SII".into()),
        timestamp: chrono::NaiveDateTime::parse_from_str(CAPTURED, "%Y-%m-%dT%H:%M:%S")
            .ok()
            .map(|at| at.and_utc().timestamp()),
        date_obs: Some(CAPTURED.into()),
        date_obs_utc: Some(CAPTURED.into()),
        exposure_s: Some(300.0),
        gain: Some(100),
        offset: Some(30),
        binning_x: Some(1),
        binning_y: Some(1),
        ra_deg: Some(94.3),
        dec_deg: Some(22.5),
        telescope: Some("EdgeHD".into()),
        camera: Some("ASI2600".into()),
        focal_length_mm: Some(1960.0),
        ..Default::default()
    }
}

/// A catalog file and an image folder, with one light imported from
/// `OLD_NAME`.
pub struct Catalog {
    _dir: tempfile::TempDir,
    pub db: PathBuf,
    pub images: PathBuf,
    pub conn: Connection,
}

impl Catalog {
    pub fn with_first_import() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("catalog.sqlite");
        let images = dir.path().join("images");
        std::fs::create_dir_all(&images).unwrap();
        let mut conn = Connection::open(&db).unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        std::fs::write(images.join(OLD_NAME), b"fits").unwrap();
        let outcome = import_frames(
            &mut conn,
            vec![frame(&images.join(OLD_NAME))],
            &ImportOptions::default(),
        )
        .unwrap();
        assert_eq!(outcome.imported, 1);
        Self {
            _dir: dir,
            db,
            images,
            conn,
        }
    }

    pub fn rename(&self) {
        std::fs::rename(self.images.join(OLD_NAME), self.images.join(NEW_NAME)).unwrap();
    }

    pub fn finder(&self, walked: Option<&[&str]>) -> FileFinder {
        FileFinder::in_folders(
            None,
            vec![self.images.clone()],
            walked.map(|names| names.iter().map(|name| name.to_lowercase()).collect()),
        )
    }

    pub fn import_new_name(
        &mut self,
        finder: Option<FileFinder>,
    ) -> crate::commands::import::ImportOutcome {
        import_frames(
            &mut self.conn,
            vec![frame(&self.images.join(NEW_NAME))],
            &ImportOptions {
                find_files: finder,
                ..ImportOptions::default()
            },
        )
        .unwrap()
    }

    /// (Id, guid, FileName, grade) of each light, by Id.
    pub fn lights(&self) -> Vec<(i64, String, String, i64)> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT Id, guid, json_extract(metadata, '$.FileName'), gradingStatus
                 FROM acquiredimage ORDER BY Id",
            )
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn grade(&self, id: i64, grade: i64) {
        self.conn
            .execute(
                "UPDATE acquiredimage SET gradingStatus = ?1 WHERE Id = ?2",
                params![grade, id],
            )
            .unwrap();
    }

    /// Catalogue light `row` again under `guid`, as a merge of another
    /// catalog that holds the same frame under a guid of its own does:
    /// in a twin of its target, also under a guid of its own.
    /// `file_name` gives the copy another name.
    fn copy_light(&self, row: i64, guid: &str, file_name: Option<&str>) -> i64 {
        self.conn
            .execute_batch(&format!(
                "CREATE TEMP TABLE twin_project AS SELECT * FROM project LIMIT 1;
                 UPDATE twin_project SET Id = NULL, guid = 'project-{guid}';
                 INSERT INTO project SELECT * FROM twin_project;
                 DROP TABLE twin_project;
                 CREATE TEMP TABLE twin_target AS SELECT * FROM target LIMIT 1;
                 UPDATE twin_target SET Id = NULL, guid = 'target-{guid}',
                     projectid = (SELECT Id FROM project WHERE guid = 'project-{guid}');
                 INSERT INTO target SELECT * FROM twin_target;
                 DROP TABLE twin_target;
                 CREATE TEMP TABLE copy AS SELECT * FROM acquiredimage WHERE Id = {row};
                 UPDATE copy SET Id = NULL, guid = '{guid}', exposureId = 0,
                     projectId = (SELECT Id FROM project WHERE guid = 'project-{guid}'),
                     targetId = (SELECT Id FROM target WHERE guid = 'target-{guid}');
                 INSERT INTO acquiredimage SELECT * FROM copy;
                 DROP TABLE copy;"
            ))
            .unwrap();
        let id = self.conn.last_insert_rowid();
        if let Some(file_name) = file_name {
            let path = self.images.join(file_name).to_string_lossy().into_owned();
            self.conn
                .execute(
                    "UPDATE acquiredimage SET metadata = json_set(metadata, '$.FileName', ?1)
                     WHERE Id = ?2",
                    params![path, id],
                )
                .unwrap();
        }
        id
    }

    /// (acquired, accepted) of the light's exposure plan.
    fn plan_counts(&self) -> (i64, i64) {
        self.conn
            .query_row("SELECT acquired, accepted FROM exposureplan", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap()
    }

    /// The state the reported catalog was in: the renamed file was
    /// imported as a second light.
    fn with_twin() -> Self {
        let mut catalog = Self::with_first_import();
        catalog.rename();
        let outcome = catalog.import_new_name(None);
        assert_eq!(outcome.imported, 1, "without a finder, as before");
        assert_eq!(catalog.lights().len(), 2);
        catalog
    }
}

#[test]
fn a_renamed_file_takes_over_the_light_its_old_name_made() {
    let mut catalog = Catalog::with_first_import();
    let [(id, guid, _, _)] = catalog.lights().try_into().unwrap();
    catalog.grade(id, 1);
    catalog.rename();

    let finder = catalog.finder(Some(&[NEW_NAME]));
    let outcome = catalog.import_new_name(Some(finder));

    assert_eq!((outcome.renamed, outcome.imported), (1, 0));
    let new_path = catalog.images.join(NEW_NAME).to_string_lossy().into_owned();
    assert_eq!(catalog.lights(), vec![(id, guid, new_path, 1)]);
}

#[test]
fn a_copy_of_a_light_whose_file_is_there_imports_as_before() {
    let mut catalog = Catalog::with_first_import();
    std::fs::copy(catalog.images.join(OLD_NAME), catalog.images.join(NEW_NAME)).unwrap();

    let finder = catalog.finder(Some(&[OLD_NAME, NEW_NAME]));
    let outcome = catalog.import_new_name(Some(finder));

    assert_eq!((outcome.renamed, outcome.imported), (0, 1));
    assert_eq!(catalog.lights().len(), 2);
}

#[test]
fn a_different_exposure_is_not_taken_for_a_renamed_file() {
    let mut catalog = Catalog::with_first_import();
    catalog.rename();
    let finder = catalog.finder(Some(&[NEW_NAME]));
    let mut later = frame(&catalog.images.join(NEW_NAME));
    later.date_obs_utc = Some("2026-10-27T23:12:01".into());
    later.timestamp = later.timestamp.map(|at| at + 315);

    let outcome = import_frames(
        &mut catalog.conn,
        vec![later],
        &ImportOptions {
            find_files: Some(finder),
            ..ImportOptions::default()
        },
    )
    .unwrap();

    assert_eq!((outcome.renamed, outcome.imported), (0, 1));
}

#[test]
fn merge_folds_the_twin_into_the_first_light() {
    let mut catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let (first, twin) = (lights[0].clone(), lights[1].clone());
    // The renamed file was graded, as it is the one with pixels.
    catalog.grade(twin.0, 1);
    psf_stacking::db::reconcile_accepted_counts(&catalog.conn).unwrap();
    assert_eq!(catalog.plan_counts(), (2, 1));
    let finder = catalog.finder(None);
    let protected = BTreeSet::new();

    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    assert_eq!(report.pairs.len(), 1, "{report:?}");
    assert_eq!(
        (
            i64::from(report.pairs[0].kept.id),
            i64::from(report.pairs[0].twin.id)
        ),
        (first.0, twin.0)
    );
    assert!(report.pairs[0].takes_grade);

    let outcome = merge(&mut catalog.conn, &finder, &protected).unwrap();

    assert_eq!(outcome.merged.len(), 1);
    assert_eq!(
        catalog.lights(),
        vec![(first.0, first.1.clone(), twin.2.clone(), 1)]
    );
    assert_eq!(catalog.plan_counts(), (1, 1));
    // A sync that sends the first light's old name leaves the new one.
    assert_eq!(
        renamed(&catalog.conn).unwrap()[&first.1],
        Renamed {
            source_name: first.2.clone(),
            file_name: twin.2.clone(),
        }
    );
    // A pull from a catalog that still has the twin leaves it out.
    assert!(
        psf_guard_frames::commands::reject_removal::removed_guids(&catalog.conn)
            .unwrap()
            .contains(&twin.1)
    );
    // Nothing is left to merge.
    assert!(plan(&catalog.conn, &finder, &protected)
        .unwrap()
        .pairs
        .is_empty());
}

#[test]
fn twins_with_different_grades_or_a_report_stay() {
    let catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let finder = catalog.finder(None);

    catalog.grade(lights[0].0, 2);
    catalog.grade(lights[1].0, 1);
    let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
    assert!(report.pairs.is_empty());
    assert!(
        report.held[0].reason.contains("different grades"),
        "{report:?}"
    );

    catalog.grade(lights[0].0, 0);
    let protected = BTreeSet::from([lights[1].1.clone()]);
    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    assert!(report.pairs.is_empty());
    assert!(
        report.held[0].reason.contains("collaboration"),
        "{report:?}"
    );
}

#[test]
fn copies_of_the_first_light_fold_into_one_light_with_the_twin() {
    let mut catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let (first, twin) = (lights[0].clone(), lights[1].clone());
    let copy = catalog.copy_light(first.0, "merged-copy", None);
    // The copy was graded in the catalog it came from.
    catalog.grade(copy, 1);
    let finder = catalog.finder(None);
    let protected = BTreeSet::new();

    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    assert!(report.held.is_empty(), "{report:?}");
    let [pair] = report.pairs.as_slice() else {
        panic!("{report:?}");
    };
    // The first light stays, in the target the renamed file was
    // imported into, and takes the copy's grade.
    assert_eq!(
        (i64::from(pair.kept.id), i64::from(pair.twin.id)),
        (first.0, twin.0)
    );
    assert_eq!(
        pair.copies
            .iter()
            .map(|light| i64::from(light.id))
            .collect::<Vec<_>>(),
        vec![copy]
    );
    assert!(pair.takes_grade);

    let outcome = merge(&mut catalog.conn, &finder, &protected).unwrap();

    assert_eq!(outcome.merged.len(), 1);
    assert_eq!(
        catalog.lights(),
        vec![(first.0, first.1.clone(), twin.2.clone(), 1)]
    );
    let removed = psf_guard_frames::commands::reject_removal::removed_guids(&catalog.conn).unwrap();
    assert!(removed.contains("merged-copy") && removed.contains(&twin.1));
    let after = plan(&catalog.conn, &finder, &protected).unwrap();
    assert!(after.pairs.is_empty() && after.held.is_empty(), "{after:?}");
}

#[test]
fn a_renamed_file_catalogued_twice_folds_in_too() {
    let mut catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let (first, twin) = (lights[0].clone(), lights[1].clone());
    // Both catalogs imported the folder before and after the rename.
    let copy = catalog.copy_light(first.0, "merged-first", None);
    let twin_copy = catalog.copy_light(twin.0, "merged-twin", None);
    let finder = catalog.finder(None);
    let protected = BTreeSet::new();

    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    assert!(report.held.is_empty(), "{report:?}");
    let [pair] = report.pairs.as_slice() else {
        panic!("{report:?}");
    };
    assert_eq!(
        (i64::from(pair.kept.id), i64::from(pair.twin.id)),
        (first.0, twin.0)
    );
    let ids = |lights: &[Light]| {
        lights
            .iter()
            .map(|light| i64::from(light.id))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (ids(&pair.copies), ids(&pair.twin_copies)),
        (vec![copy], vec![twin_copy])
    );

    merge(&mut catalog.conn, &finder, &protected).unwrap();

    assert_eq!(
        catalog.lights(),
        vec![(first.0, first.1.clone(), twin.2.clone(), 0)]
    );
}

/// Target Scheduler's record of the first light, in another profile
/// with its own project, target (named `target_name` when given) and
/// exposure plan, under the name before the rename. Returns its id and
/// file name.
fn add_target_scheduler_record(
    catalog: &Catalog,
    first: i64,
    target_name: Option<&str>,
) -> (i64, String) {
    let old_path = format!(r"C:\Users\astro\Documents\NINA_Images\{OLD_NAME}");
    let metadata = serde_json::json!({
        "FileName": old_path,
        "SessionId": 113,
        "FilterName": "SII",
        "ExposureStartTime": "2026-10-27T23:06:46.4882859Z",
        "ExposureDuration": 300.0,
        "Gain": 100,
        "Offset": 30,
        "DetectedStars": 687,
        "HFR": 2.44,
        "GuidingRMS": 0.48,
        "GuidingRMSArcSec": 1.65,
        "Airmass": 1.3536962022283023,
        "FocuserPosition": 5735,
    })
    .to_string();
    catalog
        .conn
        .execute_batch(
            "CREATE TEMP TABLE ts_project AS SELECT * FROM project LIMIT 1;
         UPDATE ts_project SET Id = NULL, guid = 'ts-project', profileId = 'ts-profile',
             name = 'IC 443 Jellyfish Nebula';
         INSERT INTO project SELECT * FROM ts_project;
         DROP TABLE ts_project;
         CREATE TEMP TABLE ts_target AS SELECT * FROM target LIMIT 1;
         UPDATE ts_target SET Id = NULL, guid = 'ts-target',
             projectid = (SELECT Id FROM project WHERE guid = 'ts-project');
         INSERT INTO target SELECT * FROM ts_target;
         DROP TABLE ts_target;
         CREATE TEMP TABLE ts_plan AS SELECT * FROM exposureplan LIMIT 1;
         UPDATE ts_plan SET Id = NULL, guid = 'ts-plan', profileId = 'ts-profile',
             desired = 45, acquired = 1, accepted = 1,
             targetid = (SELECT Id FROM target WHERE guid = 'ts-target');
         INSERT INTO exposureplan SELECT * FROM ts_plan;
         DROP TABLE ts_plan;",
        )
        .unwrap();
    catalog
        .conn
        .execute(
            "INSERT INTO acquiredimage (projectId, targetId, acquireddate, filtername,
             gradingStatus, metadata, profileId, exposureId, guid)
         SELECT p.Id, t.Id, a.acquireddate, 'SII', 1, ?1, 'ts-profile', e.Id, 'ts-light'
         FROM project p, target t, exposureplan e, acquiredimage a
         WHERE p.guid = 'ts-project' AND t.guid = 'ts-target' AND e.guid = 'ts-plan'
             AND a.Id = ?2",
            params![metadata, first],
        )
        .unwrap();
    let ts_id = catalog.conn.last_insert_rowid();
    if let Some(name) = target_name {
        catalog
            .conn
            .execute(
                "UPDATE target SET name = ?1 WHERE guid = 'ts-target'",
                [name],
            )
            .unwrap();
    }
    (ts_id, old_path)
}

#[test]
fn target_schedulers_record_of_a_light_stays_over_an_import_of_it() {
    // Target Scheduler recorded the exposure under another profile,
    // with its own project, target and plan. An import of the capture
    // folder catalogued it again before the rename, and once more
    // after it.
    let mut catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let (first, twin) = (lights[0].clone(), lights[1].clone());
    catalog.grade(twin.0, 1);
    let (ts_id, old_path) = add_target_scheduler_record(&catalog, first.0, None);
    let placed = |catalog: &Catalog| -> (String, i64, i64, i64, String) {
        catalog
            .conn
            .query_row(
                "SELECT a.profileId, a.projectId, a.targetId, a.exposureId, p.guid
                 FROM acquiredimage a JOIN project p ON p.Id = a.projectId
                 WHERE a.guid = 'ts-light'",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap()
    };
    let counts = |catalog: &Catalog, guid: &str| -> (i64, i64) {
        catalog
            .conn
            .query_row(
                "SELECT acquired, accepted FROM exposureplan WHERE guid = ?1",
                [guid],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    let import_plan: String = catalog
        .conn
        .query_row(
            "SELECT e.guid FROM exposureplan e JOIN acquiredimage a ON a.exposureId = e.Id
             WHERE a.Id = ?1",
            [first.0],
            |row| row.get(0),
        )
        .unwrap();
    psf_stacking::db::reconcile_accepted_counts(&catalog.conn).unwrap();
    assert_eq!(counts(&catalog, &import_plan), (2, 1));
    assert_eq!(counts(&catalog, "ts-plan"), (1, 1));
    let before = placed(&catalog);
    assert_eq!(before.4, "ts-project");
    let finder = catalog.finder(None);
    let protected = BTreeSet::new();

    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    assert!(report.held.is_empty(), "{report:?}");
    let [pair] = report.pairs.as_slice() else {
        panic!("{report:?}");
    };
    // Target Scheduler's row stays, though the import's is in the
    // renamed file's target and is older.
    assert_eq!(
        (i64::from(pair.kept.id), i64::from(pair.twin.id)),
        (ts_id, twin.0)
    );
    assert_eq!(
        pair.copies
            .iter()
            .map(|light| i64::from(light.id))
            .collect::<Vec<_>>(),
        vec![first.0]
    );
    assert!(!pair.takes_grade);

    merge(&mut catalog.conn, &finder, &protected).unwrap();

    assert_eq!(
        catalog.lights(),
        vec![(ts_id, "ts-light".to_string(), twin.2.clone(), 1)]
    );
    assert_eq!(placed(&catalog), before);
    assert_eq!(counts(&catalog, "ts-plan"), (1, 1));
    assert_eq!(counts(&catalog, &import_plan), (0, 0));
    // A Target Scheduler sync sends the name it recorded; the light
    // keeps the renamed file.
    assert_eq!(
        renamed(&catalog.conn).unwrap()["ts-light"],
        Renamed {
            source_name: old_path,
            file_name: twin.2.clone(),
        }
    );
    let merged: BTreeSet<String> = catalog
        .conn
        .prepare("SELECT removed_guid FROM psf_guard_merged_light WHERE kept_guid = 'ts-light'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(merged, BTreeSet::from([first.1, twin.1]));
}

/// The state issue #1100's second database shows: the target was
/// renamed in N.I.N.A. after the import, and an earlier merge already
/// removed the import's light under the old name. Target Scheduler's
/// record and the renamed file's light are left, in targets with
/// different names. The renamed file's headers gave `focuser`.
fn renamed_target_catalog(focuser: i64) -> (Catalog, i64, String, (i64, String, String, i64)) {
    let catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let (first, twin) = (lights[0].clone(), lights[1].clone());
    let (ts_id, old_path) =
        add_target_scheduler_record(&catalog, first.0, Some("IC 443 Jellyfish Nebula SHO"));
    catalog
        .conn
        .execute("DELETE FROM acquiredimage WHERE Id = ?1", [first.0])
        .unwrap();
    catalog
        .conn
        .execute(
            "UPDATE acquiredimage SET metadata = json_set(metadata,
                 '$.Airmass', 1.3536962022283, '$.FocuserPosition', ?1)
             WHERE Id = ?2",
            params![focuser, twin.0],
        )
        .unwrap();
    psf_stacking::db::reconcile_accepted_counts(&catalog.conn).unwrap();
    (catalog, ts_id, old_path, twin)
}

pub fn plan_counts(catalog: &Catalog, guid: &str) -> (i64, i64) {
    catalog
        .conn
        .query_row(
            "SELECT acquired, accepted FROM exposureplan WHERE guid = ?1",
            [guid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn another_rigs_frame_in_another_target_is_not_a_renamed_copy() {
    // Same second, exposure and filter, but another rig's focuser
    // position: a different frame, though Target Scheduler's file is
    // gone and the import's is present.
    let (catalog, _, _, _) = renamed_target_catalog(6120);
    let finder = catalog.finder(None);

    let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
    assert!(
        report.pairs.is_empty() && report.held.is_empty(),
        "{report:?}"
    );
}

#[test]
fn an_import_relinks_target_schedulers_record_in_a_renamed_target() {
    // Only Target Scheduler's record of the frame is catalogued, and
    // its target was renamed in N.I.N.A.; the renamed file still
    // carries the old target name in OBJECT.
    let catalog = Catalog::with_first_import();
    let first = catalog.lights()[0].clone();
    let (ts_id, _) =
        add_target_scheduler_record(&catalog, first.0, Some("IC 443 Jellyfish Nebula SHO"));
    catalog
        .conn
        .execute("DELETE FROM acquiredimage WHERE Id = ?1", [first.0])
        .unwrap();
    catalog.rename();
    let finder = catalog.finder(None);
    let new_path = catalog.images.join(NEW_NAME);
    let with_readings = |focuser_position| FrameMeta {
        airmass: Some(1.35370),
        focuser_position,
        ..frame(&new_path)
    };

    // Another rig's focuser position, or no readings: not this frame.
    for other in [with_readings(Some(6120)), with_readings(None)] {
        let other = FrameMeta {
            airmass: other.focuser_position.and(other.airmass),
            ..other
        };
        assert!(relink_renamed(&catalog.conn, &[other], &finder)
            .unwrap()
            .is_empty());
    }
    let relinked = relink_renamed(&catalog.conn, &[with_readings(Some(5735))], &finder).unwrap();

    assert_eq!(relinked, vec![0]);
    assert_eq!(
        catalog.lights(),
        vec![(
            ts_id,
            "ts-light".to_string(),
            new_path.to_string_lossy().into_owned(),
            1
        )]
    );
}

#[test]
fn target_schedulers_record_matches_an_import_in_a_target_renamed_since() {
    let (mut catalog, ts_id, old_path, twin) = renamed_target_catalog(5735);
    let import_plan: String = catalog
        .conn
        .query_row(
            "SELECT e.guid FROM exposureplan e JOIN acquiredimage a ON a.exposureId = e.Id
             WHERE a.Id = ?1",
            [twin.0],
            |row| row.get(0),
        )
        .unwrap();
    let import_before = plan_counts(&catalog, &import_plan);
    let finder = catalog.finder(None);
    let protected = BTreeSet::new();

    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    assert!(report.held.is_empty(), "{report:?}");
    let [pair] = report.pairs.as_slice() else {
        panic!("{report:?}");
    };
    assert_eq!(
        (i64::from(pair.kept.id), i64::from(pair.twin.id)),
        (ts_id, twin.0)
    );
    assert!(pair.copies.is_empty());

    merge(&mut catalog.conn, &finder, &protected).unwrap();

    assert_eq!(
        catalog.lights(),
        vec![(ts_id, "ts-light".to_string(), twin.2.clone(), 1)]
    );
    assert_eq!(
        renamed(&catalog.conn).unwrap()["ts-light"],
        Renamed {
            source_name: old_path,
            file_name: twin.2.clone(),
        }
    );
    // Target Scheduler's plan keeps counting the frame; the import's
    // counts one fewer.
    assert_eq!(plan_counts(&catalog, "ts-plan"), (1, 1));
    assert_eq!(
        plan_counts(&catalog, &import_plan),
        (import_before.0 - 1, import_before.1)
    );
}

#[test]
fn two_imports_in_differently_named_targets_still_differ() {
    // Between two lights an import made, the target's name still
    // counts: neither is Target Scheduler's record.
    let catalog = Catalog::with_twin();
    let lights = catalog.lights();
    catalog
        .conn
        .execute_batch(
            "CREATE TEMP TABLE other_target AS SELECT * FROM target LIMIT 1;
             UPDATE other_target SET Id = NULL, guid = 'other-target', name = 'Another target';
             INSERT INTO target SELECT * FROM other_target;
             DROP TABLE other_target;",
        )
        .unwrap();
    catalog
        .conn
        .execute(
            "UPDATE acquiredimage SET targetId = (SELECT Id FROM target WHERE guid = 'other-target')
             WHERE Id = ?1",
            [lights[1].0],
        )
        .unwrap();
    let finder = catalog.finder(None);

    let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
    assert!(
        report.pairs.is_empty() && report.held.is_empty(),
        "{report:?}"
    );
}

#[test]
fn a_copy_that_must_stay_is_the_light_kept() {
    let mut catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let (first, twin) = (lights[0].clone(), lights[1].clone());
    let copy = catalog.copy_light(first.0, "reported-copy", None);
    let finder = catalog.finder(None);
    let protected = BTreeSet::from(["reported-copy".to_string()]);

    let report = plan(&catalog.conn, &finder, &protected).unwrap();
    let [pair] = report.pairs.as_slice() else {
        panic!("{report:?}");
    };
    assert_eq!(
        (i64::from(pair.kept.id), i64::from(pair.copies[0].id)),
        (copy, first.0),
        "{report:?}"
    );

    merge(&mut catalog.conn, &finder, &protected).unwrap();
    assert_eq!(
        catalog.lights(),
        vec![(copy, "reported-copy".to_string(), twin.2.clone(), 0)]
    );
}

#[test]
fn missing_lights_of_other_names_or_grades_stay() {
    let catalog = Catalog::with_twin();
    let lights = catalog.lights();
    let finder = catalog.finder(None);
    let reasons = || {
        let report = plan(&catalog.conn, &finder, &BTreeSet::new()).unwrap();
        assert!(report.pairs.is_empty(), "{report:?}");
        report
            .held
            .into_iter()
            .map(|held| held.reason)
            .collect::<Vec<_>>()
    };
    let remove = |id: i64| {
        catalog
            .conn
            .execute("DELETE FROM acquiredimage WHERE Id = ?1", [id])
            .unwrap();
    };

    // A missing light of another name is the same exposure: which of
    // the two the renamed file is cannot be told.
    let other = catalog.copy_light(
        lights[0].0,
        "other-name",
        Some("Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_0051.fits"),
    );
    let held = reasons();
    assert!(
        !held.is_empty()
            && held
                .iter()
                .all(|reason| reason.contains("under another name")),
        "{held:?}"
    );
    remove(other);

    // A copy under the first light's name that matches the renamed
    // file but not the first light (their exposures differ by just
    // under twice the tolerance): not a copy of the first light.
    let set_exposure = |id: i64, seconds: f64| {
        catalog
            .conn
            .execute(
                "UPDATE acquiredimage SET metadata =
                     json_set(metadata, '$.ExposureDuration', ?1) WHERE Id = ?2",
                params![seconds, id],
            )
            .unwrap();
    };
    let drifted = catalog.copy_light(lights[0].0, "drifted", None);
    set_exposure(lights[1].0, 300.0008);
    set_exposure(drifted, 300.0016);
    // Each of the two missing lights is listed, since neither is a
    // copy of the other.
    let held = reasons();
    assert!(
        held.len() == 2
            && held
                .iter()
                .all(|reason| reason == "it matches lights that are not copies of one another"),
        "{held:?}"
    );
    remove(drifted);
    set_exposure(lights[1].0, 300.0);

    // Copies graded differently stay until someone grades them alike,
    // and are listed once.
    let copy = catalog.copy_light(lights[0].0, "graded-copy", None);
    catalog.grade(copy, 2);
    catalog.grade(lights[0].0, 1);
    let held = reasons();
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(held[0].contains("grade them to match"), "{held:?}");
}

#[test]
fn twins_stay_while_both_files_are_there() {
    let catalog = Catalog::with_twin();
    std::fs::write(catalog.images.join(OLD_NAME), b"fits").unwrap();

    let report = plan(&catalog.conn, &catalog.finder(None), &BTreeSet::new()).unwrap();

    assert!(
        report.pairs.is_empty() && report.held.is_empty(),
        "{report:?}"
    );
}

#[test]
fn the_repair_copies_the_database_first_and_only_when_it_merges() {
    let catalog = Catalog::with_twin();
    let finder = catalog.finder(None);
    let backups = |catalog: &Catalog| {
        std::fs::read_dir(catalog.db.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".before-renamed-merge-")
            })
            .count()
    };

    let repaired = repair_database(&catalog.db, &finder, &BTreeSet::new()).unwrap();
    assert_eq!(repaired.outcome.merged.len(), 1);
    assert!(repaired.backup.is_some());
    assert_eq!(backups(&catalog), 1);
    // The copy holds both lights, as they were.
    let copy = Connection::open(repaired.backup.unwrap()).unwrap();
    let rows: i64 = copy
        .query_row("SELECT count(*) FROM acquiredimage", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 2);

    let again = repair_database(&catalog.db, &finder, &BTreeSet::new()).unwrap();
    assert!(again.outcome.merged.is_empty() && again.backup.is_none());
    assert_eq!(backups(&catalog), 1);
}

/// The catalog's light as a sync's source would send it: renamed here
/// after the copy is taken.
pub fn relinked_with_source() -> (Catalog, Connection, String) {
    let mut catalog = Catalog::with_first_import();
    let copy = catalog.db.with_file_name("source.sqlite");
    catalog
        .conn
        .execute("VACUUM INTO ?1", [copy.to_string_lossy()])
        .unwrap();
    catalog.rename();
    let finder = catalog.finder(Some(&[NEW_NAME]));
    assert_eq!(catalog.import_new_name(Some(finder)).renamed, 1);
    let new_path = catalog.images.join(NEW_NAME).to_string_lossy().into_owned();
    (catalog, Connection::open(copy).unwrap(), new_path)
}
