use super::*;

const SIDE: usize = 640;

/// The galaxy's middle.
const MIDDLE: usize = SIDE / 2;

/// A disk galaxy with a red core and blue arms, its H-alpha and OIII
/// continuum made by a known color relation, and the emission added to them.
struct Galaxy {
    line: LinearImage,
    red: LinearImage,
    green: LinearImage,
    blue: LinearImage,
    /// The line's light without continuum or sky.
    emission: Vec<f32>,
    /// The continuum in the line, without sky.
    continuum: Vec<f32>,
}

/// The relation the synthetic continuum follows.
const INTERCEPT: f64 = 2.6;
const SLOPE: f64 = 0.45;

/// The sky of the line, R, G and B.
const SKY: [f64; 4] = [0.01, 0.05, 0.04, 0.03];

fn galaxy(role: StackColorRole, emission: bool, noise: f64) -> Galaxy {
    let mut place = 7_u32;
    let mut uniform = move || {
        place = place.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(place >> 8) / f64::from(1_u32 << 24)
    };
    // Twelve uniform numbers make one that is close to normal.
    let mut normal = move || (0..12).map(|_| uniform()).sum::<f64>() - 6.0;
    let mut planes: [Vec<f32>; 4] = Default::default();
    let (mut lit, mut under) = (Vec::new(), Vec::new());
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (dx, dy) = (x as f64 - MIDDLE as f64, y as f64 - MIDDLE as f64);
            let radius = dx.hypot(dy);
            let red = (-radius / 30.0).exp();
            // From 1.2 magnitudes of B - R in the core to 0.1 in the arms,
            // with G - R and B - G half of it each, and dust besides.
            let dust = 0.06 * (x as f64 / 11.0).sin() * (y as f64 / 13.0).cos();
            let half = (0.6 - 0.5 * (radius / 110.0).min(1.0)) + dust;
            let green = red * 10.0_f64.powf(-0.4 * half);
            let blue = green * 10.0_f64.powf(-0.4 * half);
            let (base, color) = if role == StackColorRole::Oiii {
                (green, half)
            } else {
                (red, half)
            };
            let continuum = base * 10.0_f64.powf(-0.4 * (INTERCEPT + SLOPE * color));
            // Knots along a ring, as the regions in spiral arms.
            let knots = (x / 25 + y / 25) % 4 == 0 && (40.0..110.0).contains(&radius);
            let gas = if emission && knots {
                0.5 * continuum
            } else {
                0.0
            };
            lit.push(gas as f32);
            under.push(continuum as f32);
            let light = [continuum + gas, red, green, blue];
            for (at, plane) in planes.iter_mut().enumerate() {
                let noise = if at == LINE { noise / 10.0 } else { noise };
                plane.push((light[at] + SKY[at] + noise * normal()) as f32);
            }
        }
    }
    let [line, red, green, blue] =
        planes.map(|plane| LinearImage::new(SIDE, SIDE, 1, plane).unwrap());
    Galaxy {
        line,
        red,
        green,
        blue,
        emission: lit,
        continuum: under,
    }
}

impl Galaxy {
    fn subtract(
        &self,
        role: StackColorRole,
        settings: &ColorContinuum,
    ) -> Result<ColorLine, String> {
        subtract(
            role,
            &self.line,
            Broadband {
                red: Some(&self.red),
                green: Some(&self.green),
                blue: Some(&self.blue),
            },
            settings,
            None,
        )
    }

    /// The light left in `image` above the line's sky and its emission, as a
    /// share of the continuum, over the ring between two radii.
    fn left(&self, image: &LinearImage, radii: std::ops::Range<f64>) -> f64 {
        let (mut left, mut all) = (0.0, 0.0);
        for (at, value) in image.data.iter().enumerate() {
            let radius =
                ((at % SIDE) as f64 - MIDDLE as f64).hypot((at / SIDE) as f64 - MIDDLE as f64);
            if radii.contains(&radius) {
                left += f64::from(*value) - SKY[LINE] - f64::from(self.emission[at]);
                all += f64::from(self.continuum[at]);
            }
        }
        left / all
    }
}

fn by_galaxy() -> ColorContinuum {
    ColorContinuum {
        colors: ContinuumColors::Galaxy,
        ..Default::default()
    }
}

#[test]
fn the_core_and_the_arms_are_both_cleared() {
    for role in [
        StackColorRole::Ha,
        StackColorRole::Sii,
        StackColorRole::Oiii,
    ] {
        let galaxy = galaxy(role, false, 0.0005);
        let line = galaxy.subtract(role, &by_galaxy()).unwrap();
        for fit in &line.galaxy.unwrap().thirds {
            assert!(
                (fit.slope - SLOPE).abs() < 0.12,
                "{role:?}: {:?}",
                line.galaxy
            );
        }
        let (core, arms) = (
            galaxy.left(&line.image, 0.0..30.0),
            galaxy.left(&line.image, 70.0..110.0),
        );
        assert!(core.abs() < 0.01, "{role:?} core: {core}");
        assert!(arms.abs() < 0.03, "{role:?} arms: {arms}");

        // Without stars, the display's scale is that of the galaxy's edge,
        // where the light is 0.1 magnitudes redder in each color.
        let usual = 10.0_f64.powf(-0.4 * (INTERCEPT + SLOPE * 0.1));
        assert!(
            (line.usual.share / usual - 1.0).abs() < 0.05,
            "{role:?}: {:?}",
            line.usual
        );
        assert!(
            (line.usual.other - 10.0_f64.powf(-0.04)).abs() < 0.05,
            "{role:?}: {:?}",
            line.usual
        );

        // One scale that clears the core cannot clear the arms.
        let base = if role == StackColorRole::Oiii {
            &galaxy.green
        } else {
            &galaxy.red
        };
        let base_sky = if role == StackColorRole::Oiii {
            SKY[GREEN]
        } else {
            SKY[RED]
        };
        let center = MIDDLE * SIDE + MIDDLE;
        let scale = f64::from(galaxy.continuum[center]) / (f64::from(base.data[center]) - base_sky);
        let flat: Vec<f32> = galaxy
            .line
            .data
            .iter()
            .zip(&base.data)
            .map(|(line, base)| (f64::from(*line) - scale * (f64::from(*base) - base_sky)) as f32)
            .collect();
        let flat = LinearImage::new(SIDE, SIDE, 1, flat).unwrap();
        let arms = galaxy.left(&flat, 70.0..110.0);
        assert!(arms.abs() > 0.1, "{role:?} one scale, arms: {arms}");
    }
}

#[test]
fn emission_is_left_in_the_line_and_out_of_the_fit() {
    let galaxy = galaxy(StackColorRole::Ha, true, 0.0005);
    let line = galaxy.subtract(StackColorRole::Ha, &by_galaxy()).unwrap();
    assert!(
        line.galaxy
            .unwrap()
            .thirds
            .iter()
            .map(|fit| fit.emission)
            .sum::<usize>()
            > 300,
        "{:?}",
        line.galaxy
    );
    for radii in [0.0..30.0, 40.0..80.0, 80.0..110.0] {
        let left = galaxy.left(&line.image, radii.clone());
        assert!(left.abs() < 0.03, "{radii:?}: {left}");
    }
}

#[test]
fn the_sky_keeps_its_level_and_a_missing_sample_stays_missing() {
    let mut galaxy = galaxy(StackColorRole::Ha, false, 0.0005);
    galaxy.blue.data[MIDDLE * SIDE + MIDDLE - 50] = f32::NAN;
    galaxy.line.data[5] = f32::NAN;
    let line = galaxy.subtract(StackColorRole::Ha, &by_galaxy()).unwrap();
    assert!(line.image.data[5].is_nan());
    // B gives only the color there, so the block around it falls back to
    // the scale of the galaxy's edge, and the pixel keeps a value.
    assert!(line.image.data[MIDDLE * SIDE + MIDDLE - 50].is_finite());
    let corner: f64 = (0..40)
        .flat_map(|y| (10..40).map(move |x| y * SIDE + x))
        .map(|at| f64::from(line.image.data[at]))
        .sum::<f64>()
        / 1200.0;
    assert!((corner - SKY[LINE]).abs() < 0.0002, "{corner}");
}

#[test]
fn the_strengths_scale_what_is_subtracted() {
    let galaxy = galaxy(StackColorRole::Ha, false, 0.0005);
    let settings = ColorContinuum {
        strength: 0.9,
        ..by_galaxy()
    };
    let line = galaxy.subtract(StackColorRole::Ha, &settings).unwrap();
    let left = galaxy.left(&line.image, 0.0..100.0);
    assert!((left - 0.1).abs() < 0.02, "{left}");

    let settings = ColorContinuum {
        core_strength: 0.8,
        ..by_galaxy()
    };
    let line = galaxy.subtract(StackColorRole::Ha, &settings).unwrap();
    let core = galaxy.left(&line.image, 0.0..10.0);
    let arms = galaxy.left(&line.image, 110.0..130.0);
    assert!((core - 0.2).abs() < 0.02, "{core}");
    assert!(arms.abs() < 0.03, "{arms}");
}

#[test]
fn a_picture_without_a_galaxy_is_refused() {
    let mut galaxy = galaxy(StackColorRole::Ha, false, 0.0005);
    for plane in [
        &mut galaxy.line,
        &mut galaxy.red,
        &mut galaxy.green,
        &mut galaxy.blue,
    ] {
        // The corner of the picture alone, over and over: sky.
        let sky: Vec<f32> = (0..SIDE * SIDE)
            .map(|at| plane.data[(at / SIDE % 40) * SIDE + at % SIDE % 40])
            .collect();
        plane.data = sky;
    }
    let error = galaxy
        .subtract(StackColorRole::Ha, &by_galaxy())
        .unwrap_err();
    assert!(error.contains("no galaxy"), "{error}");
}

/// Stars of many colors, and the light each gives in the line.
fn stars(line: impl Fn(f64, f64) -> f64) -> Vec<[f64; 2]> {
    (0..60)
        .map(|at| {
            let base = 100.0 * (1.0 + (at % 7) as f64);
            let other = base * (0.3 + 0.01 * (at * 17 % 60) as f64);
            let line = line(base, other);
            [base / line, other / line]
        })
        .collect()
}

#[test]
fn a_weight_may_be_negative() {
    let fit = weigh(&stars(|base, other| 0.07 * base - 0.03 * other)).unwrap();
    assert!((fit.weights[0] - 0.07).abs() < 1e-6, "{fit:?}");
    assert!((fit.weights[1] + 0.03).abs() < 1e-6, "{fit:?}");
    assert_eq!(fit.used, 60);
    // The usual star is halfway along the colors, from 0.3 to 0.9.
    assert!((fit.usual.other - 0.6).abs() < 0.02, "{fit:?}");
    assert!((fit.usual.share - 0.052).abs() < 0.001, "{fit:?}");
}

#[test]
fn stars_with_emission_do_not_move_the_weights() {
    let mut all = stars(|base, other| 0.04 * base + 0.05 * other);
    for star in all.iter_mut().step_by(6) {
        // Half as much light again in the line.
        *star = star.map(|value| value / 1.5);
    }
    let fit = weigh(&all).unwrap();
    assert!((fit.weights[0] - 0.04).abs() < 1e-3, "{fit:?}");
    assert!((fit.weights[1] - 0.05).abs() < 1e-3, "{fit:?}");
    assert_eq!(fit.used, 50);
}

#[test]
fn stars_of_one_color_need_one_image() {
    let fit = weigh(&[[20.0, 10.0]; 30]).unwrap();
    assert!(
        (fit.weights[0] - 0.05).abs() < 1e-9 && fit.weights[1] == 0.0,
        "{fit:?}"
    );
    assert!(weigh(&[[20.0, 10.0]; 5]).is_none());
}

#[test]
fn star_weights_clear_the_whole_picture_and_keep_the_sky() {
    let side = 64;
    let noise = |at: usize| ((at * 7919) % 101) as f32 / 101.0 * 0.001;
    let plane = |sky: f32, scale: f32, from: usize| {
        let data = (0..side * side)
            .map(|at| {
                let light = if at % side > 40 { 1.0 } else { 0.0 };
                sky + noise(at + from) + scale * light
            })
            .collect();
        LinearImage::new(side, side, 1, data).unwrap()
    };
    let (red, green) = (plane(0.2, 1.0, 3), plane(0.3, 0.5, 11));
    let line = plane(0.1, 0.07 - 0.03 * 0.5, 29);
    let broadband = Broadband {
        red: Some(&red),
        green: Some(&green),
        blue: None,
    };
    let stars = StarWeights {
        weights: [0.07, -0.03],
        used: 50,
        left: 0.01,
        usual: UsualLight {
            share: 0.055,
            other: 0.5,
        },
    };
    let settings = ColorContinuum::default();
    let result = subtract(
        StackColorRole::Ha,
        &line,
        broadband,
        &settings,
        Some(&stars),
    )
    .unwrap();
    assert!(result.galaxy.is_none());
    for value in &result.image.data {
        assert!((value - 0.1005).abs() < 0.001, "{value}");
    }
    // The level of the sky is the line's own, and that of a lit place has
    // the continuum taken out.
    let sky = result.level(0.1005, [0.2005, 0.3005]);
    assert!((sky - 0.1005).abs() < 1e-4, "{sky}");
    let lit = result.level(0.1005 + 0.055, [1.2005, 0.8005]);
    assert!((lit - 0.1005).abs() < 1e-4, "{lit}");
    let refused = |role, stars| subtract(role, &line, broadband, &settings, stars).unwrap_err();
    assert!(refused(StackColorRole::Ha, None).contains("too few"));
    assert!(refused(StackColorRole::Oiii, Some(&stars)).contains("G and B"));
}
