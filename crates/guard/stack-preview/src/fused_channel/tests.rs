use super::*;
use crate::mono_build::{fuse_telescopes, run_group, stack_telescopes, GroupJob, GroupOutcome};
use crate::test_host::{TestCatalog, TestHost};
use psf_guard_quality::astrometry::AstrometryConfig;
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::{ProjectId, TargetId};

const SIZE: (usize, usize) = (600, 440);
/// How far the second telescope's frames show the field from where the
/// first's do, in pixels.
const APART: (f64, f64) = (24.0, -14.0);

/// A light of one field of stars, `shift` pixels from where the first
/// telescope's reference has it.
fn write_light(path: &FsPath, focal_length: u32, shift: (f64, f64), seed: u64) {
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
        &format!("2026-01-01T00:{:02}:00", seed % 60),
        &[&format!("FOCALLEN= {focal_length:20}")],
        |x, y| {
            1_000.0 + image[y * SIZE.0 + x] + 12.0 * psf_stacking::test_support::noise(x, y, seed)
        },
    );
}

/// A server whose catalog has one target, with three lights from one
/// telescope, two from another, and `more` with their focal lengths. Its
/// astrometry folder is empty, so nothing can be plate solved.
fn server(directory: &FsPath, more: &[u32]) -> (Arc<TestHost>, Arc<TestCatalog>, Vec<i32>) {
    let images = directory.join("images");
    std::fs::create_dir_all(&images).unwrap();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO project(Id,name,profileId,guid) VALUES(1,'Project','profile','project-one');
        INSERT INTO target(Id,name,projectId,active,ra,dec,epochcode,rotation,roi,guid)
            VALUES(1,'Target',1,1,10,20,0,0,100,'target-one');",
    )
    .unwrap();
    let lights: Vec<u32> = [530, 530, 530, 2000, 2000]
        .into_iter()
        .chain(more.iter().copied())
        .collect();
    for (at, focal_length) in lights.iter().enumerate() {
        let id = at as i32 + 1;
        let name = format!("light-{id}.fits");
        let dither = (f64::from(id % 3) * 1.5, f64::from(id % 2));
        let shift = if *focal_length == 2000 {
            (dither.0 + APART.0, dither.1 + APART.1)
        } else {
            dither
        };
        write_light(&images.join(&name), *focal_length, shift, id as u64);
        conn.execute(
            "INSERT INTO acquiredimage(Id,projectId,targetId,gradingStatus,metadata,acquireddate,filtername)
             VALUES(?1,1,1,1,?2,?1,'Ha')",
            rusqlite::params![
                id,
                serde_json::json!({"FileName": name, "ExposureDuration": 300.0}).to_string()
            ],
        )
        .unwrap();
    }
    let mut ctx = TestCatalog::new_for_test(conn);
    ctx.use_storage_for_test(&directory.join("cache"));
    ctx.image_dir_paths = vec![images];
    let ctx = Arc::new(ctx);
    let mut state = TestHost::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    let empty = directory.join("astrometry");
    std::fs::create_dir_all(&empty).unwrap();
    state.astrometry = Arc::new(AstrometryContext::new(AstrometryConfig {
        data_dir: Some(empty.display().to_string()),
        ..AstrometryConfig::default()
    }));
    let state = Arc::new(state);
    state
        .databases
        .write()
        .unwrap()
        .insert(ctx.id.clone(), Arc::clone(&ctx));
    (state, ctx, (1..=lights.len() as i32).collect())
}

fn prepare(ctx: &Arc<TestCatalog>, image_ids: &[i32], stars: bool) -> PreparedJob {
    let request = serde_json::from_value(
        serde_json::json!({"image_ids": image_ids, "calibration": "off", "method": null}),
    )
    .unwrap();
    let catalogs = Catalogs {
        comets: None,
        stars,
    };
    prepare_job(&ctx.stack_catalog(), ProjectId(1), &request, catalogs).unwrap()
}

/// The job a group is built in, as `execute_build` makes it.
fn group_job<'a>(
    job: &'a PreparedJob,
    policy: &'a psf_stacking::concurrency::WorkerPolicy,
    stop: &'a Stop,
) -> GroupJob<'a> {
    GroupJob {
        database_id: &job.public.database_id,
        job_id: &job.public.job_id,
        stack_root: &job.stack_root,
        calibration_root: &job.calibration_root,
        north_up: job.north_up,
        accepted_only: false,
        scoring: job.public.scoring,
        method: StackMethod::default(),
        gpu: StackGpu {
            enabled: false,
            ..StackGpu::default()
        },
        order: job.order,
        worker_policy: policy,
        cancel: stop,
    }
}

#[test]
fn a_channel_s_lights_are_split_by_telescope_when_they_can_be_fused() {
    let directory = tempfile::tempdir().unwrap();
    let (_state, ctx, ids) = server(directory.path(), &[]);
    let fused = prepare(&ctx, &ids, true);
    let group = &fused.public.groups[0];
    assert_eq!(group.eligible_frames, 5);
    let telescopes: Vec<_> = group
        .fusion
        .as_ref()
        .expect("the lights are two telescopes'")
        .telescopes
        .iter()
        .map(|telescope| {
            let mut ids: Vec<i32> = telescope.image_ids.iter().map(|id| id.0).collect();
            ids.sort_unstable();
            (telescope.label.as_str(), ids)
        })
        .collect();
    assert_eq!(
        telescopes,
        [
            ("Scope with Camera, 530 mm, 600 × 440 pixels", vec![1, 2, 3]),
            ("Scope with Camera, 2000 mm, 600 × 440 pixels", vec![4, 5]),
        ]
    );

    // Without the star catalog the lights make one stack, and the card
    // explains why.
    let together = prepare(&ctx, &ids, false);
    let group = &together.public.groups[0];
    assert!(group.fusion.is_none() && together.groups[0].fusion.is_none());
    let note = group.resume_note.as_deref().unwrap();
    assert!(
        note.contains("star catalog, which is not installed"),
        "{note}"
    );
    assert_ne!(together.public.job_id, fused.public.job_id);

    // One telescope's lights are the same stack whatever is installed.
    let one = prepare(&ctx, &ids[..3], true);
    assert!(one.public.groups[0].fusion.is_none());
    assert_eq!(
        one.public.job_id,
        prepare(&ctx, &ids[..3], false).public.job_id
    );
}

#[test]
fn a_telescope_s_only_light_joins_the_telescope_with_the_most() {
    let directory = tempfile::tempdir().unwrap();
    let (_state, ctx, ids) = server(directory.path(), &[1000]);
    let job = prepare(&ctx, &ids, true);
    let telescopes = &job.public.groups[0].fusion.as_ref().unwrap().telescopes;
    assert_eq!(telescopes.len(), 2);
    assert!(telescopes[0].image_ids.contains(&ImageId(6)));
    // Two telescopes with a light more than one stack's are not split.
    let job = prepare(&ctx, &[1, 2, 6], true);
    assert!(job.public.groups[0].fusion.is_none());
}

#[test]
fn a_telescope_s_reference_is_its_best_graded_frame() {
    let frame = |image_id, quality_score| PreparedFrame {
        image_id,
        target_id: 1,
        acquired_date: Some(i64::from(image_id)),
        quality_score,
        source_fingerprint: String::new(),
        path: format!("{image_id}.fits").into(),
        expected_target: None,
        exposure_seconds: 300.0,
        read_fingerprint: None,
    };
    // The channel's best frame is another telescope's, so these are in
    // capture order.
    let frames = [
        frame(4, Some(0.5)),
        frame(5, Some(0.9)),
        frame(6, Some(0.9)),
        frame(7, None),
    ];
    assert_eq!(best_graded(&frames), Some(1));
    assert_eq!(best_graded(&[]), None);
}

#[test]
fn stacks_that_cannot_be_plate_solved_are_made_again_as_one() {
    let directory = tempfile::tempdir().unwrap();
    let (state, ctx, ids) = server(directory.path(), &[]);
    let job = prepare(&ctx, &ids, true);
    assert!(state.jobs.stack_previews.insert(job.public.clone()));
    let (policy, stop) = (Default::default(), Stop::new());
    let group_job = group_job(&job, &policy, &stop);
    let built = run_group(&state, &group_job, job.groups[0].clone(), None, &[]).unwrap();
    assert_eq!(built, GroupOutcome::Built);

    let status = state
        .jobs
        .stack_previews
        .get(&job.public.job_id)
        .unwrap()
        .groups[0]
        .clone();
    assert!(status.fusion.is_none());
    assert_eq!((status.accepted_frames, status.processed_frames), (5, 5));
    assert_eq!(status.frames.len(), 5);
    let note = status.resume_note.unwrap();
    assert!(
        note.contains("were stacked together") && note.contains("could not be plate solved"),
        "{note}"
    );
    assert!(fits_path(&job.stack_root, &job.public.job_id, 0).is_file());
    for telescope in 0..2 {
        let own = telescope_fits_path(&job.stack_root, &job.public.job_id, 0, telescope);
        assert!(!own.exists(), "{}", own.display());
    }
}

#[test]
fn a_fused_channel_records_each_telescope_and_where_its_frames_are() {
    let directory = tempfile::tempdir().unwrap();
    let (state, ctx, ids) = server(directory.path(), &[]);
    let job = prepare(&ctx, &ids, true);
    assert!(state.jobs.stack_previews.insert(job.public.clone()));
    let (policy, stop) = (Default::default(), Stop::new());
    let group_job = group_job(&job, &policy, &stop);
    let group = &job.groups[0];
    let fusion = group.fusion.as_ref().unwrap();
    let catalog = ctx.stack_catalog();
    let mut parts = stack_telescopes(&state, &group_job, &catalog, group, fusion, &[])
        .unwrap()
        .unwrap();

    let status = || {
        state
            .jobs
            .stack_previews
            .get(&job.public.job_id)
            .unwrap()
            .groups[0]
            .clone()
    };
    // The second telescope's frames are added to the first's.
    let stacked = status();
    assert_eq!((stacked.processed_frames, stacked.accepted_frames), (5, 5));
    assert_eq!(stacked.total_exposure_seconds, 1500.0);
    let telescopes = &stacked.fusion.as_ref().unwrap().telescopes;
    assert_eq!(
        telescopes
            .iter()
            .map(|telescope| (telescope.accepted_frames, telescope.total_exposure_seconds))
            .collect::<Vec<_>>(),
        [(3, 900.0), (2, 600.0)]
    );

    // The stacks are placed as plate solving would: by where each one's
    // reference frame shows the field.
    let field =
        seiza::Wcs::from_center_scale_rotation((83.0, 22.0), (300.0, 220.0), 1.0, 0.0, false);
    for (part, telescope) in parts.iter_mut().zip(telescopes) {
        let id = telescope.reference_image_id.unwrap().0;
        let apart = if id > 3 { APART } else { (0.0, 0.0) };
        let mut wcs = field.clone();
        wcs.crpix.0 += f64::from(id % 3) * 1.5 + apart.0;
        wcs.crpix.1 += f64::from(id % 2) + apart.1;
        part.solution = Some(StackSolution {
            wcs,
            width: SIZE.0 as u32,
            height: SIZE.1 as u32,
        });
    }
    let built = fuse_telescopes(&state, &group_job, &catalog, group, fusion, parts).unwrap();
    assert_eq!(built, GroupOutcome::Built);

    let status = status();
    assert!(status.snr.is_none());
    let fused = status.fusion.as_ref().unwrap();
    let share: f64 = fused.telescopes.iter().filter_map(|of| of.share).sum();
    assert!((share - 1.0).abs() < 1e-6, "{fused:#?}");
    assert!(fused.telescopes.iter().all(|of| of.fits_url.is_some()));
    assert!(fits_path(&job.stack_root, &job.public.job_id, 0).is_file());
    assert!(preview_path(&job.stack_root, &job.public.job_id, 0).is_file());
    assert_eq!(status.calibration.mode, group.calibration);

    // A star is at one place on the fused stack whichever telescope's
    // reference frame it is looked up on.
    let on_the_stack = |telescope: &FusedTelescope| {
        let id = telescope.reference_image_id.unwrap().0;
        let apart = if id > 3 { APART } else { (0.0, 0.0) };
        let orientation = telescope.sky_orientation.as_ref().unwrap();
        let image_id = telescope.reference_image_id.unwrap();
        assert_eq!(
            status.orientation_for(image_id).unwrap().source_to_output,
            orientation.source_to_output
        );
        orientation.source_to_output.apply(
            200.0 + f64::from(id % 3) * 1.5 + apart.0,
            150.0 + f64::from(id % 2) + apart.1,
        )
    };
    let (left, right) = (
        on_the_stack(&fused.telescopes[0]),
        on_the_stack(&fused.telescopes[1]),
    );
    assert!(
        (left.0 - right.0).abs() < 0.01 && (left.1 - right.1).abs() < 0.01,
        "{left:?} {right:?}"
    );

    // Each telescope's stack is searched and listed with its own frames.
    let stacks = status.integrated_stacks();
    assert_eq!(
        stacks
            .iter()
            .map(|(label, stack)| (label.is_some(), stack.frames.len()))
            .collect::<Vec<_>>(),
        [(true, 3), (true, 2)]
    );

    // The target keeps its canvas, so another filter lands on it.
    let kept = TargetCanvas::of(
        &job.stack_root,
        StackTarget::from(TargetId(1)),
        Cover::OneFrame,
        job.north_up,
    );
    let canvas: SharedCanvas = serde_json::from_slice(&std::fs::read(&kept.path).unwrap()).unwrap();
    let output = status.sky_orientation.unwrap();
    assert_eq!(
        (output.output_width, output.output_height),
        (canvas.canvas.width as usize, canvas.canvas.height as usize)
    );
}

#[test]
fn a_card_s_notes_read_as_sentences_and_none_repeats() {
    let mut note = None;
    for sentence in ["Long: Check the overlaps.", "Full restack", "Full restack"] {
        crate::mono_build::add_note(&mut note, sentence);
    }
    assert_eq!(
        note.as_deref(),
        Some("Long: Check the overlaps. Full restack")
    );
}
