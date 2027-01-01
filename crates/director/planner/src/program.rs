//! The plugin's pull: one immutable program for a rig, built from what
//! activation wrote into its database and what the plugin reported about its
//! camera. The plugin's own geometry adds altitude and meridian windows; this
//! carries the allocation span, goals with live accepted counts, targets,
//! recipes and the links back to the plan. A program is not an acquisition
//! permit: validity, safety and local policy still decide on the rig.

use super::*;
use crate::Host;
use axum::http::header::{ETAG, IF_NONE_MATCH};
use axum::http::HeaderMap;
use psf_guard_director_core::{
    bandpass::bandpass_for_filter,
    moon::rule::MoonlightRule,
    night::NightDate,
    optics::Rotation,
    overrides::Narrowing,
    program::{
        Binding, BoundProgram, Configuration, Control, Program, Recipe, Target, MAS_PER_DEGREE,
        PROGRAM_VERSION,
    },
    visibility::{Horizon, Site},
    windows::Interval,
    Assignment, Goal, Safety, State as CoreState,
};
use psf_guard_director_meta::{
    activation::Activation,
    night_override::{NightOverride, NightOverrides, Subject},
    profile::{Limits, RigProfile},
    site_profile::RigSite,
    CatalogIdentity,
};
use rusqlite::{Connection, OptionalExtension};
use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// How long a pulled program stays valid without a fresh pull.
const VALIDITY: Duration = Duration::from_secs(24 * 3600);
/// Blocking work the host should expect around one exposure: slew settle,
/// filter change, dither and download. A planning estimate, not a measurement.
const OVERHEAD_MS: u64 = 15_000;
/// Extra attempts beyond the remaining frames, for rejects and aborts.
const ATTEMPT_MARGIN: f64 = 1.5;

/// Compile project precedence into the existing shared-core priority contract.
/// Keep objective priority within a project; scores cannot invert project order.
use super::comet_track::CometOrbits;

pub fn apply_project_order(
    goals: &mut [Goal],
    projects: &BTreeMap<String, Uuid>,
    order: &[Uuid],
) -> Result<(), Error> {
    let ranks: BTreeMap<_, _> = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let keys = goals
        .iter()
        .map(|g| {
            let project = projects.get(&g.id).ok_or(Error::Internal)?;
            Ok((
                *ranks.get(project).ok_or(Error::Internal)?,
                std::cmp::Reverse(g.priority),
            ))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let distinct: std::collections::BTreeSet<_> = keys.iter().copied().collect();
    let priorities: BTreeMap<_, _> = distinct
        .iter()
        .enumerate()
        .map(|(i, key)| (*key, (distinct.len() - i) as u32))
        .collect();
    for (goal, key) in goals.iter_mut().zip(keys) {
        goal.priority = priorities[&key];
    }
    Ok(())
}

/// A project order with every project the links name: those it lists, in
/// its order, then the rest by name and id, as the editor shows them. A
/// project's objectives are never interleaved with another's.
fn complete_order(order: &[Uuid], links: &[Link]) -> Vec<Uuid> {
    let present: std::collections::BTreeSet<Uuid> = links.iter().map(|l| l.project_id).collect();
    let mut complete: Vec<Uuid> = order
        .iter()
        .copied()
        .filter(|id| present.contains(id))
        .collect();
    let unlisted: std::collections::BTreeSet<_> = links
        .iter()
        .filter(|link| !order.contains(&link.project_id))
        .map(|link| (&link.project_name, link.project_id))
        .collect();
    complete.extend(unlisted.into_iter().map(|(_, id)| id));
    complete
}

fn goal_projects(links: &[Link]) -> BTreeMap<String, Uuid> {
    links
        .iter()
        .map(|l| (l.goal_id.clone(), l.project_id))
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullQuery {
    coordinator_instance_id: Uuid,
    catalog_id: Uuid,
}

#[derive(Serialize)]
struct Link {
    goal_id: String,
    project_id: Uuid,
    project_name: String,
    activation_revision: u64,
    objective_id: Uuid,
    contribution_id: Uuid,
    panel_id: String,
    source_project_guid: Uuid,
    target_guid: Uuid,
    exposureplan_guid: Uuid,
    bandpass_id: String,
    purpose: String,
}

/// What the plugin needs to build its local `Constraints`, from the profile
/// it reported and the operator's edits. Earth orientation stays the plugin's.
#[derive(Serialize)]
struct RigContext {
    profile_revision: u64,
    site: Option<Site>,
    horizon: Horizon,
    limits: Limits,
    rotation: Option<Rotation>,
}

#[derive(Serialize)]
pub struct Envelope {
    coordinator_instance_id: Uuid,
    catalog_id: Uuid,
    rig_id: Uuid,
    /// Changes whenever any input changed; also the `ETag`.
    pub revision: String,
    issued_at_ms: u64,
    pub program: Program,
    links: Vec<Link>,
    rig: RigContext,
    /// Goals the plan asked for that this program could not express, by reason.
    omitted: Vec<String>,
}

pub enum PullError {
    Api(Error),
    NotReady(String),
    NotModified(String),
}
impl From<Error> for PullError {
    fn from(error: Error) -> Self {
        Self::Api(error)
    }
}
impl From<StoreError> for PullError {
    fn from(error: StoreError) -> Self {
        Self::Api(error.into())
    }
}
impl From<rusqlite::Error> for PullError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Api(StoreError::Sqlite(error).into())
    }
}
impl IntoResponse for PullError {
    fn into_response(self) -> Response {
        match self {
            Self::Api(error) => error.into_response(),
            Self::NotReady(message) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(ApiResponse::<()>::error(message)),
            )
                .into_response(),
            Self::NotModified(etag) => {
                let mut response = StatusCode::NOT_MODIFIED.into_response();
                response.headers_mut().insert(ETAG, etag.parse().unwrap());
                response
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What a plugin must list in its capabilities header to run `program`.
/// A plugin older than a capability refuses a program that uses it, so the
/// rig is told to update the plugin before any new work starts.
pub fn require_plugin_support(program: &Program, headers: &HeaderMap) -> Result<(), PullError> {
    let supports = |capability| psf_guard_sync::sync_plugin::plugin_supports(headers, capability);
    if program
        .assignment
        .goals
        .iter()
        .any(|goal| goal.meridian_avoidance.is_some())
        && !supports("director_project_meridian_v1")
    {
        return Err(PullError::NotReady(
            "Update the Director plugin to use this plan's before/after transit settings. No new work was started.".into(),
        ));
    }
    if let Some(comet) = program.targets.iter().find(|target| target.track.is_some())
        && !supports(COMET_TRACKS_CAPABILITY)
    {
        return Err(PullError::NotReady(format!(
            "Update the Director plugin to follow {}. No new work was started.",
            comet.name
        )));
    }
    if program
        .recipes
        .iter()
        .any(|recipe| recipe.moonlight.is_some())
        && !supports(MOONLIGHT_CAPABILITY)
    {
        return Err(PullError::NotReady(
            "Update the Director plugin to use this plan's moonlight limits, or remove the limits from the plan. No new work was started.".into(),
        ));
    }
    Ok(())
}

/// The plugin capability of applying a recipe's moonlight rule: see
/// [`psf_guard_director_core::moon::rule::MoonlightRule`].
pub const MOONLIGHT_CAPABILITY: &str = "director_moonlight_v1";

/// The plugin capability of following a target's track: see
/// [`psf_guard_director_core::program::Target::track`].
pub const COMET_TRACKS_CAPABILITY: &str = "director_comet_tracks_v1";

pub async fn pull<S: Host>(
    State(state): State<Arc<S>>,
    Path(rig): Path<Uuid>,
    Query(query): Query<PullQuery>,
    headers: HeaderMap,
) -> Result<Response, PullError> {
    let service = enabled(&state)?;
    if query.coordinator_instance_id != service.instance_id {
        return Err(Error::WrongRig.into());
    }
    let catalogs: Vec<Arc<dyn Catalog>> = state.all_databases();
    let orbits = super::comet_track::CometOrbits::load(state.astrometry());
    super::moonlight::remeasure_when_due(&state, &service, rig, query.catalog_id);
    let if_none_match = headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim_matches('"').to_owned());
    let envelope = service
        .clone()
        .with_writer(move |store| {
            let assembled = assemble(
                store,
                &catalogs,
                service.instance_id,
                rig,
                query.catalog_id,
                &orbits,
            );
            // The plugin reached us, program or not: that is connectivity. A
            // failed note must not cost the plugin its program.
            if matches!(assembled, Ok(_) | Err(PullError::NotReady(_))) {
                let revision = assembled.as_ref().ok().map(|a| a.revision.clone());
                if let Err(error) = store.record_contact(
                    rig,
                    psf_guard_director_meta::inbox::ContactKind::ProgramPull,
                    now_ms(),
                    revision.as_deref(),
                ) {
                    tracing::warn!(?error, %rig, "Director program pull was not noted as contact");
                }
            }
            let assembled = assembled?;
            require_plugin_support(&assembled.program, &headers)?;
            if if_none_match.as_deref() == Some(assembled.revision.as_str()) {
                return Err(PullError::NotModified(format!(
                    "\"{}\"",
                    assembled.revision
                )));
            }
            Ok::<_, PullError>(assembled)
        })
        .await?;
    let etag = format!("\"{}\"", envelope.revision);
    let mut response = Json(ApiResponse::success(envelope)).into_response();
    response.headers_mut().insert(ETAG, etag.parse().unwrap());
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        "no-store".parse().unwrap(),
    );
    Ok(response)
}

use crate::host::Catalog;

/// What a rig's program is built from: everything the pull reads, and
/// nothing it writes. The pull and the night plans' Director preview share
/// it, so the preview's work is the pull's.
pub struct Gathered {
    pub profile: Option<RigProfile>,
    pub placed: psf_guard_director_meta::site_profile::RigSite,
    pub configuration: Configuration,
    /// Whether `configuration` was made up for a preview because the rig
    /// has not reported its equipment.
    pub preview_configuration: bool,
    built: Built,
    assignment_revision: u64,
    preference_settings: psf_guard_director_meta::preferences::Effective,
    pub observing_preferences: Option<psf_guard_director_core::priority::ProgramPreferences>,
    orbits: CometOrbits,
}

impl Gathered {
    pub fn calibration_recipes(&self) -> &[Recipe] {
        &self.built.calibration_recipes
    }

    /// The moonlight rule an exposure plan runs under, by the plan's guid.
    /// Where several objectives share the plan, the one that allows most.
    pub fn moonlight_rule(&self, exposureplan_guid: &str) -> Option<MoonlightRule> {
        let guid = Uuid::parse_str(exposureplan_guid).ok()?;
        self.built
            .links
            .iter()
            .filter(|link| link.exposureplan_guid == guid)
            .filter_map(|link| {
                let binding = self
                    .built
                    .bindings
                    .iter()
                    .find(|binding| binding.goal_id == link.goal_id)?;
                self.built
                    .recipes
                    .iter()
                    .find(|recipe| recipe.id == binding.recipe_id)?
                    .moonlight
            })
            .max_by(|a, b| {
                let most = |rule: &MoonlightRule| rule.limit.unwrap_or(f64::INFINITY);
                most(a).total_cmp(&most(b))
            })
    }

    pub fn goals(&self) -> &[Goal] {
        &self.built.goals
    }

    pub fn omitted(&self) -> &[String] {
        &self.built.omitted
    }

    /// Each goal's plan, target row and project, by the goal's id.
    pub fn goal_links(&self) -> impl Iterator<Item = GoalLink<'_>> {
        self.built.links.iter().map(|link| GoalLink {
            goal_id: &link.goal_id,
            project_id: link.project_id,
            project_name: &link.project_name,
            source_project_guid: link.source_project_guid,
            target_guid: link.target_guid,
            exposureplan_guid: link.exposureplan_guid,
        })
    }

    /// The program the pull issues, under assignment `id` and valid over
    /// `span`, with each goal allowed the whole span; the rig's geometry adds
    /// the real windows. The pull and the night plans' Director preview both
    /// build it here.
    pub fn program(&self, rig: Uuid, span: Interval, id: String) -> Result<Program, String> {
        Ok(Program {
            observing_preferences: self.observing_preferences.clone(),
            schema_version: PROGRAM_VERSION,
            assignment: Assignment {
                id,
                revision: self.assignment_revision,
                rig_id: rig.to_string(),
                configuration_id: self.configuration.id.clone(),
                valid_from_ms: span.start_ms,
                expires_at_ms: span.end_ms,
                goals: self
                    .built
                    .goals
                    .iter()
                    .cloned()
                    .map(|goal| Goal {
                        eligible_windows: vec![span],
                        ..goal
                    })
                    .collect(),
            },
            configuration: self.configuration.clone(),
            targets: self
                .built
                .targets
                .iter()
                .cloned()
                .map(|mut target| {
                    if let Some(comet) = self.built.comets.get(&target.id) {
                        // Never substitute a stale panel center for a failed orbit.
                        self.orbits
                            .follow(&mut target, &comet.name, span, comet.offset_mas)?;
                    }
                    Ok(target)
                })
                .collect::<Result<Vec<_>, String>>()?,
            recipes: self.built.recipes.clone(),
            bindings: self.built.bindings.clone(),
        })
    }
}

impl Gathered {
    /// What a night's overrides take from this program's goals; see
    /// [`narrow`].
    pub fn narrowing(
        &self,
        entries: &[NightOverride],
        night: Interval,
    ) -> Result<Narrowing, Error> {
        narrow(entries, night, &self.built.links, &self.built.goals)
    }

    /// The program issued under `id` over `span`, narrowed by each night's
    /// overrides. Only the night under way at `now` gives its plan order;
    /// see the issue lifetime in [`assemble`].
    fn narrowed_program(
        &self,
        rig: Uuid,
        span: Interval,
        id: String,
        nights: &[(&[NightOverride], Interval)],
        now: u64,
    ) -> Result<Program, PullError> {
        let mut program = self.program(rig, span, id).map_err(PullError::NotReady)?;
        for (entries, night) in nights {
            let mut narrowing = self.narrowing(entries, *night)?;
            if !(night.start_ms <= now && now < night.end_ms) {
                narrowing.priorities = None;
            }
            if narrowing.priorities.is_some() {
                program.observing_preferences = None;
            }
            narrowing.apply(&mut program.assignment.goals);
        }
        Ok(program)
    }

    /// Prove the program binds before it is handed out. The synthetic state
    /// only supplies the identity and time the validator needs.
    fn bind(
        &self,
        rig: Uuid,
        program: &Program,
        now: u64,
    ) -> Result<(), psf_guard_director_core::program::Error> {
        let limits = self
            .profile
            .as_ref()
            .map(|p| p.limits.value)
            .unwrap_or_default();
        BoundProgram::new(
            program.clone(),
            &CoreState {
                rig_id: rig.to_string(),
                configuration_id: self.configuration.id.clone(),
                now_ms: now,
                conditions_valid_until_ms: program.assignment.expires_at_ms,
                completion_deadline_ms: None,
                safety: Safety::Unknown,
                at_boundary: true,
                operator_stop: false,
                meridian_exclusion: limits.meridian_exclusion,
            },
        )
        .map(|_| ())
    }
}

/// One rig's overrides for one night, as an edit would save them.
#[derive(Clone, Copy)]
pub struct NightEdit<'a> {
    pub rig: Uuid,
    pub date: NightDate,
    pub entries: &'a [NightOverride],
}

/// Whether a night's overrides, with the rig's other nights', still leave
/// a program the rig can take: every pin cuts a hole in the other goals'
/// windows, and a large program with many pins can outgrow what the rig
/// accepts. `Ok(None)` when it binds, or when the rig has no program yet to
/// check; otherwise why it does not.
pub fn check_overrides(
    store: &MetaStore,
    catalogs: &[Arc<dyn Catalog>],
    instance: Uuid,
    night: NightEdit<'_>,
    now: u64,
    orbits: &CometOrbits,
) -> Result<Option<String>, PullError> {
    let NightEdit { rig, date, entries } = night;
    let found = identified_catalogs(catalogs, instance);
    let mut catalog = None;
    for (identity, _) in found.iter() {
        if store
            .catalog_rig(identity.id)?
            .is_some_and(|binding| binding.rig.id == rig)
        {
            catalog = Some(identity.id);
            break;
        }
    }
    let Some(catalog) = catalog else {
        return Ok(None);
    };
    let gathered = match gather(store, catalogs, instance, rig, catalog, false, orbits) {
        Ok(gathered) => gathered,
        Err(PullError::NotReady(_)) => return Ok(None),
        Err(other) => return Err(other),
    };
    let Some(location) = gathered.placed.location else {
        return Ok(None);
    };
    if gathered.built.goals.is_empty() {
        return Ok(None);
    }
    let stored = override_nights(store, rig, &gathered.placed, now)?;
    let edited = date.span(location.longitude_degrees);
    let mut nights: Vec<(&[NightOverride], Interval)> = stored
        .iter()
        .filter(|(night, _)| night.date != date)
        .map(|(night, span)| (night.entries.as_slice(), *span))
        .collect();
    if edited.end_ms > now {
        nights.push((entries, edited));
    }
    let span = Interval {
        start_ms: now,
        end_ms: now.saturating_add(VALIDITY.as_millis() as u64),
    };
    let program = gathered.narrowed_program(rig, span, "override-check".into(), &nights, now)?;
    Ok(gathered
        .bind(rig, &program, now)
        .err()
        .map(|error| format!("{error:?}")))
}

/// What a night's overrides take from a program's goals, found by each
/// goal's plan, target and exposure plan. An override naming nothing in
/// the program takes nothing, so a pin on a plan that is done or no longer
/// activated leaves the rest of the rig's work alone.
fn narrow(
    entries: &[NightOverride],
    night: Interval,
    links: &[Link],
    goals: &[Goal],
) -> Result<Narrowing, Error> {
    let names = |subject: &Subject, link: &Link| match subject {
        Subject::Plan { plan_id } => link.project_id == *plan_id,
        Subject::Target { target_guid } => link.target_guid == *target_guid,
        Subject::ExposurePlan { exposureplan_guid } => link.exposureplan_guid == *exposureplan_guid,
    };
    let mut narrowing = Narrowing::none(night);
    let mut lose = |link: &Link, window: Interval| {
        narrowing
            .lost
            .entry(link.goal_id.clone())
            .or_default()
            .push(window);
    };
    for entry in entries {
        match entry {
            NightOverride::Exclude { subject, window } => {
                for link in links.iter().filter(|link| names(subject, link)) {
                    lose(link, window.unwrap_or(night));
                }
            }
            NightOverride::Pin { subject, window } => {
                if links.iter().any(|link| names(subject, link)) {
                    for link in links.iter().filter(|link| !names(subject, link)) {
                        lose(link, *window);
                    }
                }
            }
            NightOverride::Hold { .. } | NightOverride::Order { .. } => {}
        }
    }
    for entry in entries {
        match entry {
            NightOverride::Hold { from_ms } => {
                narrowing.hold_from_ms = Some(from_ms.unwrap_or(night.start_ms));
            }
            NightOverride::Order { plans } => {
                let mut ordered = goals.to_vec();
                apply_project_order(
                    &mut ordered,
                    &goal_projects(links),
                    &complete_order(plans, links),
                )?;
                narrowing.priorities =
                    Some(ordered.into_iter().map(|g| (g.id, g.priority)).collect());
            }
            NightOverride::Exclude { .. } | NightOverride::Pin { .. } => {}
        }
    }
    Ok(narrowing)
}

/// The stored overrides a program issued at `now` may meet: each night's
/// that has not ended and starts before the longest validity runs out, with
/// the night's span. None for a rig without a location, whose nights have
/// no dates.
pub fn override_nights(
    store: &MetaStore,
    rig: Uuid,
    placed: &RigSite,
    now: u64,
) -> Result<Vec<(NightOverrides, Interval)>, StoreError> {
    let Some(location) = placed.location else {
        return Ok(Vec::new());
    };
    let longitude = location.longitude_degrees;
    let until = now.saturating_add(VALIDITY.as_millis() as u64);
    let (Some(first), Some(last)) = (
        NightDate::at(now, longitude),
        NightDate::at(until, longitude),
    ) else {
        return Ok(Vec::new());
    };
    Ok(store
        .night_overrides(rig, first, last)?
        .into_iter()
        .map(|night| {
            let span = night.date.span(longitude);
            (night, span)
        })
        .filter(|(_, span)| span.end_ms > now && span.start_ms < until)
        .collect())
}

/// A goal's links back to the plan and the rig's rows.
pub struct GoalLink<'a> {
    pub goal_id: &'a str,
    pub project_id: Uuid,
    pub project_name: &'a str,
    pub source_project_guid: Uuid,
    pub target_guid: Uuid,
    pub exposureplan_guid: Uuid,
}

/// Read what the rig's program is built from, writing nothing. With
/// `preview`, a rig that has not reported its equipment is given a
/// configuration made from what its recipes use, so a preview can bind;
/// the pull never takes that path.
pub fn gather(
    store: &MetaStore,
    catalogs: &[Arc<dyn Catalog>],
    instance: Uuid,
    rig: Uuid,
    catalog_id: Uuid,
    preview: bool,
    orbits: &CometOrbits,
) -> Result<Gathered, PullError> {
    let binding = store
        .catalog_rig(catalog_id)?
        .filter(|binding| binding.rig.id == rig)
        .ok_or(Error::WrongRig)?;
    let profile = store.rig_profile(rig)?;
    // The rig's own location and horizon, else its planning site's.
    let placed = store.rig_site(rig, profile.as_ref())?;
    let reported = profile
        .as_ref()
        .and_then(|p| p.configuration.as_ref())
        .map(|c| c.value.clone());
    if reported.is_none() && !preview {
        return Err(PullError::NotReady(
            "This rig has not reported its equipment yet; call PUT /rigs/{rig}/equipment first."
                .into(),
        ));
    }
    let activations = store.activations_for_rig(rig)?;
    let context = identified_catalogs(catalogs, instance)
        .get(catalog_id)
        .cloned()
        .ok_or(Error::Missing)?;
    let connection = context.catalog().reader();
    let snapshot = connection.unchecked_transaction()?;
    let (configuration, preview_configuration) = match reported {
        Some(configuration) => (configuration, false),
        None => (
            made_up_configuration(&snapshot, rig, binding.catalog, &activations)?,
            true,
        ),
    };
    if configuration.rig_id != rig.to_string() {
        return Err(Error::Internal.into());
    }
    let mut projects = BTreeMap::new();
    for activation in &activations {
        projects.insert(
            activation.project_id,
            store
                .project(activation.project_id)?
                .ok_or(Error::Missing)?,
        );
    }
    let plans: BTreeMap<Uuid, psf_guard_director_meta::plan::PlanDraft> = activations
        .iter()
        .filter_map(|a| {
            store
                .plan_draft(a.project_id)
                .transpose()
                .map(|p| (a.project_id, p))
        })
        .map(|(id, p)| Ok((id, p?)))
        .collect::<Result<_, StoreError>>()?;
    let saved: BTreeMap<String, u32> = store.saved_captures_by_goal(rig)?.into_iter().collect();
    let mut built = build(
        &snapshot,
        rig,
        binding.catalog,
        &configuration,
        profile.as_ref(),
        RigPlans {
            activations: &activations,
            projects: &projects,
            plans: &plans,
            saved: &saved,
        },
        orbits,
    )?;
    snapshot.commit()?;
    apply_moonlight(&mut built, store.rig_moonlight(rig)?.as_ref());
    // Freeze each project's effective policy into its goals. Missing sides are
    // intentionally unresolved until the plugin supplies its session defaults.
    let mut meridian = BTreeMap::new();
    for link in &built.links {
        let policy = if let Some(policy) = meridian.get(&link.project_id) {
            *policy
        } else {
            let policy = store
                .effective_observing_preferences(rig, Some(link.project_id))?
                .scheduling
                .values
                .meridian_override();
            meridian.insert(link.project_id, policy);
            policy
        };
        if let Some(goal) = built.goals.iter_mut().find(|g| g.id == link.goal_id) {
            goal.meridian_avoidance = policy;
        }
    }
    let assignment_revision = activations.iter().map(|a| a.revision).max().unwrap_or(1);
    let preference_settings = store.effective_observing_preferences(rig, None)?;
    if let Some(order) = &preference_settings.project_order {
        apply_project_order(
            &mut built.goals,
            &goal_projects(&built.links),
            &complete_order(order, &built.links),
        )?;
    }
    let observing_preferences =
        if preference_settings.project_order.is_none() && preference_settings.enabled {
            let mut policies = BTreeMap::new();
            let mut bindings = BTreeMap::new();
            for link in &built.links {
                let id = link.project_id.to_string();
                if !policies.contains_key(&id) {
                    policies.insert(
                        id.clone(),
                        store
                            .effective_observing_preferences(rig, Some(link.project_id))?
                            .resolved,
                    );
                }
                bindings.insert(link.goal_id.clone(), id);
            }
            Some(psf_guard_director_core::priority::ProgramPreferences {
                schema_version: 1,
                policies,
                bindings,
            })
        } else {
            None
        };
    Ok(Gathered {
        profile,
        placed,
        configuration,
        preview_configuration,
        built,
        assignment_revision,
        preference_settings,
        observing_preferences,
        orbits: orbits.clone(),
    })
}

/// A configuration for a preview of a rig that has not reported its
/// equipment: the filters, binning, readout modes, gains and offsets its
/// activated templates use, so its recipes bind. It never leaves the server
/// and is never issued.
fn made_up_configuration(
    connection: &Connection,
    rig: Uuid,
    catalog: CatalogIdentity,
    activations: &[Activation],
) -> Result<Configuration, PullError> {
    let mut filters = std::collections::BTreeSet::new();
    let mut gains = std::collections::BTreeSet::new();
    let mut offsets = std::collections::BTreeSet::new();
    let mut bins = std::collections::BTreeSet::new();
    let mut readouts = std::collections::BTreeSet::new();
    let (mut some_gain, mut some_offset) = (false, false);
    for activation in activations {
        let Some(entry) = activation
            .rigs
            .iter()
            .find(|r| r.rig_id == rig && r.catalog_id == catalog.id)
        else {
            continue;
        };
        for activated in &entry.plans {
            let Ok(Some(row)) = read_plan_row(
                connection,
                &activated.exposureplan_guid.to_string(),
                &activated.target_guid.to_string(),
                &entry.project_guid.to_string(),
            ) else {
                continue;
            };
            filters.insert(row.template_filter.clone());
            if let Some(gain) = row.template_gain {
                gains.insert(gain);
                some_gain = true;
            }
            if let Some(offset) = row.template_offset {
                offsets.insert(offset);
                some_offset = true;
            }
            bins.insert(
                i16::try_from(row.template_bin.unwrap_or(1))
                    .unwrap_or(1)
                    .max(1),
            );
            readouts.insert(
                row.template_readout
                    .and_then(|m| i16::try_from(m).ok())
                    .unwrap_or(0)
                    .max(0),
            );
        }
    }
    let usable = |name: &String| {
        !name.is_empty() && name.len() <= 128 && name.bytes().all(|c| c.is_ascii_graphic())
    };
    let filters: Vec<String> = filters.into_iter().filter(usable).collect();
    if filters.is_empty() {
        return Err(PullError::NotReady(
            "No activated plan on this rig has a filter, so there is nothing to preview.".into(),
        ));
    }
    let control = |some: bool, values: std::collections::BTreeSet<i32>| {
        if some {
            Control::Values {
                values: values.into_iter().collect(),
            }
        } else {
            Control::Unsupported {}
        }
    };
    Ok(Configuration {
        rig_id: rig.to_string(),
        id: "preview".into(),
        camera_id: "preview".into(),
        filter_wheel_id: (filters.len() > 1).then(|| "preview".into()),
        filters: filters
            .iter()
            .enumerate()
            .map(|(position, id)| psf_guard_director_core::program::Filter {
                id: id.clone(),
                position: (filters.len() > 1).then_some(position as i16),
            })
            .collect(),
        binning_modes: bins
            .into_iter()
            .map(|b| psf_guard_director_core::program::Binning { x: b, y: b })
            .collect(),
        readout_modes: readouts.into_iter().collect(),
        gain: control(some_gain, gains),
        offset: control(some_offset, offsets),
        exposure_min_ms: 1,
        exposure_max_ms: 86_400_000,
        enable_slew_center: true,
        dither_every: 0,
    })
}

/// Build the rig's current program under the caller's store lock. Shared by
/// the pull and by check-in, which only needs the revision to say whether the
/// plugin should pull again.
pub fn assemble(
    store: &mut MetaStore,
    catalogs: &[Arc<dyn Catalog>],
    instance: Uuid,
    rig: Uuid,
    catalog_id: Uuid,
    orbits: &CometOrbits,
) -> Result<Envelope, PullError> {
    let gathered = gather(store, catalogs, instance, rig, catalog_id, false, orbits)?;
    let now = now_ms();
    // Overrides are Director's: a rig that no longer counts as Director's
    // pulls its program without them.
    let director = super::night_plans::runtime_of(store, rig, gathered.profile.as_ref())?
        == super::night_plans::Runtime::Director;
    let nights = if director {
        override_nights(store, rig, &gathered.placed, now)?
    } else {
        Vec::new()
    };
    if gathered.built.goals.is_empty() {
        return Err(PullError::NotReady(format!(
            "No executable activated plan for this rig. {}",
            gathered.built.omitted.join("; ")
        )));
    }
    let built = &gathered.built;
    let fingerprint = catalog_discovery::digest(
        &serde_json::to_vec(&(
            "program-v2",
            gathered.assignment_revision,
            VALIDITY.as_millis(),
            &built.goals,
            &built.targets,
            &built.recipes,
            &built.links,
            &built.bindings,
            &built.omitted,
            &gathered.observing_preferences,
            (
                &gathered.preference_settings.project_order,
                &gathered.preference_settings.order_source,
            ),
            &gathered.configuration,
            gathered.profile.as_ref().map(|p| p.revision),
        ))
        .map_err(|_| Error::Internal)?,
    );
    // Comets change the fingerprint only when the program has one, so a
    // rig without them keeps the program it had.
    let fingerprint = if built.comets.is_empty() {
        fingerprint
    } else {
        catalog_discovery::digest(
            &serde_json::to_vec(&("comets-v1", &fingerprint, &built.comets))
                .map_err(|_| Error::Internal)?,
        )
    };
    // Overrides change the fingerprint only when a night has some, so a
    // rig without them keeps the program it had.
    let fingerprint = if nights.is_empty() {
        fingerprint
    } else {
        let revisions: Vec<(String, u64)> = nights
            .iter()
            .map(|(night, _)| (night.date.to_string(), night.revision))
            .collect();
        catalog_discovery::digest(
            &serde_json::to_vec(&("night-overrides-v1", &fingerprint, revisions))
                .map_err(|_| Error::Internal)?,
        )
    };
    // A night's plan order lasts that night. A program issued while any
    // night ahead has one ends with the night it starts in, so the pull
    // after it takes the next night's order, or the rig's own.
    let ordered = nights.iter().any(|(night, _)| {
        night
            .entries
            .iter()
            .any(|entry| matches!(entry, NightOverride::Order { .. }))
    });
    let lifetime = match gathered.placed.location {
        Some(location) if ordered => NightDate::at(now, location.longitude_degrees)
            .map(|tonight| tonight.span(location.longitude_degrees).end_ms)
            .filter(|end| *end > now)
            .map_or(VALIDITY.as_millis() as u64, |end| {
                (end - now).min(VALIDITY.as_millis() as u64)
            }),
        _ => VALIDITY.as_millis() as u64,
    };
    let issue = store.issue_program_preview(rig, catalog_id, &fingerprint, now, lifetime)?;
    let revision = catalog_discovery::digest(
        &serde_json::to_vec(&(
            fingerprint,
            issue.id,
            issue.issued_at_ms,
            issue.expires_at_ms,
        ))
        .map_err(|_| Error::Internal)?,
    );
    let span = Interval {
        start_ms: issue.issued_at_ms,
        end_ms: issue.expires_at_ms,
    };
    let narrowed: Vec<(&[NightOverride], Interval)> = nights
        .iter()
        .map(|(night, span)| (night.entries.as_slice(), *span))
        .collect();
    let program = gathered.narrowed_program(
        rig,
        span,
        format!("assignment-{}", issue.id),
        &narrowed,
        now,
    )?;
    gathered.bind(rig, &program, now).map_err(|error| {
        tracing::warn!(?error, "Program from activation did not bind");
        PullError::NotReady(format!(
            "The activated plan does not form a valid program for this rig ({error:?}); review the plan and the rig's templates."
        ))
    })?;
    let Gathered {
        profile,
        placed,
        built,
        ..
    } = gathered;
    let limits = profile.as_ref().map(|p| p.limits.value).unwrap_or_default();
    Ok(Envelope {
        coordinator_instance_id: instance,
        catalog_id,
        rig_id: rig,
        revision,
        issued_at_ms: issue.issued_at_ms,
        program,
        links: built.links,
        rig: RigContext {
            profile_revision: profile.as_ref().map_or(0, |p| p.revision),
            site: placed.location,
            horizon: placed.horizon,
            limits,
            rotation: profile
                .as_ref()
                .and_then(|p| p.optics.as_ref())
                .map(|o| o.value.rotation),
        },
        omitted: built.omitted,
    })
}

/// The current revision only, or `None` when no program can be built yet.
pub fn current_revision(
    store: &mut MetaStore,
    catalogs: &[Arc<dyn Catalog>],
    instance: Uuid,
    rig: Uuid,
    catalog_id: Uuid,
    orbits: &CometOrbits,
) -> Result<Option<String>, PullError> {
    match assemble(store, catalogs, instance, rig, catalog_id, orbits) {
        Ok(envelope) => Ok(Some(envelope.revision)),
        Err(PullError::NotReady(_)) => Ok(None),
        Err(other) => Err(other),
    }
}

struct Built {
    goals: Vec<Goal>,
    targets: Vec<Target>,
    /// The comet each moving target follows, by target id.
    comets: BTreeMap<String, psf_guard_director_meta::activation::CometFraming>,
    recipes: Vec<Recipe>,
    /// What each recipe asks of moonlight, by recipe id.
    moonlight: BTreeMap<String, MoonlightAsk>,
    calibration_recipes: Vec<Recipe>,
    bindings: Vec<Binding>,
    links: Vec<Link>,
    omitted: Vec<String>,
}

/// What one recipe asks of moonlight.
struct MoonlightAsk {
    /// The template's filter, which is also how the rig's frames name it.
    /// The plugin may report the same filter under an id of its own.
    filter_name: String,
    limit: Option<f64>,
}

/// One live plan row, read back from the rig database by GUID.
struct PlanRow {
    exposure_seconds: f64,
    desired: i64,
    accepted: i64,
    enabled: bool,
    template_filter: String,
    template_gain: Option<i32>,
    template_offset: Option<i32>,
    template_bin: Option<i32>,
    template_readout: Option<i32>,
    template_moon: psf_guard_director_core::moon::MoonPolicy,
    /// The template's dither interval; None uses the session's.
    template_dither: Option<u32>,
}

/// The core's limit on goals in one program.
const MAX_PROGRAM_GOALS: usize = 256;

/// Give each recipe its filter's response to moonlight, and its limit, once
/// any recipe of the rig has a limit. Every measured filter gets its
/// response then, because the rig also chooses between them by moonlight. A
/// rig without a limit keeps the program and the order it had. A filter
/// without a measurement keeps only its Moon avoidance rules.
fn apply_moonlight(
    built: &mut Built,
    measured: Option<&psf_guard_director_meta::moonlight::RigMoonlight>,
) {
    let Some(measured) = measured.filter(|_| built.limits_moonlight()) else {
        return;
    };
    for recipe in &mut built.recipes {
        let ask = &built.moonlight[&recipe.id];
        recipe.moonlight = measured
            .response(&ask.filter_name)
            .map(|response| MoonlightRule {
                response,
                limit: ask.limit,
            });
    }
}

impl Built {
    /// Whether any recipe a goal still needs has a moonlight limit.
    fn limits_moonlight(&self) -> bool {
        self.recipes
            .iter()
            .any(|recipe| self.moonlight[&recipe.id].limit.is_some())
    }
}

/// Drop targets and recipes no goal is bound to.
fn prune_unbound(built: &mut Built) {
    let targets: std::collections::BTreeSet<String> =
        built.bindings.iter().map(|b| b.target_id.clone()).collect();
    let recipes: std::collections::BTreeSet<String> =
        built.bindings.iter().map(|b| b.recipe_id.clone()).collect();
    built.targets.retain(|t| targets.contains(&t.id));
    built.recipes.retain(|r| recipes.contains(&r.id));
}

/// What Director's store holds for a rig's program: the projects activated
/// on it, each project's name and plan, and the captures saved for each
/// goal.
struct RigPlans<'a> {
    activations: &'a [Activation],
    projects: &'a BTreeMap<Uuid, NamedIdentity>,
    plans: &'a BTreeMap<Uuid, psf_guard_director_meta::plan::PlanDraft>,
    saved: &'a BTreeMap<String, u32>,
}

fn build(
    connection: &Connection,
    rig: Uuid,
    catalog: CatalogIdentity,
    configuration: &Configuration,
    profile: Option<&RigProfile>,
    rig_plans: RigPlans<'_>,
    orbits: &CometOrbits,
) -> Result<Built, PullError> {
    let RigPlans {
        activations,
        projects,
        plans,
        saved,
    } = rig_plans;
    let rotator = matches!(
        profile
            .and_then(|p| p.optics.as_ref())
            .map(|o| o.value.rotation),
        Some(Rotation::Rotator {})
    );
    let mut built = Built {
        goals: vec![],
        targets: vec![],
        comets: BTreeMap::new(),
        recipes: vec![],
        moonlight: BTreeMap::new(),
        calibration_recipes: vec![],
        bindings: vec![],
        links: vec![],
        omitted: vec![],
    };
    let mut targets_seen = BTreeMap::new();
    let mut recipes_seen = BTreeMap::new();
    for activation in activations {
        let Some(entry) = activation
            .rigs
            .iter()
            .find(|r| r.rig_id == rig && r.catalog_id == catalog.id)
        else {
            continue;
        };
        let project = &projects[&activation.project_id];
        // The rig keeps the reviewed activation while the plan is edited:
        // goals come from the record, not the draft, until the next
        // activation. A record written before it kept the objective's band,
        // purpose and priority reads them from the draft where it still has
        // the objective.
        let plan = plans.get(&activation.project_id);
        let mut done = 0usize;
        // Objectives whose frames an activation summed into one exposure
        // plan are recorded once each against it; the rig shoots it once.
        let mut served = std::collections::BTreeSet::new();
        for activated in &entry.plans {
            if !served.insert(activated.exposureplan_guid) {
                continue;
            }
            let goal_id = activated.exposureplan_guid.to_string();
            // A row the program cannot use (a template's Moon rules out of
            // range, a value of the wrong type) costs that goal only.
            let row = match read_plan_row(
                connection,
                &activated.exposureplan_guid.to_string(),
                &activated.target_guid.to_string(),
                &entry.project_guid.to_string(),
            ) {
                Ok(row) => row,
                Err(error) => {
                    built.omitted.push(format!(
                        "{}: exposure plan {} cannot be read ({error})",
                        project.name, activated.exposureplan_guid
                    ));
                    continue;
                }
            };
            let Some(row) = row else {
                built.omitted.push(format!(
                    "{}: exposure plan {} is missing, inactive, or moved to another target or project",
                    project.name, activated.exposureplan_guid
                ));
                continue;
            };
            if !row.enabled {
                built.omitted.push(format!(
                    "{}: exposure plan {} is switched off in Target Scheduler",
                    project.name, activated.exposureplan_guid
                ));
                continue;
            }
            let target = match read_target(connection, &activated.target_guid.to_string(), rotator)
            {
                Ok(target) => target,
                Err(error) => {
                    built.omitted.push(format!(
                        "{}: target {} cannot be read ({error})",
                        project.name, activated.target_guid
                    ));
                    continue;
                }
            };
            let Some(target) = target else {
                built.omitted.push(format!(
                    "{}: target {} is missing or has unsupported coordinates/epoch",
                    project.name, activated.target_guid
                ));
                continue;
            };
            // A comet target follows the comet: its track is filled in for
            // the program's span. One the catalog cannot place is left out.
            let framing = entry
                .targets
                .iter()
                .find(|t| t.target_guid == activated.target_guid)
                .and_then(|t| t.comet.as_ref());
            let comet = match framing {
                Some(c) => Some(c.name.clone()),
                None => match orbits.comet_of(connection, &activated.target_guid.to_string()) {
                    Ok(comet) => comet,
                    Err(error) => {
                        built.omitted.push(format!(
                            "{}: target {} cannot be checked for a comet ({error})",
                            project.name, activated.target_guid
                        ));
                        continue;
                    }
                },
            };
            if let Some(comet) = &comet
                && let Err(error) = orbits.arcseconds_per_hour(comet, now_ms())
            {
                built.omitted.push(format!("{}: {error}", project.name));
                continue;
            }
            let intent = activated.intent.clone().or_else(|| {
                plan.and_then(|p| p.objectives.iter().find(|o| o.id == activated.objective_id))
                    .map(|o| psf_guard_director_meta::activation::PlanIntent {
                        bandpass_id: o.bandpass_id.clone(),
                        purpose: o.purpose.clone(),
                        priority: o.priority,
                    })
            });
            // The filter the plugin reported that serves this template's filter.
            let wanted = bandpass_for_filter(&row.template_filter).id;
            let candidates = psf_guard_director_meta::profile::wheel_filters_for(
                configuration,
                profile.map(|p| &p.filter_names),
                &row.template_filter,
            );
            let [filter] = candidates.as_slice() else {
                built.omitted.push(format!(
                    "{}: the rig reports no single filter that matches template filter '{}' ({})",
                    project.name, row.template_filter, wanted
                ));
                continue;
            };
            // A recipe is explicit: a template that leaves gain or offset to
            // the camera (-1) takes the default the plugin reported.
            let defaults = profile.and_then(|p| p.camera_defaults).unwrap_or_default();
            let wanted_gain = row.template_gain.or(defaults.gain);
            let wanted_offset = row.template_offset.or(defaults.offset);
            let gain = pick_control(&configuration.gain, wanted_gain);
            let offset = pick_control(&configuration.offset, wanted_offset);
            let (Ok(gain), Ok(offset)) = (gain, offset) else {
                let default_missing = (wanted_gain.is_none()
                    && configuration.gain != Control::Unsupported {})
                    || (wanted_offset.is_none() && configuration.offset != Control::Unsupported {});
                built.omitted.push(if default_missing {
                    format!(
                        "{}: template '{}' uses the camera's default gain or offset, and the plugin has not reported them. Update PSF Guard Director, then run Director Session",
                        project.name, row.template_filter
                    )
                } else {
                    format!(
                        "{}: template '{}' has no gain or offset this camera supports; check its camera settings",
                        project.name, row.template_filter
                    )
                });
                continue;
            };
            let bin = i16::try_from(row.template_bin.unwrap_or(1)).ok();
            let binning = configuration
                .binning_modes
                .iter()
                .copied()
                .find(|mode| Some(mode.x) == bin && Some(mode.y) == bin);
            let Some(binning) = binning else {
                built.omitted.push(format!(
                    "{}: the template binning is not supported by the reported camera",
                    project.name
                ));
                continue;
            };
            let readout_mode = match row.template_readout {
                Some(mode) => i16::try_from(mode)
                    .ok()
                    .filter(|mode| configuration.readout_modes.contains(mode)),
                None if configuration.readout_modes.len() == 1 => {
                    configuration.readout_modes.first().copied()
                }
                None => None,
            };
            let Some(readout_mode) = readout_mode else {
                built.omitted.push(format!(
                    "{}: the template readout mode is unsupported or ambiguous",
                    project.name
                ));
                continue;
            };
            let milliseconds = (row.exposure_seconds * 1000.0).round();
            if !milliseconds.is_finite()
                || milliseconds < configuration.exposure_min_ms as f64
                || milliseconds > configuration.exposure_max_ms as f64
            {
                built.omitted.push(format!(
                    "{}: the template exposure is outside the camera's supported range",
                    project.name
                ));
                continue;
            }
            let exposure_ms = milliseconds as u64;
            let recipe_id = format!("recipe-{}", activated.contribution_id);
            let recipe = Recipe {
                id: recipe_id.clone(),
                exposure_ms,
                filter_id: filter.id.clone(),
                binning,
                gain,
                offset,
                readout_mode,
                // The session reports an interval only when Director dithers;
                // when the sequence does, its own interval stands and the
                // plugin refuses a recipe's.
                dither_override: if configuration.dither_every > 0 {
                    row.template_dither
                } else {
                    None
                },
                moon: row.template_moon.enabled.then_some(row.template_moon),
                // Filled in from the rig's measurement; see `apply_moonlight`.
                moonlight: None,
            };
            match recipes_seen.get(&recipe_id) {
                Some(existing) if *existing != recipe => {
                    // Same contribution with two exposure lengths cannot happen
                    // through activation; treat it as a broken row.
                    built.omitted.push(format!(
                        "{}: exposure plan {} does not match the plan's other panels",
                        project.name, activated.exposureplan_guid
                    ));
                    continue;
                }
                Some(_) => {}
                None => {
                    recipes_seen.insert(recipe_id.clone(), recipe.clone());
                    built.moonlight.insert(
                        recipe_id.clone(),
                        MoonlightAsk {
                            filter_name: row.template_filter.clone(),
                            limit: activated.moonlight_limit,
                        },
                    );
                    built.recipes.push(recipe);
                }
            }
            let target_id = format!("target-{}", activated.target_guid);
            if !targets_seen.contains_key(&target_id) {
                targets_seen.insert(target_id.clone(), ());
                if let Some(comet) = comet {
                    built.comets.insert(
                        target_id.clone(),
                        psf_guard_director_meta::activation::CometFraming {
                            name: comet,
                            offset_mas: framing.map_or([0, 0], |f| f.offset_mas),
                        },
                    );
                }
                built.targets.push(Target {
                    id: target_id.clone(),
                    ..target
                });
            }
            let requested = u32::try_from(row.desired.max(0)).unwrap_or(u32::MAX);
            let accepted = u32::try_from(row.accepted.max(0))
                .unwrap_or(u32::MAX)
                .min(requested);
            let remaining = requested.saturating_sub(accepted);
            // A finished goal has nothing to offer the rig; leaving it out
            // keeps a long history of done projects from crowding the
            // program past its goal limit.
            if remaining == 0 {
                done += 1;
                continue;
            }
            let attempts_remaining = ((f64::from(remaining) * ATTEMPT_MARGIN).ceil() as u32)
                .max(if remaining > 0 { 1 } else { 0 });
            // Saved captures the rig has reported that grading has not yet
            // accepted: projected credit, capped at what is still owed.
            let pending = saved
                .get(&goal_id)
                .copied()
                .unwrap_or(0)
                .saturating_sub(accepted)
                .min(remaining);
            built.goals.push(Goal {
                id: goal_id.clone(),
                priority: intent.as_ref().map_or(1, |i| i.priority),
                requested,
                accepted,
                pending,
                attempts_remaining,
                exposure_ms,
                overhead_ms: OVERHEAD_MS,
                eligible_windows: vec![],
                transits: None,
                meridian_avoidance: None,
            });
            built.bindings.push(Binding {
                goal_id: goal_id.clone(),
                target_id,
                recipe_id,
            });
            built.links.push(Link {
                goal_id,
                project_id: activation.project_id,
                project_name: project.name.clone(),
                activation_revision: activation.revision,
                objective_id: activated.objective_id,
                contribution_id: activated.contribution_id,
                panel_id: entry
                    .targets
                    .iter()
                    .find(|t| t.target_guid == activated.target_guid)
                    .map(|t| t.panel_id.clone())
                    .unwrap_or_default(),
                source_project_guid: entry.project_guid,
                target_guid: activated.target_guid,
                exposureplan_guid: activated.exposureplan_guid,
                bandpass_id: intent
                    .as_ref()
                    .map(|i| i.bandpass_id.clone())
                    .unwrap_or_default(),
                purpose: intent
                    .as_ref()
                    .map(|i| i.purpose.clone())
                    .unwrap_or_default(),
            });
        }
        if done > 0 {
            built.omitted.push(format!(
                "{}: {done} finished goal{} left out",
                project.name,
                if done == 1 { "" } else { "s" }
            ));
        }
    }
    // Calibration still needs the settings of completed light goals, and is
    // independent of the observing program's goal limit.
    built.calibration_recipes = built.recipes.clone();
    // Targets and recipes only a finished goal used go with it.
    prune_unbound(&mut built);
    // The core takes at most MAX_PROGRAM_GOALS goals. Past that, the most
    // important are kept and the rest named, rather than the whole program
    // refused.
    if built.goals.len() > MAX_PROGRAM_GOALS {
        let mut order: Vec<usize> = (0..built.goals.len()).collect();
        order.sort_by(|&a, &b| {
            built.goals[b]
                .priority
                .cmp(&built.goals[a].priority)
                .then(a.cmp(&b))
        });
        let kept: std::collections::BTreeSet<usize> =
            order.into_iter().take(MAX_PROGRAM_GOALS).collect();
        let dropped = built.goals.len() - kept.len();
        let keep = |index: &usize| kept.contains(index);
        let goals: Vec<_> = built
            .goals
            .drain(..)
            .enumerate()
            .filter(|(i, _)| keep(i))
            .map(|(_, g)| g)
            .collect();
        let ids: std::collections::BTreeSet<String> = goals.iter().map(|g| g.id.clone()).collect();
        built.goals = goals;
        built.bindings.retain(|b| ids.contains(&b.goal_id));
        built.links.retain(|l| ids.contains(&l.goal_id));
        prune_unbound(&mut built);
        built.omitted.push(format!(
            "{dropped} lower-priority goal{} left out: a rig's program can have at most {MAX_PROGRAM_GOALS}",
            if dropped == 1 { "" } else { "s" }
        ));
    }
    Ok(built)
}

/// Never substitute another acquisition setting for an explicit template value.
fn pick_control(control: &Control, wanted: Option<i32>) -> Result<Option<i32>, ()> {
    match control {
        Control::Unsupported {} => {
            if wanted.is_none() {
                Ok(None)
            } else {
                Err(())
            }
        }
        Control::Range { minimum, maximum } => match wanted {
            Some(value) if (*minimum..=*maximum).contains(&value) => Ok(Some(value)),
            _ => Err(()),
        },
        Control::Values { values } => match wanted {
            Some(value) if values.contains(&value) => Ok(Some(value)),
            _ => Err(()),
        },
    }
}

fn read_plan_row(
    connection: &Connection,
    guid: &str,
    target: &str,
    project: &str,
) -> rusqlite::Result<Option<PlanRow>> {
    connection
        .query_row(
            // A row left at -1 runs at its template's default length.
            "SELECT CASE WHEN ep.exposure IS NULL OR ep.exposure < 0 THEN et.defaultexposure ELSE ep.exposure END, IFNULL(ep.desired, 0), IFNULL(ep.accepted, 0), COALESCE(ep.enabled,1), et.filtername, et.gain, et.offset, et.bin, et.readoutmode, et.Id, et.ditherevery
             FROM exposureplan ep JOIN exposuretemplate et ON et.Id = ep.exposureTemplateId
             JOIN target t ON t.Id=ep.targetId JOIN project p ON p.Id=t.projectId
             WHERE ep.guid=?1 AND t.guid=?2 AND p.guid=?3 AND t.active=1 AND p.state=1",
            [guid, target, project],
            |row| {
                Ok(PlanRow {
                    exposure_seconds: row.get(0)?,
                    desired: row.get(1)?,
                    accepted: row.get(2)?,
                    enabled: row.get::<_, i64>(3)? != 0,
                    template_filter: row.get(4)?,
                    template_gain: row.get::<_, Option<i32>>(5)?.filter(|v| *v >= 0),
                    template_offset: row.get::<_, Option<i32>>(6)?.filter(|v| *v >= 0),
                    template_bin: row.get(7)?,
                    template_readout: row.get::<_, Option<i32>>(8)?.filter(|v| *v >= 0),
                    template_moon: super::plan::read_moon_policy(connection, row.get(9)?)?,
                    template_dither: super::plan::template_dither(row.get(10)?),
                })
            },
        )
        .optional()
}

fn read_target(
    connection: &Connection,
    guid: &str,
    rotator: bool,
) -> rusqlite::Result<Option<Target>> {
    connection
        .query_row(
            "SELECT name, ra, dec, rotation FROM target WHERE guid = ?1 AND ra >= 0 AND ra < 24 AND dec >= -90 AND dec <= 90 AND epochcode=2",
            [guid],
            |row| {
                let name: String = row.get(0)?;
                let ra_hours: f64 = row.get(1)?;
                let dec: f64 = row.get(2)?;
                let rotation: f64 = row.get::<_, Option<f64>>(3)?.unwrap_or(f64::NAN);
                let ra_degrees = (ra_hours * 15.0).rem_euclid(360.0);
                Ok(Target {
                    id: String::new(),
                    name: if name.trim().is_empty() {
                        "Target".into()
                    } else {
                        name
                    },
                    icrs_ra_mas: (ra_degrees * f64::from(MAS_PER_DEGREE)).round() as u32
                        % (360 * MAS_PER_DEGREE),
                    icrs_dec_mas: (dec * f64::from(MAS_PER_DEGREE)).round()
                        as i32,
                    position_angle_mas: if rotator && rotation.is_finite() {
                        Some(
                            (rotation.rem_euclid(360.0) * f64::from(MAS_PER_DEGREE)).round() as u32
                                % (360 * MAS_PER_DEGREE),
                        )
                    } else {
                        None
                    },
                    track: None,
                })
            },
        )
        .optional()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::prelude::*;

    const NIGHT: Interval = Interval {
        start_ms: 1_790_280_000_000,
        end_ms: 1_790_280_000_000 + 86_400_000,
    };

    /// Eight goals over three plans and four targets, with objective
    /// priorities from 1 to 4 inside each plan.
    fn program() -> (Vec<Link>, Vec<Goal>) {
        let mut links = Vec::new();
        let mut goals = Vec::new();
        for index in 0..8u128 {
            let id = Uuid::from_u128(100 + index).to_string();
            links.push(Link {
                goal_id: id.clone(),
                project_id: Uuid::from_u128(1 + index % 3),
                project_name: format!("Plan {}", index % 3),
                activation_revision: 1,
                objective_id: Uuid::from_u128(200 + index),
                contribution_id: Uuid::from_u128(300 + index),
                panel_id: "main".into(),
                source_project_guid: Uuid::from_u128(1 + index % 3),
                target_guid: Uuid::from_u128(10 + index % 4),
                exposureplan_guid: Uuid::from_u128(100 + index),
                bandpass_id: "ha".into(),
                purpose: "science".into(),
            });
            goals.push(Goal {
                id,
                priority: 1 + (index % 4) as u32,
                requested: 10,
                accepted: 0,
                pending: 0,
                attempts_remaining: 15,
                exposure_ms: 300_000,
                overhead_ms: 15_000,
                eligible_windows: vec![NIGHT],
                transits: None,
                meridian_avoidance: None,
            });
        }
        (links, goals)
    }

    fn subject(rng: &mut StdRng) -> Subject {
        // One in five names nothing the program holds.
        match rng.random_range(0..5) {
            0 => Subject::Plan {
                plan_id: Uuid::from_u128(rng.random_range(1..4)),
            },
            1 => Subject::Target {
                target_guid: Uuid::from_u128(rng.random_range(10..14)),
            },
            2 => Subject::ExposurePlan {
                exposureplan_guid: Uuid::from_u128(rng.random_range(100..108)),
            },
            3 => Subject::Plan {
                plan_id: Uuid::from_u128(rng.random_range(1..4)),
            },
            _ => Subject::Target {
                target_guid: Uuid::from_u128(999),
            },
        }
    }

    fn window(rng: &mut StdRng) -> Interval {
        let start = rng.random_range(NIGHT.start_ms..NIGHT.end_ms - 1);
        let end = rng.random_range(start + 1..=NIGHT.end_ms);
        Interval {
            start_ms: start,
            end_ms: end,
        }
    }

    fn entry(rng: &mut StdRng) -> NightOverride {
        match rng.random_range(0..4) {
            0 => NightOverride::Exclude {
                subject: subject(rng),
                window: rng.random_bool(0.5).then(|| window(rng)),
            },
            1 => NightOverride::Pin {
                subject: subject(rng),
                window: window(rng),
            },
            2 => NightOverride::Hold {
                from_ms: rng
                    .random_bool(0.7)
                    .then(|| rng.random_range(NIGHT.start_ms..NIGHT.end_ms)),
            },
            _ => {
                let mut plans: Vec<Uuid> = (1..4).map(Uuid::from_u128).collect();
                plans.shuffle(rng);
                plans.truncate(rng.random_range(1..4));
                NightOverride::Order { plans }
            }
        }
    }

    /// The first gate of Phase 6: random override lists, pins that overlap
    /// and subjects the program does not hold included, only take time from
    /// goals' windows. Each goal starts with a few windows of its own, so a
    /// pin that gave its subject time outside them would show. Priorities
    /// stay as they were unless the night has a plan order, which reorders
    /// plans but never a plan's own objectives.
    #[test]
    fn random_overrides_only_narrow_the_program() {
        let (links, mut goals) = program();
        let mut rng = StdRng::seed_from_u64(1037);
        for round in 0..2_000 {
            for goal in &mut goals {
                let mut windows: Vec<Interval> = (0..rng.random_range(1..4))
                    .map(|_| window(&mut rng))
                    .collect();
                windows.sort_by_key(|w| w.start_ms);
                let mut apart: Vec<Interval> = Vec::new();
                for next in windows {
                    match apart.last_mut() {
                        Some(last) if next.start_ms <= last.end_ms => {
                            last.end_ms = last.end_ms.max(next.end_ms)
                        }
                        _ => apart.push(next),
                    }
                }
                goal.eligible_windows = apart;
            }
            let entries: Vec<NightOverride> = (0..rng.random_range(0..7))
                .map(|_| entry(&mut rng))
                .collect();
            let narrowing = narrow(&entries, NIGHT, &links, &goals).unwrap();
            let mut narrowed = goals.clone();
            narrowing.apply(&mut narrowed);
            for (before, after) in goals.iter().zip(&narrowed) {
                assert!(
                    after.eligible_windows.iter().all(|w| w.start_ms < w.end_ms
                        && before
                            .eligible_windows
                            .iter()
                            .any(|b| b.start_ms <= w.start_ms && w.end_ms <= b.end_ms)),
                    "round {round}: {entries:?}"
                );
            }
            let order = entries.iter().rev().find_map(|entry| match entry {
                NightOverride::Order { plans } => Some(plans),
                _ => None,
            });
            let Some(order) = order else {
                assert!(
                    goals
                        .iter()
                        .zip(&narrowed)
                        .all(|(b, a)| b.priority == a.priority),
                    "round {round}: {entries:?}"
                );
                continue;
            };
            let count = goals.len() as u32;
            assert!(narrowed.iter().all(|g| (1..=count).contains(&g.priority)));
            let rank = |plan: Uuid| order.iter().position(|p| *p == plan);
            for (i, a) in goals.iter().enumerate() {
                for (j, b) in goals.iter().enumerate() {
                    let (plan_a, plan_b) = (links[i].project_id, links[j].project_id);
                    let (after_a, after_b) = (narrowed[i].priority, narrowed[j].priority);
                    if plan_a == plan_b {
                        assert_eq!(
                            a.priority.cmp(&b.priority),
                            after_a.cmp(&after_b),
                            "round {round}: a plan's own objectives keep their order"
                        );
                    } else if let (Some(ra), Some(rb)) = (rank(plan_a), rank(plan_b))
                        && ra < rb
                    {
                        assert!(after_a > after_b, "round {round}: {order:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_pin_takes_its_window_from_every_other_goal_unless_it_names_none() {
        let (links, goals) = program();
        let pinned = Interval {
            start_ms: NIGHT.start_ms + 9 * 3_600_000,
            end_ms: NIGHT.start_ms + 11 * 3_600_000,
        };
        let pin = |target: u128| NightOverride::Pin {
            subject: Subject::Target {
                target_guid: Uuid::from_u128(target),
            },
            window: pinned,
        };
        let narrowing = narrow(&[pin(10)], NIGHT, &links, &goals).unwrap();
        let on_target: Vec<&str> = links
            .iter()
            .filter(|l| l.target_guid == Uuid::from_u128(10))
            .map(|l| l.goal_id.as_str())
            .collect();
        assert_eq!(on_target.len(), 2);
        for link in &links {
            let lost = narrowing.lost.get(&link.goal_id);
            if on_target.contains(&link.goal_id.as_str()) {
                assert!(lost.is_none());
            } else {
                assert_eq!(lost.unwrap(), &vec![pinned]);
            }
        }
        // A target no goal shoots, say one whose frames are all in.
        let none = narrow(&[pin(999)], NIGHT, &links, &goals).unwrap();
        assert!(none.lost.is_empty());
    }
}
