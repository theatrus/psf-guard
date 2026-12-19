use psf_guard_frames::renamed_lights::*;
use psf_guard_import::commands::import::{import_frames, ImportOptions};
use psf_guard_import::frame_tests::renamed_lights::{
    frame, relinked_with_source, NEW_NAME, OLD_NAME,
};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};

fn pull(source: &Connection, catalog: &Connection) -> crate::commands::sync::PullSummary {
    crate::commands::sync::sync_pull(
        source,
        catalog,
        &crate::commands::sync::PullOptions {
            dry_run: false,
            with_image_data: false,
            project_filter: None,
            deletions: Default::default(),
        },
    )
    .unwrap()
}

#[test]
fn a_sync_that_sends_the_old_name_leaves_the_new_one() {
    let (mut catalog, source, new_path) = relinked_with_source();
    let [(_, guid, _, _)] = catalog.lights().try_into().unwrap();
    let old_path = catalog.images.join(OLD_NAME).to_string_lossy().into_owned();
    assert_eq!(
        renamed(&catalog.conn).unwrap(),
        HashMap::from([(
            guid.clone(),
            Renamed {
                source_name: old_path.clone(),
                file_name: new_path.clone(),
            }
        )])
    );

    // A rig's sync: nothing else changed, so nothing is written.
    let summary = pull(&source, &catalog.conn);
    assert_eq!(
        (
            summary.acquiredimage.unchanged,
            summary.acquiredimage.updated
        ),
        (1, 0)
    );
    assert_eq!(catalog.lights()[0].2, new_path);

    // A Target Scheduler sync.
    let tx = catalog.conn.transaction().unwrap();
    crate::commands::sync::sync_arrivals(&source, &tx, &HashSet::new(), &Default::default())
        .unwrap();
    tx.commit().unwrap();
    assert_eq!(catalog.lights()[0].2, new_path);
}

#[test]
fn a_name_the_source_gives_the_file_itself_stands() {
    let (catalog, source, _) = relinked_with_source();
    let theirs = r"C:\Users\nina\Images\Jellyfish_SII_0051_final.fits";
    source
        .execute(
            "UPDATE acquiredimage SET metadata = json_set(metadata, '$.FileName', ?1)",
            [theirs],
        )
        .unwrap();

    pull(&source, &catalog.conn);

    assert_eq!(catalog.lights()[0].2, theirs);
    assert!(renamed(&catalog.conn).unwrap().is_empty());
}

#[test]
fn a_light_renamed_twice_keeps_the_name_its_source_knows() {
    let (mut catalog, source, _) = relinked_with_source();
    const NEWEST: &str =
        "Jellyfish Nebula SHO_LIGHT_SII_300.00s_2026-10-27_23-06-46_Session_2026-10-27C_0051.fits";
    std::fs::rename(catalog.images.join(NEW_NAME), catalog.images.join(NEWEST)).unwrap();
    let finder = catalog.finder(Some(&[NEWEST]));
    let outcome = import_frames(
        &mut catalog.conn,
        vec![frame(&catalog.images.join(NEWEST))],
        &ImportOptions {
            find_files: Some(finder),
            ..ImportOptions::default()
        },
    )
    .unwrap();
    assert_eq!(outcome.renamed, 1);

    pull(&source, &catalog.conn);

    let newest = catalog.images.join(NEWEST).to_string_lossy().into_owned();
    assert_eq!(catalog.lights()[0].2, newest);
    let [(_, record)] = renamed(&catalog.conn)
        .unwrap()
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert!(record.source_name.ends_with(OLD_NAME), "{record:?}");
}
