use super::activation::{activated, activated_on};
use super::*;
use axum::body::to_bytes;

async fn raw_get(
    app: &Router,
    path: &str,
    etag: Option<&str>,
) -> (StatusCode, Option<String>, Value) {
    let mut request = Request::builder().uri(format!("/api/director/v1{path}"));
    if let Some(etag) = etag {
        request = request.header("if-none-match", etag);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (
        status,
        etag,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Most Target Scheduler templates leave gain and offset to the camera (-1).
/// A recipe must be explicit, so they take the defaults the plugin reported.
#[tokio::test]
async fn a_template_left_to_the_camera_takes_the_reported_default() {
    let a = activated().await;
    let instance = a.f.state.director.as_ref().unwrap().instance_id;
    let path = format!(
        "/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={}",
        a.rig, a.rig
    );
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
    a.db.execute("UPDATE exposuretemplate SET gain=-1, offset=-1", [])
        .unwrap();

    let program: Value = serde_json::from_str(include_str!(
        "../../../../../../../crates/director/core/tests/fixtures/execution-program.json"
    ))
    .unwrap();
    let mut configuration = program["configuration"].clone();
    configuration["rig_id"] = json!(a.rig.to_string());
    configuration["filters"][0]["id"] = json!("filter-2");
    configuration["gain"] = json!({"support":"range","minimum":0,"maximum":700});
    configuration["offset"] = json!({"support":"range","minimum":0,"maximum":200});
    let report = |defaults: Value| {
        json!({
            "coordinator_instance_id": instance, "catalog_id": a.rig, "configuration": configuration,
            "filter_names": {"filter-2":"Ha"}, "camera_defaults": defaults,
            "optics": {"sensor_width_px": 6248, "sensor_height_px": 4176, "pixel_size_um": 3.76, "focal_length_mm": 250.0, "aperture_mm": 51.0, "rotation": {"mode":"rotator"}},
            "site": {"latitude_degrees": 34.2, "longitude_degrees": -118.3, "elevation_meters": 400.0},
            "horizon": null, "limits": null, "reported_at_ms": 1_700_000_000_000u64,
        })
    };
    let equipment = format!("/rigs/{}/equipment", a.rig);

    // A plugin too old to report defaults: the refusal says what to do.
    let (status, reported) = call(&a.f.app, "PUT", &equipment, report(Value::Null), None).await;
    assert_eq!(status, StatusCode::OK, "{reported}");
    let (status, _, refused) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("has not reported them"),
        "{refused}"
    );

    let (status, reported) = call(
        &a.f.app,
        "PUT",
        &equipment,
        report(json!({"gain": 100, "offset": 30})),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reported}");
    let (status, _, pulled) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{pulled}");
    let recipes = pulled["data"]["program"]["recipes"].as_array().unwrap();
    assert!(!recipes.is_empty(), "{pulled}");
    for recipe in recipes {
        assert_eq!(recipe["gain"], 100, "{recipe}");
        assert_eq!(recipe["offset"], 30, "{recipe}");
    }

    // A template's own value beats the default.
    a.db.execute("UPDATE exposuretemplate SET gain=250", [])
        .unwrap();
    let (status, _, pulled) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{pulled}");
    let recipe = &pulled["data"]["program"]["recipes"][0];
    assert_eq!(recipe["gain"], 250, "{recipe}");
    assert_eq!(recipe["offset"], 30, "{recipe}");
}

/// A recipe carries its template's **Dither after every** while the
/// Director Session dithers. Unset leaves the session's interval, 0 stops
/// dithering for the filter, and while the sequence dithers no recipe
/// carries one.
#[tokio::test]
async fn a_recipe_takes_its_template_dither_interval_while_director_dithers() {
    let a = activated().await;
    let instance = a.f.state.director.as_ref().unwrap().instance_id;
    let path = format!(
        "/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={}",
        a.rig, a.rig
    );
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
    a.db.execute("UPDATE exposuretemplate SET ditherevery=-1", [])
        .unwrap();

    let program: Value = serde_json::from_str(include_str!(
        "../../../../../../../crates/director/core/tests/fixtures/execution-program.json"
    ))
    .unwrap();
    let report = |dither_every: u32| {
        let mut configuration = program["configuration"].clone();
        configuration["rig_id"] = json!(a.rig.to_string());
        configuration["filters"][0]["id"] = json!("filter-2");
        configuration["gain"] = json!({"support":"range","minimum":0,"maximum":700});
        configuration["offset"] = json!({"support":"range","minimum":0,"maximum":200});
        configuration["dither_every"] = json!(dither_every);
        json!({
            "coordinator_instance_id": instance, "catalog_id": a.rig, "configuration": configuration,
            "filter_names": {"filter-2":"Ha"}, "camera_defaults": {"gain": 100, "offset": 30},
            "optics": {"sensor_width_px": 6248, "sensor_height_px": 4176, "pixel_size_um": 3.76, "focal_length_mm": 250.0, "aperture_mm": 51.0, "rotation": {"mode":"rotator"}},
            "site": {"latitude_degrees": 34.2, "longitude_degrees": -118.3, "elevation_meters": 400.0},
            "horizon": null, "limits": null, "reported_at_ms": 1_700_000_000_000u64,
        })
    };
    let equipment = format!("/rigs/{}/equipment", a.rig);
    let pulled_dither = || async {
        let (status, _, pulled) = raw_get(&a.f.app, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{pulled}");
        let recipes = pulled["data"]["program"]["recipes"]
            .as_array()
            .unwrap()
            .clone();
        assert!(!recipes.is_empty(), "{pulled}");
        recipes
            .iter()
            .map(|recipe| recipe["dither_override"].clone())
            .collect::<Vec<_>>()
    };

    // The Director Session dithers every 3 exposures.
    let (status, reported) = call(&a.f.app, "PUT", &equipment, report(3), None).await;
    assert_eq!(status, StatusCode::OK, "{reported}");
    assert!(pulled_dither().await.iter().all(Value::is_null));
    a.db.execute("UPDATE exposuretemplate SET ditherevery=5", [])
        .unwrap();
    assert!(pulled_dither().await.iter().all(|value| *value == json!(5)));
    a.db.execute("UPDATE exposuretemplate SET ditherevery=0", [])
        .unwrap();
    assert!(pulled_dither().await.iter().all(|value| *value == json!(0)));

    // The sequence dithers: the template's interval stays out of the program.
    a.db.execute("UPDATE exposuretemplate SET ditherevery=5", [])
        .unwrap();
    let (status, reported) = call(&a.f.app, "PUT", &equipment, report(0), None).await;
    assert_eq!(status, StatusCode::OK, "{reported}");
    assert!(pulled_dither().await.iter().all(Value::is_null));
}

#[tokio::test]
async fn the_plugin_pulls_a_program_built_from_activation_and_its_own_equipment() {
    let a = activated().await;
    let instance = a.f.state.director.as_ref().unwrap().instance_id;
    let catalog = {
        let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        // The rig binding minted the rig id from the catalog id, so the
        // catalog has the rig's id.
        assert!(
            store.catalog_rig(a.rig).unwrap().is_some(),
            "catalog bound to rig"
        );
        a.rig
    };
    let path = format!(
        "/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={catalog}",
        a.rig
    );

    // Activate first (the fixture only prepares the drafts).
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

    // No equipment report yet: named, not guessed.
    let (status, _, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body["error"].as_str().unwrap().contains("equipment"));

    let program: Value = serde_json::from_str(include_str!(
        "../../../../../../../crates/director/core/tests/fixtures/execution-program.json"
    ))
    .unwrap();
    let mut configuration = program["configuration"].clone();
    configuration["rig_id"] = json!(a.rig.to_string());
    configuration["filters"][0]["id"] = json!("filter-2");
    configuration["offset"] = json!({"support":"range","minimum":0,"maximum":100});
    let (status, reported) = call(&a.f.app, "PUT", &format!("/rigs/{}/equipment", a.rig), json!({
        "coordinator_instance_id": instance, "catalog_id": catalog, "configuration": configuration,
        "filter_names": {"filter-2":"Ha"},
        "optics": {"sensor_width_px": 6248, "sensor_height_px": 4176, "pixel_size_um": 3.76, "focal_length_mm": 250.0, "aperture_mm": 51.0, "rotation": {"mode":"rotator"}},
        "site": {"latitude_degrees": 34.2, "longitude_degrees": -118.3, "elevation_meters": 400.0},
        "horizon": null, "limits": null, "reported_at_ms": 1_700_000_000_000u64,
    }), None).await;
    assert_eq!(status, StatusCode::OK, "{reported}");

    let (status, etag, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let etag = etag.expect("etag");
    let data = &body["data"];
    assert_eq!(data["rig_id"], a.rig.to_string());
    assert_eq!(data["catalog_id"], catalog.to_string());
    assert_eq!(format!("\"{}\"", data["revision"].as_str().unwrap()), etag);
    let goals = data["program"]["assignment"]["goals"].as_array().unwrap();
    assert_eq!(goals.len(), 2, "{goals:?}");
    for goal in goals {
        assert_eq!(goal["requested"], 72);
        assert_eq!(goal["accepted"], 0);
        assert_eq!(goal["attempts_remaining"], 108);
        assert_eq!(goal["exposure_ms"], 300_000);
        assert_eq!(goal["eligible_windows"].as_array().unwrap().len(), 1);
    }
    // A row left at -1 runs at its template's default length, and the
    // program says so instead of asking for a -1 s exposure.
    a.db.execute("UPDATE exposureplan SET exposure=-1", [])
        .unwrap();
    let (status, _, defaulted) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{defaulted}");
    for goal in defaulted["data"]["program"]["assignment"]["goals"]
        .as_array()
        .unwrap()
    {
        assert_eq!(goal["exposure_ms"], 300_000, "{goal}");
    }
    a.db.execute("UPDATE exposureplan SET exposure=300", [])
        .unwrap();
    let assignment = &data["program"]["assignment"];
    assert_eq!(assignment["rig_id"], a.rig.to_string());
    assert_eq!(assignment["configuration_id"], configuration["id"]);
    assert!(
        assignment["expires_at_ms"].as_u64().unwrap()
            - assignment["valid_from_ms"].as_u64().unwrap()
            == 24 * 3600 * 1000
    );
    let targets = data["program"]["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 2);
    assert!(targets.iter().any(|t| t["name"] == "IC 1805 r1c1"));
    // A rotator was reported, so the camera angle travels with the target:
    // the framing's 15°, turned by north's lean at the panel.
    let angle = targets[0]["position_angle_mas"].as_i64().unwrap() as f64 / 3_600_000.0;
    assert!((angle - 15.0).abs() < 1.0 && angle != 15.0, "{angle}");
    assert!(
        (targets[0]["icrs_dec_mas"].as_i64().unwrap() as f64 / 3_600_000.0 - 61.45).abs() < 1.0
    );
    let recipes = data["program"]["recipes"].as_array().unwrap();
    assert_eq!(recipes.len(), 1);
    assert_eq!(recipes[0]["filter_id"], "filter-2");
    assert_eq!(recipes[0]["exposure_ms"], 300_000);
    assert_eq!(
        recipes[0]["gain"],
        configuration["gain"]["maximum"]
            .as_i64()
            .map(|max| json!(max.min(100)))
            .unwrap_or(json!(100))
    );
    assert_eq!(data["program"]["bindings"].as_array().unwrap().len(), 2);
    let links = data["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0]["project_id"], a.project.to_string());
    assert_eq!(links[0]["objective_id"], a.objective.to_string());
    assert_eq!(links[0]["bandpass_id"], "h_alpha");
    assert!(
        links.iter().any(|l| l["panel_id"] == "r1c1")
            && links.iter().any(|l| l["panel_id"] == "r2c1")
    );
    assert_eq!(data["omitted"], json!([]));
    assert_eq!(data["rig"]["site"]["latitude_degrees"], 34.2);
    assert_eq!(data["rig"]["rotation"], json!({"mode":"rotator"}));

    // The actual server output must fit the same geometry core the sidecar
    // uses, not just the less restrictive program-shape validator.
    {
        use psf_guard_director_core::{
            geometry::{BoundGeometry, Constraints, GoalLimits, RigConstraints},
            program::{BoundProgram, Program},
            visibility::{EarthOrientation, Horizon, Site},
            Safety, State,
        };
        let program: Program = serde_json::from_value(data["program"].clone()).unwrap();
        let assignment = &program.assignment;
        let state = State {
            rig_id: assignment.rig_id.clone(),
            configuration_id: assignment.configuration_id.clone(),
            now_ms: assignment.valid_from_ms,
            conditions_valid_until_ms: assignment.expires_at_ms,
            completion_deadline_ms: None,
            safety: Safety::Unknown,
            at_boundary: true,
            operator_stop: false,
            meridian_exclusion: psf_guard_director_core::windows::MeridianExclusion {
                before_ms: 0,
                after_ms: 0,
            },
        };
        let constraints = Constraints {
            schema_version: 1,
            rig: RigConstraints {
                rig_id: state.rig_id.clone(),
                configuration_id: state.configuration_id.clone(),
                revision: 1,
                site: Site {
                    latitude_degrees: 34.2,
                    longitude_degrees: -118.3,
                    elevation_meters: 400.0,
                },
                orientation: EarthOrientation {
                    ut1_minus_utc_seconds: 0.0,
                    polar_motion_x_radians: 0.0,
                    polar_motion_y_radians: 0.0,
                    valid_from_ms: assignment.valid_from_ms,
                    valid_until_ms: assignment.expires_at_ms + 1,
                },
                horizon: Horizon::FixedMinimum {},
                minimum_altitude_degrees: 20.0,
                maximum_altitude_degrees: 89.0,
                meridian_exclusion: state.meridian_exclusion,
            },
            goals: assignment
                .goals
                .iter()
                .map(|g| GoalLimits {
                    goal_id: g.id.clone(),
                    minimum_altitude_degrees: 20.0,
                    maximum_altitude_degrees: 89.0,
                    horizon_offset_degrees: 0.0,
                })
                .collect(),
        };
        BoundGeometry::new(
            BoundProgram::new(program, &state).unwrap(),
            constraints,
            &state,
        )
        .unwrap();
    }

    // Unchanged inputs answer 304 with the same tag.
    let (status, again, _) = raw_get(&a.f.app, &path, Some(&etag)).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(again.as_deref(), Some(etag.as_str()));
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    let (_, _, repeated) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(
        repeated, body,
        "unconditional retries must preserve the entire envelope"
    );

    for (change, restore, reason) in [
        (
            "UPDATE exposuretemplate SET gain=101",
            "UPDATE exposuretemplate SET gain=100",
            "gain",
        ),
        (
            "UPDATE exposuretemplate SET offset=101",
            "UPDATE exposuretemplate SET offset=30",
            "offset",
        ),
        (
            "UPDATE exposuretemplate SET bin=2",
            "UPDATE exposuretemplate SET bin=1",
            "binning",
        ),
        (
            "UPDATE exposuretemplate SET bin=65537",
            "UPDATE exposuretemplate SET bin=1",
            "binning",
        ),
        (
            "UPDATE exposuretemplate SET readoutmode=65536",
            "UPDATE exposuretemplate SET readoutmode=-1",
            "readout",
        ),
        (
            "UPDATE exposureplan SET exposure=0",
            "UPDATE exposureplan SET exposure=300",
            "exposure",
        ),
        (
            "UPDATE exposureplan SET exposure=601",
            "UPDATE exposureplan SET exposure=300",
            "exposure",
        ),
        (
            "UPDATE target SET active=0",
            "UPDATE target SET active=1",
            "inactive",
        ),
        (
            "UPDATE project SET state=2",
            "UPDATE project SET state=1",
            "inactive",
        ),
        (
            "UPDATE target SET dec=91",
            "UPDATE target SET dec=61.45",
            "target",
        ),
        (
            "UPDATE target SET epochcode=1",
            "UPDATE target SET epochcode=2",
            "target",
        ),
    ] {
        a.db.execute(change, []).unwrap();
        let (status, _, rejected) = raw_get(&a.f.app, &path, None).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{change}: {rejected}"
        );
        assert!(
            rejected["error"].as_str().unwrap().contains(reason),
            "{rejected}"
        );
        a.db.execute(restore, []).unwrap();
    }

    // Progress in the rig database changes the goal and the tag.
    a.db.execute("UPDATE exposureplan SET accepted=10 WHERE Id=(SELECT min(Id) FROM exposureplan WHERE desired=72)", []).unwrap();
    let (status, fresh, body) = raw_get(&a.f.app, &path, Some(&etag)).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(fresh.as_deref(), Some(etag.as_str()));
    let goals = body["data"]["program"]["assignment"]["goals"]
        .as_array()
        .unwrap();
    assert!(
        goals
            .iter()
            .any(|g| g["accepted"] == 10 && g["attempts_remaining"] == 93),
        "{goals:?}"
    );

    // A row the program cannot read costs that goal only: an enabled Moon
    // rule out of range on one template, or a NULL count.
    a.db.execute("UPDATE exposureplan SET desired=NULL WHERE Id=(SELECT max(Id) FROM exposureplan WHERE desired=72)", []).unwrap();
    let (status, _, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["data"]["program"]["assignment"]["goals"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "a NULL desired is nothing owed: {body}"
    );
    a.db.execute(
        "UPDATE exposureplan SET desired=72 WHERE desired IS NULL",
        [],
    )
    .unwrap();

    // A plan edited after activation leaves the program as activated: the
    // rig keeps working the reviewed plan until the next activation.
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut draft = store.plan_draft(a.project).unwrap().unwrap();
        let revision = draft.revision;
        draft.objectives[0].priority = 7;
        store.save_plan_draft(&draft, revision).unwrap();
    }
    let (status, _, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let goals = body["data"]["program"]["assignment"]["goals"]
        .as_array()
        .unwrap();
    assert_eq!(goals.len(), 2, "{body}");
    assert_eq!(body["data"]["omitted"], json!([]), "{body}");
    assert_eq!(body["data"]["links"][0]["bandpass_id"], "h_alpha");
    // A finished goal is left out, and said so.
    a.db.execute("UPDATE exposureplan SET accepted=desired WHERE Id=(SELECT min(Id) FROM exposureplan WHERE desired=72)", []).unwrap();
    let (status, _, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["data"]["program"]["assignment"]["goals"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{body}"
    );
    assert_eq!(
        body["data"]["program"]["bindings"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{body}"
    );
    assert!(
        body["data"]["omitted"]
            .to_string()
            .contains("1 finished goal left out"),
        "{body}"
    );
    a.db.execute(
        "UPDATE exposureplan SET accepted=10 WHERE accepted=desired AND desired=72",
        [],
    )
    .unwrap();

    // The tuple is checked before anything is read.
    let wrong_instance = format!(
        "/rigs/{}/program?coordinator_instance_id={}&catalog_id={catalog}",
        a.rig,
        Uuid::new_v4()
    );
    assert_eq!(
        raw_get(&a.f.app, &wrong_instance, None).await.0,
        StatusCode::FORBIDDEN
    );
    let wrong_catalog = format!(
        "/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={}",
        a.rig,
        Uuid::new_v4()
    );
    assert_eq!(
        raw_get(&a.f.app, &wrong_catalog, None).await.0,
        StatusCode::FORBIDDEN
    );
    let wrong_rig = format!(
        "/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={catalog}",
        Uuid::new_v4()
    );
    assert_eq!(
        raw_get(&a.f.app, &wrong_rig, None).await.0,
        StatusCode::FORBIDDEN
    );
    // Saving an order replaces score policies in newly issued programs, but
    // never rewrites the already-issued allocation snapshots above.
    {
        use psf_guard_director_core::priority::Scope;
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut settings = store.observing_settings(Scope::Global, instance).unwrap();
        settings.enabled = Some(true);
        settings.project_order = Some(vec![a.project]);
        store.save_observing_settings(&settings).unwrap();
    }
    let (status, ranked_etag, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_ne!(ranked_etag, Some(etag.clone()));
    assert!(body["data"]["program"]["observing_preferences"].is_null());
    let ranked_program: psf_guard_director_core::program::Program =
        serde_json::from_value(body["data"]["program"].clone()).unwrap();
    assert!(ranked_program
        .assignment
        .goals
        .iter()
        .all(|goal| goal.priority > 0));

    // An unactivated draft edit must not change priorities in an active
    // program: the rig keeps serving the activation as reviewed.
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut plan = store.plan_draft(a.project).unwrap().unwrap();
        plan.objectives[0].priority += 1;
        store.save_plan_draft(&plan, plan.revision).unwrap();
    }
    let (status, _, body) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let after: psf_guard_director_core::program::Program =
        serde_json::from_value(body["data"]["program"].clone()).unwrap();
    let priorities = |program: &psf_guard_director_core::program::Program| {
        program
            .assignment
            .goals
            .iter()
            .map(|g| (g.id.clone(), g.priority))
            .collect::<Vec<_>>()
    };
    assert_eq!(priorities(&after), priorities(&ranked_program));
    // Project transit settings are immutable in issued programs, distinguish
    // zero from inheritance, and are never silently sent to older executors.
    {
        use psf_guard_director_core::priority::Scope;
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        let mut settings = store.observing_settings(Scope::Project, a.project).unwrap();
        settings.scheduling.meridian_avoidance_before_minutes = Some(60);
        settings.scheduling.meridian_avoidance_after_minutes = Some(0);
        store.save_observing_settings(&settings).unwrap();
    }
    let (status, _, refused) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .contains("Update the Director plugin"));
    let response =
        a.f.app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/director/v1{path}"))
                    .header(
                        "x-psf-guard-plugin-capabilities",
                        "director_project_meridian_v1",
                    )
                    .header("if-none-match", ranked_etag.unwrap())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    let changed: Value = serde_json::from_slice(&bytes).unwrap();
    for goal in changed["data"]["program"]["assignment"]["goals"]
        .as_array()
        .unwrap()
    {
        assert_eq!(
            goal["meridian_avoidance"],
            json!({"before_ms":3_600_000,"after_ms":0})
        );
    }
    assert!(after
        .assignment
        .goals
        .iter()
        .all(|g| g.meridian_avoidance.is_none()));
}

/// A comet plan's program carries the comet's track, and only a plugin that
/// follows tracks gets it: an older plugin would refuse the whole program,
/// so it is told to update instead.
#[tokio::test]
async fn a_comet_program_goes_only_to_a_plugin_that_follows_tracks() {
    use psf_guard_director_core::framing::{Layout, Mosaic};
    let a = activated_on(Fixture::with_comets()).await;
    let instance = a.f.state.director.as_ref().unwrap().instance_id;
    {
        let mut store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
        store
            .default_rig_mode(
                a.rig,
                psf_guard_director_meta::profile::RigMode::Director,
                1,
            )
            .unwrap();
        let mut framing = store.framing_draft(a.project).unwrap().unwrap();
        let revision = framing.revision;
        framing.target_name = "C/2025 A6 (Lemmon)".into();
        framing.position_angle_degrees = 0.0;
        framing.layout = Layout::grid(Mosaic {
            rows: 1,
            columns: 1,
            overlap_percent: 20,
        });
        framing.layout.panels[0].x = 0.25;
        framing.layout.panels[0].y = -0.1;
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
    let (status, applied) = call(
        &a.f.app,
        "POST",
        &format!("/projects/{}/activation/apply", a.project),
        json!({"preview_digest": preview["data"]["preview_digest"]}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");

    let program: Value = serde_json::from_str(include_str!(
        "../../../../../../../crates/director/core/tests/fixtures/execution-program.json"
    ))
    .unwrap();
    let mut configuration = program["configuration"].clone();
    configuration["rig_id"] = json!(a.rig.to_string());
    configuration["filters"][0]["id"] = json!("filter-2");
    configuration["gain"] = json!({"support":"range","minimum":0,"maximum":700});
    configuration["offset"] = json!({"support":"range","minimum":0,"maximum":200});
    let report = json!({
        "coordinator_instance_id": instance, "catalog_id": a.rig, "configuration": configuration,
        "filter_names": {"filter-2":"Ha"}, "camera_defaults": {"gain": 100, "offset": 30},
        "optics": {"sensor_width_px": 6248, "sensor_height_px": 4176, "pixel_size_um": 3.76, "focal_length_mm": 250.0, "aperture_mm": 51.0, "rotation": {"mode":"rotator"}},
        "site": {"latitude_degrees": 34.2, "longitude_degrees": -118.3, "elevation_meters": 400.0},
        "horizon": null, "limits": null, "reported_at_ms": 1_700_000_000_000u64,
    });
    let (status, reported) = call(
        &a.f.app,
        "PUT",
        &format!("/rigs/{}/equipment", a.rig),
        report,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reported}");

    let path = format!(
        "/rigs/{}/program?coordinator_instance_id={instance}&catalog_id={}",
        a.rig, a.rig
    );
    let (status, _, refused) = raw_get(&a.f.app, &path, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("Update the Director plugin to follow C/2025 A6 (Lemmon)"),
        "{refused}"
    );

    let response =
        a.f.app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/director/v1{path}"))
                    .header(
                        "x-psf-guard-plugin-capabilities",
                        "director_project_meridian_v1,director_comet_tracks_v1",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    let pulled: Value = serde_json::from_slice(&bytes).unwrap();
    let targets = pulled["data"]["program"]["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 1, "{pulled}");
    let track = targets[0]["track"].as_array().unwrap();
    assert!(track.len() >= 2, "{pulled}");
    let first = &track[0];
    let last = &track[track.len() - 1];
    let store = a.f.state.director.as_ref().unwrap().writer.lock().unwrap();
    let activated = store.activation(a.project).unwrap().unwrap();
    let rig = activated.rigs.iter().find(|r| r.rig_id == a.rig).unwrap();
    let framing = rig.targets[0].comet.as_ref().unwrap();
    assert!(framing.offset_mas[0] < 0 && framing.offset_mas[1] < 0);
    let orbits = psf_guard_director::comet_track::CometOrbits::load(&a.f.state.astrometry);
    for sample in [first, last] {
        let at = sample["at_ms"].as_u64().unwrap();
        let nucleus = orbits.position_at(&framing.name, at).unwrap();
        let center = psf_guard_director_core::visibility::IcrsPosition {
            ra_degrees: sample["icrs_ra_mas"].as_f64().unwrap() / 3_600_000.0,
            dec_degrees: sample["icrs_dec_mas"].as_f64().unwrap() / 3_600_000.0,
        };
        let offset = psf_guard_director_core::framing::TangentPlane::at(nucleus)
            .unwrap()
            .project(center)
            .unwrap();
        for (actual, expected) in offset.into_iter().zip(framing.offset_mas) {
            assert!((actual * 3_600_000.0 - f64::from(expected)).abs() < 2.0);
        }
    }
    assert_ne!(
        (&first["icrs_ra_mas"], &first["icrs_dec_mas"]),
        (&last["icrs_ra_mas"], &last["icrs_dec_mas"]),
        "the comet moves over the program: {pulled}"
    );
}
