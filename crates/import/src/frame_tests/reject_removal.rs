use psf_guard_frames::commands::reject_removal::tests::{catalog, options};
use psf_guard_frames::commands::reject_removal::*;
use psf_stacking::directory_tree::DirectoryTree;
use std::collections::BTreeSet;

#[test]
fn imports_and_scans_skip_removed_frames_and_the_trash() {
    let c = catalog();
    let none = BTreeSet::new();
    let plan = plan(&c.conn, &c.images(), &options(&none, 7)).unwrap();
    let report = apply(&c.conn, &c.images(), &options(&none, 7), &plan.digest, 14).unwrap();
    let images = c.root.join("images");
    let found = crate::commands::import::collect_fits_files(std::slice::from_ref(&images)).unwrap();
    assert!(
        found
            .iter()
            .all(|path| !path.starts_with(images.join(TRASH_DIR))),
        "{found:?}"
    );
    // The same file arriving again is known, not a new frame.
    let again = images.join("M31/2026-10-01/LIGHT/M31_L_001.fits");
    std::fs::write(&again, vec![7u8; 1000]).unwrap();
    let known =
        psf_guard_frames::known_files::known_files(&c.conn, std::slice::from_ref(&again)).unwrap();
    assert!(known.contains(&again));
    let tree = DirectoryTree::build_multiple(&[images.as_path()]).unwrap();
    assert!(tree.find_file("M31_L_002.fits").is_none());
    assert!(!report.batch_id.is_empty());
}
