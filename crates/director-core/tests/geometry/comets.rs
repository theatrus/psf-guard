use super::*;
use program::TrackPoint;

fn point(ms: u64, ra: f64, dec: f64) -> TrackPoint {
    TrackPoint {
        at_ms: START + ms,
        icrs_ra_mas: (ra.rem_euclid(360.0) * f64::from(MAS_PER_DEGREE)).round() as u32
            % (360 * MAS_PER_DEGREE),
        icrs_dec_mas: (dec * f64::from(MAS_PER_DEGREE)).round() as i32,
    }
}

fn visible(bound: &BoundGeometry, offset: u64) -> bool {
    bound
        .windows("goal")
        .unwrap()
        .iter()
        .any(|w| (w.start_ms..w.end_ms).contains(&(START + offset)))
}

#[test]
fn horizon_gap_between_equal_endpoints_and_midpoint_blocks_dispatch() {
    let (mut program, request, mut constraints) = fixture();
    let target = &mut program.targets[0];
    let pos = target.position();
    let alt = |p| {
        observe(
            p,
            constraints.rig.site,
            constraints.rig.orientation,
            START + 15000,
        )
        .unwrap()
        .altitude_degrees
    };
    let dip = IcrsPosition {
        dec_degrees: pos.dec_degrees - 4.0,
        ..pos
    };
    assert!(alt(dip) < alt(pos) - 0.6);
    constraints.rig.minimum_altitude_degrees = (alt(pos) + alt(dip)) / 2.0;
    target.track = Some(vec![
        point(0, 83., -5.),
        point(15000, 83., -9.),
        point(30000, 83., -5.),
        point(60000, 83., -5.),
    ]);
    let bound = compile(program, &request, constraints.clone()).unwrap();
    assert!(visible(&bound, 0));
    assert!(!visible(&bound, 15000));
    assert!(visible(&bound, 30000));
    assert!(!matches!(
        bound.evaluate(&request, &constraints).unwrap(),
        Decision::Acquire { .. }
    ));
}

#[test]
fn meridian_search_finds_extra_crossings_and_applies_both_margins() {
    let (mut program, mut request, mut constraints) = meridian_overrides::at_transit();
    constraints.rig.meridian_exclusion = MeridianExclusion {
        before_ms: 60000,
        after_ms: 30000,
    };
    request.state.meridian_exclusion = constraints.rig.meridian_exclusion;
    let ra = program.targets[0].position().ra_degrees;
    let fixed = compile(program.clone(), &request, constraints.clone()).unwrap();
    program.targets[0].track = Some(vec![
        point(0, ra, -5.),
        point(1200000, ra - 3., -5.),
        point(1800000, ra, -5.),
        point(3600000, ra, -5.),
    ]);
    let (site, orientation) = (constraints.rig.site, constraints.rig.orientation);
    let comet = compile(program, &request, constraints).unwrap();
    // Find the first crossing independently from one-second observations.
    let crossing = (0..1200)
        .map(|s| s * 1000)
        .find(|&ms| {
            let p = IcrsPosition {
                ra_degrees: (ra - 3.0 * ms as f64 / 1200000.0).rem_euclid(360.),
                dec_degrees: -5.,
            };
            observe(p, site, orientation, START + ms)
                .unwrap()
                .hour_angle_degrees
                >= 0.
        })
        .unwrap();
    for offset in [crossing - 50000, crossing, crossing + 20000] {
        assert!(visible(&fixed, offset));
        assert!(!visible(&comet, offset));
    }
    assert!(visible(&comet, crossing - 70000));
    assert!(visible(&comet, crossing + 40000));
}

#[test]
fn crossing_zero_ra_does_not_create_a_spurious_meridian_transit() {
    let (mut program, mut request, mut constraints) = fixture();
    constraints.rig.meridian_exclusion = MeridianExclusion {
        before_ms: 10000,
        after_ms: 10000,
    };
    request.state.meridian_exclusion = constraints.rig.meridian_exclusion;
    request.assignment.goals[0].transits = None;
    program.assignment = request.assignment.clone();
    program.targets[0].icrs_ra_mas = 0;
    program.targets[0].track = Some(vec![point(0, 359.99, -5.), point(60000, 0.01, -5.)]);
    let bound = compile(program, &request, constraints).unwrap();
    assert_eq!(
        bound.windows("goal").unwrap(),
        &[interval(START, START + 60000)]
    );
}

#[test]
fn lunar_cell_covers_motion_even_when_the_comet_returns_by_midpoint() {
    let (mut program, request, constraints) = fixture();
    let moon = ephemeris::moon_position(START + 30000);
    let (ra, dec) = (moon.ra_degrees, moon.dec_degrees);
    let far = |ms| point(ms, ra, dec + 4.5);
    program.targets[0].icrs_ra_mas = far(0).icrs_ra_mas;
    program.targets[0].icrs_dec_mas = far(0).icrs_dec_mas;
    program.recipes[0].moon = Some(moon::MoonPolicy {
        enabled: true,
        separation_degrees: 2.5,
        width_days: 14.,
        ..Default::default()
    });
    let fixed = compile(program.clone(), &request, constraints.clone()).unwrap();
    assert!(visible(&fixed, 0));
    program.targets[0].track = Some(vec![far(0), point(15000, ra, dec), far(30000), far(60000)]);
    let comet = compile(program, &request, constraints).unwrap();
    assert!(comet.windows("goal").unwrap().is_empty());
}
