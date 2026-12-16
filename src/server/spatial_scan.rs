//! Server-side spatial-metrics scanning.
//!
//! Computes the grid-based occlusion metrics from `spatial_analysis` for the
//! FITS files behind a target's acquired images, as a background task with
//! pollable progress (same pattern as the file-cache refresh). Results are
//! held in memory per `DatabaseContext` and persisted as JSON in the per-DB
//! cache directory, so a scan survives server restarts and the sequence
//! analysis endpoint can merge the metrics without recomputing.
//!
//! Star detection on a full-frame image takes seconds, which is why this is
//! a scan-once-then-cache design rather than compute-on-request.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use seiza_stretch::stretch_u16_to_u16;
use serde::{Deserialize, Serialize};

use crate::image_analysis::FitsImage;
use crate::photometry::{CatalogStar, FrameCatalog};
use crate::spatial_analysis::{compute_spatial_metrics, PixelCalibration, SpatialAnalysisConfig};
use crate::star_detection::{DetectionSettings, FrameFacts, FwhmEvidence};
use seiza_stars::nina_star_detection::detect_stars_with_original;

/// Persisted per-image spatial metrics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSpatialMetrics {
    pub image_id: i32,
    /// Basename of the FITS file the metrics were computed from; a changed
    /// filename invalidates the entry.
    pub filename: String,
    /// Durable upload revision, when this row is backed by remote-image
    /// provenance. Callers compare it with the live mapping before using the
    /// cached evidence.
    #[serde(default)]
    pub source_revision: Option<String>,
    /// Detector used for scheduler-compatible star count and HFR values.
    #[serde(default)]
    pub detector: String,
    /// Bump when detector inputs or measurement rules change.
    #[serde(default)]
    pub detector_version: u32,
    /// The star detection the frame was measured with, resolved from its
    /// rig's settings. The measurement is current only while the settings
    /// resolved now are the same. Absent on entries from before per-rig
    /// detection, which a scan measures again.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::star_detection::deserialize_stored"
    )]
    pub detection: Option<DetectionSettings>,
    /// What the measured file's header said about its rig, so `detection`
    /// can be resolved again without reading the file.
    #[serde(default)]
    pub frame: FrameFacts,
    pub star_count: usize,
    pub avg_hfr: f64,
    pub dead_cell_fraction: Option<f64>,
    pub star_uniformity: Option<f64>,
    pub bg_cell_spread: f64,
    pub bg_cell_max_dev: f64,
    pub median_adu: f64,
    /// Robust sky noise in ADU: the frame's normal-equivalent median absolute
    /// deviation. Absent on entries computed before it was kept; a re-scan
    /// fills it.
    #[serde(default)]
    pub sky_noise_adu: Option<f64>,
    /// Photometric zero point from the frame's fresh plate solve and its
    /// aperture-measured stars. Filled after the astrometry stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zero_point: Option<crate::zero_point::ZeroPoint>,
    /// [`crate::zero_point::ZERO_POINT_ALGORITHM_VERSION`] of the last
    /// attempt, successful or not, so a frame that cannot be measured is not
    /// queued again by every scan. Zero before any attempt.
    #[serde(default)]
    pub zero_point_version: u32,
    /// Epoch seconds when computed.
    pub computed_at: i64,
    /// Brightest detected stars (positions + ADU flux) for cross-frame
    /// photometry. Empty on entries computed before photometric screening
    /// existed; a re-scan fills them.
    #[serde(default)]
    pub catalog: FrameCatalog,
    /// Star counts per cell at the configured grid (row-major).
    #[serde(default)]
    pub star_cell_counts: Vec<f64>,
    /// Dead-cell evidence expanded to the configured grid for overlays.
    #[serde(default)]
    pub star_dead_cells: Vec<bool>,
    /// Background medians per cell in ADU (row-major).
    #[serde(default)]
    pub bg_cell_medians: Vec<f64>,
    #[serde(default)]
    pub grid_cols: usize,
    #[serde(default)]
    pub grid_rows: usize,
    #[serde(default)]
    pub width: usize,
    #[serde(default)]
    pub height: usize,
    /// Exposure seconds from the FITS header (photometry groups by exposure).
    #[serde(default)]
    pub exposure_s: Option<f64>,
    /// Static within-frame glow (max positive robust-plane residual as a
    /// fraction of sky).
    #[serde(default)]
    pub bg_glow_max: f64,
    /// Grid cells that contributed to `bg_glow_max`. Older cache entries do
    /// not contain this field; a later quality scan fills it.
    #[serde(default)]
    pub bg_glow_cells: Vec<bool>,
}

/// Stars kept per stored catalog: matching quality saturates well below full
/// catalog size, and this keeps spatial_metrics.json compact.
pub const STORED_CATALOG_STARS: usize = 300;

/// Detected stars whose raw peak reaches this fraction of the frame's
/// brightest pixel are treated as saturated: a clipped core loses light, and
/// how much it loses grows with the seeing.
const SATURATION_FRACTION: f64 = 0.8;
/// Brightest unsaturated stars measured per frame for photometry.
const PHOTOMETRY_STARS: usize = 80;
/// Aperture radius and sky annulus, in multiples of the frame's HFR. Five
/// HFR holds nearly all of a star's light whatever the seeing; a fixed-shape
/// PSF fit did not (on NGC 7023 frames a β = 4 Moffat caught 7% less than
/// the aperture on sharp stars and 5% more on soft ones).
const APERTURE_HFR: f64 = 5.0;
const ANNULUS_INNER_HFR: f64 = 6.0;
const ANNULUS_OUTER_HFR: f64 = 8.0;
/// Edge of the central square the sky noise is measured in. Pixel noise
/// varies little across a frame, and a crop keeps the scan's memory flat.
const NOISE_CROP_PX: usize = 1024;

impl StoredSpatialMetrics {
    /// Stars with an aperture flux, for zero-point matching.
    pub fn measured_stars(&self) -> Vec<crate::zero_point::MeasuredStar> {
        self.catalog
            .stars
            .iter()
            .filter_map(|star| {
                star.aperture_flux
                    .map(|flux_adu| crate::zero_point::MeasuredStar {
                        x: star.x,
                        y: star.y,
                        flux_adu,
                    })
            })
            .collect()
    }

    /// The frame's signal-to-noise ratio for a star of zero magnitude: the
    /// ADU per second its zero point promises, over the sky noise.
    ///
    /// Clouds, haze and dew lower the zero point; a brighter sky raises the
    /// noise. Both come from this frame alone, so frames from different
    /// nights and sides of a meridian flip compare directly. Scoring compares
    /// it only between frames of the same exposure and settings. `None`
    /// without a zero point or a measured noise.
    pub fn signal_to_noise(&self) -> Option<f64> {
        let zero_point = self.zero_point?;
        let noise = self
            .sky_noise_adu
            .filter(|noise| noise.is_finite() && *noise > 0.0)?;
        Some(10_f64.powf(0.4 * zero_point.magnitude) / noise)
    }
}

/// The Target Scheduler database records star count and HFR from N.I.N.A.'s
/// fast detector. Rescans must use the same detector family so sequence
/// baselines do not mix incompatible measurements.
pub const QUALITY_DETECTOR: &str = "nina_fast";
/// Recorded when N.I.N.A. Fast found no stars and HocusFocus found some:
/// the frame's count and HFR are HocusFocus's, on its scale, not Fast's.
/// The frame still scores on them, and reads as poor, rather than having
/// its stars go unmeasured.
pub const FALLBACK_DETECTOR: &str = "hocusfocus";
/// Recorded when the rig's star detection setting chose Hocus Focus: the
/// rig's N.I.N.A. measured with it, so its count and HFR are on the scale
/// the catalog records, and score in full. Not to be confused with
/// [`FALLBACK_DETECTOR`], whose HFR is only shown.
pub const PRIMARY_HOCUS_FOCUS_DETECTOR: &str = "hocusfocus_primary";
/// Bump when any cached pixel-quality input or measurement rule changes.
/// 2: N.I.N.A.'s detector follows each rig's sensitivity, noise reduction
/// and release, and Hocus Focus measures as Hocus Focus 3 and 4 do.
pub const QUALITY_DETECTOR_VERSION: u32 = 2;

/// Progress of the (singleton per-DB) spatial scan.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SpatialScanProgress {
    pub running: bool,
    /// `spatial`, `astrometry`, or `complete`.
    pub stage: String,
    pub target_id: Option<i32>,
    pub filter_name: Option<String>,
    pub total: usize,
    pub processed: usize,
    /// Images skipped because a cached entry already existed.
    pub skipped_cached: usize,
    #[serde(default)]
    pub spatial_processed: usize,
    #[serde(default)]
    pub astrometry_processed: usize,
    #[serde(default)]
    pub solved: usize,
    #[serde(default)]
    pub solve_failed: usize,
    #[serde(default)]
    pub operational_errors: usize,
    /// Images whose FITS file could not be found or read.
    pub errors: usize,
    pub current_file: Option<String>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub last_error: Option<String>,
    /// Started by background work (a database-wide analysis or new frames),
    /// not by a person; it steps aside while interactive work runs.
    #[serde(default)]
    pub automatic: bool,
    /// What an automatic scan waits for while it steps aside, such as
    /// `a stack build`; `None` while it runs.
    #[serde(default)]
    pub waiting_for: Option<String>,
}

/// In-memory store + scan state for one database. Held on `DatabaseContext`.
#[derive(Debug, Default)]
pub struct SpatialMetricsStore {
    pub metrics: HashMap<i32, StoredSpatialMetrics>,
    pub progress: SpatialScanProgress,
    loaded_from_disk: bool,
    /// Incremented when the source behind one scheduler row changes. A scan
    /// that began before an upload remap may finish, but cannot publish
    /// measurements from the old pixels afterward.
    source_generations: HashMap<i32, u64>,
}

/// One unit of scan work, resolved from the DB before the blocking task runs.
#[derive(Debug, Clone)]
pub struct ScanWorkItem {
    pub image_id: i32,
    pub filename: String,
    pub fits_path: PathBuf,
    pub source_generation: u64,
    pub source_revision: Option<String>,
    /// The catalog's own light, whose header gives the rig and N.I.N.A.
    /// release the star detection is resolved from: `fits_path` itself,
    /// unless that is a calibrated copy. `None` when the light has no
    /// original on disk; a copy's software and rig keys are never read.
    pub light_path: Option<PathBuf>,
    /// The catalog row's N.I.N.A. profile and capture time.
    pub profile_id: Option<String>,
    pub captured_at: Option<i64>,
    /// What the catalog row's FWHM says.
    pub fwhm: FwhmEvidence,
}

impl ScanWorkItem {
    /// An item for `image`'s pixels at `fits_path`, with the light whose
    /// header resolves its star detection.
    pub fn new(
        image: &crate::models::AcquiredImage,
        filename: String,
        fits_path: PathBuf,
        light_path: Option<PathBuf>,
        source_generation: u64,
        source_revision: Option<String>,
    ) -> Self {
        Self {
            image_id: image.id,
            filename,
            fits_path,
            source_generation,
            source_revision,
            light_path,
            profile_id: image.profile_id.clone(),
            captured_at: image.acquired_date,
            fwhm: FwhmEvidence::of_metadata(&image.metadata),
        }
    }

    /// How to measure the item's stars with the settings in force, the
    /// facts it was resolved from, the image scale, and the exposure. One
    /// header read: the light's, or the copy's for the scale and exposure
    /// alone when there is no light.
    fn detection(&self) -> (DetectionSettings, FrameFacts, Option<f64>, Option<f64>) {
        use crate::commands::import::headers::read_frame_meta;
        let light = self.light_path.as_deref().map(read_frame_meta);
        let facts = FrameFacts::of_frame(
            light.as_ref().unwrap_or(&Default::default()),
            self.profile_id.as_deref(),
            self.captured_at,
        );
        let measured = match (&light, self.light_path.as_deref()) {
            (Some(meta), Some(path)) if path == self.fits_path => meta.clone(),
            _ => read_frame_meta(&self.fits_path),
        };
        let detection = crate::star_detection::current().resolve(&facts, self.fwhm);
        let scale = light
            .as_ref()
            .and_then(|meta| meta.image_scale_arcsec)
            .or(measured.image_scale_arcsec);
        (detection, facts, scale, measured.exposure_s)
    }
}

const PERSIST_FILENAME: &str = "spatial_metrics.json";
/// Persist every N processed frames so a crash loses little work.
const PERSIST_EVERY: usize = 5;

fn persist_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join(PERSIST_FILENAME)
}

/// Load persisted metrics from the per-DB cache dir (idempotent).
pub fn ensure_loaded(store: &RwLock<SpatialMetricsStore>, cache_dir: &Path) {
    {
        let s = store.read().unwrap();
        if s.loaded_from_disk {
            return;
        }
    }
    let mut s = store.write().unwrap();
    if s.loaded_from_disk {
        return;
    }
    s.loaded_from_disk = true;

    let path = persist_path(cache_dir);
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return;
    };
    match serde_json::from_str::<Vec<StoredSpatialMetrics>>(&contents) {
        Ok(entries) => {
            tracing::info!(
                "Loaded {} spatial metric entries from {}",
                entries.len(),
                path.display()
            );
            s.metrics = entries.into_iter().map(|e| (e.image_id, e)).collect();
        }
        Err(e) => {
            tracing::warn!(
                "Ignoring unreadable spatial metrics file {}: {}",
                path.display(),
                e
            );
        }
    }
}

fn persist(store: &RwLock<SpatialMetricsStore>, cache_dir: &Path) {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Unique temp file per call: two scan workers can persist concurrently,
    // and a shared temp path would let one rename publish the other's
    // partially written file. Renames of distinct complete files are atomic;
    // last writer wins.
    static PERSIST_SEQ: AtomicU64 = AtomicU64::new(0);

    let entries: Vec<StoredSpatialMetrics> = {
        let s = store.read().unwrap();
        s.metrics.values().cloned().collect()
    };
    let path = persist_path(cache_dir);
    let tmp = path.with_extension(format!(
        "json.tmp.{}.{}",
        std::process::id(),
        PERSIST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let json = match serde_json::to_string(&entries) {
        Ok(j) => j,
        Err(e) => {
            tracing::error!("Failed to serialize spatial metrics: {}", e);
            return;
        }
    };
    if let Err(e) = std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &path)) {
        tracing::error!(
            "Failed to persist spatial metrics to {}: {}",
            path.display(),
            e
        );
        let _ = std::fs::remove_file(&tmp);
    }
}

pub fn source_generation(store: &RwLock<SpatialMetricsStore>, image_id: i32) -> u64 {
    store
        .read()
        .unwrap()
        .source_generations
        .get(&image_id)
        .copied()
        .unwrap_or(0)
}

/// Forget pixel evidence for a row whose durable upload source changed and
/// invalidate any scan work that resolved the old source before the remap.
pub fn invalidate_image_source(
    store: &RwLock<SpatialMetricsStore>,
    cache_dir: &Path,
    image_id: i32,
) -> bool {
    ensure_loaded(store, cache_dir);
    {
        let mut state = store.write().unwrap();
        let generation = state.source_generations.entry(image_id).or_default();
        *generation = generation.wrapping_add(1);
        state.metrics.remove(&image_id).is_some()
    }
}

fn record_scan_entry_if_current(
    store: &RwLock<SpatialMetricsStore>,
    item: &ScanWorkItem,
    entry: StoredSpatialMetrics,
) -> bool {
    let mut state = store.write().unwrap();
    let current = state
        .source_generations
        .get(&item.image_id)
        .copied()
        .unwrap_or(0);
    if current != item.source_generation {
        return false;
    }
    state.metrics.insert(item.image_id, entry);
    true
}

/// The stage of a queued scan whose frames the runner has not gathered yet.
pub const STAGE_PREPARING: &str = "preparing";

/// Show a queued scan of `target_id` as preparing, so a page that polls the
/// progress follows it from the request on. Leaves a scan that runs alone.
pub fn mark_preparing(
    store: &RwLock<SpatialMetricsStore>,
    target_id: i32,
    filter_name: Option<String>,
    automatic: bool,
) {
    let mut s = store.write().unwrap();
    if !s.progress.running {
        preparing(&mut s, target_id, filter_name, automatic);
    }
}

/// Show the scan of a target as running and preparing, whatever the store
/// showed: the runner took it from the queue and gathers its frames now.
pub fn begin_preparing(
    store: &RwLock<SpatialMetricsStore>,
    target_id: i32,
    filter_name: Option<String>,
    automatic: bool,
) {
    preparing(
        &mut store.write().unwrap(),
        target_id,
        filter_name,
        automatic,
    );
}

fn preparing(
    s: &mut SpatialMetricsStore,
    target_id: i32,
    filter_name: Option<String>,
    automatic: bool,
) {
    s.progress = SpatialScanProgress {
        running: true,
        stage: STAGE_PREPARING.to_string(),
        target_id: Some(target_id),
        filter_name,
        started_at: Some(chrono::Utc::now().timestamp()),
        automatic,
        ..Default::default()
    };
}

/// Mark a scan as started. The quality scan runner runs one scan per
/// database at a time, so this replaces a preparing scan's progress.
pub fn begin_scan(
    store: &RwLock<SpatialMetricsStore>,
    target_id: i32,
    filter_name: Option<String>,
    total: usize,
    skipped_cached: usize,
    automatic: bool,
) {
    let mut s = store.write().unwrap();
    s.progress = SpatialScanProgress {
        running: true,
        stage: "spatial".to_string(),
        target_id: Some(target_id),
        filter_name,
        total,
        skipped_cached,
        started_at: Some(chrono::Utc::now().timestamp()),
        automatic,
        ..Default::default()
    };
}

/// A preparing scan found nothing to compute: mark it finished. A scan in
/// any other stage is left alone.
pub fn end_preparing(store: &RwLock<SpatialMetricsStore>) {
    let preparing = {
        let s = store.read().unwrap();
        s.progress.running && s.progress.stage == STAGE_PREPARING
    };
    if preparing {
        finalize_scan(store);
    }
}

/// Say what a running automatic scan waits for, or `None` once it goes on.
pub fn set_waiting_for(store: &RwLock<SpatialMetricsStore>, waiting_for: Option<&str>) {
    let mut s = store.write().unwrap();
    if s.progress.running {
        s.progress.waiting_for = waiting_for.map(str::to_string);
    }
}

/// Run the scan synchronously (call from `spawn_blocking`). `work` must only
/// contain images that actually need computing. `workers` is the desired
/// concurrency (see `concurrency::plan_workers`), clamped here to the
/// amount of work. Detection is CPU-bound at several seconds per full-frame
/// image, so each worker roughly adds one frame's worth of throughput.
/// `wait_for_turn` runs before each frame and returns false when the scan
/// should stop; what was measured until then is still saved.
pub fn run_scan(
    store: &RwLock<SpatialMetricsStore>,
    cache_dir: &Path,
    work: &[ScanWorkItem],
    workers: usize,
    wait_for_turn: &(dyn Fn() -> bool + Sync),
) {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let spatial_config = SpatialAnalysisConfig::default();
    let since_persist = AtomicUsize::new(0);

    // A pool sized by the caller's worker budget, which the detectors' own
    // rayon work shares.
    crate::concurrency::parallel_in_pool(work.len(), workers, |i| {
        if !wait_for_turn() {
            return;
        }
        let item = &work[i];
        {
            let mut s = store.write().unwrap();
            s.progress.current_file = Some(item.filename.clone());
        }

        // A panic here (malformed FITS tripping an assert deep in detection)
        // must not escape: it would propagate through the pool's thread::scope,
        // skip the finalization below, and leave the per-DB scan singleton
        // wedged at running=true until restart. compute_one holds no store
        // lock, so catching cannot poison.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            compute_one(item, &spatial_config)
        }))
        .unwrap_or_else(|panic| {
            let msg = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "panic during analysis".to_string());
            Err(anyhow::anyhow!("panicked: {}", msg))
        });

        match outcome {
            Ok(entry) => {
                let recorded = record_scan_entry_if_current(store, item, entry);
                let mut s = store.write().unwrap();
                s.progress.processed += 1;
                s.progress.spatial_processed += 1;
                if !recorded {
                    tracing::info!(
                        image_id = item.image_id,
                        "Discarded quality metrics because the image source changed during the scan"
                    );
                }
            }
            Err(e) => {
                tracing::warn!(
                    "Spatial scan failed for image {} ({}): {}",
                    item.image_id,
                    item.filename,
                    e
                );
                let mut s = store.write().unwrap();
                s.progress.errors += 1;
                s.progress.processed += 1;
                s.progress.spatial_processed += 1;
                s.progress.last_error = Some(format!("{}: {}", item.filename, e));
            }
        }

        if since_persist.fetch_add(1, Ordering::Relaxed) + 1 >= PERSIST_EVERY {
            since_persist.store(0, Ordering::Relaxed);
            persist(store, cache_dir);
        }
    });

    persist(store, cache_dir);
}

pub fn begin_astrometry_stage(store: &RwLock<SpatialMetricsStore>, total: usize) {
    let mut s = store.write().unwrap();
    s.progress.stage = "astrometry".to_string();
    s.progress.total = total;
    s.progress.processed = 0;
    s.progress.current_file = None;
}

/// Publish the file about to be solved so progress polling shows the frame
/// currently occupying the (multi-second) solver, not the last finished one.
pub fn begin_astrometry_item(store: &RwLock<SpatialMetricsStore>, filename: &str) {
    let mut s = store.write().unwrap();
    s.progress.current_file = Some(filename.to_string());
}

pub fn record_astrometry_result(
    store: &RwLock<SpatialMetricsStore>,
    filename: &str,
    solved: bool,
    quality_failure: bool,
    operational_error: Option<String>,
) {
    let mut s = store.write().unwrap();
    s.progress.processed += 1;
    s.progress.astrometry_processed += 1;
    if solved {
        s.progress.solved += 1;
    } else if quality_failure {
        s.progress.solve_failed += 1;
    }
    if let Some(error) = operational_error {
        s.progress.errors += 1;
        s.progress.operational_errors += 1;
        s.progress.last_error = Some(format!("{filename}: {error}"));
    }
}

/// Mark the scan finished. Split out so callers can guarantee finalization
/// even when the scan body fails unexpectedly.
pub fn finalize_scan(store: &RwLock<SpatialMetricsStore>) {
    let mut s = store.write().unwrap();
    s.progress.running = false;
    s.progress.stage = "complete".to_string();
    s.progress.current_file = None;
    s.progress.waiting_for = None;
    s.progress.finished_at = Some(chrono::Utc::now().timestamp());
}

/// Brightest raw pixel within `radius` of a detected star.
///
/// The detector's own peak is read on the stretched detection image, where
/// nearly every star sits at full scale, so saturation has to be judged on the
/// raw pixels.
fn raw_peak(fits: &FitsImage, x: f64, y: f64, radius: usize) -> u16 {
    let (cx, cy) = (x.round().max(0.0) as usize, y.round().max(0.0) as usize);
    let mut peak = 0;
    for row in cy.saturating_sub(radius)..(cy + radius + 1).min(fits.height) {
        for column in cx.saturating_sub(radius)..(cx + radius + 1).min(fits.width) {
            peak = peak.max(fits.data[row * fits.width + column]);
        }
    }
    peak
}

/// A detected star as photometry needs it: where it is, its HFR, and its
/// detector's flux in stored units, which ranks the stars.
struct StarPoint {
    position: (f64, f64),
    hfr: f64,
    flux: f64,
}

impl From<&seiza_stars::nina_star_detection::DetectedStar> for StarPoint {
    fn from(star: &seiza_stars::nina_star_detection::DetectedStar) -> Self {
        Self {
            position: star.position,
            hfr: star.hfr,
            flux: star.flux,
        }
    }
}

impl From<&seiza_stars::hocus_focus_star_detection::HocusFocusStar> for StarPoint {
    fn from(star: &seiza_stars::hocus_focus_star_detection::HocusFocusStar) -> Self {
        Self {
            position: star.position,
            hfr: star.hfr,
            flux: star.flux,
        }
    }
}

/// Measure the brightest unsaturated detected stars in a wide aperture with a
/// local sky annulus. Returns flux in ADU by index into `stars`.
///
/// A deep frame saturates hundreds of its brightest stars, so the measured
/// ones can come from far down the detection list. Stars whose annulus runs
/// off the frame are skipped.
fn measure_unsaturated_stars(
    fits: &FitsImage,
    stars: &[StarPoint],
    frame_max: f64,
    frame_hfr: f64,
) -> HashMap<usize, f64> {
    if !(frame_hfr.is_finite() && frame_hfr > 0.0) {
        return HashMap::new();
    }
    let guard = frame_max * SATURATION_FRACTION;
    let mut candidates: Vec<usize> = (0..stars.len())
        .filter(|&index| stars[index].flux > 0.0)
        .filter(|&index| {
            let (x, y) = stars[index].position;
            let radius = (stars[index].hfr * 1.5).ceil().max(2.0) as usize;
            f64::from(raw_peak(fits, x, y, radius)) < guard
        })
        .collect();
    candidates.sort_by(|&a, &b| stars[b].flux.total_cmp(&stars[a].flux));
    let aperture = (APERTURE_HFR * frame_hfr).max(4.0);
    let inner = (ANNULUS_INNER_HFR * frame_hfr).max(aperture + 1.0);
    let outer = (ANNULUS_OUTER_HFR * frame_hfr).max(inner + 2.0);
    candidates
        .into_iter()
        .take(PHOTOMETRY_STARS)
        .filter_map(|index| {
            let (x, y) = stars[index].position;
            let flux = aperture_flux(fits, x, y, aperture, inner, outer)? / fits.raw_scale;
            (flux.is_finite() && flux > 0.0).then_some((index, flux))
        })
        .collect()
}

/// Sum within `aperture` pixels of `(x, y)` minus the median of the
/// `inner..outer` annulus, in stored units. `None` near the frame edge.
fn aperture_flux(
    fits: &FitsImage,
    x: f64,
    y: f64,
    aperture: f64,
    inner: f64,
    outer: f64,
) -> Option<f64> {
    let reach = outer.ceil() as usize + 1;
    let (cx, cy) = (x.round(), y.round());
    if cx < reach as f64
        || cy < reach as f64
        || cx + reach as f64 >= fits.width as f64
        || cy + reach as f64 >= fits.height as f64
    {
        return None;
    }
    let (cx, cy) = (cx as usize, cy as usize);
    let mut sum = 0.0;
    let mut pixels = 0usize;
    let mut sky = Vec::new();
    for row in cy - reach..=cy + reach {
        for column in cx - reach..=cx + reach {
            let distance = (column as f64 - x).hypot(row as f64 - y);
            let value = f64::from(fits.data[row * fits.width + column]);
            if distance <= aperture {
                sum += value;
                pixels += 1;
            } else if distance > inner && distance <= outer {
                sky.push(value);
            }
        }
    }
    if sky.len() < 16 {
        return None;
    }
    sky.sort_by(f64::total_cmp);
    let background = sky[sky.len() / 2];
    Some(sum - background * pixels as f64)
}

/// Pixel-to-pixel sky noise in ADU, measured by Seiza on the central crop.
fn sky_noise_adu(fits: &FitsImage) -> Option<f64> {
    let width = fits.width.min(NOISE_CROP_PX);
    let height = fits.height.min(NOISE_CROP_PX);
    let (x0, y0) = ((fits.width - width) / 2, (fits.height - height) / 2);
    let mut samples = Vec::with_capacity(width * height);
    for row in y0..y0 + height {
        let start = row * fits.width + x0;
        samples.extend(
            fits.data[start..start + width]
                .iter()
                .map(|&value| (f64::from(value) / fits.raw_scale) as f32),
        );
    }
    let image = seiza_stacking::LinearImage::new(width, height, 1, samples).ok()?;
    let noise = f64::from(*seiza_stacking::frame_noise(&image)?.first()?);
    (noise.is_finite() && noise > 0.0).then_some(noise)
}

impl StoredSpatialMetrics {
    /// Whether a zero point should be attempted: the entry has measured stars
    /// and no attempt by the current algorithm.
    pub fn wants_zero_point(&self) -> bool {
        self.zero_point_version != crate::zero_point::ZERO_POINT_ALGORITHM_VERSION
            && self
                .catalog
                .stars
                .iter()
                .any(|star| star.aperture_flux.is_some())
    }
}

/// Store zero-point attempts (with their result, if any) and persist the
/// store once.
pub fn record_zero_points(
    store: &RwLock<SpatialMetricsStore>,
    cache_dir: &Path,
    attempts: &[(i32, Option<crate::zero_point::ZeroPoint>)],
) {
    if attempts.is_empty() {
        return;
    }
    {
        let mut s = store.write().unwrap();
        for (image_id, zero_point) in attempts {
            if let Some(entry) = s.metrics.get_mut(image_id) {
                entry.zero_point = *zero_point;
                entry.zero_point_version = crate::zero_point::ZERO_POINT_ALGORITHM_VERSION;
            }
        }
    }
    persist(store, cache_dir);
}

/// Stars the second detector must find to overrule a scan that found none;
/// fewer agrees with it.
const SECOND_OPINION_STARS: usize = 20;
/// How recently a frame must have been written for a constant tail to read
/// as a copy still under way rather than, say, a registered frame's border.
const STILL_ARRIVING: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Why a frame's pixels cannot be measured yet, if they cannot: a file
/// written within the last hour whose data ends in a long run of one value.
/// Windows copies, sync tools and cross-volume moves create the file at its
/// full size first and fill it in after, so a scan meanwhile reads a frame
/// whose unwritten tail is all zero bytes, and finds no stars in it.
fn still_arriving(
    data: &[u16],
    width: usize,
    modified: Option<std::time::SystemTime>,
) -> Option<String> {
    let recent = modified
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < STILL_ARRIVING);
    let last = *data.last()?;
    let run = data
        .iter()
        .rev()
        .take_while(|&&value| value == last)
        .count();
    (recent && run >= (width * 2).max(data.len() / 100)).then(|| {
        format!(
            "the last {run} pixels all hold one value and the file was written within the \
             hour: it may still be copying, so it is not measured yet"
        )
    })
}

/// A frame's stars as the quality scan measures them, and the detector
/// whose name they are recorded under.
pub struct FrameStars {
    pub detector: &'static str,
    pub star_count: usize,
    pub avg_hfr: f64,
    pub positions: Vec<(f64, f64)>,
    /// Stars with a flux, unsorted.
    pub stars: Vec<CatalogStar>,
}

/// Detect and measure a frame's stars with `detection`: Hocus Focus as the
/// rig's detector, or N.I.N.A.'s, with Hocus Focus standing in where
/// N.I.N.A.'s finds none. The quality scan and `analyze-fits --scan` both
/// measure through here.
pub fn measure_frame_stars(
    fits: &FitsImage,
    stats: &crate::image_analysis::ImageStatistics,
    detection: &DetectionSettings,
    image_scale_arcsec: Option<f64>,
) -> FrameStars {
    // Stars from Hocus Focus, as the rig's primary detector or as the
    // stand-in where N.I.N.A.'s found none, under the detector name given.
    // As the rig's detector, its stars are measured in an aperture for the
    // zero point, as N.I.N.A.'s are. As the stand-in, they are not.
    let hocus_focus_stars =
        |found: &seiza_stars::hocus_focus_star_detection::HocusFocusDetectionResult,
         detector: &'static str| {
            let positions: Vec<(f64, f64)> = found.stars.iter().map(|s| s.position).collect();
            let aperture_fluxes = if detector == PRIMARY_HOCUS_FOCUS_DETECTOR {
                let points: Vec<StarPoint> = found.stars.iter().map(StarPoint::from).collect();
                measure_unsaturated_stars(fits, &points, stats.max, found.average_hfr)
            } else {
                HashMap::new()
            };
            // HocusFocus fluxes are background-subtracted sums in stored
            // units.
            let stars: Vec<CatalogStar> = found
                .stars
                .iter()
                .enumerate()
                .filter(|(_, s)| s.flux > 0.0)
                .map(|(index, s)| CatalogStar {
                    x: s.position.0,
                    y: s.position.1,
                    flux: s.flux / fits.raw_scale,
                    aperture_flux: aperture_fluxes.get(&index).copied(),
                })
                .collect();
            (
                detector,
                found.stars.len(),
                found.average_hfr,
                positions,
                stars,
            )
        };
    let (detector, star_count, avg_hfr, positions, stars) = if let Some(params) =
        detection.hocus_focus_params(image_scale_arcsec)
    {
        let found = seiza_stars::hocus_focus_star_detection::detect_stars_hocus_focus(
            &fits.data,
            fits.width,
            fits.height,
            &params,
        );
        hocus_focus_stars(&found, PRIMARY_HOCUS_FOCUS_DETECTOR)
    } else {
        let params = detection
            .nina_params(image_scale_arcsec)
            .unwrap_or_default();
        let stretch_params = detection.stretch_params();
        let stretched =
            stretch_u16_to_u16(&fits.data, &stats.to_stretch_statistics(), &stretch_params);
        let result =
            detect_stars_with_original(&stretched, &fits.data, fits.width, fits.height, &params);
        // No stars is a strong verdict that condemns a frame. Ask the second
        // detector before recording it: when that one finds stars, Fast
        // missed them, and the frame is poor rather than starless. Its count
        // and HFR are recorded under its own name, on its own scale.
        let fallback = if result.star_list.is_empty() {
            // Hocus Focus 3's preset for the rig class the image scale gives,
            // as before; no second header read.
            let second = DetectionSettings::HocusFocus {
                version: crate::star_detection::HocusFocusVersion::V3,
                knobs: None,
            }
            .hocus_focus_params(image_scale_arcsec)
            .expect("Hocus Focus settings give Hocus Focus parameters");
            let found = seiza_stars::hocus_focus_star_detection::detect_stars_hocus_focus(
                &fits.data,
                fits.width,
                fits.height,
                &second,
            );
            (found.stars.len() >= SECOND_OPINION_STARS).then_some(found)
        } else {
            None
        };
        match &fallback {
            Some(found) => {
                tracing::info!(
                    stars = found.stars.len(),
                    "N.I.N.A. Fast found no stars; recording HocusFocus's measurement instead"
                );
                hocus_focus_stars(found, FALLBACK_DETECTOR)
            }
            None => {
                let positions: Vec<(f64, f64)> =
                    result.star_list.iter().map(|s| s.position).collect();
                // N.I.N.A. measures each accepted star on the full-resolution
                // original. Convert its background-subtracted aperture flux
                // from stored units to physical ADU for cross-frame
                // photometry.
                let points: Vec<StarPoint> = result.star_list.iter().map(StarPoint::from).collect();
                let aperture_fluxes =
                    measure_unsaturated_stars(fits, &points, stats.max, result.average_hfr);
                let stars: Vec<CatalogStar> = result
                    .star_list
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.flux > 0.0)
                    .map(|(index, s)| CatalogStar {
                        x: s.position.0,
                        y: s.position.1,
                        flux: s.flux / fits.raw_scale,
                        aperture_flux: aperture_fluxes.get(&index).copied(),
                    })
                    .collect();
                (
                    QUALITY_DETECTOR,
                    result.star_list.len(),
                    result.average_hfr,
                    positions,
                    stars,
                )
            }
        }
    };
    FrameStars {
        detector,
        star_count,
        avg_hfr,
        positions,
        stars,
    }
}

fn compute_one(
    item: &ScanWorkItem,
    config: &SpatialAnalysisConfig,
) -> anyhow::Result<StoredSpatialMetrics> {
    let (detection, frame, image_scale_arcsec, exposure_s) = item.detection();
    let fits = FitsImage::from_file(&item.fits_path)?;
    let modified = std::fs::metadata(&item.fits_path)
        .and_then(|metadata| metadata.modified())
        .ok();
    if let Some(reason) = still_arriving(&fits.data, fits.width, modified) {
        anyhow::bail!(reason);
    }
    let stats = fits.calculate_basic_statistics();

    let FrameStars {
        detector,
        star_count,
        avg_hfr,
        positions,
        mut stars,
    } = measure_frame_stars(&fits, &stats, &detection, image_scale_arcsec);
    // Keep the brightest for cross-frame matching, and every measured star:
    // in a deep frame the brightest are saturated, so the measured ones sit
    // further down the list.
    stars.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    let mut rank = 0;
    stars.retain(|star| {
        rank += 1;
        rank <= STORED_CATALOG_STARS || star.aperture_flux.is_some()
    });
    let catalog = FrameCatalog { stars };

    let calibration = PixelCalibration {
        adu_offset: fits.raw_min + fits.bzero,
        adu_per_stored: 1.0 / fits.raw_scale,
    };
    let spatial = compute_spatial_metrics(
        &positions,
        &fits.data,
        fits.width,
        fits.height,
        &calibration,
        config,
    );

    Ok(StoredSpatialMetrics {
        image_id: item.image_id,
        filename: item.filename.clone(),
        source_revision: item.source_revision.clone(),
        detector: detector.to_string(),
        detector_version: QUALITY_DETECTOR_VERSION,
        detection: Some(detection),
        frame,
        star_count,
        avg_hfr,
        dead_cell_fraction: spatial.star_dead_cell_fraction,
        star_uniformity: spatial.star_uniformity,
        bg_cell_spread: spatial.bg_cell_spread,
        bg_cell_max_dev: spatial.bg_cell_max_dev,
        median_adu: fits.stored_to_adu(stats.median),
        sky_noise_adu: sky_noise_adu(&fits),
        zero_point: None,
        zero_point_version: 0,
        computed_at: chrono::Utc::now().timestamp(),
        catalog,
        star_cell_counts: spatial.star_cell_counts,
        star_dead_cells: spatial.star_dead_cells,
        bg_cell_medians: spatial.bg_cell_medians,
        grid_cols: config.grid_cols,
        grid_rows: config.grid_rows,
        width: fits.width,
        height: fits.height,
        exposure_s,
        bg_glow_max: spatial.bg_glow_max,
        bg_glow_cells: spatial.bg_glow_cells,
    })
}

/// Whether a metadata JSON is missing star metrics a quality scan can fill,
/// or holds ones an earlier scan filled in, which may need replacing.
///
/// Header-first imports omit `DetectedStars` and `HFR` because no pixel
/// evidence exists at import time. Unparsable metadata answers false: there
/// is nothing safe to fill.
pub fn metadata_wants_star_fill(metadata_json: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(metadata_json) else {
        return false;
    };
    let Some(map) = value.as_object() else {
        return false;
    };
    let missing = |key: &str| map.get(key).is_none_or(serde_json::Value::is_null);
    // Values an earlier scan filled in are checked again: the file may have
    // changed since.
    missing("DetectedStars") || missing("HFR") || map.contains_key("PsfGuardQualityFields")
}

/// Fill scan-measured star metrics into a metadata JSON that lacks them.
///
/// Filled fields are recorded in `PsfGuardQualityFields`, with the scan's
/// source in `PsfGuardQualitySource`, so scoring reads them as the scan's
/// scale rather than the capture software's. Values the capture software
/// wrote are never overwritten. Values an earlier scan of a different file
/// state filled in are replaced: a copy still arriving when it was scanned
/// must not keep its partial count once the whole file is measured. A frame
/// with no detected stars gets no HFR: zero would read as an impossibly
/// sharp measurement rather than "none". Returns `None` when nothing changed.
/// The source revision of a measurement taken from a light's calibrated copy
/// rather than its own file: `calibrated:<fingerprint>`.
pub const CALIBRATED_SOURCE_PREFIX: &str = "calibrated:";

pub fn star_metrics_metadata_patch(
    metadata_json: &str,
    star_count: usize,
    avg_hfr: f64,
    source_revision: Option<&str>,
) -> Option<String> {
    // A calibrated copy's stars are not what the capture software counted;
    // the light's metadata keeps the capture software's meaning.
    if source_revision.is_some_and(|revision| revision.starts_with(CALIBRATED_SOURCE_PREFIX)) {
        return None;
    }
    let mut value: serde_json::Value = serde_json::from_str(metadata_json).ok()?;
    let map = value.as_object_mut()?;
    let missing = |map: &serde_json::Map<String, serde_json::Value>, key: &str| {
        map.get(key).is_none_or(serde_json::Value::is_null)
    };
    let recorded_source = map
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PsfGuardQualitySource"))
        .and_then(|(_, value)| value.as_str())
        .map(str::to_string);
    let same_source = source_revision.is_some() && recorded_source.as_deref() == source_revision;
    let mut replaced = false;
    // Without a source of its own the scan cannot record the replacement, so
    // it would replace the same fields again on every pass.
    if !same_source && recorded_source.is_some() && source_revision.is_some() {
        // A source recorded without its field list owns both, as in early
        // write-backs.
        let stale: Vec<String> = map
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("PsfGuardQualityFields"))
            .and_then(|(_, value)| value.as_array())
            .map(|fields| {
                fields
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .filter(|field| matches!(*field, "DetectedStars" | "HFR"))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_else(|| vec!["DetectedStars".into(), "HFR".into()]);
        for field in stale {
            replaced |= map.remove(&field).is_some();
        }
    }
    let mut supplied = if same_source {
        map.iter()
            .find_map(|(key, value)| {
                key.eq_ignore_ascii_case("PsfGuardQualityFields")
                    .then(|| value.as_array())
                    .flatten()
            })
            .map(|fields| {
                fields
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let supplied_before = supplied.len();
    if missing(map, "DetectedStars") {
        map.insert("DetectedStars".to_string(), (star_count as u64).into());
        supplied.push("DetectedStars".to_string());
    }
    if star_count > 0 && avg_hfr > 0.0 && missing(map, "HFR") {
        map.insert("HFR".to_string(), avg_hfr.into());
        supplied.push("HFR".to_string());
    }
    let changed = replaced || supplied.len() != supplied_before;
    if changed && let Some(source_revision) = source_revision {
        map.insert("PsfGuardQualitySource".to_string(), source_revision.into());
        map.insert("PsfGuardQualityFields".to_string(), supplied.clone().into());
    }
    changed.then(|| value.to_string())
}

/// Look up a cached entry that is still valid for the given filename.
pub fn valid_entry(
    store: &RwLock<SpatialMetricsStore>,
    image_id: i32,
    filename: &str,
) -> Option<StoredSpatialMetrics> {
    let s = store.read().unwrap();
    s.metrics
        .get(&image_id)
        .filter(|e| e.filename == filename)
        .cloned()
}

/// Look up an entry whose pixel provenance still agrees with the durable
/// remote-image mapping. Native scheduler files have no mapping revision; in
/// that case a previously mapped entry must not be reused.
pub fn valid_entry_for_source(
    store: &RwLock<SpatialMetricsStore>,
    image_id: i32,
    filename: &str,
    mapped_source_revision: Option<&str>,
) -> Option<StoredSpatialMetrics> {
    valid_entry(store, image_id, filename).filter(|entry| match mapped_source_revision {
        Some(expected) => entry.source_revision.as_deref() == Some(expected),
        None => !entry
            .source_revision
            .as_deref()
            .is_some_and(|revision| revision.starts_with("mapping:")),
    })
}

/// Look up an entry that contains every field produced by the current quality
/// scan. Older cache files deserialize successfully, but their defaulted grid
/// dimensions and cell arrays cannot support photometric screening.
/// `fwhm` is what the frame's catalog row records, which decides Auto's
/// detector (see [`detection_is_current`]).
pub fn valid_quality_entry(
    store: &RwLock<SpatialMetricsStore>,
    image_id: i32,
    filename: &str,
    fwhm: FwhmEvidence,
) -> Option<StoredSpatialMetrics> {
    valid_entry(store, image_id, filename)
        .filter(|entry| quality_entry_is_current(entry, filename, fwhm))
}

pub fn valid_quality_entry_for_source(
    store: &RwLock<SpatialMetricsStore>,
    image_id: i32,
    filename: &str,
    mapped_source_revision: Option<&str>,
    fwhm: FwhmEvidence,
) -> Option<StoredSpatialMetrics> {
    valid_entry_for_source(store, image_id, filename, mapped_source_revision)
        .filter(|entry| quality_entry_is_current(entry, filename, fwhm))
}

/// Whether a scan entry's stars came from the quality scan: N.I.N.A. Fast,
/// HocusFocus where Fast found none, or HocusFocus as the rig's detector.
pub fn is_quality_detector(detector: &str) -> bool {
    detector == QUALITY_DETECTOR
        || detector == FALLBACK_DETECTOR
        || detector == PRIMARY_HOCUS_FOCUS_DETECTOR
}

/// Whether an entry's stars were measured by the current quality scan with
/// the star detection its rig's settings give now. A changed setting, or
/// catalog metadata that now shows Hocus Focus, makes it outdated.
pub fn detection_is_current(entry: &StoredSpatialMetrics, fwhm: FwhmEvidence) -> bool {
    detection_current_under(entry, fwhm, &crate::star_detection::current())
}

fn detection_current_under(
    entry: &StoredSpatialMetrics,
    fwhm: FwhmEvidence,
    settings: &crate::star_detection::StarDetectionSettings,
) -> bool {
    is_quality_detector(&entry.detector)
        && entry.detector_version == QUALITY_DETECTOR_VERSION
        && entry
            .detection
            .is_some_and(|stored| stored == settings.resolve(&entry.frame, fwhm))
}

/// Whether a cached entry matches the source and current quality model.
pub fn quality_entry_is_current(
    entry: &StoredSpatialMetrics,
    filename: &str,
    fwhm: FwhmEvidence,
) -> bool {
    let cells = entry.grid_cols.saturating_mul(entry.grid_rows);
    entry.filename == filename
        && detection_is_current(entry, fwhm)
        && entry.width > 0
        && entry.height > 0
        && cells > 0
        && entry.star_cell_counts.len() == cells
        && entry.bg_cell_medians.len() == cells
}

/// Snapshot of progress plus store size, for the progress endpoint.
pub fn progress_snapshot(store: &RwLock<SpatialMetricsStore>) -> (SpatialScanProgress, usize) {
    let s = store.read().unwrap();
    (s.progress.clone(), s.metrics.len())
}

pub type SharedSpatialStore = Arc<RwLock<SpatialMetricsStore>>;

#[cfg(test)]
mod tests {
    use super::*;

    /// A mono 16-bit FITS of a noisy sky with Gaussian stars, as a camera
    /// writes it (BZERO 32768). Returns the path and where the data starts.
    /// An 8×8 16-bit FITS with the given header cards.
    fn fits_with_cards(dir: &Path, name: &str, cards: &[&str]) -> PathBuf {
        let mut header = Vec::new();
        let fixed = [
            "SIMPLE  =                    T",
            "BITPIX  =                   16",
            "NAXIS   =                    2",
            "NAXIS1  =                    8",
            "NAXIS2  =                    8",
            "IMAGETYP= 'LIGHT'",
        ];
        for card in fixed.iter().chain(cards).chain(["END"].iter()) {
            let mut bytes = card.as_bytes().to_vec();
            bytes.resize(80, b' ');
            header.extend_from_slice(&bytes);
        }
        header.resize(header.len().div_ceil(2880) * 2880, b' ');
        header.extend(std::iter::repeat_n(0u8, 2880));
        let path = dir.join(name);
        std::fs::write(&path, header).unwrap();
        path
    }

    #[test]
    fn star_detection_comes_from_the_light_never_a_calibrated_copy() {
        let dir = tempfile::tempdir().unwrap();
        let light = fits_with_cards(
            dir.path(),
            "light.fits",
            &[
                "SWCREATE= 'N.I.N.A. 3.1.2.9001 (x64)'",
                "TELESCOP= 'Askar107PHQ'",
                "INSTRUME= 'ZWO ASI2600MM Pro'",
                "FOCALLEN=                  749",
                "XPIXSZ  =                 3.76",
                "XBINNING=                    1",
                "EXPTIME =                300.0",
            ],
        );
        // PixInsight's calibrated copy: its own software, no SWCREATE, and
        // other rig keys.
        let copy = fits_with_cards(
            dir.path(),
            "light_c.fits",
            &[
                "TELESCOP= 'calibrated'",
                "FOCALLEN=                  749",
                "XPIXSZ  =                 3.76",
                "EXPTIME =                300.0",
            ],
        );
        let image = crate::models::AcquiredImage {
            id: 1,
            project_id: 1,
            target_id: 1,
            acquired_date: Some(1_790_000_000),
            filter_name: "L".into(),
            grading_status: 0,
            metadata: r#"{"FileName":"light.fits","FWHM":"NaN"}"#.into(),
            reject_reason: None,
            profile_id: Some("DAACEA0C-6D1D-4163-B582-78B2BB178FD6".into()),
            guid: None,
        };
        let light_meta = crate::commands::import::headers::read_frame_meta(&light);
        let item = ScanWorkItem::new(
            &image,
            "light.fits".into(),
            copy.clone(),
            Some(light.clone()),
            0,
            Some(format!("{CALIBRATED_SOURCE_PREFIX}token")),
        );
        let (detection, facts, scale, exposure) = item.detection();
        assert_eq!(facts.software.as_deref(), Some("N.I.N.A. 3.1.2.9001 (x64)"));
        assert_eq!(
            facts.rig_uuid,
            Some(crate::calibration::rules::light_rig_uuid(&light_meta))
        );
        assert_eq!(
            facts.profile_id.as_deref(),
            Some("daacea0c-6d1d-4163-b582-78b2bb178fd6")
        );
        assert!(matches!(
            detection,
            DetectionSettings::Nina {
                measurement: crate::star_detection::NinaMeasurement::Nina31,
                ..
            }
        ));
        assert!((scale.unwrap() - 206.265 * 3.76 / 749.0).abs() < 1e-9);
        assert_eq!(exposure, Some(300.0));

        // With no light on disk the copy's header gives no rig or release:
        // the frame measures as an unknown release, 3.2.
        let copy_only = ScanWorkItem::new(&image, "light.fits".into(), copy, None, 0, None);
        let (detection, facts, scale, _) = copy_only.detection();
        assert_eq!(facts.software, None);
        assert_eq!(facts.rig_uuid, None);
        assert!(matches!(
            detection,
            DetectionSettings::Nina {
                measurement: crate::star_detection::NinaMeasurement::Nina32,
                ..
            }
        ));
        assert!(scale.is_some(), "the copy still gives the image scale");
    }

    #[test]
    fn the_image_scale_counts_binning_once() {
        let dir = tempfile::tempdir().unwrap();
        let scale = |name: &str, cards: &[&str]| {
            crate::commands::import::headers::read_frame_meta(&fits_with_cards(
                dir.path(),
                name,
                cards,
            ))
            .image_scale_arcsec
        };
        // XPIXSZ is already binned, as N.I.N.A. writes it.
        let binned = scale(
            "binned.fits",
            &[
                "FOCALLEN=                  518",
                "XPIXSZ  =                 7.52",
                "XBINNING=                    2",
            ],
        )
        .unwrap();
        assert!((binned - 206.265 * 7.52 / 518.0).abs() < 1e-9);
        // A physical pixel size takes the binning.
        let physical = scale(
            "physical.fits",
            &[
                "FOCALLEN=                  518",
                "PIXSIZE =                 3.76",
                "XBINNING=                    2",
            ],
        )
        .unwrap();
        assert!((physical - 206.265 * 3.76 * 2.0 / 518.0).abs() < 1e-9);
        assert_eq!(
            scale("none.fits", &["FOCALLEN=                  518"]),
            None
        );
    }

    fn star_field(dir: &Path, name: &str) -> (PathBuf, usize) {
        let (width, height) = (640usize, 480usize);
        let mut seed = 12345u64;
        let mut random = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) as f64) / f64::from(1u32 << 31)
        };
        let mut pixels = vec![0f64; width * height];
        for value in &mut pixels {
            *value = 800.0 + (random() - 0.5) * 60.0;
        }
        for _ in 0..150 {
            let (cx, cy) = (
                8.0 + random() * (width as f64 - 16.0),
                8.0 + random() * (height as f64 - 16.0),
            );
            let peak = 3000.0 + random() * 20000.0;
            for y in (cy as usize).saturating_sub(6)..((cy as usize) + 7).min(height) {
                for x in (cx as usize).saturating_sub(6)..((cx as usize) + 7).min(width) {
                    let d2 = (x as f64 - cx).powi(2) + (y as f64 - cy).powi(2);
                    pixels[y * width + x] += peak * (-d2 / (2.0 * 1.6f64.powi(2))).exp();
                }
            }
        }
        let mut header = Vec::new();
        for card in [
            "SIMPLE  =                    T".to_string(),
            "BITPIX  =                   16".to_string(),
            "NAXIS   =                    2".to_string(),
            format!("NAXIS1  = {width:>20}"),
            format!("NAXIS2  = {height:>20}"),
            "BZERO   =                32768".to_string(),
            "BSCALE  =                    1".to_string(),
            "IMAGETYP= 'LIGHT'".to_string(),
            "END".to_string(),
        ] {
            let mut bytes = card.into_bytes();
            bytes.resize(80, b' ');
            header.extend_from_slice(&bytes);
        }
        header.resize(header.len().div_ceil(2880) * 2880, b' ');
        let start = header.len();
        let mut data: Vec<u8> = pixels
            .iter()
            .flat_map(|value| {
                let stored = (value.clamp(0.0, 65535.0) as i64 - 32768) as i16;
                stored.to_be_bytes()
            })
            .collect();
        data.resize(data.len().div_ceil(2880) * 2880, 0);
        let path = dir.join(name);
        std::fs::write(&path, [header, data].concat()).unwrap();
        (path, start)
    }

    fn item(path: &Path) -> ScanWorkItem {
        ScanWorkItem {
            image_id: 1,
            filename: path.file_name().unwrap().to_string_lossy().into_owned(),
            fits_path: path.to_path_buf(),
            source_generation: 0,
            source_revision: None,
            light_path: None,
            profile_id: None,
            captured_at: None,
            fwhm: FwhmEvidence::Absent,
        }
    }

    #[test]
    fn a_frame_still_being_copied_is_not_measured_as_starless() {
        let temp = tempfile::tempdir().unwrap();
        let config = SpatialAnalysisConfig::default();
        let (whole, _) = star_field(temp.path(), "whole.fits");
        let measured = compute_one(&item(&whole), &config).unwrap();
        assert!(measured.star_count > 50, "{}", measured.star_count);

        // The same frame with its last 60% not yet written: full size, zeros.
        let (copying, start) = star_field(temp.path(), "copying.fits");
        let mut bytes = std::fs::read(&copying).unwrap();
        let data_len = 640 * 480 * 2;
        let cut = start + data_len * 2 / 5;
        bytes[cut..start + data_len].fill(0);
        std::fs::write(&copying, bytes).unwrap();

        let error = compute_one(&item(&copying), &config).unwrap_err();
        assert!(
            error.to_string().contains("may still be copying"),
            "{error}"
        );
    }

    #[test]
    fn an_old_constant_tail_is_a_border_not_a_copy() {
        let mut data = vec![900u16; 1000];
        data.extend(std::iter::repeat_n(0, 500));
        let now = std::time::SystemTime::now();
        let long_ago = now - std::time::Duration::from_secs(86_400);
        assert!(still_arriving(&data, 100, Some(now)).is_some());
        assert!(still_arriving(&data, 100, Some(long_ago)).is_none());
        // A short run is ordinary data.
        assert!(still_arriving(&data[..1100], 100, Some(now)).is_none());
    }

    fn store_with(entries: Vec<StoredSpatialMetrics>) -> RwLock<SpatialMetricsStore> {
        RwLock::new(SpatialMetricsStore {
            metrics: entries.into_iter().map(|e| (e.image_id, e)).collect(),
            ..Default::default()
        })
    }

    /// A 200×200 frame at sky 1,000 with a Gaussian star of the given
    /// sigma and total flux at (100, 100), and a clipped star at (40, 40).
    fn frame_with_star(sigma: f64, total: f64) -> FitsImage {
        let (width, height) = (200, 200);
        let mut data = vec![0_u16; width * height];
        for y in 0..height {
            for x in 0..width {
                let r2 = (x as f64 - 100.0).powi(2) + (y as f64 - 100.0).powi(2);
                let star = total / (2.0 * std::f64::consts::PI * sigma * sigma)
                    * (-r2 / (2.0 * sigma * sigma)).exp();
                let clipped = if (x as f64 - 40.0).hypot(y as f64 - 40.0) < 3.0 {
                    60_000.0
                } else {
                    0.0
                };
                data[y * width + x] = (1_000.0 + star + clipped).round().min(65_535.0) as u16;
            }
        }
        FitsImage {
            width,
            height,
            data,
            raw_min: 0.0,
            raw_scale: 1.0,
            bzero: 0.0,
        }
    }

    #[test]
    fn aperture_flux_holds_a_star_whatever_the_seeing() {
        for sigma in [1.5, 2.5, 3.5] {
            let fits = frame_with_star(sigma, 50_000.0);
            let hfr = sigma * 1.1774;
            let flux = aperture_flux(
                &fits,
                100.0,
                100.0,
                APERTURE_HFR * hfr,
                ANNULUS_INNER_HFR * hfr,
                ANNULUS_OUTER_HFR * hfr,
            )
            .unwrap();
            assert!(
                (flux - 50_000.0).abs() / 50_000.0 < 0.01,
                "sigma {sigma}: {flux}"
            );
        }
        let fits = frame_with_star(2.0, 50_000.0);
        assert!(aperture_flux(&fits, 5.0, 100.0, 10.0, 12.0, 16.0).is_none());
    }

    /// A 400×400 frame of sky 1,000 ADU with noise and a grid of
    /// Gaussian stars of sigma 1.6 px.
    fn star_field_frame() -> FitsImage {
        let (width, height) = (400, 400);
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut noise = || {
            // Two uniform draws make a rough normal, sigma about 12 ADU.
            let mut draw = || {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (seed >> 33) as f64 / (1u64 << 31) as f64
            };
            (draw() + draw() - 1.0) * 30.0
        };
        let stars: Vec<(f64, f64, f64)> = (0..36)
            .map(|index| {
                let (column, row) = (index % 6, index / 6);
                (
                    40.0 + column as f64 * 64.0,
                    40.0 + row as f64 * 64.0,
                    20_000.0 + 4_000.0 * index as f64,
                )
            })
            .collect();
        let sigma: f64 = 1.6;
        let mut data = vec![0_u16; width * height];
        for y in 0..height {
            for x in 0..width {
                let mut value = 1_000.0 + noise();
                for &(sx, sy, total) in &stars {
                    let r2 = (x as f64 - sx).powi(2) + (y as f64 - sy).powi(2);
                    if r2 < 100.0 {
                        value += total / (2.0 * std::f64::consts::PI * sigma * sigma)
                            * (-r2 / (2.0 * sigma * sigma)).exp();
                    }
                }
                data[y * width + x] = value.round().clamp(0.0, 65_535.0) as u16;
            }
        }
        FitsImage {
            width,
            height,
            data,
            raw_min: 0.0,
            raw_scale: 1.0,
            bzero: 0.0,
        }
    }

    #[test]
    fn the_rigs_hocus_focus_measures_stars_and_their_photometry() {
        let fits = star_field_frame();
        let stats = fits.calculate_basic_statistics();
        for version in [
            crate::star_detection::HocusFocusVersion::V3,
            crate::star_detection::HocusFocusVersion::V4,
        ] {
            let measured = measure_frame_stars(
                &fits,
                &stats,
                &DetectionSettings::HocusFocus {
                    version,
                    knobs: None,
                },
                None,
            );
            assert_eq!(measured.detector, PRIMARY_HOCUS_FOCUS_DETECTOR);
            assert!(
                measured.star_count >= 12,
                "{version:?}: {}",
                measured.star_count
            );
            assert!(
                measured.avg_hfr > 1.0 && measured.avg_hfr < 4.0,
                "{}",
                measured.avg_hfr
            );
            assert!(
                measured
                    .stars
                    .iter()
                    .filter(|star| star.aperture_flux.is_some())
                    .count()
                    >= 10,
                "{version:?}: Hocus Focus stars are measured for the zero point"
            );
        }
        let nina = measure_frame_stars(&fits, &stats, &DetectionSettings::default(), None);
        assert!(
            nina.detector == QUALITY_DETECTOR || nina.detector == FALLBACK_DETECTOR,
            "{}",
            nina.detector
        );
    }

    #[test]
    fn saturated_stars_are_not_measured() {
        let fits = frame_with_star(2.0, 50_000.0);
        let star = |x: f64, y: f64, flux: f64| seiza_stars::nina_star_detection::DetectedStar {
            hfr: 2.4,
            position: (x, y),
            average_brightness: 0.0,
            max_brightness: 65_530.0,
            background: 1_000.0,
            flux,
            fwhm: None,
            eccentricity: None,
        };
        let stars = [star(40.0, 40.0, 900_000.0), star(100.0, 100.0, 50_000.0)];
        let points: Vec<StarPoint> = stars.iter().map(StarPoint::from).collect();
        let measured = measure_unsaturated_stars(&fits, &points, 65_535.0, 2.4);
        assert!(!measured.contains_key(&0), "the clipped star is left out");
        assert!(
            (measured[&1] - 50_000.0).abs() < 500.0,
            "{:?}",
            measured.get(&1)
        );
    }

    #[test]
    fn signal_to_noise_follows_the_zero_point_and_the_sky() {
        let mut frame = entry(1, "a.fits");
        assert_eq!(frame.signal_to_noise(), None);
        frame.zero_point = Some(crate::zero_point::ZeroPoint {
            magnitude: 20.0,
            stars: 40,
            spread: 0.03,
            version: crate::zero_point::ZERO_POINT_ALGORITHM_VERSION,
        });
        assert_eq!(frame.signal_to_noise(), None, "no noise measured");
        frame.sky_noise_adu = Some(10.0);
        let clear = frame.signal_to_noise().unwrap();
        assert!((clear - 1.0e8 / 10.0).abs() / clear < 1e-9);

        // A quarter-magnitude of haze and a brighter sky both lower it.
        let mut hazy = frame.clone();
        hazy.zero_point.as_mut().unwrap().magnitude = 19.75;
        assert!(hazy.signal_to_noise().unwrap() < clear * 0.8);
        let mut bright = frame.clone();
        bright.sky_noise_adu = Some(12.0);
        assert!(bright.signal_to_noise().unwrap() < clear);
    }

    #[test]
    fn a_scan_that_found_no_stars_yields_to_the_capture_softwares_count() {
        let mut frame = entry(1, "light.fits");
        frame.detector = QUALITY_DETECTOR.into();
        frame.detector_version = QUALITY_DETECTOR_VERSION;
        frame.star_count = 0;
        frame.avg_hfr = 0.0;
        frame.dead_cell_fraction = Some(1.0);
        let store = std::sync::Arc::new(store_with(vec![frame]));
        let metadata = r#"{"FileName":"light.fits","DetectedStars":416,"HFR":1.68}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(1, metadata, None);

        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);

        assert_eq!(metrics.star_count, Some(416.0));
        // Still recorded as a scan, with no count: the set's source holds.
        assert_eq!(
            metrics.scan_stars,
            Some(crate::sequence_analysis::StarMeasure::default())
        );
        // The dead cells came from the same failed measurement.
        assert_eq!(metrics.dead_cell_fraction, None);
    }

    #[test]
    fn hocusfocus_stands_in_where_fast_found_no_stars() {
        let mut frame = entry(1, "light.fits");
        frame.detector = FALLBACK_DETECTOR.into();
        frame.detector_version = QUALITY_DETECTOR_VERSION;
        frame.star_count = 68;
        frame.avg_hfr = 1.4;
        // A complete entry is current under either detector's name.
        let mut complete = frame.clone();
        complete.width = 100;
        complete.height = 100;
        let cells = complete.grid_cols * complete.grid_rows;
        complete.star_cell_counts = vec![Default::default(); cells];
        complete.bg_cell_medians = vec![Default::default(); cells];
        assert!(quality_entry_is_current(
            &complete,
            "light.fits",
            FwhmEvidence::Absent
        ));
        complete.detector = "other".into();
        assert!(!quality_entry_is_current(
            &complete,
            "light.fits",
            FwhmEvidence::Absent
        ));
        let store = std::sync::Arc::new(store_with(vec![frame]));
        let metadata = r#"{"FileName":"light.fits","DetectedStars":416,"HFR":1.68}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(1, metadata, None);

        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);

        // The count scores; HocusFocus's HFR, on its own scale, does not.
        assert_eq!(
            metrics.scan_stars,
            Some(crate::sequence_analysis::StarMeasure {
                star_count: Some(68.0),
                hfr: None
            })
        );
        assert_eq!(
            metrics.fallback_stars,
            Some(crate::sequence_analysis::StarMeasure {
                star_count: Some(68.0),
                hfr: Some(1.4)
            })
        );
        assert_eq!(metrics.star_count, Some(416.0));
    }

    /// A complete entry measured by N.I.N.A.'s detector on a 3.2 frame of
    /// rig `rig`, with the default settings.
    fn measured_on_rig(filename: &str) -> StoredSpatialMetrics {
        let mut frame = entry(1, filename);
        frame.detector = QUALITY_DETECTOR.into();
        frame.detector_version = QUALITY_DETECTOR_VERSION;
        frame.frame = FrameFacts {
            rig_uuid: Some("rig".into()),
            software: Some("N.I.N.A. 3.2.0.9001 (x64)".into()),
            ..Default::default()
        };
        frame.detection = Some(
            crate::star_detection::StarDetectionSettings::default()
                .resolve(&frame.frame, crate::star_detection::FwhmEvidence::Absent),
        );
        frame.width = 100;
        frame.height = 100;
        let cells = frame.grid_cols * frame.grid_rows;
        frame.star_cell_counts = vec![0.0; cells];
        frame.bg_cell_medians = vec![1000.0; cells];
        frame
    }

    #[test]
    fn a_changed_rig_setting_makes_its_frames_outdated() {
        use crate::star_detection::{
            RigStarDetection, RigStarDetectionEntry, Sensitivity, StarDetectionSettings,
        };
        let frame = measured_on_rig("light.fits");
        let metadata = r#"{"FileName":"light.fits","FWHM":"NaN"}"#;
        let defaults = StarDetectionSettings::default();
        assert!(detection_current_under(
            &frame,
            FwhmEvidence::of_metadata(metadata),
            &defaults
        ));

        let mut normal = StarDetectionSettings::default();
        normal.rigs.insert(
            "rig".into(),
            RigStarDetectionEntry {
                name: None,
                settings: RigStarDetection {
                    sensitivity: Sensitivity::Normal,
                    ..Default::default()
                },
            },
        );
        assert!(!detection_current_under(
            &frame,
            FwhmEvidence::of_metadata(metadata),
            &normal
        ));
        // Another rig's row leaves this rig's frames alone.
        let mut other_rig = normal.clone();
        let row = other_rig.rigs.remove("rig").unwrap();
        other_rig.rigs.insert("other".into(), row);
        assert!(detection_current_under(
            &frame,
            FwhmEvidence::of_metadata(metadata),
            &other_rig
        ));

        // A catalog row that now shows Hocus Focus's FWHM turns Auto to it.
        let with_fwhm = r#"{"FileName":"light.fits","FWHM":2.9}"#;
        assert!(!detection_current_under(
            &frame,
            FwhmEvidence::of_metadata(with_fwhm),
            &defaults
        ));

        // The settings in force decide what the scan reads as current.
        crate::star_detection::set_test_settings(Some(normal));
        assert!(!quality_entry_is_current(
            &frame,
            "light.fits",
            FwhmEvidence::of_metadata(metadata)
        ));
        crate::star_detection::set_test_settings(None);
        assert!(quality_entry_is_current(
            &frame,
            "light.fits",
            FwhmEvidence::of_metadata(metadata)
        ));
    }

    #[test]
    fn an_entry_saved_before_per_rig_detection_loads_and_is_outdated() {
        let mut old = serde_json::to_value(measured_on_rig("old.fits")).unwrap();
        let map = old.as_object_mut().unwrap();
        map.remove("detection");
        map.remove("frame");
        map.insert("detector_version".into(), 1.into());
        let loaded: StoredSpatialMetrics = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(loaded.detection, None);
        assert_eq!(loaded.frame, FrameFacts::default());
        assert_eq!(loaded.star_count, 4000);
        assert!(!quality_entry_is_current(
            &loaded,
            "old.fits",
            FwhmEvidence::Absent
        ));
        // Settings a later release wrote load as none, and the rest of the
        // entry with them.
        let mut later = serde_json::to_value(measured_on_rig("later.fits")).unwrap();
        later["detection"]["measurement"] = "3.4".into();
        let later: StoredSpatialMetrics = serde_json::from_value(later).unwrap();
        assert_eq!(later.detection, None);
        assert_eq!(later.star_count, 4000);
        // Even at the current version, a measurement without its settings
        // is measured again.
        old["detector_version"] = QUALITY_DETECTOR_VERSION.into();
        let unversioned: StoredSpatialMetrics = serde_json::from_value(old).unwrap();
        assert!(!quality_entry_is_current(
            &unversioned,
            "old.fits",
            FwhmEvidence::Absent
        ));
    }

    #[test]
    fn hocus_focus_as_the_rigs_detector_scores_in_full() {
        let mut frame = measured_on_rig("light.fits");
        frame.detector = PRIMARY_HOCUS_FOCUS_DETECTOR.into();
        frame.detection = Some(DetectionSettings::HocusFocus {
            version: crate::star_detection::HocusFocusVersion::V4,
            knobs: None,
        });
        frame.star_count = 380;
        frame.avg_hfr = 2.1;
        let store = std::sync::Arc::new(store_with(vec![frame]));
        let metadata = r#"{"FileName":"light.fits","DetectedStars":416,"HFR":1.98,"FWHM":3.4}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(1, metadata, None);

        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);

        assert_eq!(
            metrics.scan_stars,
            Some(crate::sequence_analysis::StarMeasure {
                star_count: Some(380.0),
                hfr: Some(2.1)
            })
        );
        assert_eq!(metrics.fallback_stars, None);

        // Without Hocus Focus's FWHM, Auto would measure with N.I.N.A.'s
        // detector: the stored stars are not compared.
        let metadata = r#"{"FileName":"light.fits","DetectedStars":416,"HFR":1.98,"FWHM":"NaN"}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(1, metadata, None);
        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);
        assert_eq!(metrics.scan_stars, None);
    }

    #[test]
    fn a_scan_count_is_kept_apart_from_the_catalog_count() {
        let mut frame = entry(1, "light.fits");
        frame.detector = QUALITY_DETECTOR.into();
        frame.detector_version = QUALITY_DETECTOR_VERSION;
        frame.star_count = 600;
        frame.avg_hfr = 3.2;
        let store = std::sync::Arc::new(store_with(vec![frame]));
        let metadata = r#"{"FileName":"light.fits","DetectedStars":260,"HFR":1.9}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(1, metadata, None);

        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);

        assert_eq!(metrics.star_count, Some(260.0));
        assert_eq!(
            metrics.scan_stars,
            Some(crate::sequence_analysis::StarMeasure {
                star_count: Some(600.0),
                hfr: Some(3.2)
            })
        );
    }

    #[test]
    fn a_catalog_zero_yields_to_a_scan_that_found_stars() {
        let mut frame = entry(1, "light.fits");
        frame.detector = QUALITY_DETECTOR.into();
        frame.detector_version = QUALITY_DETECTOR_VERSION;
        frame.star_count = 450;
        let store = std::sync::Arc::new(store_with(vec![frame]));
        let metadata = r#"{"FileName":"light.fits","DetectedStars":0}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(1, metadata, None);

        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);

        assert_eq!(metrics.star_count, None);
        assert_eq!(metrics.scan_stars.unwrap().star_count, Some(450.0));
    }

    #[test]
    fn a_rescan_of_a_changed_file_replaces_what_the_old_scan_wrote_back() {
        let written = r#"{"DetectedStars":12,"PsfGuardQualitySource":"file:partial","PsfGuardQualityFields":["DetectedStars"]}"#;
        assert!(metadata_wants_star_fill(written));

        let updated = star_metrics_metadata_patch(written, 410, 2.4, Some("file:whole")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&updated).unwrap();

        assert_eq!(value["DetectedStars"], 410);
        assert_eq!(value["HFR"], 2.4);
        assert_eq!(value["PsfGuardQualitySource"], "file:whole");
        // The same scan again changes nothing.
        assert_eq!(
            star_metrics_metadata_patch(&updated, 410, 2.4, Some("file:whole")),
            None
        );
        // An early write-back recorded its source but not its fields.
        let early = r#"{"DetectedStars":12,"HFR":2.0,"PsfGuardQualitySource":"file:partial"}"#;
        let value: serde_json::Value = serde_json::from_str(
            &star_metrics_metadata_patch(early, 410, 2.4, Some("file:whole")).unwrap(),
        )
        .unwrap();
        assert_eq!(value["DetectedStars"], 410);
        // A scan with no source of its own leaves earlier values alone.
        let both = r#"{"DetectedStars":12,"HFR":2.0,"PsfGuardQualitySource":"file:partial","PsfGuardQualityFields":["DetectedStars","HFR"]}"#;
        assert_eq!(star_metrics_metadata_patch(both, 410, 2.4, None), None);
        // Values the capture software wrote are never replaced.
        let native = r#"{"DetectedStars":300,"HFR":1.8}"#;
        assert!(star_metrics_metadata_patch(native, 410, 2.4, Some("file:whole")).is_none());
    }

    #[test]
    fn scan_signal_to_noise_fills_the_scoring_dimension() {
        let mut frame = entry(7, "light.fits");
        frame.sky_noise_adu = Some(10.0);
        frame.zero_point = Some(crate::zero_point::ZeroPoint {
            magnitude: 20.0,
            stars: 40,
            spread: 0.03,
            version: crate::zero_point::ZERO_POINT_ALGORITHM_VERSION,
        });
        let store = std::sync::Arc::new(store_with(vec![frame]));
        let metadata = r#"{"FileName":"C:\\data\\light.fits"}"#;
        let mut metrics =
            crate::sequence_analysis::extract_metrics_from_metadata(7, metadata, None);
        assert_eq!(metrics.snr, None);
        crate::server::handlers::merge_spatial_metrics(&mut metrics, &store, metadata, None);
        assert_eq!(metrics.snr, Some(1.0e7));

        // A value the capture software recorded wins.
        let mut recorded = crate::sequence_analysis::extract_metrics_from_metadata(
            7,
            r#"{"FileName":"light.fits","SNR":42.0}"#,
            None,
        );
        crate::server::handlers::merge_spatial_metrics(&mut recorded, &store, metadata, None);
        assert_eq!(recorded.snr, Some(42.0));
    }

    #[test]
    fn a_zero_point_is_attempted_once_per_algorithm_version() {
        let mut frame = entry(1, "a.fits");
        assert!(!frame.wants_zero_point(), "nothing measured");
        frame.catalog.stars.push(crate::photometry::CatalogStar {
            x: 1.0,
            y: 1.0,
            flux: 10.0,
            aperture_flux: Some(10.0),
        });
        assert!(frame.wants_zero_point());
        let store = store_with(vec![frame]);
        let cache = tempfile::tempdir().unwrap();
        record_zero_points(&store, cache.path(), &[(1, None)]);
        let after = store.read().unwrap().metrics[&1].clone();
        assert!(!after.wants_zero_point(), "a failed attempt is remembered");
        assert_eq!(after.zero_point, None);
    }

    fn entry(image_id: i32, filename: &str) -> StoredSpatialMetrics {
        StoredSpatialMetrics {
            image_id,
            filename: filename.to_string(),
            source_revision: None,
            detector: String::new(),
            detector_version: 0,
            detection: Some(DetectionSettings::default()),
            frame: FrameFacts::default(),
            star_count: 4000,
            avg_hfr: 2.5,
            dead_cell_fraction: Some(0.1),
            star_uniformity: Some(0.7),
            bg_cell_spread: 0.05,
            bg_cell_max_dev: 0.04,
            median_adu: 1500.0,
            sky_noise_adu: None,
            zero_point: None,
            zero_point_version: 0,
            computed_at: 0,
            catalog: crate::photometry::FrameCatalog::default(),
            star_cell_counts: vec![],
            star_dead_cells: vec![],
            bg_cell_medians: vec![],
            grid_cols: 8,
            grid_rows: 6,
            width: 0,
            height: 0,
            exposure_s: None,
            bg_glow_max: 0.0,
            bg_glow_cells: vec![],
        }
    }

    #[test]
    fn valid_entry_requires_matching_filename() {
        let store = store_with(vec![entry(1, "a.fits")]);
        assert!(valid_entry(&store, 1, "a.fits").is_some());
        assert!(valid_entry(&store, 1, "renamed.fits").is_none());
        assert!(valid_entry(&store, 2, "a.fits").is_none());
    }

    #[test]
    fn complete_quality_entry_requires_current_photometry_inputs() {
        let legacy = entry(1, "legacy.fits");
        let mut current = entry(2, "current.fits");
        current.detector = QUALITY_DETECTOR.to_string();
        current.detector_version = QUALITY_DETECTOR_VERSION;
        current.width = 6248;
        current.height = 4176;
        current.star_cell_counts = vec![0.0; 48];
        current.bg_cell_medians = vec![1000.0; 48];
        let mut dimensions_only = entry(3, "dimensions-only.fits");
        dimensions_only.detector = QUALITY_DETECTOR.to_string();
        dimensions_only.detector_version = QUALITY_DETECTOR_VERSION;
        dimensions_only.width = 6248;
        dimensions_only.height = 4176;
        let store = store_with(vec![legacy, current, dimensions_only]);

        assert!(valid_quality_entry(&store, 1, "legacy.fits", FwhmEvidence::Absent).is_none());
        assert!(valid_quality_entry(&store, 2, "current.fits", FwhmEvidence::Absent).is_some());
        assert!(
            valid_quality_entry(&store, 3, "dimensions-only.fits", FwhmEvidence::Absent).is_none()
        );
    }

    #[test]
    fn complete_quality_entry_rejects_other_detector_versions() {
        let mut old = entry(1, "old.fits");
        old.detector = QUALITY_DETECTOR.to_string();
        old.detector_version = QUALITY_DETECTOR_VERSION.saturating_sub(1);
        old.width = 6248;
        old.height = 4176;
        old.star_cell_counts = vec![0.0; 48];
        old.bg_cell_medians = vec![1000.0; 48];

        let store = store_with(vec![old]);
        assert!(valid_quality_entry(&store, 1, "old.fits", FwhmEvidence::Absent).is_none());
    }

    #[test]
    fn a_queued_scan_shows_as_preparing_until_it_begins() {
        let store = store_with(vec![]);
        mark_preparing(&store, 5, None, false);
        let (progress, _) = progress_snapshot(&store);
        assert!(progress.running);
        assert_eq!(progress.stage, STAGE_PREPARING);
        // Another queued scan leaves the first one's progress alone.
        mark_preparing(&store, 6, None, true);
        assert_eq!(progress_snapshot(&store).0.target_id, Some(5));
        begin_scan(&store, 5, None, 10, 2, false);
        let (progress, _) = progress_snapshot(&store);
        assert_eq!(progress.stage, "spatial");
        assert_eq!(progress.total, 10);
        assert_eq!(progress.skipped_cached, 2);
        assert!(!progress.automatic);
        // A running scan is not ended as if it found nothing.
        end_preparing(&store);
        assert!(progress_snapshot(&store).0.running);
        finalize_scan(&store);
        mark_preparing(&store, 7, None, false);
        end_preparing(&store);
        assert!(!progress_snapshot(&store).0.running);
    }

    #[test]
    fn an_automatic_scan_says_what_it_waits_for() {
        let store = store_with(vec![]);
        set_waiting_for(&store, Some("a stack build"));
        assert_eq!(
            progress_snapshot(&store).0.waiting_for,
            None,
            "no scan runs to wait"
        );
        begin_scan(&store, 5, None, 10, 0, true);
        set_waiting_for(&store, Some("a stack build"));
        let (progress, _) = progress_snapshot(&store);
        assert!(progress.automatic);
        assert_eq!(progress.waiting_for.as_deref(), Some("a stack build"));
        set_waiting_for(&store, None);
        assert_eq!(progress_snapshot(&store).0.waiting_for, None);
    }

    #[test]
    fn metadata_star_metrics_fill_only_missing_keys() {
        // Header-first import: both keys absent → both filled.
        let imported = r#"{"FileName":"a.xisf","SessionId":0}"#;
        assert!(metadata_wants_star_fill(imported));
        let patched =
            star_metrics_metadata_patch(imported, 120, 2.5, Some("file:source-a")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&patched).unwrap();
        assert_eq!(value["DetectedStars"], 120);
        assert_eq!(value["HFR"], 2.5);
        assert_eq!(value["PsfGuardQualitySource"], "file:source-a");
        assert_eq!(
            value["PsfGuardQualityFields"],
            serde_json::json!(["DetectedStars", "HFR"])
        );
        assert_eq!(value["FileName"], "a.xisf", "existing keys must survive");

        // N.I.N.A. catalog: measurements present → untouched.
        let nina = r#"{"DetectedStars":300,"HFR":1.8}"#;
        assert!(!metadata_wants_star_fill(nina));
        assert!(star_metrics_metadata_patch(nina, 120, 2.5, None).is_none());

        // Null counts as missing (a writer may serialize unknowns as null).
        let with_null = r#"{"DetectedStars":null,"HFR":1.8}"#;
        assert!(metadata_wants_star_fill(with_null));
        let patched = star_metrics_metadata_patch(with_null, 120, 2.5, None).unwrap();
        let value: serde_json::Value = serde_json::from_str(&patched).unwrap();
        assert_eq!(value["DetectedStars"], 120);
        assert_eq!(value["HFR"], 1.8, "measured HFR must not be overwritten");

        let patched = star_metrics_metadata_patch(
            r#"{"DetectedStars":300}"#,
            120,
            2.5,
            Some("mapping:current"),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&patched).unwrap();
        assert_eq!(value["DetectedStars"], 300);
        assert_eq!(value["PsfGuardQualityFields"], serde_json::json!(["HFR"]));

        let first = star_metrics_metadata_patch("{}", 0, 0.0, Some("mapping:current")).unwrap();
        let second = star_metrics_metadata_patch(&first, 20, 2.0, Some("mapping:current")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&second).unwrap();
        assert_eq!(
            value["PsfGuardQualityFields"],
            serde_json::json!(["DetectedStars", "HFR"])
        );
    }

    #[test]
    fn metadata_star_metrics_fill_handles_edge_inputs() {
        // No detected stars: the count is a real measurement, HFR is not.
        let patched = star_metrics_metadata_patch("{}", 0, 0.0, None).unwrap();
        let value: serde_json::Value = serde_json::from_str(&patched).unwrap();
        assert_eq!(value["DetectedStars"], 0);
        assert!(value.get("HFR").is_none(), "no stars → no HFR measurement");

        // Unparsable or non-object metadata: nothing to check, nothing to fill.
        assert!(!metadata_wants_star_fill("not json"));
        assert!(star_metrics_metadata_patch("not json", 10, 2.0, None).is_none());
        assert!(!metadata_wants_star_fill("[1,2]"));
        assert!(star_metrics_metadata_patch("[1,2]", 10, 2.0, None).is_none());
    }

    #[test]
    fn persistence_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_with(vec![entry(1, "a.fits"), entry(2, "b.fits")]);
        persist(&store, dir.path());

        let fresh = RwLock::new(SpatialMetricsStore::default());
        ensure_loaded(&fresh, dir.path());
        assert!(valid_entry(&fresh, 1, "a.fits").is_some());
        assert!(valid_entry(&fresh, 2, "b.fits").is_some());
        // Loading is idempotent and tolerant of a missing file.
        ensure_loaded(&fresh, dir.path());
        let missing = RwLock::new(SpatialMetricsStore::default());
        ensure_loaded(&missing, Path::new("/nonexistent-dir-for-test"));
        assert_eq!(progress_snapshot(&missing).1, 0);
    }

    #[test]
    fn source_invalidation_removes_metrics_and_discards_in_flight_results() {
        let directory = tempfile::tempdir().unwrap();
        let mut old_entry = entry(7, "old.fits");
        old_entry.source_revision = Some("mapping-old".into());
        let store = store_with(vec![old_entry.clone()]);
        let item = ScanWorkItem {
            image_id: 7,
            filename: "old.fits".into(),
            fits_path: directory.path().join("old.fits"),
            source_generation: source_generation(&store, 7),
            source_revision: Some("mapping-old".into()),
            light_path: None,
            profile_id: None,
            captured_at: None,
            fwhm: FwhmEvidence::Absent,
        };

        assert!(invalidate_image_source(&store, directory.path(), 7));
        assert!(!store.read().unwrap().metrics.contains_key(&7));
        assert!(!record_scan_entry_if_current(
            &store,
            &item,
            old_entry.clone()
        ));
        assert_eq!(source_generation(&store, 7), 1);
        persist(&store_with(vec![old_entry]), directory.path());
        let restarted = RwLock::new(SpatialMetricsStore::default());
        ensure_loaded(&restarted, directory.path());
        assert!(valid_quality_entry_for_source(
            &restarted,
            7,
            "old.fits",
            Some("mapping-new"),
            FwhmEvidence::Absent
        )
        .is_none());

        let mut current_entry = entry(7, "old.fits");
        current_entry.source_revision = Some("mapping-new".into());
        let current_item = ScanWorkItem {
            source_generation: source_generation(&store, 7),
            source_revision: Some("mapping-new".into()),
            ..item
        };
        assert!(record_scan_entry_if_current(
            &store,
            &current_item,
            current_entry
        ));
        persist(&store, directory.path());
        let restarted = RwLock::new(SpatialMetricsStore::default());
        ensure_loaded(&restarted, directory.path());
        assert!(restarted.read().unwrap().metrics.contains_key(&7));
    }
}
