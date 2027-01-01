use super::super::tests::{run, setup};
use super::super::{
    artifacts_exist, cache_dir, mapped_input_identity, store_linear, CombinedColorRecipe,
    ContinuumMode, EmissionLineSettings, StackColorJob, StackColorKind, StackNarrowbandPalette,
};
use super::*;
use crate::color::tests::channel;
use crate::host::StackHost;

const WIDTH: usize = 480;
const HEIGHT: usize = 360;

/// The sky of the line, R, G and B.
const SKY: [f64; 4] = [100.0, 400.0, 300.0, 200.0];

/// Where the field has emission and no star.
const GAS: [usize; 2] = [231, 171];

/// How a star's light in R and G makes its light in Ha: a red star gives a
/// larger share of its R light than a blue one.
const HA: [f64; 2] = [0.09, -0.04];
/// The same for OIII, from G and B.
const OIII: [f64; 2] = [0.02, 0.05];

/// A field of stars from red to blue, with a patch of emission in the line.
fn field(line: StackColorRole) -> BTreeMap<StackColorRole, LinearImage> {
    let mut place = 11_u32;
    let mut noise = move || {
        place = place.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (f64::from(place >> 8) / f64::from(1_u32 << 24) - 0.5) * 2.0
    };
    let mut light = vec![[0.0_f64; 4]; WIDTH * HEIGHT];
    for (at, (row, column)) in (0..8)
        .flat_map(|row| (0..11).map(move |column| (row, column)))
        .enumerate()
    {
        let (x, y) = (
            30.0 + 42.0 * column as f64 + 0.37 * (at % 3) as f64,
            26.0 + 44.0 * row as f64 + 0.29 * (at % 4) as f64,
        );
        // From blue, with as much light in B as in R, to red.
        let step = (at * 37 % 88) as f64 / 88.0;
        let red = 2_000.0 * (1.0 + (at % 9) as f64);
        let green = red * (1.0 - 0.45 * step);
        let blue = green * (1.0 - 0.55 * step);
        let under = if line == StackColorRole::Oiii {
            OIII[0] * green + OIII[1] * blue
        } else {
            HA[0] * red + HA[1] * green
        };
        for dy in -12_i32..=12 {
            for dx in -12_i32..=12 {
                let (px, py) = (x.round() as i32 + dx, y.round() as i32 + dy);
                if px < 0 || py < 0 || px >= WIDTH as i32 || py >= HEIGHT as i32 {
                    continue;
                }
                let radius = (f64::from(px) - x).powi(2) + (f64::from(py) - y).powi(2);
                let profile = (-radius / (2.0 * 1.8 * 1.8)).exp();
                let pixel = &mut light[py as usize * WIDTH + px as usize];
                for (value, star) in pixel.iter_mut().zip([under, red, green, blue]) {
                    *value += star * profile;
                }
            }
        }
    }
    for y in GAS[1] - 5..=GAS[1] + 5 {
        for x in GAS[0] - 5..=GAS[0] + 5 {
            light[y * WIDTH + x][0] += 50.0;
        }
    }
    [
        line,
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ]
    .into_iter()
    .enumerate()
    .map(|(plane, role)| {
        let data = light
            .iter()
            .map(|pixel| (pixel[plane] + SKY[plane] + noise()) as f32)
            .collect();
        (role, LinearImage::new(WIDTH, HEIGHT, 1, data).unwrap())
    })
    .collect()
}

struct Preview {
    root: tempfile::TempDir,
    state: std::sync::Arc<crate::test_host::TestHost>,
    job: StackColorJob,
    images: BTreeMap<StackColorRole, LinearImage>,
}

impl Preview {
    /// An RGB picture to which `line` is added, with its continuum followed
    /// by the stars' colors.
    fn new(line: StackColorRole) -> Self {
        let root = tempfile::tempdir().unwrap();
        let (state, mut job, _) = setup(root.path(), ContinuumMode::Automatic);
        let images = field(line);
        job.sources
            .retain(|source| source.role != StackColorRole::Ha);
        job.sources
            .push(channel(line, "line", &"9".repeat(64), false));
        let emission = job.processing.as_mut().unwrap().emission.as_mut().unwrap();
        emission.color = Some(ColorContinuum::default());
        emission.lines = BTreeMap::from([(line, EmissionLineSettings::default())]);
        // No star of the field reaches it.
        emission.saturation = images.keys().map(|role| (*role, 1.0e6)).collect();
        store_linear(
            root.path(),
            job.linear_input_id.as_deref().unwrap(),
            &images,
            &[],
        )
        .unwrap();
        Self {
            root,
            state,
            job,
            images,
        }
    }

    fn settings(&mut self) -> &mut EmissionProcessing {
        self.job
            .processing
            .as_mut()
            .unwrap()
            .emission
            .as_mut()
            .unwrap()
    }

    fn run(&mut self) -> Result<Option<LinearImage>, String> {
        run(&self.state, &self.job, self.root.path(), &mut self.images)
    }

    fn finished(&self) -> StackColorJob {
        self.state
            .stack_previews()
            .get_color(&self.job.job_id)
            .unwrap()
    }

    /// The kept residual of the picture's one line.
    fn residual(&self) -> LinearImage {
        let job = self.finished();
        let path = cache_dir(
            self.root.path(),
            job.linear_input_id.as_deref().unwrap(),
            job.continuum[0].cache_id.as_deref().unwrap(),
        )
        .join("residual.fits");
        psf_studio_core::image_io::open_linear_frame(path)
            .unwrap()
            .image
    }
}

#[test]
fn red_and_blue_stars_are_cleared_and_the_emission_keeps_its_light() {
    for (line, weights) in [(StackColorRole::Ha, HA), (StackColorRole::Oiii, OIII)] {
        let mut preview = Preview::new(line);
        let contribution = preview.run().unwrap().unwrap();
        let job = preview.finished();
        let result = &job.continuum[0];
        assert_eq!(result.status, "applied", "{line:?}: {}", result.detail);
        assert!(result.plan.is_none());
        assert!(artifacts_exist(preview.root.path(), &job));
        let found = result.by_color.as_ref().unwrap();
        for (found, expected) in found.star_weights.unwrap().iter().zip(weights) {
            assert!((found - expected).abs() < 0.003, "{line:?}: {found}");
        }

        let residual = preview.residual();
        for (at, value) in residual.data.iter().enumerate() {
            let (x, y) = (at % WIDTH, at / WIDTH);
            let gas = x.abs_diff(GAS[0]) <= 5 && y.abs_diff(GAS[1]) <= 5;
            let expected = SKY[0] + if gas { 50.0 } else { 0.0 };
            // The brightest star has some 600 in the line.
            assert!(
                (f64::from(*value) - expected).abs() < 25.0,
                "{line:?} at {x}, {y}: {value}"
            );
        }

        // Ha is added to R alone, and OIII to G and B.
        let gas = (GAS[1] * WIDTH + GAS[0]) * 3;
        let added = &contribution.data[gas..gas + 3];
        let channels = if line == StackColorRole::Oiii {
            [false, true, true]
        } else {
            [true, false, false]
        };
        for (value, added_to) in added.iter().zip(channels) {
            assert_eq!(*value > 0.0, added_to, "{line:?}: {added:?}");
        }
    }
}

#[test]
fn the_amount_reuses_the_kept_line_and_the_strength_does_not() {
    let mut preview = Preview::new(StackColorRole::Ha);
    let first = preview.run().unwrap().unwrap();
    let kept = preview.finished().continuum[0].clone();
    let again = preview.run().unwrap().unwrap();
    assert_eq!(again.data, first.data);

    preview
        .settings()
        .lines
        .get_mut(&StackColorRole::Ha)
        .unwrap()
        .amount = 0.5;
    let doubled = preview.run().unwrap().unwrap();
    let result = preview.finished().continuum[0].clone();
    assert_eq!(result.cache_id, kept.cache_id);
    assert_eq!(result.background_offset, kept.background_offset);
    let gas = (GAS[1] * WIDTH + GAS[0]) * 3;
    assert!((doubled.data[gas] / first.data[gas] - 2.0).abs() < 1e-3);

    preview.settings().color.as_mut().unwrap().strength = 0.5;
    preview.run().unwrap();
    assert_ne!(preview.finished().continuum[0].cache_id, kept.cache_id);
}

#[test]
fn a_line_that_cannot_be_fitted_says_why() {
    // Without a saturation level or clipping maps no star can be chosen.
    let mut preview = Preview::new(StackColorRole::Ha);
    preview.settings().saturation.clear();
    assert!(preview.run().unwrap().is_none());
    let result = preview.finished().continuum[0].clone();
    assert_eq!(result.status, "skipped");
    assert!(result.detail.contains("clipping"), "{}", result.detail);
    assert!(result.by_color.is_none());
    // The reason is kept.
    assert!(preview.run().unwrap().is_none());
    assert_eq!(preview.finished().continuum[0].detail, result.detail);

    // A field of stars has no galaxy.
    let mut preview = Preview::new(StackColorRole::Ha);
    preview.settings().color.as_mut().unwrap().colors = ContinuumColors::Galaxy;
    assert!(preview.run().unwrap().is_none());
    let result = preview.finished().continuum[0].clone();
    assert_eq!(result.status, "skipped");
    assert!(result.detail.contains("galaxy"), "{}", result.detail);
}

#[test]
fn a_mapped_line_is_replaced_by_its_residual() {
    let mut preview = Preview::new(StackColorRole::Ha);
    let mut oiii = field(StackColorRole::Oiii);
    preview.images.insert(
        StackColorRole::Oiii,
        oiii.remove(&StackColorRole::Oiii).unwrap(),
    );
    store_linear(
        preview.root.path(),
        preview.job.linear_input_id.as_deref().unwrap(),
        &preview.images,
        &[],
    )
    .unwrap();
    preview.job.kind = StackColorKind::Narrowband;
    preview.job.palette = Some(StackNarrowbandPalette::Hoo);
    preview.job.combination = Some(CombinedColorRecipe::BroadbandStructure);
    preview.job.sources.push(channel(
        StackColorRole::Oiii,
        "OIII",
        &"8".repeat(64),
        false,
    ));
    let settings = preview.settings();
    settings
        .lines
        .insert(StackColorRole::Oiii, Default::default());
    settings.saturation.insert(StackColorRole::Oiii, 1.0e6);
    let red = preview.images[&StackColorRole::Red].data.clone();
    assert!(preview.run().unwrap().is_none());
    assert!(preview
        .finished()
        .continuum
        .iter()
        .all(|line| line.status == "applied"));
    assert_eq!(preview.images[&StackColorRole::Red].data, red);
    // The display's black is the line's own, near its sky.
    let line = &preview.images[&StackColorRole::Ha].data;
    let mean = line.iter().map(|value| f64::from(*value)).sum::<f64>() / line.len() as f64;
    assert!(mean.abs() < 0.1, "{mean}");
}

#[test]
fn numbers_a_mode_does_not_read_stop_nothing() {
    let mut config = EmissionProcessing {
        color: Some(ColorContinuum {
            strength: 2.0,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(config.validate().is_err());
    config.mode = ContinuumMode::Manual;
    assert!(config.validate().is_ok());
}

#[test]
fn one_scale_keeps_its_identity_and_a_color_setting_changes_it() {
    let mut config = EmissionProcessing::default();
    let one_scale = mapped_input_identity("linear", "clip", Some(&config)).unwrap();
    assert!(!one_scale.contains("color"), "{one_scale}");
    config.color = Some(ColorContinuum::default());
    let stars = mapped_input_identity("linear", "clip", Some(&config)).unwrap();
    assert_ne!(stars, one_scale);

    // Manual weights do not read the color settings.
    config.mode = ContinuumMode::Manual;
    let manual = mapped_input_identity("linear", "clip", Some(&config)).unwrap();
    config.color = None;
    assert_eq!(
        mapped_input_identity("linear", "clip", Some(&config)).unwrap(),
        manual
    );
}
