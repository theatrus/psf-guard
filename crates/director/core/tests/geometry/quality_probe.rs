use super::*;
use psf_guard_director_core::geometry::QualityProbe;
use psf_guard_director_core::recovery as r;

fn recovering() -> r::Snapshot {
    recovering_at(START)
}

fn recovering_at(start: u64) -> r::Snapshot {
    let id = r::Identity {
        rig_id: "rig-1".into(),
        configuration_id: "config-1".into(),
        night_id: "night".into(),
        starts_at_ms: start,
        ends_at_ms: start + 60_000,
    };
    let policy = r::Policy {
        revision: 1,
        quality_mode: r::QualityMode::Pause,
        bad_samples: 1,
        good_probes: 2,
        cooldown_ms: 10,
        maximum_hold_ms: 50_000,
        maximum_probes: 3,
        operation_timeout_ms: 40_000,
        evidence_max_age_ms: 1000,
        latest_resume_ms: start + 59_000,
        maximum_consecutive_failures: 2,
        maximum_total_failures: 3,
        park_on_stop: true,
        weather: None,
    };
    let safe = r::Conditions {
        safety: Safety::Safe,
        motion: r::Motion::Permitted,
    };
    r::Snapshot::new(id, policy, start)
        .unwrap()
        .apply(
            start + 1,
            safe,
            &r::Event::Quality {
                sample: r::QualitySample {
                    rig_id: "rig-1".into(),
                    configuration_id: "config-1".into(),
                    capture_id: "saved".into(),
                    observed_at_ms: start + 1,
                    context: r::QualityContext {
                        target_id: "target".into(),
                        filter_id: "L".into(),
                        exposure_ms: 20_000,
                        bin_x: 1,
                        bin_y: 1,
                        reference_id: "approved".into(),
                        source: "local".into(),
                        algorithm_revision: "1".into(),
                    },
                    verdict: r::Verdict::CorroboratedPoor,
                },
            },
        )
        .unwrap()
        .apply(
            start + 11,
            safe,
            &r::Event::BeginRecovery {
                attempt_id: "probe".into(),
            },
        )
        .unwrap()
}

#[test]
fn probe_compares_freshness_and_deadlines_on_the_recovery_clock() {
    let (program, mut request, constraints) = fixture();
    request.state.now_ms = START + 11;
    let bound = compile(program.clone(), &request, constraints.clone()).unwrap();
    let expected = bound
        .check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &program.recipes[0],
            },
            &constraints,
            &request.state,
            &recovering(),
        )
        .unwrap();
    for offset in [-900_000_i64, -20, 20, 900_000] {
        let local_start = (START as i64 + offset) as u64;
        let snapshot = recovering_at(local_start);
        let check = |snapshot: &r::Snapshot, now| {
            bound.check_quality_probe_at(
                QualityProbe {
                    goal_id: "goal",
                    attempt_id: "probe",
                    reference_recipe: &program.recipes[0],
                },
                &constraints,
                &request.state,
                snapshot,
                now,
            )
        };
        assert_eq!(check(&snapshot, local_start + 11).unwrap(), expected);
        assert_eq!(
            check(&snapshot, local_start + 10),
            Err(Error::InvalidCheckpoint)
        );
        assert_eq!(
            check(&snapshot, local_start + 1012),
            Err(Error::InvalidCheckpoint)
        );
        let safe = r::Conditions {
            safety: Safety::Safe,
            motion: r::Motion::Permitted,
        };
        let later = snapshot
            .apply(local_start + 30_011, safe, &r::Event::Tick {})
            .unwrap();
        assert!(check(&later, local_start + 30_011)
            .unwrap()
            .latest_start_ms
            .is_none());
        let stopped = snapshot
            .apply(local_start + 12, safe, &r::Event::StopNight {})
            .unwrap();
        assert_eq!(
            check(&stopped, local_start + 12),
            Err(Error::InvalidCheckpoint)
        );
    }
}

#[test]
fn probe_feasibility_does_not_borrow_science_budget_or_change_source() {
    let (mut program, mut request, constraints) = fixture();
    program.assignment.goals[0].attempts_remaining = 0;
    program.assignment.goals[0].accepted = program.assignment.goals[0].requested;
    request.assignment = program.assignment.clone();
    request.state.now_ms = START + 11;
    let original = program.clone();
    let bound = compile(program.clone(), &request, constraints.clone()).unwrap();
    assert!(matches!(
        bound.evaluate(&request, &constraints).unwrap(),
        Decision::Complete { .. }
    ));
    let result = bound
        .check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &program.recipes[0],
            },
            &constraints,
            &request.state,
            &recovering(),
        )
        .unwrap();
    assert!(matches!(result.decision, Decision::Acquire { .. }));
    assert!(result.latest_start_ms.unwrap() <= START + 10_011);
    assert_eq!(program, original);
    assert!(matches!(
        bound.evaluate(&request, &constraints).unwrap(),
        Decision::Complete { .. }
    ));
}

#[test]
fn probe_retains_safety_geometry_and_full_exposure_deadline() {
    let (program, mut request, constraints) = fixture();
    request.state.now_ms = START + 11;
    let recipe = program.recipes[0].clone();
    let bound = compile(program, &request, constraints.clone()).unwrap();
    let snapshot = recovering();
    request.state.safety = Safety::Unsafe;
    assert!(matches!(
        bound
            .check_quality_probe(
                QualityProbe {
                    goal_id: "goal",
                    attempt_id: "probe",
                    reference_recipe: &recipe,
                },
                &constraints,
                &request.state,
                &snapshot,
            )
            .unwrap()
            .decision,
        Decision::Stop { .. }
    ));
    request.state.safety = Safety::Safe;
    request.state.completion_deadline_ms = Some(START + 10_000);
    assert!(bound
        .check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &recipe,
            },
            &constraints,
            &request.state,
            &snapshot,
        )
        .unwrap()
        .latest_start_ms
        .is_none());
    let mut changed = constraints.clone();
    changed.rig.site.longitude_degrees += 1.0;
    assert_eq!(
        bound.check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &recipe,
            },
            &changed,
            &request.state,
            &snapshot,
        ),
        Err(Error::ConstraintsChanged)
    );
    assert_eq!(
        bound.check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "wrong",
                reference_recipe: &recipe,
            },
            &constraints,
            &request.state,
            &snapshot,
        ),
        Err(Error::InvalidCheckpoint)
    );
}

#[test]
fn probe_cannot_use_a_different_recipe_context_or_stale_recovery() {
    let (mut program, mut request, constraints) = fixture();
    request.state.now_ms = START + 11;
    program.recipes[0].filter_id = "Ha".into();
    program.configuration.filters[0].id = "Ha".into();
    let recipe = program.recipes[0].clone();
    let bound = compile(program, &request, constraints.clone()).unwrap();
    assert_eq!(
        bound.check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &recipe,
            },
            &constraints,
            &request.state,
            &recovering(),
        ),
        Err(Error::InvalidCheckpoint)
    );
    let (program, mut request, constraints) = fixture();
    request.state.now_ms = START + 1012;
    let recipe = program.recipes[0].clone();
    let bound = compile(program, &request, constraints.clone()).unwrap();
    assert_eq!(
        bound.check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &recipe,
            },
            &constraints,
            &request.state,
            &recovering(),
        ),
        Err(Error::InvalidCheckpoint)
    );
}

#[test]
fn probe_refuses_changed_gain_even_with_same_filter_exposure_and_recipe_id() {
    let (program, mut request, constraints) = fixture();
    let mut reference_recipe = program.recipes[0].clone();
    reference_recipe.gain = Some(100);
    request.state.now_ms = START + 11;
    let bound = compile(program, &request, constraints.clone()).unwrap();
    assert_eq!(
        bound.check_quality_probe(
            QualityProbe {
                goal_id: "goal",
                attempt_id: "probe",
                reference_recipe: &reference_recipe,
            },
            &constraints,
            &request.state,
            &recovering(),
        ),
        Err(Error::InvalidCheckpoint)
    );
}
