//! Fusing a channel's stack files into one stack.
//!
//! A person may have two or more stacks of one channel, such as an H-alpha
//! stack from each of two telescopes. A picture has one stack per channel,
//! so Studio fuses them before it prepares the picture: each stack is plate
//! solved and placed on one stack's pixels, and the fused stack is their
//! mean with each stack weighted by how sharp and how clean it is
//! ([`psf_stacking::fuse`]). The fused stack is a file in the picture's
//! sources folder, and the picture's list of sources keeps the files it was
//! fused from.

use psf_stacking::concurrency::Stop;
use psf_stacking::fuse::{fuse_stacks, made_with, FuseOptions, Fused, StackPart};
use psf_studio_core::calibration::PointingHint;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::prepare::{fused_stack_file, FusedPart, StackFile};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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

/// Replaces the stacks of each channel that has more than one in `stacks`
/// with the channel's fused stack, at the place of the first. Stars and
/// stacks made on a comet are left as they are.
///
/// `earlier` gives, for a picture that is prepared again, the file whose
/// pixels each channel's stack was on ([`picture_grid_files`]): a fused
/// stack stays on those pixels, so the picture's crop and masks stay in
/// place. Otherwise the fused stack is on the pixels of the stack with the
/// finest pixels, and the channels split from the same one-shot-color
/// stacks are all on the pixels of the same one.
///
/// [`picture_grid_files`]: psf_studio_core::prepare::picture_grid_files
pub(super) fn fuse_channels(
    stacks: &mut Vec<StackFile>,
    earlier: &BTreeMap<StackColorRole, PathBuf>,
    folder: &Path,
    catalogs: Option<&Path>,
    run: &Arc<Mutex<super::tools::Run>>,
) -> anyhow::Result<()> {
    let plain = |stack: &StackFile| !stack.stars && !stack.comet;
    let mut roles: Vec<StackColorRole> = Vec::new();
    for stack in stacks.iter().filter(|stack| plain(stack)) {
        if !roles.contains(&stack.role) {
            roles.push(stack.role);
        }
    }
    // The grid chosen for a set of files, for the channels that follow.
    let mut chosen: BTreeMap<Vec<PathBuf>, usize> = BTreeMap::new();
    for role in roles {
        let of_role: Vec<StackFile> = stacks
            .iter()
            .filter(|stack| plain(stack) && stack.role == role)
            .cloned()
            .collect();
        if of_role.len() < 2 {
            continue;
        }
        let parts: Vec<FusedPart> = of_role.iter().map(FusedPart::of).collect();
        let files: Vec<PathBuf> = parts.iter().map(|part| part.file.clone()).collect();
        let kept = earlier
            .get(&role)
            .and_then(|file| files.iter().position(|part| part == file))
            .or_else(|| chosen.get(&files).copied());
        // A stack fused before on the pixels this one is to have is kept.
        let before = kept
            .map(|grid| fused_stack_file(&of_role, grid, &made_with(), folder))
            .transpose()?
            .filter(|stack| stack.path.is_file())
            .and_then(|stack| summary_of(&stack.path).map(|fused| (stack, fused)));
        let (fused_stack, fused) = match before {
            Some(before) => before,
            None => {
                std::fs::create_dir_all(folder)?;
                let labels = labels(&parts);
                let stack_parts: Vec<StackPart> = of_role
                    .iter()
                    .zip(&labels)
                    .map(|(stack, label)| StackPart {
                        path: stack.path.clone(),
                        label: label.clone(),
                        hint: PointingHint::default(),
                        solution: None,
                    })
                    .collect();
                let stop = Stop::new();
                let channel = role.label();
                let mut progress = |doing: String| {
                    if super::tools::is_stopped(run) {
                        stop.request();
                    }
                    super::tools::set_line(run, &format!("Fusing the {channel} stacks: {doing}"));
                };
                progress(format!("{} stacks", of_role.len()));
                let options = FuseOptions {
                    catalogs,
                    grid: kept,
                };
                // The stack's name follows from its grid, which the fusion
                // chooses when the picture had none.
                let written = folder.join(format!("fusing-{}.fits", role.input_name()));
                let fused = fuse_stacks(&stack_parts, &written, &options, &stop, &mut progress)
                    .map_err(|why| {
                        anyhow::anyhow!(
                            "The {channel} stacks could not be fused. {why}. To open the picture \
                             without fusing, leave one {channel} stack on the list"
                        )
                    })?
                    .ok_or_else(|| anyhow::anyhow!("Stopped"))?;
                let stack = fused_stack_file(&of_role, fused.grid, &made_with(), folder)?;
                std::fs::rename(&written, &stack.path)?;
                psf_studio_core::tools::write_json_atomic(&summary_path(&stack.path), &fused)
                    .map_err(|why| anyhow::anyhow!(why))?;
                (stack, fused)
            }
        };
        chosen.insert(files, fused.grid);
        let at = stacks
            .iter()
            .position(|stack| plain(stack) && stack.role == role)
            .expect("the channel has stacks");
        stacks.retain(|stack| !(plain(stack) && stack.role == role));
        stacks.insert(at.min(stacks.len()), fused_stack);
    }
    Ok(())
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
            star_width_arcsec: 2.0,
            scale_arcsec: 1.0,
            missing: 0.0,
        };
        let summary = |grid| Fused {
            grid,
            stars: 120,
            parts: vec![share("wide_Ha.fits", 0.25), share("narrow_Ha.fits", 0.75)],
            notes: Vec::new(),
        };
        let run = crate::studio::tools::Run::for_test();
        let listed = || vec![oiii.clone(), wide.clone(), stars.clone(), narrow.clone()];
        let parts = [wide.clone(), narrow.clone()];

        // The picture's H-alpha stack was fused on the second file's
        // pixels.
        let fresh = fused_stack_file(&parts, 1, &made_with(), &sources).unwrap();
        std::fs::write(&fresh.path, b"fused").unwrap();
        std::fs::write(
            summary_path(&fresh.path),
            serde_json::to_string(&summary(1)).unwrap(),
        )
        .unwrap();
        let on_narrow = BTreeMap::from([(StackColorRole::Ha, narrow.path.clone())]);
        let mut stacks = listed();
        fuse_channels(&mut stacks, &on_narrow, &sources, None, &run).unwrap();
        assert_eq!(stacks.len(), 3);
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

        // A picture whose H-alpha stack was the first file stays on that
        // file's pixels: another fused stack, kept apart from the first.
        let earlier = BTreeMap::from([(StackColorRole::Ha, wide.path.clone())]);
        let kept = fused_stack_file(&parts, 0, &made_with(), &sources).unwrap();
        assert_ne!(kept.path, fresh.path);
        std::fs::write(&kept.path, b"fused").unwrap();
        std::fs::write(
            summary_path(&kept.path),
            serde_json::to_string(&summary(0)).unwrap(),
        )
        .unwrap();
        let mut stacks = listed();
        fuse_channels(&mut stacks, &earlier, &sources, None, &run).unwrap();
        assert_eq!(stacks[1].path, kept.path);
        assert_eq!(stacks[1].fused.as_ref().unwrap().grid, 0);

        // One stack per channel is left alone.
        let mut stacks = vec![oiii.clone(), wide.clone(), stars.clone()];
        fuse_channels(&mut stacks, &earlier, &sources, None, &run).unwrap();
        assert_eq!(
            stacks.iter().map(|stack| &stack.path).collect::<Vec<_>>(),
            [&oiii.path, &wide.path, &stars.path]
        );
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
