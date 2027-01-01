use psf_guard_director_core::moon::light::{MoonlightResponse, MoonlitSky};
use psf_guard_director_core::moon::response::{measure, Observation};
use psf_guard_director_core::visibility::{IcrsPosition, Site};

fn sky(phase: f64, separation: f64, moon: f64, target: f64) -> MoonlitSky {
    MoonlitSky {
        phase_angle_degrees: phase,
        separation_degrees: separation,
        moon_altitude_degrees: moon,
        target_altitude_degrees: target,
    }
}

#[test]
fn moonlight_falls_with_phase_as_published() {
    // Krisciunas and Schaefer's moonlight at a 75% lit Moon is 4.4 times
    // fainter than at full Moon, in every filter and at every separation.
    let response = MoonlightResponse {
        moonlight: 0.165,
        sky: 1.0,
    };
    let full = response.penalty(&sky(0.0, 90.0, 30.0, 60.0)).unwrap();
    let gibbous = response.penalty(&sky(60.0, 90.0, 30.0, 60.0)).unwrap();
    assert!((full - 2.68).abs() < 0.01, "{full}");
    assert!((gibbous - 1.38).abs() < 0.01, "{gibbous}");
}

#[test]
fn the_sky_is_darkest_a_quarter_of_the_way_around_from_the_moon() {
    let at = |separation| sky(0.0, separation, 45.0, 60.0).moonlight().unwrap();
    assert!(at(90.0) < at(60.0));
    assert!(at(60.0) < at(30.0));
    assert!(at(90.0) < at(130.0));
}

#[test]
fn a_moon_below_the_horizon_costs_nothing() {
    let response = MoonlightResponse {
        moonlight: 1.5,
        sky: 0.5,
    };
    assert_eq!(response.penalty(&sky(0.0, 60.0, -0.1, 60.0)), Some(1.0));
    // Even one close to a target that is still up.
    assert_eq!(response.penalty(&sky(0.0, 5.0, -1.0, 21.0)), Some(1.0));
}

#[test]
fn skies_outside_the_model_have_no_penalty() {
    let response = MoonlightResponse {
        moonlight: 0.4,
        sky: 0.7,
    };
    assert_eq!(response.penalty(&sky(0.0, 60.0, 30.0, 19.0)), None);
    assert_eq!(response.penalty(&sky(0.0, 9.0, 30.0, 60.0)), None);
    assert_eq!(response.penalty(&sky(0.0, f64::NAN, 30.0, 60.0)), None);
}

#[test]
fn camera_noise_lowers_what_moonlight_costs_near_the_horizon() {
    let low = sky(0.0, 90.0, 30.0, 25.0);
    let quiet_camera = MoonlightResponse {
        moonlight: 0.4,
        sky: 1.0,
    };
    let noisy_camera = MoonlightResponse {
        moonlight: 0.4,
        sky: 0.2,
    };
    // The same share of the noise at the zenith: where the sky is most of
    // it, the sky's own growth toward the horizon hides some moonlight.
    assert!(quiet_camera.penalty(&low).unwrap() < noisy_camera.penalty(&low).unwrap());
}

#[test]
fn a_real_full_moon_is_up_all_night_and_near_full_phase() {
    // 2026-09-26, 16:49 UTC full Moon; 08:00 UTC the next day at 120 W is
    // midnight.
    let site = Site {
        latitude_degrees: 35.0,
        longitude_degrees: -120.0,
        elevation_meters: 0.0,
    };
    let target = IcrsPosition {
        ra_degrees: 300.0,
        dec_degrees: 40.0,
    };
    let sky = MoonlitSky::at(site, target, 1_790_496_000_000).unwrap();
    assert!(sky.phase_angle_degrees < 15.0, "{sky:?}");
    assert!(sky.moon_altitude_degrees > 30.0, "{sky:?}");
    assert!(sky.moonlight().unwrap() > 1.0, "{sky:?}");
}

/// Frames of `targets` levels over 30 nights, with every term known and a
/// repeatable scatter.
fn frames(levels: &[f64], moonlight: f64, dark_sky: f64) -> Vec<Observation> {
    let mut out = Vec::new();
    for night in 0..30i64 {
        for n in 0..8i64 {
            let target = (night + n) % levels.len() as i64;
            let moon = if night % 3 == 0 {
                0.0
            } else {
                (night % 7) as f64 + 0.2 * n as f64
            };
            let air = 1.0 + 0.1 * n as f64;
            let scatter = ((night * 31 + n * 17) % 11) as f64 / 10.0 - 0.5;
            out.push(Observation {
                target,
                night,
                moonlight: moon,
                dark_sky: air,
                noise_variance: levels[target as usize]
                    + dark_sky * air
                    + moonlight * moon
                    + scatter,
            });
        }
    }
    out
}

#[test]
fn the_fit_recovers_the_response_past_nebulosity_and_cloud() {
    let mut observations = frames(&[20.0, 21.0, 22.0, 90.0], 9.0, 10.0);
    // One frame in twelve through cloud lit by the Moon or a town.
    for frame in observations.iter_mut().step_by(12) {
        frame.noise_variance *= 4.0;
    }
    let measured = measure(&observations).unwrap();
    let moonlight = measured.moonlight_variance.unwrap();
    assert!((moonlight - 9.0).abs() < 0.5, "{measured:?}");
    // The quiet targets set the dark level, not the bright nebula.
    assert!((measured.dark_variance - 31.0).abs() < 2.5, "{measured:?}");
    assert!(
        (measured.sky_share - 10.0 / 31.0).abs() < 0.1,
        "{measured:?}"
    );
    let response = measured.response(moonlight).unwrap();
    assert!(
        (response.moonlight - 9.0 / 31.0).abs() < 0.03,
        "{response:?}"
    );
}

#[test]
fn frames_never_taken_in_moonlight_still_give_the_dark_level() {
    let dark: Vec<_> = frames(&[20.0, 22.0], 9.0, 10.0)
        .into_iter()
        .filter(|o| o.moonlight == 0.0)
        .collect();
    let measured = measure(&dark).unwrap();
    assert_eq!(measured.moonlight_variance, None);
    assert_eq!(measured.moonlit_frames, 0);
    assert!((measured.dark_variance - 30.0).abs() < 2.0, "{measured:?}");
}

#[test]
fn one_moonlit_night_is_not_a_measurement() {
    let one: Vec<_> = frames(&[20.0], 9.0, 10.0)
        .into_iter()
        .map(|mut o| {
            if o.moonlight > 0.0 {
                o.night = 1;
            }
            o
        })
        .collect();
    assert_eq!(measure(&one).unwrap().moonlight_variance, None);
}

#[test]
fn faint_moonlight_alone_does_not_predict_a_full_moon() {
    let mut faint = frames(&[20.0], 9.0, 10.0);
    for frame in &mut faint {
        // The same response, seen only under a thin or low Moon.
        frame.noise_variance -= 9.0 * frame.moonlight * 0.75;
        frame.moonlight *= 0.25;
    }
    let measured = measure(&faint).unwrap();
    assert!(measured.moonlit_frames > 20, "{measured:?}");
    assert_eq!(measured.moonlight_variance, None);
}

#[test]
fn noise_that_ignores_the_moon_is_not_a_response() {
    let flat = frames(&[20.0, 30.0], 0.0, 10.0);
    assert_eq!(measure(&flat).unwrap().moonlight_variance, None);
}

#[test]
fn a_few_frames_measure_nothing() {
    assert_eq!(measure(&frames(&[20.0], 9.0, 10.0)[..30]), None);
}
