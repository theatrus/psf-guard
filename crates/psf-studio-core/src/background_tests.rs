//! Tests of the Background extraction step's GraXpert method and of its
//! reference image, through the preparation of a picture.

use crate::background_method::{self, Method};
use crate::calibration::{write_solve, FirstStack, KeptSolve, WcsResponse};
use crate::channels::{LinearProgram, LinearStep, RegisteredChannels};
use crate::color::StackColorRole;
use crate::prepare::{
    linear_steps, new_document, place_references, prepare_store, write_file_sources, Calibration,
    NoTools, Prepare, StackFile,
};
use crate::studio::{
    flow_operations as op, step_channel, Document, FileStamp, LayerFile, StageKind,
};
use crate::tools::chain::ProcessingStep;
use crate::tools::graxpert::{self, testing as stand_in, GraXpertTool};
use crate::tools::host::{HostTools, LocalHost};
use seiza_fits::{HeaderValue, WriteHeaderCard};
use std::path::{Path, PathBuf};

/// Noise from −0.5 to 0.5, the same every run.
fn noise(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed;
    move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / (1 << 24) as f32 - 0.5
    }
}

/// Writes a mono FITS stack of `filter`.
fn write_stack(
    path: &Path,
    width: usize,
    height: usize,
    samples: &[f32],
    filter: &str,
    more: &[WriteHeaderCard],
) {
    let mut cards = vec![WriteHeaderCard::new(
        "FILTER",
        HeaderValue::String(filter.into()),
    )];
    cards.extend_from_slice(more);
    seiza_fits::write_f32_image(
        path,
        width,
        height,
        seiza_fits::F32ImageData::Mono(samples),
        &cards,
    )
    .expect("the stack is written");
}

/// The id of a document's Background extraction step.
fn background_step(document: &Document) -> uuid::Uuid {
    document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .find(|step| step.kind.name() == op::BACKGROUND)
        .expect("a new picture extracts its background")
        .id
}

/// Changes the settings of a document's Background extraction step.
fn change_background(document: &mut Document, change: impl FnOnce(&mut serde_json::Value)) {
    let id = background_step(document);
    let mut settings = match &document.step(id).unwrap().1.kind {
        crate::studio::StepKind::Operation { settings, .. } => settings.clone(),
        crate::studio::StepKind::Heal { .. } => unreachable!(),
    };
    change(&mut settings);
    assert!(document.set_step_settings(id, settings));
}

/// The median of the samples of `plane`, `width` wide, in the box from
/// (`x`, `y`), `size` wide and high.
fn patch_median(plane: &[f32], width: usize, x: usize, y: usize, size: usize) -> f32 {
    let mut samples: Vec<f32> = (y..y + size)
        .flat_map(|row| {
            plane[row * width + x..row * width + x + size]
                .iter()
                .copied()
        })
        .filter(|sample| sample.is_finite())
        .collect();
    samples.sort_by(f32::total_cmp);
    samples[samples.len() / 2]
}

/// The highest less the lowest of the medians of square patches `size`
/// pixels wide, one at the middle of each cell of a `grid` by `grid`
/// division of the plane, without the cells fewer than `rim` from the
/// middle block: with a rim, only the cells within `rim` of an edge count.
fn patch_spread(
    plane: &[f32],
    width: usize,
    height: usize,
    grid: usize,
    rim: Option<usize>,
    size: usize,
) -> f32 {
    let medians: Vec<f32> = (0..grid)
        .flat_map(|row| (0..grid).map(move |column| (column, row)))
        .filter(|(column, row)| {
            rim.is_none_or(|rim| {
                let near_edge = |at: usize| at < rim || at >= grid - rim;
                near_edge(*column) || near_edge(*row)
            })
        })
        .map(|(column, row)| {
            let x = (2 * column + 1) * width / (2 * grid) - size / 2;
            let y = (2 * row + 1) * height / (2 * grid) - size / 2;
            patch_median(plane, width, x, y, size)
        })
        .collect();
    let highest = medians.iter().copied().fold(f32::MIN, f32::max);
    let lowest = medians.iter().copied().fold(f32::MAX, f32::min);
    highest - lowest
}

/// How far the sky's level differs across a plane: the highest less the
/// lowest of the medians of 64 square patches, eight a side, spread evenly
/// over it, each an eighth of the plane's shorter side wide.
fn sky_spread(plane: &[f32], width: usize, height: usize) -> f32 {
    patch_spread(
        plane,
        width,
        height,
        8,
        None,
        (width.min(height) / 8).max(1),
    )
}

/// How far the sky's level differs around an object in the middle of a
/// frame: the highest less the lowest of the medians of 64 square patches,
/// the two outer rings of a ten by ten grid, each a sixteenth of the
/// frame's shorter side wide. The 36 patches in the middle, where the
/// object is, are left out.
fn outer_sky_spread(plane: &[f32], width: usize, height: usize) -> f32 {
    patch_spread(
        plane,
        width,
        height,
        10,
        Some(2),
        (width.min(height) / 16).max(1),
    )
}

const WIDTH: usize = 256;
const HEIGHT: usize = 160;
/// The gradient of the GraXpert tests' stack: its rise from left to right,
/// in ADU, over a sky at [`SKY`].
const RISE: f32 = 300.0;
const SKY: f32 = 400.0;

/// A stack in ADU with a gradient from left to right, noise and stars,
/// and the gradient alone.
fn gradient_stack() -> (Vec<f32>, Vec<f32>) {
    let mut noise = noise(11);
    let gradient: Vec<f32> = (0..WIDTH * HEIGHT)
        .map(|at| SKY + RISE * (at % WIDTH) as f32 / (WIDTH - 1) as f32)
        .collect();
    let samples = gradient
        .iter()
        .enumerate()
        .map(|(at, sky)| {
            let (x, y) = ((at % WIDTH) as f32, (at / WIDTH) as f32);
            let stars: f32 = (0..30)
                .map(|star| {
                    let star = star as f32;
                    let (cx, cy) = (9.0 + (star * 53.0) % 238.0, 7.0 + (star * 29.0) % 146.0);
                    9000.0 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 5.0).exp()
                })
                .sum();
            sky + 6.0 * noise() + stars
        })
        .collect();
    (samples, gradient)
}

/// GraXpert's stand-in with the background model of [`gradient_stack`],
/// on the scale GraXpert works in: 0 at the stack's lowest sample and 1 at
/// its highest.
fn gradient_stand_in(folder: &Path, samples: &[f32], gradient: &[f32]) -> graxpert::GraXpert {
    let low = samples.iter().copied().fold(f32::MAX, f32::min);
    let high = samples.iter().copied().fold(f32::MIN, f32::max);
    let model = seiza_stacking::LinearImage::new(
        WIDTH,
        HEIGHT,
        1,
        gradient
            .iter()
            .map(|sky| (sky - low) / (high - low))
            .collect(),
    )
    .unwrap();
    stand_in::stand_in(folder, &model)
}

/// A Background extraction step whose method is GraXpert runs GraXpert on
/// each input through the processing tools, keeps the result so a repeat
/// run starts nothing, applies the step's strength, and is left to run
/// later when the preparation has no tools.
#[test]
fn graxpert_extracts_the_background_of_a_background_extraction_step() {
    let folder = tempfile::tempdir().unwrap();
    let (samples, gradient) = gradient_stack();
    let file = folder.path().join("M27_Ha.fits");
    write_stack(&file, WIDTH, HEIGHT, &samples, "Ha", &[]);
    let tool_folder = folder.path().join("graxpert");
    std::fs::create_dir_all(&tool_folder).unwrap();
    let program = gradient_stand_in(&tool_folder, &samples, &gradient);
    let host = LocalHost::with_rc_astro(None).with_engine(Box::new(GraXpertTool(Some(program))));

    let roles = [StackColorRole::Ha];
    let mut document = new_document("M 27", &roles).unwrap();
    let step = background_step(&document);
    change_background(&mut document, |settings| {
        background_method::set_method(settings, Method::GraXpert);
        settings["strength"] = 1.0.into();
    });
    let cache = folder.path().join("picture.sources");
    let tools = HostTools {
        host: &host,
        cache: &cache,
        cancel: None,
    };
    let run = |document: &Document| {
        let (steps, skipped) = linear_steps::<ProcessingStep>(document, &roles, true).unwrap();
        assert!(skipped.is_empty());
        assert!(matches!(
            &steps[0],
            LinearStep::Background { tool: Some(tool), .. } if tool.provider == "graxpert"
        ));
        let heard = std::sync::Mutex::new(Vec::new());
        let prepared = RegisteredChannels::prepare(
            &[(roles[0], file.as_path())],
            Some(&LinearProgram {
                tools: Some(&tools),
                sources: [(roles[0], ("mono:test:0".to_string(), "r1".to_string()))].into(),
                steps,
                sums: Vec::new(),
                keep_empty_edges: Default::default(),
                short_exposures: Default::default(),
                progress: &|channel, tool, _| {
                    heard.lock().unwrap().push(format!("{channel}: {tool}"))
                },
                stopped: &|| false,
                masks: Default::default(),
                sky: None,
            }),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        (prepared, heard.into_inner().unwrap())
    };

    let (prepared, heard) = run(&document);
    assert!(heard.iter().any(|line| line == "ha: GraXpert"), "{heard:?}");
    assert_eq!(prepared.tools, [(roles[0], "graxpert".to_string())]);
    // The step's plane is the input with the gradient gone, at the level
    // GraXpert keeps: the model's mean.
    let corrected = prepared.plane(&step_channel("ha", step)).unwrap();
    assert!(sky_spread(&samples, WIDTH, HEIGHT) > 0.8 * RISE);
    assert!(
        sky_spread(&corrected.data, WIDTH, HEIGHT) < 4.0,
        "{}",
        sky_spread(&corrected.data, WIDTH, HEIGHT)
    );
    let level = patch_median(&corrected.data, WIDTH, 100, 60, 16);
    assert!((level - (SKY + RISE / 2.0)).abs() < 4.0, "{level}");
    // GraXpert ran once, with its default settings.
    let asked = stand_in::arguments(&tool_folder);
    assert!(
        asked.contains("-smoothing 0 -ai_version 1.0.1 -bg"),
        "{asked}"
    );

    // The same picture again: the result is read, and GraXpert is not
    // started.
    std::fs::remove_file(tool_folder.join("arguments.txt")).unwrap();
    let (again, _) = run(&document);
    assert_eq!(stand_in::arguments(&tool_folder), "");
    assert_eq!(
        again.plane(&step_channel("ha", step)).unwrap().data,
        corrected.data
    );

    // Another setting is another result. At half strength the input after
    // the step keeps half the gradient, and the step's plane is still the
    // correction in full.
    change_background(&mut document, |settings| {
        background_method::set_smoothing(settings, 0.5);
        settings["strength"] = 0.5.into();
    });
    let (half, _) = run(&document);
    assert!(stand_in::arguments(&tool_folder).contains("-smoothing 0.5 "));
    assert!(
        sky_spread(
            &half.plane(&step_channel("ha", step)).unwrap().data,
            WIDTH,
            HEIGHT
        ) < 4.0
    );
    let after = half.last_state("ha").unwrap();
    let left = sky_spread(&after.data, WIDTH, HEIGHT);
    assert!(
        (left - 0.5 * sky_spread(&samples, WIDTH, HEIGHT)).abs() < 4.0,
        "{left}"
    );

    // Without tools the step is left to run later, as a tool step is.
    let (steps, skipped) = linear_steps::<serde_json::Value>(&document, &roles, false).unwrap();
    assert!(steps.is_empty());
    assert!(skipped.contains(&step));
}

/// A whole preparation with GraXpert as the background's method: the
/// store's record lists the step with its tool, so PSF Studio shows it as
/// run, and a preparation without tools leaves it out.
#[test]
fn a_prepared_store_records_whether_graxpert_ran() {
    let folder = tempfile::tempdir().unwrap();
    let (samples, gradient) = gradient_stack();
    let file = folder.path().join("M27_Ha.fits");
    write_stack(&file, WIDTH, HEIGHT, &samples, "Ha", &[]);
    let tool_folder = folder.path().join("graxpert");
    std::fs::create_dir_all(&tool_folder).unwrap();
    let program = gradient_stand_in(&tool_folder, &samples, &gradient);
    let host = LocalHost::with_rc_astro(None).with_engine(Box::new(GraXpertTool(Some(program))));
    let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
    let mut document = new_document("M 27", &[stack.role]).unwrap();
    change_background(&mut document, |settings| {
        background_method::set_method(settings, Method::GraXpert);
    });
    let output = folder.path().join("picture.pgtiles");
    let sources = output.with_extension("sources");
    let background_ran = |tools: Option<&HostTools<'_, LocalHost>>| {
        let lines = std::sync::Mutex::new(Vec::new());
        prepare_store(Prepare {
            stacks: &[stack.stack()],
            document: &document,
            tools,
            folder: &sources,
            output: &output,
            calibrate: &|_| Calibration::NotAsked,
            sky: None,
            report: &|line| lines.lock().unwrap().push(line.to_string()),
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        let record: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(output.with_extension("prepared.json")).unwrap(),
        )
        .unwrap();
        let ran = record["program"]["ha"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["operation"] == op::BACKGROUND)
            .cloned();
        (ran, lines.into_inner().unwrap())
    };
    let (ran, lines) = background_ran(Some(&HostTools {
        host: &host,
        cache: &sources,
        cancel: None,
    }));
    let ran = ran.expect("the background extraction ran");
    assert_eq!(ran["settings"]["tool"]["provider"], "graxpert");
    assert!(
        lines.iter().any(|line| line.contains("tools: graxpert")),
        "{lines:?}"
    );
    // No tools: the step did not run, and the record says so.
    let (ran, _) = background_ran(None);
    assert_eq!(ran, None);
}

/// In PSF Guard's settings GraXpert is the first step of a channel's tool
/// chain, and in a document it is the method of a Background extraction
/// step: each converts to the other.
#[test]
fn a_graxpert_chain_step_and_a_background_step_s_method_convert_to_each_other() {
    use crate::studio::{color_setup_from_document, document_from_color_setup, StepKind};
    let setup = serde_json::json!({
        "input_rc_astro": {
            "ha": { "steps": [
                { "provider": "graxpert", "parameters": { "smoothing": 0.3 } },
                { "provider": "nxt", "parameters": {} },
            ] },
        },
    });
    let document = document_from_color_setup("M 27", &setup, &["ha", "oiii"]).unwrap();
    let linear = &document.stage(StageKind::Linear).steps;
    let background = linear
        .iter()
        .find(|step| step.kind.name() == op::BACKGROUND)
        .expect("the chain's GraXpert step is a Background extraction step");
    assert_eq!(background.band.as_deref(), Some("ha"));
    let StepKind::Operation { settings, .. } = &background.kind else {
        unreachable!()
    };
    assert_eq!(background_method::method(settings), Method::GraXpert);
    assert_eq!(background_method::smoothing(settings), 0.3);
    assert!(linear
        .iter()
        .any(|step| step.kind.name() == op::NOISE_REDUCTION));
    // The step changes its input, and no other.
    assert!(crate::studio::changes_input(background, "ha"));
    assert!(!crate::studio::changes_input(background, "oiii"));
    // It runs on its input alone.
    let roles = [StackColorRole::Ha, StackColorRole::Oiii];
    let (steps, _) = linear_steps::<ProcessingStep>(&document, &roles, true).unwrap();
    assert!(steps.iter().any(|step| matches!(
        step,
        LinearStep::Background { roles, tool: Some(_), .. } if roles == &[StackColorRole::Ha]
    )));

    // Back to PSF Guard's settings: the chain has its GraXpert step first,
    // and there is no background extraction of Seiza's.
    let back = color_setup_from_document(&document).unwrap();
    let chain = back["input_rc_astro"]["ha"]["steps"].as_array().unwrap();
    assert_eq!(chain[0]["provider"], "graxpert");
    assert_eq!(chain[0]["parameters"]["smoothing"], 0.3);
    assert_eq!(chain[1]["provider"], "nxt");
    assert_eq!(back.get("background_extraction"), None);

    // A document's step for every input is each input's first chain step
    // in PSF Guard, and a reference image, which PSF Guard has no place
    // for, is left out of its settings.
    let mut document = new_document("M 27", &roles).unwrap();
    change_background(&mut document, |settings| {
        background_method::set_method(settings, Method::GraXpert);
    });
    let back = color_setup_from_document(&document).unwrap();
    for channel in ["ha", "oiii"] {
        assert_eq!(
            back["input_rc_astro"][channel]["steps"][0]["provider"], "graxpert",
            "{channel}"
        );
    }
    assert_eq!(back.get("background_extraction"), None);
    change_background(&mut document, |settings| {
        background_method::set_method(settings, Method::Multiscale);
        background_method::set_reference(
            settings,
            Some(&LayerFile {
                name: "wide.fits".into(),
                stamp: FileStamp {
                    bytes: 1,
                    modified_nanos: 1,
                    sha256: "cd".repeat(32),
                },
                follows: None,
                origin: None,
            }),
            None,
        );
    });
    assert_eq!(document.kept_files().len(), 1);
    assert_eq!(document.kept_files()[0].1.name, "wide.fits");
    let back = color_setup_from_document(&document).unwrap();
    assert_eq!(
        back["background_extraction"]["config"]["model"]["kind"],
        "multiscale"
    );
    assert_eq!(back["background_extraction"].get("reference"), None);
    assert_eq!(back.get("input_rc_astro"), None);
}

// ---- the reference image ------------------------------------------------

const PICTURE: (usize, usize) = (512, 384);
const REFERENCE: (usize, usize) = (440, 360);
/// The picture's stars: where each is on the picture, and how bright.
fn stars() -> Vec<(f64, f64, f64)> {
    (0..60)
        .map(|star| {
            let at = f64::from(star);
            (
                14.0 + (at * 97.0) % 484.0,
                12.0 + (at * 61.0) % 360.0,
                300.0 + (at * 131.0) % 900.0,
            )
        })
        .collect()
}

/// The sky both images show, at a point of the picture's grid, with stars
/// of width `sigma` pixels that hold the same flux whatever their width:
/// a nebula that fills a third of the frame, and the stars.
fn shared_sky(x: f64, y: f64, sigma: f64) -> f64 {
    let nebula =
        60.0 * (-((x - 290.0).powi(2) + (y - 170.0).powi(2)) / (2.0 * 80.0_f64.powi(2))).exp();
    let stars: f64 = stars()
        .iter()
        .map(|(cx, cy, flux)| {
            let distance = (x - cx).powi(2) + (y - cy).powi(2);
            if distance > 40.0 * sigma * sigma {
                return 0.0;
            }
            flux * (1.8 / sigma).powi(2) * (-distance / (2.0 * sigma * sigma)).exp()
        })
        .sum();
    nebula + stars
}

/// The gradient only the picture has: a glow from one corner over a slope.
fn picture_gradient(x: f64, y: f64) -> f64 {
    45.0 * (-(x * x + y * y) / (2.0 * 260.0_f64.powi(2))).exp() + 12.0 * x / 511.0
}

/// The picture's plate solution: one arcsecond a pixel, north up.
fn picture_wcs() -> seiza::Wcs {
    let scale = 1.0 / 3600.0;
    seiza::Wcs {
        crval: (299.9, 22.72),
        crpix: (255.5, 191.5),
        cd: [[-scale, 0.0], [0.0, scale]],
        sip: None,
    }
}

/// How the reference lies over the picture: its pixel (u, v) shows the
/// picture's pixel `to_picture(u, v)`. It is twice as coarse, turned by
/// five degrees, and centred `shift` picture pixels from the picture's
/// middle.
struct Overlay {
    shift: (f64, f64),
}

impl Overlay {
    const SCALE: f64 = 2.0;
    const TURN_DEGREES: f64 = 5.0;

    fn matrix() -> [[f64; 2]; 2] {
        let (sin, cos) = Self::TURN_DEGREES.to_radians().sin_cos();
        [
            [Self::SCALE * cos, -Self::SCALE * sin],
            [Self::SCALE * sin, Self::SCALE * cos],
        ]
    }

    fn centres(&self) -> ((f64, f64), (f64, f64)) {
        let reference = (
            (REFERENCE.0 - 1) as f64 / 2.0,
            (REFERENCE.1 - 1) as f64 / 2.0,
        );
        let picture = (
            (PICTURE.0 - 1) as f64 / 2.0 + self.shift.0,
            (PICTURE.1 - 1) as f64 / 2.0 + self.shift.1,
        );
        (reference, picture)
    }

    fn to_picture(&self, u: f64, v: f64) -> (f64, f64) {
        let m = Self::matrix();
        let ((uc, vc), (xc, yc)) = self.centres();
        let (du, dv) = (u - uc, v - vc);
        (
            m[0][0] * du + m[0][1] * dv + xc,
            m[1][0] * du + m[1][1] * dv + yc,
        )
    }

    /// The reference's plate solution, from the picture's: the same
    /// tangent point, seen through the overlay.
    fn wcs(&self) -> seiza::Wcs {
        let picture = picture_wcs();
        let m = Self::matrix();
        let ((uc, vc), (xc, yc)) = self.centres();
        // The reference pixel that shows the picture's reference pixel.
        let (dx, dy) = (picture.crpix.0 - xc, picture.crpix.1 - yc);
        let determinant = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let crpix = (
            uc + (m[1][1] * dx - m[0][1] * dy) / determinant,
            vc + (-m[1][0] * dx + m[0][0] * dy) / determinant,
        );
        let cd = picture.cd;
        seiza::Wcs {
            crval: picture.crval,
            crpix,
            cd: [
                [
                    cd[0][0] * m[0][0] + cd[0][1] * m[1][0],
                    cd[0][0] * m[0][1] + cd[0][1] * m[1][1],
                ],
                [
                    cd[1][0] * m[0][0] + cd[1][1] * m[1][0],
                    cd[1][0] * m[0][1] + cd[1][1] * m[1][1],
                ],
            ],
            sip: None,
        }
    }
}

/// A plate solution as the cards a FITS header holds it in, which count
/// pixels from 1.
fn wcs_cards(wcs: &seiza::Wcs) -> Vec<WriteHeaderCard> {
    let number = |key: &str, value: f64| WriteHeaderCard::new(key, HeaderValue::Float(value));
    vec![
        WriteHeaderCard::new("CTYPE1", HeaderValue::String("RA---TAN".into())),
        WriteHeaderCard::new("CTYPE2", HeaderValue::String("DEC--TAN".into())),
        number("CRVAL1", wcs.crval.0),
        number("CRVAL2", wcs.crval.1),
        number("CRPIX1", wcs.crpix.0 + 1.0),
        number("CRPIX2", wcs.crpix.1 + 1.0),
        number("CD1_1", wcs.cd[0][0]),
        number("CD1_2", wcs.cd[0][1]),
        number("CD2_1", wcs.cd[1][0]),
        number("CD2_2", wcs.cd[1][1]),
    ]
}

/// A picture with a gradient, a reference of the same sky without it, and
/// the picture's folders as PSF Studio keeps them.
struct Scene {
    _folder: tempfile::TempDir,
    stack: PathBuf,
    sources: PathBuf,
    /// The picture's sky with no gradient: what a perfect correction
    /// leaves, up to its level.
    truth: Vec<f32>,
    picture: Vec<f32>,
    reference: LayerFile,
    /// The plate solution the step's settings keep with the reference,
    /// for a reference whose header has none.
    solution: Option<serde_json::Value>,
}

/// Builds a [`Scene`] whose reference lies over the picture as `overlay`
/// says, with its plate solution in its header when `solved`.
fn scene(overlay: &Overlay, solved: bool) -> Scene {
    let folder = tempfile::tempdir().unwrap();
    let (width, height) = PICTURE;
    let mut grain = noise(3);
    let truth: Vec<f32> = (0..width * height)
        .map(|at| (100.0 + shared_sky((at % width) as f64, (at / width) as f64, 1.8)) as f32)
        .collect();
    let picture: Vec<f32> = truth
        .iter()
        .enumerate()
        .map(|(at, sky)| {
            sky + picture_gradient((at % width) as f64, (at / width) as f64) as f32 + 3.0 * grain()
        })
        .collect();
    let stack = folder.path().join("M27_L.fits");
    write_stack(&stack, width, height, &picture, "L", &[]);

    // The reference: the same sky on another brightness scale and
    // pedestal, with softer stars, as a wider field shows it.
    let mut grain = noise(5);
    let reference: Vec<f32> = (0..REFERENCE.0 * REFERENCE.1)
        .map(|at| {
            let (x, y) = overlay.to_picture((at % REFERENCE.0) as f64, (at / REFERENCE.0) as f64);
            (0.02 + 0.0004 * shared_sky(x, y, 3.2)) as f32 + 0.0004 * grain()
        })
        .collect();
    let cards = if solved {
        wcs_cards(&overlay.wcs())
    } else {
        Vec::new()
    };
    let original = folder.path().join("wide field.fits");
    seiza_fits::write_f32_image(
        &original,
        REFERENCE.0,
        REFERENCE.1,
        seiza_fits::F32ImageData::Mono(&reference),
        &cards,
    )
    .unwrap();

    // The picture's folders: its sources, with the first stack's solve,
    // and its files, with the picture's copy of the reference.
    let sources = folder.path().join("M 27.sources");
    let listed = StackFile::new(StackColorRole::Luminance, &stack).unwrap();
    write_file_sources(&sources, std::slice::from_ref(&listed), PICTURE).unwrap();
    let first = FirstStack::read(&sources).unwrap();
    write_solve(
        &sources,
        &first.identity,
        &KeptSolve {
            wcs: WcsResponse::tan(&picture_wcs()),
            image_width: width as u32,
            image_height: height as u32,
            matched_stars: 60,
            rms_arcsec: 0.2,
            pixel_scale_arcsec_per_pixel: 1.0,
            of_stack: false,
            camera: None,
            capture_time: None,
        },
    )
    .unwrap();
    let file = LayerFile {
        name: "wide field.fits".into(),
        stamp: FileStamp::of(&original).unwrap(),
        follows: None,
        origin: None,
    };
    let files = crate::background_reference::files_folder(&sources);
    std::fs::create_dir_all(&files).unwrap();
    std::fs::copy(&original, files.join(file.stored_name())).unwrap();
    Scene {
        _folder: folder,
        stack,
        sources,
        truth,
        picture,
        reference: file,
        solution: None,
    }
}

/// Runs the Background extraction step of a new picture of `scene`'s
/// stack, with the multiscale method and, when `against` is set, the
/// scene's reference, and returns the stack corrected in full with what
/// the fit recorded.
fn extract(
    scene: &Scene,
    against: bool,
) -> anyhow::Result<(Vec<f32>, seiza_background::BackgroundFit)> {
    let roles = [StackColorRole::Luminance];
    let mut document = new_document("M 27", &roles)?;
    let step = background_step(&document);
    change_background(&mut document, |settings| {
        background_method::set_method(settings, Method::Multiscale);
        settings["strength"] = 1.0.into();
        if against {
            background_method::set_reference(
                settings,
                Some(&scene.reference),
                scene.solution.as_ref(),
            );
        }
    });
    let (mut steps, _) = linear_steps::<serde_json::Value>(&document, &roles, false)?;
    place_references(&mut steps, &scene.sources, &|_| {})?;
    let prepared = RegisteredChannels::prepare(
        &[(roles[0], scene.stack.as_path())],
        Some(&LinearProgram {
            tools: None::<&NoTools>,
            sources: [(roles[0], ("mono:test:0".to_string(), "r1".to_string()))].into(),
            steps,
            sums: Vec::new(),
            keep_empty_edges: Default::default(),
            short_exposures: Default::default(),
            progress: &|_, _, _| {},
            stopped: &|| false,
            masks: Default::default(),
            sky: None,
        }),
        None,
        &seiza_stacking::GpuOptions::cpu(),
    )?;
    let corrected = prepared
        .plane(&step_channel("luminance", step))
        .expect("the step's plane");
    Ok((corrected.data, prepared.backgrounds[0].1.clone()))
}

/// What a correction left of the gradient: the spread of the sky's level
/// in the corrected picture less the sky both images show.
fn left_over(scene: &Scene, corrected: &[f32]) -> f32 {
    let residual: Vec<f32> = corrected
        .iter()
        .zip(&scene.truth)
        .map(|(corrected, truth)| corrected - truth)
        .collect();
    sky_spread(&residual, PICTURE.0, PICTURE.1)
}

/// A reference image of the same sky, on another grid and brightness
/// scale, is placed on the picture by the two plate solutions, and the
/// multiscale model is fitted to what the picture has and the reference
/// has not: the gradient goes, and a nebula larger than the model's scale
/// stays, which the picture alone cannot tell from a gradient.
#[test]
fn a_reference_image_takes_out_the_gradient_and_keeps_a_large_object() {
    let overlay = Overlay {
        shift: (14.0, -9.0),
    };
    let scene = scene(&overlay, true);
    // The reference lands where the two plate solutions say: each star of
    // the picture is where the placed reference is brightest nearby.
    let placed =
        crate::background_reference::place(&scene.sources, &scene.reference, None).unwrap();
    assert_eq!(
        (placed.width, placed.height, placed.channels),
        (512, 384, 1)
    );
    assert!(placed.covered > 0.999, "{}", placed.covered);
    for (cx, cy, _) in stars().into_iter().take(12) {
        let (cx, cy) = (cx.round() as i64, cy.round() as i64);
        let (mut best, mut at) = (f32::MIN, (0, 0));
        for dy in -6..=6_i64 {
            for dx in -6..=6_i64 {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= 512 || y >= 384 {
                    continue;
                }
                let sample = placed.data[y as usize * 512 + x as usize];
                if sample > best {
                    (best, at) = (sample, (dx, dy));
                }
            }
        }
        assert!(at.0.abs() <= 1 && at.1.abs() <= 1, "a star is {at:?} off");
    }

    let before = left_over(&scene, &scene.picture);
    assert!(before > 25.0, "{before}");
    let (alone, _) = extract(&scene, false).unwrap();
    let (against, fit) = extract(&scene, true).unwrap();
    let (alone, against) = (left_over(&scene, &alone), left_over(&scene, &against));

    // Against the reference the gradient is gone to within a few ADU, and
    // the fit is better than the picture's own, which takes the nebula
    // for background.
    assert!(against < 4.0, "{against} of {before}");
    assert!(against < 0.5 * alone, "{against} against, {alone} alone");
    // The factor between the two brightness scales was found from the
    // structure they share: the picture's sky is 2500 times the
    // reference's.
    let factor = fit.diagnostics.reference_scale.as_deref().unwrap()[0];
    assert!((factor / 2500.0 - 1.0).abs() < 0.15, "{factor}");
    assert!(matches!(
        fit.model,
        seiza_background::FittedModel::Grid { .. }
    ));
}

/// Where the reference does not cover the picture, the fit is made from
/// the sky it does cover and carried over the rest.
#[test]
fn a_reference_that_covers_part_of_the_picture_is_used_where_it_is() {
    // Centred well to the right: the picture's left edge is outside it.
    let overlay = Overlay {
        shift: (330.0, 0.0),
    };
    let scene = scene(&overlay, true);
    let placed =
        crate::background_reference::place(&scene.sources, &scene.reference, None).unwrap();
    assert!(
        placed.covered > 0.5 && placed.covered < 0.95,
        "{}",
        placed.covered
    );
    assert!(placed.data[190 * 512 + 2].is_nan());
    assert!(placed.data[190 * 512 + 500].is_finite());
    let (corrected, _) = extract(&scene, true).unwrap();
    // Every pixel of the picture is corrected, covered or not.
    assert!(corrected.iter().all(|sample| sample.is_finite()));
    // The covered part is level.
    let residual: Vec<f32> = corrected
        .iter()
        .zip(&scene.truth)
        .map(|(corrected, truth)| corrected - truth)
        .collect();
    let right: Vec<f32> = [300, 380, 460]
        .into_iter()
        .flat_map(|x| [60, 180, 300].map(|y| patch_median(&residual, 512, x, y, 24)))
        .collect();
    let spread = right.iter().copied().fold(f32::MIN, f32::max)
        - right.iter().copied().fold(f32::MAX, f32::min);
    assert!(spread < 5.0, "{right:?}");
}

/// What stands in the way of a reference is said in words: a file with no
/// plate solution, a picture with no solve, a reference of other sky, and
/// a method that takes none.
#[test]
fn a_reference_that_cannot_be_placed_says_why() {
    let overlay = Overlay { shift: (0.0, 0.0) };
    // No solution in the header, and none kept with the file.
    let unsolved = scene(&overlay, false);
    let copy = crate::background_reference::files_folder(&unsolved.sources)
        .join(unsolved.reference.stored_name());
    assert_eq!(crate::background_reference::wcs_of(&copy, None), None);
    let why = crate::background_reference::place(&unsolved.sources, &unsolved.reference, None)
        .unwrap_err();
    assert!(why.contains("has no plate solution"), "{why}");
    let why = format!("{:#}", extract(&unsolved, true).unwrap_err());
    assert!(why.contains("wide field.fits"), "{why}");

    // The picture's own solve is missing.
    let scene = scene(&overlay, true);
    std::fs::remove_file(scene.sources.join(crate::calibration::SOLVE_FILE)).unwrap();
    let why =
        crate::background_reference::place(&scene.sources, &scene.reference, None).unwrap_err();
    assert!(why.contains("no plate solve of its first stack"), "{why}");

    // The picture's copy of the file is gone.
    let files = crate::background_reference::files_folder(&scene.sources);
    std::fs::remove_dir_all(&files).unwrap();
    let why =
        crate::background_reference::place(&scene.sources, &scene.reference, None).unwrap_err();
    assert!(why.contains("is not in"), "{why}");

    // Sky far from the picture's.
    let far = self::scene(
        &Overlay {
            shift: (5000.0, 0.0),
        },
        true,
    );
    let why = crate::background_reference::place(&far.sources, &far.reference, None).unwrap_err();
    assert!(why.contains("does not cover the picture"), "{why}");
}

/// A reference file whose header has no plate solution is placed by the
/// one the step's settings keep with it, which Studio makes from the
/// file's stars when the file is chosen.
#[test]
fn a_reference_with_no_solution_in_its_header_is_placed_by_the_one_kept_with_it() {
    let overlay = Overlay {
        shift: (14.0, -9.0),
    };
    let mut scene = scene(&overlay, false);
    assert!(extract(&scene, true).is_err());
    // What a plate solve of the file gives, as it is kept.
    let kept = serde_json::to_value(KeptSolve {
        wcs: WcsResponse::tan(&overlay.wcs()),
        image_width: REFERENCE.0 as u32,
        image_height: REFERENCE.1 as u32,
        matched_stars: 60,
        rms_arcsec: 0.3,
        pixel_scale_arcsec_per_pixel: 2.0,
        of_stack: false,
        camera: None,
        capture_time: None,
    })
    .unwrap();
    scene.solution = Some(kept.clone());
    let copy = crate::background_reference::files_folder(&scene.sources)
        .join(scene.reference.stored_name());
    assert_eq!(
        crate::background_reference::wcs_of(&copy, Some(&kept)),
        Some(overlay.wcs())
    );
    // The step's settings carry the solution into the preparation.
    let before = left_over(&scene, &scene.picture);
    let (against, fit) = extract(&scene, true).unwrap();
    let against = left_over(&scene, &against);
    assert!(against < 4.0, "{against} of {before}");
    assert!(fit.diagnostics.reference_scale.is_some());
}

/// A real run on stacks a person has, to compare the methods: set
/// `PSF_STUDIO_GRADIENT_STACKS` to a folder that holds `M27_R.fits`,
/// `M27_G.fits` and `M27_B.fits`, then run
/// `cargo test -p psf-studio-core --all-features --release gradient_methods_on_real_stacks -- --ignored --nocapture`.
///
/// It prints the spread of 64 sky patches of each stack
/// ([`outer_sky_spread`]) before correction and after each method.
/// GraXpert runs when it is installed
/// with a background model. The reference image is made here from the
/// stacks themselves: each with its multiscale background removed, binned
/// four by four, written as one color file with the plate solution of the
/// first stack, which is solved when Seiza's catalogs are installed and
/// invented otherwise. Such a reference tests that a file is read, placed
/// and fitted against; it says nothing of what a real wide field gives.
/// `PSF_STUDIO_GRADIENT_OUT` names a folder to keep the reference and the
/// corrected stacks in.
#[test]
#[ignore = "needs real stacks, and GraXpert for its method"]
fn gradient_methods_on_real_stacks() {
    let folder = PathBuf::from(
        std::env::var_os("PSF_STUDIO_GRADIENT_STACKS")
            .expect("set PSF_STUDIO_GRADIENT_STACKS to a folder of M27_R, G and B stacks"),
    );
    let keep = std::env::var_os("PSF_STUDIO_GRADIENT_OUT").map(PathBuf::from);
    let scratch = tempfile::tempdir().unwrap();
    let out = keep.as_deref().unwrap_or(scratch.path());
    std::fs::create_dir_all(out).unwrap();
    let roles = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ];
    let names = ["red", "green", "blue"];
    let files: Vec<PathBuf> = ["M27_R.fits", "M27_G.fits", "M27_B.fits"]
        .iter()
        .map(|name| folder.join(name))
        .collect();
    let stacks: Vec<StackFile> = roles
        .iter()
        .zip(&files)
        .map(|(role, file)| StackFile::new(*role, file).unwrap())
        .collect();
    let first = crate::image_io::open_linear_frame(&files[0]).unwrap().image;
    let (width, height) = (first.width, first.height);
    let sources = out.join("M 27.sources");
    write_file_sources(&sources, &stacks, (width, height)).unwrap();

    let host = LocalHost::new("psf-studio-core-test");
    let tools = HostTools {
        host: &host,
        cache: &sources,
        cancel: None,
    };
    let inputs: Vec<(StackColorRole, &Path)> = roles
        .iter()
        .copied()
        .zip(files.iter().map(PathBuf::as_path))
        .collect();
    // Each stack corrected in full by a document's Background extraction
    // step, on the picture's grid.
    let run = |label: &str, change: &dyn Fn(&mut serde_json::Value)| -> Option<Vec<Vec<f32>>> {
        let mut document = new_document("M 27", &roles).unwrap();
        let step = background_step(&document);
        change_background(&mut document, |settings| {
            settings["strength"] = 1.0.into();
            change(settings);
        });
        let (mut steps, _) = linear_steps::<ProcessingStep>(&document, &roles, true).unwrap();
        // The background extraction alone.
        steps.retain(|step| matches!(step, LinearStep::Background { .. }));
        if let Err(why) = place_references(&mut steps, &sources, &|line| println!("{line}")) {
            println!("{label}: not run ({why:#})");
            return None;
        }
        let started = std::time::Instant::now();
        let prepared = RegisteredChannels::prepare(
            &inputs,
            Some(&LinearProgram {
                tools: Some(&tools),
                sources: roles
                    .iter()
                    .zip(&stacks)
                    .map(|(role, stack)| (*role, (stack.stack().source, stack.stack().revision)))
                    .collect(),
                steps,
                sums: Vec::new(),
                keep_empty_edges: Default::default(),
                short_exposures: Default::default(),
                progress: &|_, _, _| {},
                stopped: &|| false,
                masks: Default::default(),
                sky: None,
            }),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        );
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(why) => {
                println!("{label}: not run ({why:#})");
                return None;
            }
        };
        let planes: Vec<Vec<f32>> = names
            .iter()
            .map(|name| prepared.plane(&step_channel(name, step)).unwrap().data)
            .collect();
        println!(
            "{label}: R {:.2}  G {:.2}  B {:.2} ADU  ({:.1} s)",
            outer_sky_spread(&planes[0], width, height),
            outer_sky_spread(&planes[1], width, height),
            outer_sky_spread(&planes[2], width, height),
            started.elapsed().as_secs_f64()
        );
        for (fit_role, fit) in &prepared.backgrounds {
            if let Some(scales) = &fit.diagnostics.reference_scale {
                println!(
                    "  {fit_role:?}: reference at {:.4} of its brightness",
                    scales[0]
                );
            }
        }
        if keep.is_some() {
            for (name, plane) in names.iter().zip(&planes) {
                let file = out.join(format!("{}-{name}.fits", label.replace(' ', "-")));
                seiza_fits::write_f32_image(
                    &file,
                    width,
                    height,
                    seiza_fits::F32ImageData::Mono(plane),
                    &[],
                )
                .unwrap();
            }
        }
        Some(planes)
    };

    // Before: the stacks registered, with no step.
    let before = RegisteredChannels::prepare(
        &inputs,
        None::<&LinearProgram<'_, NoTools>>,
        None,
        &seiza_stacking::GpuOptions::cpu(),
    )
    .unwrap();
    println!(
        "before: R {:.2}  G {:.2}  B {:.2} ADU",
        outer_sky_spread(&before.plane("red").unwrap().data, width, height),
        outer_sky_spread(&before.plane("green").unwrap().data, width, height),
        outer_sky_spread(&before.plane("blue").unwrap().data, width, height),
    );
    run("surface", &|settings| {
        background_method::set_method(settings, Method::Surface)
    });
    let multiscale = run("multiscale", &|settings| {
        background_method::set_method(settings, Method::Multiscale)
    })
    .expect("the multiscale method runs");
    match crate::tools::host::ToolHost::schema(&host, graxpert::KEY) {
        Ok(schema) => {
            println!("GraXpert {}", schema.cli_version);
            for smoothing in [0.0, 0.5] {
                run(&format!("graxpert smoothing {smoothing}"), &|settings| {
                    background_method::set_method(settings, Method::GraXpert);
                    background_method::set_smoothing(settings, smoothing);
                });
            }
        }
        Err(why) => println!("graxpert: not run ({why})"),
    }

    // The first stack's plate solution: Seiza's solve of its pixels, or
    // one invented so the reference can still be placed.
    let first_stack = FirstStack::read(&sources).unwrap();
    let solve = match crate::calibration::solve_stack_file(
        &files[0],
        crate::calibration::PointingHint::default(),
        None,
    ) {
        Ok(solve) => {
            println!(
                "first stack plate solved: {} stars, {:.2} arcsec RMS, {:.3} arcsec per pixel",
                solve.matched_stars, solve.rms_arcsec, solve.pixel_scale_arcsec_per_pixel
            );
            solve
        }
        Err(why) => {
            println!("first stack not plate solved ({why}): its solution is invented");
            let scale = 1.0 / 3600.0;
            let wcs = seiza::Wcs {
                crval: (299.9, 22.72),
                crpix: ((width - 1) as f64 / 2.0, (height - 1) as f64 / 2.0),
                cd: [[-scale, 0.0], [0.0, scale]],
                sip: None,
            };
            KeptSolve {
                wcs: WcsResponse::tan(&wcs),
                image_width: width as u32,
                image_height: height as u32,
                matched_stars: 0,
                rms_arcsec: 0.0,
                pixel_scale_arcsec_per_pixel: 1.0,
                of_stack: false,
                camera: None,
                capture_time: None,
            }
        }
    };
    write_solve(&sources, &first_stack.identity, &solve).unwrap();
    let picture = crate::calibration::wcs_from_response(&solve.wcs);

    // The reference: the stacks without their multiscale background,
    // binned four by four, as one color file with its plate solution.
    const BIN: usize = 4;
    let (small_width, small_height) = (width / BIN, height / BIN);
    let mut interleaved = vec![0.0_f32; small_width * small_height * 3];
    for (channel, plane) in multiscale.iter().enumerate() {
        for y in 0..small_height {
            for x in 0..small_width {
                let mut sum = 0.0_f64;
                let mut count = 0_u32;
                for dy in 0..BIN {
                    let row = (y * BIN + dy) * width + x * BIN;
                    for sample in &plane[row..row + BIN] {
                        if sample.is_finite() {
                            sum += f64::from(*sample);
                            count += 1;
                        }
                    }
                }
                interleaved[(y * small_width + x) * 3 + channel] = if count > 0 {
                    (sum / f64::from(count)) as f32
                } else {
                    f32::NAN
                };
            }
        }
    }
    // Pixel p of the reference is centred on pixel 4 p + 1.5 of the stack.
    let bin = BIN as f64;
    let reference_wcs = seiza::Wcs {
        crval: picture.crval,
        crpix: (
            (picture.crpix.0 - (bin - 1.0) / 2.0) / bin,
            (picture.crpix.1 - (bin - 1.0) / 2.0) / bin,
        ),
        cd: picture.cd.map(|row| row.map(|term| term * bin)),
        sip: None,
    };
    let reference_path = out.join("m27-reference-binned.fits");
    seiza_fits::write_f32_image(
        &reference_path,
        small_width,
        small_height,
        seiza_fits::F32ImageData::RgbInterleaved(&interleaved),
        &wcs_cards(&reference_wcs),
    )
    .unwrap();
    let file = LayerFile {
        name: "m27-reference-binned.fits".into(),
        stamp: FileStamp::of(&reference_path).unwrap(),
        follows: None,
        origin: None,
    };
    let files_folder = crate::background_reference::files_folder(&sources);
    std::fs::create_dir_all(&files_folder).unwrap();
    std::fs::copy(&reference_path, files_folder.join(file.stored_name())).unwrap();
    for scale in [0.125, 1.0 / 32.0] {
        run(&format!("reference scale {scale}"), &|settings| {
            background_method::set_method(settings, Method::Multiscale);
            background_method::set_value(settings, &background_method::SETTINGS[0], scale);
            background_method::set_reference(settings, Some(&file), None);
        });
    }

    // The same reference with no plate solution in its header: plate
    // solved from its stars, as Studio does when a person chooses such a
    // file, and fitted against with the solution kept beside it.
    let bare_path = out.join("m27-reference-no-solution.fits");
    seiza_fits::write_f32_image(
        &bare_path,
        small_width,
        small_height,
        seiza_fits::F32ImageData::RgbInterleaved(&interleaved),
        &[],
    )
    .unwrap();
    match crate::background_reference::solve(&bare_path, None) {
        Ok(Some(solution)) => {
            println!(
                "reference plate solved from its stars: {} stars, {:.2} arcsec RMS, {:.3} arcsec \
                 per pixel",
                solution["matched_stars"],
                solution["rms_arcsec"].as_f64().unwrap_or(0.0),
                solution["pixel_scale_arcsec_per_pixel"]
                    .as_f64()
                    .unwrap_or(0.0)
            );
            let bare = LayerFile {
                name: "m27-reference-no-solution.fits".into(),
                stamp: FileStamp::of(&bare_path).unwrap(),
                follows: None,
                origin: None,
            };
            std::fs::copy(&bare_path, files_folder.join(bare.stored_name())).unwrap();
            run("reference solved from its stars", &|settings| {
                background_method::set_method(settings, Method::Multiscale);
                background_method::set_value(settings, &background_method::SETTINGS[0], 1.0 / 32.0);
                background_method::set_reference(settings, Some(&bare), Some(&solution));
            });
        }
        Ok(None) => println!("the reference written with no plate solution has one"),
        Err(why) => println!("reference not plate solved from its stars: {why}"),
    }
}
