//! The stacks-refreshed alert.
//!
//! Automatic refresh stacks a night's frames in batches while they arrive.
//! This alert waits until that work is done: no refresh is queued or running
//! for the project, and no frame of the target has been captured for
//! [`QUIET`]. Then it sends one message for each target, or one summary for
//! the database, with the integration time each filter gained. A target, or a
//! database's summary, is announced at most once in [`AT_MOST_EVERY`], so a
//! night that pauses for clouds sends one message.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{link, rfc3339, Alert, AlertKey, AlertSettings, DestinationKind, StacksMessages};
use crate::files::StackedCatalog;
use psf_guard_stack_preview::{self, Integration, TargetStacks};

/// How long after a target's newest frame its stacks count as finished.
pub(super) const QUIET: i64 = 90 * 60;
/// The least time between two messages about one target, or two summaries.
const AT_MOST_EVERY: i64 = 12 * 60 * 60;
/// Stacks that grew only from frames captured longer ago than this, such as
/// an imported old night, are noted without a message.
const RECENT: i64 = 36 * 60 * 60;
/// A filter's integration time must grow by more than this, in seconds, to
/// count: totals are sums of floating-point exposures.
const GROWTH: f64 = 0.5;

/// The stack work queued or running for one database.
#[derive(Debug, Default)]
pub(crate) struct StackWork {
    /// A refresh of every project of the database is scheduled.
    whole_database: bool,
    projects: BTreeSet<psf_stacking::ids::ProjectId>,
}

impl StackWork {
    pub(super) fn of<H: super::AlertHost>(state: &H, database_id: &str) -> Self {
        let mut work = Self::default();
        for refresh in state.auto_stacks().scheduled() {
            if refresh.database_id != database_id {
                continue;
            }
            match refresh.project_id {
                Some(project_id) => {
                    work.projects.insert(project_id);
                }
                None => work.whole_database = true,
            }
        }
        for active in state.stack_previews().active() {
            if active.database_id == database_id {
                work.projects.insert(active.project_id);
            }
        }
        work
    }

    #[cfg(test)]
    pub(super) fn for_projects(
        projects: impl IntoIterator<Item = psf_stacking::ids::ProjectId>,
    ) -> Self {
        Self {
            whole_database: false,
            projects: projects.into_iter().collect(),
        }
    }

    fn busy(&self, project_id: psf_stacking::ids::ProjectId) -> bool {
        self.whole_database || self.projects.contains(&project_id)
    }

    fn any(&self) -> bool {
        self.whole_database || !self.projects.is_empty()
    }
}

/// What the alert remembers about each target's stacks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct StacksMemory {
    /// When the stacks were last read, in Unix seconds. `None` until the
    /// first check, which reads every stack as a baseline and sends nothing.
    #[serde(default)]
    read_at: Option<i64>,
    /// When the last summary was sent.
    #[serde(default)]
    summary_at: Option<i64>,
    #[serde(default)]
    targets: BTreeMap<psf_stacking::ids::StackTarget, TargetMark>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct TargetMark {
    project_id: psf_stacking::ids::ProjectId,
    target_name: String,
    /// Each filter's integration when last announced, or when first seen.
    announced: BTreeMap<String, Integration>,
    #[serde(default)]
    announced_at: Option<i64>,
    /// Each filter's integration as last read.
    latest: BTreeMap<String, Integration>,
}

/// What `now` adds to `before`, counting only what grew.
fn growth(now: Integration, before: Integration) -> Integration {
    Integration {
        seconds: (now.seconds - before.seconds).max(0.0),
        frames: now.frames.saturating_sub(before.frames),
    }
}

fn grows(now: Integration, before: Integration) -> bool {
    now.frames > before.frames || now.seconds > before.seconds + GROWTH
}

fn add(a: Integration, b: Integration) -> Integration {
    Integration {
        seconds: a.seconds + b.seconds,
        frames: a.frames + b.frames,
    }
}

impl TargetMark {
    fn before(&self, filter: &str) -> Integration {
        self.announced.get(filter).copied().unwrap_or_default()
    }

    fn grew(&self) -> bool {
        self.latest
            .iter()
            .any(|(filter, now)| grows(*now, self.before(filter)))
    }

    fn gained(&self) -> Integration {
        self.latest
            .iter()
            .map(|(filter, now)| growth(*now, self.before(filter)))
            .fold(Integration::default(), add)
    }

    fn total(&self) -> Integration {
        self.latest
            .values()
            .copied()
            .fold(Integration::default(), add)
    }

    /// Whether the target's stacks are described by time: their frames
    /// give exposure times.
    fn by_time(&self) -> bool {
        self.total().seconds > 0.0
    }

    fn announce(&mut self, now: i64) {
        self.announced = self.latest.clone();
        self.announced_at = Some(now);
    }
}

impl StacksMemory {
    /// Put the announcement of `targets` back as it was `before`, keeping
    /// what this check read.
    pub(super) fn forget(
        &mut self,
        targets: &[psf_stacking::ids::StackTarget],
        before: &StacksMemory,
    ) {
        self.summary_at = before.summary_at;
        for target in targets {
            let Some(mark) = self.targets.get_mut(target) else {
                continue;
            };
            match before.targets.get(target) {
                Some(old) => {
                    mark.announced = old.announced.clone();
                    mark.announced_at = old.announced_at;
                }
                None => {
                    mark.announced.clear();
                    mark.announced_at = None;
                }
            }
        }
    }

    /// Take in what the stack indexes show now.
    fn read(&mut self, stacks: Vec<TargetStacks>, baseline: bool) {
        for stack in stacks {
            let mark = self
                .targets
                .entry(stack.target_id)
                .or_insert_with(|| TargetMark {
                    project_id: stack.project_id,
                    target_name: stack.target_name.clone(),
                    announced: BTreeMap::new(),
                    announced_at: None,
                    latest: BTreeMap::new(),
                });
            mark.project_id = stack.project_id;
            mark.target_name = stack.target_name;
            mark.latest = stack.filters;
            if baseline {
                mark.announced = mark.latest.clone();
            }
        }
    }
}

/// A target's newest frame in the catalog, and its project.
#[derive(Debug, Clone)]
struct Capture {
    newest: i64,
    project_name: String,
    profile_id: Option<String>,
}

fn recent_captures(
    conn: &rusqlite::Connection,
    since: i64,
) -> rusqlite::Result<BTreeMap<psf_stacking::ids::StackTarget, Capture>> {
    let mut statement = conn.prepare(
        "SELECT ai.targetId, MAX(ai.acquireddate), p.name, p.profileId
         FROM acquiredimage ai JOIN project p ON p.Id = ai.projectId
         WHERE ai.acquireddate >= ?1
         GROUP BY ai.targetId",
    )?;
    let rows = statement.query_map([since], |row| {
        Ok((
            psf_stacking::ids::StackTarget::from(row.get::<_, psf_stacking::ids::TargetId>(0)?),
            Capture {
                newest: row.get(1)?,
                project_name: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                profile_id: row.get(3)?,
            },
        ))
    })?;
    rows.collect()
}

/// Check the stacks of one database. Returns the messages to send.
pub(super) fn check(
    ctx: &dyn StackedCatalog,
    conn: &rusqlite::Connection,
    settings: &AlertSettings,
    memory: &mut StacksMemory,
    now: i64,
    work: &StackWork,
) -> anyhow::Result<Vec<Alert>> {
    check_read(ctx, conn, settings, memory, now, work, |since| {
        psf_guard_stack_preview::finished_target_stacks(ctx.stack_catalog(), since)
    })
}

/// [`check`] with the stack reader passed in, for tests.
pub(super) fn check_read(
    ctx: &dyn StackedCatalog,
    conn: &rusqlite::Connection,
    settings: &AlertSettings,
    memory: &mut StacksMemory,
    now: i64,
    work: &StackWork,
    read: impl FnOnce(i64) -> Vec<TargetStacks>,
) -> anyhow::Result<Vec<Alert>> {
    let baseline = memory.read_at.is_none();
    // A minute's slack covers an index written while the last read ran.
    let since = memory.read_at.map_or(0, |read_at| read_at - 60);
    memory.read(read(since), baseline);
    memory.read_at = Some(now);
    if baseline {
        return Ok(Vec::new());
    }
    let captures = recent_captures(conn, now - RECENT)?;
    let mut grown = Vec::new();
    for (target_id, mark) in &mut memory.targets {
        if mark.grew() {
            if captures.contains_key(target_id) {
                grown.push(*target_id);
            } else {
                // Old frames, such as an imported night: no message.
                mark.announced = mark.latest.clone();
            }
        } else if mark.latest != mark.announced {
            // Frames rejected or a filter removed: follow quietly.
            mark.announced = mark.latest.clone();
        }
    }
    if grown.is_empty() {
        return Ok(Vec::new());
    }
    let mut alerts = Vec::new();
    match settings.stacks_refreshed.send {
        StacksMessages::EachTarget => {
            for target_id in grown {
                let capture = &captures[&target_id];
                let mark = memory.targets.get_mut(&target_id).expect("grown target");
                let settled = !work.busy(mark.project_id)
                    && now - capture.newest >= QUIET
                    && mark.announced_at.is_none_or(|at| now - at >= AT_MOST_EVERY);
                if !settled {
                    continue;
                }
                alerts.push(target_alert(ctx, settings, target_id, mark, capture, now));
                mark.announce(now);
            }
        }
        StacksMessages::Summary => {
            let newest = captures.values().map(|capture| capture.newest).max();
            let settled = !work.any()
                && newest.is_some_and(|newest| now - newest >= QUIET)
                && memory.summary_at.is_none_or(|at| now - at >= AT_MOST_EVERY);
            if settled {
                alerts.push(summary_alert(ctx, settings, &grown, memory, &captures, now));
                for target_id in &grown {
                    if let Some(mark) = memory.targets.get_mut(target_id) {
                        mark.announce(now);
                    }
                }
                memory.summary_at = Some(now);
            }
        }
    }
    Ok(alerts)
}

/// `2h 5m`, `45m`, or `30s` under a minute.
pub(super) fn duration(seconds: f64) -> String {
    let seconds = seconds.round().max(0.0) as i64;
    let (hours, minutes) = (seconds / 3600, seconds % 3600 / 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// An integration as time, such as `1h 20m`, or as frames when the
/// target's frames give no exposure times.
fn amount(integration: Integration, by_time: bool) -> String {
    if by_time {
        duration(integration.seconds)
    } else if integration.frames == 1 {
        "1 frame".to_owned()
    } else {
        format!("{} frames", integration.frames)
    }
}

/// `Ha 3h 20m (+1h 20m), OIII 50m`.
fn filters(mark: &TargetMark) -> String {
    let by_time = mark.by_time();
    mark.latest
        .iter()
        .map(|(filter, now)| {
            let before = mark.before(filter);
            let label = if filter.is_empty() {
                "No filter"
            } else {
                filter
            };
            if grows(*now, before) {
                let gained = growth(*now, before);
                format!(
                    "{label} {} (+{})",
                    amount(*now, by_time),
                    amount(gained, by_time)
                )
            } else {
                format!("{label} {}", amount(*now, by_time))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn stacks_link(
    settings: &AlertSettings,
    ctx: &dyn StackedCatalog,
    project_id: psf_stacking::ids::ProjectId,
    target_id: psf_stacking::ids::StackTarget,
) -> Option<String> {
    link(
        settings,
        ctx,
        "stacks",
        &format!("project={project_id}&target={target_id}"),
    )
}

fn picture(
    ctx: &dyn StackedCatalog,
    settings: &AlertSettings,
    project_id: psf_stacking::ids::ProjectId,
    target_id: psf_stacking::ids::StackTarget,
) -> Option<std::path::PathBuf> {
    settings
        .sends_to(DestinationKind::Chatstronomy)
        .then(|| {
            psf_guard_stack_preview::target_stack_picture(
                ctx.stack_catalog(),
                project_id,
                target_id,
            )
        })
        .flatten()
}

fn target_alert(
    ctx: &dyn StackedCatalog,
    settings: &AlertSettings,
    target_id: psf_stacking::ids::StackTarget,
    mark: &TargetMark,
    capture: &Capture,
    now: i64,
) -> Alert {
    Alert {
        key: AlertKey::Stacks(vec![target_id]),
        profile_id: capture.profile_id.clone(),
        preview: picture(ctx, settings, mark.project_id, target_id),
        event: "stacks_refreshed",
        title: format!("{}: stacks refreshed", mark.target_name),
        message: format!(
            "{} ({}) gained {} and now has {}: {}.",
            mark.target_name,
            capture.project_name,
            amount(mark.gained(), mark.by_time()),
            amount(mark.total(), mark.by_time()),
            filters(mark)
        ),
        database: ctx.catalog().name.clone(),
        target: Some(mark.target_name.clone()),
        filter: None,
        link: stacks_link(settings, ctx, mark.project_id, target_id),
        at: rfc3339(now),
    }
}

fn summary_alert(
    ctx: &dyn StackedCatalog,
    settings: &AlertSettings,
    grown: &[psf_stacking::ids::StackTarget],
    memory: &StacksMemory,
    captures: &BTreeMap<psf_stacking::ids::StackTarget, Capture>,
    now: i64,
) -> Alert {
    let mut marks: Vec<(psf_stacking::ids::StackTarget, &TargetMark)> = grown
        .iter()
        .filter_map(|target_id| Some((*target_id, memory.targets.get(target_id)?)))
        .collect();
    // The target that gained the most comes first and gives the picture.
    marks.sort_by(|a, b| {
        let (a, b) = (a.1.gained(), b.1.gained());
        b.seconds
            .total_cmp(&a.seconds)
            .then(b.frames.cmp(&a.frames))
    });
    let lines = marks
        .iter()
        .map(|(target_id, mark)| {
            let project = captures
                .get(target_id)
                .map(|capture| capture.project_name.as_str())
                .unwrap_or_default();
            format!(
                "{} ({project}): gained {}, now {}. {}.",
                mark.target_name,
                amount(mark.gained(), mark.by_time()),
                amount(mark.total(), mark.by_time()),
                filters(mark)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let title = match marks.as_slice() {
        [(_, only)] => format!("{}: stacks refreshed", only.target_name),
        _ => format!(
            "{}: stacks refreshed for {} targets",
            ctx.catalog().name,
            marks.len()
        ),
    };
    // Chatstronomy posts in a telescope's channels when every target was
    // taken with the same profile.
    let profiles: BTreeSet<Option<&String>> = marks
        .iter()
        .map(|(target_id, _)| {
            captures
                .get(target_id)
                .and_then(|capture| capture.profile_id.as_ref())
        })
        .collect();
    let profile_id = match profiles.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(profile)] => Some((*profile).clone()),
        _ => None,
    };
    let (first_target, first) = marks[0];
    Alert {
        key: AlertKey::Stacks(grown.to_vec()),
        profile_id,
        preview: picture(ctx, settings, first.project_id, first_target),
        event: "stacks_refreshed",
        title,
        message: lines,
        database: ctx.catalog().name.clone(),
        target: (marks.len() == 1).then(|| first.target_name.clone()),
        filter: None,
        link: stacks_link(settings, ctx, first.project_id, first_target),
        at: rfc3339(now),
    }
}

#[cfg(test)]
mod tests;
