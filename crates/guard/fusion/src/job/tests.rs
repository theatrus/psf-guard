use super::*;
use crate::host::Fusion;
use crate::model::{FusedProjectDraft, FusedTargetDraft, Member, TargetMember};
use psf_guard_stack_preview::finished::finished_stacks;
use psf_guard_stack_preview::test_host::{TestCatalog, TestHost};
use psf_guard_stack_preview::test_stacks::{
    finished_entry, keep_finished, ready_group, stack_file,
};
use psf_stacking::fuse::Cover;
use psf_stacking::stacking::StackFrameDecision;
use std::path::Path;

/// The test host is another crate's, so its fused projects are kept here.
/// Each lives as long as the tests do.
static FUSIONS: Mutex<Vec<(usize, &'static Fusion<TestHost>)>> = Mutex::new(Vec::new());

fn key(state: &TestHost) -> usize {
    Arc::as_ptr(&state.shutdown) as usize
}

impl FusionHost for TestHost {
    fn fusion(&self) -> &Fusion<Self> {
        let fusions = FUSIONS.lock().unwrap();
        fusions
            .iter()
            .rev()
            .find(|(host, _)| *host == key(self))
            .expect("a host made by `server`")
            .1
    }
}

const SIZE: (usize, usize) = (600, 440);

/// Two rigs with one target of the same field, whose fused projects are
/// kept in `folder`.
pub(crate) fn server(folder: &Path) -> Arc<TestHost> {
    let state = TestHost::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    state.databases.write().unwrap().clear();
    std::fs::write(folder.join("config.json"), "{}").unwrap();
    state.registry.set_path(Some(folder.join("config.json")));
    for rig in ["long", "short"] {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO project(Id,name,profileId,guid)
                 VALUES(1,'Field','profile','{rig}-project');
             CREATE TABLE psf_guard_project_processing(project_key TEXT PRIMARY KEY,
                 split_exposure_groups INTEGER NOT NULL,split_chosen INTEGER);
             INSERT INTO psf_guard_project_processing VALUES('guid:{rig}-project',0,1);
             INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
                 VALUES(1,'Target',1,1,5.5333,22,0,0,100,'{rig}-target');
             INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,
                                       filtername,guid)
                 VALUES(1,1,1,1,'{{}}',1767232800,'Ha','{rig}-frame');"
        ))
        .unwrap();
        let mut catalog = TestCatalog::new_for_test(conn);
        catalog.catalog.id = DatabaseId::from(rig);
        catalog.catalog.name = format!("{rig} rig");
        catalog.use_storage_for_test(&folder.join(rig));
        state
            .databases
            .write()
            .unwrap()
            .insert(DatabaseId::from(rig), Arc::new(catalog));
    }
    let fusion: &'static Fusion<TestHost> = Box::leak(Box::new(Fusion::new(folder)));
    let state = Arc::new(state);
    FUSIONS.lock().unwrap().push((key(&state), fusion));
    state
}

/// Gives a rig finished stacks of these filters, placed on the sky as plate
/// solving would.
pub(crate) fn stacked(state: &TestHost, rig: &str, build: &str, filters: &[&str]) {
    let catalog = state.get_database(&DatabaseId::from(rig)).unwrap();
    let apart = if rig == "long" {
        (0.0, 0.0)
    } else {
        (24.0, -14.0)
    };
    let mut entries = Vec::new();
    for (at, filter) in filters.iter().enumerate() {
        let job = format!("{build}-{at}");
        let path = stack_file(&catalog, &job, 0);
        write_stack(&path, apart, (rig.len() * 7 + at) as u64);
        let mut group = ready_group(1, filter, 1);
        group.frames = vec![serde_json::from_value::<StackFrameDecision>(
            serde_json::json!({"image_id": 1, "disposition": "reference"}),
        )
        .unwrap()];
        entries.push(finished_entry(&job, group));
        let mut wcs =
            seiza::Wcs::from_center_scale_rotation((83.0, 22.0), (300.0, 220.0), 1.0, 0.0, false);
        wcs.crpix.0 += apart.0;
        wcs.crpix.1 += apart.1;
        state.fusion().known.keep(
            format!("{rig}-project/{job}/0/whole/{job}-revision"),
            Arc::new(KnownStack {
                lights: StackLights {
                    telescope: Some(format!("{rig} telescope")),
                    frames: vec![(psf_stacking::ids::ImageId(1), Some(format!("{rig}-frame")))],
                    nights: vec!["2026-01-01".into()],
                    ..StackLights::default()
                },
                solution: StackSolution {
                    wcs,
                    width: SIZE.0 as u32,
                    height: SIZE.1 as u32,
                },
            }),
        );
    }
    keep_finished(&catalog, ProjectId(1), entries);
}

fn write_stack(path: &Path, shift: (f64, f64), seed: u64) {
    let mut image = vec![0.0_f64; SIZE.0 * SIZE.1];
    for star in 0..70_usize {
        let at = (
            40.0 + ((star * 73) % 520) as f64 + 0.37 * (star % 3) as f64 + shift.0,
            40.0 + ((star * 131) % 360) as f64 + 0.21 * (star % 4) as f64 + shift.1,
        );
        let height = 1_500.0 + 400.0 * (star % 23) as f64;
        for dy in -6_i32..=6 {
            for dx in -6_i32..=6 {
                let (x, y) = (at.0.round() as i32 + dx, at.1.round() as i32 + dy);
                if x >= 0 && y >= 0 && (x as usize) < SIZE.0 && (y as usize) < SIZE.1 {
                    let r2 = (f64::from(x) - at.0).powi(2) + (f64::from(y) - at.1).powi(2);
                    image[y as usize * SIZE.0 + x as usize] += height * (-r2 / 4.5).exp();
                }
            }
        }
    }
    psf_stacking::test_support::write_frame_with(
        path,
        "LIGHT",
        SIZE,
        "2026-01-01T00:00:00",
        &[],
        |x, y| {
            1_000.0 + image[y * SIZE.0 + x] + 12.0 * psf_stacking::test_support::noise(x, y, seed)
        },
    );
}

pub(crate) fn draft() -> FusedProjectDraft {
    let rigs = ["long", "short"];
    FusedProjectDraft {
        name: "Field".into(),
        cover: Cover::OneFrame,
        mosaic: false,
        members: rigs
            .iter()
            .map(|rig| Member {
                catalog: DatabaseId::from(*rig),
                catalog_name: (*rig).into(),
                project: format!("{rig}-project"),
                project_name: "Field".into(),
            })
            .collect(),
        targets: vec![FusedTargetDraft {
            id: None,
            name: "Target".into(),
            panel: None,
            members: rigs
                .iter()
                .map(|rig| TargetMember {
                    catalog: DatabaseId::from(*rig),
                    target: format!("{rig}-target"),
                })
                .collect(),
        }],
    }
}

/// Runs the job on this thread, as its runner would.
pub(crate) fn fuse(state: &Arc<TestHost>, project: FusedProjectId, asked: bool) -> Status {
    let job = state.fusion().jobs.job(RUNNER);
    FuseWork::run(
        state,
        &RUNNER.to_string(),
        &job,
        Item { project, asked },
        &Stop::new(),
    );
    job.status()
}

#[test]
fn the_rigs_stacks_of_a_filter_are_fused_and_the_record_says_whose_they_are() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = crate::host::projects_to_change(&*state).unwrap();
    let store = &projects.store;
    let project = projects.create(&draft()).unwrap();

    // Neither rig has a stack yet.
    let status = fuse(&state, project.id, true);
    assert!(status.stopped[&project.id].contains("Build stacks"));

    // The rigs name one filter differently, and only one has the other.
    stacked(&state, "long", "a", &["Ha", "OIII"]);
    stacked(&state, "short", "b", &["H-alpha"]);
    let status = fuse(&state, project.id, true);
    assert!(status.failed.is_empty(), "{:?}", status.failed);
    assert!(status.stopped.is_empty(), "{:?}", status.stopped);
    assert_eq!(status.running, None);

    let stacks = store.stacks(project.id).unwrap();
    let seen: Vec<_> = stacks
        .iter()
        .map(|stack| (stack.filter.as_str(), stack.sources.len()))
        .collect();
    assert_eq!(seen, [("H-alpha", 2), ("OIII", 1)]);
    // The filters share a canvas, and so does the one with a single stack.
    assert_eq!(stacks[0].canvas, stacks[1].canvas);
    let sources = &stacks[0].sources;
    assert_eq!(sources[0].catalog_name, "long rig");
    assert_eq!(sources[0].telescope.as_deref(), Some("long telescope"));
    assert_eq!(sources[1].filter, "H-alpha");
    assert_eq!(sources[1].target.as_deref(), Some("short-target"));
    assert_eq!(sources[1].frames[0].guid.as_deref(), Some("short-frame"));
    let share: f64 = sources.iter().map(|source| source.share).sum();
    assert!((share - 1.0).abs() < 1e-6, "{share}");
    for stack in &stacks {
        let files = projects.catalog.files(stack.id);
        assert!(files.fits.is_file() && files.screen.is_file() && files.original.is_file());
    }
}

#[test]
fn only_a_filter_with_new_stacks_is_fused_again() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = crate::host::projects_to_change(&*state).unwrap();
    let store = &projects.store;
    let project = projects.create(&draft()).unwrap();
    stacked(&state, "long", "a", &["Ha", "OIII"]);
    stacked(&state, "short", "b", &["Ha"]);
    fuse(&state, project.id, true);
    let before = store.stacks(project.id).unwrap();

    fuse(&state, project.id, false);
    assert_eq!(store.stacks(project.id).unwrap(), before);

    stacked(&state, "short", "c", &["Ha"]);
    fuse(&state, project.id, false);
    let after = store.stacks(project.id).unwrap();
    assert_ne!(after[0].id, before[0].id);
    assert_eq!(after[1], before[1]);
    // The one it replaced is no longer listed, so the cleanup of stacks
    // removes it.
    let listed: Vec<String> = finished_stacks(&*projects.catalog, project.number)
        .unwrap()
        .into_iter()
        .map(|stack| stack.revision)
        .collect();
    let kept: Vec<String> = after.iter().map(|stack| stack.id.to_string()).collect();
    assert_eq!(listed, kept);
}

#[test]
fn a_missing_rig_leaves_the_finished_stacks() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = crate::host::projects_to_change(&*state).unwrap();
    let store = &projects.store;
    let project = projects.create(&draft()).unwrap();
    stacked(&state, "long", "a", &["Ha"]);
    stacked(&state, "short", "b", &["Ha"]);
    fuse(&state, project.id, true);
    let before = store.stacks(project.id).unwrap();

    state
        .databases
        .write()
        .unwrap()
        .remove(&DatabaseId::from("short"));
    stacked(&state, "long", "c", &["Ha"]);
    let status = fuse(&state, project.id, true);
    // The page explains it from the rigs, so no failure is kept.
    assert!(status.stopped.is_empty() && status.failed.is_empty());
    assert_eq!(store.stacks(project.id).unwrap(), before);
}

#[test]
fn requests_a_person_makes_come_first_and_changes_settle() {
    let mut queue = Queue::default();
    let now = Instant::now();
    let (left, right) = (FusedProjectId::new(), FusedProjectId::new());
    queue.change(left, now);
    assert!(matches!(queue.next(now), Step::Sleep(wait) if wait <= SETTLE));
    queue.ask(right);
    queue.ask(right);
    assert_eq!(
        queue.next(now),
        Step::Run(Item {
            project: right,
            asked: true
        })
    );
    assert_eq!(
        queue.next(now + SETTLE),
        Step::Run(Item {
            project: left,
            asked: false
        })
    );
    assert_eq!(queue.next(now + SETTLE), Step::Exit);
}

#[test]
fn only_old_folders_of_deleted_projects_are_swept() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = crate::host::projects_to_change(&*state).unwrap();
    let project = projects.create(&draft()).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(3 * 86_400);
    let place = |path: std::path::PathBuf, age: std::time::SystemTime| {
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("canvas.json"), b"canvas").unwrap();
        // Windows does not open a folder as a file.
        std::fs::set_times(&path, std::fs::FileTimes::new().set_modified(age)).unwrap();
        path
    };
    let gone = place(state.fusion().folder(FusedProjectId::new()), old);
    let fresh = place(
        state.fusion().folder(FusedProjectId::new()),
        std::time::SystemTime::now(),
    );
    let kept = place(state.fusion().folder(project.id), old);
    let other = place(state.fusion().folders().join("notes"), old);
    sweep(&*state).unwrap();
    assert!(!gone.exists());
    assert!(fresh.exists() && kept.exists() && other.exists());
}

#[test]
fn a_fused_project_is_looked_at_again_when_its_rigs_may_have_other_stacks() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = crate::host::projects_to_change(&*state).unwrap();
    let fused = projects.create(&draft()).unwrap().id;
    stacked(&state, "long", "a", &["Ha"]);
    stacked(&state, "short", "b", &["Ha"]);
    fuse(&state, fused, true);
    // A person has not fused this one yet, so nothing refreshes it.
    let never_fused = projects.create(&draft()).unwrap().id;

    // A paused job starts no runner, so what is queued stays to be seen.
    let job = state.fusion().jobs.job(RUNNER);
    job.pause();
    let queued = || {
        let mut queue = job.queue();
        std::mem::take(&mut queue.changed)
            .into_keys()
            .collect::<Vec<_>>()
    };
    let rig = |name: &str| DatabaseId::from(name);

    // Stacks are not kept up to date automatically.
    server_started(&state);
    assert_eq!(queued(), []);

    let policy = psf_guard_stack_preview::automatic::AutomationPolicy::default();
    psf_guard_stack_preview::automatic::configure(
        psf_guard_stack_preview::automatic::AutomationPolicy {
            enabled: true,
            ..policy
        },
    );
    server_started(&state);
    assert_eq!(queued(), [fused]);
    rig_opened(&state, &rig("short"));
    assert_eq!(queued(), [fused]);
    rig_opened(&state, &rig("another"));
    assert_eq!(queued(), []);
    stacks_changed(&state, &rig("long"), ProjectId(1));
    assert_eq!(queued(), [fused]);
    stacks_changed(&state, &rig("long"), ProjectId(2));
    assert_eq!(queued(), []);
    psf_guard_stack_preview::automatic::configure(policy);

    assert_ne!(never_fused, fused);
}

#[test]
fn a_rig_that_goes_back_to_an_earlier_stack_is_fused_again() {
    let folder = tempfile::tempdir().unwrap();
    let state = server(folder.path());
    let projects = crate::host::projects_to_change(&*state).unwrap();
    let project = projects.create(&draft()).unwrap().id;
    let build_of_short = || {
        let stacks = projects.store.stacks(project).unwrap();
        let source = stacks[0]
            .sources
            .iter()
            .find(|source| source.catalog.as_str() == "short");
        source.unwrap().job.clone()
    };
    stacked(&state, "long", "a", &["Ha"]);
    for build in ["b", "c", "b"] {
        stacked(&state, "short", build, &["Ha"]);
        fuse(&state, project, false);
        assert_eq!(build_of_short(), format!("{build}-0"));
    }
}
