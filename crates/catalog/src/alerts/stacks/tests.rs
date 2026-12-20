use super::*;
use crate::test_host::TestFileCatalog;

use psf_guard_core::alert_settings::{AlertSettings, Destination, StacksRefreshed};

const HOUR: i64 = 3600;
/// Midnight of the test night.
const NIGHT: i64 = 1_800_000_000;

struct Catalog {
    _temp: tempfile::TempDir,
    ctx: TestFileCatalog,
}

/// Project 1 "Autumn" (profile p) holds M31 (2) and M33 (3); project 4
/// "Spring" (profile q) holds M81 (5).
fn catalog() -> Catalog {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("catalog.sqlite");
    psf_stacking::ts_schema::create_fresh_db(&database).unwrap();
    let ctx = TestFileCatalog::open(&database, &temp.path().join("cache"))
        .named("obs", "Observatory")
        .with_images(vec![temp.path().to_path_buf()]);
    ctx.catalog
        .db()
        .lock()
        .unwrap()
        .execute_batch(
            "INSERT INTO project (Id, profileId, name, isMosaic, flatsHandling)
                 VALUES (1, 'p', 'Autumn', 0, 0), (4, 'q', 'Spring', 0, 0);
             INSERT INTO target (Id, name, active, epochcode, projectId)
                 VALUES (2, 'M31', 1, 0, 1), (3, 'M33', 1, 0, 1), (5, 'M81', 1, 0, 4);",
        )
        .unwrap();
    Catalog { _temp: temp, ctx }
}

impl Catalog {
    fn add_frame(&self, id: i32, project: i32, target: i32, captured: i64) {
        self.ctx
            .catalog
            .db()
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO acquiredimage
                    (Id, projectId, targetId, acquireddate, filtername, gradingStatus,
                     metadata, profileId)
                 VALUES (?1, ?2, ?3, ?4, 'Ha', 0, '{}', 'p')",
                rusqlite::params![id, project, target, captured],
            )
            .unwrap();
    }

    fn check(
        &self,
        send: StacksMessages,
        memory: &mut StacksMemory,
        now: i64,
        work: &StackWork,
        stacks: Vec<TargetStacks>,
    ) -> Vec<Alert> {
        let settings = AlertSettings {
            destinations: vec![Destination {
                id: "phone".into(),
                name: "Phone".into(),
                kind: DestinationKind::Ntfy,
                url: "https://ntfy.sh/rig".into(),
                token: None,
                on: true,
                pairing: None,
            }],
            stacks_refreshed: StacksRefreshed { on: true, send },
            server_address: Some("https://guard.example.net".into()),
            ..AlertSettings::default()
        };
        let conn = super::super::open_read_only(&self.ctx).unwrap();
        check_read(&self.ctx, &conn, &settings, memory, now, work, |_| stacks).unwrap()
    }
}

fn stacks(project_id: i32, target_id: i32, name: &str, filters: &[(&str, f64)]) -> TargetStacks {
    TargetStacks {
        project_id: psf_stacking::ids::ProjectId(project_id),
        target_id: psf_stacking::ids::StackTarget(target_id),
        target_name: name.into(),
        filters: filters
            .iter()
            .map(|(filter, seconds)| {
                // Five-minute frames.
                let integration = Integration {
                    seconds: *seconds,
                    frames: (*seconds / 300.0).round() as usize,
                };
                ((*filter).to_owned(), integration)
            })
            .collect(),
    }
}

fn idle() -> StackWork {
    StackWork::default()
}

#[test]
fn a_targets_night_is_announced_once_its_stacks_settle() {
    let catalog = catalog();
    let mut memory = StacksMemory::default();
    let before = vec![stacks(
        1,
        2,
        "M31",
        &[("Ha", 2.0 * 3600.0), ("OIII", 3000.0)],
    )];
    // The first check takes what exists as a baseline.
    let first = catalog.check(
        StacksMessages::EachTarget,
        &mut memory,
        NIGHT - 6 * HOUR,
        &idle(),
        before,
    );
    assert!(first.is_empty());

    for (id, hour) in (0..4).zip([1, 2, 3, 4]) {
        catalog.add_frame(id, 1, 2, NIGHT + hour * HOUR);
    }
    let after = || {
        vec![stacks(
            1,
            2,
            "M31",
            &[("Ha", 3.0 * 3600.0 + 1200.0), ("OIII", 3000.0)],
        )]
    };
    let newest = NIGHT + 4 * HOUR;
    // A refresh is still queued for the project: wait.
    let busy = StackWork::for_projects([psf_stacking::ids::ProjectId(1)]);
    assert!(catalog
        .check(
            StacksMessages::EachTarget,
            &mut memory,
            newest + 2 * HOUR,
            &busy,
            after()
        )
        .is_empty());
    // Frames arrived 30 minutes ago: the night may go on.
    assert!(catalog
        .check(
            StacksMessages::EachTarget,
            &mut memory,
            newest + 30 * 60,
            &idle(),
            vec![]
        )
        .is_empty());

    let sent = catalog.check(
        StacksMessages::EachTarget,
        &mut memory,
        newest + QUIET,
        &idle(),
        vec![],
    );
    assert_eq!(sent.len(), 1);
    let alert = &sent[0];
    assert_eq!(alert.event, "stacks_refreshed");
    assert_eq!(alert.title, "M31: stacks refreshed");
    assert_eq!(
        alert.message,
        "M31 (Autumn) gained 1h 20m and now has 4h 10m: Ha 3h 20m (+1h 20m), OIII 50m."
    );
    assert_eq!(alert.profile_id.as_deref(), Some("p"));
    assert_eq!(
        alert.link.as_deref(),
        Some("https://guard.example.net/#/stacks?db=obs&project=1&target=2")
    );
    // Nothing more until the stacks grow again.
    assert!(catalog
        .check(
            StacksMessages::EachTarget,
            &mut memory,
            newest + 3 * HOUR,
            &idle(),
            after()
        )
        .is_empty());
}

#[test]
fn a_night_that_pauses_sends_once_and_the_rest_comes_the_next_day() {
    let catalog = catalog();
    let mut memory = StacksMemory::default();
    let send = StacksMessages::EachTarget;
    catalog.check(
        send,
        &mut memory,
        NIGHT,
        &idle(),
        vec![stacks(1, 2, "M31", &[("Ha", 600.0)])],
    );
    catalog.add_frame(1, 1, 2, NIGHT + HOUR);
    let first = catalog.check(
        send,
        &mut memory,
        NIGHT + 3 * HOUR,
        &idle(),
        vec![stacks(1, 2, "M31", &[("Ha", 1200.0)])],
    );
    assert_eq!(first.len(), 1);
    // Clouds clear and the rig carries on: the next growth waits out the
    // twelve hours since the first message.
    catalog.add_frame(2, 1, 2, NIGHT + 4 * HOUR);
    let later = vec![stacks(1, 2, "M31", &[("Ha", 1800.0)])];
    assert!(catalog
        .check(send, &mut memory, NIGHT + 6 * HOUR, &idle(), later)
        .is_empty());
    let next_day = catalog.check(send, &mut memory, NIGHT + 15 * HOUR, &idle(), vec![]);
    assert_eq!(next_day.len(), 1);
    assert!(
        next_day[0].message.contains("Ha 30m (+10m)"),
        "{}",
        next_day[0].message
    );
}

#[test]
fn a_summary_lists_every_target_once_the_whole_database_settles() {
    let catalog = catalog();
    let mut memory = StacksMemory::default();
    let send = StacksMessages::Summary;
    catalog.check(
        send,
        &mut memory,
        NIGHT,
        &idle(),
        vec![stacks(1, 2, "M31", &[("Ha", 600.0)])],
    );
    catalog.add_frame(1, 1, 2, NIGHT + HOUR);
    catalog.add_frame(2, 1, 3, NIGHT + 2 * HOUR);
    catalog.add_frame(3, 4, 5, NIGHT + 3 * HOUR);
    let grown = vec![
        stacks(1, 2, "M31", &[("Ha", 1200.0)]),
        stacks(1, 3, "M33", &[("Ha", 3600.0)]),
        stacks(4, 5, "M81", &[("L", 1800.0)]),
    ];
    // M81's project still stacks: the summary waits for the whole database.
    assert!(catalog
        .check(
            send,
            &mut memory,
            NIGHT + 5 * HOUR,
            &StackWork::for_projects([psf_stacking::ids::ProjectId(4)]),
            grown
        )
        .is_empty());
    let sent = catalog.check(send, &mut memory, NIGHT + 5 * HOUR, &idle(), vec![]);
    assert_eq!(sent.len(), 1);
    let summary = &sent[0];
    assert_eq!(summary.title, "Observatory: stacks refreshed for 3 targets");
    assert_eq!(
        summary.message,
        "M33 (Autumn): gained 1h, now 1h. Ha 1h (+1h).\n\
         M81 (Spring): gained 30m, now 30m. L 30m (+30m).\n\
         M31 (Autumn): gained 10m, now 20m. Ha 20m (+10m)."
    );
    // Two profiles: no single telescope to post in.
    assert_eq!(summary.profile_id, None);
    assert_eq!(summary.target, None);
    assert_eq!(
        summary.key,
        AlertKey::Stacks([2, 3, 5].map(psf_stacking::ids::StackTarget).to_vec())
    );
    assert!(catalog
        .check(send, &mut memory, NIGHT + 6 * HOUR, &idle(), vec![])
        .is_empty());
}

#[test]
fn stacks_grown_from_an_old_night_send_nothing() {
    let catalog = catalog();
    let mut memory = StacksMemory::default();
    let send = StacksMessages::EachTarget;
    catalog.check(send, &mut memory, NIGHT, &idle(), vec![]);
    // An import of frames from two weeks ago, stacked now.
    catalog.add_frame(1, 1, 2, NIGHT - 14 * 24 * HOUR);
    let imported = vec![stacks(1, 2, "M31", &[("Ha", 7200.0)])];
    assert!(catalog
        .check(send, &mut memory, NIGHT + 2 * HOUR, &idle(), imported)
        .is_empty());
    // Tonight's frames are announced with only what tonight added.
    catalog.add_frame(2, 1, 2, NIGHT + 3 * HOUR);
    let tonight = vec![stacks(1, 2, "M31", &[("Ha", 7800.0)])];
    let sent = catalog.check(send, &mut memory, NIGHT + 5 * HOUR, &idle(), tonight);
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].message.contains("gained 10m"),
        "{}",
        sent[0].message
    );
}

#[test]
fn an_undelivered_message_is_sent_again_at_the_next_check() {
    let catalog = catalog();
    let mut memory = StacksMemory::default();
    let send = StacksMessages::EachTarget;
    catalog.check(send, &mut memory, NIGHT, &idle(), vec![]);
    catalog.add_frame(1, 1, 2, NIGHT + HOUR);
    let before = memory.clone();
    let grown = vec![stacks(1, 2, "M31", &[("Ha", 600.0)])];
    let sent = catalog.check(send, &mut memory, NIGHT + 3 * HOUR, &idle(), grown);
    assert_eq!(sent.len(), 1);
    let AlertKey::Stacks(targets) = &sent[0].key else {
        panic!("a stacks key");
    };
    memory.forget(targets, &before);
    let again = catalog.check(send, &mut memory, NIGHT + 3 * HOUR + 300, &idle(), vec![]);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].message, sent[0].message);
}

#[test]
fn frames_without_exposure_times_are_counted_instead() {
    let catalog = catalog();
    let mut memory = StacksMemory::default();
    let send = StacksMessages::EachTarget;
    let frames = |count| TargetStacks {
        filters: [(
            "B".to_owned(),
            Integration {
                seconds: 0.0,
                frames: count,
            },
        )]
        .into_iter()
        .collect(),
        ..stacks(1, 2, "M31", &[])
    };
    catalog.check(send, &mut memory, NIGHT, &idle(), vec![frames(1)]);
    catalog.add_frame(1, 1, 2, NIGHT + HOUR);
    let sent = catalog.check(
        send,
        &mut memory,
        NIGHT + 3 * HOUR,
        &idle(),
        vec![frames(3)],
    );
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].message,
        "M31 (Autumn) gained 2 frames and now has 3 frames: B 3 frames (+2 frames)."
    );
}

#[test]
fn durations_read_as_hours_and_minutes() {
    assert_eq!(duration(25.0), "25s");
    assert_eq!(duration(45.0 * 60.0), "45m");
    assert_eq!(duration(2.0 * 3600.0), "2h");
    assert_eq!(duration(2.0 * 3600.0 + 5.0 * 60.0 + 20.0), "2h 5m");
}
