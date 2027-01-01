//! Night-by-night feasibility for a project at each rig that could shoot
//! it: dark hours, hours the target sits inside the limits Target Scheduler
//! will apply there, the Moon, and the curves behind the first night.
//! Planning estimates from the shared core; the rig still decides at
//! dispatch time.

use super::night_plans::{runtime_of, Runtime};
use super::rig_availability::{NightAvailability, RigConditions};
use super::*;
use crate::Host;
use psf_guard_director_core::{
    moon::rule::MoonlightRule,
    night::{
        night_curve, night_curve_under, night_summary, night_summary_under, FilterMoon, Night,
        NightCurve, NightDate, NightRequest, NightTarget, EARLIEST_START_MS, LATEST_START_MS,
    },
    visibility::{AltitudeLimits, Horizon, IcrsPosition, Site},
    windows::{Interval, MeridianExclusion},
};
use psf_guard_director_meta::{
    activation::ActivatedRig,
    moonlight::RigMoonlight,
    plan::{Contribution, Goal, PlanDraft},
    preferences::SchedulingValues,
    profile::{Limits, RigProfile},
};
use rusqlite::OptionalExtension;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_NIGHTS: u32 = 7;
/// The sample step of every night's hours: feasibility, night plans, a
/// rig's availability and the visible sky count with the same one, so
/// their hours agree.
pub const STEP_MS: u64 = 300_000;
/// How far below the horizon the Sun is when those count the sky as dark.
pub const DARK_BELOW_DEGREES: f64 = -12.0;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorFeasibilityRequest")]
pub struct Request {
    #[serde(default)]
    #[ts(optional = nullable)]
    nights: Option<u32>,
    /// The center to evaluate; defaults to the saved framing's center. A
    /// rig framed on a center of its own is timed there instead.
    #[serde(default)]
    #[ts(optional = nullable)]
    center: Option<IcrsPosition>,
    /// Centers of rigs framed on a center of their own, as the framing view
    /// has them now, saved or not; a rig not named here uses its saved one.
    #[serde(default)]
    #[ts(as = "Option<BTreeMap<Uuid, IcrsPosition>>", optional)]
    rig_centers: BTreeMap<Uuid, IcrsPosition>,
    // Unsaved comet framing. Keep the nucleus separate from the camera aim.
    #[serde(default)]
    #[ts(optional = nullable)]
    target_name: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    panel_center: Option<IcrsPosition>,
    #[serde(default)]
    #[ts(as = "Option<BTreeMap<Uuid, IcrsPosition>>", optional)]
    rig_panel_centers: BTreeMap<Uuid, IcrsPosition>,
    #[serde(default)]
    #[ts(optional = nullable)]
    start_ms: Option<u64>,
}

/// The limits a rig's nights were timed with: the rig profile's and the
/// plan's resolved scheduling limits, the tighter of each.
#[derive(Serialize, ts_rs::TS)]
struct AppliedLimits {
    minimum_altitude_degrees: f64,
    maximum_altitude_degrees: f64,
    /// The rig's pause around the meridian.
    meridian_exclusion: MeridianExclusion,
    /// Degrees the plan adds to the custom horizon.
    horizon_offset_degrees: f64,
    /// Minutes either side of the meridian the plan images in; 0 is off.
    meridian_window_minutes: u32,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorRigFeasibility")]
struct RigFeasibility {
    rig: NamedIdentity,
    catalog_name: String,
    site: Site,
    /// Where this rig was timed: its own framing's center, else the shared one.
    center: IcrsPosition,
    /// Whether the nights follow a custom horizon: the plan turns it on and
    /// the rig or its site has one.
    custom_horizon: bool,
    limits: AppliedLimits,
    nights: Vec<Night>,
    /// Each night's availability: the marks for the rig and its site, and
    /// the site's forecast. Alongside `nights`, one for one.
    availability: Vec<NightAvailability>,
    /// The first night in full, for the altitude chart.
    curve: NightCurve,
    /// Hours this rig still owes the plan: its enabled contributions' goals
    /// less the frames already accepted.
    hours_needed: Option<f64>,
    /// How many nights until it is done, counting each night's available
    /// hours with the target up, and nights past these as clear. The rig's
    /// other plans are not counted; `/projection` counts them.
    nights_to_complete: Option<u32>,
    /// Whether the plan has this rig ticked; unticked rigs still show.
    in_plan: bool,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorFeasibility")]
pub struct View {
    center: IcrsPosition,
    target_name: String,
    nights: u32,
    rigs: Vec<RigFeasibility>,
    warnings: Vec<String>,
}

pub enum FeasibilityError {
    Api(Error),
    Rejected(String),
    NotReady(String),
}
impl From<Error> for FeasibilityError {
    fn from(error: Error) -> Self {
        Self::Api(error)
    }
}
impl From<StoreError> for FeasibilityError {
    fn from(error: StoreError) -> Self {
        Self::Api(error.into())
    }
}
impl IntoResponse for FeasibilityError {
    fn into_response(self) -> Response {
        match self {
            Self::Api(error) => error.into_response(),
            Self::Rejected(message) => (
                StatusCode::BAD_REQUEST,
                Json(ApiResponse::<()>::error(message)),
            )
                .into_response(),
            Self::NotReady(message) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ApiResponse::<()>::error(message)),
            )
                .into_response(),
        }
    }
}

pub async fn evaluate<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
    Json(request): Json<Request>,
) -> Result<Json<ApiResponse<View>>, FeasibilityError> {
    let service = enabled(&state)?;
    let nights = request.nights.unwrap_or(DEFAULT_NIGHTS);
    if nights == 0 || nights > 14 {
        return Err(Error::Invalid.into());
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let start_ms = request.start_ms.unwrap_or(now_ms);
    // The core times nights only in these years; past them the sums overflow.
    if !(EARLIEST_START_MS..=LATEST_START_MS).contains(&start_ms) {
        return Err(FeasibilityError::Rejected(
            "start_ms must fall between 1970-01-02 and 2099-01-01.".into(),
        ));
    }
    let catalogs: Vec<_> = state.all_databases();
    let orbits = super::comet_track::CometOrbits::load(state.astrometry());
    let view = service.clone().with_reader(move |store| {
        // This holds one reader slot for as long as the night curves take;
        // writes and other reads go on beside it.
        store.project(id)?.ok_or(Error::Missing)?;
        let framing = store.framing_draft(id)?;
        let center = request
            .center
            .or_else(|| framing.as_ref().map(|f| f.center))
            .ok_or_else(|| FeasibilityError::NotReady("Frame the project or send a center first.".into()))?;
        let in_range = |c: &IcrsPosition| (0.0..360.0).contains(&c.ra_degrees) && (-90.0..=90.0).contains(&c.dec_degrees);
        if !in_range(&center) || request.rig_centers.len() > 64 || !request.rig_centers.values().all(in_range) {
            return Err(Error::Invalid.into());
        }
        if request.target_name.as_ref().is_some_and(|name| name.len() > 1024)
            || request.panel_center.as_ref().is_some_and(|p| !in_range(p))
            || request.rig_panel_centers.len() > 64 || !request.rig_panel_centers.values().all(in_range) {
            return Err(Error::Invalid.into());
        }
        let target_name = request.target_name.clone()
            .or_else(|| framing.as_ref().map(|f| f.target_name.clone()))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Target".into());
        // A comet is timed where it is each night, not where it was framed.
        let comet = orbits.named_comet(&target_name);
        let plan = store.plan_draft(id)?;
        let activation = store.activation(id)?;
        // A contribution covers every panel unless it names some; the rig
        // shoots each panel's frames, so the hours owed scale with panels,
        // its own grid when it is framed on its own.
        let panels_for = |rig_id: Uuid| -> Vec<String> {
            let Some(framing) = framing.as_ref() else {
                return vec!["r1c1".into()];
            };
            let layout = framing
                .rig_framing(rig_id)
                .map_or(&framing.layout, |own| &own.layout);
            layout.panels.iter().map(|panel| panel.id.clone()).collect()
        };
        // Every rig with a site; the plan's rigs first.
        let mut warnings = Vec::new();
        let mut rigs = Vec::new();
        let mut names = std::collections::BTreeMap::new();
        let found = identified_catalogs(&catalogs, service.instance_id);
        warnings.extend(found.duplicates.iter().cloned());
        for (identity, catalog) in found.iter() {
            if let Some(binding) = store.catalog_rig(identity.id)? {
                let catalog = catalog.catalog();
                names.insert(binding.rig.id, (binding.rig, catalog.name.clone(), catalog.id.clone()));
            }
        }
        let mut inputs = Vec::new();
        for (rig_id, (rig, catalog_name, database)) in names {
            // A rig with no profile yet can still take its site's location
            // and horizon; its limits are the defaults until it has one.
            let profile = store.rig_profile(rig_id)?;
            let placed = store.rig_site(rig_id, profile.as_ref())?;
            let profile = profile.unwrap_or_else(|| RigProfile::empty(rig_id, 0));
            // Global, then this rig's site, the rig, and this project: the
            // limits activation writes into the rig's Target Scheduler project.
            let scheduling = store
                .effective_observing_preferences(rig_id, Some(id))?
                .scheduling
                .values;
            let contributions: Vec<_> = plan
                .as_ref()
                .map(|p| {
                    p.contributions
                        .iter()
                        .filter(|c| c.enabled && c.rig_id == rig_id)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            // Frames already accepted count against the goal. Before this rig
            // is activated none can have been taken for the plan.
            let activated = activation
                .as_ref()
                .and_then(|a| a.rigs.iter().find(|entry| entry.rig_id == rig_id));
            let accepted = match activated {
                Some(activated) if !contributions.is_empty() => found
                    .get(activated.catalog_id)
                    .and_then(|context| accepted_frames(context, activated).ok()),
                _ => Some(BTreeMap::new()),
            };
            let accepted = accepted.unwrap_or_else(|| {
                warnings.push(format!(
                    "{catalog_name}: the frames already taken could not be read, so the hours left count the whole goal."
                ));
                BTreeMap::new()
            });
            // A rig framed on its own center: where the view has it now,
            // else where it was saved.
            let own = framing.as_ref().and_then(|f| f.rig_framing(rig_id));
            let rig_center = own
                .and_then(|own| own.center.map(|_| request.rig_centers.get(&rig_id).copied()))
                .flatten()
                .or_else(|| own.and_then(|own| own.center))
                .unwrap_or(center);
            let offset = if comet.is_some() {
                // A mosaic has one rig-wide estimate, centred on its grid.
                let aim = if let Some(aim) = request.rig_panel_centers.get(&rig_id) {
                    *aim
                } else if let Some(aim) = request.panel_center.filter(|_| own.is_none() || request.target_name.is_some()) {
                    aim
                } else if let Some(layout) = framing.as_ref().and_then(|f| f.layout_for(rig_id, super::framing::rig_field(Some(&profile))))
                    && layout.layout.panels.len() == 1 {
                    let mut frame = layout.request();
                    frame.center = rig_center;
                    frame.preview().map_err(|_| Error::Invalid)?.panels.first().ok_or(Error::Invalid)?.footprint.center
                } else {
                    rig_center
                };
                super::comet_track::panel_offset(center, aim).ok_or(Error::Invalid)?
            } else { [0, 0] };
            if placed.location.is_some()
                && !scheduling.use_custom_horizon
                && matches!(placed.horizon, Horizon::Custom { .. })
            {
                warnings.push(format!(
                    "{catalog_name}: Custom horizon is off in Scheduling limits, so Target Scheduler does not use the rig's horizon."
                ));
            }
            // The nights the summaries cover, and their marks and forecast.
            let mut dates = Vec::new();
            let mut conditions = None;
            if let Some(site) = placed.location
                && let Some(first) = NightDate::at(start_ms, site.longitude_degrees)
            {
                dates.push(first);
                while dates.len() < nights as usize {
                    let Some(next) = dates.last().and_then(|date| date.next()) else { break };
                    dates.push(next);
                }
                let last = *dates.last().unwrap_or(&first);
                conditions = Some(RigConditions::read(store, rig_id, &placed, first, last)?);
            }
            // Target Scheduler has no moonlight limit, so only a rig that runs
            // under Director loses hours to one.
            let limited = contributions.iter().any(|c| c.template.moonlight_limit.is_some())
                && runtime_of(store, rig_id, Some(&profile))? == Runtime::Director;
            let moonlight = if limited {
                super::moonlight::known(&service, store, rig_id, &database)?
            } else {
                None
            };
            inputs.push(RigInput {
                rig,
                catalog_name,
                profile,
                placed,
                dates,
                conditions,
                scheduling,
                contributions,
                accepted,
                moonlight,
                center: rig_center,
                offset,
                panels: panels_for(rig_id),
            });
        }
        // Everything below is arithmetic on what was read: each rig, and
        // each of its nights, on its own thread of the shared pool, since a
        // night is thousands of SOFA transforms and the browser is waiting.
        use rayon::prelude::*;
        let outcomes: Vec<Result<RigFeasibility, String>> = inputs.into_par_iter().map(|input| {
            let RigInput { rig, catalog_name, profile, placed, dates, conditions, scheduling, contributions, accepted, moonlight, center, offset, panels } = input;
            let Some(site) = placed.location else {
                return Err(format!("{catalog_name} has no location. Choose a site in Rig setup."));
            };
            // Each night's sky at the site, kept or computed now.
            let noons: Vec<u64> = std::iter::successors(
                NightDate::at(start_ms, site.longitude_degrees),
                |date| date.next(),
            )
            .take(nights as usize)
            .map(|date| date.span(site.longitude_degrees).start_ms)
            .collect();
            let skies = service.skies.nights(site, &noons, STEP_MS, false);
            let available = conditions
                .as_ref()
                .filter(|_| dates.len() == nights as usize)
                .map(|conditions| {
                    let skies: Vec<_> = skies.iter().map(|sky| sky.as_ref().ok().cloned()).collect();
                    conditions.nights(&dates, site, now_ms, &skies)
                });
            let (altitude, applied) = match applied_limits(&profile.limits.value, &scheduling) {
                Ok(limits) => limits,
                Err(limits) => return Err(format!("{catalog_name}: the altitude limits leave nothing to image ({limits}).")),
            };
            // Target Scheduler follows the horizon only when the plan says so.
            let horizon = if scheduling.use_custom_horizon {
                placed.horizon
            } else {
                Horizon::FixedMinimum {}
            };
            let owed = plan
                .as_ref()
                .and_then(|plan| hours_owed(plan, &contributions, &accepted, &panels));
            let moon = match (&owed, &moonlight) {
                (Some(owed), Some(measured)) => limited_filters(&contributions, owed, measured),
                _ => vec![],
            };
            let night_request = NightRequest {
                site,
                horizon: horizon.clone(),
                limits: altitude,
                targets: vec![NightTarget {
                    id: "center".into(),
                    position: center,
                    moon: moon.clone(),
                }],
                start_ms,
                nights,
                step_ms: STEP_MS,
                dark_below_degrees: DARK_BELOW_DEGREES,
                meridian_exclusion: applied.meridian_exclusion,
                meridian_window_ms: u64::from(applied.meridian_window_minutes) * 60_000,
                available: available.as_ref().and_then(|nights| nights.available.clone()),
            };
            let one_night = |night_request: &NightRequest, index: u32| {
                if let Some(name) = &comet {
                    use psf_guard_director_core::{night::night_for_track, program::Target};
                    let start_ms = night_request.noon_ms(index).ok_or("Missing night start")?;
                    let span = Interval { start_ms, end_ms: start_ms + 86_400_000 };
                    let mut path = Target { id: "center".into(), name: "Comet".into(), icrs_ra_mas: 0,
                        icrs_dec_mas: 0, position_angle_mas: None, track: None };
                    orbits.follow(&mut path, name, span, offset)?;
                    let sky = skies.get(index as usize).and_then(|s| s.as_ref().ok()).map(|s| &**s);
                    let curve = night_for_track(night_request, index, index == 0, sky, &path)
                        .map_err(|err| format!("{name}: {err:?}"))?;
                    return Ok::<_, String>((curve.night.clone(), (index == 0).then_some(curve)));
                }
                match (index, skies.get(index as usize)) {
                    (0, Some(Ok(sky))) => night_curve_under(night_request, 0, sky)
                        .map(|curve| (curve.night.clone(), Some(curve))),
                    (0, _) => night_curve(night_request, 0)
                        .map(|curve| (curve.night.clone(), Some(curve))),
                    (_, Some(Ok(sky))) => night_summary_under(night_request, index, sky)
                        .map(|night| (night, None)),
                    _ => night_summary(night_request, index).map(|night| (night, None)),
                }.map_err(|err| format!("{err:?}"))
            };
            let computed: Vec<Result<(Night, Option<NightCurve>), _>> = (0..nights)
                .into_par_iter()
                .map(|index| one_night(&night_request, index))
                .collect();
            let mut nights_out = Vec::with_capacity(computed.len());
            let mut curve = None;
            for entry in computed {
                match entry {
                    Ok((night, drawn)) => {
                        if drawn.is_some() {
                            curve = drawn;
                        }
                        nights_out.push(night);
                    }
                    Err(error) => return Err(format!("{catalog_name}: feasibility could not be computed ({error}).")),
                }
            }
            let Some(curve) = curve else {
                return Err(format!("{catalog_name}: tonight's curve could not be computed."));
            };
            // The marks line up with the summaries by date; without marks,
            // each night is available in full.
            let mut marked = available.map(|nights| nights.nights.into_iter()).into_iter().flatten();
            let mut availability = Vec::with_capacity(nights_out.len());
            for (index, night) in nights_out.iter().enumerate() {
                let entry = marked.next().filter(|_| dates.get(index).is_some_and(|date| date.to_string() == night.date));
                availability.push(entry.map_or_else(NightAvailability::whole, |(_, shown)| shown));
            }
            let in_plan = !contributions.is_empty();
            let hours_needed = owed.filter(|_| in_plan).map(|owed| owed.iter().sum());
            // Each night's hours up and clear; tonight's from now on, since
            // the hours already past are gone.
            let mut usable: Vec<f64> = nights_out
                .iter()
                .map(|n| n.targets.first().map_or(0.0, |t| t.hours_up_moon_allowed))
                .collect();
            if let Some(tonight) = usable.first_mut() {
                let windows = night_request.available.as_deref();
                let left = curve
                    .samples
                    .iter()
                    .filter(|s| {
                        s.t_ms >= start_ms
                            && s.sun_altitude_degrees < DARK_BELOW_DEGREES
                            && s.targets.first().is_some_and(|t| t.allowed && !t.meridian_blocked)
                            && windows.is_none_or(|w| w.iter().any(|w| s.t_ms >= w.start_ms && s.t_ms < w.end_ms))
                    })
                    .count() as f64
                    * STEP_MS as f64
                    / 3_600_000.0;
                *tonight = tonight.min(left);
                if !moon.is_empty() && let Some(span) = nights_out.first() {
                    let end_ms = span.noon_ms + 86_400_000;
                    let mut from_now = night_request.clone();
                    from_now.available = Some(
                        from_now
                            .available
                            .unwrap_or_else(|| vec![Interval { start_ms: span.noon_ms, end_ms }])
                            .into_iter()
                            .filter(|window| window.end_ms > start_ms)
                            .map(|window| Interval { start_ms: window.start_ms.max(start_ms), ..window })
                            .collect(),
                    );
                    let (rest, _) = one_night(&from_now, 0)
                        .map_err(|error| format!("{catalog_name}: feasibility could not be computed ({error})."))?;
                    *tonight = rest.targets.first().map_or(0.0, |t| t.hours_up_moon_allowed);
                }
            }
            // Between dawn and noon the night under way has ended: the count
            // starts with the coming night.
            let ended = nights_out
                .first()
                .is_some_and(|night| night.dawn_ms.is_some_and(|dawn| dawn <= start_ms)) as usize;
            let nights_to_complete = hours_needed
                .and_then(|needed| nights_until(needed, &usable[ended..], &nights_out[ended..]));
            Ok(RigFeasibility {
                rig,
                catalog_name,
                site,
                center,
                custom_horizon: matches!(horizon, Horizon::Custom { .. }),
                limits: applied,
                nights: nights_out,
                availability,
                curve,
                hours_needed,
                nights_to_complete,
                in_plan,
            })
        }).collect();
        for outcome in outcomes {
            match outcome {
                Ok(rig) => rigs.push(rig),
                Err(warning) => warnings.push(warning),
            }
        }
        rigs.sort_by(|a, b| b.in_plan.cmp(&a.in_plan).then_with(|| a.catalog_name.cmp(&b.catalog_name)));
        if rigs.is_empty() {
            warnings.push("No rig has a location yet.".into());
        }
        Ok::<_, FeasibilityError>(View {
            center,
            target_name,
            nights,
            rigs,
            warnings,
        })
    })
    .await?;
    Ok(Json(ApiResponse::success(view)))
}

/// What one rig's nights are timed from, read before the pool takes over.
struct RigInput {
    rig: NamedIdentity,
    catalog_name: String,
    profile: RigProfile,
    placed: psf_guard_director_meta::site_profile::RigSite,
    /// The nights the summaries cover, at the rig's longitude; empty
    /// without a location.
    dates: Vec<NightDate>,
    conditions: Option<RigConditions>,
    scheduling: SchedulingValues,
    contributions: Vec<Contribution>,
    /// Accepted frames by contribution, then panel.
    accepted: BTreeMap<Uuid, BTreeMap<String, u32>>,
    /// How the rig's filters respond to moonlight, where a limit applies.
    moonlight: Option<RigMoonlight>,
    center: IcrsPosition,
    /// The panels of the grid this rig shoots.
    panels: Vec<String>,
    offset: [i32; 2],
}

/// The hours each contribution still owes: its goal on every panel it
/// shoots, less the accepted frames.
fn hours_owed(
    plan: &PlanDraft,
    contributions: &[Contribution],
    accepted: &BTreeMap<Uuid, BTreeMap<String, u32>>,
    panels: &[String],
) -> Option<Vec<f64>> {
    let owed = |c: &Contribution| {
        let objective = plan.objectives.iter().find(|o| o.id == c.objective_id)?;
        let frames = match c.goal_for(objective) {
            Goal::Hours { value } => (value * 3600.0 / c.exposure_seconds).ceil(),
            Goal::Frames { value } => f64::from(value),
        };
        let shot = accepted.get(&c.id);
        let panels = if c.panel_ids.is_empty() {
            panels
        } else {
            &c.panel_ids
        };
        let left: f64 = panels
            .iter()
            .map(|panel| {
                let taken = shot
                    .and_then(|by_panel| by_panel.get(panel))
                    .copied()
                    .unwrap_or(0);
                (frames - f64::from(taken)).max(0.0)
            })
            .sum();
        Some(left * c.exposure_seconds / 3600.0)
    };
    contributions.iter().map(owed).collect()
}

/// What the filters that still owe hours ask of the Moon. Empty when one of
/// them shoots whatever the Moon does, as it can use every hour.
fn limited_filters(
    contributions: &[Contribution],
    owed: &[f64],
    measured: &RigMoonlight,
) -> Vec<FilterMoon> {
    let mut moon: Vec<FilterMoon> = vec![];
    for (c, _) in contributions.iter().zip(owed).filter(|(_, h)| **h > 0.0) {
        let asks = FilterMoon {
            policy: c.template.moon.clone().unwrap_or_default(),
            moonlight: measured
                .response(&c.template.filter_name)
                .map(|response| MoonlightRule {
                    response,
                    limit: c.template.moonlight_limit,
                }),
        };
        // Many objectives may share a filter, and a target takes few rules.
        if !moon.contains(&asks) {
            moon.push(asks);
        }
    }
    if moon.iter().any(FilterMoon::allows_any_moon) {
        return vec![];
    }
    moon
}

/// How many nights until `needed` hours are shot: each night gives its
/// `usable` hours, up and clear. Past the nights summarised, nights count as
/// clear, at the average hours up of those nights. `None` when the target
/// is never up.
fn nights_until(needed: f64, usable: &[f64], nights: &[Night]) -> Option<u32> {
    if needed <= 0.0 {
        return Some(0);
    }
    let mut shot = 0.0;
    for (index, hours) in usable.iter().enumerate() {
        shot += hours;
        if shot + 1e-9 >= needed {
            return Some(index as u32 + 1);
        }
    }
    let clear = nights
        .iter()
        .map(|n| n.targets.first().map_or(0.0, |t| t.hours_up))
        .sum::<f64>()
        / nights.len().max(1) as f64;
    (clear > 0.05).then(|| nights.len() as u32 + ((needed - shot) / clear).ceil() as u32)
}

/// The rig profile's limits and the plan's scheduling limits together, as
/// Target Scheduler applies the plan's: the higher minimum, the lower
/// maximum (a plan maximum of 0 is none), the offset on the custom horizon,
/// and the meridian window. Err names the limits when they are not a range.
fn applied_limits(
    rig: &Limits,
    plan: &SchedulingValues,
) -> Result<(AltitudeLimits, AppliedLimits), String> {
    let altitude = combined_limits(
        rig,
        plan.minimum_altitude_degrees,
        plan.maximum_altitude_degrees,
        plan.horizon_offset_degrees,
    )?;
    let applied = AppliedLimits {
        minimum_altitude_degrees: altitude
            .rig_minimum_degrees
            .max(altitude.project_minimum_degrees),
        maximum_altitude_degrees: altitude
            .rig_maximum_degrees
            .min(altitude.project_maximum_degrees),
        meridian_exclusion: plan
            .meridian_override()
            .unwrap_or_default()
            .resolve(rig.meridian_exclusion),
        horizon_offset_degrees: altitude.horizon_offset_degrees,
        meridian_window_minutes: plan.meridian_window_minutes,
    };
    Ok((altitude, applied))
}

/// A rig profile's limits with one plan's, as Target Scheduler applies a
/// project's: the higher minimum, the lower maximum (a plan maximum of 0 is
/// none) and the offset on the custom horizon. Feasibility and night plans
/// count a plan's hours with it. Err names the limits when they are not a
/// range.
pub fn combined_limits(
    rig: &Limits,
    minimum_degrees: f64,
    maximum_degrees: f64,
    horizon_offset_degrees: f64,
) -> Result<AltitudeLimits, String> {
    let altitude = AltitudeLimits {
        rig_minimum_degrees: rig.minimum_altitude_degrees,
        rig_maximum_degrees: rig.maximum_altitude_degrees,
        project_minimum_degrees: minimum_degrees,
        project_maximum_degrees: if maximum_degrees > 0.0 {
            maximum_degrees
        } else {
            90.0
        },
        // The core never lowers the custom horizon, so a negative offset
        // counts as none and can only undercount the hours.
        horizon_offset_degrees: horizon_offset_degrees.max(0.0),
    };
    altitude.validate().map_err(|_| {
        format!(
            "minimum {}°, maximum {}°",
            altitude
                .rig_minimum_degrees
                .max(altitude.project_minimum_degrees),
            altitude
                .rig_maximum_degrees
                .min(altitude.project_maximum_degrees)
        )
    })?;
    Ok(altitude)
}

/// Frames already accepted at one rig, by contribution and panel: the
/// Target Scheduler rows its activation wrote, found by GUID, counted as the
/// program the rig pulls counts them.
fn accepted_frames(
    context: &dyn Catalog,
    activated: &ActivatedRig,
) -> rusqlite::Result<BTreeMap<Uuid, BTreeMap<String, u32>>> {
    let connection = context.catalog().reader();
    let panels: BTreeMap<Uuid, &str> = activated
        .targets
        .iter()
        .map(|target| (target.target_guid, target.panel_id.as_str()))
        .collect();
    let mut statement =
        connection.prepare("SELECT IFNULL(accepted, 0) FROM exposureplan WHERE guid=?1")?;
    let mut found: BTreeMap<Uuid, BTreeMap<String, u32>> = BTreeMap::new();
    // A plan that sums several objectives' frames hands its accepted frames
    // out in record order, each taking up to its own frames, so they are
    // counted once.
    let mut left: BTreeMap<Uuid, u32> = BTreeMap::new();
    for plan in &activated.plans {
        let Some(panel) = panels.get(&plan.target_guid) else {
            continue;
        };
        let pool = match left.get(&plan.exposureplan_guid) {
            Some(pool) => *pool,
            None => {
                // A row deleted in Target Scheduler leaves nothing accepted.
                let accepted: i64 = statement
                    .query_row([plan.exposureplan_guid.to_string()], |row| row.get(0))
                    .optional()?
                    .unwrap_or(0);
                u32::try_from(accepted.max(0)).unwrap_or(u32::MAX)
            }
        };
        let shares = activated
            .plans
            .iter()
            .filter(|other| other.exposureplan_guid == plan.exposureplan_guid)
            .count();
        let mine = if shares > 1 {
            pool.min(plan.required_frames)
        } else {
            pool
        };
        left.insert(plan.exposureplan_guid, pool - mine);
        let count = found
            .entry(plan.contribution_id)
            .or_default()
            .entry((*panel).to_owned())
            .or_default();
        *count = count.saturating_add(mine);
    }
    Ok(found)
}

/// The types this module's routes send and receive, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Request>(),
        declaration::<View>(),
        declaration::<AppliedLimits>(),
        declaration::<RigFeasibility>(),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    use psf_guard_director_core::moon::light::MoonlightResponse;
    use psf_guard_director_meta::moonlight::FilterResponse;

    fn contribution(filter: &str, limit: Option<f64>) -> Contribution {
        let mut value = serde_json::json!({
            "id": Uuid::new_v4(), "objective_id": Uuid::new_v4(), "rig_id": Uuid::new_v4(),
            "template": {"template_guid": null, "template_id": 1, "name": filter,
                "filter_name": filter, "gain": null, "offset": null, "bin": null, "readout_mode": null},
            "exposure_seconds": 300.0, "panel_ids": [], "enabled": true,
        });
        if let Some(limit) = limit {
            value["template"]["moonlight_limit"] = limit.into();
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_plans_limits_count_once_per_filter_that_still_owes_hours() {
        let response = MoonlightResponse {
            moonlight: 0.5,
            sky: 0.5,
        };
        let measured = RigMoonlight {
            measured_at_ms: 1,
            filters: vec![FilterResponse {
                filter_name: "OIII".into(),
                response,
            }],
        };
        let mut plan = vec![contribution("OIII", Some(3.0)); 20];
        let mut owed = vec![1.0; 20];
        let found = limited_filters(&plan, &owed, &measured);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].moonlight.unwrap().limit, Some(3.0));
        // A filter without a limit can use every hour, until it is done.
        plan.push(contribution("Ha", None));
        owed.push(2.0);
        assert!(limited_filters(&plan, &owed, &measured).is_empty());
        owed[20] = 0.0;
        assert_eq!(limited_filters(&plan, &owed, &measured).len(), 1);
    }
}
