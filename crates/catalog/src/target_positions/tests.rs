use super::*;
use crate::target_position::separation_arcsec;
use crate::test_host::TestHost;
use psf_guard_stack_preview::test_host::TestCatalog;
use rusqlite::params;
use std::path::{Path, PathBuf};

/// Where the misplaced target's frames solve, and where it is stored.
const FRAMES: SkyPosition = SkyPosition {
    ra_deg: 80.5,
    dec_deg: 21.25,
};
const STORED: SkyPosition = SkyPosition {
    ra_deg: 79.2,
    dec_deg: 22.0,
};
/// Where the second target is stored and its frames solve.
const IN_PLACE: SkyPosition = SkyPosition {
    ra_deg: 150.0,
    dec_deg: -10.0,
};

const OFF_TARGET: &str = "[Auto] Astrometry: Off target - score 0.20; offset 430% of field";

/// A catalog file with four targets and a server open on it:
///
/// - 7, *Misplaced Nebula*: stored at [`STORED`], its frames 1 to 3 solve
///   at [`FRAMES`]; frame 1 is rejected as off target;
/// - 8, *Placed Cluster*: stored where its frames 4 and 5 solve;
/// - 9, *Unsolved Field*: frame 6 has no solve;
/// - 10, *Empty Target*: no lights.
struct Fixture {
    _dir: tempfile::TempDir,
    state: Arc<TestHost>,
    context: Arc<TestCatalog>,
}

fn persist_solve(
    cache: &Path,
    image_id: psf_stacking::ids::ImageId,
    file: &Path,
    center: SkyPosition,
) {
    use psf_guard_quality::astrometry::*;
    let analysis = AstrometryAnalysis {
        camera: None,
        image_id,
        status: AstrometryAnalysisStatus::Solved,
        mode: Some(AstrometrySolveMode::Hinted),
        hint_source: None,
        expected_source: None,
        solution: Some(AstrometrySolutionResponse {
            center_ra_deg: center.ra_deg,
            center_dec_deg: center.dec_deg,
            pixel_scale_arcsec_per_pixel: 0.226,
            matched_stars: 50,
            rms_arcsec: 0.3,
            image_width: 6000,
            image_height: 4000,
            wcs: WcsResponse {
                crval: [center.ra_deg, center.dec_deg],
                crpix: [3000.5, 2000.5],
                cd: [[-0.226 / 3600.0, 0.0], [0.0, 0.226 / 3600.0]],
                ctype: ["RA---TAN".into(), "DEC--TAN".into()],
                cunit: ["deg".into(), "deg".into()],
                radesys: "ICRS".into(),
                equinox: 2000.0,
            },
            footprint: vec![],
            objects: vec![],
            catalog_version: None,
            capture_time: None,
        }),
        catalog_hits: vec![],
        catalog_scope: None,
        catalog_radius_deg: None,
        pointing: None,
        source_fingerprint: source_fingerprint(file).unwrap(),
        catalog_signature: None,
        solver_provenance: None,
        solve_attempt: Some(AstrometrySolveAttempt {
            outcome: AstrometryAttemptOutcome::Solved,
            modes_attempted: vec![AstrometrySolveMode::Hinted],
            detected_stars: Some(80),
            duration_ms: 5,
            image_quality_evidence: true,
            cacheable: true,
        }),
        computed_at: 1,
        error: None,
    };
    persist_pixel_analysis(cache, &analysis).unwrap();
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let catalog = dir.path().join("catalog.sqlite");
        let conn = Connection::open(&catalog).unwrap();
        psf_stacking::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO project (Id, profileId, name, guid) VALUES (1, 'p1', 'Survey', 'project-guid');
             INSERT INTO target (Id, name, active, ra, dec, epochcode, rotation, roi, projectid, guid) VALUES
               (7, 'Misplaced Nebula', 1, {ra7}, {dec7}, 2, 0, 100, 1, 'target-7'),
               (8, 'Placed Cluster', 1, {ra8}, {dec8}, 2, 0, 100, 1, 'target-8'),
               (9, 'Unsolved Field', 1, 1.0, 1.0, 2, 0, 100, 1, 'target-9'),
               (10, 'Empty Target', 1, 2.0, 2.0, 2, 0, 100, 1, 'target-10');",
            ra7 = STORED.ra_deg / 15.0,
            dec7 = STORED.dec_deg,
            ra8 = IN_PLACE.ra_deg / 15.0,
            dec8 = IN_PLACE.dec_deg,
        ))
        .unwrap();
        let lights: [(i32, i32, Option<SkyPosition>); 6] = [
            (1, 7, Some(FRAMES)),
            (2, 7, Some(FRAMES)),
            (3, 7, Some(FRAMES)),
            (4, 8, Some(IN_PLACE)),
            (5, 8, Some(IN_PLACE)),
            (6, 9, None),
        ];
        for (id, target, solve) in lights {
            let path = dir.path().join(format!("frame{id}.fits"));
            std::fs::write(&path, format!("frame {id}")).unwrap();
            let (status, reason) = if id == 1 {
                (2, Some(OFF_TARGET))
            } else {
                (0, None)
            };
            conn.execute(
                "INSERT INTO acquiredimage
                    (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata,
                     rejectreason, profileId, guid)
                 VALUES (?1, 1, ?2, 0, 'Ha', ?3, ?4, ?5, 'p1', ?6)",
                params![
                    id,
                    target,
                    status,
                    format!(r#"{{"FileName":"C:\\Lights\\frame{id}.fits"}}"#),
                    reason,
                    format!("g{id}"),
                ],
            )
            .unwrap();
            if let Some(center) = solve {
                persist_solve(&cache, psf_stacking::ids::ImageId(id), &path, center);
            }
        }
        let state = Arc::new(TestHost::new_for_test(
            Connection::open_in_memory().unwrap(),
        ));
        let mut context = TestCatalog::new_for_test(conn);
        context.image_dir_paths = Vec::<PathBuf>::new();
        context.cache_dir_path = cache;
        context.database_path = catalog.to_string_lossy().into_owned();
        Self {
            _dir: dir,
            state,
            context: Arc::new(context),
        }
    }

    /// The same catalog, opened through a path with a `.` component: a path
    /// the registry may store, whose job key is the normalized path.
    fn through_unnormalized_path(mut self) -> Self {
        let mut context = self.context.catalog.clone();
        let file = PathBuf::from(&context.database_path);
        context.database_path = file
            .parent()
            .unwrap()
            .join(".")
            .join(file.file_name().unwrap())
            .to_string_lossy()
            .into_owned();
        assert_ne!(
            context.key().as_str(),
            context.database_path,
            "the path differs from its key"
        );
        self.context = Arc::new(TestCatalog::with_catalog(context));
        self
    }

    fn ctx(&self) -> RouteCatalog {
        RouteCatalog(Arc::clone(&self.context) as Arc<dyn StackCatalog>)
    }

    fn reader(&self) -> Connection {
        Connection::open(&self.context.database_path).unwrap()
    }

    fn stored(&self, target_id: psf_stacking::ids::TargetId) -> SkyPosition {
        self.reader()
            .query_row(
                "SELECT ra, dec FROM target WHERE Id = ?1",
                [target_id],
                |row| {
                    Ok(SkyPosition {
                        ra_deg: row.get::<_, f64>(0)? * 15.0,
                        dec_deg: row.get(1)?,
                    })
                },
            )
            .unwrap()
    }

    fn grade(&self, image_id: psf_stacking::ids::ImageId) -> i32 {
        self.reader()
            .query_row(
                "SELECT gradingStatus FROM acquiredimage WHERE Id = ?1",
                [image_id],
                |row| row.get(0),
            )
            .unwrap()
    }

    async fn check(&self) -> TargetPositionsStatus {
        let (code, Json(started)) =
            check_target_positions(State(Arc::clone(&self.state)), self.ctx())
                .await
                .unwrap();
        assert_eq!(code, StatusCode::ACCEPTED);
        self.finished(started.data.unwrap().run).await
    }

    async fn move_listed(&self, report: &TargetPositionsReport) -> TargetPositionsStatus {
        let targets = report
            .misplaced
            .iter()
            .map(|preview| TargetMove {
                target_id: preview.target_id,
                from: preview.stored,
                to: preview.measured.unwrap(),
            })
            .collect();
        let (code, Json(started)) = move_target_positions(
            State(Arc::clone(&self.state)),
            self.ctx(),
            Json(MoveTargetsRequest { targets }),
        )
        .await
        .unwrap();
        assert_eq!(code, StatusCode::ACCEPTED);
        self.finished(started.data.unwrap().run).await
    }

    /// The status once the run `run` has ended.
    async fn finished(&self, run: u64) -> TargetPositionsStatus {
        let began = Instant::now();
        loop {
            let Json(now) = get_target_positions(State(Arc::clone(&self.state)), self.ctx()).await;
            let now = now.data.unwrap();
            if now.run == run && now.state != "running" {
                return now;
            }
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "run {run} did not end: {now:?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_lists_the_targets_stored_away_from_their_frames() {
    let fixture = Fixture::new();
    let status = fixture.check().await;
    assert_eq!(status.state, "done", "{status:?}");
    assert_eq!(status.title, "Checking target positions");
    assert_eq!((status.done, status.total), (3, 3));
    let report = status.report.unwrap();
    assert_eq!(
        report.targets, 3,
        "the target without lights is not checked"
    );
    assert_eq!(
        (report.in_place, report.no_solves, report.frames_disagree),
        (1, 1, 0)
    );
    let names: Vec<_> = report
        .misplaced
        .iter()
        .map(|preview| preview.target_name.as_str())
        .collect();
    assert_eq!(names, ["Misplaced Nebula"]);
    assert_eq!(report.misplaced[0].off_target_rejects, 1);
    assert!(status.checked_at.is_some());
    // A check changes nothing.
    assert!(separation_arcsec(fixture.stored(psf_stacking::ids::TargetId(7)), STORED) < 0.01);
}

/// A check started through a path that is not normalized runs under the
/// catalog's key, so its status shows the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_through_an_unnormalized_path_reports_its_run() {
    let fixture = Fixture::new().through_unnormalized_path();
    let status = fixture.check().await;
    assert_eq!(status.state, "done", "{status:?}");
    assert_eq!((status.done, status.total), (3, 3));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_corrects_the_listed_targets_and_returns_their_off_target_rejects() {
    let fixture = Fixture::new();
    let report = fixture.check().await.report.unwrap();
    let status = fixture.move_listed(&report).await;
    assert_eq!(status.state, "done", "{status:?}");
    assert_eq!(status.title, "Moving targets");
    let moved = status.moved.unwrap();
    assert_eq!((moved.moved, moved.returned_to_pending), (1, 1));
    assert!(moved.changed.is_empty());
    assert!(separation_arcsec(fixture.stored(psf_stacking::ids::TargetId(7)), FRAMES) < 1.0);
    assert!(separation_arcsec(fixture.stored(psf_stacking::ids::TargetId(8)), IN_PLACE) < 0.01);
    assert_eq!(
        fixture.grade(psf_stacking::ids::ImageId(1)),
        0,
        "the off-target reject returns to Pending"
    );
    assert!(
        status.report.unwrap().misplaced.is_empty(),
        "the moved target leaves the list"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_edited_after_the_check_stays_where_it_is() {
    let fixture = Fixture::new();
    let report = fixture.check().await.report.unwrap();
    let edited = SkyPosition {
        ra_deg: 81.0,
        dec_deg: 20.0,
    };
    fixture
        .reader()
        .execute(
            "UPDATE target SET ra = ?1, dec = ?2 WHERE Id = 7",
            params![edited.ra_deg / 15.0, edited.dec_deg],
        )
        .unwrap();
    let status = fixture.move_listed(&report).await;
    assert_eq!(status.state, "done", "{status:?}");
    let moved = status.moved.unwrap();
    assert_eq!(moved.moved, 0);
    assert_eq!(moved.changed, ["Misplaced Nebula"]);
    assert!(separation_arcsec(fixture.stored(psf_stacking::ids::TargetId(7)), edited) < 0.01);
    assert_eq!(
        fixture.grade(psf_stacking::ids::ImageId(1)),
        2,
        "the reject stays"
    );
    assert_eq!(
        status.report.unwrap().misplaced.len(),
        1,
        "a target left in place stays on the list"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_needs_a_target() {
    let fixture = Fixture::new();
    let refused = move_target_positions(
        State(Arc::clone(&fixture.state)),
        fixture.ctx(),
        Json(MoveTargetsRequest { targets: vec![] }),
    )
    .await;
    assert!(matches!(refused, Err(AppError::BadRequest(_))));
}
