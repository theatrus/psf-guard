//! What a plan's accepted narrowband frames are worth as time under a
//! moonless sky: each frame's exposure over what moonlight cost it. The cost
//! is predicted from where the Moon stood and how the rig's filter responds
//! to moonlight; it says nothing of cloud, and it grades no frame. Accepted
//! frames still decide when a goal is done.

use super::plan_progress::{objectives_for, plan_rows, project_row, rig_reads, RigRead};
use super::visible_sky::StopWhenDropped;
use super::*;
use crate::Host;
use psf_guard_director_core::{
    moon::light::{MoonlightResponse, SkyInstant},
    visibility::{IcrsPosition, Site},
};
use psf_stacking::concurrency::Stop;
use psf_stacking::ts_schema::has_column;

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "DirectorDarkHours")]
pub struct View {
    rigs: Vec<RigHours>,
}

/// A rig without a location, or with no measured filter, has no objectives
/// here.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "DirectorRigDarkHours")]
pub struct RigHours {
    rig_id: Uuid,
    objectives: Vec<ObjectiveHours>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "DirectorObjectiveDarkHours")]
pub struct ObjectiveHours {
    objective_id: Uuid,
    /// The accepted frames' exposure, without the frames left out.
    accepted_hours: f64,
    /// The moonless hours that would match them.
    dark_equivalent_hours: f64,
    /// Accepted frames left out: their sky is outside the model, or their
    /// filter has no measurement.
    frames_left_out: usize,
}

/// One accepted frame.
struct Frame {
    plan: i64,
    filter_name: String,
    position: IcrsPosition,
    start_seconds: i64,
    exposure_seconds: f64,
}

pub async fn dark_hours<S: Host>(
    State(state): State<Arc<S>>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<View>>, Error> {
    let service = enabled(&state)?;
    let catalogs: Vec<Arc<dyn Catalog>> = state.all_databases();
    let instance = service.instance_id;
    let reads = service
        .clone()
        .with_reader(move |store| {
            // A comet's frames were taken along its track, not at the place
            // the rig's target holds now.
            let follows_a_comet = store.activation(id)?.is_some_and(|activation| {
                let mut targets = activation.rigs.iter().flat_map(|rig| &rig.targets);
                targets.any(|target| target.comet.is_some())
            });
            let mut placed = vec![];
            for read in rig_reads(store, &catalogs, instance, id)? {
                let profile = store.rig_profile(read.rig)?;
                let site = store.rig_site(read.rig, profile.as_ref())?.location;
                placed.push((read, site.filter(|_| !follows_a_comet)));
            }
            Ok::<_, Error>(placed)
        })
        .await?;
    let stop = Stop::new();
    let _gone = StopWhenDropped(stop.clone());
    let rigs = blocking(move || {
        // A rig whose database cannot be read leaves out only its own hours.
        reads
            .into_iter()
            .map(|(read, site)| {
                let rig_id = read.rig;
                let objectives = match site {
                    Some(site) => {
                        rig_hours(&*state, &service, &read, site, &stop).unwrap_or_default()
                    }
                    None => vec![],
                };
                RigHours { rig_id, objectives }
            })
            .collect()
    })
    .await?;
    Ok(Json(ApiResponse::success(View { rigs })))
}

fn rig_hours<S: Host>(
    state: &S,
    service: &Service,
    read: &RigRead,
    site: Site,
    stop: &Stop,
) -> Result<Vec<ObjectiveHours>, Error> {
    let (Some(catalog), Some(project)) = (&read.catalog, read.project_guid) else {
        return Ok(vec![]);
    };
    let failed = |error: rusqlite::Error| {
        tracing::warn!(%error, rig = %read.rig, "accepted frames could not be read");
        Error::Internal
    };
    let (objectives, frames) = {
        let connection = catalog.catalog().reader();
        let Some((project, _, _)) = project_row(&connection, project).map_err(failed)? else {
            return Ok(vec![]);
        };
        let objectives: BTreeMap<i64, Vec<Uuid>> = plan_rows(&connection, project)
            .map_err(failed)?
            .iter()
            .map(|row| (row.id, objectives_for(row, read)))
            .collect();
        (
            objectives,
            accepted_frames(&connection, project).map_err(failed)?,
        )
    };
    if frames.is_empty() {
        return Ok(vec![]);
    }
    let filters = super::moonlight::filter_responses(state, service, catalog, site, stop)?;
    let responses: BTreeMap<&str, MoonlightResponse> = filters
        .iter()
        .filter_map(|filter| Some((filter.filter_name.as_str(), filter.response?)))
        .collect();
    let narrowband: std::collections::BTreeSet<&str> =
        filters.iter().map(|f| f.filter_name.as_str()).collect();
    let mut found: BTreeMap<Uuid, ObjectiveHours> = BTreeMap::new();
    for frame in frames {
        if stop.requested() {
            return Err(Error::Internal);
        }
        if !narrowband.contains(frame.filter_name.as_str()) {
            continue;
        }
        let worth = responses
            .get(frame.filter_name.as_str())
            .and_then(|response| dark_seconds(&frame, response, site));
        for objective in objectives.get(&frame.plan).into_iter().flatten() {
            let entry = found.entry(*objective).or_insert(ObjectiveHours {
                objective_id: *objective,
                accepted_hours: 0.0,
                dark_equivalent_hours: 0.0,
                frames_left_out: 0,
            });
            match worth {
                Some(seconds) => {
                    entry.accepted_hours += frame.exposure_seconds / 3600.0;
                    entry.dark_equivalent_hours += seconds / 3600.0;
                }
                None => entry.frames_left_out += 1,
            }
        }
    }
    // An objective with nothing but frames left out has no answer.
    Ok(found
        .into_values()
        .filter(|hours| hours.accepted_hours > 0.0)
        .collect())
}

/// The moonless exposure that matches the frame, by the sky halfway through
/// it.
fn dark_seconds(frame: &Frame, response: &MoonlightResponse, site: Site) -> Option<f64> {
    let start = u64::try_from(frame.start_seconds.checked_mul(1000)?).ok()?;
    let middle = start.checked_add((frame.exposure_seconds * 500.0) as u64)?;
    let sky = SkyInstant::at(site, middle)?.over(frame.position)?;
    response.dark_equivalent(&sky, frame.exposure_seconds)
}

/// The project's frames graded accepted that belong to an exposure plan.
fn accepted_frames(
    connection: &rusqlite::Connection,
    project: i64,
) -> rusqlite::Result<Vec<Frame>> {
    // Frames name their exposure plan from Target Scheduler 5 on.
    if !has_column(connection, "acquiredimage", "exposureId") {
        return Ok(vec![]);
    }
    let mut statement = connection.prepare(
        "SELECT i.exposureId, i.filtername, i.acquireddate, i.metadata, t.ra, t.dec
         FROM acquiredimage i JOIN target t ON t.Id = i.targetId
         WHERE i.projectId = ?1 AND i.gradingStatus = 1 AND i.exposureId IS NOT NULL
           AND i.filtername IS NOT NULL AND i.acquireddate IS NOT NULL
           AND t.ra IS NOT NULL AND t.dec IS NOT NULL",
    )?;
    let mut rows = statement.query([project])?;
    let mut frames = vec![];
    while let Some(row) = rows.next()? {
        let metadata: Option<String> = row.get(3)?;
        let exposure = metadata
            .as_deref()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .and_then(|metadata| metadata["ExposureDuration"].as_f64())
            .filter(|seconds| *seconds > 0.0 && *seconds <= 86_400.0);
        let place =
            psf_guard_quality::astrometry::target_scheduler_coordinates(row.get(4)?, row.get(5)?);
        let (Some(exposure_seconds), Some((ra_degrees, dec_degrees))) = (exposure, place) else {
            continue;
        };
        frames.push(Frame {
            plan: row.get(0)?,
            filter_name: row.get(1)?,
            position: IcrsPosition {
                ra_degrees,
                dec_degrees,
            },
            start_seconds: row.get(2)?,
            exposure_seconds,
        });
    }
    Ok(frames)
}

/// The types this module's route sends, for the browser's generated types
/// (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<View>(),
        declaration::<RigHours>(),
        declaration::<ObjectiveHours>(),
    ]
};
