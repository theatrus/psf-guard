//! Building one master: integrating its frames, adopting a master made by
//! other software, checking that a flat set is stable, and publishing the
//! file.

use super::fingerprint::source_set_hash;
use super::master_records::{note_master_used, record_master, RecordedMaster};
use super::masters::{stop_requested, MasterBuildWatch};
use super::matching::coherent_master_subset;
use super::rigs::stable_uuid;
use super::{
    flat_groups, overscan, quality, CalibrationFrame, CalibrationKind, Rules, MASTER_CACHE_VERSION,
    MIN_MASTER_FRAMES, THIN_MASTER_FRAMES,
};
use crate::catalog_access::{CatalogAccess, CatalogSteps};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use seiza_calibration::library::{FlatAttempt, FlatRetry, FlatRetryAction, FlatRetryPolicy};
use seiza_fits::{HeaderValue, WriteHeaderCard};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct BuiltMaster {
    pub(super) path: PathBuf,
    pub(super) master_uuid: String,
    /// Inputs the integrator refused, which only it can see: it reads the
    /// headers, while selection has only what the catalog recorded.
    pub(super) skipped: Vec<(PathBuf, String)>,
    pub(super) flat_star_masking: Option<seiza_stacking::FlatStarMaskingStatistics>,
    /// What the flat-set stability check did or found, for the stack card.
    /// Recorded with the master so a cache hit repeats it.
    pub(super) stability_note: Option<String>,
}

impl BuiltMaster {
    pub(super) fn label(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

/// A flat master carried across a measured change: divided by the change's
/// map for a light shot before it, multiplied for one shot after. The map
/// is in sensor coordinates, measured from a before and an after session of
/// the change, and is 1 away from it. Written beside the master it comes
/// from, keyed by both, and reused.
pub(super) fn corrected_flat_master(
    access: &dyn CatalogAccess,
    master_root: &Path,
    master: &BuiltMaster,
    correction: &flat_groups::FlatCorrection,
) -> Result<(BuiltMaster, String)> {
    use flat_groups::model::Side;
    let stem = master
        .path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let path = master_root.join(format!("{stem}-across-{}.fits", correction.key));
    let note = format!(
        "No flats from the light's side of a measured change at its angle; the nearest \
         were carried across it with the change's map ({} → {})",
        &correction.before_response[..8.min(correction.before_response.len())],
        &correction.after_response[..8.min(correction.after_response.len())],
    );
    let built = BuiltMaster {
        path: path.clone(),
        master_uuid: stable_uuid(&format!(
            "flat-across:{}:{}",
            master.master_uuid, correction.key
        )),
        skipped: master.skipped.clone(),
        flat_star_masking: master.flat_star_masking.clone(),
        stability_note: master.stability_note.clone(),
    };
    if path.is_file() {
        note_master_used(&path);
        return Ok((built, note));
    }
    let (catalog, rows) = access.read_step(|conn| {
        Ok((
            conn.path().map(PathBuf::from),
            flat_groups::store::load_responses(conn)?,
        ))
    })?;
    let catalog = catalog.context("the catalog has no file")?;
    let dir = flat_groups::response_dir(&catalog)
        .context("no measured flat responses are kept for this catalog")?;
    let row = |key: &str| rows.iter().find(|row| row.response_key == key).cloned();
    let before = row(&correction.before_response).context("the change's before session is gone")?;
    let after = row(&correction.after_response).context("the change's after session is gone")?;
    let bin = before.bin.unwrap_or(1);
    let map = flat_groups::metric::change_map(
        &flat_groups::job::session_plane(&dir, &before).context("before session not measured")?,
        &flat_groups::job::session_plane(&dir, &after).context("after session not measured")?,
    )
    .context("the change's map could not be made")?;
    let mut frame = crate::image_io::open_linear_frame(&master.path)
        .with_context(|| format!("reading {}", master.path.display()))?;
    let (width, channels) = (frame.image.width, frame.image.channels);
    flat_groups::metric::apply_change_map(
        &mut frame.image.data,
        width,
        channels,
        &map,
        bin,
        correction.light_side == Side::Before,
    );
    let mut headers: Vec<WriteHeaderCard> = frame
        .headers
        .iter()
        .filter(|(name, _)| !is_structural_fits_card(name))
        .map(|(name, value)| WriteHeaderCard::new(name, value.clone()))
        .collect();
    headers.push(WriteHeaderCard::new(
        "PSFGACRS",
        HeaderValue::String(correction.key.clone()),
    ));
    let pixels = match frame.image.channels {
        1 => seiza_fits::F32ImageData::Mono(&frame.image.data),
        3 => seiza_fits::F32ImageData::RgbInterleaved(&frame.image.data),
        other => anyhow::bail!("{other}-channel master is not supported"),
    };
    // Two builds of one correction in this process each write their own.
    let temporary = path.with_extension(format!(
        "fits.tmp-{}-{}",
        std::process::id(),
        STAGED_MASTERS.fetch_add(1, Ordering::Relaxed)
    ));
    seiza_fits::write_f32_image(
        &temporary,
        frame.image.width,
        frame.image.height,
        pixels,
        &headers,
    )
    .with_context(|| format!("writing {}", temporary.display()))?;
    std::fs::rename(&temporary, &path)?;
    Ok((built, note))
}

pub(super) fn flat_masking_warning(
    statistics: &seiza_stacking::FlatStarMaskingStatistics,
) -> Option<String> {
    let mut notes = Vec::new();
    if statistics.low_coverage_samples > 0 {
        notes.push(format!(
            "{} sample(s) have only two retained exposures; coverage ranges from {} to {}. \
             More well-separated flats improve coverage",
            statistics.low_coverage_samples,
            statistics.minimum_clean_samples,
            statistics.maximum_clean_samples,
        ));
    }
    if statistics.unmasked_saturation_samples > 0 {
        notes.push(format!(
            "{} isolated clipped input sample(s) were left to detector-defect suppression, \
             not star masking",
            statistics.unmasked_saturation_samples,
        ));
    }
    if statistics.unknown_saturation_inputs > 0 {
        notes.push(format!(
            "{} input(s) had no known clipping ceiling; detected stars were masked, \
             but saturation could not be checked",
            statistics.unknown_saturation_inputs,
        ));
    }
    (!notes.is_empty()).then(|| format!("Star-masked flat: {}", notes.join(". ")))
}

#[derive(Default, Clone)]
pub(super) struct MasterInputs<'a> {
    pub(super) bias: Option<seiza_stacking::LinearImage>,
    pub(super) dark: Option<seiza_stacking::MasterDark>,
    pub(super) bias_dependency: Option<&'a BuiltMaster>,
    pub(super) dark_dependency: Option<&'a BuiltMaster>,
}

pub(super) struct AdoptedMaster {
    pub(super) master: BuiltMaster,
    /// What the stack report says about it: the file, and what the match had
    /// to take on trust.
    pub(super) note: String,
}

/// Take a master built by other software into the master cache.
///
/// The stacker reads masters through one loader that expects PSF Guard's own
/// output, so the external file is copied once, as 32-bit float, with three
/// things settled on the way: a float master normalized to 0..1 (WBPP's FITS
/// output, which declares no bounds) is placed on the 16-bit scale every
/// other frame lives on, its declared kind is checked against the use, and a
/// flat is marked as already bias- and dark-subtracted so the stacker does not
/// calibrate it again. The copy is keyed by the source file's fingerprint, so
/// replacing the file re-adopts it and everything downstream re-keys. The
/// original is never written to.
pub(super) fn adopt_external_master(
    access: &dyn CatalogAccess,
    root: &Path,
    kind: CalibrationKind,
    frame: &CalibrationFrame,
    recording_blocker: Option<&str>,
) -> Result<AdoptedMaster> {
    let frames = std::slice::from_ref(frame);
    // A copy is not integrated, so nothing is screened; a dark keeps the key
    // it was first adopted under.
    let source_hash = source_set_hash(
        frames,
        None,
        None,
        false,
        matches!(
            frame.kind,
            CalibrationKind::Dark | CalibrationKind::DarkFlat
        )
        .then_some(super::fingerprint::LEGACY_DARK_LEVEL_LIMIT),
        // Another program's master is used as it is.
        None,
    );
    let master_uuid = stable_uuid(&format!("{}:{source_hash}", kind.as_str()));
    let path = root.join(format!("{}-{source_hash}.fits", kind.as_str()));
    let expected_kind = match kind {
        CalibrationKind::Bias => "BIAS",
        CalibrationKind::Dark | CalibrationKind::DarkFlat => "DARK",
        CalibrationKind::Flat => "FLAT",
    };
    let source_name = frame
        .source_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| frame.source_path.display().to_string());
    let mut unknown = Vec::new();
    if frame.camera_temp.is_none() {
        unknown.push("temperature");
    }
    if frame.gain.is_none() {
        unknown.push("gain");
    }
    if frame.offset.is_none() {
        unknown.push("offset");
    }
    if kind == CalibrationKind::Flat && frame.filter.is_none() {
        unknown.push("filter");
    }
    let trust_note = if unknown.is_empty() {
        String::new()
    } else {
        format!(
            ", matched without {} (not recorded in it)",
            unknown.join(", ")
        )
    };

    if path.exists() {
        let recorded_version = access.read_step(|conn| recorded_cache_version(conn, &path))?;
        let file_valid = crate::image_io::open_linear_frame(&path)
            .and_then(|copy| copy.validate_master_kind(expected_kind))
            .is_ok();
        if recorded_version == Some(i64::from(MASTER_CACHE_VERSION)) && file_valid {
            note_master_used(&path);
            return Ok(AdoptedMaster {
                master: BuiltMaster {
                    path,
                    master_uuid,
                    skipped: Vec::new(),
                    flat_star_masking: None,
                    stability_note: None,
                },
                note: format!("{source_name}{trust_note}"),
            });
        }
        std::fs::remove_file(&path)
            .with_context(|| format!("removing stale master copy {}", path.display()))?;
    }
    if let Some(blocker) = recording_blocker {
        anyhow::bail!(
            "{blocker}; cannot record the adopted {} master",
            kind.as_str()
        );
    }

    let mut source = crate::image_io::open_linear_frame(&frame.source_path)
        .with_context(|| format!("reading {}", frame.source_path.display()))?;
    source
        .validate_master_kind(expected_kind)
        .with_context(|| format!("{} declares another kind", frame.source_path.display()))?;
    let rescaled = place_unit_range_float_on_adu_scale(&mut source);
    let exposure = frame.exposure_s.or(source.exposure_seconds);

    let mut headers: Vec<WriteHeaderCard> = source
        .headers
        .iter()
        .filter(|(name, _)| !is_structural_fits_card(name))
        .map(|(name, value)| WriteHeaderCard::new(name, value.clone()))
        .collect();
    headers.push(WriteHeaderCard::new(
        "PSFGSRC",
        HeaderValue::String(source_name.clone()),
    ));
    if let Some(exposure) = exposure
        && !headers
            .iter()
            .any(|card| card.keyword().eq_ignore_ascii_case("EXPTIME"))
    {
        headers.push(WriteHeaderCard::new(
            "EXPTIME",
            HeaderValue::Float(exposure),
        ));
    }
    if kind == CalibrationKind::Flat {
        // A master flat from a preprocessing pipeline has had its bias and
        // dark removed already. Without these the stacker would subtract
        // ours from it a second time. Its response is normalized by the
        // stacker, as for a flat PSF Guard built itself.
        for key in ["BIASSUB", "DARKSUB"] {
            headers.retain(|card| !card.keyword().eq_ignore_ascii_case(key));
            headers.push(WriteHeaderCard::new(key, HeaderValue::Logical(true)));
        }
    }
    let image = &source.image;
    let pixels = match image.channels {
        1 => seiza_fits::F32ImageData::Mono(&image.data),
        3 => seiza_fits::F32ImageData::RgbInterleaved(&image.data),
        other => anyhow::bail!("{other}-channel master is not supported"),
    };
    std::fs::create_dir_all(root)?;
    seiza_fits::write_f32_image(&path, image.width, image.height, pixels, &headers)
        .with_context(|| format!("writing {}", path.display()))?;
    access.write_step(|conn| {
        record_master(
            conn,
            kind,
            frames,
            &source_hash,
            &path,
            RecordedMaster {
                exposure_seconds: exposure,
                statistics: serde_json::json!({
                    "external": true,
                    "source": source_name,
                    "rescaled_from_unit_range": rescaled,
                }),
            },
            MasterInputs::default(),
        )
    })?;
    let scale_note = if rescaled {
        ", placed on the 16-bit scale from 0..1"
    } else {
        ""
    };
    Ok(AdoptedMaster {
        master: BuiltMaster {
            path,
            master_uuid,
            skipped: Vec::new(),
            flat_star_masking: None,
            stability_note: None,
        },
        note: format!("{source_name}{trust_note}{scale_note}"),
    })
}

/// Cards the writer produces itself; copying them would contradict the
/// float layout of the copy.
fn is_structural_fits_card(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "SIMPLE" | "BITPIX" | "NAXIS" | "EXTEND" | "BZERO" | "BSCALE" | "END" | "COMMENT"
    ) || upper.starts_with("NAXIS")
}

/// A float frame whose samples all sit in 0..1 and that declares no bounds
/// is a PixInsight-style normalized image: WBPP writes its FITS masters that
/// way, and only its XISF output says so. Left alone it would subtract a
/// hundredth of an ADU from lights in the thousands. Placed on the same
/// 16-bit scale the XISF path already uses, it corrects them.
fn place_unit_range_float_on_adu_scale(frame: &mut seiza_stacking::FitsFrame) -> bool {
    if frame.bounds.is_some() {
        return false;
    }
    let is_float = frame
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("BITPIX"))
        .and_then(|(_, value)| value.as_i64())
        .is_some_and(|bitpix| bitpix < 0);
    if !is_float {
        return false;
    }
    let samples = &frame.image.data;
    if samples.is_empty()
        || !samples
            .iter()
            .all(|sample| sample.is_finite() && (0.0..=1.0).contains(sample))
    {
        return false;
    }
    let scale = crate::image_io::NORMALIZED_FULL_SCALE;
    for sample in &mut frame.image.data {
        *sample *= scale;
    }
    frame.bounds = Some((0.0, f64::from(scale)));
    true
}

/// One master build: what it made, which frames fed it and, for a flat, how
/// well those frames agreed about the features it kept.
struct BuiltAttempt {
    master: BuiltMaster,
    /// The frames the integrator combined, in the order they were offered:
    /// on a fresh build, those given less those it refused; on a cache hit
    /// or memo, which combined nothing now, those given.
    used: Vec<CalibrationFrame>,
    /// How the frames agreed with the master: measured on a fresh flat
    /// build, read back from the record on a cache hit, absent otherwise.
    stability: Option<FlatSetStability>,
    /// The master is a memo of a set this build once judged unstable: its
    /// record remains, its file does not, and it must not be served.
    memo: bool,
    /// A master this build made and has not published: the file waits under
    /// a staging name and no record exists until the caller decides. A cache
    /// hit or a memo has nothing staged and is never this build's to remove.
    staged: Option<StagedMaster>,
}

struct StagedMaster {
    file: PathBuf,
    source_hash: String,
    exposure_seconds: Option<f64>,
    statistics: serde_json::Value,
}

impl BuiltAttempt {
    /// The build as the flat retry judges it: the frames it combined and
    /// how far each disagreed with the master.
    fn flat_attempt(&self) -> FlatAttempt {
        let stability = self.stability.as_ref();
        FlatAttempt {
            used: self.used.iter().map(|f| f.frame_uuid.clone()).collect(),
            disagreement: stability
                .map(|s| s.disagreement.clone())
                .unwrap_or_default(),
            drift_threshold: stability.map_or(0, |s| s.drift_threshold),
            feature_pixels: stability.map_or(0, |s| s.feature_pixels),
            memo: self.memo,
            label: None,
        }
    }
}

/// What every attempt at one master shares: where it goes, what it is, and
/// what it subtracts.
#[derive(Clone, Copy)]
pub(super) struct MasterBuildContext<'a, 'b> {
    pub(super) access: &'a dyn CatalogAccess,
    pub(super) root: &'a Path,
    pub(super) kind: CalibrationKind,
    pub(super) inputs: &'a MasterInputs<'b>,
    pub(super) recording_blocker: Option<&'a str>,
    pub(super) flat_star_masking: bool,
    pub(super) watch: &'a MasterBuildWatch,
    /// The rules of the light the master is for.
    pub(super) rules: &'a Rules,
}

fn build_master_once(
    context: &MasterBuildContext<'_, '_>,
    frames: &[CalibrationFrame],
    allow_memo: bool,
) -> Result<Option<BuiltAttempt>> {
    let MasterBuildContext {
        access,
        root,
        kind,
        inputs,
        recording_blocker,
        flat_star_masking,
        watch,
        rules,
    } = *context;
    // Reduce to the frames that can actually combine (one temperature, one
    // flat session). The master's content hash below covers exactly this
    // subset, so a subset change re-keys the cache.
    let frames = coherent_master_subset(kind, frames, rules);
    let frames = frames.as_slice();
    if frames.len() < MIN_MASTER_FRAMES {
        return Ok(None);
    }
    let bias_dependency = inputs.bias_dependency;
    let dark_dependency = inputs.dark_dependency;
    let flat_star_masking = kind == CalibrationKind::Flat && flat_star_masking;
    // The integrator's own stray-light screen is for darks the library has
    // not graded yet. Once every dark is graded or chosen, the grades have
    // kept the poor ones out, and the screen would only overrule a person
    // who chose to use one anyway. It leaves out what grading would mark
    // poor: a dark past the rig's stray-light limit, counted, as grading
    // counts it, in the quietest dark's pixel spread.
    let screen = match access.read_step(|conn| quality::index_of(conn, frames)) {
        Ok(index) => seiza_calibration::library::dark_level_screening(kind, frames, &index),
        Err(error) => {
            tracing::warn!("reading dark grades: {error:#}; screening every dark");
            matches!(kind, CalibrationKind::Dark | CalibrationKind::DarkFlat)
        }
    };
    let dark_level_screening = screen.then_some(rules.dark.level_excess.poor as f32);
    // Every input comes from one rig, so the first one's geometry is the
    // set's. A raw input of another size is left as it is by Seiza.
    let overscan = frames
        .iter()
        .find(|frame| frame.source_path.is_file())
        .and_then(|frame| overscan::geometry_for_path(&frame.source_path));
    let source_hash = source_set_hash(
        frames,
        bias_dependency,
        dark_dependency,
        flat_star_masking,
        dark_level_screening,
        overscan.as_ref(),
    );
    let master_uuid = stable_uuid(&format!("{}:{source_hash}", kind.as_str()));
    let path = root.join(format!("{}-{source_hash}.fits", kind.as_str()));
    // A flat set this build once judged unstable keeps its record as a memo
    // of that judgement, file gone. Serving the judgement spares reading
    // every flat again only to reach the same replacement.
    if kind == CalibrationKind::Flat
        && allow_memo
        && let Some(stability) = read_or_none(access, |conn| {
            recorded_flat_stability(conn, &path, frames, true)
        })
    {
        return Ok(Some(BuiltAttempt {
            master: BuiltMaster {
                path,
                master_uuid,
                skipped: Vec::new(),
                flat_star_masking: None,
                stability_note: None,
            },
            used: frames.to_vec(),
            stability: Some(stability),
            memo: true,
            staged: None,
        }));
    }
    if path.exists() {
        let expected_kind = match kind {
            CalibrationKind::Bias => "BIAS",
            CalibrationKind::Dark | CalibrationKind::DarkFlat => "DARK",
            CalibrationKind::Flat => "FLAT",
        };
        let recorded_version = access.read_step(|conn| recorded_cache_version(conn, &path))?;
        // The version is what makes the cache honest: a master written by an
        // older generation is not the artifact this build would produce from
        // the same sources, so it is a miss, not a hit. Files predating
        // metadata preservation sat in this cache validating as "nothing
        // recorded, nothing to check" for a week because reuse never asked.
        // The exception is a blocked recorder: it cannot rebuild, and an old
        // master under today's validation still beats no master at all.
        // A flat recorded before the flat-set check carries no judgement,
        // and one an older check judged carries one that no longer stands
        // (see [`FLAT_STABILITY_VERSION`]); either rebuilds once so the
        // check runs again, without disturbing the other kinds.
        let judged = kind != CalibrationKind::Flat
            || read_or_none(access, |conn| recorded_master_statistics(conn, &path)).is_some_and(
                |statistics| {
                    statistics["flat_stability"]["version"]
                        .as_u64()
                        .is_some_and(|version| version >= u64::from(FLAT_STABILITY_VERSION))
                },
            );
        let row_current = recorded_version == Some(i64::from(MASTER_CACHE_VERSION)) && judged;
        let file_valid = crate::image_io::open_linear_frame(&path)
            .and_then(|frame| frame.validate_master_kind(expected_kind))
            .is_ok();
        if recorded_version.is_some() && file_valid && (row_current || recording_blocker.is_some())
        {
            if !row_current {
                tracing::info!(
                    "serving generation-{} master {} without rebuilding: recording is blocked",
                    recorded_version.unwrap_or_default(),
                    path.display()
                );
            }
            let masking_statistics = if flat_star_masking {
                access
                    .read_step(|conn| cached_flat_masking_statistics(conn, &path))
                    .and_then(|statistics| {
                        let statistics = statistics
                            .context("cached star-masked flat is missing coverage statistics")?;
                        anyhow::ensure!(
                            statistics.options == seiza_stacking::FlatStarMaskingOptions::default()
                                && statistics.minimum_clean_samples
                                    >= statistics.options.minimum_clean_samples
                                && statistics.maximum_clean_samples
                                    >= statistics.minimum_clean_samples
                                && statistics.maximum_clean_samples <= frames.len(),
                            "cached star-masked flat has invalid coverage statistics"
                        );
                        Ok(Some(statistics))
                    })
            } else {
                Ok(None)
            };
            match masking_statistics {
                Ok(statistics) => {
                    note_master_used(&path);
                    let stability_note =
                        read_or_none(access, |conn| cached_stability_note(conn, &path));
                    // A kept-but-unstable flat must not pass as a sound
                    // fallback for another set: its record says how its
                    // frames disagreed, and that judgement stands.
                    let stability = read_or_none(access, |conn| {
                        recorded_flat_stability(conn, &path, frames, false)
                    });
                    return Ok(Some(BuiltAttempt {
                        master: BuiltMaster {
                            path,
                            master_uuid,
                            // A cached master is served without rebuilding, so there is
                            // no fresh refusal to report.
                            skipped: Vec::new(),
                            flat_star_masking: statistics,
                            stability_note,
                        },
                        used: frames.to_vec(),
                        stability,
                        memo: false,
                        staged: None,
                    }));
                }
                Err(error) => {
                    if let Some(blocker) = recording_blocker {
                        anyhow::bail!(
                            "{blocker}; cached flat coverage cannot be trusted: {error:#}"
                        );
                    }
                    tracing::warn!("rebuilding cached star-masked flat: {error:#}");
                }
            }
        }
        if let Some(blocker) = recording_blocker {
            anyhow::bail!(
                "{blocker}; no valid recorded cached {} master exists",
                kind.as_str()
            );
        }
        std::fs::remove_file(&path)
            .with_context(|| format!("removing stale master {}", path.display()))?;
    }
    if let Some(blocker) = recording_blocker {
        anyhow::bail!(
            "{blocker}; no recorded cached {} master exists",
            kind.as_str()
        );
    }
    let seiza_kind = match kind {
        CalibrationKind::Bias => seiza_stacking::MasterFrameKind::Bias,
        CalibrationKind::Dark | CalibrationKind::DarkFlat => seiza_stacking::MasterFrameKind::Dark,
        CalibrationKind::Flat => seiza_stacking::MasterFrameKind::Flat,
    };
    // Only a build needs its own copies of the bias and dark; the cache hit
    // above returned without touching them.
    let (cancel, progress) =
        watch.hooks(kind, frames.iter().find_map(|frame| frame.filter.clone()));
    let options = seiza_stacking::MasterBuildOptions {
        exposure_seconds: frames.first().and_then(|frame| frame.exposure_s),
        bias: inputs.bias.clone(),
        dark: inputs.dark.clone(),
        // A defective sensor pixel repeats in every flat, so across-frame
        // clipping keeps it and it would divide every light forever. The
        // flat's true response is smooth at pixel scale, so a spatial pass
        // is safe there. Darks and dark-flats must KEEP their hot pixels —
        // they are what subtracts them from the frames they calibrate.
        defect_suppression: (kind == CalibrationKind::Flat)
            .then(seiza_stacking::ImpulseFilterOptions::default),
        flat_star_masking: flat_star_masking.then(seiza_stacking::FlatStarMaskingOptions::default),
        dark_level_screening: dark_level_screening
            .map(|max_excess_sigma| seiza_stacking::DarkLevelScreening { max_excess_sigma }),
        overscan: overscan.clone(),
        cancel,
        progress,
        ..Default::default()
    };
    let paths = frames
        .iter()
        .map(|frame| frame.source_path.clone())
        .collect::<Vec<_>>();
    let frame =
        seiza_stacking::build_master_from_fits_with_scratch(&paths, seiza_kind, &options, root)
            .with_context(|| format!("building master {}", kind.as_str()))?;
    // The integrator's copies of the bias and dark go before the check
    // below takes its own: it calibrates each flat the way the integrator
    // did, and one full-frame copy at a time is enough.
    drop(options);
    let stability_calibration = (kind == CalibrationKind::Flat)
        .then(|| {
            seiza_stacking::CalibrationMasters::new(inputs.bias.clone(), inputs.dark.clone(), None)
        })
        .and_then(|masters| match masters {
            Ok(masters) => Some(masters),
            Err(error) => {
                tracing::warn!("flat-set stability check skipped: {error}");
                None
            }
        });
    tracing::info!(
        "master {} combined {} frame(s) with {} rejection: {} accepted, {} rejected samples, {} fallback pixels",
        kind.as_str(),
        frame.input_frames,
        frame.rejection_method.as_str(),
        frame.accepted_samples,
        frame.rejected_samples,
        frame.fallback_pixels,
    );
    if let Some(statistics) = &frame.flat_star_masking {
        tracing::info!(
            "master flat masked {} samples across {} pixels; retained coverage {}..{}, {} low-coverage samples",
            statistics.masked_samples,
            statistics.masked_pixels,
            statistics.minimum_clean_samples,
            statistics.maximum_clean_samples,
            statistics.low_coverage_samples,
        );
    }
    let skipped: Vec<(PathBuf, String)> = frame
        .skipped_inputs
        .iter()
        .map(|skipped| (skipped.path.clone(), skipped.reason.clone()))
        .collect();
    for (path, reason) in &skipped {
        tracing::warn!(
            "master {}: left out {} — {reason}",
            kind.as_str(),
            path.display()
        );
    }
    if frame.defect_pixels_replaced > 0 {
        tracing::info!(
            "master {} suppressed {} defective pixel(s)",
            kind.as_str(),
            frame.defect_pixels_replaced
        );
    }
    // The integrator reports each input it combined, in order: the frames
    // given less those it refused. Only those are the master's sources.
    let combined: Vec<CalibrationFrame> = frames
        .iter()
        .filter(|frame| !skipped.iter().any(|(path, _)| *path == frame.source_path))
        .cloned()
        .collect();
    let stability = (kind == CalibrationKind::Flat).then(|| {
        let mut stability = flat_set_stability(
            frames,
            &skipped,
            &frame.image,
            frame.bayer,
            stability_calibration.as_ref(),
        );
        // Line the judgement up with the frames combined.
        stability.disagreement = frames
            .iter()
            .zip(std::mem::take(&mut stability.disagreement))
            .filter(|(frame, _)| !skipped.iter().any(|(path, _)| *path == frame.source_path))
            .map(|(_, disagree)| disagree)
            .collect();
        tracing::info!(
            "master flat kept {} feature pixel(s); frames disagree at {:?} of them (drift from {})",
            stability.feature_pixels,
            stability.disagreement,
            stability.drift_threshold
        );
        #[cfg(test)]
        FLAT_STABILITY_CHECKED.lock().unwrap().push(path.clone());
        stability
    });
    // The file waits under a staging name and nothing is recorded until the
    // caller has judged the set: a second process on the same cache must
    // not take a master this build is about to set aside.
    let staged = path.with_extension(format!(
        "fits.tmp-{}-{}",
        std::process::id(),
        STAGED_MASTERS.fetch_add(1, Ordering::Relaxed)
    ));
    seiza_stacking::write_master_fits_f32(&staged, &frame)
        .with_context(|| format!("writing {}", staged.display()))?;
    let mut statistics = serde_json::json!({
        "rejection_method": frame.rejection_method.as_str(),
        "accepted_samples": frame.accepted_samples,
        "rejected_samples": frame.rejected_samples,
        "fallback_pixels": frame.fallback_pixels,
        "masked_samples": frame.masked_samples,
        "flat_star_masking": frame.flat_star_masking,
        "defect_pixels_replaced": frame.defect_pixels_replaced,
    });
    let named = combined.len() == frame.input_statistics.len();
    statistics["input_statistics"] = frame
        .input_statistics
        .iter()
        .enumerate()
        .map(|(index, input)| {
            let mut value = serde_json::json!({
                "accepted_samples": input.accepted_samples,
                "rejected_samples": input.rejected_samples,
                "masked_samples": input.masked_samples,
            });
            if named {
                value["frame_uuid"] = combined[index].frame_uuid.clone().into();
            }
            value
        })
        .collect::<Vec<_>>()
        .into();
    if matches!(kind, CalibrationKind::Bias | CalibrationKind::Dark) {
        // A short set puts its own read noise into every light it serves.
        statistics["thin"] = (frame.input_frames < THIN_MASTER_FRAMES).into();
        statistics["thin_below"] = THIN_MASTER_FRAMES.into();
    }
    if kind == CalibrationKind::Flat
        && let Some(verdict) =
            read_or_none(access, |conn| quality::flat_set_verdict(conn, &combined))
    {
        statistics["frame_quality"] = verdict;
    }
    Ok(Some(BuiltAttempt {
        master: BuiltMaster {
            path,
            master_uuid,
            skipped,
            flat_star_masking: frame.flat_star_masking,
            stability_note: None,
        },
        used: combined,
        stability,
        memo: false,
        staged: Some(StagedMaster {
            file: staged,
            source_hash,
            exposure_seconds: frame.exposure_seconds,
            statistics,
        }),
    }))
}

/// Distinguishes the staging files of one process's concurrent builds.
static STAGED_MASTERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Master paths whose flat set was checked, so a test can tell a memo hit
/// from a rebuild.
#[cfg(test)]
static FLAT_STABILITY_CHECKED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Build one master from nearest-first candidates.
///
/// Bias and dark masters build once. A flat master is also checked against
/// the frames that fed it: dew or frost drying off the sensor window while
/// the flats ran leaves spots that fade frame by frame, the across-frame
/// median keeps a middling copy of each spot, and every light divided by that
/// master gets a bright bead wherever the sky is bright. When a minority of
/// frames disagree with the master about such features, the master rebuilds
/// without them; when the set as a whole disagrees, the next set takes its
/// place; when there is no next set the master stays and the card says so.
/// Nothing is published until the judgement is made.
pub(super) fn build_master(
    context: &MasterBuildContext<'_, '_>,
    frames: &[CalibrationFrame],
    cancel: Option<&AtomicBool>,
    held_back: &[String],
) -> Result<Option<BuiltMaster>> {
    let kind = context.kind;
    let build = |candidates: &[CalibrationFrame], allow_memo: bool| {
        build_master_once(context, candidates, allow_memo)
    };
    if kind != CalibrationKind::Flat {
        return build(frames, false)?
            .map(|attempt| publish_master(context, attempt, None))
            .transpose();
    }
    // A retry that fails must not fail the build: the first master exists
    // and is the honest fallback, named as such below.
    let retry = |candidates: &[CalibrationFrame]| match build(candidates, true) {
        Ok(attempt) => attempt,
        Err(error) => {
            tracing::warn!("flat master retry failed; keeping the first build: {error:#}");
            None
        }
    };
    let Some(first) = build(frames, true)? else {
        return Ok(None);
    };
    // Seiza decides what the set's stability calls for: leave a minority of
    // drifting frames out, take the next session, or keep the first set
    // with a note. This builds, stages and publishes what it asks for. The
    // next set never comes from the far side of a measured change
    // (`held_back`).
    let mut retry_plan = match FlatRetry::new(
        first.flat_attempt(),
        frames,
        held_back,
        context.rules,
        FlatRetryPolicy::default(),
    ) {
        Ok(plan) => plan,
        Err(error) => {
            tracing::warn!("judging the flat set: {error:#}; keeping the first build");
            return publish_master(context, first, None).map(Some);
        }
    };
    let mut trimmed: Option<BuiltAttempt> = None;
    let mut alternate: Option<BuiltAttempt> = None;
    loop {
        let step = retry_plan.next();
        // An attempt the decision does not publish is set aside before the
        // next one builds.
        if step.action != FlatRetryAction::PublishTrimmed {
            trimmed
                .take()
                .into_iter()
                .for_each(|t| set_aside_master(context, t));
        }
        if step.action != FlatRetryAction::PublishAlternate {
            alternate
                .take()
                .into_iter()
                .for_each(|a| set_aside_master(context, a));
        }
        match step.action {
            FlatRetryAction::TryTrimmed | FlatRetryAction::TryAlternate => {
                if let Err(stop) = stop_requested(cancel) {
                    discard_attempt(first);
                    return Err(stop);
                }
                let inputs: Vec<CalibrationFrame> =
                    step.frames(frames).into_iter().cloned().collect();
                let built = retry(&inputs);
                // A stop that lands inside the retry ends the build with no
                // verdict: neither master is published or remembered.
                if let Err(stop) = stop_requested(cancel) {
                    built.into_iter().for_each(discard_attempt);
                    discard_attempt(first);
                    return Err(stop);
                }
                let outcome = built.as_ref().map(BuiltAttempt::flat_attempt);
                let recorded = if step.action == FlatRetryAction::TryTrimmed {
                    trimmed = built;
                    retry_plan.trimmed(outcome)
                } else {
                    alternate = built;
                    retry_plan.alternate(outcome)
                };
                if let Err(error) = recorded {
                    tracing::warn!("judging the flat retry: {error:#}; keeping the first build");
                    trimmed
                        .take()
                        .into_iter()
                        .for_each(|t| set_aside_master(context, t));
                    alternate
                        .take()
                        .into_iter()
                        .for_each(|a| set_aside_master(context, a));
                    return publish_master(context, first, None).map(Some);
                }
            }
            FlatRetryAction::PublishTrimmed | FlatRetryAction::PublishAlternate => {
                let chosen = if step.action == FlatRetryAction::PublishTrimmed {
                    trimmed.take()
                } else {
                    alternate.take()
                }
                .expect("the retry decided on the build it was given");
                set_aside_master(context, first);
                return publish_master(context, chosen, step.note).map(Some);
            }
            FlatRetryAction::PublishFirst => {
                // Nothing better: the first master serves. A memo has no
                // file, so the set builds again for real.
                let first = if first.memo {
                    stop_requested(cancel)?;
                    match build(frames, false)? {
                        Some(rebuilt) => rebuilt,
                        None => return Ok(None),
                    }
                } else {
                    first
                };
                return publish_master(context, first, step.note).map(Some);
            }
            FlatRetryAction::Withhold => {
                if let Some(note) = &step.note {
                    tracing::warn!("flat master withheld: {note}");
                }
                set_aside_master(context, first);
                return Ok(None);
            }
        }
    }
}

/// Make a built master real: move its staged file into place and record it,
/// with the judgement and any note. A cache hit or memo is already real and
/// only takes the note.
fn publish_master(
    context: &MasterBuildContext<'_, '_>,
    attempt: BuiltAttempt,
    note: Option<String>,
) -> Result<BuiltMaster> {
    let BuiltAttempt {
        mut master,
        used,
        stability,
        staged,
        ..
    } = attempt;
    if let Some(note) = &note {
        tracing::warn!("master flat {}: {note}", master.label());
    }
    if let Some(staged) = staged {
        std::fs::rename(&staged.file, &master.path)
            .with_context(|| format!("publishing {}", master.path.display()))?;
        let mut statistics = staged.statistics;
        if let Some(stability) = &stability {
            statistics["flat_stability"] =
                flat_stability_json(stability, &used, false, note.as_deref());
        }
        context.access.write_step(|conn| {
            record_master(
                conn,
                context.kind,
                &used,
                &staged.source_hash,
                &master.path,
                RecordedMaster {
                    exposure_seconds: staged.exposure_seconds,
                    statistics,
                },
                MasterInputs {
                    bias: None,
                    dark: None,
                    bias_dependency: context.inputs.bias_dependency,
                    dark_dependency: context.inputs.dark_dependency,
                },
            )
        })?;
    } else if let Some(note) = &note {
        let patched = context.access.write_step(|conn| {
            patch_flat_stability(conn, &master.master_uuid, |stability| {
                stability["note"] = serde_json::Value::String(note.clone());
            });
            Ok(())
        });
        if let Err(error) = patched {
            tracing::warn!("could not record the flat stability note: {error:#}");
        }
    }
    master.stability_note = note;
    Ok(master)
}

/// Drop a master this build made and judged against: its staged file goes,
/// and its record stays as a memo of the judgement so the next selection of
/// the same frames reaches the replacement without reading a flat. A cache
/// hit or memo belongs to another selection and is left alone.
/// Drop an attempt a stop cut off before any verdict: its staged file goes
/// and nothing is recorded.
fn discard_attempt(attempt: BuiltAttempt) {
    if let Some(staged) = attempt.staged
        && let Err(error) = std::fs::remove_file(&staged.file)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            "could not remove stopped master {}: {error}",
            staged.file.display()
        );
    }
}

fn set_aside_master(context: &MasterBuildContext<'_, '_>, attempt: BuiltAttempt) {
    let BuiltAttempt {
        master,
        used,
        stability,
        staged,
        ..
    } = attempt;
    let Some(staged) = staged else {
        return;
    };
    if let Err(error) = std::fs::remove_file(&staged.file)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            "could not remove set-aside master {}: {error}",
            staged.file.display()
        );
    }
    let Some(stability) = stability else {
        return;
    };
    let mut statistics = staged.statistics;
    statistics["flat_stability"] = flat_stability_json(&stability, &used, true, None);
    if let Err(error) = context.access.write_step(|conn| {
        record_master(
            conn,
            context.kind,
            &used,
            &staged.source_hash,
            &master.path,
            RecordedMaster {
                exposure_seconds: staged.exposure_seconds,
                statistics,
            },
            MasterInputs {
                bias: None,
                dark: None,
                bias_dependency: context.inputs.bias_dependency,
                dark_dependency: context.inputs.dark_dependency,
            },
        )
    }) {
        tracing::warn!("could not record the flat-set judgement: {error:#}");
    }
}

/// The judgement as recorded with a master, keyed by frame so a later
/// selection lines it up by identity rather than by position.
fn flat_stability_json(
    stability: &FlatSetStability,
    used: &[CalibrationFrame],
    superseded: bool,
    note: Option<&str>,
) -> serde_json::Value {
    let mut value = serde_json::json!({
        "version": FLAT_STABILITY_VERSION,
        "feature_pixels": stability.feature_pixels,
        "drift_threshold": stability.drift_threshold,
        "frames": used.iter().map(|frame| frame.frame_uuid.as_str()).collect::<Vec<_>>(),
        "disagreement": stability.disagreement,
    });
    if superseded {
        value["superseded"] = serde_json::Value::Bool(true);
    }
    if let Some(note) = note {
        value["note"] = serde_json::Value::String(note.to_string());
    }
    value
}

/// Add one more sentence to the applied-calibration warning.
/// Frames a master was built without, for the stack's calibration note.
pub(super) struct SetAside {
    pub(super) kind: CalibrationKind,
    pub(super) count: usize,
    pub(super) example: String,
    pub(super) why: SetAsideWhy,
}

/// Why frames were left out of a master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetAsideWhy {
    /// The library keeps them out: graded poor, kept out by hand, or marked
    /// for stray light before grading.
    KeptOut,
    /// The integrator's own dark-level screen found stray light in a dark
    /// the library had not graded yet.
    StrayLight,
    /// The integrator would not combine them with the rest.
    Incompatible,
}

pub(super) fn append_warning(warning: &mut Option<String>, note: impl Into<String>) {
    let note = note.into();
    *warning = Some(match warning.take() {
        Some(previous) => format!("{previous}. {note}"),
        None => note,
    });
}

/// A quick read whose answer may be missing; a failed step reads as
/// missing too.
fn read_or_none<T>(
    access: &dyn CatalogAccess,
    read: impl Fn(&Connection) -> Option<T>,
) -> Option<T> {
    access.read_step(|conn| Ok(read(conn))).ok().flatten()
}

/// The cache version recorded with the master at `path`, if any.
fn recorded_cache_version(conn: &Connection, path: &Path) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT cache_version FROM psf_guard_calibration_master WHERE cache_path = ?1",
            [path.to_string_lossy().as_ref()],
            |row| row.get(0),
        )
        .optional()?)
}

/// Edit the `flat_stability` object in a recorded master's statistics. A
/// master without a record (recording blocked) is left alone.
fn patch_flat_stability(
    conn: &Connection,
    master_uuid: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) {
    let recorded: Option<String> = conn
        .query_row(
            "SELECT statistics_json FROM psf_guard_calibration_master WHERE master_uuid = ?1",
            [master_uuid],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(recorded) = recorded else {
        return;
    };
    let mut statistics: serde_json::Value =
        serde_json::from_str(&recorded).unwrap_or(serde_json::Value::Null);
    if !statistics.is_object() {
        statistics = serde_json::json!({});
    }
    if !statistics["flat_stability"].is_object() {
        statistics["flat_stability"] = serde_json::json!({});
    }
    edit(&mut statistics["flat_stability"]);
    if let Err(error) = conn.execute(
        "UPDATE psf_guard_calibration_master SET statistics_json = ?1 WHERE master_uuid = ?2",
        params![statistics.to_string(), master_uuid],
    ) {
        tracing::warn!("could not record the flat stability judgement: {error}");
    }
}

/// The statistics recorded with the master at `path` by this generation of
/// the cache, if any.
fn recorded_master_statistics(conn: &Connection, path: &Path) -> Option<serde_json::Value> {
    let recorded: String = conn
        .query_row(
            "SELECT statistics_json FROM psf_guard_calibration_master
             WHERE cache_path = ?1 AND cache_version = ?2",
            params![path.to_string_lossy().as_ref(), MASTER_CACHE_VERSION],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()?;
    serde_json::from_str(&recorded).ok()
}

/// The stability note recorded with a cached master, if it has one.
fn cached_stability_note(conn: &Connection, path: &Path) -> Option<String> {
    let statistics = recorded_master_statistics(conn, path)?;
    let stability = &statistics["flat_stability"];
    // An older check's note, such as stars taken for dew, no longer stands.
    if stability["version"].as_u64().unwrap_or(1) < u64::from(FLAT_STABILITY_VERSION) {
        return None;
    }
    stability["note"].as_str().map(str::to_string)
}

/// The flat-set judgement recorded with the master at `path`, lined up with
/// `frames` by identity; a frame the record never judged counts as agreeing.
/// With `superseded_only`, only a memo of a set this build once set aside.
fn recorded_flat_stability(
    conn: &Connection,
    path: &Path,
    frames: &[CalibrationFrame],
    superseded_only: bool,
) -> Option<FlatSetStability> {
    let statistics = recorded_master_statistics(conn, path)?;
    let stability = &statistics["flat_stability"];
    if superseded_only && stability["superseded"] != serde_json::Value::Bool(true) {
        return None;
    }
    // A judgement an older check made, such as one that took stars for
    // dew, is made again.
    if stability["version"].as_u64().unwrap_or(1) < u64::from(FLAT_STABILITY_VERSION) {
        return None;
    }
    let by_frame: HashMap<&str, usize> = stability["frames"]
        .as_array()?
        .iter()
        .zip(stability["disagreement"].as_array()?)
        .map(|(uuid, count)| Some((uuid.as_str()?, count.as_u64()? as usize)))
        .collect::<Option<_>>()?;
    Some(FlatSetStability {
        algorithm_version: FLAT_STABILITY_VERSION,
        errors: Vec::new(),
        feature_pixels: stability["feature_pixels"].as_u64()? as usize,
        drift_threshold: stability["drift_threshold"].as_u64()? as usize,
        disagreement: frames
            .iter()
            .map(|frame| {
                by_frame
                    .get(frame.frame_uuid.as_str())
                    .copied()
                    .unwrap_or(0)
            })
            .collect(),
    })
}

/// How the frames of one flat set agree about the features their master
/// kept: Seiza's dip-only check, which reads each frame as this server reads
/// it, on the 16-bit scale.
use seiza_stacking::{FlatSetStability, FLAT_STABILITY_VERSION};
fn flat_set_stability(
    frames: &[CalibrationFrame],
    skipped: &[(PathBuf, String)],
    master: &seiza_stacking::LinearImage,
    bayer: Option<seiza_stacking::BayerLayout>,
    calibration: Option<&seiza_stacking::CalibrationMasters>,
) -> FlatSetStability {
    let inputs: Vec<_> = frames
        .iter()
        .map(|frame| seiza_stacking::FlatStabilityInput {
            path: frame.source_path.clone(),
            exposure_seconds: frame.exposure_s,
            skipped: skipped.iter().any(|(path, _)| path == &frame.source_path),
        })
        .collect();
    // Each flat is trimmed and levelled as the master's inputs were.
    let overscan = frames
        .iter()
        .find(|frame| frame.source_path.is_file())
        .and_then(|frame| overscan::geometry_for_path(&frame.source_path));
    let result = seiza_stacking::measure_flat_stability_with_overscan(
        &inputs,
        master,
        bayer,
        calibration,
        Some(65_535.0),
        overscan.as_ref(),
    );
    for (index, error) in &result.errors {
        tracing::warn!(
            "flat-set check could not use {}: {error}",
            frames[*index].source_path.display()
        );
    }
    result
}

fn cached_flat_masking_statistics(
    conn: &Connection,
    path: &Path,
) -> Result<Option<seiza_stacking::FlatStarMaskingStatistics>> {
    let statistics: String = conn.query_row(
        "SELECT statistics_json FROM psf_guard_calibration_master WHERE cache_path = ?1",
        [path.to_string_lossy().as_ref()],
        |row| row.get(0),
    )?;
    let statistics: serde_json::Value =
        serde_json::from_str(&statistics).context("reading cached master statistics")?;
    statistics
        .get("flat_star_masking")
        .filter(|value| !value.is_null())
        .map(|value| {
            serde_json::from_value(value.clone()).context("reading cached flat mask coverage")
        })
        .transpose()
}

#[cfg(test)]
mod tests;
