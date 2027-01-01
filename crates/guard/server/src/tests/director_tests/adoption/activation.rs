use super::*;
use psf_guard_director_core::{
    framing::{Layout, Mosaic, PanelSize},
    visibility::IcrsPosition,
};
use psf_guard_director_meta::{
    framing::FramingDraft,
    plan::{Contribution, Goal, Objective, PlanDraft, TemplateChoice},
};
use psf_stacking::ids::ProjectId;

#[tokio::test]
async fn collaboration_activation_uses_exact_panels_and_returns_guid_associations_without_a_guard()
{
    use psf_guard_director_interop::{astrocollab::Source, collaboration::prepare_import};
    let a = activated().await;
    let (project, import_id, source_digest) = {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let source = Source::new("https://collab.example", "000000000001", false).unwrap();
        let p = prepare_import(
            include_bytes!(
                "../../../../../../../crates/director/interop/tests/fixtures/starfront-tonight.json"
            ),
            &source,
            "2026-10-05",
            "000000000004",
        )
        .unwrap();
        let preview = store.preview_collaboration_import(&p, a.rig).unwrap();
        store
            .apply_collaboration_import(&p, a.rig, &preview.review_digest, 1000)
            .unwrap();
        let mut plan = store.plan_draft(p.project_id()).unwrap().unwrap();
        plan.contributions.push(Contribution {
            id: Uuid::new_v4(),
            objective_id: plan.objectives[0].id,
            rig_id: a.rig,
            template: TemplateChoice {
                template_guid: None,
                template_id: None,
                name: "O 300".into(),
                filter_name: "OIII".into(),
                gain: Some(100),
                offset: Some(30),
                bin: Some(1),
                readout_mode: None,
                moon: None,
                dither_every: None,
                moonlight_limit: None,
            },
            exposure_seconds: 300.0,
            panel_ids: vec![],
            enabled: true,
            goal: None,
        });
        store.save_plan_draft(&plan, plan.revision).unwrap();
        (p.project_id(), p.import_id(), p.digest().to_string())
    };
    let visit = json!({"import_id":import_id,"source_digest":source_digest});
    let preview_path = format!("/projects/{project}/activation/preview");
    let apply_path = format!("/projects/{project}/activation/apply");
    let (status, context) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{project}/activation/collaboration"),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{context}");
    assert_eq!(
        context["data"]["imports"][0]["import_id"],
        import_id.to_string()
    );
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &preview_path,
        json!({"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(preview["data"]["rigs"][0]["warnings"]
        .to_string()
        .contains("no nightly deadline"));
    assert_eq!(
        a.db.query_row("SELECT COUNT(*) FROM target", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let mut changed = visit.clone();
    changed["source_digest"] = json!("0".repeat(64));
    let (status, _) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest":preview["data"]["preview_digest"],"collaboration":[changed]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest":preview["data"]["preview_digest"],"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert!(applied["data"]["rigs"][0]["applied"].as_bool().unwrap());
    assert_eq!(
        a.db.query_row(
            "SELECT COUNT(*) FROM psf_guard_collaboration_plan",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        6
    );
    let (ra, dec, rotation, desired, grader):(f64,f64,f64,i64,i64)=a.db.query_row(
        "SELECT t.ra,t.dec,t.rotation,e.desired,p.enablegrader FROM target t JOIN exposureplan e ON e.targetId=t.Id JOIN project p ON p.Id=t.projectId ORDER BY t.Id LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
    assert!((ra * 15.0 - 7.64899472222).abs() < 1e-6);
    assert!((dec - 39.769).abs() < 1e-6);
    assert_eq!(rotation, 35.0);
    assert_eq!(desired, 11);
    assert_eq!(grader, 1);
    assert_eq!(
        a.db.query_row(
            "SELECT COUNT(*) FROM project WHERE inactivedate IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    let links =
        psf_guard_director::collaboration_activation::associations(&a.db, import_id).unwrap();
    let link = &links[0];
    let captured = (link.start_at_ms / 1000) as i64 + 1;
    assert_eq!(
        psf_guard_director::collaboration_activation::matching(
            &links,
            &link.target_guid,
            "OIII",
            captured
        )
        .len(),
        1
    );
    assert_eq!(
        psf_guard_director::collaboration_activation::matching(
            &links,
            &link.target_guid,
            "OIII",
            captured + 7 * 86400
        )
        .len(),
        1
    );
    assert!(psf_guard_director::collaboration_activation::matching(
        &links,
        &Uuid::new_v4().to_string(),
        "OIII",
        captured
    )
    .is_empty());
    // Offline replay is a local repeat, not new rows or a refreshed budget.
    a.db.execute("UPDATE exposureplan SET acquired=4,accepted=3", [])
        .unwrap();
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &preview_path,
        json!({"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let (status, repeated) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest":preview["data"]["preview_digest"],"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{repeated}");
    assert_eq!(
        a.db.query_row("SELECT COUNT(*) FROM target", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        6
    );
    assert_eq!(
        a.db.query_row("SELECT SUM(acquired) FROM exposureplan", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        24
    );
    assert_eq!(
        a.db.query_row("SELECT SUM(desired) FROM exposureplan", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        66
    );
    let (status, checked) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{project}/activation/check"),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert!(
        checked["data"]["rigs"][0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["action"] == "unchanged" || c["action"] == "keep"),
        "{checked}"
    );

    // Recreating a recipe cannot replenish an unchanged assignment's quota.
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(project).unwrap().unwrap();
        plan.contributions[0].id = Uuid::new_v4();
        store.save_plan_draft(&plan, plan.revision).unwrap();
    }
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &preview_path,
        json!({"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let (status, recreated) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest":preview["data"]["preview_digest"],"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{recreated}");
    assert!(
        recreated["data"]["rigs"][0]["applied"].as_bool().unwrap(),
        "{recreated}"
    );
    assert_eq!(
        a.db.query_row(
            "SELECT COUNT(*),SUM(desired) FROM exposureplan",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        )
        .unwrap(),
        (6, 66)
    );

    // A reviewed later assignment replaces remaining work, reuses target GUIDs,
    // and adds its quota above accepted (not merely attempted) captures.
    a.db.execute(
        "UPDATE psf_guard_collaboration_plan SET start_at_ms=start_at_ms-60000",
        [],
    )
    .unwrap();
    let next = {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let source = Source::new("https://collab.example", "000000000001", false).unwrap();
        let mut wire: Value = serde_json::from_slice(include_bytes!(
            "../../../../../../../crates/director/interop/tests/fixtures/starfront-tonight.json"
        ))
        .unwrap();
        wire["night"] = json!("2026-10-08");
        wire.as_object_mut().unwrap().remove("task");
        wire["tasks"][0]["assignedNight"] = json!("2026-10-08");
        let p = prepare_import(
            &serde_json::to_vec(&wire).unwrap(),
            &source,
            "2026-10-08",
            "000000000004",
        )
        .unwrap();
        let review = store.preview_collaboration_import(&p, a.rig).unwrap();
        store
            .apply_collaboration_import(&p, a.rig, &review.review_digest, 2000)
            .unwrap();
        json!({"import_id":p.import_id(),"source_digest":p.digest()})
    };
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &preview_path,
        json!({"collaboration":[next.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest":preview["data"]["preview_digest"],"collaboration":[next.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert!(
        applied["data"]["rigs"][0]["applied"].as_bool().unwrap(),
        "{applied}"
    );
    assert_eq!(
        a.db.query_row("SELECT COUNT(*) FROM target", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        6
    );
    assert_eq!(
        a.db.query_row("SELECT SUM(desired) FROM exposureplan", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        84
    );
    let old = psf_guard_director::collaboration_activation::associations(&a.db, import_id).unwrap();
    assert!(old.iter().all(|l| l.end_at_ms.is_some()));
    let cutover = old[0].end_at_ms.unwrap() / 1000;
    assert_eq!(
        psf_guard_director::collaboration_activation::matching(
            &old,
            &link.target_guid,
            "OIII",
            cutover as i64 - 1
        )
        .len(),
        1
    );
    assert!(psf_guard_director::collaboration_activation::matching(
        &old,
        &link.target_guid,
        "OIII",
        cutover as i64
    )
    .is_empty());
    let next_id = Uuid::parse_str(next["import_id"].as_str().unwrap()).unwrap();
    let current =
        psf_guard_director::collaboration_activation::associations(&a.db, next_id).unwrap();
    assert_eq!(
        psf_guard_director::collaboration_activation::matching(
            &current,
            &link.target_guid,
            "OIII",
            cutover as i64 + 86400
        )
        .len(),
        1
    );
    let (status, stale) = call(
        &a.f.app,
        "POST",
        &preview_path,
        json!({"collaboration":[visit]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stale}");
    assert!(
        stale["data"]["rigs"][0]["warnings"]
            .to_string()
            .contains("superseded"),
        "{stale}"
    );
}

/// Imports the fixture's assignment for `night` after `edit` changed it, and
/// gives the plan the import made the rig's recipe for the assigned filter.
/// Returns the plan and the visit to activate.
fn import_assignment(
    a: &Activated,
    night: &str,
    at_ms: u64,
    edit: impl FnOnce(&mut Value),
) -> (Uuid, Value) {
    use psf_guard_director_interop::{astrocollab::Source, collaboration::prepare_import};
    let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
    let source = Source::new("https://collab.example", "000000000001", false).unwrap();
    let mut wire: Value = serde_json::from_slice(include_bytes!(
        "../../../../../../../crates/director/interop/tests/fixtures/starfront-tonight.json"
    ))
    .unwrap();
    wire["night"] = json!(night);
    wire.as_object_mut().unwrap().remove("task");
    wire["tasks"][0]["assignedNight"] = json!(night);
    edit(&mut wire["tasks"][0]);
    let p = prepare_import(
        &serde_json::to_vec(&wire).unwrap(),
        &source,
        night,
        "000000000004",
    )
    .unwrap();
    let review = store.preview_collaboration_import(&p, a.rig).unwrap();
    store
        .apply_collaboration_import(&p, a.rig, &review.review_digest, at_ms)
        .unwrap();
    let mut plan = store.plan_draft(p.project_id()).unwrap().unwrap();
    if plan.contributions.is_empty() {
        plan.contributions.push(Contribution {
            id: Uuid::new_v4(),
            objective_id: plan.objectives[0].id,
            rig_id: a.rig,
            template: TemplateChoice {
                template_guid: None,
                template_id: None,
                name: "O 300".into(),
                filter_name: "OIII".into(),
                gain: Some(100),
                offset: Some(30),
                bin: Some(1),
                readout_mode: None,
                moon: None,
                dither_every: None,
                moonlight_limit: None,
            },
            exposure_seconds: 300.0,
            panel_ids: vec![],
            enabled: true,
            goal: None,
        });
        store.save_plan_draft(&plan, plan.revision).unwrap();
    }
    (
        p.project_id(),
        json!({"import_id":p.import_id(),"source_digest":p.digest()}),
    )
}

/// Previews and applies `visit`, and returns the preview's and the applied
/// report's changes to the rig's targets as `(action, name, detail)`.
async fn activate_assignment(
    a: &Activated,
    project: Uuid,
    visit: &Value,
) -> [Vec<(String, String, String)>; 2] {
    let target_changes = |report: &Value| -> Vec<(String, String, String)> {
        report["data"]["rigs"][0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "target")
            .map(|c| {
                let text = |key: &str| c[key].as_str().unwrap().to_owned();
                (text("action"), text("name"), text("detail"))
            })
            .collect()
    };
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{project}/activation/preview"),
        json!({"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let previewed = target_changes(&preview);
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{project}/activation/apply"),
        json!({"preview_digest":preview["data"]["preview_digest"],"collaboration":[visit.clone()]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert!(
        applied["data"]["rigs"][0]["applied"].as_bool().unwrap(),
        "{applied}"
    );
    [previewed, target_changes(&applied)]
}

fn target_names(a: &Activated) -> Vec<String> {
    a.db.prepare("SELECT name FROM target ORDER BY Id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[tokio::test]
async fn a_collaborations_targets_take_the_names_of_their_panels() {
    const BASE: &str = "M31 halo in narrowband";
    let a = activated().await;
    // The fixture's share is the mosaic's cells 0 to 5. The collaboration
    // counts its panels from one, so they are Panel 1 to Panel 6.
    let (project, visit) = import_assignment(&a, "2026-10-05", 1000, |_| {});
    let [previewed, _] = activate_assignment(&a, project, &visit).await;
    let named: Vec<String> = (1..=6).map(|n| format!("{BASE} Panel {n}")).collect();
    assert_eq!(target_names(&a), named);
    assert!(
        previewed
            .iter()
            .all(|(action, _, detail)| action == "create" && !detail.contains("renamed")),
        "{previewed:?}"
    );

    // An earlier PSF Guard named the targets `panel` and the cell's index,
    // counted from zero. One was then renamed by hand, and one has frames.
    for (index, name) in named.iter().enumerate() {
        a.db.execute(
            "UPDATE target SET name=?1 WHERE name=?2",
            rusqlite::params![format!("{BASE} panel {index}"), name],
        )
        .unwrap();
    }
    a.db.execute(
        "UPDATE target SET name='West wing' WHERE name=?1",
        [format!("{BASE} panel 1")],
    )
    .unwrap();
    a.db.execute(
        "UPDATE exposureplan SET acquired=4, accepted=3
         WHERE targetid=(SELECT Id FROM target WHERE name=?1)",
        [format!("{BASE} panel 4")],
    )
    .unwrap();

    // A later night assigns cells 0 to 2 only. Those targets are renamed,
    // and so are the targets of the cells that are not assigned tonight:
    // a target left as `panel 2`, counted from zero, would read as the
    // panel now named `Panel 2`.
    let (_, later) = import_assignment(&a, "2026-10-08", 2000, |task| {
        task["share"] = json!([0, 1, 2]);
    });
    let [previewed, applied] = activate_assignment(&a, project, &later).await;
    assert_eq!(previewed, applied);
    let renamed: Vec<(&str, &str)> = previewed
        .iter()
        .filter(|(_, _, detail)| detail.contains("renamed from"))
        .map(|(_, name, detail)| (name.as_str(), detail.as_str()))
        .collect();
    assert_eq!(
        renamed.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        [
            format!("{BASE} Panel 1"),
            format!("{BASE} Panel 3"),
            format!("{BASE} Panel 4"),
            format!("{BASE} Panel 5"),
            format!("{BASE} Panel 6"),
        ]
    );
    assert!(
        renamed[0]
            .1
            .ends_with(&format!("renamed from {BASE} panel 0")),
        "{renamed:?}"
    );
    assert_eq!(
        renamed[3].1,
        format!(
            "not in tonight's assignment; renamed from {BASE} panel 4; its 4 frames keep their file names, and later frames are saved under the new name"
        )
    );
    // The name typed by hand stays, and its row in the preview shows it.
    assert!(
        previewed
            .iter()
            .any(|(_, name, detail)| name == "West wing" && !detail.contains("renamed")),
        "{previewed:?}"
    );
    assert_eq!(
        target_names(&a),
        [
            format!("{BASE} Panel 1"),
            "West wing".to_owned(),
            format!("{BASE} Panel 3"),
            format!("{BASE} Panel 4"),
            format!("{BASE} Panel 5"),
            format!("{BASE} Panel 6"),
        ]
    );

    // The same assignment again renames nothing.
    let [again, _] = activate_assignment(&a, project, &later).await;
    assert!(
        again
            .iter()
            .all(|(_, _, detail)| !detail.contains("renamed")),
        "{again:?}"
    );
}

#[tokio::test]
async fn a_single_field_collaborations_target_takes_the_targets_name_alone() {
    const BASE: &str = "M31 halo in narrowband";
    let a = activated().await;
    let single = |task: &mut Value| {
        task["kind"] = json!("single");
        let cell = task["cells"][0].clone();
        task["cells"] = json!([cell]);
        task["share"] = json!([0]);
    };
    let (project, visit) = import_assignment(&a, "2026-10-05", 1000, single);
    activate_assignment(&a, project, &visit).await;
    assert_eq!(target_names(&a), [BASE]);

    // The name an earlier PSF Guard gave the lone field loses its number.
    a.db.execute("UPDATE target SET name=?1", [format!("{BASE} panel 0")])
        .unwrap();
    let [previewed, _] = activate_assignment(&a, project, &visit).await;
    assert!(
        previewed[0]
            .2
            .ends_with(&format!("renamed from {BASE} panel 0")),
        "{previewed:?}"
    );
    assert_eq!(target_names(&a), [BASE]);
}

/// A real Target Scheduler schema with one profile's H-alpha template, bound
/// to a rig, plus a global project with a two-panel framing and an H-alpha plan.
pub(super) struct Activated {
    pub(super) f: Fixture,
    pub(super) rig: Uuid,
    pub(super) project: Uuid,
    pub(super) objective: Uuid,
    pub(super) db: Connection,
}

/// Where the 2 x 1 Heart grid's panels land, in Target Scheduler's hours
/// and degrees, and the angle each is shot at, laid out the way activation
/// lays them out.
fn heart_places() -> Vec<(f64, f64, f64)> {
    psf_guard_director_core::framing::FramingRequest {
        center: IcrsPosition {
            ra_degrees: 38.2,
            dec_degrees: 61.45,
        },
        position_angle_degrees: 15.0,
        panel: PanelSize {
            width_degrees: 2.0,
            height_degrees: 1.5,
        },
        layout: Layout::grid(Mosaic {
            rows: 2,
            columns: 1,
            overlap_percent: 20,
        }),
        overlays: vec![],
        view: None,
    }
    .preview()
    .unwrap()
    .panels
    .iter()
    .map(|panel| {
        (
            panel.footprint.center.ra_degrees / 15.0,
            panel.footprint.center.dec_degrees,
            panel.position_angle_degrees,
        )
    })
    .collect()
}

pub(super) async fn activated() -> Activated {
    activated_on(Fixture::new()).await
}

pub(super) async fn activated_on(f: Fixture) -> Activated {
    let path = f._dir.path().join("rig.sqlite");
    let db = psf_stacking::ts_schema::create_fresh_db(&path).unwrap();
    db.execute(
        "INSERT INTO exposuretemplate (profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES ('profile-a', 'Ha 300', 'Ha', 100, 30, 1, -1, 0, 0, 60, 7, 0, 300, 0, 5, -15, 0, -1, 0, '7a7a7a7a-1111-4111-8111-111111111111')",
        [],
    )
    .unwrap();
    let context = crate::databases::database_context::DatabaseContext::new(
        "rig".into(),
        "RedCat rig".into(),
        path.to_string_lossy().into(),
        crate::databases::database_context::DatabaseFolders::images(vec![f
            ._dir
            .path()
            .to_string_lossy()
            .into()]),
        f._dir.path().join("cache"),
    )
    .unwrap();
    f.state
        .databases
        .write()
        .unwrap()
        .insert("rig".into(), Arc::new(context));
    let catalog = Uuid::new_v4();
    let (status, reviewed) = call(
        &f.app,
        "POST",
        "/catalogs/rig/rig/preview",
        json!({"catalog_id": catalog}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reviewed}");
    let (status, applied) = call(&f.app, "POST", "/catalogs/rig/rig/apply",
        json!({"plan": {"catalog_id": catalog}, "preview_digest": reviewed["data"]["preview_digest"]}), None).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let rig = Uuid::parse_str(applied["data"]["binding"]["rig"]["id"].as_str().unwrap()).unwrap();
    let objective = Uuid::new_v4();
    let project = {
        let mut store = f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let project = store
            .create_project(Uuid::new_v4(), "Heart Nebula")
            .unwrap()
            .id;
        store
            .save_framing_draft(
                &FramingDraft {
                    project_id: project,
                    revision: 0,
                    target_name: "IC 1805".into(),
                    center: IcrsPosition {
                        ra_degrees: 38.2,
                        dec_degrees: 61.45,
                    },
                    position_angle_degrees: 15.0,
                    layout: Layout::grid(Mosaic {
                        rows: 2,
                        columns: 1,
                        overlap_percent: 20,
                    }),
                    panel_rig_id: Some(rig),
                    panel: Some(PanelSize {
                        width_degrees: 2.0,
                        height_degrees: 1.5,
                    }),
                    shown_rig_ids: vec![],
                    survey_id: "dss2_color".into(),
                    view_fov_degrees: 5.0,
                    updated_at_ms: 1,
                    rig_framings: vec![],
                    layout_revision: 0,
                },
                0,
            )
            .unwrap();
        store
            .save_plan_draft(
                &PlanDraft {
                    project_id: project,
                    revision: 0,
                    objectives: vec![Objective {
                        id: objective,
                        bandpass_id: "h_alpha".into(),
                        purpose: "faint_detail".into(),
                        goal: Goal::Hours { value: 6.0 },
                        priority: 1,
                    }],
                    contributions: vec![Contribution {
                        id: Uuid::new_v4(),
                        objective_id: objective,
                        rig_id: rig,
                        template: TemplateChoice {
                            template_guid: Some(
                                Uuid::parse_str("7a7a7a7a-1111-4111-8111-111111111111").unwrap(),
                            ),
                            template_id: Some(1),
                            name: "Ha 300".into(),
                            filter_name: "Ha".into(),
                            gain: Some(100),
                            offset: Some(30),
                            bin: Some(1),
                            readout_mode: None,
                            moon: None,
                            dither_every: None,
                            moonlight_limit: None,
                        },
                        exposure_seconds: 300.0,
                        panel_ids: vec![],
                        enabled: true,
                        goal: None,
                    }],
                    updated_at_ms: 1,
                },
                0,
            )
            .unwrap();
        project
    };
    Activated {
        f,
        rig,
        project,
        objective,
        db,
    }
}

fn actions(report: &Value, kind: &str) -> Vec<String> {
    report["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == kind)
        .map(|c| c["action"].as_str().unwrap().to_owned())
        .collect()
}

/// A rig that repeats the plan's template, as older syncs left it, loses
/// the copy: its plans move to the template kept, and activation writes no
/// third one.
#[tokio::test]
async fn activation_merges_the_templates_a_rig_repeats() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    a.db.execute_batch(
        "INSERT INTO exposuretemplate (profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel,
             moonavoidanceenabled, moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure,
             moonrelaxscale, moonrelaxmaxaltitude, moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         SELECT profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel,
             moonavoidanceenabled, moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure,
             moonrelaxscale, moonrelaxmaxaltitude, moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset,
             'aaaaaaaa-2222-4222-8222-222222222222'
         FROM exposuretemplate WHERE Id = 1;",
    )
    .unwrap();
    let preview_path = format!("/projects/{}/activation/preview", a.project);
    let apply_path = format!("/projects/{}/activation/apply", a.project);
    let (status, preview) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let data = &preview["data"];
    assert_eq!(actions(data, "template"), ["merge"], "{data}");
    assert_eq!(
        count("SELECT count(*) FROM exposuretemplate"),
        2,
        "a preview writes nothing"
    );
    let digest = data["preview_digest"].as_str().unwrap().to_owned();
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest": digest}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(count("SELECT count(*) FROM exposuretemplate"), 1);
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposureTemplateId <> 1"),
        0
    );
    // The next activation has nothing to merge.
    let (_, again) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert!(actions(&again["data"], "template").is_empty(), "{again}");
}

#[tokio::test]
async fn activation_previews_without_writing_then_applies_and_updates_in_place() {
    let a = activated().await;
    let preview_path = format!("/projects/{}/activation/preview", a.project);
    let apply_path = format!("/projects/{}/activation/apply", a.project);
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();

    let (status, preview) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let data = &preview["data"];
    assert_eq!(data["applied"], false);
    assert_eq!(data["panels"], 2);
    assert_eq!(data["rigs"][0]["catalog_slug"], "rig");
    assert_eq!(data["rigs"][0]["profile_id"], "profile-a");
    assert_eq!(actions(data, "project"), ["create"]);
    assert_eq!(actions(data, "target"), ["create", "create"]);
    assert_eq!(actions(data, "plan"), ["create", "create"]);
    assert!(data["rigs"][0]["warnings"][0]
        .as_str()
        .unwrap()
        .contains("has not reported this rig's camera"));
    // A preview leaves the rig database untouched.
    assert_eq!(count("SELECT count(*) FROM project"), 0);
    assert_eq!(
        count("SELECT count(*) FROM sqlite_master WHERE name LIKE 'psf_guard_director_%'"),
        0
    );
    let digest = data["preview_digest"].as_str().unwrap().to_owned();

    assert_eq!(
        call(
            &a.f.app,
            "POST",
            &apply_path,
            json!({"preview_digest": "0".repeat(64)}),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(count("SELECT count(*) FROM project"), 0);

    let (status, applied) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest": digest}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["data"]["applied"], true);
    assert_eq!(applied["data"]["activation_revision"], 1);
    assert_eq!(applied["data"]["rigs"][0]["applied"], true);
    assert_eq!(count("SELECT count(*) FROM project WHERE name='Heart Nebula' AND state=1 AND isMosaic=1 AND profileId='profile-a'"), 1);
    // Each panel is shot at the framing's angle turned by north's lean at
    // its center: the two straddle the framing's 15°, by about equal turns.
    let (low, high, mean): (f64, f64, f64) = a
        .db
        .query_row(
            "SELECT min(rotation), max(rotation), avg(rotation) FROM target WHERE name IN ('IC 1805 r1c1','IC 1805 r2c1')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert!(
        low < 15.0 && high > 15.0 && high - low < 1.0,
        "{low} {high}"
    );
    assert!((mean - 15.0).abs() < 0.05, "{mean}");
    assert_eq!(count("SELECT count(*) FROM exposureplan WHERE desired=72 AND exposure=300.0 AND exposureTemplateId=1 AND acquired=0 AND accepted=0"), 2);
    assert_eq!(count("SELECT count(*) FROM ruleweight"), 8);
    assert_eq!(count("SELECT count(*) FROM psf_guard_director_target"), 2);
    assert_eq!(count("SELECT count(*) FROM psf_guard_director_plan WHERE required_frames=72 AND bandpass_id='h_alpha'"), 2);
    // Panels sit symmetrically about the center along the tilted camera axis,
    // so their mean is the project center and their declinations straddle it.
    let (mean_ra, min_dec, max_dec): (f64, f64, f64) =
        a.db.query_row("SELECT avg(ra), min(dec), max(dec) FROM target", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert!((mean_ra - 38.2 / 15.0).abs() < 1e-3, "{mean_ra}");
    assert!(min_dec < 61.45 && max_dec > 61.45, "{min_dec} {max_dec}");
    // The new project is linked to the global project for the Overview flow.
    let (_, mappings) = call(&a.f.app, "GET", "/catalogs/rig/mappings", Value::Null, None).await;
    assert_eq!(
        mappings["data"]["items"][0]["project_id"],
        a.project.to_string()
    );
    let (_, last) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{}/activation", a.project),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(last["data"]["activation"]["revision"], 1);
    assert_eq!(
        last["data"]["activation"]["rigs"][0]["targets"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Nothing changed: a second preview reports every row unchanged.
    let (_, again) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert_eq!(actions(&again["data"], "project"), ["unchanged"]);
    assert_eq!(
        actions(&again["data"], "target"),
        ["unchanged", "unchanged"]
    );
    assert_eq!(actions(&again["data"], "plan"), ["unchanged", "unchanged"]);

    // Turn the camera a little and ask for frames instead of hours: rows
    // update in place, and a rename by the operator survives. (A turn that
    // moves a panel with frames by more than a quarter of its size makes a
    // new target; see a_grid_change_gives_a_moved_panel_with_frames_a_new_target.
    // So does a turn of a shot panel unlocked by hand; see
    // an_unlocked_shot_panel_turned_gets_a_new_target.)
    a.db.execute(
        "UPDATE target SET name='Heart top' WHERE name='IC 1805 r1c1'",
        [],
    )
    .unwrap();
    a.db.execute("UPDATE exposureplan SET acquired=5, accepted=3", [])
        .unwrap();
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        framing.position_angle_degrees = 18.0;
        store.save_framing_draft(&framing, 1).unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        plan.objectives[0].goal = Goal::Frames { value: 40 };
        store.save_plan_draft(&plan, 1).unwrap();
    }
    let (_, third) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert_eq!(actions(&third["data"], "target"), ["update", "update"]);
    assert_eq!(actions(&third["data"], "plan"), ["update", "update"]);
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest": third["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["data"]["activation_revision"], 2);
    assert_eq!(count("SELECT count(*) FROM project"), 1);
    assert_eq!(count("SELECT count(*) FROM target"), 2);
    assert_eq!(
        count("SELECT count(*) FROM target WHERE name='Heart top' AND abs(rotation - 18.0) < 1.0 AND rotation <> 18.0"),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE desired=40 AND acquired=5 AND accepted=3"),
        2
    );
    let _ = a.objective;
}

#[tokio::test]
async fn a_rig_that_owns_one_panel_gets_only_that_target_and_gaps_are_named() {
    let a = activated().await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        plan.contributions[0].panel_ids = vec!["r2c1".into()];
        store.save_plan_draft(&plan, 1).unwrap();
    }
    let path = format!("/projects/{}/activation/preview", a.project);
    let (status, preview) = call(&a.f.app, "POST", &path, json!({}), None).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let changes = preview["data"]["rigs"][0]["changes"].as_array().unwrap();
    let targets: Vec<&str> = changes
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(targets, ["IC 1805 r2c1"]);
    assert_eq!(changes.iter().filter(|c| c["kind"] == "plan").count(), 1);
    let warnings = preview["data"]["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w == "No rig shoots h_alpha on panel r1c1."),
        "{warnings:?}"
    );
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM target"), 1);
    assert_eq!(count("SELECT count(*) FROM exposureplan"), 1);
    // Widening back to every panel adds the missing panel without touching the first.
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        plan.contributions[0].panel_ids = vec![];
        store.save_plan_draft(&plan, 2).unwrap();
    }
    let (_, again) = call(&a.f.app, "POST", &path, json!({}), None).await;
    let actions: Vec<(&str, &str)> = again["data"]["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| (c["name"].as_str().unwrap(), c["action"].as_str().unwrap()))
        .collect();
    assert!(
        actions.contains(&("IC 1805 r2c1", "unchanged"))
            && actions.contains(&("IC 1805 r1c1", "create")),
        "{actions:?}"
    );
    assert!(again["data"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .all(|w| !w.as_str().unwrap().starts_with("No rig shoots")));
    let _ = (a.rig, a.objective);
}

#[tokio::test]
async fn activation_names_what_is_missing_and_skips_rigs_it_cannot_write() {
    let a = activated().await;
    let other = {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.create_project(Uuid::new_v4(), "Bare").unwrap().id
    };
    let (status, body) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{other}/activation/preview"),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body["error"].as_str().unwrap().contains("framing"));
    assert_eq!(
        call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/activation/preview", Uuid::new_v4()),
            json!({}),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // A rig with no registered database is reported, not failed.
    let stray = {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let stray = store.create_rig(Uuid::new_v4(), "Remote").unwrap().id;
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        let mut copy = plan.contributions[0].clone();
        copy.id = Uuid::new_v4();
        copy.rig_id = stray;
        plan.contributions.push(copy);
        store.save_plan_draft(&plan, 1).unwrap();
        stray
    };
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let rigs = preview["data"]["rigs"].as_array().unwrap();
    assert_eq!(rigs.len(), 2);
    let remote = rigs
        .iter()
        .find(|r| r["rig"]["id"] == stray.to_string())
        .unwrap();
    assert!(remote["warnings"][0]
        .as_str()
        .unwrap()
        .contains("is not registered on this server"));
    assert_eq!(remote["changes"], json!([]));
    let _ = a.rig;
}

#[tokio::test]
async fn side_tables_an_earlier_build_made_strict_are_rebuilt_with_their_rows() {
    let a = activated().await;
    // The shape the previous build wrote, with a row that must survive.
    a.db.execute_batch(
        "CREATE TABLE main.psf_guard_director_plan(
            exposureplan_guid TEXT PRIMARY KEY NOT NULL,
            target_guid TEXT NOT NULL,
            contribution_id TEXT NOT NULL,
            objective_id TEXT NOT NULL,
            bandpass_id TEXT NOT NULL,
            purpose TEXT NOT NULL,
            required_frames INTEGER NOT NULL,
            plan_revision INTEGER NOT NULL,
            UNIQUE(target_guid, contribution_id)) STRICT;
         INSERT INTO psf_guard_director_plan VALUES('old-plan','old-target','c','o','h_alpha','faint_detail',10,1);",
    )
    .unwrap();
    let strict = |name: &str| -> bool {
        let sql: String =
            a.db.query_row("SELECT sql FROM sqlite_schema WHERE name=?1", [name], |r| {
                r.get(0)
            })
            .unwrap();
        sql.to_ascii_uppercase().contains("STRICT")
    };
    assert!(strict("psf_guard_director_plan"));
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    // A preview rolls its repair back with everything else.
    assert!(strict("psf_guard_director_plan"));
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    for name in [
        "psf_guard_director_project",
        "psf_guard_director_target",
        "psf_guard_director_plan",
    ] {
        assert!(!strict(name), "{name} is still STRICT");
    }
    let old: i64 = a.db.query_row("SELECT required_frames FROM psf_guard_director_plan WHERE exposureplan_guid='old-plan'", [], |r| r.get(0)).unwrap();
    assert_eq!(old, 10);
    assert_eq!(
        a.db.query_row("SELECT count(*) FROM psf_guard_director_plan", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        3
    );
    // The type checks that replaced STRICT still hold.
    assert!(a
        .db
        .execute(
            "INSERT INTO psf_guard_director_target VALUES('t','p','r9c9','x')",
            []
        )
        .is_err());
    let _ = (a.rig, a.objective);
}

/// A plan adopted from a Target Scheduler project already has that project's
/// targets: activation takes them over by name, by place, or as the only
/// target of a single-panel framing, and never writes a twin beside them.
/// A plan of the target's that takes the same frames at another length was
/// replaced, so it is turned off; work on another filter is left alone.
#[tokio::test]
async fn activation_takes_over_the_targets_own_exposure_plans_instead_of_doubling_them() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    // The project as Target Scheduler holds it: both panels' targets, each
    // with the Ha work the plan asks for already under way.
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Heart by hand', '', 1, 1, 1, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    // Where the panels were shot: a target with frames is taken over only
    // where it sits.
    for ((id, name), (ra_hours, dec, _)) in [(1, "IC 1805 r1c1"), (2, "IC 1805 r2c1")]
        .into_iter()
        .zip(heart_places())
    {
        a.db.execute(
            "INSERT INTO target (Id, name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
             VALUES (?1, ?2, 1, ?3, ?4, 2, 0.0, 100, 1, ?5)",
            rusqlite::params![id, name, ra_hours, dec, Uuid::new_v4().to_string()],
        )
        .unwrap();
    }
    // A copy of the plan's template under another name: same settings.
    a.db.execute(
        "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES (2, 'profile-a', 'Ha copy', 'ha ', 100, 30, 1, -1, 0, 0, 60, 7, 0, 300, 0, 5, -15, 0, -1, 0, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    // And an OIII template, for work the plan does not ask for.
    a.db.execute(
        "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES (3, 'profile-a', 'OIII 600', 'OIII', 100, 30, 1, -1, 0, 0, 60, 7, 0, 600, 0, 5, -15, 0, -1, 0, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    // Target 1: Ha 300 s on the plan's own template, a third done; Ha 600 s
    // on the same template; Ha 120 s on the copy, as when a person moved the
    // filter to a new template before the first activation; and OIII.
    // Target 2: Ha on the copy, at the template's default exposure.
    a.db.execute_batch(
        "INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, enabled, guid)
         VALUES (11, 'profile-a', 300, 40, 12, 12, 1, 1, 1, 'aaaaaaaa-0000-4000-8000-000000000011'),
                (12, 'profile-a', 600, 10, 0, 0, 1, 1, 1, 'aaaaaaaa-0000-4000-8000-000000000012'),
                (13, 'profile-a', -1, 30, 5, 5, 2, 2, 0, 'aaaaaaaa-0000-4000-8000-000000000013'),
                (14, 'profile-a', 120, 20, 2, 0, 1, 2, 1, 'aaaaaaaa-0000-4000-8000-000000000014'),
                (15, 'profile-a', 600, 10, 3, 3, 1, 3, 1, 'aaaaaaaa-0000-4000-8000-000000000015');",
    )
    .unwrap();
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
                catalog_id: catalog,
                source_project_guid: source,
                source_profile_id: "profile-a".into(),
                project_id: a.project,
                rig_id: a.rig,
            })
            .unwrap();
    }

    let preview = |label: &'static str| {
        let app = a.f.app.clone();
        let project = a.project;
        async move {
            let (status, preview) = call(
                &app,
                "POST",
                &format!("/projects/{project}/activation/preview"),
                json!({}),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{label}: {preview}");
            preview["data"].clone()
        }
    };
    let data = preview("first").await;
    // Both plans taken over, the other Ha lengths turned off as replaced,
    // and the OIII work the plan has no part for turned off too.
    assert_eq!(
        actions(&data, "plan"),
        ["adopt", "adopt", "disable", "disable", "disable"],
        "{data}"
    );
    assert!(
        actions(&data, "template").is_empty(),
        "the plan's template exists: {data}"
    );
    let details: Vec<String> = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "plan")
        .map(|change| {
            format!(
                "{} | {}",
                change["name"].as_str().unwrap(),
                change["detail"].as_str().unwrap()
            )
        })
        .collect();
    assert!(
        details[0].starts_with("IC 1805 r1c1 · Ha 300 · 300 s | uses plan #11 (12 of 40 frames taken); desired 40 → 72"),
        "{details:?}"
    );
    assert!(
        details[1].contains("uses plan #13 (5 of 30 frames taken)")
            && details[1].contains("template #2 → #1 Ha 300 (same settings)")
            && details[1].contains("turned on"),
        "{details:?}"
    );
    assert_eq!(
        details[2],
        "IC 1805 r1c1 · Ha 300 · 600 s | plan #12 (0 of 10 frames taken), replaced by IC 1805 r1c1 · Ha 300 · 300 s"
    );
    assert_eq!(
        details[3],
        "IC 1805 r1c1 · Ha copy · 120 s | plan #14 (2 of 20 frames taken), replaced by IC 1805 r1c1 · Ha 300 · 300 s"
    );
    assert_eq!(
        details[4],
        "IC 1805 r1c1 · OIII 600 · 600 s | plan #15 (3 of 10 frames taken), not in the plan"
    );
    let digest = data["preview_digest"].as_str().unwrap().to_owned();
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": digest}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(
        count("SELECT count(*) FROM exposureplan"),
        5,
        "no twin plans"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=11 AND desired=72 AND acquired=12 AND exposure=300"),
        1,
        "the taken-over plan keeps its frames"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id IN (12, 14) AND enabled=0"),
        2,
        "replaced plans are turned off"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=14 AND desired=20 AND acquired=2 AND exposure=120 AND exposureTemplateId=2"),
        1,
        "a replaced plan keeps its frames and settings"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=15 AND enabled=0 AND desired=10 AND acquired=3"),
        1,
        "work on a filter the plan does not have is turned off, its frames kept"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=13 AND exposureTemplateId=1 AND enabled=1 AND exposure=300 AND guid IS NOT NULL"),
        1
    );
    assert_eq!(count("SELECT count(*) FROM psf_guard_director_plan"), 2);
    assert_eq!(
        actions(&preview("again").await, "plan"),
        ["unchanged", "unchanged"]
    );

    // A contribution made anew (a rig dropped and added back) takes its old
    // plans back, frames and all, instead of doubling them.
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let revision = draft.revision;
        draft.contributions[0].id = Uuid::new_v4();
        store.save_plan_draft(&draft, revision).unwrap();
    }
    let data = preview("remade").await;
    assert_eq!(actions(&data, "plan"), ["unchanged", "unchanged"], "{data}");
}

/// A linked project with more targets than the plan frames on this rig is
/// left to Target Scheduler: taking it over would plan some targets and not
/// others while rewriting its exposure plans.
#[tokio::test]
async fn a_linked_project_with_more_targets_than_panels_is_left_to_target_scheduler() {
    let a = activated().await;
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Three galaxies', '', 1, 1, 0, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    for (name, ra, dec) in [
        ("M 31", 0.7123, 41.27),
        ("M 33", 1.5642, 30.66),
        ("M 101", 14.0535, 54.35),
    ] {
        a.db.execute(
            "INSERT INTO target (name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
             VALUES (?1, 1, ?2, ?3, 2, 0.0, 100, 1, ?4)",
            rusqlite::params![name, ra, dec, Uuid::new_v4().to_string()],
        )
        .unwrap();
    }
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
                catalog_id: catalog,
                source_project_guid: source,
                source_profile_id: "profile-a".into(),
                project_id: a.project,
                rig_id: a.rig,
            })
            .unwrap();
    }
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let rig = &preview["data"]["rigs"][0];
    assert_eq!(rig["changes"].as_array().unwrap().len(), 0, "{rig}");
    assert!(
        rig["warnings"].as_array().unwrap().iter().any(|w| w
            .as_str()
            .unwrap()
            .contains("Three galaxies has 3 targets in Target Scheduler")),
        "{rig}"
    );
}

#[tokio::test]
async fn activation_takes_over_the_linked_projects_existing_targets_instead_of_doubling_them() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    // The source project, as imported: one profile, two hand-made targets,
    // one named like the first panel and one sitting where the second
    // panel will land, under a name of its own, plus a stranger.
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Heart by hand', '', 1, 1, 0, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    let places = heart_places();
    assert_eq!(places.len(), 2);
    a.db.execute(
        "INSERT INTO target (name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES ('IC 1805 r1c1', 1, 0.0, 0.0, 2, 0.0, 100, 1, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO target (name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES ('Lower half', 1, ?1, ?2, 2, ?3, 100, 1, ?4)",
        rusqlite::params![
            places[1].0,
            places[1].1,
            places[1].2,
            Uuid::new_v4().to_string()
        ],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (2, 'profile-a', 'Somewhere else', '', 1, 1, 0, 0, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO target (name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES ('IC 1805 r2c1', 1, 0.0, 0.0, 2, 0.0, 100, 2, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    // Link the source project to the plan, as adoption from the database does.
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
                catalog_id: catalog,
                source_project_guid: source,
                source_profile_id: "profile-a".into(),
                project_id: a.project,
                rig_id: a.rig,
            })
            .unwrap();
    }

    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let data = &preview["data"];
    assert_eq!(actions(data, "project"), ["update"]);
    // Both are taken over: the named target moves to its panel, and the one
    // already in place needs no write, so it reads unchanged.
    assert_eq!(actions(data, "target"), ["adopt", "unchanged"], "{data}");
    let details: Vec<&str> = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "target")
        .map(|change| change["detail"].as_str().unwrap())
        .collect();
    assert!(details[0].contains("moving it to"), "{details:?}");
    assert!(
        details[1].starts_with("already in Target Scheduler at"),
        "{details:?}"
    );
    let digest = data["preview_digest"].as_str().unwrap().to_owned();
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": digest}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(
        count("SELECT count(*) FROM target WHERE projectid=1"),
        2,
        "no twin targets"
    );
    assert_eq!(
        count("SELECT count(*) FROM target"),
        3,
        "the other project is untouched"
    );
    assert_eq!(
        count(&format!(
            "SELECT count(*) FROM target WHERE name='Lower half' AND abs(rotation - {}) < 1e-6",
            places[1].2
        )),
        1
    );
    assert_eq!(
        count(&format!(
            "SELECT count(*) FROM target WHERE name='IC 1805 r1c1' AND projectid=1 AND abs(rotation - {}) < 1e-6 AND ra>2.0",
            places[0].2
        )),
        1,
        "named target moved"
    );
    assert_eq!(
        count("SELECT count(*) FROM target WHERE projectid=2 AND ra=0.0"),
        1,
        "the stranger keeps its place"
    );
    assert_eq!(count("SELECT count(*) FROM psf_guard_director_target"), 2);
    assert_eq!(count("SELECT count(*) FROM exposureplan"), 2);

    // Activating again changes nothing.
    let (_, again) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(
        actions(&again["data"], "target"),
        ["unchanged", "unchanged"]
    );
}

/// A single-panel plan takes over the project's only target whatever it is called.
#[tokio::test]
async fn a_single_panel_plan_takes_over_the_projects_only_target_by_any_name() {
    let a = activated().await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            columns: 1,
            overlap_percent: 20,
        });
        let revision = framing.revision;
        store.save_framing_draft(&framing, revision).unwrap();
    }
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Heart by hand', '', 1, 1, 0, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO target (name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES ('My heart', 1, 1.0, 1.0, 2, 0.0, 100, 1, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    a.f.state
        .director
        .as_ref()
        .unwrap()
        .writer
        .lock()
        .unwrap()
        .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
            catalog_id: catalog,
            source_project_guid: source,
            source_profile_id: "profile-a".into(),
            project_id: a.project,
            rig_id: a.rig,
        })
        .unwrap();
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(actions(&preview["data"], "target"), ["adopt"], "{preview}");
    let digest = preview["data"]["preview_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": digest}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM target"), 1);
    assert_eq!(count("SELECT count(*) FROM target WHERE name='My heart' AND rotation=15.0 AND abs(ra - 38.2/15.0) < 1e-6 AND abs(dec - 61.45) < 1e-6"), 1);
}

/// A contribution bound to a library template, one the rig database has never
/// seen, gets that template written into the database under the library's own
/// GUID, and a second activation finds it again instead of making another.
#[tokio::test]
async fn a_library_template_is_written_into_the_rig_database_under_its_own_guid() {
    let a = activated().await;
    let library = Uuid::new_v4();
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        plan.contributions[0].template = TemplateChoice {
            template_guid: Some(library),
            template_id: None,
            name: "Ha 600 library".into(),
            moon: Some(psf_guard_director_core::moon::MoonPolicy {
                enabled: true,
                separation_degrees: 80.0,
                width_days: 9.0,
                relax_degrees_per_degree: 2.0,
                moon_down: true,
                ..Default::default()
            }),
            dither_every: Some(5),
            moonlight_limit: None,
            filter_name: "Ha".into(),
            gain: Some(200),
            offset: Some(50),
            bin: Some(2),
            readout_mode: None,
        };
        plan.contributions[0].exposure_seconds = 600.0;
        let revision = plan.revision;
        store.save_plan_draft(&plan, revision).unwrap();
    }
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    for iteration in 0..4 {
        if iteration == 2 {
            let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
            let mut plan = store.plan_draft(a.project).unwrap().unwrap();
            plan.contributions[0]
                .template
                .moon
                .as_mut()
                .unwrap()
                .separation_degrees = 90.0;
            let revision = plan.revision;
            store.save_plan_draft(&plan, revision).unwrap();
        }
        let (status, preview) = call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/activation/preview", a.project),
            json!({}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let digest = preview["data"]["preview_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        let (status, applied) = call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/activation/apply", a.project),
            json!({"preview_digest": digest}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{applied}");
        assert_eq!(
            count("SELECT count(*) FROM exposuretemplate"),
            if iteration < 2 { 2 } else { 3 },
            "changed Moon settings clone a shared template once"
        );
        assert_eq!(count(&format!("SELECT count(*) FROM exposuretemplate WHERE guid='{library}' AND name='Ha 600 library' AND filtername='Ha' AND gain=200 AND offset=50 AND bin=2 AND profileId='profile-a'")), 1);
        assert_eq!(count(&format!("SELECT count(*) FROM exposuretemplate WHERE guid='{library}' AND moonavoidanceenabled=1 AND moonavoidanceseparation=80 AND moonavoidancewidth=9 AND moonrelaxscale=2 AND moondownenabled=1 AND ditherevery=5")), 1);
        let separation = if iteration < 2 { 80 } else { 90 };
        assert_eq!(count(&format!("SELECT count(*) FROM exposureplan WHERE exposure=600.0 AND exposureTemplateId IN (SELECT Id FROM exposuretemplate WHERE moonavoidanceseparation={separation})")), 2);
    }

    // A different dither interval is a different template: Hα every frame
    // gets a row of its own. Left unset, the choice takes the first row
    // with the other settings, whatever its interval.
    for (dither, plan_dither) in [(Some(1), 1), (None, 5)] {
        {
            let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
            let mut plan = store.plan_draft(a.project).unwrap().unwrap();
            plan.contributions[0].template.dither_every = dither;
            let revision = plan.revision;
            store.save_plan_draft(&plan, revision).unwrap();
        }
        let (status, preview) = call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/activation/preview", a.project),
            json!({}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let (status, applied) = call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/activation/apply", a.project),
            json!({"preview_digest": preview["data"]["preview_digest"]}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{applied}");
        assert_eq!(count("SELECT count(*) FROM exposuretemplate"), 4);
        assert_eq!(count("SELECT count(*) FROM exposuretemplate WHERE ditherevery=1 AND moonavoidanceseparation=90"), 1);
        assert_eq!(count(&format!("SELECT count(*) FROM exposureplan WHERE exposure=600.0 AND exposureTemplateId IN (SELECT Id FROM exposuretemplate WHERE ditherevery={plan_dither})")), 2);
    }
}

/// A rig framed on its own shoots its own grid at its own angle over the same
/// target; the shared framing's coverage check leaves it alone.
#[tokio::test]
async fn a_rig_framed_on_its_own_gets_its_own_panels_and_angle() {
    let a = activated().await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        framing.rig_framings = vec![psf_guard_director_meta::framing::RigFraming {
            rig_id: a.rig,
            // Its own center, a degree east of the shared one.
            center: Some(IcrsPosition {
                ra_degrees: 39.2,
                dec_degrees: 61.45,
            }),
            position_angle_degrees: Some(90.0),
            layout: Layout::grid(Mosaic {
                rows: 1,
                columns: 3,
                overlap_percent: 10,
            }),
            panel: Some(PanelSize {
                width_degrees: 1.0,
                height_degrees: 0.8,
            }),
        }];
        let revision = framing.revision;
        store.save_framing_draft(&framing, revision).unwrap();
    }
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        actions(&preview["data"], "target"),
        ["create", "create", "create"],
        "{preview}"
    );
    assert_eq!(
        preview["data"]["rigs"][0]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w.as_str().unwrap().contains("No rig shoots"))
            .count(),
        0,
        "{preview}"
    );
    let digest = preview["data"]["preview_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": digest}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(count("SELECT count(*) FROM target WHERE rotation=90.0"), 3);
    assert_eq!(count("SELECT count(*) FROM target WHERE name IN ('IC 1805 r1c1','IC 1805 r1c2','IC 1805 r1c3')"), 3);
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE desired=72"),
        3
    );
    // The three panels lie along the camera's row, which at 90° runs north-south.
    let (min_dec, max_dec, spread_ra, mean_ra): (f64, f64, f64, f64) =
        a.db.query_row(
            "SELECT min(dec), max(dec), max(ra)-min(ra), avg(ra) FROM target",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert!(max_dec - min_dec > 1.5, "{min_dec} {max_dec}");
    assert!(spread_ra.abs() < 0.05, "{spread_ra}");
    // The row sits on the rig's own center, not the shared one.
    assert!((mean_ra - 39.2 / 15.0).abs() < 1e-3, "{mean_ra}");
}

/// Layout warnings read the shared framing and every rig's own as one cover
/// of the object: a rig's own panels may sit apart where the shared mosaic
/// fills the sky between them, and are said, under the rig's name, once
/// they leave sky uncovered.
#[tokio::test]
async fn a_separate_framings_gap_is_judged_against_every_framing_on_the_sky() {
    use psf_guard_director_core::framing::PanelPlacement;
    use psf_guard_director_meta::framing::RigFraming;
    let a = activated().await;
    let (other_rig, _other_db) = add_rig(&a.f, "rig-b").await;
    let name = {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        let revision = plan.revision;
        let mut second = plan.contributions[0].clone();
        second.id = Uuid::new_v4();
        second.rig_id = other_rig;
        plan.contributions.push(second);
        store.save_plan_draft(&plan, revision).unwrap();
        // Panels carry the rig's database name, as the plan shows it.
        "rig-b rig".to_string()
    };
    // Rig B's two small panels half a panel apart, either side of the
    // shared 2 × 1 mosaic's middle.
    let own = |center: Option<IcrsPosition>| RigFraming {
        rig_id: other_rig,
        center,
        position_angle_degrees: None,
        layout: Layout {
            min_overlap_percent: 20,
            name_pattern: None,
            panels: vec![
                PanelPlacement::at("r1c1", -0.75, 0.0),
                PanelPlacement::at("p2", 0.75, 0.0),
            ],
        },
        panel: Some(PanelSize {
            width_degrees: 1.0,
            height_degrees: 0.75,
        }),
    };
    let panel_warnings = || async {
        let (status, preview) = call(
            &a.f.app,
            "POST",
            &format!("/projects/{}/activation/preview", a.project),
            json!({}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let mut said: Vec<String> = preview["data"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .chain(
                preview["data"]["rigs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|rig| rig["warnings"].as_array().unwrap()),
            )
            .map(|w| w.as_str().unwrap().to_owned())
            .filter(|w| w.starts_with("Panels:") || w.contains("separate framing:"))
            .collect();
        said.sort();
        said
    };
    edit_framing(&a.f, a.project, |framing| {
        framing.rig_framings = vec![own(None)];
    });
    assert_eq!(panel_warnings().await, Vec::<String>::new());
    // Ten degrees north, nothing fills the sky between them.
    edit_framing(&a.f, a.project, |framing| {
        framing.rig_framings = vec![own(Some(IcrsPosition {
            ra_degrees: 38.2,
            dec_degrees: 71.45,
        }))];
    });
    assert_eq!(
        panel_warnings().await,
        vec![
            format!("Panels: {name} r1c1 and {name} p2 leave a gap of 50% of a panel."),
            // Far from the shared mosaic, its panels are a group apart too.
            format!(
                "Panels: the panels fall into 2 groups that do not overlap, starting at r1c1, {name} r1c1."
            ),
        ]
    );
    // Its own single panel on the shared mosaic's east edge, sharing 0.1°:
    // 10% of its 1° side, under the 20% the seam needs across rigs too.
    edit_framing(&a.f, a.project, |framing| {
        let mut beside = own(None);
        beside.layout.panels = vec![PanelPlacement::at("r1c1", 1.4, 0.0)];
        framing.rig_framings = vec![beside];
    });
    let said = panel_warnings().await;
    assert!(
        said.iter()
            .any(|w| w.ends_with(&format!("and {name} r1c1 overlap by only 10%."))),
        "{said:?}"
    );
    // On the shared 2 × 1 mosaic with a field of its own, rig B is told the
    // panels are not sized for it.
    {
        use psf_guard_director_core::optics::{Optics, Rotation};
        use psf_guard_director_meta::profile::{Reported, RigProfile, Source};
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut profile = store
            .rig_profile(other_rig)
            .unwrap()
            .unwrap_or_else(|| RigProfile::empty(other_rig, 1));
        let revision = profile.revision;
        profile.optics = Some(Reported {
            value: Optics {
                sensor_width_px: 6248,
                sensor_height_px: 4176,
                pixel_size_um: 3.76,
                focal_length_mm: 749.0,
                aperture_mm: Some(107.0),
                rotation: Rotation::Manual { angle_degrees: 0.0 },
            },
            source: Source::Manual {},
            reported_at_ms: 1,
        });
        store.save_rig_profile(&profile, revision).unwrap();
    }
    edit_framing(&a.f, a.project, |framing| {
        framing.rig_framings = vec![];
    });
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let differs: Vec<&str> = preview["data"]["rigs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|rig| rig["warnings"].as_array().unwrap())
        .filter_map(|w| w.as_str())
        .filter(|w| w.starts_with("Its field is"))
        .collect();
    assert_eq!(
        differs,
        ["Its field is 1.80° × 1.20°, but the shared panels are 2.00° × 1.50°. Give it its own framing, or size the shared mosaic to fit it."],
        "{preview}"
    );
    // With rig B off, its framing is not part of the cover.
    edit_framing(&a.f, a.project, |framing| {
        framing.rig_framings = vec![own(Some(IcrsPosition {
            ra_degrees: 38.2,
            dec_degrees: 71.45,
        }))];
    });
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        let revision = plan.revision;
        plan.contributions.retain(|c| c.rig_id != other_rig);
        store.save_plan_draft(&plan, revision).unwrap();
    }
    assert_eq!(panel_warnings().await, Vec::<String>::new());
}

#[tokio::test]
async fn activation_writes_the_plans_scheduling_limits_and_keeps_hand_edits_nobody_planned() {
    use psf_guard_director_core::priority::Scope;
    use psf_guard_director_meta::preferences::Settings;
    let a = activated().await;
    let preview_path = format!("/projects/{}/activation/preview", a.project);
    let apply_path = format!("/projects/{}/activation/apply", a.project);
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        // A default for every plan, a rig's own, and one plan's override.
        let mut global = Settings::empty(Scope::Global, store.instance_id());
        global.scheduling.minimum_altitude_degrees = Some(25.0);
        global.scheduling.meridian_window_minutes = Some(20);
        store.save_observing_settings(&global).unwrap();
        let mut rig = Settings::empty(Scope::Rig, a.rig);
        rig.scheduling.dither_every = Some(3);
        store.save_observing_settings(&rig).unwrap();
        let mut project = Settings::empty(Scope::Project, a.project);
        project.scheduling.minimum_altitude_degrees = Some(30.0);
        store.save_observing_settings(&project).unwrap();
    }
    let apply = || async {
        let (status, preview) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let digest = preview["data"]["preview_digest"]
            .as_str()
            .unwrap()
            .to_owned();
        let (status, applied) = call(
            &a.f.app,
            "POST",
            &apply_path,
            json!({"preview_digest": digest}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{applied}");
        preview
    };
    let limits = |report: &Value| {
        report["data"]["rigs"][0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|change| {
                change["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with("scheduling limits"))
            })
            .map(|change| {
                (
                    change["action"].as_str().unwrap().to_owned(),
                    change["detail"].as_str().unwrap().to_owned(),
                )
            })
    };
    let row = || {
        a.db.query_row(
            "SELECT minimumtime, minimumaltitude, meridianwindow, ditherevery, horizonoffset FROM project WHERE name='Heart Nebula'",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?, row.get::<_, f64>(4)?)),
        )
        .unwrap()
    };

    // A new project: the resolved limits, the project's override winning
    // over the global default, and Target Scheduler's default elsewhere.
    let first = apply().await;
    let (action, detail) = limits(&first).expect("the preview names the limits it sets");
    assert_eq!(action, "create");
    assert_eq!(
        detail,
        "minimum altitude 0° → 30°, meridian window off → 20 min, dither per template → every 3"
    );
    assert_eq!(row(), (30, 30.0, 20, 3, 0.0));

    // By hand in Target Scheduler: a planned limit and one nobody planned.
    a.db.execute(
        "UPDATE project SET minimumaltitude=10, horizonoffset=5 WHERE name='Heart Nebula'",
        [],
    )
    .unwrap();
    let again = apply().await;
    let (action, detail) = limits(&again).unwrap();
    assert_eq!(action, "update");
    assert_eq!(detail, "minimum altitude 10° → 30°");
    assert_eq!(
        row(),
        (30, 30.0, 20, 3, 5.0),
        "the horizon offset nobody planned stays"
    );

    // Nothing differs: no scheduling change at all.
    assert!(limits(&apply().await).is_none());
}

/// Ownership is by GUID, and a GUID minted here would exist only in this
/// copy of the rows. A row Director would take over without one refuses the
/// rig, writes nothing, and points at Fill in GUIDs; it is never doubled.
#[tokio::test]
async fn a_row_without_a_guid_refuses_the_rig_instead_of_minting_one() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Heart by hand', '', 1, 1, 1, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO target (Id, name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES (1, 'IC 1805 r1c1', 1, 0.0, 0.0, 2, 0.0, 100, 1, NULL)",
        [],
    )
    .unwrap();
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
                catalog_id: catalog,
                source_project_guid: source,
                source_profile_id: "profile-a".into(),
                project_id: a.project,
                rig_id: a.rig,
            })
            .unwrap();
    }
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let rig = &preview["data"]["rigs"][0];
    assert_eq!(rig["changes"].as_array().unwrap().len(), 0, "{rig}");
    assert!(
        rig["warnings"].as_array().unwrap().iter().any(|w| w
            .as_str()
            .unwrap()
            .starts_with("Target #1 IC 1805 r1c1 has no GUID yet. Fill in GUIDs")),
        "{rig}"
    );
    assert_eq!(count("SELECT count(*) FROM target"), 1, "no twin target");
    assert_eq!(
        count("SELECT count(*) FROM target WHERE guid IS NULL"),
        1,
        "no GUID minted"
    );
}

/// A contribution turned off turns its rows off in Target Scheduler, so the
/// scheduler stops taking them; its frames stay. A row already holding the
/// plan's values reads unchanged.
#[tokio::test]
async fn turning_a_contribution_off_turns_its_rows_off() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    // A second objective on the same rig, so the rig stays on.
    let oiii = Uuid::new_v4();
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let revision = draft.revision;
        let mut objective = draft.objectives[0].clone();
        objective.id = oiii;
        objective.bandpass_id = "oiii".into();
        draft.objectives.push(objective);
        let mut contribution = draft.contributions[0].clone();
        contribution.id = Uuid::new_v4();
        contribution.objective_id = oiii;
        contribution.exposure_seconds = 600.0;
        draft.contributions.push(contribution);
        store.save_plan_draft(&draft, revision).unwrap();
    }
    let activate = |label: &'static str| {
        let app = a.f.app.clone();
        let project = a.project;
        async move {
            let (status, preview) = call(
                &app,
                "POST",
                &format!("/projects/{project}/activation/preview"),
                json!({}),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{label}: {preview}");
            let (status, applied) = call(
                &app,
                "POST",
                &format!("/projects/{project}/activation/apply"),
                json!({"preview_digest": preview["data"]["preview_digest"]}),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{label}: {applied}");
            applied["data"].clone()
        }
    };
    activate("first").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE enabled=1"),
        4
    );
    // Done in Target Scheduler for a while: frames taken on the 600 s rows.
    a.db.execute("UPDATE exposureplan SET acquired=3 WHERE exposure=600", [])
        .unwrap();
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let revision = draft.revision;
        draft.contributions[1].enabled = false;
        store.save_plan_draft(&draft, revision).unwrap();
    }
    let data = activate("off").await;
    assert_eq!(
        actions(&data, "plan"),
        ["unchanged", "unchanged", "disable", "disable"],
        "{data}"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposure=600 AND enabled=0 AND acquired=3"),
        2
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposure=300 AND enabled=1"),
        2
    );
    // Once off, nothing more to say about them.
    let again = activate("again").await;
    assert_eq!(
        actions(&again, "plan"),
        ["unchanged", "unchanged"],
        "{again}"
    );
}

/// A rig whose every contribution is off has its Target Scheduler project
/// set Inactive, so the On switch reaches Target Scheduler; its rows stay as
/// they are. Turning it on again sets the project Active, but a project the
/// operator made Inactive stays theirs. A rig never given rows is not listed.
#[tokio::test]
async fn turning_a_rig_off_turns_its_rows_off() {
    let a = activated().await;
    let count = |db: &rusqlite::Connection, sql: &str| {
        db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap()
    };
    let (other_rig, other_db) = add_rig(&a.f, "rig-b").await;
    let set_rigs = |on: &[Uuid], off: &[Uuid]| {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let revision = draft.revision;
        let template = draft.contributions[0].clone();
        draft.contributions = on
            .iter()
            .map(|rig| (rig, true))
            .chain(off.iter().map(|rig| (rig, false)))
            .map(|(rig, enabled)| {
                let existing = draft
                    .contributions
                    .iter()
                    .find(|c| c.rig_id == *rig)
                    .cloned();
                let mut contribution = existing.unwrap_or_else(|| Contribution {
                    id: Uuid::new_v4(),
                    rig_id: *rig,
                    ..template.clone()
                });
                contribution.enabled = enabled;
                contribution
            })
            .collect();
        store.save_plan_draft(&draft, revision).unwrap();
    };
    let activate = |label: &'static str| {
        let app = a.f.app.clone();
        let project = a.project;
        async move {
            let (status, preview) = call(
                &app,
                "POST",
                &format!("/projects/{project}/activation/preview"),
                json!({}),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{label}: {preview}");
            let (status, applied) = call(
                &app,
                "POST",
                &format!("/projects/{project}/activation/apply"),
                json!({"preview_digest": preview["data"]["preview_digest"]}),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{label}: {applied}");
            applied["data"].clone()
        }
    };
    // The second rig is off and was never given rows: it is not listed.
    set_rigs(&[a.rig], &[other_rig]);
    let data = activate("one on").await;
    assert_eq!(data["rigs"].as_array().unwrap().len(), 1, "{data}");
    set_rigs(&[a.rig, other_rig], &[]);
    activate("both on").await;
    assert_eq!(
        count(
            &other_db,
            "SELECT count(*) FROM exposureplan WHERE enabled=1"
        ),
        2
    );
    set_rigs(&[a.rig], &[other_rig]);
    let data = activate("second off").await;
    let off = data["rigs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rig"]["id"] == other_rig.to_string())
        .unwrap_or_else(|| panic!("{data}"));
    let changes_of = |rig: &Value| -> Vec<String> {
        rig["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                format!(
                    "{} {}",
                    c["kind"].as_str().unwrap(),
                    c["action"].as_str().unwrap()
                )
            })
            .collect()
    };
    assert_eq!(changes_of(off), ["project disable"], "{off}");
    assert_eq!(off["applied"], true, "{off}");
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM project WHERE state=2"),
        1
    );
    assert_eq!(
        count(
            &other_db,
            "SELECT count(*) FROM exposureplan WHERE enabled=1"
        ),
        2,
        "its rows stay as they are"
    );
    assert_eq!(
        count(&a.db, "SELECT count(*) FROM project WHERE state=1"),
        1
    );
    {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let record = store.activation(a.project).unwrap().unwrap();
        assert_eq!(
            record.rigs.iter().map(|r| r.rig_id).collect::<Vec<_>>(),
            [a.rig]
        );
        assert_eq!(
            record
                .inactive_rigs
                .iter()
                .map(|r| r.rig_id)
                .collect::<Vec<_>>(),
            [other_rig]
        );
    }
    // Still off: nothing more to do, and the record still knows.
    let data = activate("still off").await;
    assert_eq!(data["rigs"].as_array().unwrap().len(), 1, "{data}");
    {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        assert_eq!(
            store
                .activation(a.project)
                .unwrap()
                .unwrap()
                .inactive_rigs
                .len(),
            1
        );
    }
    // On again: Active again.
    set_rigs(&[a.rig, other_rig], &[]);
    let data = activate("on again").await;
    let back = data["rigs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rig"]["id"] == other_rig.to_string())
        .unwrap();
    assert!(
        changes_of(back).contains(&"project update".to_string()),
        "{back}"
    );
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM project WHERE state=1"),
        1
    );
    // Made Inactive by hand in Target Scheduler, then the rig turned off and
    // on again: the operator's Inactive stands.
    other_db.execute("UPDATE project SET state=2", []).unwrap();
    set_rigs(&[a.rig], &[other_rig]);
    let data = activate("off over a hand-made inactive").await;
    assert_eq!(data["rigs"].as_array().unwrap().len(), 1, "{data}");
    set_rigs(&[a.rig, other_rig], &[]);
    activate("on over a hand-made inactive").await;
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM project WHERE state=2"),
        1
    );
}

/// Register another rig database and adopt it as its own rig.
/// The check runs an activation on a copy of the rig's planning tables: it
/// works while N.I.N.A. holds the database's write lock, writes nothing, and
/// after an apply finds nothing to change until the plan does.
#[tokio::test]
async fn the_check_runs_on_a_copy_and_finds_nothing_to_change_after_an_apply() {
    let a = activated().await;
    let check_path = format!("/projects/{}/activation/check", a.project);
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let (status, before) = call(&a.f.app, "GET", &check_path, Value::Null, None).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(actions(&before["data"], "project"), ["create"]);
    assert_eq!(count("SELECT count(*) FROM project"), 0);
    assert_eq!(
        count("SELECT count(*) FROM sqlite_master WHERE name LIKE 'psf_guard_director_%'"),
        0
    );

    activate_now(&a.f, a.project, "first").await;
    // N.I.N.A. is writing: a preview would wait for the lock; the check reads.
    let nina = Connection::open(a.f._dir.path().join("rig.sqlite")).unwrap();
    nina.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (status, after) = call(&a.f.app, "GET", &check_path, Value::Null, None).await;
    nina.execute_batch("ROLLBACK").unwrap();
    assert_eq!(status, StatusCode::OK, "{after}");
    let changes = after["data"]["rigs"][0]["changes"].as_array().unwrap();
    assert!(!changes.is_empty(), "{after}");
    assert!(
        changes
            .iter()
            .all(|c| c["action"] == "unchanged" || c["action"] == "keep"),
        "{after}"
    );

    edit_plan(&a.f, a.project, |plan| {
        plan.objectives[0].goal = Goal::Frames { value: 99 };
    });
    let (status, edited) = call(&a.f.app, "GET", &check_path, Value::Null, None).await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert!(
        actions(&edited["data"], "plan")
            .iter()
            .any(|action| action == "update"),
        "{edited}"
    );
}

/// The saved plan revision, for comparing with the activation record.
fn plan_revision(f: &Fixture, project: Uuid) -> u64 {
    let store = f.state.director.as_ref().unwrap().writer.lock().unwrap();
    store.plan_draft(project).unwrap().unwrap().revision
}

/// The activation record's plan revision.
async fn recorded_plan_revision(f: &Fixture, project: Uuid) -> u64 {
    let (status, last) = call(
        &f.app,
        "GET",
        &format!("/projects/{project}/activation"),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{last}");
    last["data"]["activation"]["plan_revision"]
        .as_u64()
        .unwrap()
}

/// Each plan row the report would change, as "action name | detail".
pub(super) fn plan_writes(data: &Value) -> Vec<String> {
    data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "plan" && c["action"] != "unchanged" && c["action"] != "keep")
        .map(|c| {
            format!(
                "{} {} | {}",
                c["action"].as_str().unwrap(),
                c["name"].as_str().unwrap(),
                c["detail"].as_str().unwrap()
            )
        })
        .collect()
}

/// SNR G132 on ultracat131: G moved from a 120 s template to a 300 s one
/// before the first activation, and that activation, older than the rule
/// that turns off a plan another length replaced, left the G_120 plan on
/// beside the new one. The record had the saved plan, so the page never
/// asked again. The check reads the rows, not the record: it lists the plan
/// to turn off, as the preview does, and lists nothing once that is applied.
#[tokio::test]
async fn the_check_lists_a_replaced_plan_left_on_under_an_up_to_date_record() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    activate_now(&a.f, a.project, "first").await;
    // What the older activation left: the 120 s plan it never owned, on a
    // template with the same settings, at that template's default length.
    a.db.execute(
        "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES (2, 'profile-a', 'Ha 120', 'Ha', 100, 30, 1, -1, 0, 0, 60, 7, 0, 120, 0, 5, -15, 0, -1, 0, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, enabled, guid)
         SELECT 34, 'profile-a', -1, 120, 2, 2, Id, 2, 1, 'aaaaaaaa-0000-4000-8000-000000000034' FROM target WHERE name='IC 1805 r1c1'",
        [],
    )
    .unwrap();
    // By revisions nothing is due: the record has the saved plan.
    assert_eq!(
        recorded_plan_revision(&a.f, a.project).await,
        plan_revision(&a.f, a.project)
    );
    let replaced = "disable IC 1805 r1c1 · Ha 120 · 120 s | plan #34 (2 of 120 frames taken), replaced by IC 1805 r1c1 · Ha 300 · 300 s";
    let checked = check_now(&a.f, a.project).await;
    assert_eq!(plan_writes(&checked), [replaced], "{checked}");
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(plan_writes(&preview["data"]), [replaced], "{preview}");

    activate_now(&a.f, a.project, "again").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=34 AND enabled=0 AND desired=120 AND acquired=2"),
        1,
        "turned off, frames kept"
    );
    let after = check_now(&a.f, a.project).await;
    assert!(plan_writes(&after).is_empty(), "{after}");
    assert_eq!(actions(&after, "project"), ["unchanged"], "{after}");
}

/// Opening a plan runs the check, and opening its activation dialog runs a
/// preview, so neither may queue for the turn at the rig databases that
/// discovery, adoption and activations take: both answer while that turn
/// is held, and an apply, which writes, still waits.
#[tokio::test]
async fn the_check_and_the_preview_answer_while_another_job_holds_the_rig_databases() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    let turn =
        a.f.state
            .director
            .as_ref()
            .unwrap()
            .discovery_admission
            .clone()
            .acquire_owned()
            .await
            .unwrap();
    let checked = check_now(&a.f, a.project).await;
    assert!(plan_writes(&checked).is_empty(), "{checked}");
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{applied}");
    drop(turn);
    activate_now(&a.f, a.project, "after the turn").await;
}

/// Activate reconciles: it runs the preview again on the rig database itself,
/// under its write lock, and writes only when that reaches the digest the
/// preview on the copy showed. A row N.I.N.A. changed after the preview
/// read its copy refuses the activation with what Apply found, nothing written,
/// and the next preview reaches the same digest, so the activation goes through.
#[tokio::test]
async fn activate_refuses_with_what_it_found_when_a_rig_changed_after_the_preview() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    edit_plan(&a.f, a.project, |plan| {
        plan.objectives[0].goal = Goal::Frames { value: 99 };
    });
    let preview_path = format!("/projects/{}/activation/preview", a.project);
    let apply_path = format!("/projects/{}/activation/apply", a.project);
    let (status, preview) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    a.db.execute("UPDATE exposureplan SET desired = 5", [])
        .unwrap();
    let desired = || {
        a.db.query_row(
            "SELECT group_concat(desired) FROM exposureplan",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    let (status, refused) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["success"], false);
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("nothing was activated"),
        "{refused}"
    );
    assert_eq!(refused["data"]["applied"], false);
    assert_ne!(
        refused["data"]["preview_digest"],
        preview["data"]["preview_digest"]
    );
    assert!(
        plan_writes(&refused["data"])
            .iter()
            .any(|line| line.contains("desired 5 →")),
        "{refused}"
    );
    assert_eq!(desired(), "5,5", "nothing written");
    let (status, again) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(
        again["data"]["preview_digest"],
        refused["data"]["preview_digest"]
    );
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &apply_path,
        json!({"preview_digest": again["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_ne!(desired(), "5,5");
}

/// The activation dialog previews by itself, so a preview runs on a copy of the
/// rig's planning tables: it answers while N.I.N.A. holds the database's
/// write lock and writes nothing. Its digest is the one Apply reaches on
/// the database itself, so the activation goes through once the lock is gone.
#[tokio::test]
async fn a_preview_reads_a_copy_and_its_digest_applies_on_the_database() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let preview_path = format!("/projects/{}/activation/preview", a.project);
    let nina = Connection::open(a.f._dir.path().join("rig.sqlite")).unwrap();
    nina.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let (status, preview) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    nina.execute_batch("ROLLBACK").unwrap();
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "the preview waited for the lock"
    );
    assert!(
        preview["data"]["rigs"][0]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| !w.as_str().unwrap().contains("locked")),
        "{preview}"
    );
    assert_eq!(actions(&preview["data"], "project"), ["create"]);
    assert_eq!(count("SELECT count(*) FROM project"), 0);
    assert_eq!(
        count("SELECT count(*) FROM sqlite_master WHERE name LIKE 'psf_guard_director_%'"),
        0
    );
    // The check, on the same copy, agrees.
    assert_eq!(
        check_now(&a.f, a.project).await["preview_digest"],
        preview["data"]["preview_digest"]
    );
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(count("SELECT count(*) FROM project"), 1);
    // After the activation, a preview of the same plan on the copy is what the
    // database now holds.
    let (_, again) = call(&a.f.app, "POST", &preview_path, json!({}), None).await;
    assert!(plan_writes(&again["data"]).is_empty(), "{again}");
}

/// A plan activation owns follows its objective to another length in place,
/// whether the template changes (the editor then takes the template's
/// default length) or only the exposure, and the check says what changes.
/// A template's default changed in N.I.N.A. under a row left at that
/// default is a change too, though the record has the saved plan.
#[tokio::test]
async fn an_owned_plan_moved_to_another_length_is_updated_in_place_and_the_check_says_why() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    a.db.execute(
        "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES (2, 'profile-a', 'Ha 120', 'Ha', 100, 30, 1, -1, 0, 0, 60, 7, 0, 120, 0, 5, -15, 0, -1, 0, '7a7a7a7a-2222-4222-8222-222222222222')",
        [],
    )
    .unwrap();
    let to_template = |plan: &mut PlanDraft, id: i64, guid: &str, name: &str, exposure: f64| {
        let contribution = &mut plan.contributions[0];
        contribution.template.template_id = Some(id);
        contribution.template.template_guid = Some(Uuid::parse_str(guid).unwrap());
        contribution.template.name = name.into();
        contribution.exposure_seconds = exposure;
        contribution.goal = Some(Goal::Frames { value: 40 });
    };
    edit_plan(&a.f, a.project, |plan| {
        to_template(
            plan,
            2,
            "7a7a7a7a-2222-4222-8222-222222222222",
            "Ha 120",
            120.0,
        );
    });
    activate_now(&a.f, a.project, "at 120 s").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposureTemplateId=2 AND exposure=120"),
        2
    );
    a.db.execute("UPDATE exposureplan SET acquired=7, accepted=6", [])
        .unwrap();

    // The template moves to the 300 s one, at its default length.
    edit_plan(&a.f, a.project, |plan| {
        to_template(
            plan,
            1,
            "7a7a7a7a-1111-4111-8111-111111111111",
            "Ha 300",
            300.0,
        );
    });
    let checked = check_now(&a.f, a.project).await;
    assert_eq!(
        plan_writes(&checked),
        [
            "update IC 1805 r1c1 · Ha 300 · 300 s | 40 frames, template #1 Ha 300; exposure 120 s → 300 s, template #2 Ha 120 → #1 Ha 300",
            "update IC 1805 r2c1 · Ha 300 · 300 s | 40 frames, template #1 Ha 300; exposure 120 s → 300 s, template #2 Ha 120 → #1 Ha 300",
        ],
        "{checked}"
    );
    activate_now(&a.f, a.project, "at 300 s").await;
    assert_eq!(count("SELECT count(*) FROM exposureplan"), 2, "no twins");
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposureTemplateId=1 AND exposure=300 AND acquired=7 AND accepted=6 AND enabled=1"),
        2
    );

    // Only the exposure changes, on the same template.
    edit_plan(&a.f, a.project, |plan| {
        plan.contributions[0].exposure_seconds = 600.0;
    });
    let checked = check_now(&a.f, a.project).await;
    assert_eq!(
        plan_writes(&checked)
            .iter()
            .map(|line| line.split(" | ").nth(1).unwrap().to_owned())
            .collect::<Vec<_>>(),
        ["40 frames, template #1 Ha 300; exposure 300 s → 600 s"; 2],
        "{checked}"
    );
    activate_now(&a.f, a.project, "at 600 s").await;
    assert!(plan_writes(&check_now(&a.f, a.project).await).is_empty());

    // N.I.N.A. leaves the rows at the template's length and changes that
    // length: the record still has the saved plan, and the rows differ.
    a.db.execute_batch(
        "UPDATE exposureplan SET exposure=-1; UPDATE exposuretemplate SET defaultexposure=300 WHERE Id=1;",
    )
    .unwrap();
    assert_eq!(
        recorded_plan_revision(&a.f, a.project).await,
        plan_revision(&a.f, a.project)
    );
    let checked = check_now(&a.f, a.project).await;
    assert_eq!(plan_writes(&checked).len(), 2, "{checked}");
    assert!(
        plan_writes(&checked)
            .iter()
            .all(|line| line.ends_with("exposure 300 s → 600 s")),
        "{checked}"
    );
}

/// Rows that already match the plan but carry none of Director's own tables,
/// the way the Sync plugin copies a Target Scheduler project or a plan taken
/// in from one finds it: the check reads every row unchanged, so the page
/// does not ask for an activation that would change nothing there.
#[tokio::test]
async fn matching_rows_without_directors_tables_read_unchanged() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    // Target Scheduler's own rows leave the length to the template (-1),
    // whose default is the plan's 300 s.
    a.db.execute_batch(
        "DROP TABLE psf_guard_director_project;
         DROP TABLE psf_guard_director_target;
         DROP TABLE psf_guard_director_plan;
         UPDATE exposureplan SET exposure=-1;",
    )
    .unwrap();
    let check = || {
        let app = a.f.app.clone();
        let project = a.project;
        async move {
            let (status, checked) = call(
                &app,
                "GET",
                &format!("/projects/{project}/activation/check"),
                Value::Null,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{checked}");
            checked["data"].clone()
        }
    };
    let data = check().await;
    assert_eq!(actions(&data, "project"), ["unchanged"], "{data}");
    assert_eq!(
        actions(&data, "target"),
        ["unchanged", "unchanged"],
        "{data}"
    );
    assert_eq!(actions(&data, "plan"), ["unchanged", "unchanged"], "{data}");
    let detail = data["rigs"][0]["changes"][0]["detail"].as_str().unwrap();
    assert!(
        detail.starts_with("already in Target Scheduler"),
        "{detail}"
    );
    // Taking the rows over writes nothing into them, and leaves nothing for
    // the next check.
    activate_now(&a.f, a.project, "taken over").await;
    let defaulted: i64 =
        a.db.query_row(
            "SELECT count(*) FROM exposureplan WHERE exposure=-1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(defaulted, 2);
    let again = check().await;
    assert_eq!(
        actions(&again, "plan"),
        ["unchanged", "unchanged"],
        "{again}"
    );
    // A Draft would still go Active, so that one is a change.
    a.db.execute_batch(
        "DROP TABLE psf_guard_director_project;
         UPDATE project SET state=0;",
    )
    .unwrap();
    let draft = check().await;
    assert_eq!(actions(&draft, "project"), ["update"], "{draft}");
}

/// Take a rig's Target Scheduler values under the revisions now saved.
pub(super) async fn take_values(f: &Fixture, project: Uuid, rig: Uuid) -> (StatusCode, Value) {
    let (plan, framing) = {
        let store = f.state.director.as_ref().unwrap().writer.lock().unwrap();
        (
            store.plan_draft(project).unwrap().map_or(0, |p| p.revision),
            store
                .framing_draft(project)
                .unwrap()
                .map_or(0, |f| f.revision),
        )
    };
    call(
        &f.app,
        "POST",
        &format!("/projects/{project}/plan/take-target-scheduler"),
        json!({"rig_id": rig, "plan_revision": plan, "framing_revision": framing}),
        None,
    )
    .await
}

pub(super) async fn check_now(f: &Fixture, project: Uuid) -> Value {
    let (status, checked) = call(
        &f.app,
        "GET",
        &format!("/projects/{project}/activation/check"),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    checked["data"].clone()
}

/// A desired count raised in N.I.N.A. after an activation can be taken into
/// the plan instead of being overwritten: it becomes the band's goal, the
/// layout stays where it is, and the check then finds nothing to change.
#[tokio::test]
async fn a_rigs_target_scheduler_values_can_be_taken_into_the_plan() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    let framing_before = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.framing_draft(a.project).unwrap().unwrap()
    };
    a.db.execute("UPDATE exposureplan SET desired=90", [])
        .unwrap();
    let behind = check_now(&a.f, a.project).await;
    assert!(
        actions(&behind, "plan")
            .iter()
            .all(|action| action == "update"),
        "{behind}"
    );

    // Revisions the person did not see are refused.
    let (status, stale) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/plan/take-target-scheduler", a.project),
        json!({"rig_id": a.rig, "plan_revision": 99, "framing_revision": framing_before.revision}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");

    let (status, taken) = take_values(&a.f, a.project, a.rig).await;
    assert_eq!(status, StatusCode::OK, "{taken}");
    assert_eq!(taken["data"]["taken"], json!(["Ha: 90 frames"]), "{taken}");
    assert_eq!(taken["data"]["framing_revision"], framing_before.revision);
    let store_plan = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.plan_draft(a.project).unwrap().unwrap()
    };
    assert_eq!(store_plan.objectives[0].goal, Goal::Frames { value: 90 });
    let after = check_now(&a.f, a.project).await;
    assert_eq!(
        actions(&after, "plan"),
        ["unchanged", "unchanged"],
        "{after}"
    );
}

/// Where another rig shoots the same band, the frames become this rig's own
/// goal; the band's goal and the other rig stay as planned.
#[tokio::test]
async fn a_shared_band_takes_the_rigs_frames_as_its_own_goal() {
    let a = activated().await;
    let (other_rig, _other_db) = add_rig(&a.f, "rig-b").await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let revision = draft.revision;
        let mine = draft.contributions[0].clone();
        draft.contributions.push(Contribution {
            id: Uuid::new_v4(),
            rig_id: other_rig,
            ..mine
        });
        store.save_plan_draft(&draft, revision).unwrap();
    }
    activate_now(&a.f, a.project, "both").await;
    let goal_before = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.plan_draft(a.project).unwrap().unwrap().objectives[0].goal
    };
    a.db.execute("UPDATE exposureplan SET desired=90", [])
        .unwrap();
    let (status, taken) = take_values(&a.f, a.project, a.rig).await;
    assert_eq!(status, StatusCode::OK, "{taken}");
    assert_eq!(
        taken["data"]["taken"],
        json!(["Ha: 90 frames on this rig"]),
        "{taken}"
    );
    let plan = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.plan_draft(a.project).unwrap().unwrap()
    };
    assert_eq!(plan.objectives[0].goal, goal_before);
    let mine = plan
        .contributions
        .iter()
        .find(|c| c.rig_id == a.rig)
        .unwrap();
    let theirs = plan
        .contributions
        .iter()
        .find(|c| c.rig_id == other_rig)
        .unwrap();
    assert_eq!(mine.goal, Some(Goal::Frames { value: 90 }));
    assert_eq!(theirs.goal, None);
    let after = check_now(&a.f, a.project).await;
    for rig in [a.rig, other_rig] {
        let changes = rig_changes(&after, rig);
        assert!(
            changes
                .iter()
                .all(|c| c.ends_with("unchanged") || c.ends_with("keep")),
            "{rig}: {changes:?}"
        );
    }
}

/// A target moved in Target Scheduler moves the plan's framing when only this
/// rig uses it; the check then finds the target where the plan has it. A
/// single panel can sit anywhere; a grid moved by hand is matched as near as
/// a grid allows, and an activation lines its targets up.
#[tokio::test]
async fn a_target_moved_in_target_scheduler_moves_the_framing() {
    let a = activated().await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        let revision = framing.revision;
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            columns: 1,
            overlap_percent: 20,
        });
        store.save_framing_draft(&framing, revision).unwrap();
    }
    activate_now(&a.f, a.project, "first").await;
    let before = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.framing_draft(a.project).unwrap().unwrap()
    };
    a.db.execute("UPDATE target SET dec=dec+0.5", []).unwrap();
    let (status, taken) = take_values(&a.f, a.project, a.rig).await;
    assert_eq!(status, StatusCode::OK, "{taken}");
    assert_eq!(
        taken["data"]["taken"],
        json!(["Framing: where Target Scheduler has it"]),
        "{taken}"
    );
    let after = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.framing_draft(a.project).unwrap().unwrap()
    };
    assert!(
        (after.center.dec_degrees - before.center.dec_degrees - 0.5).abs() < 1e-6,
        "{after:?}"
    );
    let checked = check_now(&a.f, a.project).await;
    assert_eq!(actions(&checked, "target"), ["unchanged"], "{checked}");
}

/// A second length of a band made in N.I.N.A. (Ha 30 s beside the plan's
/// Ha 300 s) is turned off by the next activation, and the preview says so.
/// Taking Target Scheduler's values brings it in as an objective of its
/// own, for unsaturated stars, so the check then finds nothing to change
/// and the activation keeps both.
#[tokio::test]
async fn a_second_length_made_in_nina_is_turned_off_unless_taken_into_the_plan() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        let revision = framing.revision;
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            columns: 1,
            overlap_percent: 20,
        });
        store.save_framing_draft(&framing, revision).unwrap();
    }
    activate_now(&a.f, a.project, "first").await;
    a.db.execute(
        "INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, enabled, guid)
         SELECT 30, 'profile-a', 30, 60, 4, 4, Id, 1, 1, 'aaaaaaaa-0000-4000-8000-000000000030' FROM target",
        [],
    )
    .unwrap();
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        plan_writes(&preview["data"]),
        ["disable IC 1805 · Ha 300 · 30 s | plan #30 (4 of 60 frames taken), replaced by IC 1805 · Ha 300 · 300 s"],
        "{preview}"
    );

    let (status, taken) = take_values(&a.f, a.project, a.rig).await;
    assert_eq!(status, StatusCode::OK, "{taken}");
    assert_eq!(
        taken["data"]["taken"],
        json!(["Ha 30 s: added, 60 frames with Ha 300"]),
        "{taken}"
    );
    let plan = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.plan_draft(a.project).unwrap().unwrap()
    };
    let mut parts: Vec<(String, String, f64)> = plan
        .objectives
        .iter()
        .map(|o| {
            let part = plan
                .contributions
                .iter()
                .find(|c| c.objective_id == o.id)
                .unwrap();
            (
                o.bandpass_id.clone(),
                o.purpose.clone(),
                part.exposure_seconds,
            )
        })
        .collect();
    parts.sort_by(|a, b| a.2.total_cmp(&b.2));
    assert_eq!(
        parts,
        [
            ("h_alpha".to_owned(), "unsaturated_stars".to_owned(), 30.0),
            ("h_alpha".to_owned(), "faint_detail".to_owned(), 300.0),
        ]
    );
    // Until an activation records the 30 s plan, it counts toward the
    // objective with its template and length, not the 300 s one's.
    let (status, progress) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{}/plan/progress", a.project),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{progress}");
    let by_purpose = |purpose: &str| {
        let objective = plan
            .objectives
            .iter()
            .find(|o| o.purpose == purpose)
            .unwrap()
            .id
            .to_string();
        progress["data"]["rigs"][0]["objectives"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["objective_id"] == objective)
            .unwrap()["frames"]
            .clone()
    };
    assert_eq!(by_purpose("unsaturated_stars")["desired"], 60, "{progress}");
    assert_eq!(by_purpose("unsaturated_stars")["acquired"], 4, "{progress}");
    assert_eq!(by_purpose("faint_detail")["desired"], 72, "{progress}");
    let checked = check_now(&a.f, a.project).await;
    assert!(plan_writes(&checked).is_empty(), "{checked}");
    assert_eq!(
        actions(&checked, "plan"),
        ["unchanged", "unchanged"],
        "{checked}"
    );
    activate_now(&a.f, a.project, "both lengths").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=30 AND enabled=1 AND exposure=30 AND acquired=4"),
        1
    );
    assert_eq!(count("SELECT count(*) FROM exposureplan"), 2, "no twins");
}

/// Add a second H-alpha objective shooting the same template at `exposure`,
/// with its own frames goal.
fn add_ha_objective(f: &Fixture, project: Uuid, rig: Uuid, exposure: f64, frames: u32) -> Uuid {
    let objective = Uuid::new_v4();
    edit_plan(f, project, |plan| {
        let template = plan.contributions[0].template.clone();
        plan.objectives.push(Objective {
            id: objective,
            bandpass_id: "h_alpha".into(),
            purpose: "unsaturated_stars".into(),
            goal: Goal::Frames { value: frames },
            priority: 1,
        });
        plan.contributions.push(Contribution {
            id: Uuid::new_v4(),
            objective_id: objective,
            rig_id: rig,
            template,
            exposure_seconds: exposure,
            panel_ids: vec![],
            enabled: true,
            goal: None,
        });
    });
    objective
}

/// The plans the report says Target Scheduler shoots, as
/// "target · template · exposure s: desired, objectives".
fn shoots(data: &Value) -> Vec<String> {
    data["rigs"][0]["shoots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|shot| {
            format!(
                "{} · {} · {} s: {}, {} objective{}{}",
                shot["target"].as_str().unwrap(),
                shot["template"].as_str().unwrap(),
                shot["exposure_seconds"],
                shot["desired"],
                shot["objectives"].as_array().unwrap().len(),
                if shot["objectives"].as_array().unwrap().len() == 1 {
                    ""
                } else {
                    "s"
                },
                if shot["turned_on"] == true {
                    ", turned on"
                } else {
                    ""
                }
            )
        })
        .collect()
}

/// Two objectives that come to the same exposure plan (the same target,
/// template settings and length) share one Target Scheduler plan asking for
/// the sum of their frames. Progress shows it under each, marked shared,
/// and counts it once in the rig's total; the program serves it once.
#[tokio::test]
async fn identical_rows_share_one_plan_asking_for_their_frames_summed() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let stars = add_ha_objective(&a.f, a.project, a.rig, 300.0, 30);
    let applied = activate_now(&a.f, a.project, "summed").await;
    // Six hours of 300 s frames is 72, plus 30.
    assert_eq!(
        shoots(&applied),
        [
            "IC 1805 r1c1 · Ha 300 · 300.0 s: 102, 2 objectives",
            "IC 1805 r2c1 · Ha 300 · 300.0 s: 102, 2 objectives",
        ],
        "{applied}"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan"),
        2,
        "one plan per panel"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE desired=102 AND enabled=1"),
        2
    );
    let (_, last) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{}/activation", a.project),
        Value::Null,
        None,
    )
    .await;
    let recorded = last["data"]["activation"]["rigs"][0]["plans"]
        .as_array()
        .unwrap();
    assert_eq!(recorded.len(), 4, "each objective is recorded on each plan");
    let checked = check_now(&a.f, a.project).await;
    assert!(plan_writes(&checked).is_empty(), "{checked}");
    assert_eq!(actions(&checked, "plan"), ["unchanged", "unchanged"]);

    a.db.execute("UPDATE exposureplan SET acquired=10, accepted=8", [])
        .unwrap();
    let (status, progress) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{}/plan/progress", a.project),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{progress}");
    let rig = &progress["data"]["rigs"][0];
    for (objective, other) in [(a.objective, stars), (stars, a.objective)] {
        let entry = rig["objectives"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["objective_id"] == objective.to_string())
            .unwrap();
        assert_eq!(entry["frames"]["desired"], 204, "{progress}");
        assert_eq!(entry["frames"]["accepted"], 16, "{progress}");
        assert_eq!(
            entry["shared_with"],
            json!([other.to_string()]),
            "{progress}"
        );
    }
    assert_eq!(rig["total"]["desired"], 204, "counted once: {progress}");
    assert_eq!(rig["total"]["accepted"], 16, "{progress}");
}

/// Any difference makes a plan of its own: the same template at another
/// length gives each objective its plan.
#[tokio::test]
async fn rows_at_another_length_get_their_own_plans() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    add_ha_objective(&a.f, a.project, a.rig, 30.0, 40);
    let applied = activate_now(&a.f, a.project, "two lengths").await;
    assert_eq!(
        shoots(&applied),
        [
            "IC 1805 r1c1 · Ha 300 · 300.0 s: 72, 1 objective",
            "IC 1805 r2c1 · Ha 300 · 300.0 s: 72, 1 objective",
            "IC 1805 r1c1 · Ha 300 · 30.0 s: 40, 1 objective",
            "IC 1805 r2c1 · Ha 300 · 30.0 s: 40, 1 objective",
        ],
        "{applied}"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposure=300 AND desired=72"),
        2
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposure=30 AND desired=40"),
        2
    );
}

/// The plan is the source of truth for what runs in the rig's project: a
/// plan made in N.I.N.A. on a filter the plan does not have is turned off,
/// frames kept, and the rig is not synced until it is; a plan the plan has
/// that was turned off in N.I.N.A. is turned back on.
#[tokio::test]
async fn activation_turns_off_what_the_plan_lacks_and_on_what_it_has() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    activate_now(&a.f, a.project, "first").await;
    let synced = check_now(&a.f, a.project).await;
    assert!(
        synced["rigs"][0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["action"] == "unchanged"),
        "synced: every row unchanged: {synced}"
    );

    // SII made in N.I.N.A.; the plan has no SII.
    a.db.execute_batch(
        "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES (5, 'profile-a', 'SII 300', 'SII', 100, 30, 1, -1, 0, 0, 60, 7, 0, 300, 0, 5, -15, 0, -1, 0, 'aaaaaaaa-0000-4000-8000-0000000000a5');
         INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, enabled, guid)
         SELECT 50, 'profile-a', 300, 20, 6, 5, Id, 5, 1, 'aaaaaaaa-0000-4000-8000-000000000050' FROM target WHERE name='IC 1805 r1c1';",
    )
    .unwrap();
    // And one of the plan's own plans turned off there.
    a.db.execute(
        "UPDATE exposureplan SET enabled=0 WHERE Id=(SELECT e.Id FROM exposureplan e JOIN target t ON t.Id=e.targetid WHERE t.name='IC 1805 r2c1' AND e.exposure=300 AND e.exposureTemplateId=1)",
        [],
    )
    .unwrap();
    let checked = check_now(&a.f, a.project).await;
    let writes = plan_writes(&checked);
    assert_eq!(writes.len(), 2, "{checked}");
    assert!(
        writes[0].starts_with("update IC 1805 r2c1 · Ha 300 · 300 s |")
            && writes[0].ends_with("turned on"),
        "{writes:?}"
    );
    assert_eq!(
        writes[1],
        "disable IC 1805 r1c1 · SII 300 · 300 s | plan #50 (6 of 20 frames taken), not in the plan"
    );
    assert_eq!(
        shoots(&checked),
        [
            "IC 1805 r1c1 · Ha 300 · 300.0 s: 72, 1 objective",
            "IC 1805 r2c1 · Ha 300 · 300.0 s: 72, 1 objective, turned on",
        ]
    );
    activate_now(&a.f, a.project, "back to the plan").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE Id=50 AND enabled=0 AND acquired=6 AND accepted=5 AND desired=20"),
        1,
        "turned off, frames and counts kept"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE enabled=1"),
        2
    );
    let after = check_now(&a.f, a.project).await;
    assert!(plan_writes(&after).is_empty(), "{after}");
}

/// A band turned off in Target Scheduler is turned off for that rig, and
/// what the plan has no place for is named, not taken.
#[tokio::test]
async fn a_band_off_in_target_scheduler_is_turned_off_and_a_draft_is_named() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    a.db.execute_batch("UPDATE exposureplan SET enabled=0; UPDATE project SET state=0;")
        .unwrap();
    let (status, taken) = take_values(&a.f, a.project, a.rig).await;
    assert_eq!(status, StatusCode::OK, "{taken}");
    assert_eq!(
        taken["data"]["taken"],
        json!(["Ha: off, as in Target Scheduler"]),
        "{taken}"
    );
    assert_eq!(
        taken["data"]["left"],
        json!(["Project: a Draft in Target Scheduler; an activation makes it Active"]),
        "{taken}"
    );
    let plan = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store.plan_draft(a.project).unwrap().unwrap()
    };
    assert!(!plan.contributions[0].enabled);
}

pub(super) async fn add_rig(f: &Fixture, slug: &str) -> (Uuid, rusqlite::Connection) {
    let path = f._dir.path().join(format!("{slug}.sqlite"));
    let db = psf_stacking::ts_schema::create_fresh_db(&path).unwrap();
    db.execute(
        "INSERT INTO exposuretemplate (profileId, name, filtername, gain, offset, bin, readoutmode, twilightlevel, moonavoidanceenabled,
            moonavoidanceseparation, moonavoidancewidth, maximumhumidity, defaultexposure, moonrelaxscale, moonrelaxmaxaltitude,
            moonrelaxminaltitude, moondownenabled, ditherevery, minutesOffset, guid)
         VALUES ('profile-b', 'Ha 300', 'Ha', 100, 30, 1, -1, 0, 0, 60, 7, 0, 300, 0, 5, -15, 0, -1, 0, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let context = crate::databases::database_context::DatabaseContext::new(
        slug.into(),
        format!("{slug} rig"),
        path.to_string_lossy().into(),
        crate::databases::database_context::DatabaseFolders::images(vec![f
            ._dir
            .path()
            .to_string_lossy()
            .into()]),
        f._dir.path().join(format!("cache-{slug}")),
    )
    .unwrap();
    f.state
        .databases
        .write()
        .unwrap()
        .insert(slug.into(), Arc::new(context));
    let catalog = Uuid::new_v4();
    let (status, reviewed) = call(
        &f.app,
        "POST",
        &format!("/catalogs/{slug}/rig/preview"),
        json!({"catalog_id": catalog}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reviewed}");
    let (status, applied) = call(&f.app, "POST", &format!("/catalogs/{slug}/rig/apply"),
        json!({"plan": {"catalog_id": catalog}, "preview_digest": reviewed["data"]["preview_digest"]}), None).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    (
        Uuid::parse_str(applied["data"]["binding"]["rig"]["id"].as_str().unwrap()).unwrap(),
        db,
    )
}

/// Activate the plan as it stands: preview, then apply with the digest.
async fn activate_now(f: &Fixture, project: Uuid, label: &str) -> Value {
    let (status, preview) = call(
        &f.app,
        "POST",
        &format!("/projects/{project}/activation/preview"),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{label}: {preview}");
    let (status, applied) = call(
        &f.app,
        "POST",
        &format!("/projects/{project}/activation/apply"),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{label}: {applied}");
    applied["data"].clone()
}

fn edit_plan(f: &Fixture, project: Uuid, edit: impl FnOnce(&mut PlanDraft)) {
    let mut store = f.state.director.as_ref().unwrap().writer.lock().unwrap();
    let mut draft = store.plan_draft(project).unwrap().unwrap();
    let revision = draft.revision;
    edit(&mut draft);
    store.save_plan_draft(&draft, revision).unwrap();
}

fn rig_changes(data: &Value, rig: Uuid) -> Vec<String> {
    data["rigs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["rig"]["id"] == rig.to_string())
        .map(|r| {
            r["changes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    format!(
                        "{} {}",
                        c["kind"].as_str().unwrap(),
                        c["action"].as_str().unwrap()
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The planning page's switch may drop a rig's contributions outright. A rig
/// the last activation gave rows and the plan no longer holds is off all the
/// same: its project goes Inactive. Added back, it takes its old plans back
/// rather than doubling them, and its project goes Active again.
#[tokio::test]
async fn a_rig_dropped_from_the_plan_goes_inactive_and_comes_back_without_twins() {
    let a = activated().await;
    let count = |db: &rusqlite::Connection, sql: &str| {
        db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap()
    };
    let (other_rig, other_db) = add_rig(&a.f, "rig-b").await;
    edit_plan(&a.f, a.project, |draft| {
        let mut second = draft.contributions[0].clone();
        second.id = Uuid::new_v4();
        second.rig_id = other_rig;
        draft.contributions.push(second);
    });
    activate_now(&a.f, a.project, "both").await;
    assert_eq!(
        count(
            &other_db,
            "SELECT count(*) FROM exposureplan WHERE enabled=1"
        ),
        2
    );
    other_db
        .execute("UPDATE exposureplan SET acquired=5, accepted=4", [])
        .unwrap();
    // Dropped the way the switch drops it.
    edit_plan(&a.f, a.project, |draft| {
        draft.contributions.retain(|c| c.rig_id != other_rig)
    });
    let data = activate_now(&a.f, a.project, "dropped").await;
    assert_eq!(rig_changes(&data, other_rig), ["project disable"], "{data}");
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM project WHERE state=2"),
        1
    );
    // Added back as a new contribution.
    edit_plan(&a.f, a.project, |draft| {
        let mut back = draft.contributions[0].clone();
        back.id = Uuid::new_v4();
        back.rig_id = other_rig;
        draft.contributions.push(back);
    });
    let data = activate_now(&a.f, a.project, "back").await;
    let back = rig_changes(&data, other_rig);
    assert!(back.contains(&"project update".to_string()), "{back:?}");
    assert!(
        !back.iter().any(|c| c == "plan create"),
        "no twins: {back:?}"
    );
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM project WHERE state=1"),
        1
    );
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM exposureplan"),
        2,
        "no twins"
    );
    assert_eq!(
        count(
            &other_db,
            "SELECT count(*) FROM exposureplan WHERE enabled=1 AND acquired=5 AND accepted=4"
        ),
        2,
        "frames kept"
    );
}

/// Work the plan no longer asks for is turned off and listed: an objective
/// removed, and a panel gone from the framing.
#[tokio::test]
async fn work_the_plan_no_longer_asks_for_is_turned_off() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let oiii = Uuid::new_v4();
    edit_plan(&a.f, a.project, |draft| {
        let mut objective = draft.objectives[0].clone();
        objective.id = oiii;
        objective.bandpass_id = "oiii".into();
        draft.objectives.push(objective);
        let mut contribution = draft.contributions[0].clone();
        contribution.id = Uuid::new_v4();
        contribution.objective_id = oiii;
        contribution.exposure_seconds = 600.0;
        draft.contributions.push(contribution);
    });
    activate_now(&a.f, a.project, "first").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE enabled=1"),
        4
    );
    // The OIII objective removed, with its contribution.
    edit_plan(&a.f, a.project, |draft| {
        draft.objectives.retain(|o| o.id != oiii);
        draft.contributions.retain(|c| c.objective_id != oiii);
    });
    let data = activate_now(&a.f, a.project, "objective removed").await;
    assert_eq!(
        actions(&data, "plan"),
        ["unchanged", "unchanged", "disable", "disable"],
        "{data}"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE exposure=600 AND enabled=0"),
        2
    );
    // One panel instead of two: r2c1's plan goes off; its target stays.
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        let revision = framing.revision;
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            ..framing.layout.as_grid().unwrap()
        });
        store.save_framing_draft(&framing, revision).unwrap();
    }
    let data = activate_now(&a.f, a.project, "panel removed").await;
    assert_eq!(
        actions(&data, "plan")
            .iter()
            .filter(|a| *a == "disable")
            .count(),
        1,
        "{data}"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE enabled=1"),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM target"),
        2,
        "targets are never deleted"
    );
}

/// A rig this activation cannot reach keeps its last record, so its rows
/// stay accounted for and turning it off later still reaches it.
#[tokio::test]
async fn a_rig_skipped_for_one_activation_keeps_its_record() {
    let a = activated().await;
    let count = |db: &rusqlite::Connection, sql: &str| {
        db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap()
    };
    let (other_rig, other_db) = add_rig(&a.f, "rig-b").await;
    edit_plan(&a.f, a.project, |draft| {
        let mut second = draft.contributions[0].clone();
        second.id = Uuid::new_v4();
        second.rig_id = other_rig;
        draft.contributions.push(second);
    });
    activate_now(&a.f, a.project, "both").await;
    // Its database is away for one activation.
    let away =
        a.f.state
            .databases
            .write()
            .unwrap()
            .remove("rig-b")
            .unwrap();
    activate_now(&a.f, a.project, "away").await;
    {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let record = store.activation(a.project).unwrap().unwrap();
        assert!(
            record.rigs.iter().any(|r| r.rig_id == other_rig),
            "kept in the record"
        );
    }
    a.f.state
        .databases
        .write()
        .unwrap()
        .insert("rig-b".into(), away);
    // Turned off once it is back: its project goes Inactive.
    edit_plan(&a.f, a.project, |draft| {
        draft.contributions.retain(|c| c.rig_id != other_rig)
    });
    activate_now(&a.f, a.project, "off").await;
    assert_eq!(
        count(&other_db, "SELECT count(*) FROM project WHERE state=2"),
        1
    );
}

/// A rig database that refuses the write skips that rig with a reason; the
/// other rigs are applied and recorded, and the refused rig keeps what the
/// last activation knew of it.
#[cfg(unix)]
#[tokio::test]
async fn a_rig_database_that_refuses_the_write_skips_only_that_rig() {
    use std::os::unix::fs::PermissionsExt;
    let a = activated().await;
    let (other_rig, other_db) = add_rig(&a.f, "rig-b").await;
    edit_plan(&a.f, a.project, |draft| {
        let mut second = draft.contributions[0].clone();
        second.id = Uuid::new_v4();
        second.rig_id = other_rig;
        draft.contributions.push(second);
    });
    activate_now(&a.f, a.project, "both").await;
    edit_plan(&a.f, a.project, |draft| {
        draft.contributions[0].exposure_seconds = 600.0
    });
    drop(other_db);
    // The server finds a catalog read-only when it opens it, as after a
    // restart with the file write-protected.
    drop(
        a.f.state
            .databases
            .write()
            .unwrap()
            .remove("rig-b")
            .unwrap(),
    );
    let path = a.f._dir.path().join("rig-b.sqlite");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    let reopened = crate::databases::database_context::DatabaseContext::new(
        "rig-b".into(),
        "rig-b rig".into(),
        path.to_string_lossy().into(),
        crate::databases::database_context::DatabaseFolders::images(vec![a
            .f
            ._dir
            .path()
            .to_string_lossy()
            .into()]),
        a.f._dir.path().join("cache-rig-b"),
    )
    .unwrap();
    assert!(reopened.catalog.is_read_only());
    a.f.state
        .databases
        .write()
        .unwrap()
        .insert("rig-b".into(), Arc::new(reopened));
    let data = activate_now(&a.f, a.project, "read-only").await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let rigs = data["rigs"].as_array().unwrap();
    let b = rigs
        .iter()
        .find(|r| r["rig"]["id"] == other_rig.to_string())
        .unwrap();
    assert_eq!(b["applied"], false, "{b}");
    assert!(b["warnings"].to_string().contains("Its database"), "{b}");
    let first = rigs
        .iter()
        .find(|r| r["rig"]["id"] == a.rig.to_string())
        .unwrap();
    assert_eq!(first["applied"], true, "{first}");
    let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
    let record = store.activation(a.project).unwrap().unwrap();
    assert!(
        record.rigs.iter().any(|r| r.rig_id == other_rig),
        "kept in the record"
    );
    assert!(record.rigs.iter().any(|r| r.rig_id == a.rig));
}

/// A plan stored with two contributions for one rig and objective (saved
/// before such plans were refused) plans the work once.
#[tokio::test]
async fn a_duplicate_contribution_plans_the_work_once() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    // Written straight into the store, past the save check.
    {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let mut twin = draft.contributions[0].clone();
        twin.id = Uuid::new_v4();
        draft.contributions.push(twin);
        let payload = serde_json::to_string(&draft).unwrap();
        let meta = rusqlite::Connection::open(a.f._dir.path().join("meta.sqlite")).unwrap();
        meta.busy_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        meta.execute(
            "UPDATE plan_draft SET payload=?2 WHERE project_id=?1",
            rusqlite::params![a.project.to_string(), payload],
        )
        .unwrap();
    }
    activate_now(&a.f, a.project, "with a twin").await;
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE enabled=1"),
        2,
        "one plan per panel, not two"
    );
}

fn edit_framing(f: &Fixture, project: Uuid, edit: impl FnOnce(&mut FramingDraft)) {
    let mut store = f.state.director.as_ref().unwrap().writer.lock().unwrap();
    let mut framing = store.framing_draft(project).unwrap().unwrap();
    let revision = framing.revision;
    edit(&mut framing);
    store.save_framing_draft(&framing, revision).unwrap();
}

/// Panel ids are grid places. A grid change that moves a panel with frames
/// by more than a quarter of its size gives the new place a new target; the
/// old one keeps its frames and its plans go off. A panel with no frames
/// moves in place.
#[tokio::test]
async fn a_grid_change_gives_a_moved_panel_with_frames_a_new_target() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    activate_now(&a.f, a.project, "2 rows").await;
    assert_eq!(count("SELECT count(*) FROM target"), 2);
    a.db.execute("UPDATE exposureplan SET acquired=5 WHERE targetid=(SELECT Id FROM target WHERE name='IC 1805 r1c1')", []).unwrap();
    edit_framing(&a.f, a.project, |framing| {
        framing.layout = Layout::grid(Mosaic {
            rows: 3,
            ..framing.layout.as_grid().unwrap()
        })
    });
    let data = activate_now(&a.f, a.project, "3 rows").await;
    let details: Vec<String> = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| {
            format!(
                "{} {}: {}",
                c["action"].as_str().unwrap(),
                c["name"].as_str().unwrap(),
                c["detail"].as_str().unwrap()
            )
        })
        .collect();
    assert!(
        details
            .iter()
            .any(|d| d.starts_with("create IC 1805 r1c1") && d.contains("keeps its 5 frames")),
        "{details:?}"
    );
    assert!(
        details.iter().any(|d| d.starts_with("update IC 1805 r2c1")),
        "{details:?}"
    );
    assert_eq!(
        count("SELECT count(*) FROM target"),
        4,
        "old r1c1, new r1c1, r2c1 moved, new r3c1"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE acquired=5 AND enabled=0"),
        1,
        "the old place keeps its frames, off"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE enabled=1"),
        3
    );
}

/// A locked panel whose frames were all shot 10° from its target's angle:
/// set to plan at the shot angle, activation turns the same target to the
/// angle the frames were shot at, so Sequence grades them against it, and
/// the frames stay with it. Unlocked, the panel drops the setting.
#[tokio::test]
async fn a_locked_panel_plans_its_target_at_the_angle_its_frames_were_shot_at() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    edit_framing(&a.f, a.project, |framing| {
        framing.layout = Layout::single(20);
    });
    activate_now(&a.f, a.project, "one panel").await;
    let (target, project_row, guid, ra, dec, planned): (i64, i64, String, f64, f64, f64) =
        a.db.query_row(
            "SELECT Id, projectid, guid, ra, dec, rotation FROM target",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    let dir = a.f._dir.path().to_path_buf();
    for (n, turn) in [(1, 10.0), (2, 10.4)] {
        super::mosaic::write_solved_header(
            &dir.join(format!("frame-{n}.fits")),
            (4000, 3000),
            2.0,
            (ra * 15.0, dec),
            planned + turn,
        );
    }
    a.db.execute_batch(&format!(
        r#"UPDATE exposureplan SET acquired = 2;
         INSERT INTO acquiredimage (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata) VALUES
           (101, {project_row}, {target}, 1, 'Ha', 0, '{{"FileName":"frame-1.fits"}}'),
           (102, {project_row}, {target}, 2, 'Ha', 1, '{{"FileName":"frame-2.fits"}}');"#
    ))
    .unwrap();

    // The panel's frames read 10.2° from the angle their target is planned at.
    let (status, mosaic) = call(
        &a.f.app,
        "GET",
        &format!("/projects/{}/mosaic", a.project),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{mosaic}");
    let measured = &mosaic["data"]["measured"][0];
    assert_eq!(measured["geometry"]["source"], "header", "{measured}");
    let shot = measured["geometry"]["position_angle_degrees"]
        .as_f64()
        .unwrap();
    assert!((shot - planned - 10.2).abs() < 1e-6, "{measured}");
    assert!(
        (measured["target_angle_degrees"].as_f64().unwrap() - planned).abs() < 1e-9,
        "{measured}"
    );

    // Locked and set to plan at the shot angle, the panel keeps the setting.
    let framing = format!("/projects/{}/framing", a.project);
    let (_, got) = call(&a.f.app, "GET", &framing, Value::Null, None).await;
    let mut draft = got["data"]["draft"].clone();
    draft["layout"]["panels"][0]["locked"] = json!(true);
    draft["layout"]["panels"][0]["plan_at_shot_angle"] = json!(true);
    let (status, saved) = call(&a.f.app, "PUT", &framing, draft, None).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let saved = saved["data"]["draft"].clone();
    assert_eq!(
        saved["layout"]["panels"][0]["plan_at_shot_angle"], true,
        "{saved}"
    );

    // Activation turns the same target and says what it means for grading.
    let data = activate_now(&a.f, a.project, "the shot angle").await;
    let change = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "target")
        .unwrap_or_else(|| panic!("{data}"));
    assert_eq!(change["action"], "update", "{change}");
    let detail = change["detail"].as_str().unwrap();
    assert!(
        detail.contains(&format!(
            "angle {planned:.1}° → {:.1}°, as its 2 frames were shot",
            planned + 10.2
        )),
        "{detail}"
    );
    assert!(
        detail.contains("frames rejected before stay rejected"),
        "{detail}"
    );
    assert_eq!(count("SELECT count(*) FROM target"), 1);
    let (now_guid, rotation, now_ra, now_dec): (String, f64, f64, f64) =
        a.db.query_row("SELECT guid, rotation, ra, dec FROM target", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap();
    assert_eq!(now_guid, guid);
    assert!(
        (rotation - planned - 10.2).abs() < 1e-6,
        "{rotation} vs {planned}"
    );
    assert_eq!((now_ra, now_dec), (ra, dec), "only the angle changes");
    assert_eq!(
        count(&format!(
            "SELECT count(*) FROM acquiredimage WHERE targetId = {target}"
        )),
        2
    );

    // Again, nothing is left to change.
    let again = activate_now(&a.f, a.project, "nothing more").await;
    let unchanged = again["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "target")
        .unwrap();
    assert_eq!(unchanged["action"], "unchanged", "{unchanged}");

    // Unlocked, the panel is planned again and drops the setting.
    let (_, got) = call(&a.f.app, "GET", &framing, Value::Null, None).await;
    let mut draft = got["data"]["draft"].clone();
    draft["layout"]["panels"][0]["locked"] = json!(false);
    draft["layout"]["panels"][0]["unlocked_by_hand"] = json!(true);
    let (status, saved) = call(&a.f.app, "PUT", &framing, draft, None).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        saved["data"]["draft"]["layout"]["panels"][0]
            .get("plan_at_shot_angle")
            .is_none(),
        "{saved}"
    );
}

/// A panel whose target has frames, unlocked by hand and turned, gets a new
/// target at the new angle: the old one keeps its frames at their angle and
/// stops being taken. A turn under a degree is made in place.
#[tokio::test]
async fn an_unlocked_shot_panel_turned_gets_a_new_target() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    edit_framing(&a.f, a.project, |framing| {
        framing.layout = Layout::single(20);
    });
    activate_now(&a.f, a.project, "one panel").await;
    let (old_guid, old_angle): (String, f64) =
        a.db.query_row("SELECT guid, rotation FROM target", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    a.db.execute("UPDATE exposureplan SET acquired=40", [])
        .unwrap();

    // Half a degree: turned in place.
    edit_framing(&a.f, a.project, |framing| {
        framing.layout.panels[0].unlocked_by_hand = true;
        framing.layout.panels[0].angle_offset_degrees = 0.5;
    });
    activate_now(&a.f, a.project, "a small turn").await;
    assert_eq!(count("SELECT count(*) FROM target"), 1);

    // Forty-five degrees: a new target, and the old one keeps its angle.
    edit_framing(&a.f, a.project, |framing| {
        framing.layout.panels[0].angle_offset_degrees = 45.0;
    });
    let data = activate_now(&a.f, a.project, "a big turn").await;
    let created = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "target" && c["action"] == "create")
        .unwrap_or_else(|| panic!("{data}"));
    assert!(
        created["detail"]
            .as_str()
            .unwrap()
            .contains("turned 44.5° from its old target, which keeps its 40 frames"),
        "{created}"
    );
    assert_eq!(count("SELECT count(*) FROM target"), 2);
    let kept: f64 =
        a.db.query_row(
            "SELECT rotation FROM target WHERE guid=?1",
            [&old_guid],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        (kept - old_angle - 0.5).abs() < 1e-6,
        "{kept} vs {old_angle}"
    );
    assert_eq!(
        count("SELECT count(*) FROM exposureplan WHERE acquired=40 AND enabled=0"),
        1,
        "the old target keeps its frames, off"
    );
}

/// A framed target with frames, kept locked, and panels placed beside it
/// that form no grid: Target Scheduler gets one more target per panel in the
/// same project, now a mosaic, and the shot target is left as it was. The
/// Library reads the panels as one mosaic from Director's record.
#[tokio::test]
async fn panels_added_round_a_locked_target_become_targets_of_their_own() {
    use psf_guard_director_core::framing::PanelPlacement;
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    edit_framing(&a.f, a.project, |framing| {
        framing.layout = Layout::single(20);
    });
    activate_now(&a.f, a.project, "one panel").await;
    let (first_guid, first_ra, first_dec): (String, f64, f64) =
        a.db.query_row("SELECT guid, ra, dec FROM target", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap();
    assert_eq!(count("SELECT isMosaic FROM project"), 0);
    a.db.execute("UPDATE exposureplan SET acquired=12, accepted=10", [])
        .unwrap();

    edit_framing(&a.f, a.project, |framing| {
        framing.layout.panels[0].locked = true;
        // East of it at the minimum overlap, and north of it.
        framing
            .layout
            .panels
            .push(PanelPlacement::at("p2", -0.8, 0.0));
        framing
            .layout
            .panels
            .push(PanelPlacement::at("p3", 0.0, 0.8));
    });
    let data = activate_now(&a.f, a.project, "three panels").await;
    let targets: Vec<String> = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| {
            format!(
                "{} {}",
                c["action"].as_str().unwrap(),
                c["name"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        targets,
        vec![
            "unchanged IC 1805",
            "create IC 1805 p2",
            "create IC 1805 p3"
        ],
        "{data}"
    );
    // One project, now a mosaic, with a target per panel.
    assert_eq!(count("SELECT count(*) FROM project"), 1);
    assert_eq!(count("SELECT isMosaic FROM project"), 1);
    assert_eq!(count("SELECT count(*) FROM target"), 3);
    // The shot target is where it was, with its frames.
    let (ra, dec, acquired): (f64, f64, i64) = a
        .db
        .query_row(
            "SELECT t.ra, t.dec, e.acquired FROM target t JOIN exposureplan e ON e.targetid = t.Id WHERE t.guid=?1",
            [&first_guid],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!((ra, dec, acquired), (first_ra, first_dec, 12));
    // The east panel is east of it by 80% of a panel width along the camera.
    let east_ra: f64 =
        a.db.query_row("SELECT ra FROM target WHERE name='IC 1805 p2'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(east_ra > first_ra, "east is the larger right ascension");
    assert_eq!(
        count(
            "SELECT count(*) FROM psf_guard_director_target WHERE panel_id IN ('r1c1','p2','p3')"
        ),
        3
    );
    let project_row = ProjectId(count("SELECT Id FROM project") as i32);
    let mosaic = psf_guard_mosaic::scope::project_mosaic(&a.db, project_row)
        .unwrap()
        .expect("the panels read as one mosaic");
    assert_eq!(mosaic.panels.len(), 3);
    assert_eq!((mosaic.rows, mosaic.columns), (2, 2));
    // A second activation finds nothing to change.
    let again = activate_now(&a.f, a.project, "again").await;
    assert!(
        again["rigs"][0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "target")
            .all(|c| c["action"] == "unchanged"),
        "{again}"
    );
}

/// Taking over a target puts it right for Director: J2000 coordinates and
/// switched on, since the program serves only those. A Draft project linked
/// to the plan goes Active on its first activation.
#[tokio::test]
async fn taking_over_a_jnow_target_in_a_draft_project_puts_both_right() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    edit_framing(&a.f, a.project, |framing| {
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            ..framing.layout.as_grid().unwrap()
        })
    });
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Heart by hand', '', 0, 1, 0, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO target (Id, name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES (1, 'IC 1805', 0, 2.55, 61.6, 0, 15.0, 100, 1, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
                catalog_id: catalog,
                source_project_guid: source,
                source_profile_id: "profile-a".into(),
                project_id: a.project,
                rig_id: a.rig,
            })
            .unwrap();
    }
    let data = activate_now(&a.f, a.project, "take over").await;
    let target = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "target")
        .unwrap()
        .clone();
    assert_eq!(target["action"], "adopt", "{target}");
    assert!(
        target["detail"]
            .as_str()
            .unwrap()
            .contains("now J2000, turned on"),
        "{target}"
    );
    assert_eq!(
        count("SELECT count(*) FROM target WHERE Id=1 AND epochcode=2 AND active=1"),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM project WHERE Id=1 AND state=1"),
        1,
        "Draft went Active"
    );
}

/// A template id that came back on another template (Target Scheduler's
/// tables reuse ids) is not trusted unless its settings still match, and a
/// template is taken from the project's own N.I.N.A. profile.
#[tokio::test]
async fn a_reused_template_id_with_other_settings_is_not_bound() {
    let a = activated().await;
    // Template 1 is now something else under the same id: another GUID and
    // gain.
    a.db.execute(
        "UPDATE exposuretemplate SET guid=?1, gain=200 WHERE Id=1",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let data = activate_now(&a.f, a.project, "reused id").await;
    assert_eq!(actions(&data, "template"), ["create"], "{data}");
    let bound: i64 =
        a.db.query_row(
            "SELECT DISTINCT exposureTemplateId FROM exposureplan",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(bound, 1);
}

/// A frame saved between the preview and Apply changes the counts the
/// preview quotes, not what Apply writes, so the digest still matches.
#[tokio::test]
async fn a_frame_saved_between_preview_and_apply_does_not_refuse_it() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    // Other work on r1c1, listed with its counts.
    a.db.execute(
        "INSERT INTO exposureplan (profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, enabled, guid)
         VALUES ('profile-a', 600, 10, 0, 0, (SELECT Id FROM target WHERE name='IC 1805 r1c1'), 1, 1, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(
        preview.to_string().contains("(0 of 10 frames taken)"),
        "{preview}"
    );
    a.db.execute("UPDATE exposureplan SET acquired=1 WHERE exposure=600", [])
        .unwrap();
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
}

/// Detaching a database's project from a plan that has work for that rig
/// asks first, then takes the work out of the plan and the rig out of its
/// activation record. The plan's next activation leaves the detached project
/// alone: no Inactive for a rig it no longer holds, and no fight over rows
/// another plan now owns.
#[tokio::test]
async fn a_detach_asks_before_dropping_work_and_then_leaves_the_project_alone() {
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    activate_now(&a.f, a.project, "first").await;
    let (guid, contribution) = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let record = store.activation(a.project).unwrap().unwrap();
        (
            record.rigs[0].project_guid,
            store.plan_draft(a.project).unwrap().unwrap().contributions[0].clone(),
        )
    };
    let detach = |drop: bool| {
        let app = a.f.app.clone();
        let project = a.project;
        async move {
            call(&app, "POST", &format!("/projects/{project}/detach"),
                json!({"catalog_slug": "rig", "source_project_guid": guid, "name": "Heart split", "drop_rig_work": drop}), None).await
        }
    };
    let (status, asked) = detach(false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{asked}");
    assert!(
        asked["error"]
            .as_str()
            .unwrap()
            .contains("1 exposure goal for RedCat rig"),
        "{asked}"
    );
    let (status, detached) = detach(true).await;
    assert_eq!(status, StatusCode::OK, "{detached}");
    {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        assert!(store
            .plan_draft(a.project)
            .unwrap()
            .unwrap()
            .contributions
            .is_empty());
        assert!(store
            .activation(a.project)
            .unwrap()
            .unwrap()
            .rigs
            .is_empty());
    }
    // The plan shoots the rig again: a project of its own, never the
    // detached one, which stays Active with its rows on.
    edit_plan(&a.f, a.project, |draft| {
        draft.contributions.push(Contribution {
            id: Uuid::new_v4(),
            ..contribution
        })
    });
    activate_now(&a.f, a.project, "again").await;
    assert_eq!(
        count("SELECT count(*) FROM project"),
        2,
        "a new project, not the detached one"
    );
    assert_eq!(
        count(&format!(
            "SELECT count(*) FROM project WHERE guid='{guid}' AND state=1"
        )),
        1
    );
    assert_eq!(count(&format!("SELECT count(*) FROM exposureplan e JOIN target t ON t.Id=e.targetid JOIN project p ON p.Id=t.projectid WHERE p.guid='{guid}' AND e.enabled=1")), 2);
}

/// A rig framed on its own, with panels placed one by one, one of them
/// turned, activated with the rig's camera on a rotator, turned by hand
/// between sessions, or fixed. Each panel is shot at its own angle: the
/// framing's, plus its turn, plus north's lean at its center. Planning
/// always sets the rotation; how the rig reaches it is execution's concern,
/// so every rig gets the same angles written and the same preview, and the
/// angles land in the rig's own project.
async fn activate_own_turned_panels(
    rotation: psf_guard_director_core::optics::Rotation,
) -> (Vec<(String, String)>, Vec<(String, f64)>, Vec<String>) {
    use psf_guard_director_core::{
        framing::{FramingRequest, PanelPlacement},
        optics::Optics,
    };
    use psf_guard_director_meta::{
        framing::RigFraming,
        profile::{Reported, RigProfile, Source},
    };
    let a = activated().await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut profile = store
            .rig_profile(a.rig)
            .unwrap()
            .unwrap_or_else(|| RigProfile::empty(a.rig, 1));
        let revision = profile.revision;
        profile.optics = Some(Reported {
            value: Optics {
                sensor_width_px: 6248,
                sensor_height_px: 4176,
                pixel_size_um: 3.76,
                focal_length_mm: 250.0,
                aperture_mm: Some(51.0),
                rotation,
            },
            source: Source::Manual {},
            reported_at_ms: 1,
        });
        store.save_rig_profile(&profile, revision).unwrap();
    }
    let mut turned = PanelPlacement::at("p2", -0.85, 0.0);
    turned.angle_offset_degrees = 12.0;
    let own = RigFraming {
        rig_id: a.rig,
        center: Some(IcrsPosition {
            ra_degrees: 39.2,
            dec_degrees: 61.45,
        }),
        position_angle_degrees: Some(30.0),
        layout: Layout {
            min_overlap_percent: 10,
            name_pattern: None,
            panels: vec![PanelPlacement::at("r1c1", 0.0, 0.0), turned],
        },
        panel: Some(PanelSize {
            width_degrees: 2.0,
            height_degrees: 1.4,
        }),
    };
    edit_framing(&a.f, a.project, |framing| {
        framing.rig_framings = vec![own.clone()];
    });
    // Where the core lays the rig's panels out, and the angle of each.
    let laid = FramingRequest {
        center: own.center.unwrap(),
        position_angle_degrees: 30.0,
        panel: own.panel.unwrap(),
        layout: own.layout.clone(),
        overlays: vec![],
        view: None,
    }
    .preview()
    .unwrap();
    let angle = |id: &str| {
        laid.panels
            .iter()
            .find(|p| p.footprint.id == id)
            .unwrap()
            .position_angle_degrees
    };
    // The centered panel at the framing's angle; the turned one by its turn
    // and north's lean a degree and a half east at +61°, about Δα·sin δ.
    assert!((angle("r1c1") - 30.0).abs() < 1e-9);
    let lean = angle("p2") - 42.0;
    assert!(lean > 2.0 && lean < 3.5, "{lean}");

    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let details: Vec<(String, String)> = preview["data"]["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_owned(),
                c["detail"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let detail = |name: &str| {
        details
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name}: {preview}"))
            .1
            .clone()
    };
    assert!(
        detail("IC 1805 r1c1").ends_with("angle 30.0°"),
        "{details:?}"
    );
    assert!(
        detail("IC 1805 p2").ends_with(&format!(
            "angle {:.1}° (framing 30.0°, turned +12.0°, north here +{:.1}°)",
            angle("p2"),
            lean
        )),
        "{details:?}"
    );

    activate_now(&a.f, a.project, "turned panels").await;
    let stored: Vec<(String, f64)> = ["IC 1805 r1c1", "IC 1805 p2"]
        .iter()
        .map(|name| {
            let rotation: f64 =
                a.db.query_row(
                    "SELECT rotation FROM target WHERE name = ?1",
                    [name],
                    |row| row.get(0),
                )
                .unwrap();
            ((*name).to_owned(), rotation)
        })
        .collect();
    assert!((stored[0].1 - 30.0).abs() < 1e-9);
    assert!((stored[1].1 - angle("p2")).abs() < 1e-9);

    // Read back, Target Scheduler's targets say the framing's angle: the
    // lean is taken off again, so nothing is offered to take in.
    let (status, again) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    (details, stored, actions(&again["data"], "target"))
}

#[tokio::test]
async fn every_rig_gets_each_panels_own_angle_whatever_turns_its_camera() {
    use psf_guard_director_core::optics::Rotation;
    let rotator = activate_own_turned_panels(Rotation::Rotator {}).await;
    assert_eq!(rotator.2, ["unchanged", "unchanged"]);
    for rotation in [
        Rotation::Manual { angle_degrees: 0.0 },
        Rotation::Fixed {
            angle_degrees: 90.0,
        },
    ] {
        let other = activate_own_turned_panels(rotation).await;
        // The same preview and the same angles written, to the bit.
        assert_eq!(other.0, rotator.0, "{rotation:?}");
        assert_eq!(other.1, rotator.1, "{rotation:?}");
        assert_eq!(other.2, rotator.2, "{rotation:?}");
        // Planning never says how the camera gets there.
        assert!(
            other
                .0
                .iter()
                .all(|(_, detail)| !detail.contains("by hand") && !detail.contains("rotator")),
            "{:?}",
            other.0
        );
    }
}

/// Targets shot before panels took north's lean were shot at the framing's
/// angle. Activating again keeps that angle for a target with frames, so
/// its new frames match the old; a target without frames takes the lean.
#[tokio::test]
async fn a_target_shot_at_the_framings_angle_keeps_it() {
    let a = activated().await;
    activate_now(&a.f, a.project, "first").await;
    // As an activation before per-panel angles left them.
    a.db.execute_batch(
        "UPDATE target SET rotation = 15.0;
         UPDATE exposureplan SET acquired = 4 WHERE targetid = (SELECT Id FROM target WHERE name = 'IC 1805 r1c1');",
    )
    .unwrap();
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let changes: Vec<(String, String, String)> = preview["data"]["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_owned(),
                c["action"].as_str().unwrap().to_owned(),
                c["detail"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(changes[0].0, "IC 1805 r1c1");
    assert_eq!(changes[0].1, "unchanged", "{changes:?}");
    assert!(
        changes[0]
            .2
            .ends_with("angle 15.0° as its frames were shot"),
        "{changes:?}"
    );
    assert_eq!(changes[1].1, "update", "{changes:?}");
    assert!(changes[1].2.contains("north here"), "{changes:?}");
}

/// A linked project's lone target with frames is the framed panel `r1c1`.
/// Drawn where its solves put it, the panel sits a few arcminutes off the
/// target's coordinates and under another name; activation still takes the
/// target over by the panel it stands for, keeps it where it was shot, and
/// adds a target only for the new panel.
#[tokio::test]
async fn a_shot_panel_takes_over_the_target_it_stands_for() {
    use psf_guard_director_core::framing::{MeasuredGeometry, MeasuredSource, PanelPlacement};
    let a = activated().await;
    let count = |sql: &str| a.db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    let source = Uuid::new_v4();
    a.db.execute(
        "INSERT INTO project (Id, profileId, name, description, state, priority, isMosaic, flatsHandling, guid)
         VALUES (1, 'profile-a', 'Heart by hand', '', 1, 1, 0, 0, ?1)",
        [source.to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO target (Id, name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES (1, 'The Heart', 1, ?1, 61.45, 2, 15.0, 100, 1, ?2)",
        rusqlite::params![38.2 / 15.0, Uuid::new_v4().to_string()],
    )
    .unwrap();
    a.db.execute(
        "INSERT INTO exposureplan (profileId, exposure, desired, acquired, accepted, targetid, exposureTemplateId, guid)
         VALUES ('profile-a', 300, 72, 12, 10, 1, 1, ?1)",
        [Uuid::new_v4().to_string()],
    )
    .unwrap();
    let catalog = psf_guard_director::catalog_identity::read(&a.db)
        .unwrap()
        .unwrap()
        .id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .link_catalog_project(&psf_guard_director_meta::catalog::ProjectMapping {
                catalog_id: catalog,
                source_project_guid: source,
                source_profile_id: "profile-a".into(),
                project_id: a.project,
                rig_id: a.rig,
            })
            .unwrap();
    }
    edit_framing(&a.f, a.project, |framing| {
        // Locked where the grid had it: a lock holds the place it is given at.
        let mut shot = PanelPlacement::at("r1c1", 0.0, 0.4);
        shot.locked = true;
        shot.measured = Some(MeasuredGeometry {
            center: IcrsPosition {
                ra_degrees: 38.27,
                dec_degrees: 61.48,
            },
            position_angle_degrees: 16.0,
            size: PanelSize {
                width_degrees: 2.3,
                height_degrees: 1.6,
            },
            source: MeasuredSource::Solved,
            size_source: MeasuredSource::Solved,
            frames: 12,
        });
        framing.layout = Layout {
            min_overlap_percent: 20,
            name_pattern: None,
            panels: vec![shot, PanelPlacement::at("p2", -0.85, 0.4)],
        };
    });
    let data = activate_now(&a.f, a.project, "shot panel").await;
    let targets: Vec<(String, String, String)> = data["rigs"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] == "target")
        .map(|c| {
            (
                c["action"].as_str().unwrap().to_owned(),
                c["name"].as_str().unwrap().to_owned(),
                c["detail"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(targets.len(), 2, "{data}");
    assert_eq!(targets[0].0, "unchanged", "{targets:?}");
    assert_eq!(targets[0].1, "The Heart");
    assert!(
        targets[0].2.contains("kept where its frames were shot"),
        "{targets:?}"
    );
    assert_eq!(
        (targets[1].0.as_str(), targets[1].1.as_str()),
        ("create", "IC 1805 p2")
    );
    // The shot target stays where it was, frames and all; one new target.
    assert_eq!(count("SELECT count(*) FROM target"), 2);
    assert_eq!(
        count(&format!(
            "SELECT count(*) FROM target WHERE Id = 1 AND rotation = 15.0 AND abs(ra - {}) < 1e-9",
            38.2 / 15.0
        )),
        1
    );
    assert_eq!(count("SELECT count(*) FROM exposureplan WHERE targetid = 1 AND acquired = 12 AND enabled = 1"), 1);
}

/// A comet moves against the stars, and Target Scheduler points at one
/// fixed position, so activation leaves a Target Scheduler rig alone for a
/// comet plan and explains how to shoot the comet.
#[tokio::test]
async fn a_comet_plan_is_refused_on_a_target_scheduler_rig() {
    let a = activated_on(Fixture::with_comets()).await;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        let revision = framing.revision;
        framing.target_name = "C/2025 A6 (Lemmon)".into();
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            columns: 1,
            overlap_percent: 20,
        });
        store.save_framing_draft(&framing, revision).unwrap();
    }
    let (status, preview) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/preview", a.project),
        json!({}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let rigs = preview["data"]["rigs"].as_array().unwrap();
    let rig = rigs
        .iter()
        .find(|rig| rig["rig"]["id"] == json!(a.rig))
        .unwrap_or_else(|| panic!("{preview}"));
    let warnings = rig["warnings"].to_string();
    assert!(
        warnings.contains("C/2025 A6 (Lemmon) moves against the stars")
            && warnings.contains("choose Director under Mode in Rig setup"),
        "{preview}"
    );
    assert_eq!(rig["changes"], json!([]), "{preview}");
    let targets: i64 =
        a.db.query_row("SELECT COUNT(*) FROM target", [], |row| row.get(0))
            .unwrap();
    assert_eq!(targets, 0);
}

/// A panel someone named gives the name to its target. A new target takes
/// it; a target that exists is renamed, and the preview says what becomes
/// of its frames. A panel without a name leaves its target's name as it is,
/// so a name typed in Target Scheduler stays.
#[tokio::test]
async fn a_named_panel_renames_its_target_and_an_unnamed_panel_leaves_it() {
    use psf_guard_director_core::framing::PanelPlacement;
    let a = activated().await;
    activate_now(&a.f, a.project, "by id").await;
    let names = || -> Vec<String> {
        let mut statement = a.db.prepare("SELECT name FROM target ORDER BY Id").unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let base = names()[0].strip_suffix(" r1c1").unwrap().to_string();
    assert_eq!(names(), [format!("{base} r1c1"), format!("{base} r2c1")]);
    a.db.execute(
        "UPDATE target SET name='Typed by hand' WHERE name LIKE '% r2c1'",
        [],
    )
    .unwrap();
    a.db.execute(
        "UPDATE exposureplan SET acquired=5 WHERE targetid=(SELECT Id FROM target WHERE name LIKE '% r1c1')",
        [],
    )
    .unwrap();
    let details = |data: &Value| -> Vec<String> {
        data["rigs"][0]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "target")
            .map(|c| {
                format!(
                    "{} {}: {}",
                    c["action"].as_str().unwrap(),
                    c["name"].as_str().unwrap(),
                    c["detail"].as_str().unwrap()
                )
            })
            .collect()
    };

    edit_framing(&a.f, a.project, |framing| {
        framing.layout.panels[0].name = Some("North".into())
    });
    let named = details(&activate_now(&a.f, a.project, "named").await);
    assert!(
        named
            .iter()
            .any(|d| d.starts_with(&format!("update {base} North:"))
                && d.contains(&format!(
                    "renamed from {base} r1c1; its 5 frames keep their file names"
                ))),
        "{named:?}"
    );
    assert!(
        named
            .iter()
            .any(|d| d.starts_with("unchanged Typed by hand:")),
        "{named:?}"
    );
    assert_eq!(names(), [format!("{base} North"), "Typed by hand".into()]);

    // Nothing is left to change, and a name taken away again renames nothing.
    let again = details(&activate_now(&a.f, a.project, "again").await);
    assert!(
        again.iter().all(|d| d.starts_with("unchanged ")),
        "{again:?}"
    );
    edit_framing(&a.f, a.project, |framing| {
        framing.layout.panels[0].name = None
    });
    let cleared = details(&activate_now(&a.f, a.project, "cleared").await);
    assert!(
        cleared.iter().all(|d| d.starts_with("unchanged ")),
        "{cleared:?}"
    );
    assert_eq!(names(), [format!("{base} North"), "Typed by hand".into()]);

    // A target taken over for a named panel is renamed too, and a panel
    // named before its target exists gives the new target its name.
    a.db.execute(
        "DELETE FROM psf_guard_director_target WHERE panel_id='r2c1'",
        [],
    )
    .unwrap();
    edit_framing(&a.f, a.project, |framing| {
        framing.layout.panels[1].name = Some("South".into());
        let mut added = PanelPlacement::at("p3", 0.0, framing.layout.panels[1].y - 0.8);
        added.name = Some("Tail".into());
        framing.layout.panels.push(added);
    });
    let taken = details(&activate_now(&a.f, a.project, "taken over").await);
    assert!(
        taken
            .iter()
            .any(|d| d.starts_with(&format!("adopt {base} South:"))
                && d.contains("renamed from Typed by hand")),
        "{taken:?}"
    );
    assert!(
        taken
            .iter()
            .any(|d| d.starts_with(&format!("create {base} Tail:"))),
        "{taken:?}"
    );
    assert_eq!(
        names(),
        [
            format!("{base} North"),
            format!("{base} South"),
            format!("{base} Tail")
        ]
    );
}
