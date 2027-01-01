//! What moonlight costs a rig's narrowband filters in exposure time.
//!
//! Each rig is measured on its own frames: the quality scan keeps every
//! frame's background noise, and the catalog says where and when it was
//! taken. The same filter costs several times more at a dark site than under
//! city light, so no value is carried from one rig to another. A filter the
//! rig has not used in moonlight is estimated from its other filters, and
//! says so.
//!
//! The work is arithmetic on one rig's rows, a second or two for a large
//! catalog, and is answered in place. It runs as `Viewed` work on leased
//! workers, and the measurement is kept until the frames change.

use super::feasibility::{FeasibilityError, DARK_BELOW_DEGREES, STEP_MS};
use super::visible_sky::StopWhenDropped;
use super::*;
use crate::host::{FrameNoise, Host};
use psf_guard_director_core::{
    bandpass::{bandpass_for_filter, Bandpass, BandpassKind},
    moon::{
        light::{MoonlightResponse, SkyInstant},
        response::{measure, Measured, Observation},
    },
    night::{NightDate, EARLIEST_START_MS, LATEST_START_MS},
    visibility::{IcrsPosition, Site},
};
use psf_guard_director_meta::moonlight::{FilterResponse, RigMoonlight};
use psf_stacking::concurrency::{plan_workers, ComputePool, Priority, Stop};
use psf_stacking::ids::{DatabaseId, ImageId};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often waiting work looks for a person's work to end.
const NAP: Duration = Duration::from_millis(50);
const YEAR_SECONDS: i64 = 365 * 86_400;
/// How many years of frames to look back through, from the filter's newest.
/// The last year alone is used when it holds enough moonlight, because a
/// filter, camera or site may have changed before it.
const MOST_YEARS: i64 = 3;
/// How low the Sun must be for a frame to count: no twilight is left.
const ASTRONOMICAL_DARK_DEGREES: f64 = -18.0;
/// Frames lower than this are left out of the measurement.
const LOWEST_FRAME_DEGREES: f64 = 25.0;
/// The Moon near the horizon is dimmed by more air than the model counts
/// well, so frames under it are left out. One that is down is fine.
const LOWEST_MOON_DEGREES: f64 = 8.0;

/// How much more moonlight a filter takes in than H-alpha does on the same
/// rig, for estimating one filter from another: the median of five rigs,
/// each with a matching set of narrowband filters.
fn relative_moonlight(bandpass: &Bandpass) -> Option<f64> {
    match bandpass.id.as_str() {
        "h_alpha" | "sii" => Some(1.0),
        "oiii" => Some(2.6),
        _ => None,
    }
}

#[derive(Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
#[ts(rename = "DirectorMoonlightRequest")]
pub struct Request {
    /// The sky the rig points at.
    position: IcrsPosition,
    /// The night under way at this instant; now when absent.
    #[serde(default)]
    #[ts(optional = nullable)]
    start_ms: Option<u64>,
}

/// Where a filter's response comes from.
#[derive(Clone, Debug, Serialize, PartialEq, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(rename = "DirectorMoonlightBasis")]
pub enum Basis {
    /// The filter's own frames, taken in moonlight and without it.
    Measured,
    /// The filter's own dark frames, and how another filter of the rig
    /// responds to moonlight.
    Estimated { from: String },
}

/// What moonlight costs one filter of a rig.
#[derive(Clone, Debug, Serialize, ts_rs::TS)]
#[ts(rename = "DirectorFilterMoonlight")]
pub struct FilterMoonlight {
    pub filter_name: String,
    pub exposure_seconds: f64,
    /// Scanned frames the measurement used, and how many were moonlit.
    pub frames: usize,
    pub moonlit_frames: usize,
    /// `None` until there are enough frames to tell.
    pub response: Option<MoonlightResponse>,
    pub basis: Option<Basis>,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorMoonlightTonight")]
struct Tonight {
    #[serde(flatten)]
    filter: FilterMoonlight,
    /// At each step from `start_ms`, how many times longer to expose than
    /// with the Moon down. `None` while it is light, and where the model
    /// does not reach: low targets, and close to the Moon.
    penalties: Vec<Option<f64>>,
}

/// Predicted from the Moon's place and the rig's own frames. It never says
/// anything about a frame, and never rejects one.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorMoonlight")]
pub struct View {
    rig: NamedIdentity,
    start_ms: u64,
    step_ms: u64,
    /// The rig's narrowband filters, by name.
    filters: Vec<Tonight>,
}

/// What a measurement was made from. The same frames, scans and site give
/// the same answer.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Evidence {
    frames: i64,
    newest: i64,
    grades: i64,
    scans: usize,
    newest_scan: i64,
    site: [u64; 3],
}

/// The measurements kept across requests, one per catalog.
#[derive(Default)]
pub struct Kept {
    measurements: Mutex<HashMap<DatabaseId, KeptMeasurement>>,
    /// Rigs being measured for their program now.
    running: Mutex<BTreeSet<Uuid>>,
}

impl Kept {
    fn running(&self) -> MutexGuard<'_, BTreeSet<Uuid>> {
        // A poisoned lock still holds a usable set.
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct KeptMeasurement {
    evidence: Evidence,
    filters: Arc<Vec<FilterMoonlight>>,
}

/// Frames one fit may compare: one filter with one set of camera settings.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Setup {
    filter_name: String,
    exposure_ms: u64,
    camera: Camera,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Camera {
    gain: Option<i64>,
    offset: Option<i64>,
    binning: Option<String>,
}

struct Frame {
    setup: Setup,
    target: i64,
    position: IcrsPosition,
    taken: i64,
    noise_variance: f64,
}

/// A narrowband filter's frames that carry a noise, and the filters seen.
fn read_frames(
    connection: &rusqlite::Connection,
    noise: &HashMap<ImageId, FrameNoise>,
) -> rusqlite::Result<(Vec<String>, Vec<Frame>)> {
    let mut statement = connection.prepare(
        "SELECT i.Id, i.targetId, i.acquireddate, i.filtername, i.metadata, t.ra, t.dec
         FROM acquiredimage i JOIN target t ON t.Id = i.targetId
         WHERE i.gradingStatus IS NOT 2 AND i.acquireddate IS NOT NULL
           AND i.filtername IS NOT NULL",
    )?;
    let mut rows = statement.query([])?;
    let mut narrowband: BTreeMap<String, bool> = BTreeMap::new();
    let mut frames = Vec::new();
    while let Some(row) = rows.next()? {
        let filter_name: String = row.get(3)?;
        let wanted = *narrowband
            .entry(filter_name.clone())
            .or_insert_with(|| bandpass_for_filter(&filter_name).kind == BandpassKind::Narrowband);
        if !wanted {
            continue;
        }
        let Some(measured) = noise.get(&ImageId(row.get(0)?)) else {
            continue;
        };
        let metadata: Option<String> = row.get(4)?;
        let Some(metadata) = metadata
            .as_deref()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        else {
            continue;
        };
        // A noise measured from a file the row no longer names is not its.
        if psf_guard_quality::nina_metadata::filename_from_value(&metadata).as_deref()
            != Some(measured.filename.as_str())
        {
            continue;
        }
        let Some(exposure) = metadata["ExposureDuration"]
            .as_f64()
            .filter(|seconds| seconds.is_finite() && *seconds >= 1.0 && *seconds <= 86_400.0)
        else {
            continue;
        };
        let (Some(ra_hours), Some(dec_degrees)) =
            (row.get::<_, Option<f64>>(5)?, row.get::<_, Option<f64>>(6)?)
        else {
            continue;
        };
        let Some((ra_degrees, dec_degrees)) =
            psf_guard_quality::astrometry::target_scheduler_coordinates(ra_hours, dec_degrees)
        else {
            continue;
        };
        frames.push(Frame {
            setup: Setup {
                filter_name,
                exposure_ms: (exposure * 1000.0).round() as u64,
                camera: Camera {
                    gain: metadata["Gain"].as_i64(),
                    offset: metadata["Offset"].as_i64(),
                    binning: metadata["Binning"].as_str().map(str::to_owned),
                },
            },
            target: row.get(1)?,
            position: IcrsPosition {
                ra_degrees,
                dec_degrees,
            },
            taken: row.get(2)?,
            noise_variance: measured.sky_noise_adu * measured.sky_noise_adu,
        });
    }
    let filters = narrowband
        .into_iter()
        .filter_map(|(name, narrowband)| narrowband.then_some(name))
        .collect();
    Ok((filters, frames))
}

/// The sky a frame was taken under, halfway through its exposure. `None`
/// when it says nothing of moonlight: taken in twilight, low, or outside
/// the model.
fn observation(frame: &Frame, site: Site) -> Option<Observation> {
    let middle = u64::try_from(frame.taken.checked_mul(1000)?)
        .ok()?
        .checked_add(frame.setup.exposure_ms / 2)?;
    if !(EARLIEST_START_MS..=LATEST_START_MS).contains(&middle) {
        return None;
    }
    let instant = SkyInstant::at(site, middle)?;
    if instant.sun_altitude_degrees > ASTRONOMICAL_DARK_DEGREES {
        return None;
    }
    let sky = instant.over(frame.position)?;
    if sky.target_altitude_degrees < LOWEST_FRAME_DEGREES
        || (sky.moon_altitude_degrees > 0.0 && sky.moon_altitude_degrees < LOWEST_MOON_DEGREES)
    {
        return None;
    }
    let night = NightDate::at(middle, site.longitude_degrees)?;
    Some(Observation {
        target: frame.target,
        night: (night.span(site.longitude_degrees).start_ms / 3_600_000) as i64,
        moonlight: sky.moonlight()?,
        dark_sky: sky.dark_sky()?,
        noise_variance: frame.noise_variance,
    })
}

/// Each filter's response, from the settings it has the most recent frames
/// with. Runs on the calling thread's pool.
fn responses(filters: Vec<String>, frames: Vec<Frame>, site: Site) -> Vec<FilterMoonlight> {
    let mut newest: HashMap<&str, i64> = HashMap::new();
    for frame in &frames {
        let entry = newest.entry(&frame.setup.filter_name).or_insert(i64::MIN);
        *entry = (*entry).max(frame.taken);
    }
    let within = |frame: &Frame, years: i64| {
        frame.taken >= newest[frame.setup.filter_name.as_str()].saturating_sub(years * YEAR_SECONDS)
    };
    let mut recent: BTreeMap<&Setup, usize> = BTreeMap::new();
    for frame in frames.iter().filter(|frame| within(frame, 1)) {
        *recent.entry(&frame.setup).or_default() += 1;
    }
    let mut chosen: BTreeMap<&str, (&Setup, usize)> = BTreeMap::new();
    for (setup, count) in recent {
        let best = chosen.entry(&setup.filter_name).or_insert((setup, count));
        if count > best.1 {
            *best = (setup, count);
        }
    }
    let measured: BTreeMap<&str, (&Setup, Option<Measured>)> = chosen
        .into_par_iter()
        .map(|(filter, (setup, _))| {
            let over = |years| {
                let observations: Vec<Observation> = frames
                    .par_iter()
                    .filter(|frame| frame.setup == *setup && within(frame, years))
                    .filter_map(|frame| observation(frame, site))
                    .collect();
                measure(&observations)
            };
            let last_year = over(1);
            let found = (1..=MOST_YEARS)
                .map(|years| if years == 1 { last_year } else { over(years) })
                .find(|found| found.is_some_and(|f| f.moonlight_variance.is_some()))
                .unwrap_or(last_year);
            (filter, (setup, found))
        })
        .collect();
    filters
        .iter()
        .map(|filter_name| {
            let Some((setup, measured_here)) = measured.get(filter_name.as_str()) else {
                return FilterMoonlight {
                    filter_name: filter_name.clone(),
                    exposure_seconds: 0.0,
                    frames: 0,
                    moonlit_frames: 0,
                    response: None,
                    basis: None,
                };
            };
            let found = measured_here.and_then(|own| match own.moonlight_variance {
                Some(variance) => Some((own.response(variance)?, Basis::Measured)),
                None => {
                    let (variance, from) = estimated(filter_name, setup, &measured)?;
                    Some((own.response(variance)?, Basis::Estimated { from }))
                }
            });
            let (response, basis) = found.unzip();
            FilterMoonlight {
                filter_name: filter_name.clone(),
                exposure_seconds: setup.exposure_ms as f64 / 1000.0,
                frames: measured_here.map_or(0, |own| own.frames),
                moonlit_frames: measured_here.map_or(0, |own| own.moonlit_frames),
                response,
                basis,
            }
        })
        .collect()
}

/// What moonlight would add to this filter's noise, from the rig's filter
/// with the most moonlit frames at the same camera settings.
fn estimated(
    filter_name: &str,
    setup: &Setup,
    measured: &BTreeMap<&str, (&Setup, Option<Measured>)>,
) -> Option<(f64, String)> {
    let wanted = relative_moonlight(&bandpass_for_filter(filter_name))?;
    measured
        .iter()
        .filter(|(name, (other, _))| **name != filter_name && other.camera == setup.camera)
        .filter_map(|(name, (other, found))| {
            let found = found.as_ref()?;
            let relative = relative_moonlight(&bandpass_for_filter(name))?;
            // Light adds up over an exposure, and so does its variance.
            let exposures = setup.exposure_ms as f64 / other.exposure_ms as f64;
            let variance = found.moonlight_variance? * wanted / relative * exposures;
            Some((found.moonlit_frames, variance, name.to_string()))
        })
        .max_by_key(|(frames, _, _)| *frames)
        .map(|(_, variance, name)| (variance, name))
}

fn evidence(
    connection: &rusqlite::Connection,
    noise: &HashMap<ImageId, FrameNoise>,
    site: Site,
) -> rusqlite::Result<Evidence> {
    let (frames, newest, grades) = connection.query_row(
        "SELECT count(*), coalesce(max(Id), 0), coalesce(sum(gradingStatus IS 2), 0) FROM acquiredimage",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(Evidence {
        frames,
        newest,
        grades,
        scans: noise.len(),
        newest_scan: noise.values().map(|n| n.computed_at).max().unwrap_or(0),
        site: [
            site.latitude_degrees.to_bits(),
            site.longitude_degrees.to_bits(),
            site.elevation_meters.to_bits(),
        ],
    })
}

/// How each narrowband filter in `catalog` responds to moonlight at `site`,
/// kept from the last request while its frames are the same. `stop` is asked
/// for once the caller has gone.
pub fn filter_responses<S: Host>(
    state: &S,
    service: &Service,
    catalog: &Arc<dyn Catalog>,
    site: Site,
    stop: &Stop,
) -> Result<Arc<Vec<FilterMoonlight>>, Error> {
    let noise = catalog.frame_noise();
    let id = catalog.catalog().id.clone();
    let connection = catalog.catalog().reader();
    let failed = |error: rusqlite::Error| {
        tracing::warn!(%error, catalog = %id, "frames could not be read for moonlight");
        Error::Internal
    };
    let evidence = evidence(&connection, &noise, site).map_err(failed)?;
    let kept = &service.moonlight.measurements;
    if let Some(known) = kept.lock().unwrap_or_else(|e| e.into_inner()).get(&id)
        && known.evidence == evidence
    {
        return Ok(known.filters.clone());
    }
    drop(connection);
    let running = state.wait_for_interactive_work_unless(NAP, || stop.requested(), |_| {});
    if !running || stop.requested() {
        tracing::debug!(catalog = %id, "moonlight left unmeasured: its request has gone");
        return Err(Error::Internal);
    }
    let (filters, frames) = read_frames(&catalog.catalog().reader(), &noise).map_err(failed)?;
    let budget = plan_workers(None, &state.worker_policy(), Priority::Viewed, None);
    let lease = state.lease_workers(Priority::Viewed, budget.workers);
    let pool = ComputePool::take("moonlight", lease.workers).map_err(|error| {
        tracing::error!(%error, "no pool to measure moonlight");
        Error::Internal
    })?;
    let found = Arc::new(pool.install(|| responses(filters, frames, site)));
    kept.lock().unwrap_or_else(|e| e.into_inner()).insert(
        id,
        KeptMeasurement {
            evidence,
            filters: found.clone(),
        },
    );
    Ok(found)
}

/// What is known now of how the rig's filters respond to moonlight: the last
/// measurement of its database since the server started, else the saved one.
/// Nothing is measured here.
pub(crate) fn known(
    service: &Service,
    store: &MetaStore,
    rig: Uuid,
    database: &DatabaseId,
) -> Result<Option<RigMoonlight>, Error> {
    let kept = &service.moonlight.measurements;
    let latest = kept
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(database)
        .map(|known| known.filters.clone());
    match latest {
        Some(filters) => Ok(Some(saved(&filters, now_ms()))),
        None => Ok(store.rig_moonlight(rig)?),
    }
}

/// How long a saved measurement serves the rig's program. One more night of
/// frames barely moves it, and a new one makes the rig take a new program.
const SAVED_FOR_MS: u64 = 24 * 3_600_000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// What the rig's program uses of a measurement.
fn saved(filters: &[FilterMoonlight], measured_at_ms: u64) -> RigMoonlight {
    RigMoonlight {
        measured_at_ms,
        filters: filters
            .iter()
            .filter_map(|filter| {
                Some(FilterResponse {
                    filter_name: filter.filter_name.clone(),
                    response: filter.response?,
                })
            })
            .collect(),
    }
}

/// Measure the rig again for its program, beside the request, when one of
/// its activated plans has a moonlight limit and the saved measurement is
/// missing or old. A program issued before the first measurement ends has no
/// moonlight rules; the rig's next check-in reports the new one.
pub(crate) fn remeasure_when_due<S: Host>(
    state: &Arc<S>,
    service: &Arc<Service>,
    rig: Uuid,
    catalog_id: Uuid,
) {
    if !service.moonlight.running().insert(rig) {
        return;
    }
    let (state, service) = (state.clone(), service.clone());
    let measuring = Measuring {
        service: service.clone(),
        rig,
    };
    tokio::spawn(async move {
        let _measuring = measuring;
        if let Err(error) = remeasure(&state, &service, rig, catalog_id).await {
            tracing::warn!(?error, %rig, "the rig's moonlight was not measured");
        }
    });
}

/// Lets the rig be measured again once this measurement ends, however it
/// ends.
struct Measuring {
    service: Arc<Service>,
    rig: Uuid,
}

impl Drop for Measuring {
    fn drop(&mut self) {
        self.service.moonlight.running().remove(&self.rig);
    }
}

async fn remeasure<S: Host>(
    state: &Arc<S>,
    service: &Arc<Service>,
    rig: Uuid,
    catalog_id: Uuid,
) -> Result<(), Error> {
    let due = move |store: &MetaStore| {
        let limited = store
            .activations_for_rig(rig)?
            .iter()
            .flat_map(|activation| &activation.rigs)
            .filter(|entry| entry.rig_id == rig)
            .any(|entry| entry.plans.iter().any(|p| p.moonlight_limit.is_some()));
        let old = store
            .rig_moonlight(rig)?
            .is_none_or(|saved| now_ms().saturating_sub(saved.measured_at_ms) > SAVED_FOR_MS);
        if !limited || !old {
            return Ok(None);
        }
        let profile = store.rig_profile(rig)?;
        Ok::<_, Error>(store.rig_site(rig, profile.as_ref())?.location)
    };
    let Some(site) = service.clone().with_reader(due).await? else {
        return Ok(());
    };
    let catalogs = state.all_databases();
    let Some(catalog) = identified_catalogs(&catalogs, service.instance_id)
        .get(catalog_id)
        .cloned()
    else {
        return Ok(());
    };
    let filters = {
        let (state, service) = (state.clone(), service.clone());
        blocking(move || filter_responses(&*state, &service, &catalog, site, &Stop::new()))
            .await??
    };
    let measured = saved(&filters, now_ms());
    service
        .clone()
        .with_writer(move |store| Ok(store.save_rig_moonlight(rig, &measured)?))
        .await
}

/// Tonight's cost of moonlight for each narrowband filter of a rig, for one
/// place in the sky.
pub async fn tonight<S: Host>(
    State(state): State<Arc<S>>,
    Path(rig_id): Path<Uuid>,
    Json(request): Json<Request>,
) -> Result<Json<ApiResponse<View>>, FeasibilityError> {
    let service = enabled(&state)?;
    let position = request.position;
    if !(0.0..360.0).contains(&position.ra_degrees)
        || !(-90.0..=90.0).contains(&position.dec_degrees)
    {
        return Err(Error::Invalid.into());
    }
    let asked_ms = request.start_ms.unwrap_or_else(now_ms);
    if !(EARLIEST_START_MS..=LATEST_START_MS).contains(&asked_ms) {
        return Err(Error::Invalid.into());
    }
    let catalogs = state.all_databases();
    let instance = service.instance_id;
    let (rig, site, catalog) = service
        .clone()
        .with_reader(move |store| {
            let rig = store.rig(rig_id)?.ok_or(Error::Missing)?;
            let profile = store.rig_profile(rig_id)?;
            let site = store.rig_site(rig_id, profile.as_ref())?.location;
            let mut own = None;
            for (identity, catalog) in identified_catalogs(&catalogs, instance).iter() {
                if store
                    .catalog_rig(identity.id)?
                    .is_some_and(|binding| binding.rig.id == rig_id)
                {
                    own = Some(catalog.clone());
                    break;
                }
            }
            Ok::<_, Error>((rig, site, own))
        })
        .await?;
    let Some(site) = site else {
        return Err(FeasibilityError::NotReady(format!(
            "{} has no location. Choose a Planning site in Rig setup.",
            rig.name
        )));
    };
    let start_ms = NightDate::at(asked_ms, site.longitude_degrees)
        .ok_or(Error::Invalid)?
        .span(site.longitude_degrees)
        .start_ms;
    let filters = match catalog {
        Some(catalog) => {
            let stop = Stop::new();
            let _gone = StopWhenDropped(stop.clone());
            blocking(move || filter_responses(&state, &service, &catalog, site, &stop)).await??
        }
        None => Arc::default(),
    };
    let filters = blocking(move || penalties(&filters, site, position, start_ms)).await?;
    Ok(Json(ApiResponse::success(View {
        rig,
        start_ms,
        step_ms: STEP_MS,
        filters,
    })))
}

/// Each filter's penalty through the night that opens at `start_ms`.
fn penalties(
    filters: &[FilterMoonlight],
    site: Site,
    position: IcrsPosition,
    start_ms: u64,
) -> Vec<Tonight> {
    let skies: Vec<_> = (0..=86_400_000 / STEP_MS)
        .map(|step| {
            SkyInstant::at(site, start_ms + step * STEP_MS)
                .filter(|sky| sky.sun_altitude_degrees < DARK_BELOW_DEGREES)
                .and_then(|sky| sky.over(position))
        })
        .collect();
    filters
        .iter()
        .map(|filter| Tonight {
            penalties: skies
                .iter()
                .map(|sky| filter.response?.penalty(sky.as_ref()?))
                .collect(),
            filter: filter.clone(),
        })
        .collect()
}

/// The types of this module's requests and answers, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Request>(),
        declaration::<View>(),
        declaration::<Basis>(),
        declaration::<FilterMoonlight>(),
        declaration::<Tonight>(),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: Site = Site {
        latitude_degrees: 35.0,
        longitude_degrees: -120.0,
        elevation_meters: 300.0,
    };

    fn setup(filter: &str, exposure_ms: u64) -> Setup {
        Setup {
            filter_name: filter.into(),
            exposure_ms,
            camera: Camera {
                gain: Some(100),
                offset: Some(30),
                binning: Some("1x1".into()),
            },
        }
    }

    /// Frames every 20 minutes over 60 nights from 2026-09-01, with the
    /// noise `dark + response × moonlight` predicts. `moonlit` false keeps
    /// the rig off the filter while the Moon is up.
    fn frames(setup: &Setup, dark: f64, response: f64, moonlit: bool) -> Vec<Frame> {
        let position = IcrsPosition {
            ra_degrees: 340.0,
            dec_degrees: 50.0,
        };
        (0..60 * 72)
            .filter_map(|n| {
                let mut frame = Frame {
                    setup: setup.clone(),
                    target: 1,
                    position,
                    taken: 1_788_220_800 + n * 1200,
                    noise_variance: 1.0,
                };
                let seen = observation(&frame, SITE)?;
                if !moonlit && seen.moonlight > 0.0 {
                    return None;
                }
                frame.noise_variance = dark + response * seen.moonlight + (n % 5) as f64 * 0.1;
                Some(frame)
            })
            .collect()
    }

    fn named<'a>(found: &'a [FilterMoonlight], name: &str) -> &'a FilterMoonlight {
        found.iter().find(|f| f.filter_name == name).unwrap()
    }

    #[test]
    fn a_filter_used_in_moonlight_is_measured() {
        let found = responses(
            vec!["Ha".into()],
            frames(&setup("Ha", 300_000), 30.0, 9.0, true),
            SITE,
        );
        let ha = named(&found, "Ha");
        assert_eq!(ha.basis, Some(Basis::Measured));
        assert!(
            (ha.response.unwrap().moonlight - 0.3).abs() < 0.02,
            "{ha:?}"
        );
        assert!(ha.moonlit_frames > 100, "{ha:?}");
        assert_eq!(ha.exposure_seconds, 300.0);
    }

    #[test]
    fn a_filter_kept_to_dark_hours_is_estimated_from_another() {
        let mut all = frames(&setup("Ha", 300_000), 30.0, 9.0, true);
        // Twice the exposure takes in twice the light.
        all.extend(frames(&setup("OIII", 600_000), 26.0, 0.0, false));
        let found = responses(vec!["Ha".into(), "OIII".into()], all, SITE);
        let oiii = named(&found, "OIII");
        assert_eq!(oiii.basis, Some(Basis::Estimated { from: "Ha".into() }));
        assert_eq!(oiii.moonlit_frames, 0);
        let expected = 9.0 * 2.6 * 2.0 / 26.0;
        let moonlight = oiii.response.unwrap().moonlight;
        assert!((moonlight - expected).abs() < 0.1, "{oiii:?}");
    }

    #[test]
    fn an_older_year_is_used_when_the_last_has_no_moonlight() {
        let ha = setup("Ha", 300_000);
        let mut all = frames(&ha, 30.0, 9.0, false);
        let mut older = frames(&ha, 30.0, 9.0, true);
        // Two years back the same hours had other moonlight, so the noise is
        // worked out again.
        for frame in &mut older {
            frame.taken -= 700 * 86_400;
        }
        older.retain_mut(|frame| match observation(frame, SITE) {
            Some(seen) => {
                frame.noise_variance = 30.0 + 9.0 * seen.moonlight;
                true
            }
            None => false,
        });
        assert_eq!(
            named(
                &responses(vec!["Ha".into()], frames(&ha, 30.0, 9.0, false), SITE),
                "Ha"
            )
            .response,
            None
        );
        all.extend(older);
        let found = responses(vec!["Ha".into()], all, SITE);
        assert_eq!(named(&found, "Ha").basis, Some(Basis::Measured));
    }

    #[test]
    fn another_camera_setting_lends_no_estimate() {
        let mut other_gain = setup("Ha", 300_000);
        other_gain.camera.gain = Some(0);
        let mut all = frames(&other_gain, 30.0, 9.0, true);
        all.extend(frames(&setup("OIII", 300_000), 26.0, 0.0, false));
        let found = responses(vec!["Ha".into(), "OIII".into(), "SII".into()], all, SITE);
        assert_eq!(named(&found, "OIII").response, None);
        // A filter with no scanned frames is listed, with nothing known.
        assert_eq!(named(&found, "SII").response, None);
        assert_eq!(named(&found, "SII").frames, 0);
    }

    #[test]
    fn penalties_are_drawn_only_while_it_is_dark() {
        let filter = FilterMoonlight {
            filter_name: "Ha".into(),
            exposure_seconds: 300.0,
            frames: 100,
            moonlit_frames: 50,
            response: Some(MoonlightResponse {
                moonlight: 0.3,
                sky: 0.5,
            }),
            basis: Some(Basis::Measured),
        };
        // Noon at 120 W on 2026-09-26, the day of the full Moon.
        let start = 1_790_452_800_000;
        let position = IcrsPosition {
            ra_degrees: 340.0,
            dec_degrees: 50.0,
        };
        let night = penalties(&[filter], SITE, position, start);
        let values = &night[0].penalties;
        assert_eq!(values.len(), 289);
        assert_eq!(values[0], None);
        let midnight = values[144].unwrap();
        assert!(midnight > 1.5 && midnight < 6.0, "{midnight}");
    }
}
