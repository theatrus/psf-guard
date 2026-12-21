//! Tests of `psf_guard_director::live_rigs` that need the server.
use super::*;

#[test]
fn a_catalog_whose_identity_cannot_be_read_is_not_taken_as_read() {
    // An identity table PSF Guard cannot read, as another program might
    // leave behind.
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE psf_guard_catalog_identity (unrelated TEXT)")
        .unwrap();
    let catalog =
        Arc::new(crate::server::databases::database_context::DatabaseContext::new_for_test(conn));
    let (found, all_read) = identified_catalogs_read(&[catalog], Uuid::new_v4());
    assert!(!all_read);
    // It still counts, under its derived identity, for this poll.
    assert_eq!(found.iter().count(), 1);
}
