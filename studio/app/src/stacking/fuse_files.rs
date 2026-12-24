//! Fusing a channel's stack files into one stack, on the picture's canvas.
//!
//! A person may have two or more stacks of one channel, such as an H-alpha
//! stack from each of two telescopes. A picture has one stack per channel,
//! so Studio fuses them before it prepares the picture: each stack is plate
//! solved, and the fused stack is their mean with each stack weighted by how
//! sharp and how clean it is ([`psf_stacking::fuse`]).
//!
//! Every channel of such a picture is placed on one canvas, also a channel
//! with one stack, so channels from telescopes with different pixel scales
//! line up. The fused and placed stacks are files in the picture's sources
//! folder, beside the canvas, and the picture's list of sources keeps the
//! files they were made from.

use psf_stacking::concurrency::Stop;
use psf_stacking::fuse::{
    fuse_stacks, largest_canvas, made_with, solve_part, Cover, FuseOptions, Fused, SharedCanvas,
    StackPart,
};
use psf_studio_core::calibration::PointingHint;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::prepare::{fused_stack_file, stack_maps_path_beside, FusedPart, StackFile};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The canvas in a picture's sources folder, for a picture that has one.
const CANVAS_FILE: &str = "canvas.json";

/// The canvas of the picture whose sources are in `folder`. It is kept when
/// the picture is prepared again, so its crop and masks stay in place.
fn picture_canvas(folder: &Path) -> Option<SharedCanvas> {
    serde_json::from_str(&std::fs::read_to_string(folder.join(CANVAS_FILE)).ok()?).ok()
}

/// The part of the sky a person chose for the picture whose sources are in
/// `folder`. `None` for a picture whose stacks were not placed on a canvas.
pub(super) fn picture_cover(folder: &Path) -> Option<Cover> {
    picture_canvas(folder).map(|canvas| canvas.cover)
}

/// What a stack's header tells about the telescope and camera it is from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Optics {
    /// The pixel scale, in arcseconds: from the header's plate solution, or
    /// its focal length and pixel size.
    pub scale: Option<f64>,
    pub camera: Option<String>,
    /// The frame's width and height.
    pub size: Option<(u32, u32)>,
}

impl Optics {
    pub(super) fn of(path: &Path) -> Self {
        let Ok(header) = seiza_image_io::read_header(path) else {
            return Self::default();
        };
        let read =
            psf_stacking::astrometry_headers::FitsAstrometryHeaders::from_headers(&header.cards);
        Self {
            scale: read.pixel_scale_arcsec_per_pixel.map(|scale| scale.value),
            camera: psf_studio_core::image_io::camera_of(path),
            size: read
                .width
                .zip(read.height)
                .map(|(width, height)| (width.value, height.value)),
        }
    }

    /// Whether two stacks may be from telescopes whose pixel scales differ:
    /// their scales do, or when a header gives none, their cameras, or their
    /// sizes. Registration on stars alone lines up stacks whose scales differ
    /// by at most 8%.
    fn differs_from(&self, other: &Self) -> bool {
        const ONE_TELESCOPE: f64 = 1.05;
        match (self.scale.zip(other.scale), &self.camera, &other.camera) {
            (Some((one, two)), _, _) => one.max(two) > ONE_TELESCOPE * one.min(two),
            (None, Some(one), Some(two)) => one != two,
            _ => self
                .size
                .zip(other.size)
                .is_some_and(|(one, two)| one != two),
        }
    }
}

/// Whether the stacks with `optics` may be from several telescopes.
pub(super) fn several_telescopes(optics: &[Optics]) -> bool {
    optics
        .iter()
        .enumerate()
        .any(|(at, one)| optics[at + 1..].iter().any(|other| one.differs_from(other)))
}

/// Where the summary of a fused stack is kept: a file beside the stack.
pub(super) fn summary_path(stack: &Path) -> PathBuf {
    stack.with_extension("fused.json")
}

/// How the fused stack at `stack` was made, when Studio fused it.
pub(super) fn summary_of(stack: &Path) -> Option<Fused> {
    serde_json::from_str(&std::fs::read_to_string(summary_path(stack)).ok()?).ok()
}

/// What a person calls each of `parts`: the name of the file they have,
/// with its folder when two files have the same name.
fn labels(parts: &[FusedPart]) -> Vec<String> {
    let name = |file: &Path| {
        file.file_name().map_or_else(
            || file.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    };
    let names: Vec<String> = parts.iter().map(|part| name(&part.file)).collect();
    parts
        .iter()
        .zip(&names)
        .map(|(part, own)| {
            let shared = names.iter().filter(|other| *other == own).count() > 1;
            match part.file.parent().filter(|_| shared) {
                Some(folder) => format!("{} in {}", own, name(folder)),
                None => own.clone(),
            }
        })
        .collect()
}

/// A channel's stacks on a picture's list, without its stars and without a
/// stack made on a comet.
struct Channel {
    role: StackColorRole,
    stacks: Vec<StackFile>,
    parts: Vec<StackPart>,
    /// Whether the list also has the channel's stars or its comet stack.
    /// Those have the pixels of the channel's stack.
    paired: bool,
}

/// The channels of `stacks`, in the order of the list.
fn channels_of(stacks: &[StackFile]) -> Vec<Channel> {
    let plain: Vec<&StackFile> = stacks
        .iter()
        .filter(|stack| !stack.stars && !stack.comet)
        .collect();
    let files: Vec<FusedPart> = plain.iter().map(|stack| FusedPart::of(stack)).collect();
    let mut channels: Vec<Channel> = Vec::new();
    for (stack, label) in plain.iter().zip(labels(&files)) {
        let part = StackPart {
            lights: Default::default(),
            path: stack.path.clone(),
            label,
            hint: PointingHint::default(),
            solution: None,
        };
        match channels
            .iter_mut()
            .find(|channel| channel.role == stack.role)
        {
            Some(channel) => {
                channel.stacks.push((*stack).clone());
                channel.parts.push(part);
            }
            None => channels.push(Channel {
                role: stack.role,
                stacks: vec![(*stack).clone()],
                parts: vec![part],
                paired: stacks
                    .iter()
                    .any(|other| (other.stars || other.comet) && other.role == stack.role),
            }),
        }
    }
    channels
}

/// Lays out the canvas for `channels` and keeps it in `folder`. `None` when
/// no stack could be plate solved.
///
/// `earlier` gives, for a picture prepared before it had a canvas, the file
/// whose pixels each channel's stack was on: one telescope's frame is then
/// that of the first channel, which is the frame the picture has.
fn lay_out(
    channels: &mut [Channel],
    earlier: &BTreeMap<StackColorRole, PathBuf>,
    cover: Cover,
    folder: &Path,
    catalogs: Option<&Path>,
    stop: &Stop,
    progress: &mut (dyn FnMut(String) + Send),
) -> anyhow::Result<Option<SharedCanvas>> {
    for part in channels.iter_mut().flat_map(|channel| &mut channel.parts) {
        if stop.requested() {
            anyhow::bail!("Stopped");
        }
        // A stack that cannot be solved is reported when it is placed.
        let options = FuseOptions {
            catalogs,
            ..FuseOptions::default()
        };
        let _ = solve_part(part, &options, progress);
    }
    let mut solved: Vec<&StackPart> = Vec::new();
    let mut on = None;
    for channel in channels.iter() {
        let before = earlier.get(&channel.role);
        for (stack, part) in channel.stacks.iter().zip(&channel.parts) {
            if part.solution.is_none() {
                continue;
            }
            if on.is_none() && before == Some(&FusedPart::of(stack).file) {
                on = Some(solved.len());
            }
            solved.push(part);
        }
    }
    if solved.is_empty() {
        return Ok(None);
    }
    let several = channels
        .iter()
        .map(|channel| channel.parts.len())
        .max()
        .unwrap_or(1);
    let canvas = SharedCanvas::lay_out(&solved, cover, on, largest_canvas(several, 1))
        .map_err(|why| anyhow::anyhow!(why))?;
    std::fs::create_dir_all(folder)?;
    psf_studio_core::tools::write_json_atomic(&folder.join(CANVAS_FILE), &canvas)
        .map_err(|why| anyhow::anyhow!(why))?;
    Ok(Some(canvas))
}

/// Replaces the stacks of each channel that has more than one in `stacks`
/// with the channel's fused stack, at the place of the first, and places
/// the other channels' stacks on the same canvas. Stars and stacks made on a
/// comet are left as they are, and so is the one stack of a channel that has
/// either, whose pixels they share. A list with one stack for each channel is
/// left as it is, unless the picture has a canvas or the stacks may be
/// from several telescopes and `cover` is given.
///
/// `cover` is the part of the sky the picture covers. `None` keeps the
/// picture's own, and is for a picture stacked from light frames, whose
/// stacks were placed when they were built. The canvas is laid out once: a
/// picture that is prepared again keeps it, unless `cover` differs from it.
/// `earlier` is for a picture prepared before it had one
/// ([`picture_grid_files`]).
///
/// [`picture_grid_files`]: psf_studio_core::prepare::picture_grid_files
pub(super) fn fuse_channels(
    stacks: &mut Vec<StackFile>,
    earlier: &BTreeMap<StackColorRole, PathBuf>,
    cover: Option<Cover>,
    folder: &Path,
    catalogs: Option<&Path>,
    run: &Arc<Mutex<super::tools::Run>>,
) -> anyhow::Result<()> {
    let mut channels = channels_of(stacks);
    let kept = picture_canvas(folder);
    if kept.is_none()
        && channels.iter().all(|channel| channel.stacks.len() < 2)
        && (cover.is_none()
            || !several_telescopes(
                &channels
                    .iter()
                    .flat_map(|channel| &channel.stacks)
                    .map(|stack| Optics::of(&stack.path))
                    .collect::<Vec<_>>(),
            ))
    {
        return Ok(());
    }
    let stop = Stop::new();
    let mut progress = |doing: String| {
        if super::tools::is_stopped(run) {
            stop.request();
        }
        super::tools::set_line(run, &format!("Placing the stacks on one canvas: {doing}"));
    };
    let canvas = match kept.filter(|kept| cover.is_none_or(|cover| cover == kept.cover)) {
        Some(kept) => Some(kept),
        None => lay_out(
            &mut channels,
            earlier,
            cover.unwrap_or_default(),
            folder,
            catalogs,
            &stop,
            &mut progress,
        )?,
    };
    for mut channel in channels {
        let single = channel.stacks.len() == 1;
        if single && channel.paired {
            continue;
        }
        let Some(stack) = place(
            &mut channel,
            canvas.as_ref(),
            folder,
            catalogs,
            &stop,
            &mut progress,
        )?
        else {
            continue;
        };
        let of_channel =
            |stack: &StackFile| !stack.stars && !stack.comet && stack.role == channel.role;
        let at = stacks
            .iter()
            .position(of_channel)
            .expect("the channel has stacks");
        stacks.retain(|stack| !of_channel(stack));
        stacks.insert(at.min(stacks.len()), stack);
    }
    Ok(())
}

/// The channel's one stack on `canvas`: its stacks fused, or its one stack
/// placed there. What was made from the same files before is kept. `None`
/// when the channel's one stack stays as it is, because it has the canvas's
/// pixel scale or cannot be placed; it is registered on stars then.
fn place(
    channel: &mut Channel,
    canvas: Option<&SharedCanvas>,
    folder: &Path,
    catalogs: Option<&Path>,
    stop: &Stop,
    progress: &mut (dyn FnMut(String) + Send),
) -> anyhow::Result<Option<StackFile>> {
    let single = channel.stacks.len() == 1;
    let made = match canvas {
        Some(canvas) => format!("{}|{}", made_with(), canvas.id()),
        None => made_with(),
    };
    let before = fused_stack_file(&channel.stacks, 0, &made, folder)?;
    if before.path.is_file()
        && let Some(fused) = summary_of(&before.path)
    {
        return Ok(Some(fused_stack_file(
            &channel.stacks,
            fused.grid,
            &made,
            folder,
        )?));
    }
    if single {
        let part = &mut channel.parts[0];
        let options = FuseOptions {
            catalogs,
            ..FuseOptions::default()
        };
        let solved = solve_part(part, &options, progress);
        if stop.requested() {
            anyhow::bail!("Stopped");
        }
        let stays = match (&part.solution, canvas) {
            (Some(solved), Some(canvas)) => canvas.leaves(solved.wcs.scale_arcsec_per_px()),
            _ => true,
        };
        if stays {
            if let Err(why) = solved {
                progress(format!("{why}. It stays on its own pixels"));
            }
            return Ok(None);
        }
    }
    std::fs::create_dir_all(folder)?;
    let options = FuseOptions {
        catalogs,
        canvas,
        ..FuseOptions::default()
    };
    let written = folder.join(format!("fusing-{}.fits", channel.role.input_name()));
    let fused = match fuse_stacks(&channel.parts, &written, &options, stop, progress) {
        Ok(fused) => fused.ok_or_else(|| anyhow::anyhow!("Stopped"))?,
        Err(why) if single => {
            progress(format!("{why}. It stays on its own pixels"));
            return Ok(None);
        }
        Err(why) => {
            let channel = channel.role.label();
            anyhow::bail!(
                "The {channel} stacks could not be fused. {why}. To open the picture without \
                 fusing, leave one {channel} stack on the list"
            )
        }
    };
    let stack = fused_stack_file(&channel.stacks, fused.grid, &made, folder)?;
    // The maps go first, so the stack is never without its own.
    let maps = stack_maps_path_beside(&stack.path);
    match std::fs::rename(stack_maps_path_beside(&written), &maps) {
        Ok(()) => {}
        // Stacks without maps make one without: those of an earlier stack
        // do not describe it.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if maps.is_file() {
                std::fs::remove_file(&maps)?;
            }
        }
        Err(error) => return Err(error.into()),
    }
    std::fs::rename(&written, &stack.path)?;
    psf_studio_core::tools::write_json_atomic(&summary_path(&stack.path), &fused)
        .map_err(|why| anyhow::anyhow!(why))?;
    Ok(Some(stack))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A channel's stacks that were fused before are not fused again: the
    /// fused stack takes their place on the list, where the first of them
    /// was, and the other channels and the stars stay as they are.
    #[test]
    fn a_channel_s_stacks_give_way_to_the_stack_fused_from_them() {
        use psf_stacking::fuse::FusedPart as Share;
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, role| {
            let path = folder.path().join(name);
            std::fs::write(&path, b"stack").unwrap();
            StackFile::new(role, &path).unwrap()
        };
        let wide = file("wide_Ha.fits", StackColorRole::Ha);
        let narrow = file("narrow_Ha.fits", StackColorRole::Ha);
        let oiii = file("wide_OIII.fits", StackColorRole::Oiii);
        let stars = StackFile {
            stars: true,
            ..file("wide_OIII_stars.fits", StackColorRole::Oiii)
        };
        let sources = folder.path().join("sources");
        std::fs::create_dir_all(&sources).unwrap();
        let share = |label: &str, share| Share {
            label: label.to_string(),
            share,
            star_width_arcsec: Some(2.0),
            scale_arcsec: 1.0,
            missing: 0.0,
        };
        let summary = |grid, canvas: &SharedCanvas| Fused {
            grid,
            canvas: Some(canvas.clone()),
            stars: 120,
            parts: vec![share("wide_Ha.fits", 0.25), share("narrow_Ha.fits", 0.75)],
            notes: Vec::new(),
        };
        let run = crate::studio::tools::Run::for_test();
        let listed = || vec![oiii.clone(), wide.clone(), stars.clone(), narrow.clone()];
        let parts = [wide.clone(), narrow.clone()];

        // The picture's H-alpha stack was fused on the second file's
        // pixels, and OIII from the first telescope was placed there.
        let solved = StackPart {
            lights: Default::default(),
            path: narrow.path.clone(),
            label: "narrow_Ha.fits".to_string(),
            hint: PointingHint::default(),
            solution: Some(psf_studio_core::calibration::StackSolution {
                wcs: seiza::Wcs::from_center_scale_rotation(
                    (10.0, 20.0),
                    (50.0, 40.0),
                    1.0,
                    12.0,
                    false,
                ),
                width: 101,
                height: 81,
            }),
        };
        let canvas = SharedCanvas::lay_out(&[&solved], Cover::OneFrame, None, None).unwrap();
        let keep = |canvas: &SharedCanvas| {
            std::fs::write(
                sources.join(CANVAS_FILE),
                serde_json::to_string(canvas).unwrap(),
            )
            .unwrap()
        };
        keep(&canvas);
        assert_eq!(picture_cover(&sources), Some(Cover::OneFrame));
        let made = |parts: &[StackFile], canvas: &SharedCanvas| {
            let made = format!("{}|{}", made_with(), canvas.id());
            let stack = fused_stack_file(parts, 1, &made, &sources).unwrap();
            std::fs::write(&stack.path, b"fused").unwrap();
            std::fs::write(
                summary_path(&stack.path),
                serde_json::to_string(&summary(1, canvas)).unwrap(),
            )
            .unwrap();
            stack
        };
        let fresh = made(&parts, &canvas);
        let none = BTreeMap::new();
        let mut stacks = listed();
        fuse_channels(&mut stacks, &none, None, &sources, None, &run).unwrap();
        assert_eq!(stacks.len(), 3);
        // The OIII channel has its stars in a file of their own, which
        // share its pixels, so its stack stays as it is.
        assert_eq!(stacks[0].path, oiii.path);
        assert_eq!(stacks[1].path, fresh.path);
        assert_eq!(stacks[1].label, "Fused: wide_Ha.fits, narrow_Ha.fits");
        let origin = stacks[1].fused.as_ref().unwrap();
        assert_eq!(origin.grid, 1);
        assert_eq!(
            origin
                .parts
                .iter()
                .map(|part| &part.file)
                .collect::<Vec<_>>(),
            [&wide.path, &narrow.path]
        );
        assert!(stacks[2].stars);
        assert_eq!(
            summary_of(&fresh.path).unwrap().sentence(),
            "Fused from 2 stacks, weighted by sharpness and noise: wide_Ha.fits 25%, \
             narrow_Ha.fits 75%. It is on the pixels of narrow_Ha.fits."
        );

        // Without that file, the OIII stack is placed on the canvas too, in
        // a file of its own with the stack's name.
        let placed = made(std::slice::from_ref(&oiii), &canvas);
        let mut stacks = vec![oiii.clone(), wide.clone(), narrow.clone()];
        fuse_channels(&mut stacks, &none, None, &sources, None, &run).unwrap();
        assert_eq!(stacks[0].path, placed.path);
        assert_eq!(stacks[0].label, oiii.label);
        assert_eq!(stacks[1].path, fresh.path);

        // On another canvas the fused stack is another file, kept apart
        // from the first.
        let mut other = canvas.clone();
        other.cover = Cover::AllSky;
        other.canvas.width += 40;
        keep(&other);
        let all_sky = made(&parts, &other);
        assert_ne!(all_sky.path, fresh.path);
        let mut stacks = listed();
        fuse_channels(
            &mut stacks,
            &none,
            Some(Cover::AllSky),
            &sources,
            None,
            &run,
        )
        .unwrap();
        assert_eq!(stacks[1].path, all_sky.path);
        std::fs::remove_file(sources.join(CANVAS_FILE)).unwrap();

        // One stack per channel is left alone.
        let mut stacks = vec![oiii.clone(), wide.clone(), stars.clone()];
        fuse_channels(&mut stacks, &none, None, &sources, None, &run).unwrap();
        assert_eq!(
            stacks.iter().map(|stack| &stack.path).collect::<Vec<_>>(),
            [&oiii.path, &wide.path, &stars.path]
        );
    }

    #[test]
    fn stacks_are_told_apart_by_scale_then_camera_then_size() {
        let optics = |scale: Option<f64>, camera: Option<&str>, size| Optics {
            scale,
            camera: camera.map(str::to_string),
            size: Some(size),
        };
        let (large, small) = ((9576, 6388), (6248, 4176));
        let one = optics(Some(1.03), Some("Mono 26"), small);
        assert!(!several_telescopes(&[]));
        assert!(!several_telescopes(&[one.clone(), one.clone()]));
        // The scales settle it, whatever the camera and the size.
        let near = optics(Some(1.04), Some("Mono 61"), large);
        assert!(!several_telescopes(&[one.clone(), near]));
        let far = optics(Some(1.19), Some("Mono 26"), small);
        assert!(several_telescopes(&[one.clone(), one.clone(), far]));
        // Without a scale the cameras do, and without a camera the size.
        let unscaled = optics(None, Some("Mono 61"), small);
        assert!(several_telescopes(&[one.clone(), unscaled]));
        assert!(!several_telescopes(&[
            one.clone(),
            optics(None, Some("Mono 26"), large)
        ]));
        assert!(several_telescopes(&[
            one.clone(),
            optics(None, None, large)
        ]));
        assert!(!several_telescopes(&[one, Optics::default()]));
    }

    #[test]
    fn two_files_of_one_name_are_told_apart_by_their_folders() {
        let part = |file: &str| FusedPart {
            file: PathBuf::from(file),
            osc: None,
        };
        assert_eq!(
            labels(&[part("/a/wide/Ha.fits"), part("/a/narrow/Ha.fits")]),
            ["Ha.fits in wide", "Ha.fits in narrow"]
        );
        assert_eq!(
            labels(&[part("/a/wide_Ha.fits"), part("/a/narrow_Ha.fits")]),
            ["wide_Ha.fits", "narrow_Ha.fits"]
        );
    }
}
