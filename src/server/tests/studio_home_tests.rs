//! Tests of the Studio folder routes against the server's own state.

use std::path::Path as FsPath;

use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use psf_guard_core::catalog::StudioHome;
use psf_guard_studio_pictures::folder_routes::{refuse_write_during_move, response, usable_folder};
use psf_guard_studio_pictures::home_moves::MoveStage;
use psf_guard_studio_pictures::studio_documents::Usage;
use psf_stacking::ids::DatabaseId;

#[test]
fn a_chosen_folder_that_is_not_there_is_reported_and_not_created() {
    let folder = tempfile::tempdir().unwrap();
    let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    state
        .registry
        .set_path(Some(folder.path().join("config.json")));
    let home = StudioHome::default();

    // The default folder need not exist: it is made on the first save.
    let default = response(&state, &DatabaseId::from("test"), &home).unwrap();
    assert!(default.is_default);
    assert_eq!(default.folder_error, None);
    assert!(usable_folder(&state, &DatabaseId::from("test"), &home).is_ok());

    // A chosen folder on a drive that is not connected.
    let chosen = folder.path().join("drive").join("studio");
    home.set(Some(chosen.clone()));
    let missing = response(&state, &DatabaseId::from("test"), &home).unwrap();
    assert_eq!(missing.folder, chosen.display().to_string());
    assert_eq!(missing.usage, Usage::default());
    let message = missing
        .folder_error
        .expect("the missing folder is reported");
    assert!(message.contains(&chosen.display().to_string()), "{message}");
    assert!(message.contains("connect the drive"), "{message}");
    let Err(AppError::Busy(refusal)) = usable_folder(&state, &DatabaseId::from("test"), &home)
    else {
        panic!("a missing chosen folder is answered 503");
    };
    assert_eq!(refusal, message);
    assert!(!folder.path().join("drive").exists(), "nothing is created");

    // Once the drive is back, the folder is read.
    std::fs::create_dir_all(&chosen).unwrap();
    assert_eq!(
        response(&state, &DatabaseId::from("test"), &home)
            .unwrap()
            .folder_error,
        None
    );
    assert_eq!(
        usable_folder(&state, &DatabaseId::from("test"), &home).unwrap(),
        chosen
    );
}

#[test]
fn a_running_move_refuses_saves_and_a_second_move() {
    let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    let (from, to) = (FsPath::new("/old"), FsPath::new("/new"));
    assert!(refuse_write_during_move(&state, &DatabaseId::from("test")).is_ok());
    assert!(state
        .studio
        .home_moves
        .begin(&DatabaseId::from("test"), from, to, MoveStage::Copying));
    assert!(!state.studio.home_moves.begin(
        &DatabaseId::from("test"),
        from,
        to,
        MoveStage::Copying
    ));
    let Err(AppError::Busy(message)) = refuse_write_during_move(&state, &DatabaseId::from("test"))
    else {
        panic!("a save during a move is refused as busy");
    };
    assert!(message.contains("/new"), "{message}");
    // Another database is not held up.
    assert!(refuse_write_during_move(&state, &DatabaseId::from("other")).is_ok());
    assert!(!state
        .studio
        .home_moves
        .stop_requested(&DatabaseId::from("test")));
    state
        .studio
        .home_moves
        .update(&DatabaseId::from("test"), |running| {
            running.stop_requested = true
        });
    assert!(state
        .studio
        .home_moves
        .stop_requested(&DatabaseId::from("test")));
    assert_eq!(state.studio.home_moves.running().len(), 1);
    state
        .studio
        .home_moves
        .end(&DatabaseId::from("test"), Ok("Moved.".to_string()));
    assert!(refuse_write_during_move(&state, &DatabaseId::from("test")).is_ok());
    assert_eq!(
        state.studio.home_moves.last(&DatabaseId::from("test")),
        (Some("Moved.".to_string()), None)
    );
}
