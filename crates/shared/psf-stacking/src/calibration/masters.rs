//! Masters for a light or a group of lights: resolving the ones on disk,
//! planning the ones to build, and reporting a build's progress.

use super::configure::flat_star_masking_enabled;
use super::export::remap_missing_sources;
use super::fingerprint::{hex_digest, selection_hash};
use super::master_build::{
    adopt_external_master, append_warning, build_master, corrected_flat_master,
    flat_masking_warning, BuiltMaster, MasterInputs, SetAside, SetAsideWhy,
};
use super::matching::{
    library_light, select_for_light, selection_fingerprint_with_masking, LightMatcher,
};
use super::schema::{ensure_schema, migrate_existing};
use super::{
    overscan, quality, rules_for_light, AppliedCalibration, CalibrationFrame, CalibrationKind,
    CalibrationMode, CalibrationSelection, CalibrationSessionDetail, MIN_MASTER_FRAMES,
};
use crate::catalog_access::{CatalogAccess, CatalogSteps};
use crate::frame_headers::FrameMeta;
use anyhow::{Context, Result};
use seiza_calibration::library::{
    coherent_cohort as master_subset_report, FlatUse, FlatWithoutMasters,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Match a light against the calibration library and build whatever masters
/// it needs. `cancel` is read between masters, so a caller that stops an
/// interactive job does not wait for the whole set. Cancelling leaves the
/// masters already written in place — they are complete and cached.
/// A stop between masters. Building one master is a single Seiza call over up
/// to 64 frames, so this is the finest granularity PSF Guard can offer on its
/// own; seiza#107 adds the per-frame check inside a master.
pub(super) fn stop_requested(cancel: Option<&AtomicBool>) -> Result<()> {
    match cancel {
        Some(flag) if flag.load(Ordering::Relaxed) => {
            anyhow::bail!("calibration stopped before the masters were built")
        }
        _ => Ok(()),
    }
}

/// The resolution returned when calibration is switched off: no matching, no
/// masters, and a fingerprint that cannot collide with a real selection.
fn calibration_off() -> (seiza_stacking::CalibrationMasters, AppliedCalibration) {
    (
        seiza_stacking::CalibrationMasters::default(),
        AppliedCalibration {
            mode: CalibrationMode::Off,
            state: "off".into(),
            fingerprint: "off".into(),
            ..Default::default()
        },
    )
}

/// Fit the bias pedestal of a flats-only calibration set from the lights.
///
/// The light's background is `sky * V(x) + pedestal`, with `V` the
/// median-normalized flat response, so a robust line fit of per-tile
/// background against per-tile flat response recovers the pedestal as the
/// intercept. Every guardrail failure returns `None` and the caller falls
/// back to withholding the flat.
fn estimate_flat_pedestal(
    flat_path: &Path,
    light_paths: &[PathBuf],
    hint: Option<f64>,
) -> Option<f32> {
    let flat = overscan::open_calibration_frame(flat_path).ok()?;
    // CFA data interleaves photosite responses that differ per channel;
    // the single-line model only holds for mono frames.
    if flat.bayer.is_some() || flat.image.channels != 1 {
        tracing::debug!("pedestal fit skipped: the flat is not a mono frame");
        return None;
    }
    let mut estimates = Vec::new();
    for path in seiza_calibration::library::pedestal_sample_lights(light_paths) {
        // The flat master is trimmed when its readout has overscan; so is
        // the light.
        let Ok(light) = overscan::open_calibration_frame(&path) else {
            continue;
        };
        if light.bayer.is_some()
            || light.image.channels != 1
            || light.image.width != flat.image.width
            || light.image.height != flat.image.height
        {
            continue;
        }
        if let Some(pedestal) = fit_pedestal_against_flat(&light.image, &flat.image) {
            estimates.push(pedestal);
        }
    }
    seiza_calibration::library::pedestal_from_fits(&estimates, hint)
        .map_err(|refusal| tracing::debug!("pedestal fit skipped: {refusal}"))
        .ok()
}

/// Fit the pedestal a camera added, by regressing each tile's sky against the
/// flat's response there.
///
/// The fit is `seiza-calibration`'s. It declines rather than guesses when the
/// frame cannot support one, and reports a caller mistake — a colour frame, a
/// mismatched size — separately from that, which is why the two outcomes are
/// distinguished here rather than collapsed into "no pedestal".
fn fit_pedestal_against_flat(
    light: &seiza_stacking::LinearImage,
    flat: &seiza_stacking::LinearImage,
) -> Option<f32> {
    fn view(image: &seiza_stacking::LinearImage) -> Option<seiza_calibration::LinearImageRef<'_>> {
        seiza_calibration::LinearImageRef::new(
            &image.data,
            image.width,
            image.height,
            image.channels,
        )
        .map_err(|error| tracing::debug!("pedestal fit skipped: {error}"))
        .ok()
    }
    let (light_view, flat_view) = (view(light)?, view(flat)?);
    match seiza_calibration::fit_flat_pedestal(light_view, flat_view) {
        Ok(pedestal) => pedestal,
        Err(error) => {
            tracing::debug!("pedestal fit skipped: {error}");
            None
        }
    }
}

/// The camera's recorded offset as a pedestal in 16-bit ADU, for camera
/// families whose driver mapping is known. Header metadata is a
/// prediction, not pixel evidence, so this only corroborates a fitted
/// pedestal — it is never applied on its own.
fn header_pedestal_hint(light: &FrameMeta) -> Option<f64> {
    seiza_calibration::library::pedestal_hint(&library_light(light))
}

pub fn resolve_or_build_masters(
    access: &dyn CatalogAccess,
    calibration_root: &Path,
    light_paths: &[PathBuf],
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    cancel: Option<&AtomicBool>,
    mode: CalibrationMode,
) -> Result<(seiza_stacking::CalibrationMasters, AppliedCalibration)> {
    resolve_or_build_masters_pinned(
        access,
        calibration_root,
        light_paths,
        directory_tree,
        cancel,
        mode,
        CalibrationBuildSettings {
            flat_star_masking: flat_star_masking_enabled(),
            ..Default::default()
        },
    )
}

#[derive(Clone, Default)]
pub(super) struct CalibrationBuildSettings {
    pub(super) pinned_pedestal: Option<f32>,
    pub(super) flat_star_masking: bool,
    pub(super) watch: MasterBuildWatch,
}

/// [`resolve_or_build_masters`] with a previously fitted pedestal carried
/// in. The source-frame search reproduces a stack's calibration from a
/// possibly smaller set of lights (rejected frames are not searched), so it
/// must reuse the pedestal the build recorded rather than fit its own from
/// a different sample.
pub(super) fn resolve_or_build_masters_pinned(
    access: &dyn CatalogAccess,
    calibration_root: &Path,
    light_paths: &[PathBuf],
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    cancel: Option<&AtomicBool>,
    mode: CalibrationMode,
    settings: CalibrationBuildSettings,
) -> Result<(seiza_stacking::CalibrationMasters, AppliedCalibration)> {
    resolve_masters_with_recipe(
        access,
        calibration_root,
        light_paths,
        directory_tree,
        cancel,
        mode,
        settings,
    )
    .map(|(masters, applied, _)| (masters, applied))
}

/// [`resolve_or_build_masters_pinned`], with the recipe the masters load
/// from.
fn resolve_masters_with_recipe(
    access: &dyn CatalogAccess,
    calibration_root: &Path,
    light_paths: &[PathBuf],
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    cancel: Option<&AtomicBool>,
    mode: CalibrationMode,
    settings: CalibrationBuildSettings,
) -> Result<(
    seiza_stacking::CalibrationMasters,
    AppliedCalibration,
    MasterRecipe,
)> {
    if mode == CalibrationMode::Off {
        let (masters, applied) = calibration_off();
        return Ok((masters, applied, MasterRecipe::None));
    }
    let Some(light_path) = light_paths.first() else {
        anyhow::bail!("calibration needs at least one light frame");
    };
    let light = crate::frame_headers::read_frame_meta(light_path);
    let mut selected = access.read_step(|conn| select_for_light(conn, &light))?;
    let missing_sources = remap_missing_sources(&mut selected, directory_tree);
    let fingerprint = selection_hash(&selected, settings.flat_star_masking);
    // Frames the library keeps out, per kind, each with one example and why.
    let mut library_kept_out: Vec<SetAside> = Vec::new();
    for frame in &selected.kept_out {
        match library_kept_out
            .iter_mut()
            .find(|entry| entry.kind == frame.kind)
        {
            Some(entry) => entry.count += 1,
            None => library_kept_out.push(SetAside {
                kind: frame.kind,
                count: 1,
                example: format!(
                    "{} ({})",
                    frame.source_path.display(),
                    frame.kept_out.as_deref().unwrap_or("kept out")
                ),
                why: SetAsideWhy::KeptOut,
            }),
        }
    }
    let mut applied = AppliedCalibration {
        mode,
        state: "matching".into(),
        bias_frames: selected.bias.len(),
        dark_frames: selected.dark.len(),
        dark_flat_frames: selected.dark_flat.len(),
        flat_frames: selected.flat.len(),
        fingerprint,
        ..Default::default()
    };
    if missing_sources > 0 {
        applied.warning = Some(format!(
            "{missing_sources} matched calibration frame(s) could not be found"
        ));
    }
    if selected.is_empty() {
        if missing_sources > 0 {
            applied.state = "incomplete".into();
            applied.warning = Some(format!(
                "{missing_sources} matched calibration frame(s) could not be found in the configured image folders"
            ));
        } else {
            applied.state = "none".into();
        }
        return Ok((
            seiza_stacking::CalibrationMasters::default(),
            applied,
            MasterRecipe::None,
        ));
    }

    // A read-only catalog, or one written by a newer build, can still reuse
    // masters whose row and cache file already exist. Do not turn that read
    // path into a fatal setup write. If a new master is needed,
    // `build_master` reports the blocker and the stack continues without it.
    let master_recording_blocker = if access.is_read_only() {
        Some("catalog is read-only".to_string())
    } else {
        // Refuse a future schema before `ensure_schema` runs any
        // `CREATE IF NOT EXISTS` statements. Newer catalogs are readable but
        // this build must not change their shape or record new masters.
        match access.write_step(|conn| migrate_existing(conn).and_then(|_| ensure_schema(conn))) {
            Ok(()) => None,
            Err(error) => {
                tracing::warn!(
                    "Cannot prepare the calibration catalog to record generated masters: \
                     {error:#}. Existing recorded cached masters remain usable."
                );
                Some(format!(
                    "catalog schema cannot be updated by this build: {error:#}"
                ))
            }
        }
    };
    let master_root = crate::hosted::calibration_masters(calibration_root);
    std::fs::create_dir_all(&master_root)
        .with_context(|| format!("creating {}", master_root.display()))?;

    // A failed master build must not kill the stack: the frames can still
    // integrate without that master, degraded but useful. Each failure is
    // recorded on the applied-calibration warning so the UI says exactly
    // what was skipped and why. A master whose declared DEPENDENCY failed
    // is skipped rather than built without it — a flat built without its
    // failed bias bakes the bias pedestal into the flat's normalization
    // and actively miscorrects every light, which is worse than a missing
    // master. Cancellation stays fatal via `stop_requested` between
    // builds.
    let mut build_failures: Vec<(CalibrationKind, String)> = Vec::new();
    // Masters taken from other software as they were, with what each match
    // had to take on trust; reported so the operator knows what calibrated.
    // What the flat-set stability check did, for the card.
    let stability_notes: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
    let external_used: std::cell::RefCell<Vec<(CalibrationKind, String)>> =
        std::cell::RefCell::new(Vec::new());
    // Frames that clustered but that the integrator would have refused. The
    // master still builds from the rest; this says what was left out, because
    // a dropped frame usually means the library holds something the selection
    // should not have offered.
    let mut set_aside: Vec<SetAside> = Vec::new();
    let build_or_warn = |kind: CalibrationKind,
                         frames: &[CalibrationFrame],
                         inputs: MasterInputs<'_>,
                         failures: &mut Vec<(CalibrationKind, String)>,
                         set_aside: &mut Vec<SetAside>|
     -> Option<BuiltMaster> {
        if frames.is_empty() {
            return None;
        }
        // An external master is used as it is, never integrated with raw
        // frames; a master from the far side of a measured change never
        // stands in.
        let adopt = seiza_calibration::library::adopted_master(
            kind,
            frames,
            &selected.flat_held_back,
            &selected.rules,
        );
        let raw: Vec<CalibrationFrame> = frames
            .iter()
            .filter(|frame| !frame.is_master)
            .cloned()
            .collect();
        // A master whose dependency failed is skipped rather than built
        // without it.
        let skip_because = kind
            .dependencies()
            .iter()
            .find(|dependency| failures.iter().any(|(failed, _)| failed == *dependency))
            .map(|dependency| dependency.label());
        if let Some(master) = adopt {
            return match adopt_external_master(
                access,
                &master_root,
                kind,
                master,
                master_recording_blocker.as_deref(),
            ) {
                Ok(adopted) => {
                    external_used
                        .borrow_mut()
                        .push((kind, adopted.note.clone()));
                    Some(adopted.master)
                }
                Err(error) => {
                    tracing::warn!(
                        "{} external master {} unusable; stacking without it: {error:#}",
                        kind.as_str(),
                        master.source_path.display()
                    );
                    failures.push((kind, format!("{error:#}")));
                    None
                }
            };
        }
        let frames = raw.as_slice();
        if frames.is_empty() {
            return None;
        }
        let report = master_subset_report(kind, frames, &selected.rules);
        if let Some(first) = report.dropped.first() {
            tracing::warn!(
                "{} master: {} frame(s) set aside as incompatible with {}",
                kind.as_str(),
                report.dropped.len(),
                first.source_path.display()
            );
            set_aside.push(SetAside {
                kind,
                count: report.dropped.len(),
                example: first.source_path.display().to_string(),
                why: SetAsideWhy::Incompatible,
            });
        }
        if let Some(failed_dependency) = skip_because {
            let reason = format!("skipped because the {failed_dependency} master failed to build");
            tracing::warn!("{} master {reason}", kind.as_str());
            failures.push((kind, reason));
            return None;
        }
        let context = super::master_build::MasterBuildContext {
            access,
            root: &master_root,
            kind,
            inputs: &inputs,
            recording_blocker: master_recording_blocker.as_deref(),
            flat_star_masking: settings.flat_star_masking,
            watch: &settings.watch,
            rules: &selected.rules,
        };
        match build_master(
            &context,
            frames,
            cancel,
            if kind == CalibrationKind::Flat {
                &selected.flat_held_back
            } else {
                &[]
            },
        ) {
            // The integrator reads the headers, so it catches what selection
            // could not: a catalog holds only what it recorded at import.
            Ok(Some(master)) => {
                // The integrator's own dark screen gives stray light as its
                // reason; it runs only while some dark is not graded yet.
                let (stray, other): (Vec<_>, Vec<_>) = master
                    .skipped
                    .iter()
                    .partition(|(_, reason)| reason.starts_with("stray light"));
                for (group, why) in [
                    (stray, SetAsideWhy::StrayLight),
                    (other, SetAsideWhy::Incompatible),
                ] {
                    if let Some((path, _)) = group.first() {
                        set_aside.push(SetAside {
                            kind,
                            count: group.len(),
                            example: path.display().to_string(),
                            why,
                        });
                    }
                }
                if let Some(note) = &master.stability_note {
                    stability_notes.borrow_mut().push(note.clone());
                }
                Some(master)
            }
            Ok(master) => master,
            Err(error) => {
                tracing::warn!(
                    "{} master build failed; stacking without it: {error:#}",
                    kind.as_str()
                );
                failures.push((kind, format!("{error:#}")));
                None
            }
        }
    };

    stop_requested(cancel)?;
    let bias = build_or_warn(
        CalibrationKind::Bias,
        &selected.bias,
        MasterInputs::default(),
        &mut build_failures,
        &mut set_aside,
    );
    applied.bias_master = bias.as_ref().map(|master| master.label());

    let bias_image = bias
        .as_ref()
        .map(|master| crate::image_io::open_linear_frame(&master.path).map(|frame| frame.image))
        .transpose()
        .context("loading the cached master bias")?;
    stop_requested(cancel)?;
    let dark_flat = build_or_warn(
        CalibrationKind::DarkFlat,
        &selected.dark_flat,
        MasterInputs {
            bias: bias_image.clone(),
            bias_dependency: bias.as_ref(),
            ..Default::default()
        },
        &mut build_failures,
        &mut set_aside,
    );
    applied.dark_flat_master = dark_flat.as_ref().map(|master| master.label());
    let flat_dark = dark_flat
        .as_ref()
        .map(|master| {
            crate::image_io::open_linear_frame(&master.path).and_then(|frame| {
                seiza_stacking::MasterDark::from_fits_frame(
                    frame,
                    selected
                        .dark_flat
                        .first()
                        .and_then(|value| value.exposure_s),
                )
            })
        })
        .transpose()
        .context("preparing the master dark-flat")?;
    stop_requested(cancel)?;
    let dark = build_or_warn(
        CalibrationKind::Dark,
        &selected.dark,
        MasterInputs {
            bias: bias_image.clone(),
            bias_dependency: bias.as_ref(),
            ..Default::default()
        },
        &mut build_failures,
        &mut set_aside,
    );
    applied.dark_master = dark.as_ref().map(|master| master.label());
    stop_requested(cancel)?;
    let flat = build_or_warn(
        CalibrationKind::Flat,
        &selected.flat,
        MasterInputs {
            bias: bias_image,
            dark: flat_dark,
            bias_dependency: bias.as_ref(),
            dark_dependency: dark_flat.as_ref(),
        },
        &mut build_failures,
        &mut set_aside,
    );
    // A light on one side of a measured change whose only flats at its
    // angle are from the other side takes them carried across by the
    // change's map (see `flat_groups`).
    let flat = match (flat, selected.flat_basis.correction()) {
        (Some(master), Some(correction)) => {
            match corrected_flat_master(access, &master_root, &master, correction) {
                Ok((corrected, note)) => {
                    stability_notes.borrow_mut().push(note);
                    Some(corrected)
                }
                // The stack's key names the correction: a stack built
                // without it would be kept as if it had it. Selection
                // promised it only with the change's measurements on disk,
                // so this is a fault to report, not a choice to make.
                Err(error) => {
                    return Err(error.context(
                        "the flats are from the other side of a measured change and could not \
                         be carried across it",
                    ));
                }
            }
        }
        (flat, _) => flat,
    };
    // A flat can only be DIVIDED into a light whose pedestal has been
    // removed. With neither a bias nor a dark master, the division
    // amplifies the light's uncorrected pedestal by 1/vignette at the
    // frame edges — the stack comes out with the vignette inverted
    // (bright edges), which is worse than no flat at all. The flat master
    // itself stays cached: once bias or dark frames are imported, the
    // dependency-aware hash rebuilds and applies it properly.
    let mut flat_note = None;
    let mut estimated_pedestal = None;
    let without_masters = if mode == CalibrationMode::On {
        FlatWithoutMasters::Force
    } else {
        FlatWithoutMasters::FitPedestal
    };
    let flat = match FlatUse::decide(
        flat.is_some(),
        bias.is_some() || dark.is_some(),
        without_masters,
    ) {
        FlatUse::ForcedWithoutPedestal => {
            // The caller forced calibration on, accepting the damage Auto
            // refuses. Say what to expect so a bright-edged result is not
            // mistaken for a broken flat.
            flat_note = Some(
                "Flat applied without a bias or dark master because calibration is forced on; \
                 vignetted edges may brighten (the light's pedestal is amplified by the flat \
                 correction)"
                    .to_string(),
            );
            flat
        }
        FlatUse::NeedsPedestalFit => {
            // The pedestal the division needs removed can be fitted from
            // the lights themselves: background = sky * flat response +
            // pedestal, so the intercept of that line is the pedestal. A
            // pinned value from the stack being reproduced wins over a
            // fresh fit.
            estimated_pedestal = settings.pinned_pedestal.or_else(|| {
                flat.as_ref().and_then(|master| {
                    estimate_flat_pedestal(&master.path, light_paths, header_pedestal_hint(&light))
                })
            });
            if FlatUse::after_fit(estimated_pedestal) == FlatUse::FittedPedestal {
                flat
            } else {
                let reason = "skipped: dividing a flat into a light with no bias or dark master \
                      brightens vignetted edges (the light's pedestal is amplified by \
                      the flat correction), and no reliable pedestal could be fitted from \
                      these lights; import bias or dark frames for this camera, \
                      or force calibration on for this stack";
                tracing::warn!("flat master {reason}");
                build_failures.push((CalibrationKind::Flat, reason.into()));
                None
            }
        }
        _ => flat,
    };
    applied.flat_master = flat.as_ref().map(|master| master.label());

    let recipe = if let (Some(pedestal), Some(flat_master)) = (estimated_pedestal, flat.as_ref()) {
        MasterRecipe::PedestalFlat {
            flat: flat_master.path.clone(),
            pedestal,
        }
    } else {
        MasterRecipe::Files {
            bias: bias.as_ref().map(|value| value.path.clone()),
            dark: dark.as_ref().map(|value| value.path.clone()),
            flat: flat.as_ref().map(|value| value.path.clone()),
            light_exposure_s: light.exposure_s,
        }
    };
    let masters = recipe.load(|path| path.to_path_buf())?;
    applied.estimated_pedestal_adu = estimated_pedestal;
    if let Some(pedestal) = estimated_pedestal {
        let hint_note = match header_pedestal_hint(&light) {
            Some(hint) => {
                format!(", consistent with the camera's recorded offset (~{hint:.0} ADU)")
            }
            None => String::new(),
        };
        flat_note = Some(format!(
            "No bias or dark master; applied the flat after subtracting a {pedestal:.0} ADU \
             pedestal fitted from the lights{hint_note}. Import bias or dark frames for \
             measured calibration"
        ));
    }
    applied.state = if masters.is_empty() {
        "incomplete".into()
    } else {
        "applied".into()
    };
    // Kinds whose build FAILED (or were skipped on a failed dependency)
    // carry their own message below; the quietly-skipped kinds — matched
    // frames, but not enough coherent ones to build — are listed here,
    // whatever else happened. Exact kind comparison: a "dark_flat" failure
    // must not hide a quietly-skipped "dark".
    let failed_kind =
        |kind: CalibrationKind| build_failures.iter().any(|(failed, _)| *failed == kind);
    let mut missing = Vec::new();
    if !selected.bias.is_empty() && bias.is_none() && !failed_kind(CalibrationKind::Bias) {
        missing.push("bias");
    }
    if !selected.dark.is_empty() && dark.is_none() && !failed_kind(CalibrationKind::Dark) {
        missing.push("dark");
    }
    if !selected.flat.is_empty() && flat.is_none() && !failed_kind(CalibrationKind::Flat) {
        missing.push("flat");
    }
    if !missing.is_empty() {
        let partial = format!(
            "{} lacked enough matching coherent frames (each master needs at least {MIN_MASTER_FRAMES})",
            missing.join(", ")
        );
        append_warning(&mut applied.warning, partial);
    }
    if !build_failures.is_empty() {
        let failed = format!(
            "Stacked without masters that failed to build — {}",
            build_failures
                .iter()
                .map(|(kind, reason)| format!("{}: {reason}", kind.as_str()))
                .collect::<Vec<_>>()
                .join("; ")
        );
        append_warning(&mut applied.warning, failed);
    }
    let describe = |entries: &[&SetAside]| {
        entries
            .iter()
            .map(|entry| {
                format!(
                    "{}: {} frame(s), e.g. {}",
                    entry.kind.as_str(),
                    entry.count,
                    entry.example
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let of = |why: SetAsideWhy| {
        library_kept_out
            .iter()
            .chain(&set_aside)
            .filter(|entry| entry.why == why)
            .collect::<Vec<_>>()
    };
    let (kept_out, stray, other) = (
        of(SetAsideWhy::KeptOut),
        of(SetAsideWhy::StrayLight),
        of(SetAsideWhy::Incompatible),
    );
    if !kept_out.is_empty() {
        let note = format!(
            "Left out calibration frames graded poor or kept out by hand — {}; see the \
             calibration library",
            describe(&kept_out)
        );
        append_warning(&mut applied.warning, note);
    }
    if !other.is_empty() {
        let note = format!(
            "Built without frames the integrator would not accept — {}. Check the library for \
             frames filed under the wrong filter, camera, or readout mode",
            describe(&other)
        );
        append_warning(&mut applied.warning, note);
    }
    if !stray.is_empty() {
        let note = format!(
            "Left out darks that caught stray light — {}. Their level sits well above the \
             matching darks; see the calibration library",
            describe(&stray)
        );
        append_warning(&mut applied.warning, note);
    }
    for note in stability_notes.into_inner() {
        append_warning(&mut applied.warning, note);
    }
    if let Some(note) = flat_note {
        append_warning(&mut applied.warning, note);
    }
    if let Some(note) = flat
        .as_ref()
        .and_then(|master| master.flat_star_masking.as_ref())
        .and_then(flat_masking_warning)
    {
        append_warning(&mut applied.warning, note);
    }
    let external_used = external_used.into_inner();
    if !external_used.is_empty() {
        let note = format!(
            "Used masters built by other software — {}",
            external_used
                .iter()
                .map(|(kind, note)| format!("{}: {note}", kind.as_str()))
                .collect::<Vec<_>>()
                .join("; ")
        );
        append_warning(&mut applied.warning, note);
    }
    applied.masters_signature = masters_signature(&applied);
    applied.sessions = 1;
    applied.session_details = vec![CalibrationSessionDetail {
        fingerprint: applied.fingerprint.clone(),
        masters_signature: applied.masters_signature.clone(),
        estimated_pedestal_adu: applied.estimated_pedestal_adu,
        lights: light_paths.len(),
    }];
    Ok((masters, applied, recipe))
}

/// How a calibration session's masters load from their files: the files
/// the masters were built into, and how they combine. A stack worker on
/// another machine loads the same masters from it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MasterRecipe {
    /// No masters: the session stacks raw.
    #[default]
    None,
    /// Matched masters, the dark scaled to the light's exposure.
    Files {
        bias: Option<PathBuf>,
        dark: Option<PathBuf>,
        flat: Option<PathBuf>,
        light_exposure_s: Option<f64>,
    },
    /// A flat with no bias or dark, applied after subtracting a pedestal
    /// fitted from the lights.
    PedestalFlat { flat: PathBuf, pedestal: f32 },
}

impl MasterRecipe {
    /// Every file the recipe reads.
    pub fn files(&self) -> Vec<&Path> {
        match self {
            MasterRecipe::None => Vec::new(),
            MasterRecipe::Files {
                bias, dark, flat, ..
            } => [bias, dark, flat]
                .into_iter()
                .flatten()
                .map(PathBuf::as_path)
                .collect(),
            MasterRecipe::PedestalFlat { flat, .. } => vec![flat.as_path()],
        }
    }

    /// The same recipe with each file where `place` puts it, such as where
    /// a worker downloaded it.
    pub fn with_files(&self, mut place: impl FnMut(&Path) -> PathBuf) -> Self {
        match self {
            MasterRecipe::None => MasterRecipe::None,
            MasterRecipe::Files {
                bias,
                dark,
                flat,
                light_exposure_s,
            } => MasterRecipe::Files {
                bias: bias.as_deref().map(&mut place),
                dark: dark.as_deref().map(&mut place),
                flat: flat.as_deref().map(&mut place),
                light_exposure_s: *light_exposure_s,
            },
            MasterRecipe::PedestalFlat { flat, pedestal } => MasterRecipe::PedestalFlat {
                flat: place(flat),
                pedestal: *pedestal,
            },
        }
    }

    /// Load the masters, reading each file where `place` puts it.
    pub fn load(
        &self,
        place: impl Fn(&Path) -> PathBuf,
    ) -> Result<seiza_stacking::CalibrationMasters> {
        match self.with_files(place) {
            MasterRecipe::None => Ok(seiza_stacking::CalibrationMasters::default()),
            MasterRecipe::PedestalFlat { flat, pedestal } => {
                // Hand seiza a synthesized constant bias so the existing
                // light-minus-bias-then-divide path removes the fitted
                // pedestal. The cached flat master is already normalized, so
                // seiza leaves its values alone.
                let flat_frame = crate::image_io::open_linear_frame(&flat)
                    .context("loading the cached master flat")?;
                let bias_image = seiza_stacking::LinearImage::new(
                    flat_frame.image.width,
                    flat_frame.image.height,
                    flat_frame.image.channels,
                    vec![pedestal; flat_frame.image.data.len()],
                )
                .context("synthesizing the estimated-pedestal bias")?;
                let flat_frame = seiza_stacking::MasterFlat::from_fits_frame(flat_frame)
                    .context("preparing the master flat")?;
                seiza_stacking::CalibrationMasters::new(Some(bias_image), None, Some(flat_frame))
                    .context("preparing estimated-pedestal calibration")
            }
            MasterRecipe::Files {
                bias,
                dark,
                flat,
                light_exposure_s,
            } => seiza_stacking::CalibrationMasters::from_fits_paths(
                bias.as_deref(),
                dark.as_deref(),
                flat.as_deref(),
                light_exposure_s,
            )
            .context("loading matched calibration masters"),
        }
    }
}

/// The masters a resolution actually applied, as one comparable string.
/// The selection fingerprint is computed before any build and cannot see a
/// failed or skipped build, so consumers that must not mix calibrations —
/// the stack resume checkpoint and the source-frame search — compare this
/// too.
fn masters_signature(applied: &AppliedCalibration) -> String {
    let label = |master: &Option<String>| master.as_deref().unwrap_or("none").to_string();
    let mut signature = format!(
        "bias={};dark={};dark_flat={};flat={}",
        label(&applied.bias_master),
        label(&applied.dark_master),
        label(&applied.dark_flat_master),
        label(&applied.flat_master),
    );
    // Only estimated-pedestal stacks carry the suffix, so signatures stored
    // before it existed still compare equal.
    if let Some(pedestal) = applied.estimated_pedestal_adu {
        signature.push_str(&format!(";pedestal=estimated-{pedestal:.1}"));
    }
    signature
}

/// One calibration session of a stack group: the masters its lights
/// calibrate with and how they resolved.
pub struct CalibrationSession {
    pub masters: seiza_stacking::CalibrationMasters,
    /// The files `masters` loaded from.
    pub recipe: MasterRecipe,
    pub applied: AppliedCalibration,
    /// The gate a stack judges this session's lights against its masters
    /// under: their rig's tolerances, the ones the masters were matched by,
    /// with the rotation widened for flats taken from another angle
    /// ([`CalibrationSelection::match_tolerances`]). Every light of a
    /// session shares it, since the session key takes both.
    pub match_tolerances: seiza_calibration::MatchTolerances,
}

/// The tolerances a stack judges a light against its masters under: those
/// of the light's rig, the same its masters were matched by. A stack sets
/// them as its gate before pushing the light
/// ([`seiza_stacking::LiveStacker::set_match_tolerances`]), and a host's own
/// pass checks with them ([`seiza_stacking::CalibrationMasters::validate_light_frame_with`]).
pub fn light_match_tolerances(light: &FrameMeta) -> seiza_calibration::MatchTolerances {
    rules_for_light(light).tolerances()
}

/// [`light_match_tolerances`] for a light on disk, read header-only.
pub fn light_match_tolerances_at(path: &Path) -> seiza_calibration::MatchTolerances {
    light_match_tolerances(&crate::frame_headers::read_frame_meta(path))
}

/// How a stack group's lights calibrate: each light is assigned to a
/// session, and each session carries its own masters. A single-night group
/// has one session and behaves exactly like the old single-resolution path.
pub struct CalibrationPlan {
    /// Session index for each input light, in caller order.
    pub assignments: Vec<usize>,
    pub sessions: Vec<CalibrationSession>,
    /// The group-level summary carried on the stack card, folded into the
    /// resume checkpoint key, and compared by the source-frame search. For
    /// one session it is that session's summary verbatim; for several it
    /// composes their identities order-independently.
    pub applied: AppliedCalibration,
}

impl CalibrationPlan {
    /// A plan that calibrates nothing, for an automatic mode falling back
    /// after the real plan could not be built. Distinct from mode Off: the
    /// fingerprint says the fallback happened, so a later run whose plan
    /// builds again does not resume an uncalibrated accumulator.
    pub fn without_calibration(lights: usize) -> Self {
        let (masters, mut applied) = calibration_off();
        applied.mode = CalibrationMode::Auto;
        applied.state = "unavailable".into();
        applied.fingerprint = "auto-fallback-uncalibrated".into();
        Self::single(masters, applied, lights)
    }

    fn single(
        masters: seiza_stacking::CalibrationMasters,
        applied: AppliedCalibration,
        lights: usize,
    ) -> Self {
        Self {
            assignments: vec![0; lights],
            // No masters to judge a light against: the gate is moot.
            sessions: vec![CalibrationSession {
                masters,
                recipe: MasterRecipe::None,
                applied: applied.clone(),
                match_tolerances: seiza_calibration::MatchTolerances::default(),
            }],
            applied,
        }
    }
}

/// The master set a light's selection would build, as a comparable key.
/// Two lights with equal keys calibrate identically — the same masters
/// from the same frames, adopted or integrated alike, and the same gate.
/// Keys differ across capture sessions (per-night flats), across a changed
/// library, and across the selection horizon of very large libraries.
pub(super) fn session_key(
    selected: &CalibrationSelection,
    quality: &quality::QualityIndex,
    flat_star_masking: bool,
) -> String {
    seiza_calibration::library::resolve_session(
        selected,
        quality,
        &seiza_calibration::library::SessionOptions {
            flat_star_masking,
            ..Default::default()
        },
    )
    .key
}

/// Resolve every session a group of lights needs, building masters once per
/// session. `pinned` carries per-session details recorded on an existing
/// stack, so a reproduction (the source-frame search) reuses each session's
/// fitted pedestal instead of fitting its own.
pub fn resolve_or_build_master_plan(
    access: &dyn CatalogAccess,
    calibration_root: &Path,
    light_paths: &[PathBuf],
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    cancel: Option<&AtomicBool>,
    mode: CalibrationMode,
    pinned: &[CalibrationSessionDetail],
) -> Result<CalibrationPlan> {
    resolve_or_build_master_plan_with_options(
        access,
        calibration_root,
        light_paths,
        directory_tree,
        cancel,
        CalibrationPlanOptions {
            mode,
            pinned,
            flat_star_masking: flat_star_masking_enabled(),
            watch: MasterBuildWatch::default(),
        },
    )
}

pub struct CalibrationPlanOptions<'a> {
    pub mode: CalibrationMode,
    pub pinned: &'a [CalibrationSessionDetail],
    pub flat_star_masking: bool,
    pub watch: MasterBuildWatch,
}

/// Which part of a master build is running, as Seiza reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MasterBuildStage {
    /// Each input read once.
    Read,
    /// The darks the stray-light screen kept, read again.
    Reread,
    /// Each kept bias or dark read a second time.
    Integrate,
    /// A flat's scratch storage combined, tile by tile.
    Combine,
}

impl From<seiza_stacking::MasterBuildStage> for MasterBuildStage {
    fn from(stage: seiza_stacking::MasterBuildStage) -> Self {
        match stage {
            seiza_stacking::MasterBuildStage::Read => Self::Read,
            seiza_stacking::MasterBuildStage::Reread => Self::Reread,
            seiza_stacking::MasterBuildStage::Integrate => Self::Integrate,
            seiza_stacking::MasterBuildStage::Combine => Self::Combine,
        }
    }
}

/// Where a master build has got to, for a stack card: Seiza's stage and
/// step count, and how far through the whole build that puts it.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MasterBuildProgress {
    pub kind: CalibrationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub filter: Option<String>,
    pub stage: MasterBuildStage,
    /// Steps of the stage finished: frames, or tiles while a flat combines.
    pub done: usize,
    pub total: usize,
    /// How far through this build, 0 to 1. It only grows.
    pub fraction: f64,
    /// Which build this is for the channel, from 1; a flat retry counts.
    #[serde(default)]
    pub build: usize,
}

impl MasterBuildProgress {
    /// How far the channel's calibration has got, 0 to 1, without knowing
    /// how many masters it will build: each build covers half of what is
    /// left, so the share only grows, and stacking settles it at 1.
    pub fn share(&self) -> f64 {
        let left = 0.5_f64.powi(self.build.max(1) as i32 - 1);
        1.0 - left * (1.0 - 0.5 * self.fraction.clamp(0.0, 1.0))
    }
}

/// Where a stage's steps sit within the whole build. A bias or dark reads
/// its frames twice, the second time to reject and average, with a reread
/// between them when the stray-light screen set darks aside. A flat reads
/// each frame once, calibrating, normalizing and spooling it, then reads
/// the spool back to combine it, which is lighter.
fn build_fraction(
    kind: CalibrationKind,
    stage: MasterBuildStage,
    done: usize,
    total: usize,
) -> f64 {
    let step = if total == 0 {
        1.0
    } else {
        done as f64 / total as f64
    };
    let (start, width) = match (kind == CalibrationKind::Flat, stage) {
        (true, MasterBuildStage::Read) => (0.0, 0.7),
        (true, _) => (0.7, 0.3),
        (false, MasterBuildStage::Read) => (0.0, 0.5),
        (false, MasterBuildStage::Reread) => (0.5, 0.2),
        (false, _) => (0.5, 0.5),
    };
    start + width * step
}

/// What watches a stack's master builds: Seiza's progress for each build,
/// and a stop that reaches into a build rather than waiting for it.
#[derive(Clone, Default)]
pub struct MasterBuildWatch {
    pub report: Option<std::sync::Arc<dyn Fn(MasterBuildProgress) + Send + Sync>>,
    pub stop: Option<crate::concurrency::Stop>,
    /// Builds started so far, shared by every clone of the watch.
    pub builds: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl MasterBuildWatch {
    /// The stop and the progress callback for one build.
    pub(super) fn hooks(
        &self,
        kind: CalibrationKind,
        filter: Option<String>,
    ) -> (
        Option<seiza_stacking::CancelSignal>,
        Option<seiza_stacking::MasterProgress>,
    ) {
        let cancel = self.stop.clone().map(seiza_stacking::CancelSignal::from);
        let Some(report) = self.report.clone() else {
            return (cancel, None);
        };
        let build = self.builds.fetch_add(1, Ordering::Relaxed) + 1;
        // After a reread the integrate stage starts behind where the reread
        // left the bar; holding the furthest point keeps it from going back.
        let furthest = std::sync::Mutex::new(0.0_f64);
        let progress = seiza_stacking::MasterProgress::new(move |progress| {
            let stage = MasterBuildStage::from(progress.stage);
            let fraction = {
                let mut furthest = furthest.lock().unwrap_or_else(|poison| poison.into_inner());
                *furthest =
                    furthest.max(build_fraction(kind, stage, progress.done, progress.total));
                *furthest
            };
            report(MasterBuildProgress {
                kind,
                filter: filter.clone(),
                stage,
                done: progress.done,
                total: progress.total,
                fraction,
                build,
            });
        });
        (cancel, Some(progress))
    }
}

pub fn resolve_or_build_master_plan_with_options(
    access: &dyn CatalogAccess,
    calibration_root: &Path,
    light_paths: &[PathBuf],
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    cancel: Option<&AtomicBool>,
    options: CalibrationPlanOptions<'_>,
) -> Result<CalibrationPlan> {
    let CalibrationPlanOptions {
        mode,
        pinned,
        flat_star_masking,
        watch,
    } = options;
    if mode == CalibrationMode::Off {
        let (masters, applied) = calibration_off();
        return Ok(CalibrationPlan::single(masters, applied, light_paths.len()));
    }
    if light_paths.is_empty() {
        return Ok(CalibrationPlan::single(
            seiza_stacking::CalibrationMasters::default(),
            AppliedCalibration::default(),
            0,
        ));
    }

    // Partition by the masters each light would build. The key derivation
    // mirrors the build (selection, remap, coherent subset), so every light
    // in a partition resolves to the identical master set whichever of them
    // acts as the reference.
    let mut assignments = Vec::with_capacity(light_paths.len());
    let mut session_lights: Vec<Vec<PathBuf>> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    // Each session's gate, from its first light: every light of a session
    // shares it, since the key takes the rig's settings and any widening
    // for flats from another angle.
    let mut gates: Vec<seiza_calibration::MatchTolerances> = Vec::new();
    // The library read once and each calibration file checked once, not
    // once a light.
    let mut matcher = access.read_step(|conn| LightMatcher::load(conn, false))?;
    for path in light_paths {
        let light = crate::frame_headers::read_frame_meta(path);
        let selected = matcher.select_verified(&light, directory_tree);
        let key = session_key(&selected, &matcher.snapshot.quality, flat_star_masking);
        let index = match keys.iter().position(|existing| existing == &key) {
            Some(index) => index,
            None => {
                keys.push(key);
                gates.push(selected.match_tolerances());
                session_lights.push(Vec::new());
                keys.len() - 1
            }
        };
        assignments.push(index);
        session_lights[index].push(path.clone());
    }

    let mut sessions = Vec::with_capacity(session_lights.len());
    for (lights, gate) in session_lights.iter().zip(gates) {
        stop_requested(cancel)?;
        // A session's pin is looked up by its selection fingerprint, which
        // the resolution below recomputes identically from the same lights.
        let fingerprint = access.read_step(|conn| {
            selection_fingerprint_with_masking(conn, &lights[0], directory_tree, flat_star_masking)
        })?;
        let pinned_pedestal = pinned
            .iter()
            .find(|detail| detail.fingerprint == fingerprint)
            .and_then(|detail| detail.estimated_pedestal_adu);
        let (masters, applied, recipe) = resolve_masters_with_recipe(
            access,
            calibration_root,
            lights,
            directory_tree,
            cancel,
            mode,
            CalibrationBuildSettings {
                pinned_pedestal,
                flat_star_masking,
                watch: watch.clone(),
            },
        )?;
        sessions.push(CalibrationSession {
            masters,
            recipe,
            applied,
            match_tolerances: gate,
        });
    }

    let applied = if sessions.len() == 1 {
        sessions[0].applied.clone()
    } else {
        compose_group_summary(&sessions, mode)
    };
    Ok(CalibrationPlan {
        assignments,
        sessions,
        applied,
    })
}

/// The group-level summary for a multi-session plan. Identities compose
/// order-independently so a reordering of the group's lights cannot force a
/// restack.
fn compose_group_summary(
    sessions: &[CalibrationSession],
    mode: CalibrationMode,
) -> AppliedCalibration {
    let mut details = sessions
        .iter()
        .map(|session| CalibrationSessionDetail {
            fingerprint: session.applied.fingerprint.clone(),
            masters_signature: session.applied.masters_signature.clone(),
            estimated_pedestal_adu: session.applied.estimated_pedestal_adu,
            lights: session
                .applied
                .session_details
                .first()
                .map(|detail| detail.lights)
                .unwrap_or(0),
        })
        .collect::<Vec<_>>();
    details.sort_by(|left, right| left.fingerprint.cmp(&right.fingerprint));

    let fingerprint = hex_digest(
        &details
            .iter()
            .map(|detail| detail.fingerprint.as_str())
            .collect::<Vec<_>>()
            .join("\u{1e}"),
    );
    let masters_signature = details
        .iter()
        .map(|detail| detail.masters_signature.as_str())
        .collect::<Vec<_>>()
        .join("||");

    let mut warning: Option<String> = None;
    for (index, session) in sessions.iter().enumerate() {
        if let Some(session_warning) = &session.applied.warning {
            let line = format!("Session {}: {session_warning}", index + 1);
            warning = Some(match warning.take() {
                Some(previous) => format!("{previous}. {line}"),
                None => line,
            });
        }
    }

    let any_applied = sessions
        .iter()
        .any(|session| session.applied.state == "applied");
    AppliedCalibration {
        mode,
        state: if any_applied { "applied" } else { "incomplete" }.into(),
        bias_frames: sessions.iter().map(|s| s.applied.bias_frames).sum(),
        dark_frames: sessions.iter().map(|s| s.applied.dark_frames).sum(),
        dark_flat_frames: sessions.iter().map(|s| s.applied.dark_flat_frames).sum(),
        flat_frames: sessions.iter().map(|s| s.applied.flat_frames).sum(),
        bias_master: None,
        dark_master: None,
        dark_flat_master: None,
        flat_master: None,
        warning,
        fingerprint,
        masters_signature,
        estimated_pedestal_adu: None,
        sessions: sessions.len(),
        session_details: details,
    }
}

pub fn resolve_or_build_masters_for_group(
    access: &dyn CatalogAccess,
    calibration_root: &Path,
    light_paths: &[PathBuf],
    directory_tree: Option<&crate::directory_tree::DirectoryTree>,
    cancel: Option<&AtomicBool>,
    mode: CalibrationMode,
) -> Result<(seiza_stacking::CalibrationMasters, AppliedCalibration)> {
    let mut plan = resolve_or_build_master_plan(
        access,
        calibration_root,
        light_paths,
        directory_tree,
        cancel,
        mode,
        &[],
    )?;
    let masters = if plan.sessions.len() == 1 {
        plan.sessions.remove(0).masters
    } else {
        // Callers of this single-masters convenience cannot calibrate per
        // session; the plan API is the one that can.
        seiza_stacking::CalibrationMasters::default()
    };
    Ok((masters, plan.applied))
}

#[cfg(test)]
mod tests;
