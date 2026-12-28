use super::*;
use crate::model::PlacedBy;
use psf_guard_core::sky_preview::SkyTanWcs;

fn picture(project: &str) -> FinishedPicture {
    FinishedPicture {
        id: FinishedPictureId::new(),
        of: ProjectKey {
            catalog: DatabaseId::from("rig"),
            project: project.into(),
        },
        revision: 1,
        name: "Final".into(),
        file: None,
        studio: None,
        added_at: 100,
        added_by: "this computer".into(),
        drawn: None,
        place: None,
        problem: None,
    }
}

fn file(store: &PictureStore, name: &str) -> NewFile {
    let incoming = store.incoming().unwrap();
    std::fs::write(incoming.path(), name).unwrap();
    NewFile {
        incoming,
        name: name.into(),
        extension: "png",
    }
}

fn names(store: &PictureStore, id: FinishedPictureId) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(store.folder(id))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn draw(store: &PictureStore, id: FinishedPictureId, revision: u32) -> Option<FinishedPicture> {
    let stored = store.write_drawn(id, revision, b"jpeg").unwrap();
    store
        .finish(id, revision, None, |picture| {
            picture.drawn = Some(Drawn {
                stored,
                width: 4,
                height: 3,
                full_width: 40,
                full_height: 30,
            });
        })
        .unwrap()
}

#[test]
fn a_replaced_file_takes_the_old_files_with_it() {
    let folder = tempfile::tempdir().unwrap();
    let store = PictureStore::at(folder.path().join("pictures"));
    assert_eq!(store.pictures().unwrap(), []);
    let first = store
        .add(picture("one"), Some(file(&store, "first.png")))
        .unwrap();
    let id = first.id;
    let original = first.file.unwrap();
    assert_eq!((original.name.as_str(), original.bytes), ("first.png", 9));
    draw(&store, id, 1).unwrap();
    assert_eq!(
        names(&store, id),
        ["drawn-1.jpg", "original-1.png", "record.json"]
    );

    store
        .change(id, Some(file(&store, "second.png")), |picture| {
            picture.drawn = None;
        })
        .unwrap();
    // Work on the first file ends after it was replaced.
    assert_eq!(draw(&store, id, 1), None);
    draw(&store, id, 2).unwrap();
    assert_eq!(
        names(&store, id),
        ["drawn-2.jpg", "original-2.png", "record.json"]
    );
    assert_eq!(
        std::fs::read(store.file(id, "original-2.png")).unwrap(),
        b"second.png"
    );
}

#[test]
fn a_new_name_does_not_undo_work_that_goes_on() {
    let folder = tempfile::tempdir().unwrap();
    let store = PictureStore::at(folder.path().into());
    let id = store.add(picture("one"), None).unwrap().id;
    store.rename(id, "Better".into()).unwrap();
    assert_eq!(draw(&store, id, 1).unwrap().name, "Better");
}

#[test]
fn pictures_follow_a_renamed_database_and_a_merged_project() {
    let folder = tempfile::tempdir().unwrap();
    let store = PictureStore::at(folder.path().into());
    let one = store.add(picture("one"), None).unwrap().id;
    let two = store.add(picture("two"), None).unwrap().id;
    let new = DatabaseId::from("new");
    store
        .catalog_renamed(&DatabaseId::from("rig"), &new)
        .unwrap();
    let key = |project: &str| ProjectKey {
        catalog: new.clone(),
        project: project.into(),
    };
    store.project_merged(&key("ONE"), &key("two")).unwrap();
    assert_eq!(store.picture(one).unwrap().of, key("two"));
    assert_eq!(store.picture(two).unwrap().of, key("two"));
}

#[test]
fn a_removed_picture_is_gone_with_its_files() {
    let folder = tempfile::tempdir().unwrap();
    let store = PictureStore::at(folder.path().into());
    let id = store
        .add(picture("one"), Some(file(&store, "first.png")))
        .unwrap()
        .id;
    store.remove(id).unwrap();
    assert!(!store.folder(id).exists());
    assert!(matches!(store.picture(id), Err(StoreError::NotFound)));
    assert!(matches!(store.remove(id), Err(StoreError::NotFound)));
}

#[test]
fn a_place_counts_only_on_an_image_of_its_size() {
    let mut picture = picture("one");
    assert!(picture.is_unfinished());
    picture.drawn = Some(Drawn {
        stored: "drawn-1.jpg".into(),
        width: 4,
        height: 3,
        full_width: 40,
        full_height: 30,
    });
    picture.place = Some(crate::model::Place {
        wcs: SkyTanWcs {
            crpix1: 1.0,
            crpix2: 1.0,
            crval1: 0.0,
            crval2: 0.0,
            cd11: -0.1,
            cd12: 0.0,
            cd21: 0.0,
            cd22: -0.1,
        },
        width: 4,
        height: 3,
        by: PlacedBy::Hand,
    });
    assert!(picture.place_of_drawn().is_some() && !picture.is_unfinished());
    picture.drawn.as_mut().unwrap().width = 5;
    assert!(picture.place_of_drawn().is_none() && picture.is_unfinished());
}

#[test]
fn a_backup_has_the_records_and_the_images_the_sky_draws() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(
        backed_up(&folder.path().join("none")),
        Vec::<PathBuf>::new()
    );
    let store = PictureStore::at(folder.path().into());
    let id = store
        .add(picture("one"), Some(file(&store, "first.png")))
        .unwrap()
        .id;
    draw(&store, id, 1).unwrap();
    let own = PathBuf::from(id.to_string());
    assert_eq!(
        backed_up(folder.path()),
        [own.join("drawn-1.jpg"), own.join("record.json")]
    );
}
