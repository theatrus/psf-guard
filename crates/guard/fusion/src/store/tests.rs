use super::*;
use crate::model::{FusedTargetDraft, SourceFrame};
use psf_stacking::ids::ImageId;

fn store() -> (tempfile::TempDir, FusionStore) {
    let folder = tempfile::tempdir().unwrap();
    let store = FusionStore::open(&folder.path().join("fusion.sqlite")).unwrap();
    (folder, store)
}

fn member(catalog: &str) -> Member {
    Member {
        catalog: catalog.into(),
        catalog_name: format!("{catalog} rig"),
        project: format!("{catalog}-project"),
        project_name: "Field".into(),
    }
}

fn target(name: &str, catalogs: &[&str]) -> FusedTargetDraft {
    FusedTargetDraft {
        id: None,
        name: name.into(),
        panel: None,
        members: catalogs
            .iter()
            .map(|catalog| TargetMember {
                catalog: (*catalog).into(),
                target: format!("{catalog}-{name}"),
            })
            .collect(),
    }
}

fn draft() -> FusedProjectDraft {
    FusedProjectDraft {
        name: " Field ".into(),
        cover: Cover::OneFrame,
        mosaic: false,
        members: vec![member("long"), member("short")],
        targets: vec![target("One", &["long", "short"]), target("Two", &["short"])],
    }
}

/// The project as a draft that keeps its targets.
fn edited(project: &FusedProject) -> FusedProjectDraft {
    FusedProjectDraft {
        name: project.name.clone(),
        cover: project.cover,
        mosaic: project.mosaic,
        members: project.members.clone(),
        targets: project
            .targets
            .iter()
            .map(|target| FusedTargetDraft {
                id: Some(target.id),
                name: target.name.clone(),
                panel: target.panel,
                members: target.members.clone(),
            })
            .collect(),
    }
}

fn source(catalog: &str) -> StackSource {
    StackSource {
        telescope: Some(catalog.into()),
        camera: None,
        focal_length_mm: Some(600.0),
        scale_arcsec: 1.25,
        catalog: catalog.into(),
        catalog_name: format!("{catalog} rig"),
        project: format!("{catalog}-project"),
        project_name: "Field".into(),
        target: Some(format!("{catalog}-One")),
        target_name: "One".into(),
        panel: None,
        job: "job".into(),
        group: 0,
        telescope_index: None,
        revision: "1".into(),
        filter: "Ha".into(),
        frames: vec![SourceFrame {
            image: ImageId(7),
            guid: Some("frame".into()),
        }],
        exposure_seconds: 300.0,
        nights: vec!["2026-12-01".into()],
        masters: Vec::new(),
        share: 0.5,
        star_width_arcsec: Some(2.5),
        missing: 0.1,
    }
}

fn fused(project: &FusedProject, target: Option<FusedTargetId>) -> FusedStack {
    FusedStack {
        id: FusedStackId::new(),
        project: project.id,
        target,
        filter: "Ha".into(),
        inputs: "inputs".into(),
        canvas: "canvas".into(),
        created_unix_seconds: 1,
        summary: "Half each".into(),
        notes: vec!["Look at the edge".into()],
        sources: vec![source("long"), source("short")],
    }
}

fn invalid(result: Result<FusedProject>) -> String {
    match result {
        Err(FusionError::Invalid(why)) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_project_reads_back_as_saved_and_a_stale_page_cannot_save() {
    let (folder, store) = store();
    let made = store.create(&draft()).unwrap();
    assert_eq!((made.name.as_str(), made.revision), ("Field", 1));
    assert_eq!(made.targets[1].members.len(), 1);

    let mut change = edited(&made);
    change.name = "Renamed".into();
    let changed = store.update(made.id, made.revision, &change).unwrap();
    assert_eq!(changed.revision, 2);
    assert_eq!(changed.targets[0].id, made.targets[0].id);
    assert!(matches!(
        store.update(made.id, made.revision, &change),
        Err(FusionError::Changed)
    ));

    // It is all there after a restart.
    drop(store);
    let store = FusionStore::open(&folder.path().join("fusion.sqlite")).unwrap();
    assert_eq!(store.projects().unwrap(), std::slice::from_ref(&changed));
    assert_eq!(
        store.projects_with(&"long".into(), "long-project").unwrap(),
        [changed]
    );
    assert!(store
        .projects_with(&"long".into(), "other")
        .unwrap()
        .is_empty());
}

#[test]
fn a_project_needs_two_projects_and_each_target_once() {
    let (_folder, store) = store();
    let with = |change: fn(&mut FusedProjectDraft)| {
        let mut draft = draft();
        change(&mut draft);
        invalid(store.create(&draft))
    };
    assert!(with(|draft| draft.name = " ".into()).contains("name"));
    assert!(with(|draft| draft.members.truncate(1)).contains("at least two"));
    assert!(with(|draft| draft.members.push(member("long"))).contains("twice"));
    assert!(with(|draft| draft.targets.clear()).contains("targets"));
    assert!(with(|draft| draft.targets.push(target("One", &["long"]))).contains("matched twice"));
    assert!(with(|draft| draft.targets.push(target("Three", &["other"]))).contains("not in"));
    assert!(store.projects().unwrap().is_empty());
}

#[test]
fn a_new_stack_replaces_its_channel_s_last_one() {
    let (_folder, store) = store();
    let project = store.create(&draft()).unwrap();
    let first = fused(&project, Some(project.targets[0].id));
    assert_eq!(store.keep_stack(&first).unwrap(), None);
    assert_eq!(store.stack(first.id).unwrap(), first);
    let other = fused(&project, Some(project.targets[1].id));
    assert_eq!(store.keep_stack(&other).unwrap(), None);

    let second = fused(&project, Some(project.targets[0].id));
    assert_eq!(store.keep_stack(&second).unwrap(), Some(first.id));
    assert_eq!(store.stacks(project.id).unwrap(), [second, other.clone()]);

    // A target that leaves takes its stacks with it.
    let mut change = edited(&project);
    change.targets.remove(0);
    store.update(project.id, 1, &change).unwrap();
    assert_eq!(store.stacks(project.id).unwrap(), [other]);

    store.delete(project.id).unwrap();
    assert!(matches!(
        store.keep_stack(&first),
        Err(FusionError::NotFound)
    ));
    assert!(matches!(
        store.delete(project.id),
        Err(FusionError::NotFound)
    ));
}

#[test]
fn a_mosaic_has_one_stack_for_each_filter() {
    let (_folder, store) = store();
    let mut mosaic = draft();
    mosaic.mosaic = true;
    let project = store.create(&mosaic).unwrap();
    let first = fused(&project, None);
    store.keep_stack(&first).unwrap();
    let second = fused(&project, None);
    assert_eq!(store.keep_stack(&second).unwrap(), Some(first.id));

    // Its targets apart, the mosaic's stack is of nothing it shows.
    let mut change = edited(&project);
    change.mosaic = false;
    store.update(project.id, 1, &change).unwrap();
    assert!(store.stacks(project.id).unwrap().is_empty());
}

#[test]
fn a_renamed_catalog_keeps_its_links_and_its_history() {
    let (_folder, store) = store();
    let project = store.create(&draft()).unwrap();
    let stack = fused(&project, Some(project.targets[0].id));
    store.keep_stack(&stack).unwrap();
    store
        .catalog_renamed(&"long".into(), &"far".into(), "Far rig")
        .unwrap();

    let renamed = store.project(project.id).unwrap();
    assert_eq!(renamed.members[0].catalog, "far");
    assert_eq!(renamed.members[0].catalog_name, "Far rig");
    assert_eq!(renamed.targets[0].members[0].catalog, "far");
    let source = &store.stack(stack.id).unwrap().sources[0];
    assert_eq!(source.catalog, "far");
    assert_eq!(source.catalog_name, "long rig");
}

#[test]
fn another_program_s_file_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("fusion.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE theirs(id)").unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        FusionStore::open(&path),
        Err(FusionError::NotAFusionDatabase(_))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_number_is_never_used_again() {
    let (_folder, store) = store();
    let first = store.create(&draft()).unwrap();
    store.delete(first.id).unwrap();
    let second = store.create(&draft()).unwrap();
    assert!(second.number.0 > first.number.0);
    assert!(second.targets[0].number.0 > first.targets[1].number.0);
    // An edit keeps them.
    let edited = store
        .update(second.id, second.revision, &edited(&second))
        .unwrap();
    assert_eq!(edited.number, second.number);
    assert_eq!(edited.targets, second.targets);
}

#[test]
fn a_database_from_before_the_numbers_gets_them() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("fusion.sqlite");
    let made = {
        let store = FusionStore::open(&path).unwrap();
        let made = store.create(&draft()).unwrap();
        store
            .write(|tx| {
                tx.execute_batch("DROP TABLE fused_number; DROP TABLE fused_dismissed")?;
                Ok(tx.pragma_update(None, "user_version", 1)?)
            })
            .unwrap();
        made
    };
    let store = FusionStore::open(&path).unwrap();
    let read = store.project(made.id).unwrap();
    assert_eq!(read.targets.len(), 2);
    assert_ne!(read.targets[0].number, read.targets[1].number);
    assert_eq!(store.create(&draft()).unwrap().targets.len(), 2);
    assert!(store.dismissed(made.id).unwrap().is_empty());
}

#[test]
fn what_was_left_out_on_purpose_is_kept_with_the_project() {
    let (_folder, store) = store();
    let project = store.create(&draft()).unwrap();
    let source = |catalog: &str, guid: &str| LeftOutSource {
        catalog: catalog.into(),
        guid: guid.into(),
    };
    store
        .dismiss(
            project.id,
            &[source("long", "East"), source("long", "EAST")],
        )
        .unwrap();
    assert_eq!(
        store.dismissed(project.id).unwrap(),
        [source("long", "East")]
    );
    // An edit that was open when it was dismissed can still be saved.
    store
        .update(project.id, project.revision, &edited(&project))
        .unwrap();
    store
        .catalog_renamed(&"long".into(), &"far".into(), "Far rig")
        .unwrap();
    assert_eq!(
        store.dismissed(project.id).unwrap(),
        [source("far", "East")]
    );

    store.delete(project.id).unwrap();
    assert!(store.dismissed(project.id).unwrap().is_empty());
    assert!(matches!(
        store.dismiss(project.id, &[source("far", "East")]),
        Err(FusionError::NotFound)
    ));
}
