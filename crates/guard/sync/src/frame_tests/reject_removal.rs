use psf_guard_frames::commands::reject_removal::tests::{catalog, options};
use psf_guard_frames::commands::reject_removal::*;
use rusqlite::Connection;
use std::collections::BTreeSet;

#[test]
fn a_pull_from_a_copy_that_still_has_them_leaves_removed_frames_out() {
    let c = catalog();
    // The rig's copy keeps every frame.
    let rig = c.root.join("rig.sqlite");
    std::fs::copy(c.root.join("catalog.sqlite"), &rig).unwrap();
    let none = BTreeSet::new();
    let plan = plan(&c.conn, &c.images(), &options(&none, 7)).unwrap();
    apply(&c.conn, &c.images(), &options(&none, 7), &plan.digest, 14).unwrap();
    let source = Connection::open(&rig).unwrap();
    let summary = crate::commands::sync::sync_pull(
        &source,
        &c.conn,
        &crate::commands::sync::PullOptions {
            dry_run: false,
            with_image_data: true,
            project_filter: None,
            deletions: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(c.count("SELECT COUNT(*) FROM acquiredimage"), 1);
    assert_eq!(c.count("SELECT COUNT(*) FROM imagedata"), 0);
    assert!(
        summary
            .changes
            .iter()
            .any(|change| change.contains("g1 (removed here)")),
        "{:?}",
        summary.changes
    );
}
