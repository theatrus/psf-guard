use super::*;
use crate::host::projects_to_change;
use crate::job::tests::{draft, fuse, server, stacked};
use crate::model::FusedProjectDraft;
use psf_guard_stack_preview::test_host::TestHost;
use std::sync::Arc;

fn plan() -> Vec<ProjectChoice> {
    ["long", "short"]
        .map(|catalog| ProjectChoice {
            catalog: DatabaseId::from(catalog),
            project_id: ProjectId(1),
        })
        .to_vec()
}

fn sql(state: &TestHost, catalog: &str, statement: &str) {
    state
        .get_database(&DatabaseId::from(catalog))
        .unwrap()
        .catalog
        .write_blocking(|conn| conn.execute_batch(statement).map_err(AppError::db))
        .unwrap();
}

/// Gives a rig another target, with a frame.
fn another_target(state: &TestHost, rig: &str, name: &str, dec: f64) {
    sql(
        state,
        rig,
        &format!(
            "INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
                 VALUES(2,'{name}',1,1,5.5333,{dec},0,0,100,'{rig}-{name}');
             INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,
                                       filtername,guid)
                 VALUES(2,1,2,1,'{{}}',1767232800,'Ha','{rig}-{name}-frame');"
        ),
    );
}

fn seen(state: &TestHost) -> ProjectsTogether {
    together(state, &plan()).unwrap()
}

fn rigs(seen: &ProjectsTogether) -> Vec<&str> {
    seen.left_out
        .iter()
        .map(|project| project.catalog_name.as_str())
        .collect()
}

fn create(state: &TestHost, change: impl FnOnce(&mut FusedProjectDraft)) -> FusedProject {
    let mut made = draft();
    change(&mut made);
    projects_to_change(state).unwrap().create(&made).unwrap()
}

/// A target that nobody dismissed.
fn left_out_target(name: &str, sources: &[(&str, &str)]) -> LeftOutTarget {
    LeftOutTarget {
        name: name.into(),
        rigs: sources
            .iter()
            .map(|(rig, _)| format!("{rig} rig"))
            .collect(),
        sources: sources
            .iter()
            .map(|(rig, guid)| LeftOutSource {
                catalog: DatabaseId::from(*rig),
                guid: (*guid).into(),
            })
            .collect(),
        dismissed: false,
    }
}

/// The long rig's project fused with one that is not of the plan.
fn with_another_rig(draft: &mut FusedProjectDraft) {
    draft.mosaic = true;
    draft.members[1].catalog = DatabaseId::from("another");
    draft.targets[0].members.truncate(1);
}

#[test]
fn projects_that_are_not_fused_yet_are_offered_together() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let before = seen(&state);
    assert!(before.fused.is_empty() && before.left_out_targets.is_empty());
    assert_eq!(rigs(&before), ["long rig", "short rig"]);

    // One project alone has nothing to be fused with.
    sql(&state, "short", "DELETE FROM acquiredimage");
    assert_eq!(seen(&state), ProjectsTogether::default());
}

#[test]
fn a_copy_of_the_same_frames_is_not_offered() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    sql(
        &state,
        "short",
        "UPDATE acquiredimage SET guid = 'LONG-frame'",
    );
    assert_eq!(seen(&state), ProjectsTogether::default());
}

#[test]
fn a_rig_that_the_fused_project_does_not_have_is_left_out() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let project = create(&state, with_another_rig);
    let one = seen(&state);
    assert_eq!(one.fused[0].project.id, project.id);
    assert_eq!(rigs(&one), ["short rig"]);
    // Its targets come with the rig.
    assert!(one.left_out_targets.is_empty());

    // A database that is away is passed over.
    state
        .databases
        .write()
        .unwrap()
        .remove(&DatabaseId::from("short"));
    assert!(rigs(&seen(&state)).is_empty());
}

#[test]
fn the_fused_project_with_the_most_of_the_projects_is_first() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let one = create(&state, with_another_rig);
    let both = create(&state, |_| ());
    let found = seen(&state);
    let order: Vec<_> = found.fused.iter().map(|fused| fused.project.id).collect();
    assert_eq!(order, [both.id, one.id]);
    assert!(found.left_out.is_empty() && found.left_out_targets.is_empty());
}

#[test]
fn a_new_target_is_left_out_once_two_rigs_have_it() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    create(&state, |_| ());
    another_target(&state, "long", "East", 25.0);
    // One rig's target has nothing to be fused with.
    assert!(seen(&state).left_out_targets.is_empty());
    another_target(&state, "short", "Panel 2", 25.1);
    let both = left_out_target("East", &[("long", "long-East"), ("short", "short-Panel 2")]);
    assert_eq!(seen(&state).left_out_targets, [both]);

    // Another fused project of the same rigs may have it.
    create(&state, |draft| {
        for member in &mut draft.targets[0].members {
            member.target = match member.catalog.as_str() {
                "long" => "long-East".into(),
                _ => "SHORT-Panel 2".into(),
            };
        }
    });
    assert!(seen(&state).left_out_targets.is_empty());
}

#[test]
fn a_new_panel_of_a_mosaic_is_left_out_with_one_rig() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    create(&state, |draft| draft.mosaic = true);
    another_target(&state, "short", "Panel 2", 25.0);
    let panel = left_out_target("Panel 2", &[("short", "short-Panel 2")]);
    assert_eq!(seen(&state).left_out_targets, [panel]);
}

#[test]
fn a_target_takes_the_place_its_rig_has_none_in() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    create(&state, |draft| {
        draft.mosaic = true;
        draft.targets[0].members.truncate(1);
        draft.targets[0].name = "North".into();
    });
    let place = left_out_target("North", &[("short", "short-target")]);
    assert_eq!(seen(&state).left_out_targets, [place]);
}

#[test]
fn what_a_person_dismissed_stays_marked_until_another_rig_has_it() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let project = create(&state, |draft| draft.mosaic = true);
    another_target(&state, "short", "Panel 2", 25.0);
    let dismiss = |sources: &[LeftOutSource]| {
        let store = existing(&*state).unwrap().unwrap();
        store.dismiss(project.id, sources).unwrap();
    };
    dismiss(&seen(&state).left_out_targets[0].sources);
    assert!(seen(&state).left_out_targets[0].dismissed);

    another_target(&state, "long", "East", 25.1);
    let both = &seen(&state).left_out_targets[0];
    assert_eq!(both.rigs.len(), 2);
    assert!(!both.dismissed);
}

#[test]
fn a_rig_can_be_dismissed() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let project = create(&state, with_another_rig);
    let rig = seen(&state).left_out.remove(0);
    assert!(!rig.dismissed);
    existing(&*state)
        .unwrap()
        .unwrap()
        .dismiss(
            project.id,
            &[LeftOutSource {
                catalog: rig.catalog,
                guid: rig.guid.to_lowercase(),
            }],
        )
        .unwrap();
    assert!(seen(&state).left_out[0].dismissed);
}

#[test]
fn the_sky_draws_the_stacks_fused_from_a_rig() {
    let folder = tempfile::tempdir().unwrap();
    let state: Arc<TestHost> = server(folder.path());
    let project = create(&state, |_| ());
    stacked(&state, "long", "a", &["Ha"]);
    stacked(&state, "short", "b", &["Ha"]);
    fuse(&state, project.id, true);

    let on_sky = |catalog: &str, guid: &str| {
        crate::sky::on_sky(&*state, &[(DatabaseId::from(catalog), guid.into())]).unwrap()
    };
    let drawn = on_sky("short", "SHORT-project");
    assert_eq!(drawn.len(), 1);
    assert_eq!(drawn[0].project, project.id);
    assert_eq!(drawn[0].name, "Field: Target");
    assert!(drawn[0].stacks[0].wcs.is_some());
    assert!(on_sky("short", "another-project").is_empty());
}
