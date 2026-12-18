//! A rig's night after the fact: the forecast saved before the night began
//! beside the frames the rig captured, by target and filter, and the time
//! between exposures. A Director rig's reports split that time into its
//! preparation steps; whatever no report accounts for is left unexplained,
//! not given a cause. Nothing here writes the rig's database.

use super::*;
use crate::frame_derivatives::CaptureInstant;
use crate::server::database_context::DatabaseContext;
use psf_guard_director_core::{night::NightDate, preparation::Operation, windows::Interval};
use psf_guard_director_meta::night_forecast::NightForecast;
use psf_guard_director_meta::operation_inbox::EventKind;
use std::collections::BTreeMap;

pub(super) fn routes<S: Host>() -> Router<Arc<S>> {
    Router::new().route("/rigs/{rig}/night-review/{date}", get(review::<S>))
}

/// A gap between exposures at least this long is a pause, listed by itself
/// and left out of the time between exposures.
const PAUSE_MS: u64 = 15 * 60_000;
/// Most frames one night's review reads.
const MAX_FRAMES: usize = 20_000;

/// A rig's night: what was planned beside what was captured.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "NightReview")]
pub(super) struct Review {
    date: NightDate,
    /// The night's noon-to-noon span at the rig's site.
    span: Interval,
    runtime: night_plans::Runtime,
    /// The forecast last computed before the night began; `None` when none
    /// was saved.
    forecast: Option<NightForecast>,
    /// One row for each target and filter planned or captured.
    rows: Vec<ReviewRow>,
    totals: ReviewTotals,
    between: Between,
    /// Time the rig's preparation steps took, from its reports during the
    /// night; `None` for a rig Director does not run, which reports none.
    steps: Option<Vec<StepTime>>,
    /// Gaps of 15 minutes or more between exposures.
    pauses: Vec<Interval>,
    warnings: Vec<String>,
}

/// One target in one filter: planned and captured.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "NightReviewRow")]
pub(super) struct ReviewRow {
    project_id: i64,
    project_name: String,
    target_id: i64,
    target_name: String,
    filter: String,
    planned_frames: u32,
    planned_seconds: f64,
    /// Frames captured, and of them those accepted, rejected and not yet
    /// graded.
    captured: u32,
    accepted: u32,
    rejected: u32,
    pending: u32,
    /// Exposure time captured, in seconds.
    captured_seconds: f64,
}

#[derive(Default, Serialize, ts_rs::TS)]
#[ts(rename = "NightReviewTotals")]
pub(super) struct ReviewTotals {
    planned_frames: u32,
    planned_seconds: f64,
    captured: u32,
    accepted: u32,
    rejected: u32,
    pending: u32,
    captured_seconds: f64,
}

/// The time from the end of one exposure to the start of the next, for
/// gaps shorter than a pause.
#[derive(Default, Serialize, ts_rs::TS)]
#[ts(rename = "NightReviewBetween")]
pub(super) struct Between {
    count: u32,
    total_seconds: f64,
    median_seconds: Option<f64>,
    longest_seconds: Option<f64>,
    /// The part of the total that no reported step accounts for; `None`
    /// without reports.
    unexplained_seconds: Option<f64>,
    /// Frames without a recorded exposure start or length, left out of
    /// these times.
    frames_without_start: u32,
}

/// One kind of preparation step: how often it ran and how long it took.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "NightReviewStep")]
pub(super) struct StepTime {
    step: StepKind,
    count: u32,
    total_seconds: f64,
    median_seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "NightReviewStepKind")]
pub(super) enum StepKind {
    Unpark,
    Centering,
    BeforeTarget,
    FilterChange,
    Dither,
    ReadoutMode,
}

impl From<&Operation> for StepKind {
    fn from(operation: &Operation) -> Self {
        match operation {
            Operation::Unpark => Self::Unpark,
            Operation::Center { .. } => Self::Centering,
            Operation::BeforeTarget => Self::BeforeTarget,
            Operation::SwitchFilter { .. } => Self::FilterChange,
            Operation::Dither => Self::Dither,
            Operation::SetReadoutMode { .. } => Self::ReadoutMode,
        }
    }
}

/// One step a Director rig reported: when it ended and how long it took.
struct Step {
    kind: StepKind,
    ended_at_ms: u64,
    elapsed_ms: u64,
}

/// One frame the rig captured.
struct Frame {
    project_id: i64,
    project_name: String,
    target_id: i64,
    target_name: String,
    filter: String,
    grade: i64,
    /// Exposure start, in milliseconds since the epoch.
    start_ms: Option<u64>,
    exposure_seconds: Option<f64>,
}

async fn review<S: Host>(
    State(state): State<Arc<S>>,
    Path((rig, date)): Path<(Uuid, NightDate)>,
) -> Result<Json<ApiResponse<Review>>, Error> {
    let service = enabled(&state)?;
    let catalogs: Vec<Arc<DatabaseContext>> = state
        .databases()
        .read()
        .map_err(|_| Error::Internal)?
        .values()
        .cloned()
        .collect();
    let instance = service.instance_id;
    let read = service
        .with_reader(move |store| {
            store.rig(rig)?.ok_or(Error::Missing)?;
            let profile = store.rig_profile(rig)?;
            let runtime = night_plans::runtime_of(store, rig, profile.as_ref())?;
            let location = store
                .rig_site(rig, profile.as_ref())?
                .location
                .ok_or_else(|| {
                    Error::Refused("The rig has no location. Choose a site in Rig setup.".into())
                })?;
            let span = date.span(location.longitude_degrees);
            let found = identified_catalogs(&catalogs, instance);
            let mut catalog = None;
            for (identity, context) in found.iter() {
                if store
                    .catalog_rig(identity.id)?
                    .is_some_and(|binding| binding.rig.id == rig)
                {
                    catalog = Some(context.clone());
                    break;
                }
            }
            let forecast = store.night_forecast(rig, date)?;
            let steps = if runtime == night_plans::Runtime::Director {
                // Reports arrive after the steps they describe, never before.
                let reports = store.completed_operations_since(rig, span.start_ms)?;
                Some(reports.map(|reports| {
                    reports
                        .into_iter()
                        .filter_map(|receipt| match receipt.event.event {
                            EventKind::Completed { observation } => Some(Step {
                                kind: StepKind::from(&observation.command.operation),
                                ended_at_ms: observation.completion.ended_at_ms,
                                elapsed_ms: observation.completion.elapsed_ms,
                            }),
                            _ => None,
                        })
                        .filter(|step| {
                            span.start_ms <= step.ended_at_ms && step.ended_at_ms < span.end_ms
                        })
                        .collect::<Vec<_>>()
                }))
            } else {
                None
            };
            Ok::<_, Error>((runtime, span, catalog, forecast, steps))
        })
        .await?;
    let (runtime, span, catalog, forecast, steps) = read;
    let mut warnings = Vec::new();
    let steps = match steps {
        Some(Some(steps)) => Some(steps),
        Some(None) => {
            warnings
                .push("The rig reported too many steps to read; step times are left out.".into());
            None
        }
        None => None,
    };
    let frames = match catalog {
        Some(catalog) => {
            let slug = catalog.id.clone();
            let path = catalog.database_path.clone();
            tokio::task::spawn_blocking(move || {
                let reported = crate::server::rig_plugins::reported_profile(&slug);
                read_frames(&path, reported.as_deref(), span)
            })
            .await
            .map_err(|_| Error::Internal)?
            .map_err(|error| {
                tracing::warn!(%error, "Could not read the rig's frames for its night review");
                Error::Refused("The rig's database could not be read.".into())
            })?
        }
        None => {
            warnings.push(
                "No catalog in the registry belongs to this rig, so no frames are listed.".into(),
            );
            Some(Vec::new())
        }
    };
    let Some(frames) = frames else {
        return Err(Error::Refused(format!(
            "The rig captured more than {MAX_FRAMES} frames this night; a review lists at most {MAX_FRAMES}."
        )));
    };
    Ok(Json(ApiResponse::success(assemble(
        date, span, runtime, forecast, &frames, steps, warnings,
    ))))
}

/// The night's frames in the rig's database, of the planned profile when
/// it can be told; `None` when there are more than [`MAX_FRAMES`].
fn read_frames(
    path: &str,
    reported: Option<&str>,
    span: Interval,
) -> rusqlite::Result<Option<Vec<Frame>>> {
    let connection = crate::server::database_context::open_scheduler_connection_with_flags(
        std::path::Path::new(path),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(std::time::Duration::from_secs(2))?;
    let profile = super::activation::resolve_profile(&connection, reported)?;
    let by_profile = profile.is_some()
        && super::import_drafts::has_column(&connection, "acquiredimage", "profileId");
    let grade = if super::import_drafts::has_column(&connection, "acquiredimage", "gradingStatus") {
        "ai.gradingStatus"
    } else {
        "0"
    };
    let sql = format!(
        "SELECT ai.projectId, IFNULL(p.name, ''), ai.targetId, IFNULL(t.name, ''), IFNULL(ai.filtername, ''),
                {grade}, IFNULL(ai.metadata, '')
         FROM acquiredimage ai
         LEFT JOIN project p ON p.Id = ai.projectId
         LEFT JOIN target t ON t.Id = ai.targetId
         WHERE ai.acquireddate >= ?1 AND ai.acquireddate < ?2 {}
         ORDER BY ai.acquireddate, ai.Id LIMIT ?3",
        if by_profile { "AND ai.profileId = ?4" } else { "" }
    );
    let start = i64::try_from(span.start_ms / 1000).unwrap_or(i64::MAX);
    let end = i64::try_from(span.end_ms.div_ceil(1000)).unwrap_or(i64::MAX);
    let limit = MAX_FRAMES as i64 + 1;
    let mut statement = connection.prepare(&sql)?;
    let map = |row: &rusqlite::Row<'_>| {
        let metadata: String = row.get(6)?;
        let json: serde_json::Value = serde_json::from_str(&metadata).unwrap_or_default();
        let start_ms = json
            .get("ExposureStartTime")
            .and_then(|value| value.as_str())
            .and_then(CaptureInstant::parse)
            .and_then(|at| {
                let millis = i64::from(at.nanos.unwrap_or(0) / 1_000_000);
                u64::try_from(at.seconds.checked_mul(1000)?.checked_add(millis)?).ok()
            });
        Ok(Frame {
            project_id: row.get(0)?,
            project_name: row.get(1)?,
            target_id: row.get(2)?,
            target_name: row.get(3)?,
            filter: row.get(4)?,
            grade: row.get(5)?,
            start_ms,
            exposure_seconds: json
                .get("ExposureDuration")
                .and_then(|value| value.as_f64())
                .filter(|seconds| seconds.is_finite() && *seconds >= 0.0),
        })
    };
    let frames = match (&profile, by_profile) {
        (Some(profile), true) => statement
            .query_map(rusqlite::params![start, end, limit, profile], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        _ => statement
            .query_map(rusqlite::params![start, end, limit], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok((frames.len() <= MAX_FRAMES).then_some(frames))
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    })
}

/// The row for a project's target in a filter, added empty when missing.
fn row_for<'a>(
    rows: &'a mut BTreeMap<(i64, i64, String), ReviewRow>,
    (project_id, project_name): (i64, &str),
    (target_id, target_name): (i64, &str),
    filter: &str,
) -> &'a mut ReviewRow {
    rows.entry((project_id, target_id, filter.to_owned()))
        .or_insert_with(|| ReviewRow {
            project_id,
            project_name: project_name.to_owned(),
            target_id,
            target_name: target_name.to_owned(),
            filter: filter.to_owned(),
            planned_frames: 0,
            planned_seconds: 0.0,
            captured: 0,
            accepted: 0,
            rejected: 0,
            pending: 0,
            captured_seconds: 0.0,
        })
}

/// The review from the forecast, frames and reported steps.
fn assemble(
    date: NightDate,
    span: Interval,
    runtime: night_plans::Runtime,
    forecast: Option<NightForecast>,
    frames: &[Frame],
    steps: Option<Vec<Step>>,
    warnings: Vec<String>,
) -> Review {
    let mut rows: BTreeMap<(i64, i64, String), ReviewRow> = BTreeMap::new();
    // Planned first, so a row keeps the names the forecast was made with.
    for planned in forecast.iter().flat_map(|forecast| &forecast.rows) {
        let entry = row_for(
            &mut rows,
            (planned.project_id, &planned.project_name),
            (planned.target_id, &planned.target_name),
            &planned.filter,
        );
        entry.planned_frames += planned.frames;
        entry.planned_seconds += planned.exposure_seconds;
    }
    for frame in frames {
        let entry = row_for(
            &mut rows,
            (frame.project_id, &frame.project_name),
            (frame.target_id, &frame.target_name),
            &frame.filter,
        );
        entry.captured += 1;
        match frame.grade {
            1 => entry.accepted += 1,
            2 => entry.rejected += 1,
            _ => entry.pending += 1,
        }
        entry.captured_seconds += frame.exposure_seconds.unwrap_or(0.0);
    }
    let rows: Vec<ReviewRow> = rows.into_values().collect();
    let mut totals = ReviewTotals::default();
    for row in &rows {
        totals.planned_frames += row.planned_frames;
        totals.planned_seconds += row.planned_seconds;
        totals.captured += row.captured;
        totals.accepted += row.accepted;
        totals.rejected += row.rejected;
        totals.pending += row.pending;
        totals.captured_seconds += row.captured_seconds;
    }

    // Each exposure's start and end, in order.
    let mut timed: Vec<(u64, u64)> = frames
        .iter()
        .filter_map(|frame| {
            let start = frame.start_ms?;
            let length = (frame.exposure_seconds? * 1000.0).round() as u64;
            Some((start, start.saturating_add(length)))
        })
        .collect();
    timed.sort_unstable();
    let mut between = Between {
        frames_without_start: (frames.len() - timed.len()) as u32,
        ..Between::default()
    };
    let mut gaps = Vec::new();
    let mut short: Vec<Interval> = Vec::new();
    let mut pauses = Vec::new();
    for pair in timed.windows(2) {
        let (end, next) = (pair[0].1, pair[1].0);
        // Overlapping times come from clocks, not from the rig.
        let Some(gap) = next.checked_sub(end) else {
            continue;
        };
        if gap >= PAUSE_MS {
            pauses.push(Interval {
                start_ms: end,
                end_ms: next,
            });
        } else {
            gaps.push(gap as f64 / 1000.0);
            short.push(Interval {
                start_ms: end,
                end_ms: next,
            });
        }
    }
    between.count = gaps.len() as u32;
    between.total_seconds = gaps.iter().sum();
    between.longest_seconds = gaps.iter().copied().reduce(f64::max);
    between.median_seconds = median(&mut gaps);

    let steps = steps.map(|steps| {
        // A step counts against the time between exposures when it ended
        // inside one of those gaps.
        let explained: f64 = steps
            .iter()
            .filter(|step| {
                short
                    .iter()
                    .any(|gap| gap.start_ms <= step.ended_at_ms && step.ended_at_ms <= gap.end_ms)
            })
            .map(|step| step.elapsed_ms as f64 / 1000.0)
            .sum();
        between.unexplained_seconds = Some((between.total_seconds - explained).max(0.0));
        let mut by_kind: BTreeMap<StepKind, Vec<f64>> = BTreeMap::new();
        for step in &steps {
            by_kind
                .entry(step.kind)
                .or_default()
                .push(step.elapsed_ms as f64 / 1000.0);
        }
        by_kind
            .into_iter()
            .map(|(step, mut seconds)| StepTime {
                step,
                count: seconds.len() as u32,
                total_seconds: seconds.iter().sum(),
                median_seconds: median(&mut seconds).unwrap_or(0.0),
            })
            .collect()
    });
    Review {
        date,
        span,
        runtime,
        forecast,
        rows,
        totals,
        between,
        steps,
        pauses,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(start_ms: u64) -> Frame {
        Frame {
            project_id: 1,
            project_name: "Sample".into(),
            target_id: 10,
            target_name: "Sample target".into(),
            filter: "Ha".into(),
            grade: 1,
            start_ms: Some(start_ms),
            exposure_seconds: Some(60.0),
        }
    }

    /// Steps that end between two exposures explain that time; one that
    /// ends inside a pause is listed but explains nothing; the rest stays
    /// unexplained.
    #[test]
    fn reported_steps_explain_the_time_between_exposures_they_ended_in() {
        let date: NightDate = "2027-09-24".parse().unwrap();
        let span = Interval {
            start_ms: 0,
            end_ms: 86_400_000,
        };
        // Exposures of 60 s with gaps of 40 s, 20 s and then 30 minutes.
        let frames = [
            frame(1_000_000),
            frame(1_100_000),
            frame(1_180_000),
            frame(1_180_000 + 60_000 + 1_800_000),
        ];
        let step = |kind, ended_at_ms, elapsed_ms| Step {
            kind,
            ended_at_ms,
            elapsed_ms,
        };
        let steps = vec![
            step(StepKind::Dither, 1_075_000, 12_000),
            step(StepKind::Dither, 1_170_000, 14_000),
            step(StepKind::FilterChange, 1_165_000, 4_000),
            step(StepKind::Centering, 2_000_000, 90_000),
        ];
        let review = assemble(
            date,
            span,
            night_plans::Runtime::Director,
            None,
            &frames,
            Some(steps),
            Vec::new(),
        );
        assert_eq!(review.between.count, 2);
        assert_eq!(review.between.total_seconds, 60.0);
        assert_eq!(review.between.median_seconds, Some(30.0));
        // 60 s less 12 + 14 + 4 s.
        assert_eq!(review.between.unexplained_seconds, Some(30.0));
        assert_eq!(review.pauses.len(), 1);
        let listed: Vec<(StepKind, u32, f64, f64)> = review
            .steps
            .unwrap()
            .iter()
            .map(|step| {
                (
                    step.step,
                    step.count,
                    step.total_seconds,
                    step.median_seconds,
                )
            })
            .collect();
        assert_eq!(
            listed,
            vec![
                (StepKind::Centering, 1, 90.0, 90.0),
                (StepKind::FilterChange, 1, 4.0, 4.0),
                (StepKind::Dither, 2, 26.0, 13.0),
            ]
        );
        // No forecast: the frames still list as captured.
        assert_eq!(review.rows.len(), 1);
        assert_eq!(review.rows[0].captured, 4);
        assert_eq!(review.rows[0].planned_frames, 0);
    }
}
