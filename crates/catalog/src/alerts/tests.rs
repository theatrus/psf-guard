use super::*;
use crate::test_host::TestFileCatalog;

fn destination(kind: DestinationKind, url: &str) -> Destination {
    Destination {
        id: "phone".into(),
        name: " Phone ".into(),
        kind,
        url: format!(" {url} "),
        token: Some("  ".into()),
        on: true,
        pairing: None,
    }
}

fn settings() -> AlertSettings {
    AlertSettings {
        destinations: vec![destination(DestinationKind::Ntfy, "https://ntfy.sh/rig")],
        frames_turning_bad: FramesTurningBad {
            on: true,
            frames: 3,
        },
        goal_reached: GoalReached { on: true },
        stacks_refreshed: StacksRefreshed::default(),
        tonights_plan: TonightsPlan::default(),
        server_address: Some("https://guard.example.net/".into()),
    }
}

#[test]
fn saved_settings_are_trimmed_and_kept_in_range() {
    let mut raw = settings();
    raw.frames_turning_bad.frames = 99;
    let checked = raw.checked().unwrap();
    assert_eq!(checked.frames_turning_bad.frames, MAX_BAD_FRAMES);
    assert_eq!(checked.destinations[0].name, "Phone");
    assert_eq!(checked.destinations[0].url, "https://ntfy.sh/rig");
    assert_eq!(checked.destinations[0].token, None, "a blank token is none");
    assert_eq!(
        checked.server_address.as_deref(),
        Some("https://guard.example.net")
    );

    let mut blank = settings();
    blank.server_address = Some("  ".into());
    blank.frames_turning_bad.frames = 0;
    let blank = blank.checked().unwrap();
    assert_eq!(blank.server_address, None);
    assert_eq!(blank.frames_turning_bad.frames, MIN_BAD_FRAMES);
}

#[test]
fn unusable_destinations_are_refused_with_their_name() {
    let mut local_ntfy = settings();
    local_ntfy.destinations = vec![destination(DestinationKind::Ntfy, "http://192.168.1.5/rig")];
    assert!(
        local_ntfy.checked().is_ok(),
        "a local ntfy server may use http"
    );

    let mut discord = settings();
    discord.destinations = vec![destination(
        DestinationKind::Discord,
        "http://discord.com/api/webhooks/1/x",
    )];
    let error = discord.checked().unwrap_err();
    assert!(error.starts_with("Phone: "), "{error}");
    assert!(error.contains("https://"), "{error}");

    let mut no_scheme = settings();
    no_scheme.destinations = vec![destination(DestinationKind::Webhook, "example.net/hook")];
    assert!(no_scheme.checked().is_err());

    let mut file = settings();
    file.destinations = vec![destination(DestinationKind::Webhook, "file:///etc/passwd")];
    assert!(file.checked().is_err());

    let mut twins = settings();
    twins.destinations.push(twins.destinations[0].clone());
    assert!(twins.checked().unwrap_err().contains("its own id"));

    let mut address = settings();
    address.server_address = Some("guard.local".into());
    assert!(address.checked().unwrap_err().starts_with("Server address"));
}

#[test]
fn nothing_is_on_without_an_alert_and_a_destination() {
    assert!(settings().any_on());
    assert!(!AlertSettings::default().any_on());
    let mut no_alert = settings();
    no_alert.frames_turning_bad.on = false;
    no_alert.goal_reached.on = false;
    assert!(!no_alert.any_on());
    let mut destination_off = settings();
    destination_off.destinations[0].on = false;
    assert!(!destination_off.any_on());
}

#[test]
fn tonights_plan_alone_starts_no_database_job() {
    let mut plan_only = settings();
    plan_only.frames_turning_bad.on = false;
    plan_only.goal_reached.on = false;
    plan_only.tonights_plan.on = true;
    assert!(plan_only.any_on());
    assert!(plan_only.sends_tonights_plan());
    assert!(!plan_only.catalog_alerts_on());
    plan_only.destinations[0].on = false;
    assert!(!plan_only.sends_tonights_plan());

    // The lead is kept within six hours, and an older registry block reads
    // as an hour.
    plan_only.tonights_plan.minutes_before_dusk = 100_000;
    let checked = plan_only.checked().unwrap();
    assert_eq!(
        checked.tonights_plan.minutes_before_dusk,
        MAX_MINUTES_BEFORE_DUSK
    );
    let older: AlertSettings = serde_json::from_value(serde_json::json!({
        "tonights_plan": { "on": true }
    }))
    .unwrap();
    assert_eq!(older.tonights_plan.minutes_before_dusk, 60);
}

#[test]
fn a_registry_block_from_a_later_release_reads_as_off() {
    let registry: psf_guard_core::db_registry::DbRegistry =
        serde_json::from_value(serde_json::json!({
            "schema_version": 2,
            "databases": [],
            "alerts": {"destinations": [{"id": "a", "name": "Pager", "kind": "pager", "url": "x"}]}
        }))
        .unwrap();
    assert_eq!(registry.alerts, None);
}

fn frame(captured: i64, reason: Option<&str>) -> Frame {
    Frame {
        captured,
        reason: reason.map(str::to_owned),
        image_id: psf_stacking::ids::ImageId(captured as i32),
    }
}

#[test]
fn a_streak_is_the_run_of_bad_frames_at_the_head() {
    let frames = [
        frame(500, Some("Likely clouds")),
        frame(400, Some("Max HFR")),
        frame(300, Some("Likely clouds")),
        frame(200, None),
        frame(100, Some("Likely clouds")),
    ];
    assert_eq!(
        bad_streak(&frames, 3),
        Some(Streak {
            count: 3,
            newest: 500,
            newest_image_id: psf_stacking::ids::ImageId(500),
            oldest: 300,
            reason: "Likely clouds".into(),
        })
    );
    assert_eq!(bad_streak(&frames, 4), None);
    // A passing newest frame ends any streak.
    assert_eq!(bad_streak(&frames[3..], 1), None);
}

#[test]
fn reasons_read_in_a_few_words() {
    assert_eq!(
        short_reason("[Auto] Max HFR - 3.46 px over limit 2"),
        "Max HFR"
    );
    assert_eq!(
        short_reason("[Auto] Astrometry: Off target - score 0.20; [Auto] Min stars - 9"),
        "Astrometry: Off target"
    );
    assert_eq!(rejected_reason(Some("Star Count")), "Star Count");
    assert_eq!(rejected_reason(Some(" ")), "Rejected");
    assert_eq!(rejected_reason(None), "Rejected");
}

#[test]
fn a_frame_is_bad_as_the_recommended_and_clouded_selections_pick_it() {
    assert_eq!(bad_reason(None, None), None);
    assert_eq!(
        bad_reason(None, Some(&IssueCategory::FocusDrift)),
        None,
        "a warning alone is not bad"
    );
    assert_eq!(
        bad_reason(None, Some(&IssueCategory::LikelyClouds)).as_deref(),
        Some("Likely clouds")
    );
    assert_eq!(
        bad_reason(
            Some("[Auto] Soft stars - HFR 4.0 px"),
            Some(&IssueCategory::LikelyClouds)
        )
        .as_deref(),
        Some("Soft stars")
    );
}

#[test]
fn changes_settle_before_a_check_and_the_look_repeats() {
    let start = Instant::now();
    let mut queue = Queue::default();
    assert_eq!(next_check(&mut queue, start), Step::Exit);

    queue.changes.touch(start);
    assert_eq!(next_check(&mut queue, start), Step::Sleep(SETTLE));
    assert_eq!(
        next_check(&mut queue, start + SETTLE),
        Step::Run(Check::Changes)
    );
    assert_eq!(next_check(&mut queue, start + SETTLE), Step::Exit);

    // A change due first runs first. Any check clears the look: the
    // check sets the next one while an alert is on.
    queue.look_at = Some(start + LOOK_EVERY);
    queue.changes.touch(start);
    assert_eq!(
        next_check(&mut queue, start + SETTLE),
        Step::Run(Check::Changes)
    );
    assert_eq!(next_check(&mut queue, start + SETTLE), Step::Exit);

    // The look runs when due.
    queue.look_at = Some(start + LOOK_EVERY);
    assert_eq!(next_check(&mut queue, start), Step::Sleep(LOOK_EVERY));
    assert_eq!(
        next_check(&mut queue, start + LOOK_EVERY),
        Step::Run(Check::Look)
    );
    assert!(!has_work(&queue));
}

struct Catalog {
    _temp: tempfile::TempDir,
    ctx: TestFileCatalog,
}

fn catalog() -> Catalog {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("catalog.sqlite");
    psf_stacking::ts_schema::create_fresh_db(&database).unwrap();
    let images = temp.path().join("images");
    std::fs::create_dir_all(&images).unwrap();
    let ctx = TestFileCatalog::open(&database, &temp.path().join("cache"))
        .named("obs", "Observatory")
        .with_images(vec![images]);
    ctx.catalog
        .db()
        .lock()
        .unwrap()
        .execute_batch(
            "INSERT INTO project (Id, profileId, name, isMosaic, flatsHandling)
                 VALUES (1, 'p', 'Autumn', 0, 0);
             INSERT INTO target (Id, name, active, epochcode, projectId)
                 VALUES (2, 'M31', 1, 0, 1);",
        )
        .unwrap();
    Catalog { _temp: temp, ctx }
}

impl Catalog {
    /// A Ha frame captured at `captured`, rejected when `rejected`.
    fn add_frame(&self, id: i32, captured: i64, rejected: bool) {
        self.ctx
            .catalog
            .db()
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO acquiredimage
                    (Id, projectId, targetId, acquireddate, filtername, gradingStatus,
                     metadata, rejectreason, profileId)
                 VALUES (?1, 1, 2, ?2, 'Ha', ?3, '{}', ?4, 'p')",
                rusqlite::params![
                    id,
                    captured,
                    if rejected { 2 } else { 0 },
                    rejected.then_some("Star Count"),
                ],
            )
            .unwrap();
    }

    fn check(&self, memory: &mut Memory, now: i64) -> Vec<Alert> {
        let mut settings = settings().checked().unwrap();
        settings.goal_reached.on = false;
        let looked = Looked {
            catalog_changed: true,
            stack_work: &stacks::StackWork::default(),
        };
        check_catalog(&self.ctx, &settings, memory, now, looked).unwrap()
    }
}

#[test]
fn bad_frames_alert_once_per_streak() {
    let catalog = catalog();
    let now = 1_800_000_000;
    let minute = 60;
    let mut memory = Memory::default();
    catalog.add_frame(1, now - 60 * minute, false);
    catalog.add_frame(2, now - 50 * minute, true);
    catalog.add_frame(3, now - 40 * minute, true);
    assert!(
        catalog.check(&mut memory, now).is_empty(),
        "two are not three"
    );

    catalog.add_frame(4, now - 30 * minute, true);
    let alerts = catalog.check(&mut memory, now);
    assert_eq!(alerts.len(), 1);
    let alert = &alerts[0];
    assert_eq!(alert.event, "frames_turning_bad");
    // Chatstronomy routes it to the rig that captured the newest frame.
    assert_eq!(alert.profile_id.as_deref(), Some("p"));
    assert_eq!(alert.title, "M31: Ha frames are failing");
    assert_eq!(
        alert.message,
        "The last 3 Ha frames of M31 (Autumn) failed screening. Main reason: Star Count. \
         The newest was captured 30 minutes ago."
    );
    assert_eq!(alert.database, "Observatory");
    assert_eq!(
        alert.link.as_deref(),
        Some("https://guard.example.net/#/sequence?db=obs&project=1&target=2")
    );

    // More bad frames of the same streak send nothing.
    catalog.add_frame(5, now - 20 * minute, true);
    assert!(catalog.check(&mut memory, now).is_empty());

    // A passing frame, then three bad ones: a new streak.
    catalog.add_frame(6, now - 15 * minute, false);
    catalog.add_frame(7, now - 10 * minute, true);
    catalog.add_frame(8, now - 5 * minute, true);
    assert!(catalog.check(&mut memory, now).is_empty());
    catalog.add_frame(9, now - minute, true);
    assert_eq!(catalog.check(&mut memory, now).len(), 1);
}

#[test]
fn a_long_streak_alerts_again_after_six_hours_only_for_new_frames() {
    let catalog = catalog();
    let start = 1_800_000_000;
    let mut memory = Memory::default();
    for id in 1..=3 {
        catalog.add_frame(id, start - 60 * i64::from(4 - id), true);
    }
    assert_eq!(catalog.check(&mut memory, start).len(), 1);
    let later = start + REPEAT_AFTER;
    // No new frames: nothing to say, however long it has been.
    assert!(catalog.check(&mut memory, later).is_empty());
    catalog.add_frame(4, later - 60, true);
    assert_eq!(catalog.check(&mut memory, later).len(), 1);
}

#[test]
fn an_old_night_sends_nothing() {
    let catalog = catalog();
    let now = 1_800_000_000;
    let mut memory = Memory::default();
    for id in 1..=3 {
        catalog.add_frame(id, now - FRESH - 60 * i64::from(id), true);
    }
    assert!(catalog.check(&mut memory, now).is_empty());
}

fn goal(target_id: psf_stacking::ids::TargetId, plans: &[(i32, i32)]) -> TargetGoal {
    TargetGoal {
        target_id,
        target_name: format!("T{target_id}"),
        project_id: psf_stacking::ids::ProjectId(1),
        project_name: "Autumn".into(),
        profile_id: Some("p".into()),
        plans: plans
            .iter()
            .map(|(desired, accepted)| ("Ha".to_owned(), *desired, *accepted))
            .collect(),
    }
}

#[test]
fn a_goal_alerts_when_reached_after_a_silent_baseline() {
    let catalog = catalog();
    let settings = settings().checked().unwrap();
    let now = 1_800_000_000;
    let mut memory = Memory::default();
    let done_long_ago = goal(psf_stacking::ids::TargetId(1), &[(10, 10)]);
    let underway = goal(psf_stacking::ids::TargetId(2), &[(10, 9)]);

    let alerts = check_goals(
        &catalog.ctx,
        &settings,
        &[done_long_ago.clone(), underway.clone()],
        &mut memory,
        now,
    );
    assert!(alerts.is_empty(), "the first check records a baseline");

    let reached = goal(psf_stacking::ids::TargetId(2), &[(10, 10)]);
    let alerts = check_goals(
        &catalog.ctx,
        &settings,
        &[done_long_ago.clone(), reached.clone()],
        &mut memory,
        now + 60,
    );
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].title, "T2: goal reached");
    assert_eq!(
        alerts[0].message,
        "T2 (Autumn) has every accepted frame its plans ask for: Ha 10/10."
    );
    assert_eq!(
        alerts[0].link.as_deref(),
        Some("https://guard.example.net/#/grid?db=obs&project=1&target=2")
    );
    assert!(check_goals(
        &catalog.ctx,
        &settings,
        &[done_long_ago.clone(), reached.clone()],
        &mut memory,
        now + 120
    )
    .is_empty());

    // Dropping below the goal and reaching it again alerts again.
    check_goals(
        &catalog.ctx,
        &settings,
        &[done_long_ago.clone(), underway],
        &mut memory,
        now + 180,
    );
    assert_eq!(
        check_goals(
            &catalog.ctx,
            &settings,
            &[done_long_ago.clone(), reached.clone()],
            &mut memory,
            now + 240,
        )
        .len(),
        1
    );

    // Memory older than a day starts a new baseline.
    memory.complete.clear();
    assert!(check_goals(
        &catalog.ctx,
        &settings,
        &[done_long_ago, reached],
        &mut memory,
        now + 240 + GOAL_MEMORY_FOR + 1,
    )
    .is_empty());
}

#[test]
fn a_target_without_plans_has_no_goal() {
    assert!(!goal(psf_stacking::ids::TargetId(1), &[]).complete());
    assert!(goal(psf_stacking::ids::TargetId(1), &[(5, 6), (3, 3)]).complete());
    assert!(!goal(psf_stacking::ids::TargetId(1), &[(5, 6), (3, 2)]).complete());
}

#[test]
fn goals_are_read_from_the_exposure_plans() {
    let catalog = catalog();
    catalog
        .ctx
        .catalog
        .db()
        .lock()
        .unwrap()
        .execute_batch(
            "INSERT INTO exposuretemplate (Id, profileId, name, filtername, gain, offset,
                 bin, readoutmode, twilightlevel, moonavoidanceenabled,
                 moonavoidanceseparation, moonavoidancewidth, maximumhumidity,
                 defaultexposure)
                 VALUES (5, 'p', 'Ha', 'Ha', 100, 10, 1, 0, 0, 0, 0, 0, 0, 300);
             INSERT INTO exposureplan (Id, profileId, exposure, desired, acquired,
                 accepted, targetid, exposureTemplateId, enabled)
                 VALUES (8, 'p', 300, 20, 25, 20, 2, 5, 1),
                        (9, 'p', 300, 0, 0, 0, 2, 5, 1),
                        (10, 'p', 600, 30, 0, 0, 2, 5, 0);",
        )
        .unwrap();
    let conn = open_read_only(&catalog.ctx).unwrap();
    let goals = target_goals(&conn).unwrap();
    assert_eq!(
        goals,
        vec![TargetGoal {
            target_id: psf_stacking::ids::TargetId(2),
            target_name: "M31".into(),
            project_id: psf_stacking::ids::ProjectId(1),
            project_name: "Autumn".into(),
            profile_id: Some("p".into()),
            plans: vec![("Ha".into(), 20, 20)],
        }]
    );
    assert!(catalog_mark(&catalog.ctx).is_some());
}

#[test]
fn memory_survives_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cache").join(MEMORY_FILE);
    assert_eq!(Memory::load(&path), Memory::default());
    let memory = Memory {
        goals_checked_at: Some(7),
        complete: [psf_stacking::ids::TargetId(3)].into_iter().collect(),
        bad: [(
            "2:Ha".to_owned(),
            BadAlert {
                sent_at: 5,
                newest_capture: 4,
            },
        )]
        .into_iter()
        .collect(),
        stacks: stacks::StacksMemory::default(),
    };
    memory.save(&path).unwrap();
    assert_eq!(Memory::load(&path), memory);
    assert!(!partial_path(&path).exists());
}

#[test]
fn an_alert_no_destination_took_is_tried_again() {
    let catalog = catalog();
    let now = 1_800_000_000;
    let mut memory = Memory::default();
    for id in 1..=3 {
        catalog.add_frame(id, now - 60 * i64::from(4 - id), true);
    }
    let before = memory.clone();
    let alerts = catalog.check(&mut memory, now);
    assert_eq!(alerts.len(), 1);
    memory.forget(&alerts[0].key, &before);
    assert_eq!(memory.bad, before.bad);
    assert_eq!(catalog.check(&mut memory, now + 300).len(), 1, "sent again");

    // A goal forgotten is announced again.
    let mut goals = Memory {
        goals_checked_at: Some(now),
        complete: [psf_stacking::ids::TargetId(2)].into_iter().collect(),
        ..Memory::default()
    };
    goals.forget(
        &AlertKey::Goal(psf_stacking::ids::TargetId(2)),
        &Memory::default(),
    );
    assert!(goals.complete.is_empty());
}
