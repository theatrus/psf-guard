//! Moonlight rules over a real night: the 29 September 2026 waning Moon,
//! three days past full, rises during the evening.
use super::*;
use psf_guard_director_core::moon::{
    light::{MoonlightResponse, MoonlitSky},
    rule::MoonlightRule,
};
use psf_guard_director_core::program::Recipe;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
/// 2026-09-30 03:00 UTC: dusk at the fixture's site.
const DUSK: u64 = 1_790_737_200_000;
const DAWN: u64 = DUSK + 9 * HOUR;
const H_ALPHA: f64 = 0.4;
const OIII: f64 = 1.2;

fn rule(moonlight: f64, limit: Option<f64>) -> Option<MoonlightRule> {
    Some(MoonlightRule {
        response: MoonlightResponse {
            moonlight,
            sky: 0.9,
        },
        limit,
    })
}

/// Two goals of one priority on a target high all night: `ha` and `oiii`.
fn night(
    ha: Option<MoonlightRule>,
    oiii: Option<MoonlightRule>,
) -> (Program, Request, Constraints) {
    let (mut program, mut request, mut constraints) = fixture();
    let assignment = &mut program.assignment;
    assignment.valid_from_ms = DUSK;
    assignment.expires_at_ms = DAWN;
    assignment.goals[0].id = "ha".into();
    assignment.goals[0].eligible_windows = vec![interval(DUSK, DAWN)];
    let mut second = assignment.goals[0].clone();
    second.id = "oiii".into();
    assignment.goals.push(second);
    // Near the pole, so it is up all night, and far from the Moon.
    program.targets[0].icrs_dec_mas = 75 * MAS_PER_DEGREE as i32;
    program.targets[0].icrs_ra_mas = 330 * MAS_PER_DEGREE;
    let first: Recipe = program.recipes[0].clone();
    program.recipes = [("ha", ha), ("oiii", oiii)]
        .map(|(id, moonlight)| Recipe {
            id: id.into(),
            moonlight,
            ..first.clone()
        })
        .to_vec();
    program.bindings = ["ha", "oiii"]
        .map(|id| program::Binding {
            goal_id: id.into(),
            target_id: "target".into(),
            recipe_id: id.into(),
        })
        .to_vec();
    constraints.rig.orientation.valid_from_ms = DUSK - HOUR;
    constraints.rig.orientation.valid_until_ms = DAWN + HOUR;
    let limits = constraints.goals[0].clone();
    constraints.goals = ["ha", "oiii"]
        .map(|id| GoalLimits {
            goal_id: id.into(),
            ..limits.clone()
        })
        .to_vec();
    request.assignment = program.assignment.clone();
    request.state.now_ms = DUSK;
    request.state.conditions_valid_until_ms = DAWN;
    request.state.completion_deadline_ms = Some(DAWN);
    (program, request, constraints)
}

fn chosen(
    geometry: &BoundGeometry,
    request: &Request,
    constraints: &Constraints,
    at: u64,
) -> String {
    let mut request = request.clone();
    request.state.now_ms = at;
    match geometry.evaluate(&request, constraints).unwrap() {
        Decision::Acquire { goal_id, .. } => goal_id,
        other => panic!("nothing chosen: {other:?}"),
    }
}

/// When the Moon rises over the fixture's site, to the minute.
fn moonrise(program: &Program, constraints: &Constraints) -> u64 {
    let up = |at| {
        MoonlitSky::at(constraints.rig.site, program.targets[0].position_at(at), at)
            .unwrap()
            .moon_altitude_degrees
            > 0.0
    };
    assert!(
        !up(DUSK) && up(DAWN),
        "the Moon must rise during this night"
    );
    (DUSK..DAWN)
        .step_by(MINUTE as usize)
        .find(|at| up(*at))
        .unwrap()
}

#[test]
fn a_limit_ends_the_work_when_the_moon_rises_and_only_then() {
    let (program, request, constraints) = night(rule(H_ALPHA, None), rule(OIII, Some(1.5)));
    let rise = moonrise(&program, &constraints);
    let geometry = compile(program, &request, constraints).unwrap();
    assert_eq!(geometry.windows("ha").unwrap(), [interval(DUSK, DAWN)]);
    let windows = geometry.windows("oiii").unwrap();
    assert_eq!(windows[0].start_ms, DUSK);
    // Never past the limit; sooner by no more than the step it is judged in,
    // later while the rising Moon is still faint.
    let end = windows[0].end_ms;
    assert!(end + 5 * MINUTE >= rise, "{end} {rise}");
    for window in windows {
        for at in (window.start_ms..window.end_ms).step_by(MINUTE as usize) {
            assert!(geometry.moonlight_penalty("oiii", at).unwrap() <= 1.5);
        }
    }
    assert!(end < DAWN);
}

#[test]
fn the_sensitive_filter_takes_the_dark_hours_and_the_other_the_moonlit_ones() {
    let (program, request, constraints) = night(rule(H_ALPHA, None), rule(OIII, None));
    let rise = moonrise(&program, &constraints);
    let geometry = compile(program, &request, constraints.clone()).unwrap();
    let at = |at| chosen(&geometry, &request, &constraints, at);
    assert_eq!(at(DUSK), "oiii");
    assert_eq!(at(rise - 10 * MINUTE), "oiii");
    assert_eq!(at(DAWN - HOUR), "ha");
}

#[test]
fn priority_comes_before_moonlight() {
    let (mut program, mut request, constraints) = night(rule(H_ALPHA, None), rule(OIII, None));
    program.assignment.goals[0].priority += 1;
    request.assignment = program.assignment.clone();
    let geometry = compile(program, &request, constraints.clone()).unwrap();
    assert_eq!(chosen(&geometry, &request, &constraints, DUSK), "ha");
}

#[test]
fn a_night_past_every_limit_waits_for_the_moon() {
    let (program, mut request, constraints) =
        night(rule(H_ALPHA, Some(1.1)), rule(OIII, Some(1.1)));
    let geometry = compile(program, &request, constraints.clone()).unwrap();
    request.state.now_ms = DAWN - HOUR;
    assert!(matches!(
        geometry.evaluate(&request, &constraints).unwrap(),
        Decision::Wait { reason } if reason == "moon_avoidance"
    ));
}

#[test]
fn work_that_opens_again_by_day_still_waits_for_the_moon() {
    let (mut program, mut request, mut constraints) =
        night(rule(H_ALPHA, Some(1.1)), rule(OIII, Some(1.1)));
    // The assignment outlasts the night, and the Moon sets after dawn.
    let expires = DUSK + 24 * HOUR;
    program.assignment.expires_at_ms = expires;
    for goal in &mut program.assignment.goals {
        goal.eligible_windows = vec![interval(DUSK, expires)];
    }
    constraints.rig.orientation.valid_until_ms = expires + HOUR;
    request.assignment = program.assignment.clone();
    request.state.now_ms = DAWN - HOUR;
    let geometry = compile(program, &request, constraints.clone()).unwrap();
    let windows = geometry.windows("oiii").unwrap();
    assert!(windows.iter().any(|window| window.start_ms > DAWN));
    let mut waits = |now_ms| {
        request.state.now_ms = now_ms;
        match geometry.evaluate(&request, &constraints).unwrap() {
            Decision::Wait { reason } => reason,
            other => panic!("expected a wait: {other:?}"),
        }
    };
    assert_eq!(waits(DAWN - HOUR), "moon_avoidance");
    assert_eq!(waits(DAWN - 1), "observing_night_window_too_short");
}

#[test]
fn a_program_without_moonlight_rules_keeps_its_wire_form_and_order() {
    let (program, request, constraints) = night(None, None);
    let written = serde_json::to_string(&program).unwrap();
    assert!(!written.contains("moonlight"));
    let geometry = compile(program, &request, constraints.clone()).unwrap();
    for at in [DUSK, DAWN - HOUR] {
        assert_eq!(chosen(&geometry, &request, &constraints, at), "ha");
    }
}

#[test]
fn a_rule_out_of_range_is_refused() {
    for broken in [
        rule(H_ALPHA, Some(1.0)),
        rule(H_ALPHA, Some(f64::NAN)),
        rule(0.0, None),
    ] {
        let (program, request, _) = night(broken, None);
        assert_eq!(
            BoundProgram::new(program, &request.state).err(),
            Some(program::Error::InvalidRecipe)
        );
    }
}

#[test]
fn the_costs_explain_why_a_filter_was_passed_over() {
    let (program, mut request, constraints) = night(rule(H_ALPHA, None), rule(OIII, Some(1.5)));
    let geometry = compile(program, &request, constraints.clone()).unwrap();
    request.state.now_ms = DAWN - HOUR;
    assert_eq!(chosen(&geometry, &request, &constraints, DAWN - HOUR), "ha");
    let costs = geometry.moonlight_costs(&request).unwrap();
    let ids: Vec<_> = costs.iter().map(|cost| cost.goal_id.as_str()).collect();
    assert_eq!(ids, ["oiii", "ha"]);
    assert_eq!([costs[0].limit, costs[1].limit], [Some(1.5), None]);
    assert!(costs[0].penalty > 1.5 && costs[1].penalty < costs[0].penalty);
    assert_eq!(
        Some(costs[0].penalty),
        geometry.moonlight_penalty("oiii", DAWN - HOUR)
    );
    // Work that is finished, or could not start anyway, explains nothing.
    request.assignment.goals[1].accepted = request.assignment.goals[1].requested;
    let costs = geometry.moonlight_costs(&request).unwrap();
    assert_eq!(costs.len(), 1);
    request.state.now_ms = DAWN - 1;
    assert_eq!(geometry.moonlight_costs(&request).unwrap(), []);
}

#[test]
fn a_goal_without_a_moonlight_rule_has_no_cost() {
    let (program, request, constraints) = night(None, rule(OIII, None));
    let geometry = compile(program, &request, constraints).unwrap();
    let costs = geometry.moonlight_costs(&request).unwrap();
    assert_eq!(costs.len(), 1);
    assert_eq!((costs[0].goal_id.as_str(), costs[0].penalty), ("oiii", 1.0));
}
