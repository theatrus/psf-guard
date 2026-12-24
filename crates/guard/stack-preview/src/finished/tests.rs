use super::*;
use crate::test_host::TestCatalog;
use crate::test_stacks::{finished_entry as entry, keep_finished, ready_group};
use psf_stacking::ids::TargetId;

fn frame(image_id: i32, disposition: &str) -> StackFrameDecision {
    serde_json::from_value(serde_json::json!({
        "image_id": image_id,
        "disposition": disposition,
    }))
    .unwrap()
}

/// A catalog with one target and three lights, over two nights, whose files
/// are away.
fn catalog(storage: &FsPath) -> TestCatalog {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Project','profile','project-one');
         CREATE TABLE psf_guard_project_processing(project_key TEXT PRIMARY KEY,
             split_exposure_groups INTEGER NOT NULL,split_chosen INTEGER);
         INSERT INTO psf_guard_project_processing VALUES('guid:project-one',0,1);
         INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
             VALUES(1,'Target',1,1,10,20,0,0,100,'target-one');
         INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,
                                   filtername,guid)
             VALUES(1,1,1,1,'{\"FileName\":\"a.fits\"}',1767232800,'Ha','frame-1'),
                   (2,1,1,1,'{\"FileName\":\"b.fits\"}',1767319200,'Ha','frame-2'),
                   (3,1,1,1,'{\"FileName\":\"c.fits\"}',1767319500,'Ha',NULL);",
    )
    .unwrap();
    let mut catalog = TestCatalog::new_for_test(conn);
    catalog.use_storage_for_test(storage);
    catalog
}

fn file(path: &FsPath) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"stack").unwrap();
}

#[test]
fn a_fused_card_is_listed_as_its_telescopes_stacks() {
    let storage = tempfile::tempdir().unwrap();
    let catalog = catalog(storage.path());
    let telescope = |label: &str, images: &[i32], seconds: f64| FusedTelescope {
        label: label.into(),
        image_ids: images.iter().copied().map(ImageId).collect(),
        total_exposure_seconds: seconds,
        ..FusedTelescope::default()
    };
    let mut fused = ready_group(1, "Ha", 1);
    fused.frames = vec![
        frame(1, "reference"),
        frame(2, "accepted"),
        frame(3, "rejected"),
    ];
    fused.fusion = Some(StackFusion {
        telescopes: vec![
            telescope("Wide", &[1, 3], 300.0),
            telescope("Long", &[2], 600.0),
        ],
        ..StackFusion::default()
    });
    let mut whole = ready_group(1, "OIII", 2);
    whole.frames = vec![frame(2, "reference")];
    let mut comet = ready_group(1, "L", 2);
    comet.comet = Some(
        serde_json::from_value(serde_json::json!({
            "name": "Comet", "designation": "C/2026 A1"
        }))
        .unwrap_or_else(|error| panic!("{error}")),
    );
    let away = ready_group(1, "SII", 2);
    keep_finished(
        &catalog,
        ProjectId(1),
        vec![
            entry("fused", fused),
            entry("whole", whole),
            entry("comet", comet),
            entry("away", away),
        ],
    );
    let root = &catalog.stack_root;
    file(&fused_channel::telescope_fits_path(root, "fused", 0, 0));
    file(&fused_channel::telescope_fits_path(root, "fused", 0, 1));
    file(&fits_path(root, "whole", 0));
    file(&fits_path(root, "comet", 0));

    let stacks = finished_stacks(&catalog, ProjectId(1)).unwrap();
    let seen: Vec<_> = stacks
        .iter()
        .map(|stack| {
            (
                stack.filter.as_str(),
                stack.telescope,
                stack.frames.iter().map(|id| id.get()).collect::<Vec<_>>(),
                stack.exposure_seconds,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("Ha", Some(0), vec![1], 300.0),
            ("Ha", Some(1), vec![2], 600.0),
            ("OIII", None, vec![2], 120.0),
        ]
    );
    assert_eq!(stacks[0].revision, "fused-revision");
    // A project with no stacks yet has none, rather than an error.
    assert!(finished_stacks(&catalog, ProjectId(2)).unwrap().is_empty());
}

#[test]
fn a_stack_whose_files_are_away_points_at_its_target() {
    let storage = tempfile::tempdir().unwrap();
    let catalog = catalog(storage.path());
    let lights = lights_of(
        &catalog,
        &FinishedStack {
            target: StackTarget::from(TargetId(1)),
            target_name: "Target".into(),
            filter: "Ha".into(),
            job: "job".into(),
            group: 0,
            telescope: None,
            telescope_label: None,
            revision: "1".into(),
            path: storage.path().join("group-0.fits"),
            channels: 1,
            frames: vec![ImageId(1), ImageId(2), ImageId(3)],
            exposure_seconds: 900.0,
            masters: Vec::new(),
        },
    )
    .unwrap();
    // Ten hours of right ascension.
    assert_eq!(lights.hint.center, Some((150.0, 20.0)));
    assert_eq!(lights.telescope, None);
    assert_eq!(lights.nights.len(), 2);
    assert_eq!(
        lights.frames,
        [
            (ImageId(1), Some("frame-1".into())),
            (ImageId(2), Some("frame-2".into())),
            (ImageId(3), None),
        ]
    );
}
