use super::*;
use crate::job::tests::{draft, fuse as fuse_now, server, stacked};
use crate::view::FusedChannelState;
use psf_guard_stack_preview::test_host::TestHost;

fn choice(catalog: &str) -> ProjectChoice {
    ProjectChoice {
        catalog: DatabaseId::from(catalog),
        project_id: ProjectId(1),
    }
}

fn answer<T>(answer: Answer<T>) -> T {
    answer.unwrap().0.data.unwrap()
}

fn sql(state: &TestHost, catalog: &str, statement: &str) {
    state
        .get_database(&DatabaseId::from(catalog))
        .unwrap()
        .catalog
        .write_blocking(|conn| conn.execute_batch(statement).map_err(AppError::db))
        .unwrap();
}

async fn suggested(state: &Arc<TestHost>) -> Vec<Candidate> {
    answer(list_candidates(State(Arc::clone(state)), Query(choice("long"))).await)
}

async fn matched(state: &Arc<TestHost>) -> FusedProjectDraft {
    let request = MatchProjectsRequest {
        projects: vec![choice("long"), choice("short")],
        mosaic: false,
    };
    answer(match_projects(State(Arc::clone(state)), Json(request)).await).draft
}

#[tokio::test]
async fn a_project_of_the_same_sky_is_suggested_and_its_targets_are_matched() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let found = suggested(&state).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].catalog_name, "short rig");
    assert!(!found[0].same_project && found[0].apart_degrees.unwrap() < 1e-6);
    assert_eq!(matched(&state).await, draft_of_rigs());

    // Two degrees away it is another field.
    sql(&state, "short", "UPDATE target SET dec = 24");
    assert!(suggested(&state).await.is_empty());
    assert!(matched(&state).await.targets.is_empty());

    // A copy of the project is suggested wherever its targets point.
    sql(&state, "short", "UPDATE project SET guid = 'LONG-project'");
    let copy = &suggested(&state).await[0];
    assert!(copy.same_project && copy.shared_frames == 0);

    // One that holds the same frames would count them twice.
    sql(
        &state,
        "short",
        "UPDATE acquiredimage SET guid = 'LONG-frame'",
    );
    assert_eq!(suggested(&state).await[0].shared_frames, 1);
    let request = MatchProjectsRequest {
        projects: vec![choice("long"), choice("short")],
        mosaic: false,
    };
    let refused = match_projects(State(Arc::clone(&state)), Json(request))
        .await
        .err()
        .unwrap();
    assert!(refused.message().contains("both have 1 of the same frames"));
}

/// What matching the two rigs gives, with the names the catalogs have.
fn draft_of_rigs() -> FusedProjectDraft {
    let mut draft = draft();
    for member in &mut draft.members {
        member.catalog_name = format!("{} rig", member.catalog);
    }
    draft
}

#[tokio::test]
async fn a_mosaic_s_panels_are_matched_by_the_nearest() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    for (rig, panels) in [
        ("long", [(2, "East", 23.0), (3, "Far", 26.0)]),
        ("short", [(2, "P1", 23.1), (3, "P2", 22.1)]),
    ] {
        for (id, name, dec) in panels {
            sql(
                &state,
                rig,
                &format!(
                    "INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
                         VALUES({id},'{name}',1,1,5.5333,{dec},0,0,100,'{rig}-{name}');
                     INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,
                                               acquireddate,filtername)
                         VALUES({id},1,{id},1,'{{}}',1767232800,'Ha');"
                ),
            );
        }
    }
    sql(&state, "long", "UPDATE project SET isMosaic = 1");
    // The short rig's first target has no frames.
    sql(
        &state,
        "short",
        "DELETE FROM acquiredimage WHERE targetId = 1",
    );
    let draft = matched(&state).await;
    assert!(draft.mosaic);
    assert_eq!(draft.cover, psf_stacking::fuse::Cover::AllSky);
    let targets: Vec<_> = draft
        .targets
        .iter()
        .map(|target| {
            let members: Vec<_> = target
                .members
                .iter()
                .map(|member| member.target.as_str())
                .collect();
            (target.name.as_str(), target.panel, members)
        })
        .collect();
    assert_eq!(
        targets,
        [
            ("East", Some(1), vec!["long-East", "short-P1"]),
            ("Far", Some(2), vec!["long-Far"]),
            ("Target", Some(3), vec!["long-target", "short-P2"]),
        ]
    );
}

#[tokio::test]
async fn a_plan_can_say_that_its_rigs_shoot_one_mosaic() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    // Each rig shoots one panel, so no project is marked as a mosaic.
    sql(&state, "short", "UPDATE target SET dec = 24");
    let request = MatchProjectsRequest {
        projects: vec![choice("long"), choice("short")],
        mosaic: true,
    };
    let draft = answer(match_projects(State(Arc::clone(&state)), Json(request)).await).draft;
    assert!(draft.mosaic);
    assert_eq!(draft.targets.len(), 2);
}

#[tokio::test]
async fn projects_are_asked_about_by_database_and_row() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let of = |projects: &str| {
        let query = TogetherQuery {
            projects: projects.into(),
        };
        show_together(State(Arc::clone(&state)), Query(query))
    };
    assert_eq!(answer(of("long:1,short:1").await).left_out.len(), 2);
    assert!(answer(of("").await).left_out.is_empty());
    for wrong in ["long", "long:one"] {
        assert!(matches!(of(wrong).await, Err(AppError::BadRequest(_))));
    }
}

#[tokio::test]
async fn a_fused_project_has_to_exist_to_leave_something_out() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let leave_out = |id| {
        let request = DismissLeftOutRequest {
            sources: vec![LeftOutSource {
                catalog: DatabaseId::from("short"),
                guid: "SHORT-other".into(),
            }],
        };
        dismiss(State(Arc::clone(&state)), Path(id), Json(request))
    };
    // No fusion database yet, then one without this project.
    let unknown = FusedProjectId::new();
    assert!(leave_out(unknown).await.is_err());
    let made = answer(create(State(Arc::clone(&state)), Json(draft())).await);
    assert!(leave_out(unknown).await.is_err());

    answer(leave_out(made.id).await);
    let kept = existing(&*state).unwrap().unwrap();
    assert_eq!(kept.dismissed(made.id).unwrap().len(), 1);
}

#[tokio::test]
async fn a_project_without_a_guid_says_what_to_do() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    sql(&state, "short", "UPDATE project SET guid = NULL");
    let request = MatchProjectsRequest {
        projects: vec![choice("long"), choice("short")],
        mosaic: false,
    };
    let refused = match_projects(State(Arc::clone(&state)), Json(request)).await;
    let Err(AppError::BadRequest(why)) = refused else {
        panic!("{refused:?}");
    };
    assert!(
        why.contains("short rig") && why.contains("Settings"),
        "{why}"
    );
    assert_eq!(suggested(&state).await[0].project, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_follows_a_project_from_its_first_stack_to_its_last_rig() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let listed = || async { answer(list(State(Arc::clone(&state))).await) };
    assert!(listed().await.is_empty());
    let project = answer(create(State(Arc::clone(&state)), Json(draft())).await);
    stacked(&state, "long", "a", &["Ha"]);
    stacked(&state, "short", "b", &["Ha"]);
    let shown = || async { answer(page(State(Arc::clone(&state)), Path(project.id)).await) };
    let fresh = shown().await;
    assert_eq!(fresh.channels[0].state, FusedChannelState::New);
    assert_eq!(fresh.channels[0].sources.len(), 2);

    fuse_now(&state, project.id, true);
    let current = shown().await;
    assert_eq!(current.channels[0].state, FusedChannelState::Current);
    let stack = current.channels[0].stack.as_ref().unwrap();
    assert_eq!(stack.frames, 2);
    assert_eq!(stack.sources[1].project_id, Some(ProjectId(1)));
    assert!(stack.sources[1].part.as_ref().unwrap().share > 0.0);
    let image = stack_image(
        State(Arc::clone(&state)),
        Path(stack.id),
        Query(Default::default()),
    )
    .await
    .unwrap();
    assert_eq!(image.headers()["content-type"], "image/png");
    let fits = stack_fits(State(Arc::clone(&state)), Path(stack.id))
        .await
        .unwrap();
    assert!(fits.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .contains("Field-Target-H-alpha-fused.fits"));

    // The rigs' pages find it, and so does a frame that is part of it.
    let used = |image_id| {
        let state = Arc::clone(&state);
        async move {
            let of = UsesQuery {
                catalog: "short".into(),
                project_id: ProjectId(1),
                image_id,
            };
            answer(list_uses(State(state), Query(of)).await)
        }
    };
    let uses = used(None).await;
    assert_eq!(
        (uses[0].name.as_str(), uses[0].out_of_date),
        ("Field", false)
    );
    assert_eq!(uses[0].with, ["long rig"]);
    assert_eq!(used(Some(ImageId(1))).await[0].stacks[0].filter, "H-alpha");
    assert!(used(Some(ImageId(2))).await.is_empty());

    // A newer stack on one rig is announced as such.
    stacked(&state, "short", "c", &["Ha"]);
    let stale = shown().await;
    assert_eq!(stale.channels[0].state, FusedChannelState::OutOfDate);
    assert_eq!(stale.channels[0].changes, ["short rig has a newer stack."]);
    assert!(listed().await[0].out_of_date);

    // A missing rig is explained, and the stack is kept.
    let short = state
        .databases
        .write()
        .unwrap()
        .remove(&DatabaseId::from("short"))
        .unwrap();
    fuse_now(&state, project.id, true);
    let kept = shown().await;
    assert_eq!(kept.channels[0].state, FusedChannelState::Kept);
    assert_eq!(
        kept.error.as_deref(),
        Some(
            "The fused stacks are kept until short is back, or until you take it out of \
             this project."
        )
    );
    assert!(kept.members[1].problem.as_ref().unwrap().contains("short"));
    let sources = &kept.channels[0].stack.as_ref().unwrap().sources;
    assert_eq!(sources[1].catalog_name, "short rig");
    assert_eq!(sources[1].project_id, None);

    // Nothing says that it is missing once it is back.
    state
        .databases
        .write()
        .unwrap()
        .insert(DatabaseId::from("short"), short);
    let back = shown().await;
    assert_eq!(back.channels[0].state, FusedChannelState::OutOfDate);
    assert_eq!(back.error, None);

    let files = state.fusion().folder(project.id);
    assert!(files.is_dir());
    let _ = delete(State(Arc::clone(&state)), Path(project.id))
        .await
        .unwrap();
    assert!(!files.exists());
    assert!(listed().await.is_empty());
}

#[test]
fn a_download_has_a_name_every_file_system_takes() {
    assert_eq!(file_name("A / b: c-Hα"), "A-b-c-H-fused.fits");
    assert_eq!(file_name("//"), "stack-fused.fits");
}
