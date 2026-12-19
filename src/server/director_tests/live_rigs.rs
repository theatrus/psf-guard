//! Tests of `psf_guard_director::live_rigs` that need the server.
use super::*;

#[test]
fn a_file_that_cannot_be_read_is_not_taken_as_read() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.sqlite");
    let mut catalog = crate::server::database_context::DatabaseContext::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    );
    catalog.database_path = missing.to_string_lossy().into_owned();
    let catalog = Arc::new(catalog);
    let (found, all_read) = identified_catalogs_read(&[catalog], Uuid::new_v4());
    assert!(!all_read);
    // It still counts, under its derived identity, for this poll.
    assert_eq!(found.iter().count(), 1);
}
